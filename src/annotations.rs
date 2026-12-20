//! Annotations are keyed by PDF fingerprint. Coordinates are fractions of the
//! unrotated page, independent of the current window size, rotation and zoom.
use crate::{
    pdf::{Info, PageText},
    storage::Storage,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ops::Range;

pub const COLORS: [u32; 7] = [
    0xe24b46, 0x23834b, 0x2672d9, 0xd8a600, 0xdf6399, 0x252525, 0xffffff,
];

// Keep the saved swatch IDs shared with drawing tools. Both generations of
// highlighter colors get the same bright paper fills without changing ink.
pub fn highlight_color(color: u32) -> u32 {
    match color {
        0xe24b46 => 0xff615b,
        0x23834b | 0x6ed78f => 0x46f584,
        0x2672d9 | 0x69b4ff => 0x51c4ff,
        0xd8a600 | 0xffdd3d => 0xffed28,
        0xdf6399 | 0xff87b9 => 0xff70bc,
        0x252525 => 0x101114,
        0xffffff => 0xeff2fa,
        _ => color,
    }
}

const HISTORY_LIMIT: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Pencil,
    Rectangle,
    Circle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub page: usize,
    pub kind: Shape,
    pub color: u32,
    pub width: f32,
    pub points: Vec<[f32; 2]>,
}

impl Drawing {
    fn valid(&self) -> bool {
        self.page > 0
            && COLORS.contains(&self.color)
            && (1.0..=12.0).contains(&self.width)
            && (1..=10_000).contains(&self.points.len())
            && self
                .points
                .iter()
                .flatten()
                .all(|n| (0.0..=1.0).contains(n))
    }

