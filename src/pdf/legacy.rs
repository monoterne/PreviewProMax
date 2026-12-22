//! recover legacy item and utf-16 boundaries without adding glyphs to search or copy
use super::Glyph;
use mupdf::{
    Font, Page, Point, TextChar, TextPageFlags, WriteMode,
    pdf::{PdfObject, PdfPage},
};
use regex::bytes::Regex;
use std::{cell::OnceCell, sync::LazyLock};

// compare font metrics across spans because color and text objects can change within an item
// and font names may lack valid utf-8
#[derive(Clone, Copy, PartialEq)]
struct FontMetrics {
    ascender: f32,
    descender: f32,
    bold: bool,
    italic: bool,
    serif: bool,
    monospaced: bool,
}

// derive vertical em from the ascender and descender because horizontal scaling changes mupdf's
// geometric mean size
fn em_height(first: &TextChar<'_>, mode: WriteMode, font: Option<&Font>) -> f32 {
    if let (WriteMode::Horizontal, Some(font)) = (mode, font) {
        let quad = first.quad();
        let em = (quad.ul - quad.ll).length() / (font.ascender() - font.descender());
        if em.is_finite() && em > 0. {
            return em;
        }
    }
    first.size()
}

// only matrix scaling divides legacy gaps, so distinguish identical quads using decoded
// operators outside strings, names and comments
struct Scales {
    text: Vec<f32>,
    matrix: Vec<f32>,
    items: Option<ItemHints>,
    requires_alignment: bool,
}

// trust operator positions only when the full decoded sequence matches mupdf before positioning
// blanks
#[derive(Default)]
struct ItemHints {
    text: Vec<u8>,
    flushes: Vec<usize>,
    size: Option<f32>,
    last_size: Option<f32>,
    saved_sizes: Vec<Option<f32>>,
}

impl ItemHints {
    fn record(
        &mut self,
        hit: &regex::bytes::Captures<'_>,
        token: &[u8],
        contents: &PdfObject,
    ) -> Option<()> {
        if let Some(tf) = hit.name("size") {
            self.size = Some(str::from_utf8(tf.as_bytes()).ok()?.parse().ok()?);
        } else if hit.name("boundary").is_some() {
            self.flushes.push(self.text.len());
        } else if token == b"q" {
            self.saved_sizes.push(self.size);
        } else if token == b"Q" {
            self.size = self.saved_sizes.pop()?;
        } else if hit.name("string").is_some() {
            // borrow plain strings and let mupdf decode escapes, hex and continuations
            let decoded;
            let literal = if token[0] == b'(' && !token.contains(&b'\\') {
                &token[1..token.len() - 1]
            } else {
                let string = contents
                    .document()?
                    .new_object_from_str(str::from_utf8(token).ok()?)
                    .ok()?;
                decoded = string.as_bytes().ok()?;
                &decoded
            };
            let size = self.size?;
            if self
                .last_size
                .replace(size)
                .is_some_and(|prev| prev != size)
            {
                self.flushes.push(self.text.len());
            }
            self.text
                .extend(literal.iter().copied().filter(|b| !b.is_ascii_whitespace()));
        }
        Some(())
    }

    fn aligned(mut self, glyphs: &[Glyph]) -> Option<Vec<usize>> {
        let visible = glyphs.iter().map(|g| g.ch).filter(|ch| !ch.is_whitespace());
        if !self.text.into_iter().map(char::from).eq(visible) {
            return None;
        }
        self.flushes.dedup();
        Some(self.flushes)
    }
}

