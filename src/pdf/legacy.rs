//! Recover the web viewer's PDF.js text item and UTF-16 boundaries without
//! inserting synthetic characters into MuPDF's Find/copy glyph sequence.
use super::Glyph;
use mupdf::{Page, Point, TextChar, TextPageFlags, WriteMode, pdf::PdfPage};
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
fn em_height(first: &TextChar<'_>, mode: WriteMode, font: Option<FontMetrics>) -> f32 {
    if let (WriteMode::Horizontal, Some(font)) = (mode, font) {
        let quad = first.quad();
        let em = (quad.ul - quad.ll).length() / (font.ascender - font.descender);
        if em.is_finite() && em > 0. {
            return em;
        }
    }
    first.size()
}

// A 120 Tz and a horizontal 1.2 Tm produce identical MuPDF quads, but
// PDF.js divides gaps only by matrix scaling. For anisotropic spans, look
// for corroborating scale factors in MuPDF's decoded page contents. Ignore
// strings and comments, and decline hints from ambiguous or binary content.
struct Scales {
    text: Vec<f32>,
    matrix: Vec<f32>,
}

impl Scales {
    fn read(page: &Page) -> Option<Self> {
        static HINTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?xs-u)
                %[^\r\n]* | \( (?: \\. | [^()\\] )* \)
                | ([+\-.\d]+)\s+Tz\b | ((?:[+\-.\d]+\s+){6})[Tc]m\b
                | ([()]|\bBI\b)",
            )
            .unwrap()
        });
        let contents = PdfPage::try_from(page.clone()).ok()?.contents().ok()??;
        let mut scales = Self {
            text: vec![1.],
            matrix: vec![1.],
        };
        let mut scan = |data: &[u8]| {
            for hit in HINTS.captures_iter(data) {
                if hit.get(3).is_some() {
                    return None;
                }
                let (list, ratio) = if let Some(tz) = hit.get(1) {
                    let percent = str::from_utf8(tz.as_bytes()).ok()?.parse::<f32>().ok()?;
                    (&mut scales.text, percent.abs() / 100.)
                } else if let Some(m) = hit.get(2) {
                    let mut n = str::from_utf8(m.as_bytes())
                        .ok()?
                        .split_ascii_whitespace()
                        .map(|s| s.parse::<f32>().ok());
                    let x = n.next()??.hypot(n.next()??);
                    let y = n.next()??.hypot(n.next()??);
                    (&mut scales.matrix, x / y)
                } else {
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
pub(super) fn spacing(origin: Point, advance: Point, size: f32, next: Point) -> (f32, f32) {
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
    Separate,
}

fn classify(gap: f32, explicit: bool) -> Gap {
    if gap < -0.2 {
        Gap::Backward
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

pub(super) fn offsets(page: &Page, glyphs: &[Glyph]) -> Option<Vec<Vec<Option<usize>>>> {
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
    let scales = OnceCell::new();
    let mut ratios = Vec::new();
    for block in spans.blocks() {
        for run in block.lines() {
            let Some(first) = run.chars().next() else {
                continue;
            };
            let font = first.font().map(|f| FontMetrics {
                ascender: f.ascender(),
                descender: f.descender(),
                bold: f.is_bold(),
                italic: f.is_italic(),
                serif: f.is_serif(),
                monospaced: f.is_monospaced(),
            });
            let size = em_height(&first, run.wmode(), font);
            // For orthogonal axes the squared geometric mean divided by
            // the squared vertical em is the observed width/height ratio.
            let observed = (first.size() / size).powi(2);
            ratios.clear();
            if (observed - 1.).abs() < 0.0001 {
                ratios.push(1.);
            } else if let Some(hints) = scales.get_or_init(|| Scales::read(page)) {
                ratios.extend(hints.matching(observed));
            }
            if ratios.is_empty() {
                ratios.extend([1., observed]);
            }
            for glyph in run.chars() {
                let Some(ch) = glyph.char() else {
                    continue;
                };
                if ch.is_whitespace() {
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
                    let mut gaps = ratios.iter().map(|scale| classify(gap / scale, explicit));
                    let gap = gaps.next()?;
                    // An uncertain split shifts every later item. Leave the
                    // original ranges untouched if plausible scales disagree.
                    if rise <= 1. && gaps.any(|other| other != gap) {
                        return None;
                    }
                    // Allow for rounding when subtracting page coordinates.
                    let style = font != last_font || (size - last_size).abs() > size * 0.0001;
                    // PDF.js 6.5 getTextContent thresholds. A font switch
                    // flushes the old item before processing the line break.
                    let newline = rise > 1. || (gap == Gap::Backward && rise > 0.5);
                    if newline {
                        if style {
                            items.push(vec![None]); // Empty hasEOL item.
                        }
                    } else if gap == Gap::Separate || (style && gap == Gap::Inline) {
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
