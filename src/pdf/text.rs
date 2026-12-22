use super::{Event, MarkupResult, document::normalized};
use crate::annotations::{Markup, Removal, Style};
use anyhow::Result;
use mupdf::{Page, Point, Quad, Rect, TextCharFlags, TextPageFlags, pdf::PdfDocument};
use regex::Regex;
use std::{collections::HashMap, ops::Range, sync::LazyLock};
use unicode_normalization::{
    UnicodeNormalization,
    char::{decompose_compatible, is_combining_mark},
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug)]
pub struct Glyph {
    pub ch: char,
    // preserve glyph indices because positioning gaps can separate words without adding
    // characters
    pub(crate) space_before: bool,
    // index explicit and generated blanks even when legacy extraction treats them as tracking
    pub(crate) suppressed: bool,
    pub rect: [f32; 4],
    pub line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub glyphs: Vec<Glyph>,
    /// clockwise line orientation including page rotation
    pub(crate) directions: Vec<u16>,
    /// map imported item and utf-16 boundaries to glyphs, excluding surrogate interiors
    pub legacy_offsets: Vec<Vec<Option<usize>>>,
}

// split the first letter's ligature advance along the baseline for rotated hit testing
fn letter_quad(quad: &Quad, i: usize, count: usize) -> Quad {
    let edge = |from: Point, to: Point, index: usize| {
        let t = index as f32 / count as f32;
        Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
    };
    Quad::new(
        edge(quad.ul, quad.ur, i),
        edge(quad.ul, quad.ur, i + 1),
        edge(quad.ll, quad.lr, i),
        edge(quad.ll, quad.lr, i + 1),
    )
}

impl PageText {
    pub(super) fn read(page: &Page, legacy: bool) -> Result<Self> {
        let mut spacing = super::legacy::Spacing::new(page, legacy);
        let mut text = Self::extract(page, &mut spacing)?;
        if legacy && !text.glyphs.is_empty() {
            text.legacy_offsets =
                super::legacy::offsets(page, &text.glyphs, &mut spacing).unwrap_or_default();
        }
        Ok(text)
    }

    // exclude annotation appearances from selection and search to preserve saved offsets
    fn extract(page: &Page, spacing: &mut super::legacy::Spacing<'_>) -> Result<Self> {
        let bounds = page.bounds()?;
        let text = page.to_text_page(TextPageFlags::CLIP)?;
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut directions = Vec::new();
        for block in text.blocks() {
            for row in block.lines() {
                let line = directions.len();
                let mut previous = None;
                let mut spaces = 0;
                let mut chars = row
                    .chars()
                    .filter_map(|glyph| {
                        let ch = glyph.char()?;
                        let quad = glyph.quad();
                        Some((glyph, ch, quad))
                    })
                    .peekable();
                while let Some((glyph, ch, quad)) = chars.next() {
                    if line == directions.len() {
                        // the top-to-bottom edge also works for zero-width glyphs
                        let down = quad.ll - quad.ul;
                        directions.push(if down.x.abs() > down.y.abs() {
                            if down.x < 0. { 90 } else { 270 }
                        } else if down.y < 0. {
                            180
                        } else {
                            0
                        });
                    }
                    let mut space_before = false;
                    if ch.is_whitespace() {
                        if !glyph.flags().contains(TextCharFlags::SYNTHETIC) {
                            spaces += 1;
                        }
                    } else {
                        if let Some((prev, start)) = previous.take()
                            && let Some(split) =
                                spacing.word_gap(&prev, &glyph, row.wmode(), spaces == 1)
                        {
                            space_before = split && start == glyphs.len();
                            for (i, blank) in glyphs[start..].iter_mut().enumerate() {
                                blank.suppressed = !split || i > 0;
                            }
                        }
                    }
                    let start = glyphs.len();
                    let mut add = |ch, space_before| {
                        glyphs.push(Glyph {
                            ch,
                            space_before,
                            suppressed: false,
                            rect: [0.; 4],
                            line,
                        })
                    };
                    add(ch, space_before);
                    if !ch.is_whitespace() {
                        while let Some((_, letter, _)) = chars.next_if(|(_, c, q)| {
                            !c.is_whitespace() && q.ul == q.ur && q.ul == quad.ur
                        }) {
                            add(letter, false);
                        }
                        previous = Some((glyph, glyphs.len()));
                        spaces = 0;
                    }
                    let cluster = &mut glyphs[start..];
                    let count = cluster.len();
                    if count == 1 {
                        cluster[0].rect = normalized(Rect::from(quad), bounds);
                    } else {
                        for (i, glyph) in cluster.iter_mut().enumerate() {
                            glyph.rect =
                                normalized(Rect::from(letter_quad(&quad, i, count)), bounds);
                        }
                    }
                }
            }
        }
        Ok(Self {
            glyphs,
            directions,
            legacy_offsets: Vec::new(),
        })
    }

