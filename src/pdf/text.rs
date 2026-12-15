use super::document::normalized;
use anyhow::Result;
use mupdf::{Page, Rect, TextPageFlags, pdf::PdfDocument};
use std::ops::Range;
use unicode_normalization::char::{canonical_combining_class, decompose_compatible};

#[derive(Clone, Debug)]
pub struct Glyph {
    pub ch: char,
    pub rect: [f32; 4],
    pub line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub glyphs: Vec<Glyph>,
}

impl PageText {
    // Extract the same page contents for selection and Find. Annotation
    // appearances belong to the raster and must not shift saved text offsets.
    pub(super) fn read(page: &Page) -> Result<Self> {
        let bounds = page.bounds()?;
        let text = page.to_text_page(TextPageFlags::CLIP)?;
        let mut glyphs = Vec::new();
        let mut line = 0;
        for block in text.blocks() {
            for row in block.lines() {
                let start = glyphs.len();
                for glyph in row.chars() {
                    if let Some(ch) = glyph.char() {
                        glyphs.push(Glyph {
                            ch,
                            rect: normalized(Rect::from(glyph.quad()), bounds),
                            line,
                        });
                    }
                }
                if glyphs.len() != start {
                    line += 1;
                }
            }
        }
        Ok(Self { glyphs })
    }

    pub fn copy(&self, range: Range<usize>) -> String {
        let mut text = String::new();
        let mut previous = None;
        for glyph in self.glyphs.get(range).unwrap_or_default() {
            if previous.is_some_and(|line| glyph.line != line) {
                text.push('\n');
            }
            text.push(glyph.ch);
            previous = Some(glyph.line);
        }
        text
    }

    pub fn nearest(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let distance = |glyph: &Glyph| {
            let [x0, y0, x1, y1] = glyph.rect;
            (x0 - x).max(x - x1).max(0.).powi(2) + (y0 - y).max(y - y1).max(0.).powi(2)
        };
        self.glyphs
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
            .map(|(index, _)| index)
    }

    pub fn rects(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        self.glyphs
            .get(range)
            .unwrap_or_default()
            .chunk_by(|a, b| a.line == b.line)
            .map(|line| {
                line.iter().fold(line[0].rect, |[x0, y0, x1, y1], glyph| {
                    let [left, top, right, bottom] = glyph.rect;
                    [x0.min(left), y0.min(top), x1.max(right), y1.max(bottom)]
                })
            })
            .filter(|[x0, y0, x1, y1]| x1 > x0 && y1 > y0)
            .collect()
    }

    /// The web viewer saved a PDF.js text item and a DOM UTF-16 offset.
    /// MuPDF can group runs differently. Use its lines as items and reject
    /// offsets outside the line instead of guessing at unrelated text.
    pub fn legacy_range(
        &self,
        start_item: usize,
        start_offset: usize,
        end_item: usize,
        end_offset: usize,
    ) -> Option<Range<usize>> {
        let index = |item: usize, offset: usize| {
            let first = self.glyphs.partition_point(|g| g.line < item);
            if self.glyphs.get(first)?.line != item {
                return None;
            }
            let mut remaining = offset;
            let mut cursor = first;
            while remaining != 0 {
                let glyph = self.glyphs.get(cursor)?;
                if glyph.line != item {
                    return None;
                }
                remaining = remaining.checked_sub(glyph.ch.len_utf16())?;
                cursor += 1;
            }
            Some(cursor)
        };
        let start = index(start_item, start_offset)?;
        let end = index(end_item, end_offset)?;
        (start < end).then_some(start..end)
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub page: usize,
    pub occurrence: usize,
    /// Zero-based glyph indices, including any hyphen at a line break.
    pub range: Range<usize>,
    pub rects: Vec<[f32; 4]>,
    pub snippet: String,
    /// UTF-8 byte range within snippet, for GPUI styled text.
    pub matched: Range<usize>,
}

impl Hit {
    fn new(text: &PageText, page: usize, occurrence: usize, range: Range<usize>) -> Self {
        let start = range.start.saturating_sub(36);
        let end = (range.end + 56).min(text.glyphs.len());
        let mut snippet = if start > 0 {
            String::from("…")
        } else {
            String::new()
        };
        let mut matched = 0..0;
        let mut previous = text.glyphs[start].line;
        for (index, glyph) in text.glyphs.iter().enumerate().take(end).skip(start) {
            if (previous != glyph.line || glyph.ch.is_whitespace()) && !snippet.ends_with(' ') {
                snippet.push(' ');
            }
            if index == range.start {
                matched.start = snippet.len();
            }
            if !glyph.ch.is_whitespace() {
                snippet.push(glyph.ch);
            }
            if index + 1 == range.end {
                matched.end = snippet.len();
            }
            previous = glyph.line;
        }
        if end < text.glyphs.len() {
            snippet.push('…');
        }
        Self {
            page,
            occurrence,
            rects: text.rects(range.clone()),
            range,
            snippet,
            matched,
        }
    }
}

#[derive(Default)]
struct Folded {
    value: String,
    // Source glyph for each UTF-8 byte, including expansions such as ﬁ -> fi.
    source: Vec<usize>,
}

impl Folded {
    fn push(&mut self, ch: char, index: usize) {
        decompose_compatible(ch, |part| {
            // Keep voicing marks and viramas when ignoring accents.
            if matches!(canonical_combining_class(part), 220..=240) {
                return;
            }
            let part = match part {
                '‘'..='‛' => '\'',
                '“'..='‟' => '"',
                '‐' => '-',
                '⁄' => '/',
                c if c.is_whitespace() => {
                    if self.value.ends_with(' ') {
                        return;
                    }
                    ' '
                }
                c => c,
            };
            self.value.extend(part.to_lowercase());
        });
        self.source.resize(self.value.len(), index);
    }

