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

#[derive(Default)]
pub struct Layout {
    pages: Vec<Rect>,
    pub viewport: [f32; 2],
    max: [f32; 2],
    zoom: f32,
    rotation: u16,
}
impl Layout {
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
            t.page = self.nearest(t.top + 48.);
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
            t.top = y - self.viewport[1] * 0.26;
            t.left = x - self.viewport[0] * 0.4;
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
        self.scroll(t, 0., 0.);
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
    fn rotation_roundtrip() {
        for d in [0, 90, 180, 270] {
            let p = [0.25, 0.75];
            assert_eq!(rotate(rotate(p, d), 360 - d), p);
        }
    }
}