    pub fn copy(&self, range: Range<usize>) -> String {
        let mut text = String::new();
        let mut previous = None;
        for glyph in self.glyphs.get(range).unwrap_or_default() {
            if glyph.suppressed {
                continue;
            }
            if previous.is_some_and(|line| glyph.line != line) {
                text.push('\n');
            } else if previous.is_some() && glyph.space_before {
                text.push(' ');
            }
            text.push(glyph.ch);
            previous = Some(glyph.line);
        }
        text
    }

    pub fn word_at(&self, index: usize) -> Range<usize> {
        let Some(hit) = self.glyphs.get(index) else {
            return 0..0;
        };
        let start = self.glyphs.partition_point(|g| g.line < hit.line);
        let mut line = String::new();
        let mut positions = Vec::new();
        let mut cursor = 0;
        for (i, glyph) in self
            .glyphs
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, g)| g.line == hit.line)
        {
            if glyph.suppressed {
                continue;
            }
            if glyph.space_before {
                line.push(' ');
            }
            if i <= index {
                cursor = line.len();
            }
            positions.push((line.len(), i));
            line.push(glyph.ch);
        }
        // convert segmentation byte offsets to saved glyph indices
        for (offset, word) in line.split_word_bound_indices() {
            let end = offset + word.len();
            if (offset..end).contains(&cursor) {
                let first = positions.partition_point(|&(byte, _)| byte < offset);
                let past = positions.partition_point(|&(byte, _)| byte < end);
                if first < past {
                    return positions[first].1..positions[past - 1].1 + 1;
                }
            }
        }
        index..index + 1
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
        self.lines(range).map(|(rect, _)| rect).collect()
    }

    pub(crate) fn lines(&self, range: Range<usize>) -> impl Iterator<Item = ([f32; 4], u16)> {
        self.glyphs
            .get(range)
            .unwrap_or_default()
            .chunk_by(|a, b| a.line == b.line)
            .map(|line| {
                let rect = line.iter().fold(line[0].rect, |[x0, y0, x1, y1], glyph| {
                    let [left, top, right, bottom] = glyph.rect;
                    [x0.min(left), y0.min(top), x1.max(right), y1.max(bottom)]
                });
                (
                    rect,
                    self.directions
                        .get(line[0].line)
                        .copied()
                        .unwrap_or_default(),
                )
            })
            .filter(|([x0, y0, x1, y1], _)| x1 > x0 && y1 > y0)
    }

    /// reject legacy utf-16 offsets outside their item because mupdf may regroup runs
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
    /// zero-based glyph indices, including any hyphen at a line break
    pub range: Range<usize>,
    pub rects: Vec<[f32; 4]>,
    pub snippet: String,
    /// utf-8 byte range within snippet, for gpui styled text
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
            if glyph.suppressed {
                continue;
            }
            if (previous != glyph.line
                || (index > start && glyph.space_before)
                || glyph.ch.is_whitespace())
                && !snippet.ends_with(' ')
            {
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
    // source glyph for each utf-8 byte, including expansions such as ﬁ -> fi
    source: Vec<usize>,
}

// preserve kana voicing marks, viramas and tibetan vowels even in accent-insensitive search
fn ignored_mark(ch: char) -> bool {
    const SIGNIFICANT: &[u32] = &[
        0x094d, 0x09cd, 0x0a4d, 0x0acd, 0x0b4d, 0x0bcd, 0x0c4d, 0x0c56, 0x0ccd, 0x0d3b, 0x0d3c,
        0x0d4d, 0x0dca, 0x0e3a, 0x0eba, 0x0f71, 0x0f72, 0x0f74, 0x0f7a, 0x0f7b, 0x0f7c, 0x0f7d,
        0x0f80, 0x0f84, 0x1039, 0x103a, 0x1714, 0x1734, 0x17d2, 0x1a60, 0x1b44, 0x1baa, 0x1bab,
        0x1bf2, 0x1bf3, 0x2d7f, 0x3099, 0x309a, 0xa806, 0xa82c, 0xa8c4, 0xa953, 0xa9c0, 0xaaf6,
        0xabed,
    ];
    !ch.is_ascii() && is_combining_mark(ch) && !SIGNIFICANT.contains(&(ch as u32))
}