    fn from_page(text: &PageText) -> Self {
        let mut folded = Self::default();
        for (index, glyph) in text.glyphs.iter().enumerate() {
            if index > 0 {
                let previous = &text.glyphs[index - 1];
                if previous.line != glyph.line {
                    match previous.ch {
                        '-' | '‐' | '\u{ad}' => {
                            if index >= 2
                                && text.glyphs[index - 2].ch.is_alphabetic()
                                && glyph.ch.is_alphabetic()
                            {
                                folded.value.pop();
                                folded.source.truncate(folded.value.len());
                            }
                        }
                        // Ideographs and kana normally flow across lines without a space.
                        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' => {}
                        _ => folded.push(' ', index),
                    }
                }
            }
            folded.push(glyph.ch, index);
        }
        folded
    }
}

pub(super) struct Search {
    pub id: u64,
    pub hits: Vec<Hit>,
    pub next_page: usize,
    query: String,
}

impl Search {
    pub fn new(id: u64, query: &str) -> Option<Self> {
        let mut folded = Folded::default();
        for ch in query.trim().chars() {
            folded.push(ch, 0);
        }
        (!folded.value.is_empty()).then_some(Self {
            id,
            hits: Vec::new(),
            next_page: 1,
            query: folded.value,
        })
    }

    pub fn step(&mut self, document: &PdfDocument) -> Result<()> {
        let page = document.load_page((self.next_page - 1) as i32)?;
        let text = PageText::read(&page)?;
        let folded = Folded::from_page(&text);
        for (occurrence, (start, found)) in folded.value.match_indices(&self.query).enumerate() {
            let range = folded.source[start]..folded.source[start + found.len() - 1] + 1;
            self.hits
                .push(Hit::new(&text, self.next_page, occurrence + 1, range));
        }
        self.next_page += 1;
        Ok(())
    }
}

pub(super) struct CopySelection {
    pub id: u64,
    pub value: String,
    next: (usize, usize),
    end: (usize, usize),
}

impl CopySelection {
    pub fn new(id: u64, a: (usize, usize), b: (usize, usize)) -> Self {
        Self {
            id,
            value: String::new(),
            next: a.min(b),
            end: a.max(b),
        }
    }

    pub fn step(&mut self, document: &PdfDocument, page_count: usize) -> Result<bool> {
        let (page, start) = self.next;
        anyhow::ensure!(page > 0 && self.end.0 <= page_count, "Invalid page range");
        let text = PageText::read(&document.load_page((page - 1) as i32)?)?;
        let last = page == self.end.0;
        let end = if last {
            self.end.1.saturating_add(1).min(text.glyphs.len())
        } else {
            text.glyphs.len()
        };
        if start < end {
            if !self.value.is_empty() {
                self.value.push('\n');
            }
            self.value.push_str(&text.copy(start..end));
        }
        self.next = (page + 1, 0);
        Ok(last)
    }
}
