//! Recover the web viewer's PDF.js text item and UTF-16 boundaries without
//! inserting synthetic characters into MuPDF's Find/copy glyph sequence.
use super::Glyph;
use mupdf::{Page, Point, TextChar, TextPageFlags, WriteMode};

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
            TextPageFlags::CLIP | TextPageFlags::PRESERVE_SPANS | TextPageFlags::PRESERVE_LIGATURES,
        )
        .ok()?;
    let mut items: Vec<Vec<Option<usize>>> = Vec::new();
    let mut previous = None;
    let mut next = 0;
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
            for glyph in run.chars() {
                let Some(ch) = glyph.char().filter(|ch| !ch.is_whitespace()) else {
                    continue;
                };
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
                    // Allow for rounding when subtracting page coordinates.
                    let style = font != last_font || (size - last_size).abs() > size * 0.0001;
                    // PDF.js 6.5 getTextContent thresholds. A font switch
                    // flushes the old item before processing the line break.
                    let newline = rise > 1. || (gap < -0.2 && rise > 0.5);
                    if newline {
                        if style {
                            items.push(vec![None]); // Empty hasEOL item.
                        }
                    } else if gap > 0.6 || (style && gap > 0.102) {
                        items.push(vec![Some(start), Some(next)]);
                    } else {
                        if gap > 0.102 {
                            items.last_mut()?.push(Some(next));
                        }
                        split = style || gap < -0.2 || rise > 0.25;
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
