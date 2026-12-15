use super::{Event, document::normalized};
use crate::annotations::{Markup, Style};
use anyhow::Result;
use mupdf::{Page, Rect, TextPageFlags, pdf::PdfDocument};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};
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
    /// PDF.js item then DOM UTF-16 boundary to glyph index, only on pages
    /// with imported markup. No valid index exists inside a surrogate pair.
    pub legacy_offsets: Vec<Vec<Option<usize>>>,
}

impl PageText {
    pub(super) fn read(page: &Page, legacy: bool) -> Result<Self> {
        let mut text = Self::extract(page)?;
        if legacy && !text.glyphs.is_empty() {
            text.legacy_offsets = super::legacy::offsets(page, &text.glyphs).unwrap_or_default();
        }
        Ok(text)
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
            legacy_offsets: Vec::new(),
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
        let index = |item: usize, offset: usize| *self.legacy_offsets.get(item)?.get(offset)?;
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
    fn normalize(value: &mut String, ch: char) {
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
                    if value.ends_with(' ') {
                        return;
                    }
                    ' '
                }
                c => c,
            };
            value.extend(part.to_lowercase());
        });
    }

    fn push(&mut self, ch: char, index: usize) {
        Self::normalize(&mut self.value, ch);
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

// PDF.js allows extra spaces around a run of punctuation or an individual
// + ^ $ |. Keep the query literal and record only the optional break points,
// so even a long pasted query never becomes a user-supplied regex.
struct Query {
    value: String,
    breaks: Vec<usize>,
}

impl Query {
    fn new(query: &str) -> Option<Self> {
        static PUNCTUATION: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[+^$|]|\p{P}+").unwrap());
        let mut value = String::new();
        for ch in query.trim().chars() {
            Folded::normalize(&mut value, ch);
        }
        if value.is_empty() {
            return None;
        }
        let mut breaks = Vec::new();
        let mut allow_space = |edge: usize| {
            if edge > 0
                && edge < value.len()
                && breaks.last() != Some(&edge)
                && !value[..edge].ends_with(' ')
                && !value[edge..].starts_with(' ')
            {
                breaks.push(edge);
            }
        };
        for mark in PUNCTUATION.find_iter(&value) {
            // PDF.js treats repeated copies of the opening or closing
            // punctuation like the edge token itself, e.g. "!a!".
            let opening = value.starts_with(mark.as_str());
            if !opening {
                allow_space(mark.start());
            }
            if opening || !value.ends_with(mark.as_str()) {
                allow_space(mark.end());
            }
        }
        Some(Self { value, breaks })
    }

    fn matches(&self, text: &str, mut emit: impl FnMut(Range<usize>)) {
        if text.len() < self.value.len() {
            return;
        }
        if self.breaks.is_empty() || !text.contains(' ') {
            for (start, found) in text.match_indices(&self.value) {
                emit(start..start + found.len());
            }
            return;
        }
        let first = self.breaks[0];
        let prefix = &self.value[..first];
        let mut cursor = 0;
        'candidate: while text.len() - cursor >= self.value.len() {
            let Some(offset) = text[cursor..].find(prefix) else {
                break;
            };
            let start = cursor + offset;
            let mut rest = &text[start + first..];
            for (i, &from) in self.breaks.iter().enumerate() {
                let to = self.breaks.get(i + 1).copied().unwrap_or(self.value.len());
                // Folded collapses whitespace to a single ASCII space.
                rest = rest.strip_prefix(' ').unwrap_or(rest);
                let Some(tail) = rest.strip_prefix(&self.value[from..to]) else {
                    // A later candidate can overlap a failed prefix.
                    cursor = start + prefix.chars().next().unwrap().len_utf8();
                    continue 'candidate;
                };
                rest = tail;
            }
            cursor = text.len() - rest.len();
            emit(start..cursor);
        }
    }
}

pub(super) struct Search {
    pub id: u64,
    pub hits: Vec<Hit>,
    pub next_page: usize,
    query: Query,
}

impl Search {
    pub fn new(id: u64, query: &str) -> Option<Self> {
        Some(Self {
            id,
            hits: Vec::new(),
            next_page: 1,
            query: Query::new(query)?,
        })
    }

    pub fn step(&mut self, document: &PdfDocument) -> Result<()> {
        let page = document.load_page((self.next_page - 1) as i32)?;
        let text = PageText::extract(&page)?;
        let folded = Folded::from_page(&text);
        let mut occurrence = 0;
        self.query.matches(&folded.value, |matched| {
            let range = folded.source[matched.start]..folded.source[matched.end - 1] + 1;
            occurrence += 1;
            self.hits
                .push(Hit::new(&text, self.next_page, occurrence, range));
        });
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