// detect lowercase-to-uppercase compounds before folding and treat combining marks before
// dashes as continuations
fn broken_word(before: char, after: char) -> bool {
    let before = before.nfd().last().unwrap_or(before);
    is_combining_mark(before)
        || (before.is_lowercase() && after.is_lowercase())
        || (before.is_uppercase() && after.is_alphabetic())
}

impl Folded {
    fn normalize(value: &mut String, ch: char) {
        decompose_compatible(ch, |part| {
            if ignored_mark(part) {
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
        let mut previous: Option<&Glyph> = None;
        let mut before = None;
        let mut blank = None;
        for (index, glyph) in text.glyphs.iter().enumerate() {
            if glyph.suppressed {
                continue;
            }
            // wait for the next letter to distinguish word gaps from line padding
            if glyph.ch.is_whitespace() {
                blank.get_or_insert(index);
                continue;
            }
            if let Some(prev) = previous {
                if prev.line != glyph.line {
                    match prev.ch {
                        '-' => {
                            if before.is_some_and(|c| broken_word(c, glyph.ch)) {
                                folded.value.pop();
                                folded.source.truncate(folded.value.len());
                            }
                        }
                        // ideographs and kana normally flow across lines without a space
                        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' => {}
                        _ => folded.push(' ', index),
                    }
                    before = None;
                } else if blank.is_some() || glyph.space_before {
                    folded.push(' ', blank.unwrap_or(index));
                    before = None;
                } else {
                    before = Some(prev.ch);
                }
            }
            blank = None;
            previous = Some(glyph);
            folded.push(glyph.ch, index);
        }
        folded
    }
}

// record optional spaces around punctuation runs and single + ^ $
//  symbols while keeping queries literal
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
            // treat repeated opening or closing punctuation as the same edge token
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
                // collapse whitespace to one ascii space
                rest = rest.strip_prefix(' ').unwrap_or(rest);
                let Some(tail) = rest.strip_prefix(&self.value[from..to]) else {
                    // a later candidate can overlap a failed prefix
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
        let text = PageText::read(&page, false)?;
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
    Markup(Style, Vec<Markup>, HashMap<usize, PageText>),
    Remove(Removal),
}

pub(super) struct Selection {
    id: u64,
    pub output: Output,
    pub(super) next: (usize, usize),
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

    pub fn step(
        &mut self,
        document: &PdfDocument,
        page_count: usize,
        imported: bool,
    ) -> Result<bool> {
        let (page, start) = self.next;
        anyhow::ensure!(page > 0 && self.end.0 <= page_count, "Invalid page range");
        let last = page == self.end.0;
        let legacy = imported
            && (matches!(self.output, Output::Remove(_))
                || ((start > 0 || last)
                    && matches!(self.output, Output::Markup(Style::Highlight(_), ..))));
        let text = PageText::read(&document.load_page((page - 1) as i32)?, legacy)?;
        let end = if last {
            self.end.1.saturating_add(1).min(text.glyphs.len())
        } else {
            text.glyphs.len()
        };
        self.next = (page + 1, 0);
        match &mut self.output {
            Output::Remove(removal) => {
                removal.endpoint(page, text, start..end);
                self.next = (self.end.0, 0);
            }
            _ if start >= end => {}
            Output::Copy(value) => {
                if !value.is_empty() {
                    value.push('\n');
                }
                value.push_str(&text.copy(start..end));
            }
            Output::Markup(style, marks, partial) => {
                let mark = Markup::from_text(page, *style, &text, start..end);
                if !mark.rects.is_empty() {
                    marks.push(mark);
                    // only the two partial ends can split an existing highlight
                    if matches!(style, Style::Highlight(_))
                        && (start > 0 || end < text.glyphs.len())
                    {
                        partial.insert(page, text);
                    }
                }
            }
        }
        Ok(last)
    }

    pub fn finish(self, result: Result<bool>) -> Event {
        match (self.output, result) {
            (Output::Copy(value), Ok(_)) => Event::Copied(self.id, value),
            (Output::Markup(_, marks, partial), Ok(_)) => {
                Event::Markup(self.id, MarkupResult::Add(marks, partial))
            }
            (Output::Remove(removal), Ok(_)) => {
                Event::Markup(self.id, MarkupResult::Remove(removal))
            }
            (Output::Copy(_), Err(error)) => Event::CopyFailed(self.id, error.to_string()),
            (Output::Markup(..) | Output::Remove(..), Err(error)) => {
                Event::MarkupFailed(self.id, error.to_string())
            }
        }
    }
}
