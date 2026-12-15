use crate::storage::SavedTab;
use std::ops::Range;

pub fn rotate([x, y]: [f32; 2], degrees: u16) -> [f32; 2] {
    match degrees % 360 {
        90 => [1. - y, x],
        180 => [1. - x, 1. - y],
        270 => [y, 1. - x],
        _ => [x, y],
    }
}
fn oriented([w, h]: [f32; 2], degrees: u16) -> [f32; 2] {
    if degrees.is_multiple_of(180) {
        [w, h]
    } else {
        [h, w]
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn at(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [self.x + x * self.w, self.y + y * self.h]
    }
    pub fn relative(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [(x - self.x) / self.w, (y - self.y) / self.h]
    }
}

// The web viewer tracks the page one third of the way down the viewport.
// Keep links and Find aligned with that same point during the next scroll.
const ACTIVE_PAGE_OFFSET: f32 = 0.32;

#[derive(Default)]
pub struct Layout {
    pages: Vec<Rect>,
    pub viewport: [f32; 2],
    max: [f32; 2],
    zoom: f32,
    rotation: u16,
}
impl Layout {
    pub fn max_scroll(&self) -> [f32; 2] {
        self.max
    }
    pub fn visible(&self, t: &SavedTab) -> Range<usize> {
        let start = self.pages.partition_point(|p| p.y + p.h <= t.top);
        let end = self
            .pages
            .partition_point(|p| p.y <= t.top + self.viewport[1]);
        start + 1..end + 1
    }
    pub fn page(&self, n: usize, t: &SavedTab) -> Rect {
        let p = self.pages[n - 1];
        Rect {
            x: p.x - t.left,
            y: p.y - t.top,
            ..p
        }
    }
    fn nearest(&self, y: f32) -> usize {
        self.pages
            .partition_point(|p| p.y + p.h + 12. < y)
            .min(self.pages.len() - 1)
            + 1
    }
    pub fn scroll(&self, t: &mut SavedTab, dx: f32, dy: f32) {
        t.left = (t.left + dx).clamp(0., self.max[0]);
        t.top = (t.top + dy).clamp(0., self.max[1]);
        if !self.pages.is_empty() {
            t.page = self.nearest(t.top + self.viewport[1] * ACTIVE_PAGE_OFFSET);
        }
    }
    pub fn go(&self, t: &mut SavedTab, n: usize, dest: Option<[f32; 2]>) {
        if self.pages.is_empty() {
            t.page = n.max(1);
            return;
        }
        let page = n.clamp(1, self.pages.len());
        let p = self.pages[page - 1];
        t.top = p.y - 24.;
        if let Some(pos) = dest {
            let [x, y] = p.at(rotate(pos, t.rotation));
            let limit = (p.h - self.viewport[1] * ACTIVE_PAGE_OFFSET).max(0.);
            t.top += (y - p.y).clamp(0., limit);
            if p.w > self.viewport[0] {
                t.left = x - 24.;
            }
        }
        self.scroll(t, 0., 0.);
        t.page = page;
    }

    pub fn reveal_match(&self, t: &mut SavedTab, page: usize, rect: [f32; 4]) {
        let Some(p) = self.pages.get(page.saturating_sub(1)) else {
            self.go(t, page, None);
            return;
        };
        let a = p.at(rotate([rect[0], rect[1]], t.rotation));
        let b = p.at(rotate([rect[2], rect[3]], t.rotation));
        t.top = a[1].min(b[1]) - self.viewport[1] * ACTIVE_PAGE_OFFSET;
        let (left, right) = (a[0].min(b[0]), a[0].max(b[0]));
        if left < t.left || right > t.left + self.viewport[0] {
            t.left = left - 24.;
        }
        self.scroll(t, 0., 0.);
        t.page = page;
    }

    /// The anchor is in viewport pixels. Preserve its document position across
    /// scale and fit changes, including in mixed-size documents.
    pub fn update(
        &mut self,
        sizes: &[[f32; 2]],
        t: &mut SavedTab,
        view: [f32; 2],
        anchor: Option<[f32; 2]>,
    ) {
        // Below 960 px the sidebar contracts from 224 to 200 px.
        let margin = if view[0] + if t.sidebar { 200. } else { 0. } <= 960. {
            48.
        } else {
            64.
        };
        if t.fit {
            let width = oriented(sizes[0], t.rotation)[0];
            t.zoom = (((view[0] - margin) / width).clamp(0.4, 2.5) * 20.).round() / 20.;
        }
        if self.viewport == view && self.zoom == t.zoom && self.rotation == t.rotation {
            return;
        }
        let rotated = !self.pages.is_empty() && self.rotation != t.rotation;
        let anchor = anchor.unwrap_or([self.viewport[0] / 2., 24.]);
        let old = if self.pages.is_empty() {
            None
        } else {
            let n = self.nearest(anchor[1] + t.top);
            let pos = self.page(n, t).relative(anchor);
            Some((n, rotate(pos, 360 - self.rotation)))
        };
        self.viewport = view;
        self.rotation = t.rotation;
        self.zoom = t.zoom;
        self.pages.clear();
        let mut y = 24.;
        let mut width = view[0];
        for &size in sizes {
            let [w, h] = oriented(size, t.rotation).map(|d| (d * t.zoom).max(1.));
            self.pages.push(Rect { x: 0., y, w, h });
            width = width.max(w + margin);
            y += h + 24.;
        }
        for p in &mut self.pages {
            p.x = (width - p.w) / 2.;
        }
        self.max = [width - view[0], (y + 40. - view[1]).max(0.)];
        if rotated {
            t.left = 0.;
            self.go(t, t.page, None);
            return;
        } else if let Some((n, pos)) = old {
            let [x, y] = self.pages[n - 1].at(rotate(pos, self.rotation));
            t.left = x - anchor[0];
            t.top = y - anchor[1];
        } else if t.top == 0. && t.page > 1 {
            self.go(t, t.page, None);
        }
        let saved = t.page;
        self.scroll(t, 0., 0.);
        if old.is_none() && self.visible(t).contains(&saved) {
            t.page = saved;
        }
    }
}

pub fn thumbnail(page: [f32; 2], rotation: u16) -> [f32; 2] {
    let [w, h] = oriented(page, rotation);
    let scale = (124. / w).min(170. / h);
    [w * scale, h * scale]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_zoom_and_virtualization() {
        let mut layout = Layout::default();
        let mut tab = SavedTab::default();
        let pages = vec![[612., 792.]; 10_000];
        let viewport = [856., 671.];
        layout.update(&pages, &mut tab, viewport, None);
        assert_eq!(tab.zoom, 1.3);
        layout.go(&mut tab, 9500, None);
        assert_eq!(layout.visible(&tab), 9500..9501);
        let cursor = [125., 333.];
        let pos = layout.page(9500, &tab).relative(cursor);
        tab.fit = false;
        tab.zoom = 2.;
        layout.update(&pages, &mut tab, viewport, Some(cursor));
        let new = layout.page(9500, &tab).relative(cursor);
        for i in 0..2 {
            assert!((new[i] - pos[i]).abs() < 0.001);
        }
        layout.scroll(&mut tab, 0., f32::MAX);
        assert_eq!(tab.page, 10000);
    }

    #[test]
    fn scrolling_links_and_find_share_the_active_page_offset() {
        let mut layout = Layout::default();
        let mut tab = SavedTab {
            fit: false,
            zoom: 1.,
            ..Default::default()
        };
        layout.update(&[[900., 1000.]; 4], &mut tab, [600., 500.], None);
        layout.scroll(&mut tab, 0., 900.);
        assert_eq!(tab.page, 2);
        layout.go(&mut tab, 2, Some([0.33, 0.8]));
        let heading = layout.page(2, &tab).at([0.33, 0.8]);
        assert_eq!(heading, [24., 24.]);
        layout.go(&mut tab, 2, Some([0.6, 0.99]));
        layout.scroll(&mut tab, 0., 1.);
        assert_eq!(tab.page, 2);
        layout.reveal_match(&mut tab, 3, [0.25, 0.5, 0.4, 0.52]);
        assert_eq!(layout.page(3, &tab).at([0.25, 0.5]), [24., 160.]);
        assert_eq!(tab.page, 3);
    }

    #[test]
    fn restoring_a_visible_last_page_preserves_the_page_number() {
        let mut layout = Layout::default();
        let pages = [[612., 792.]; 24];
        let viewport = [760., 671.];
        let mut tab = SavedTab {
            fit: false,
            zoom: 0.4,
            ..Default::default()
        };
        layout.update(&pages, &mut tab, viewport, None);
        layout.go(&mut tab, 24, None);
        let offset = tab.top;
        let mut restored = Layout::default();
        restored.update(&pages, &mut tab, viewport, None);
        assert_eq!((tab.page, tab.top), (24, offset));
        restored.reveal_match(&mut tab, 12, [0.1, 0.04, 0.3, 0.06]);
        Layout::default().update(&pages, &mut tab, viewport, None);
        assert_eq!(tab.page, 12);
    }
    #[test]
    fn rotation_roundtrip() {
        for d in [0, 90, 180, 270] {
            let p = [0.25, 0.75];
            assert_eq!(rotate(rotate(p, d), 360 - d), p);
        }
    }
}
