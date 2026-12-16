//! Recover the web viewer's PDF.js text item and UTF-16 boundaries without
//! inserting synthetic characters into MuPDF's Find/copy glyph sequence.
use super::Glyph;
use mupdf::{
    Font, Page, Point, TextChar, TextPageFlags, WriteMode,
    pdf::{PdfObject, PdfPage},
};
use regex::bytes::Regex;
use std::{cell::OnceCell, sync::LazyLock};

// A change in paint color or a new text object alone does not split a PDF.js
// item. Compare font metrics at MuPDF span boundaries. The font-name API
// assumes UTF-8, which an embedded font's name need not be.
#[derive(Clone, Copy, PartialEq)]
struct FontMetrics {
    ascender: f32,
    descender: f32,
    bold: bool,
    italic: bool,
    serif: bool,
    monospaced: bool,
}

// MuPDF's size is the geometric mean of the text matrix scales. Changing
// horizontal scaling (Tz) therefore changes size without changing the PDF.js
// font size. Recover the vertical em from the span's ascender/descender quad.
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

// A 120 Tz and a horizontal 1.2 Tm produce identical MuPDF quads, but
// PDF.js divides gaps only by matrix scaling. For anisotropic spans, look
// for corroborating scale factors in MuPDF's decoded page contents. Never
// interpret operators inside strings, names or comments.
struct Scales {
    text: Vec<f32>,
    matrix: Vec<f32>,
    items: Option<ItemHints>,
    requires_alignment: bool,
}

// MuPDF has already combined Tf and Tm by the time we see the quads.
// Only trust operator positions when the entire sequence of decoded string
// characters agrees with MuPDF. Blanks are positioned separately below.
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
            // Let MuPDF handle hex digits, octal escapes and continuations.
            // Borrow ordinary literals without a per-string allocation.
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

// Skip a single PDF literal, including nested and escaped parentheses.
// Bound nesting without recursion and let MuPDF decode the string itself.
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
                    // Bound comparisons on graphics-heavy pages with many
                    // unrelated cm transforms. Do not retain partial hints.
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

// Project the distance from the previous glyph's end to the next origin
// onto the baseline and its normal, in ems. Page rotation cancels out.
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
        // Rounded MuPDF coordinates cannot determine which side of the
        // PDF.js item limit the original double-precision position fell on.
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

// Shared by Copy, Find and the optional PDF.js offset pass. Do not decode
// page contents for ordinary text or fetch font metrics between touching
// glyphs. Reuse the scale candidates across gaps in the same span.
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
        // A Tm between the two glyphs updates the horizontal advance scale
        // before PDF.js measures the gap against the preceding text item.
        let current = if next.size() == previous.size() {
            scale
        } else {
            next.size() / em_height(next, mode, next.font().as_ref())
        };
        // Squaring the geometric mean divided by the vertical em gives the
        // observed width/height ratio for orthogonal axes.
        let gap = self.gap(gap * scale, current * current, explicit)?;
        Some(matches!(gap, Gap::Inline | Gap::AtLimit | Gap::Separate))
    }
}

// PDF.js disabled normalization for the text layer. MuPDF expands these
// presentation ligatures in the text used for selection and Find.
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
    // Geometry alone cannot identify marked-content boundaries or tell a
    // font change from a transform. Preserve the original ranges if the
    // stream cannot be inspected or those positions cannot be verified.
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
                // PDF.js reconstructs spaces from the gap between printable
                // glyphs. MuPDF may retain several, add one or omit it.
                let start = next;
                while glyphs.get(next)?.ch.is_whitespace() {
                    next += 1;
                }
                let count = source_length(ch, &glyphs[next..])?;

                let mut split = true;
                if let Some((origin, advance, last_size, last_font)) = previous {
                    let (gap, rise) = spacing(origin, advance, last_size, glyph.origin());
                    // An uncertain split shifts every later item. Leave the
                    // original ranges untouched if plausible scales disagree.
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
                    // PDF.js 6.5 getTextContent thresholds. A font switch
                    // flushes the old item before processing the line break.
                    let newline = rise > 1. || (gap == Gap::Backward && rise > 0.5);
                    if newline {
                        if style {
                            items.push(vec![None]); // Empty hasEOL item.
                        }
                    } else if gap == Gap::AtLimit && !style {
                        // Keep the verified prefix. Either interpretation
                        // separates the words but later item numbers differ.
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