// skip nested and escaped parentheses with bounded iteration and leave decoding to mupdf
fn literal_len(data: &[u8]) -> Option<usize> {
    let mut depth = 0u16;
    let mut bytes = data.iter().enumerate();
    while let Some((index, byte)) = bytes.next() {
        match byte {
            b'\\' => {
                bytes.next()?;
            }
            b'(' => depth = depth.checked_add(1)?,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

impl Scales {
    fn read(page: &Page, legacy: bool) -> Option<Self> {
        static HINTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?xs-u)
                %[^\r\n]* | << | (?<string> \( | <[\da-fA-F\s]*> )
                | /[^\s<>()\[\]/%]*
                | (?<percent>[+\-.\d]+)\s+Tz\b | (?<matrix>(?:[+\-.\d]+\s+){6})[Tc]m\b
                | (?<unsupported>\)|\bBI\b) | (?<size>[+\-.\d]+)\s+Tf\b
                | \b(?<boundary>BMC|BDC|EMC|Do)\b | \b[qQ]\b",
            )
            .unwrap()
        });
        let contents = PdfPage::try_from(page.clone()).ok()?.contents().ok()??;
        let mut scales = Self {
            text: vec![1.],
            matrix: vec![1.],
            items: legacy.then(ItemHints::default),
            requires_alignment: false,
        };
        let mut scan = |data: &[u8]| {
            let mut end = 0;
            while let Some(hit) = HINTS.captures_at(data, end) {
                if hit.name("unsupported").is_some() {
                    return None;
                }
                let matched = hit.get(0)?;
                let start = matched.start();
                end = if matched.as_bytes() == b"(" {
                    start + literal_len(&data[start..])?
                } else {
                    matched.end()
                };
                let (list, ratio) = if let Some(tz) = hit.name("percent") {
                    let percent = str::from_utf8(tz.as_bytes()).ok()?.parse::<f32>().ok()?;
                    scales.requires_alignment |= percent != 100.;
                    (&mut scales.text, percent.abs() / 100.)
                } else if let Some(m) = hit.name("matrix") {
                    let mut n = str::from_utf8(m.as_bytes())
                        .ok()?
                        .split_ascii_whitespace()
                        .map(|s| s.parse::<f32>().ok());
                    let x = n.next()??.hypot(n.next()??);
                    let y = n.next()??.hypot(n.next()??);
                    scales.requires_alignment |= x != 1. || y != 1.;
                    (&mut scales.matrix, x / y)
                } else {
                    scales.requires_alignment |= hit.name("boundary").is_some();
                    if let Some(items) = &mut scales.items
                        && items.record(&hit, &data[start..end], &contents).is_none()
                    {
                        scales.items = None;
                    }
                    continue;
                };
                if ratio.is_finite() && ratio > 0. && !list.contains(&ratio) {
                    // bound transform comparisons and discard incomplete hints
                    if list.len() >= 32 {
                        return None;
                    }
                    list.push(ratio);
                }
            }
            Some(())
        };
        if contents.is_array().ok()? {
            for i in 0..contents.len().ok()? {
                scan(&contents.get_array(i as i32).ok()??.read_stream().ok()?)?;
            }
        } else {
            scan(&contents.read_stream().ok()?)?;
        }
        Some(scales)
    }

    fn matching(&self, observed: f32) -> impl Iterator<Item = f32> {
        self.matrix.iter().copied().filter(move |m| {
            self.text
                .iter()
                .any(|t| (m * t - observed).abs() < observed * 0.0001)
        })
    }
}

// project glyph gaps onto baseline and normal in ems to cancel rotation
fn spacing(origin: Point, advance: Point, size: f32, next: Point) -> (f32, f32) {
    let direction = advance.unit();
    let delta = next - origin - advance;
    let em = size.max(f32::EPSILON);
    let gap = (delta.x * direction.x + delta.y * direction.y) / em;
    let rise = (delta.y * direction.x - delta.x * direction.y).abs() / em;
    (gap, rise)
}

#[derive(PartialEq)]
enum Gap {
    Backward,
    Joined,
    Inline,
    AtLimit,
    Separate,
}

fn classify(gap: f32, explicit: bool) -> Gap {
    if gap < -0.2 {
        Gap::Backward
    } else if (gap - 0.6).abs() < 0.0001 {
        // rounded coordinates cannot resolve legacy splits near the threshold
        Gap::AtLimit
    } else if gap > 0.6 {
        Gap::Separate
    } else if gap > 0.102 {
        Gap::Inline
    } else if explicit && gap > 0.03 {
        Gap::Separate
    } else {
        Gap::Joined
    }
}

// share glyphs across copy, search and import, decoding only for imports and reusing span
// scales across gaps
pub(super) struct Spacing<'a> {
    page: &'a Page,
    scales: OnceCell<Option<Scales>>,
    observed: f32,
    ratios: Vec<f32>,
}

impl<'a> Spacing<'a> {
    pub fn new(page: &'a Page, legacy: bool) -> Self {
        let scales = if legacy {
            OnceCell::from(Scales::read(page, true))
        } else {
            OnceCell::new()
        };
        Self {
            page,
            scales,
            observed: f32::NAN,
            ratios: Vec::new(),
        }
    }

    fn gap(&mut self, gap: f32, observed: f32, explicit: bool) -> Option<Gap> {
        if (observed - 1.).abs() < 0.0001 || gap.abs() < 0.0001 {
            return Some(classify(gap, explicit));
        }
        if (self.observed - observed).abs() >= 0.0001 || self.ratios.is_empty() {
            self.observed = observed;
            self.ratios.clear();
            if let Some(hints) = self.scales.get_or_init(|| Scales::read(self.page, false)) {
                self.ratios.extend(hints.matching(observed));
            }
            if self.ratios.is_empty() {
                self.ratios.extend([1., observed]);
            }
        }
        let mut gaps = self
            .ratios
            .iter()
            .map(|scale| classify(gap / scale, explicit));
        let gap = gaps.next()?;
        gaps.all(|other| other == gap).then_some(gap)
    }