    fn hit(&self, point: [f32; 2], size: [f32; 2]) -> bool {
        // The reference eraser uses a non-scaling, generously padded stroke.
        let radius = (self.width / 2. + 5.).max(7.);
        let pixels = |p: [f32; 2]| [p[0] * size[0], p[1] * size[1]];
        let [x, y] = pixels(point);
        let [ax, ay] = pixels(self.points[0]);
        let [bx, by] = pixels(*self.points.get(1).unwrap_or(&self.points[0]));
        match self.kind {
            Shape::Pencil => {
                if (x - ax).hypot(y - ay) <= radius {
                    return true;
                }
                self.points.windows(2).any(|segment| {
                    let [x0, y0] = pixels(segment[0]);
                    let [x1, y1] = pixels(segment[1]);
                    let (dx, dy) = (x1 - x0, y1 - y0);
                    let length2 = dx * dx + dy * dy;
                    let t = if length2 == 0. {
                        0.
                    } else {
                        (((x - x0) * dx + (y - y0) * dy) / length2).clamp(0., 1.)
                    };
                    (x - x0 - t * dx).hypot(y - y0 - t * dy) <= radius
                })
            }
            Shape::Rectangle => {
                (x - x.clamp(ax.min(bx), ax.max(bx))).hypot(y - y.clamp(ay.min(by), ay.max(by)))
                    <= radius
            }
            Shape::Circle => {
                let u = (2. * x - (ax + bx)) / ((bx - ax).abs() + 2. * radius);
                let v = (2. * y - (ay + by)) / ((by - ay).abs() + 2. * radius);
                u * u + v * v <= 1.
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    Highlight(u32),
    #[default]
    Underline,
    Strike,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyRange {
    start_item: usize,
    start_offset: usize,
    end_item: usize,
    end_offset: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Markup {
    pub page: usize,
    pub style: Style,
    pub rects: Vec<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Range<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<LegacyRange>,
}

impl Markup {
    pub fn from_text(page: usize, style: Style, text: &PageText, range: Range<usize>) -> Self {
        let (rects, mut directions): (Vec<_>, Vec<_>) = text.lines(range.clone()).unzip();
        if directions.iter().all(|d| *d == 0) {
            directions.clear();
        }
        Self {
            page,
            style,
            rects,
            directions,
            range: Some(range),
            legacy: None,
        }
    }

    fn resolve_legacy(&mut self, text: &PageText) {
        if let Some(r) = self.legacy
            && let Some(range) =
                text.legacy_range(r.start_item, r.start_offset, r.end_item, r.end_offset)
        {
            *self = Self::from_text(self.page, self.style, text, range);
            self.legacy = Some(r);
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        if self.page != other.page {
            return false;
        }
        if let (Some(a), Some(b)) = (&self.range, &other.range) {
            return a.start < b.end && b.start < a.end;
        }
        self.rects.iter().any(|a| {
            other
                .rects
                .iter()
                .any(|b| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3])
        })
    }
}

/// A page's pending highlights. Only marks from before this edit have indices.
#[derive(Default)]
struct Highlights {
    current: Vec<(Option<usize>, Markup)>,
    incoming: Vec<Markup>,
}

impl Highlights {
    fn replace(
        &mut self,
        item: Markup,
        text: Option<&PageText>,
        removed: &mut Vec<(usize, Markup)>,
    ) -> Result<()> {
        let overlaps: Vec<_> = self
            .current
            .extract_if(.., |(_, old)| {
                old.overlaps(&item)
                    || (text.is_none() && old.legacy.is_some() && old.range.is_none())
            })
            .collect();

        let same_fill = |old: &Markup| match (old.style, item.style) {
            (Style::Highlight(a), Style::Highlight(b)) => highlight_color(a) == highlight_color(b),
            _ => false,
        };
        // Extending a highlight with its own swatch produces one continuous
        // run. Repeating the swatch inside it leaves the undo stack untouched.
        if let [(_, old)] = overlaps.as_slice()
            && same_fill(old)
            && match (&old.range, &item.range) {
                (Some(a), Some(b)) => a.start <= b.start && a.end >= b.end,
                _ => old.rects == item.rects,
            }
        {
            self.current.extend(overlaps);
            return Ok(());
        }
        let mut range = item.range.clone();
        let fragment = |style, range| -> Result<Markup> {
            let text = text.context("missing text for partial highlight")?;
            Ok(Markup::from_text(item.page, style, text, range))
        };
        for (index, old) in overlaps {
            if let (Some(r), Some(selection)) = (&old.range, &mut range) {
                if same_fill(&old) {
                    selection.start = selection.start.min(r.start);
                    selection.end = selection.end.max(r.end);
                } else {
                    for tail in [r.start..selection.start, selection.end..r.end] {
                        if !tail.is_empty() {
                            let mark = fragment(old.style, tail)?;
                            if !mark.rects.is_empty() {
                                self.current.push((None, mark));
                            }
                        }
                    }
                }
            }
            if let Some(i) = index {
                removed.push((i, old));
            }
        }
        let mark = match range {
            Some(r) if item.range.as_ref() != Some(&r) => fragment(item.style, r)?,
            _ => item,
        };
        self.current.push((None, mark));
        Ok(())
    }
}

/// The interior includes all imported marks, even those without geometry.
/// Only partial endpoints need glyph comparisons and possibly PDF.js offsets.
#[derive(Debug)]
pub struct Removal {
    full: Range<usize>,
    partial: Vec<(Markup, Option<PageText>)>,
}

impl Removal {
    pub(crate) fn new(first: usize, last: usize) -> Self {
        Self {
            full: first.saturating_add(1)..last,
            partial: Vec::new(),
        }
    }

    pub(crate) fn endpoint(&mut self, page: usize, text: PageText, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        if range == (0..text.glyphs.len()) {
            self.full.start = self.full.start.min(page);
            self.full.end = self.full.end.max(page + 1);
        } else {
            let span = Markup::from_text(page, Style::default(), &text, range);
            let legacy = (!text.legacy_offsets.is_empty()).then_some(text);
            self.partial.push((span, legacy));
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Layers {
    drawings: Vec<Drawing>,
    markup: Vec<Markup>,
}

impl Layers {
    fn decode(data: &str) -> Result<Self> {
        let layers: Self = serde_json::from_str(data)?;
        ensure!(
            layers.drawings.iter().all(Drawing::valid),
            "invalid saved drawing"
        );
        Ok(layers)
    }

    pub fn legacy_candidate(storage: &Storage, info: &Info) -> Result<Option<(Self, i64)>> {
        let Some((data, revision)) =
            storage.legacy_edits(&info.fingerprint, info.legacy_fingerprint.as_deref())?
        else {
            return Ok(None);
        };
        let layers = Self::decode(&data)?;
        Ok(
            (!layers.drawings.is_empty() || !layers.markup.is_empty())
                .then_some((layers, revision)),
        )
    }

    pub fn resolve_import(
        self,
        storage: &Storage,
        key: &str,
        revision: i64,
        copy: bool,
    ) -> Result<()> {
        if revision == 0 {
            let layers = if copy { self } else { Self::default() };
            return layers.save_copy(storage, key);
        }
        if !copy {
            return storage.resolve_import(key, revision, None);
        }
        let (_, data) = storage
            .read_edits(key, 0)?
            .context("missing native annotations")?;
        let current = Self::decode(&data)?;
        let mut combined = self;
        combined.drawings.extend(current.drawings);
        combined.markup.extend(current.markup);
        storage.resolve_import(key, revision, Some(&serde_json::to_string(&combined)?))
    }

    fn save_copy(&self, storage: &Storage, key: &str) -> Result<()> {
        // Revision zero prevents a late decision from overwriting edits in another window.
        storage.write_edits(key, 0, &serde_json::to_string(self)?)
    }
}

// Keep only the changed strokes/ranges in history. Indices let undo put an
// erased stroke back in its original stacking order.
enum Edit {
    Drawing {
        index: usize,
        drawing: Drawing,
        adding: bool,
    },
    Markup {
        removed: Vec<(usize, Markup)>,
        added: Vec<Markup>,
    },
}

impl Edit {
    fn apply(&self, layers: &mut Layers, undo: bool) {
        match self {
            Edit::Drawing {
                index,
                drawing,
                adding,
            } => {
                if *adding != undo {
                    layers.drawings.insert(*index, drawing.clone());
                } else {
                    layers.drawings.remove(*index);
                }
            }
            Edit::Markup { removed, added } => {
                if undo {
                    layers.markup.truncate(layers.markup.len() - added.len());
                    for (i, mark) in removed {
                        layers.markup.insert(*i, mark.clone());
                    }
                } else {
                    for (i, _) in removed.iter().rev() {
                        layers.markup.remove(*i);
                    }
                    layers.markup.extend_from_slice(added);
                }
            }
        }
    }
}

pub struct Annotations {
    storage: Storage,
    key: String,
    revision: i64,
    layers: Layers,
    // Keep imported pages registered even while their marks are cleared.
    // Undo can restore them in a different tab, or in another window.
    legacy_pages: HashSet<usize>,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
}

impl Annotations {
    pub fn open(storage: &Storage, fingerprint: &str) -> Result<Self> {
        ensure!(!fingerprint.is_empty(), "missing PDF fingerprint");
        let mut annotations = Self {
            storage: storage.clone(),
            key: fingerprint.to_owned(),
            revision: 0,
            layers: Layers::default(),
            legacy_pages: HashSet::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
        };
        annotations.sync()?;
        Ok(annotations)
    }

    pub fn drawings(&self) -> &[Drawing] {
        &self.layers.drawings
    }
    pub fn markup(&self) -> &[Markup] {
        &self.layers.markup
    }
    pub fn legacy_pages(&self) -> &HashSet<usize> {
        &self.legacy_pages
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn sync(&mut self) -> Result<bool> {
        let Some((revision, data)) = self.storage.read_edits(&self.key, self.revision)? else {
            return Ok(false);
        };
        let mut layers = Layers::decode(&data)?;
        // Another window might not have extracted text for this page yet.
        for mark in &mut layers.markup {
            if mark.legacy.is_none() {
                continue;
            }
            self.legacy_pages.insert(mark.page);
            if mark.rects.is_empty()
                && let Some(old) = self
                    .markup()
                    .iter()
                    .find(|old| old.page == mark.page && old.legacy == mark.legacy)
            {
                mark.rects.clone_from(&old.rects);
                mark.directions.clone_from(&old.directions);
                mark.range.clone_from(&old.range);
            }
        }
        self.layers = layers;
        self.revision = revision;
        self.undo.clear();
        self.redo.clear();
        Ok(true)
    }

    /// Keep the original PDF.js item indices even when extraction fails. A
    /// subsequent load can resolve them without overwriting the old profile.
    pub fn resolve_legacy(&mut self, page: usize, text: &PageText) {
        for mark in &mut self.layers.markup {
            if mark.page == page {
                mark.resolve_legacy(text);
            }
        }
    }

    pub fn draw(&mut self, mut drawing: Drawing) -> Result<bool> {
        ensure!(drawing.valid(), "invalid drawing");
        let distance = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        if drawing.kind == Shape::Pencil {
            drawing.points.dedup_by(|a, b| distance(*a, *b) <= 0.0005);
        } else if drawing.points.len() < 2 || distance(drawing.points[0], drawing.points[1]) < 0.002
        {
            // A click is a dot for pencil only.
            return Ok(false);
        }
        self.sync()?;
        self.record(Edit::Drawing {
            index: self.drawings().len(),
            drawing,
            adding: true,
        })
    }

    pub fn erase(&mut self, page: usize, point: [f32; 2], page_size: [f32; 2]) -> Result<bool> {
        self.sync()?;
        let Some(i) = self
            .drawings()
            .iter()
            .rposition(|d| d.page == page && d.hit(point, page_size))
        else {
            return Ok(false);
        };
        self.record(Edit::Drawing {
            index: i,
            drawing: self.drawings()[i].clone(),
            adding: false,
        })
    }

    pub fn mark(&mut self, items: Vec<Markup>) -> Result<bool> {
        self.mark_with_text(items, |_| None)
    }

    /// The selection worker supplies glyphs for partial pages only. A complete
    /// page replaces all its highlights, including unresolved imported ones.
    pub fn mark_with_text<'a>(
        &mut self,
        items: Vec<Markup>,
        partial: impl Fn(usize) -> Option<&'a PageText>,
    ) -> Result<bool> {
        ensure!(
            items.iter().all(|m| m.page > 0
                && !m.rects.is_empty()
                && m.rects.iter().flatten().all(|n| n.is_finite())),
            "invalid markup"
        );
        self.sync()?;
        let mut removed = Vec::new();
        let mut added = Vec::new();
        let mut pages = BTreeMap::new();
        for item in items {
            if matches!(item.style, Style::Highlight(_)) {
                pages
                    .entry(item.page)
                    .or_insert_with(Highlights::default)
                    .incoming
                    .push(item);
            } else {
                added.push(item);
            }
        }
        // Work only on affected pages. A single undo restores every original
        // range in its old position, including any imported selection offsets.
        for (i, old) in self.layers.markup.iter_mut().enumerate() {
            if matches!(old.style, Style::Highlight(_))
                && let Some(page) = pages.get_mut(&old.page)
            {
                if let Some(text) = partial(old.page) {
                    old.resolve_legacy(text);
                }
                page.current.push((Some(i), old.clone()));
            }
        }
        for (page, mut highlights) in pages {
            let text = partial(page);
            for item in std::mem::take(&mut highlights.incoming) {
                highlights.replace(item, text, &mut removed)?;
            }
            added.extend(
                highlights
                    .current
                    .into_iter()
                    .filter_map(|(i, m)| i.is_none().then_some(m)),
            );
        }
        if added.is_empty() {
            return Ok(false);
        }
        removed.sort_unstable_by_key(|(i, _)| *i);
        self.record(Edit::Markup { removed, added })
    }

    pub fn remove(&mut self, selection: &[Markup]) -> Result<bool> {
        self.sync()?;
        self.remove_matching(|mark| selection.iter().any(|s| mark.overlaps(s)))
    }

    pub fn remove_pages(&mut self, selection: Removal) -> Result<bool> {
        self.sync()?;
        for (span, text) in &selection.partial {
            if let Some(text) = text {
                self.resolve_legacy(span.page, text);
            }
        }
        self.remove_matching(|mark| {
            selection.full.contains(&mark.page)
                || selection.partial.iter().any(|(s, _)| mark.overlaps(s))
        })
    }

    /// Select All covers old text marks even when their page has never been displayed.
    pub fn remove_all(&mut self) -> Result<bool> {
        self.sync()?;
        self.remove_matching(|_| true)
    }

    fn remove_matching(&mut self, matches: impl Fn(&Markup) -> bool) -> Result<bool> {
        let removed: Vec<_> = self
            .markup()
            .iter()
            .enumerate()
            .filter(|(_, m)| matches(m))
            .map(|(i, m)| (i, m.clone()))
            .collect();
        if removed.is_empty() {
            return Ok(false);
        }
        self.record(Edit::Markup {
            removed,
            added: Vec::new(),
        })
    }

    fn apply(&mut self, edit: &Edit, undo: bool) -> Result<()> {
        edit.apply(&mut self.layers, undo);
        let persist = || {
            self.storage.write_edits(
                &self.key,
                self.revision,
                &serde_json::to_string(&self.layers)?,
            )
        };
        if let Err(error) = persist() {
            edit.apply(&mut self.layers, !undo);
            return Err(error);
        }
        self.revision += 1;
        Ok(())
    }

    fn record(&mut self, edit: Edit) -> Result<bool> {
        self.apply(&edit, false)?;
        self.redo.clear();
        self.undo.push_back(edit);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
        Ok(true)
    }

    pub fn undo(&mut self) -> Result<bool> {
        self.undo_with_text(|_| None)
    }

    /// An imported mark can miss the page's text event while it is cleared.
    /// Resolve just the restored marks before saving the undo.
    pub fn undo_with_text<'a>(
        &mut self,
        loaded: impl Fn(usize) -> Option<&'a PageText>,
    ) -> Result<bool> {
        self.sync()?;
        let Some(mut edit) = self.undo.pop_back() else {
            return Ok(false);
        };
        if let Edit::Markup { removed, .. } = &mut edit {
            for (_, mark) in removed {
                if mark.rects.is_empty()
                    && let Some(text) = loaded(mark.page)
                {
                    mark.resolve_legacy(text);
                }
            }
        }
        if let Err(error) = self.apply(&edit, true) {
            self.undo.push_back(edit);
            return Err(error);
        }
        self.redo.push(edit);
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool> {
        self.sync()?;
        let Some(edit) = self.redo.pop() else {
            return Ok(false);
        };
        if let Err(error) = self.apply(&edit, false) {
            self.redo.push(edit);
            return Err(error);
        }
        self.undo.push_back(edit);
        Ok(true)
    }
}

mod legacy;
#[cfg(test)]
mod tests;
