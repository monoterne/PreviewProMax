use super::{Event, document::normalized};
use crate::annotations::{Markup, Style};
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
    /// Glyph indices of text runs used only for imported PDF.js selections.
    pub item_starts: Vec<usize>,
}

impl PageText {
    pub(super) fn read(page: &Page) -> Result<Self> {
        let mut text = Self::extract(page)?;
        if !text.glyphs.is_empty() {
            text.item_starts = text.legacy_items(page).unwrap_or_default();
        }
        Ok(text)
    }

    // Preserve font and size changes in a second pass only for displayed
    // pages. This flag forces new lines at each span, so using those lines for
    // copy, Find, and markup rectangles would split words and phrases.
    fn legacy_items(&self, page: &Page) -> Option<Vec<usize>> {
        let spans = page
            .to_text_page(TextPageFlags::CLIP | TextPageFlags::PRESERVE_SPANS)
            .ok()?;
        let mut starts = Vec::new();
        let mut index = 0;
        for block in spans.blocks() {
            for run in block.lines() {
                let start = index;
                for ch in run.chars().filter_map(|glyph| glyph.char()) {
                    if self.glyphs.get(index)?.ch != ch {
                        return None;
                    }
                    index += 1;
                }
                if index > start {
                    starts.push(start);
                }
            }
        }
        (index == self.glyphs.len()).then_some(starts)
    }

    // Extract the same page contents for selection and Find. Annotation
    // appearances belong to the raster and must not shift saved text offsets.
    fn extract(page: &Page) -> Result<Self> {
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
        Ok(Self {
            glyphs,
            item_starts: Vec::new(),
        })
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
    /// MuPDF can group runs differently. Reject offsets outside a run
    /// instead of crossing into unrelated text.
    pub fn legacy_range(
        &self,
        start_item: usize,
        start_offset: usize,
        end_item: usize,
        end_offset: usize,
    ) -> Option<Range<usize>> {
        let index = |item: usize, offset: usize| {
            let first = *self.item_starts.get(item)?;
            let end = self
                .item_starts
                .get(item + 1)
                .copied()
                .unwrap_or(self.glyphs.len());
            let mut remaining = offset;
            let mut cursor = first;
            while remaining != 0 {
                if cursor == end {
                    return None;
                }
                let glyph = self.glyphs.get(cursor)?;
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
        let text = PageText::extract(&page)?;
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

pub(super) enum Output {
    Copy(String),
    Markup(Style, Vec<Markup>),
}

pub(super) struct Selection {
    id: u64,
    pub output: Output,
    next: (usize, usize),
    end: (usize, usize),
}

impl Selection {
    pub fn new(id: u64, a: (usize, usize), b: (usize, usize), output: Output) -> Self {
        Self {
            id,
            output,
            next: a.min(b),
            end: a.max(b),
        }
    }

    pub fn step(&mut self, document: &PdfDocument, page_count: usize) -> Result<bool> {
        let (page, start) = self.next;
        anyhow::ensure!(page > 0 && self.end.0 <= page_count, "Invalid page range");
        let text = PageText::extract(&document.load_page((page - 1) as i32)?)?;
        let last = page == self.end.0;
        let end = if last {
            self.end.1.saturating_add(1).min(text.glyphs.len())
        } else {
            text.glyphs.len()
        };
        if start < end {
            match &mut self.output {
                Output::Copy(value) => {
                    if !value.is_empty() {
                        value.push('\n');
                    }
                    value.push_str(&text.copy(start..end));
                }
                Output::Markup(style, marks) => {
                    let rects = text.rects(start..end);
                    if !rects.is_empty() {
                        marks.push(Markup {
                            page,
                            style: *style,
                            range: Some(start..end),
                            rects,
                            legacy: None,
                        });
                    }
                }
            }
        }
        self.next = (page + 1, 0);
        Ok(last)
    }

    pub fn finish(self, result: Result<bool>) -> Event {
        match (self.output, result) {
            (Output::Copy(value), Ok(_)) => Event::Copied(self.id, value),
            (Output::Markup(_, marks), Ok(_)) => Event::Markup(self.id, marks),
            (Output::Copy(_), Err(error)) => Event::CopyFailed(self.id, error.to_string()),
            (Output::Markup(..), Err(error)) => Event::MarkupFailed(self.id, error.to_string()),
        }
    }
}