    pub fn word_gap(
        &mut self,
        previous: &TextChar<'_>,
        next: &TextChar<'_>,
        mode: WriteMode,
        explicit: bool,
    ) -> Option<bool> {
        let quad = previous.quad();
        let (gap, rise) = spacing(
            previous.origin(),
            quad.ur - quad.ul,
            previous.size(),
            next.origin(),
        );
        if gap.abs() < 0.0001 && rise < 0.0001 {
            return Some(false);
        }
        let height = em_height(previous, mode, previous.font().as_ref());
        let scale = previous.size() / height;
        if rise * scale > 0.25 {
            return None;
        }
        // intervening text matrices change advance scale before legacy gap measurement
        let current = if next.size() == previous.size() {
            scale
        } else {
            next.size() / em_height(next, mode, next.font().as_ref())
        };
        // square the ratio of geometric mean to vertical em to recover aspect ratio for
        // orthogonal axes
        let gap = self.gap(gap * scale, current * current, explicit)?;
        Some(matches!(gap, Gap::Inline | Gap::AtLimit | Gap::Separate))
    }
}

// legacy text kept ligatures that mupdf expands for selection and search
fn source_length(ch: char, glyphs: &[Glyph]) -> Option<usize> {
    if glyphs.first()?.ch == ch {
        return Some(1);
    }
    let expanded = match ch {
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        _ => return None,
    };
    glyphs
        .get(..expanded.len())?
        .iter()
        .map(|g| g.ch)
        .eq(expanded.chars())
        .then_some(expanded.len())
}

pub(super) fn offsets(
    page: &Page,
    glyphs: &[Glyph],
    spacing_info: &mut Spacing<'_>,
) -> Option<Vec<Vec<Option<usize>>>> {
    // preserve original ranges unless the stream confirms font changes and marked content
    // boundaries
    let hints = spacing_info.scales.get_mut()?.as_mut()?;
    let flushes = hints.items.take().and_then(|items| items.aligned(glyphs));
    if flushes.is_none() && hints.requires_alignment {
        return None;
    }
    let spans = page
        .to_text_page(
            TextPageFlags::CLIP
                | TextPageFlags::PRESERVE_SPANS
                | TextPageFlags::PRESERVE_LIGATURES
                | TextPageFlags::INHIBIT_SPACES,
        )
        .ok()?;
    let mut items: Vec<Vec<Option<usize>>> = Vec::new();
    let mut previous = None;
    let mut next = 0;
    let mut spaces = 0;
    let mut printable = 0;
    let mut changed_in_space = false;
    for block in spans.blocks() {
        for run in block.lines() {
            let Some(first) = run.chars().next() else {
                continue;
            };
            let font = first.font();
            let size = em_height(&first, run.wmode(), font.as_ref());
            let font = font.map(|f| FontMetrics {
                ascender: f.ascender(),
                descender: f.descender(),
                bold: f.is_bold(),
                italic: f.is_italic(),
                serif: f.is_serif(),
                monospaced: f.is_monospaced(),
            });
            let observed = (first.size() / size).powi(2);
            for glyph in run.chars() {
                let Some(ch) = glyph.char() else {
                    continue;
                };
                if ch.is_whitespace() {
                    if let Some((_, _, _, last_font)) = previous {
                        changed_in_space |= last_font != font;
                    }
                    spaces += 1;
                    continue;
                }
                let explicit = std::mem::take(&mut spaces) == 1;
                // reconstruct spaces from printable glyph gaps because mupdf can add or omit
                // blanks
                let start = next;
                while glyphs.get(next)?.ch.is_whitespace() {
                    next += 1;
                }
                let count = source_length(ch, &glyphs[next..])?;

                let mut split = true;
                if let Some((origin, advance, last_size, last_font)) = previous {
                    let (gap, rise) = spacing(origin, advance, last_size, glyph.origin());
                    // preserve ranges when scales disagree because one uncertain split shifts
                    // later items
                    let gap = if rise > 1. {
                        Gap::Joined
                    } else {
                        spacing_info.gap(gap, observed, explicit)?
                    };
                    let flush = flushes.as_ref().map_or_else(
                        || (size - last_size).abs() > size * 0.0001,
                        |positions| positions.binary_search(&printable).is_ok(),
                    );
                    let style = changed_in_space || font != last_font || flush;
                    // legacy extraction flushes font changes before testing line breaks
                    let newline = rise > 1. || (gap == Gap::Backward && rise > 0.5);
                    if newline {
                        if style {
                            items.push(vec![None]); // empty end-of-line item
                        }
                    } else if gap == Gap::AtLimit && !style {
                        // retain only the verified prefix because later item numbers diverge
                        return Some(items);
                    } else if gap == Gap::Separate
                        || (style && matches!(gap, Gap::Inline | Gap::AtLimit))
                    {
                        items.push(vec![Some(start), Some(next)]);
                    } else {
                        if gap == Gap::Inline {
                            items.last_mut()?.push(Some(next));
                        }
                        split = style || gap == Gap::Backward || rise > 0.25;
                    }
                }
                if split {
                    items.push(vec![Some(next)]);
                }
                let item = items.last_mut()?;
                if ch.len_utf16() == 2 {
                    item.push(None);
                }
                next += count;
                printable += count;
                changed_in_space = false;
                item.push(Some(next));
                let quad = glyph.quad();
                previous = Some((glyph.origin(), quad.ur - quad.ul, size, font));
            }
        }
    }
    glyphs[next..]
        .iter()
        .all(|g| g.ch.is_whitespace())
        .then_some(items)
}
