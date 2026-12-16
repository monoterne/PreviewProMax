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

#[derive(Clone, Copy)]
pub struct ZoomAnchor {
    page: usize,
    point: [f32; 2],
    screen: [f32; 2],
}

// Keep the PDF coordinates of the last jump through a change in fit width.
// The selected Find index survives other navigation and cannot serve this role.
#[derive(Clone, Copy)]
enum Destination {
    Page(Option<[f32; 2]>),
    Match { first: [f32; 4], bounds: [f32; 4] },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScrollChange {
    None,
    ScrollbarOnly,
    Content,
}

#[derive(Default)]
pub struct Layout {
    pages: Vec<Rect>,
    destination: Option<Destination>,
    pub viewport: [f32; 2],
    max: [f32; 2],
    margin: f32,
    zoom: f32,
    rotation: u16,
}
impl Layout {
    pub fn max_scroll(&self) -> [f32; 2] {
        self.max
    }
    pub fn rotation_changed(&self, rotation: u16) -> bool {
        !self.pages.is_empty() && self.rotation != rotation
    }
    pub fn visible(&self, t: &SavedTab) -> Range<usize> {
        let start = self.pages.partition_point(|p| p.y + p.h <= t.top);
        let end = self
            .pages
            .partition_point(|p| p.y < t.top + self.viewport[1]);
        start + 1..end + 1
    }
    // A single horizontal scrollbar spans the widest page. Map its travel
    // to each page's own overflow so both edges remain reachable at any width.
    fn pan_scale(&self, p: Rect) -> f32 {
        if p.w <= self.viewport[0] {
            0.
        } else {
            (p.w + 2. * p.x - self.viewport[0]) / self.max[0]
        }
    }
    pub fn page(&self, n: usize, t: &SavedTab) -> Rect {
        let p = self.pages[n - 1];
        Rect {
            x: p.x - t.left * self.pan_scale(p),
            y: p.y - t.top,
            ..p
        }
    }
    pub fn contains_rect(&self, t: &SavedTab, n: usize, [l, top, r, b]: [f32; 4]) -> bool {
        if !self.visible(t).contains(&n) {
            return false;
        }
        let page = self.page(n, t);
        [[l, top], [r, b]].into_iter().all(|corner| {
            let [x, y] = page.at(rotate(corner, self.rotation));
            (0.0..=self.viewport[0]).contains(&x) && (0.0..=self.viewport[1]).contains(&y)
        })
    }
    pub fn nearest_visible(&self, t: &SavedTab, y: f32) -> Option<usize> {
        let visible = self.visible(t);
        (!visible.is_empty()).then(|| {
            self.nearest(t.top + y)
                .clamp(visible.start, visible.end - 1)
        })
    }
    fn nearest(&self, y: f32) -> usize {
        self.pages
            .partition_point(|p| p.y + p.h + 12. < y)
            .min(self.pages.len() - 1)
            + 1
    }
    fn clamp_offsets(&self, t: &mut SavedTab) {
        t.left = t.left.clamp(0., self.max[0]);
        t.top = t.top.clamp(0., self.max[1]);
    }
    pub fn scroll(&mut self, t: &mut SavedTab, dx: f32, dy: f32) -> ScrollChange {
        let before = (t.left, t.top);
        t.left += dx;
        t.top += dy;
        self.clamp_offsets(t);
        if (t.left, t.top) == before || self.pages.is_empty() {
            return ScrollChange::None;
        }
        // A foldout elsewhere can move the scrollbar without moving any
        // visible page. Only scrolling the content cancels queued navigation.
        if t.top == before.1 {
            let overflows = |n: usize| self.pages[n - 1].w > self.viewport[0];
            if !self.visible(t).any(overflows) {
                return ScrollChange::ScrollbarOnly;
            }
            if !overflows(t.page) {
                return ScrollChange::Content;
            }
        }
        self.follow_scroll(t);
        ScrollChange::Content
    }
    fn follow_scroll(&mut self, t: &mut SavedTab) {
        self.destination = None;
        t.page = self.nearest(t.top + self.viewport[1] * ACTIVE_PAGE_OFFSET);
    }
    pub fn go(&mut self, t: &mut SavedTab, n: usize, dest: Option<[f32; 2]>) {
        if self.pages.is_empty() {
            t.page = n.max(1);
            self.destination = Some(Destination::Page(dest));
            return;
        }
        let page = n.clamp(1, self.pages.len());
        let p = self.pages[page - 1];
        t.top = p.y - 24.;
        if let Some(pos) = dest {
            let [x, y] = p.at(rotate(pos, t.rotation));
            let limit = (p.h - self.viewport[1] * ACTIVE_PAGE_OFFSET).max(0.);
            t.top += (y - p.y).clamp(0., limit);
            let scale = self.pan_scale(p);
            if scale > 0. {
                t.left = (x - 24.) / scale;
            }
        }
        self.clamp_offsets(t);
        t.page = page;
        self.destination = Some(Destination::Page(dest));
    }

    pub fn clear_match(&mut self) {
        if matches!(self.destination, Some(Destination::Match { .. })) {
            self.destination = None;
        }
    }

    pub fn reveal_match(&mut self, t: &mut SavedTab, page: usize, rects: &[[f32; 4]]) {
        let Some((&first, rest)) = rects.split_first() else {
            self.go(t, page, None);
            return;
        };
        let bounds = rest.iter().fold(first, |[l, top, r, b], line| {
            [
                l.min(line[0]),
                top.min(line[1]),
                r.max(line[2]),
                b.max(line[3]),
            ]
        });
        self.reveal_bounds(t, page, first, bounds);
    }

    fn reveal_bounds(&mut self, t: &mut SavedTab, page: usize, first: [f32; 4], bounds: [f32; 4]) {
        if self.pages.is_empty() {
            t.page = page.max(1);
            self.destination = Some(Destination::Match { first, bounds });
            return;
        }
        let page = page.clamp(1, self.pages.len());
        let p = self.pages[page - 1];
        let corners =
            |[l, top, r, b]: [f32; 4]| [[l, top], [r, b]].map(|at| p.at(rotate(at, t.rotation)));
        let [mut a, mut b] = corners(bounds);
        let [width, height] = self.viewport;
        // A very long match may span several screens. Show its first line.
        if (b[0] - a[0]).abs() > width || (b[1] - a[1]).abs() > height {
            [a, b] = corners(first);
        }
        let space = (height - (b[1] - a[1]).abs()).max(0.);
        t.top = a[1].min(b[1]) - (height * ACTIVE_PAGE_OFFSET).min(space);
        let (left, right) = (a[0].min(b[0]), a[0].max(b[0]));
        let scale = self.pan_scale(p);
        let offset = t.left * scale;
        if scale > 0. && (left < offset || right > offset + width) {
            t.left = (left - (width - (right - left)).clamp(0., 24.)) / scale;
        }
        self.clamp_offsets(t);
        t.page = page;
        self.destination = Some(Destination::Match { first, bounds });
    }

    pub fn anchor(&self, t: &SavedTab, screen: [f32; 2]) -> Option<ZoomAnchor> {
        if self.pages.is_empty() {
            return None;
        }
        let page = self.nearest(screen[1] + t.top);
        let point = self.page(page, t).relative(screen);
        Some(ZoomAnchor {
            page,
            point,
            screen,
        })
    }

    /// Keep a PDF point at its original screen position, even when a temporary
    /// loss of scroll range during a pinch prevented doing so in the last frame.
    pub fn update(
        &mut self,
        sizes: &[[f32; 2]],
        t: &mut SavedTab,
        view: [f32; 2],
        window_width: f32,
        anchor: Option<ZoomAnchor>,
    ) {
        // A 960 px and a 984 px window can both have a 760 px document viewport.
        let margin = if window_width <= 960. { 48. } else { 64. };
        let saved_zoom = t.zoom;
        if t.fit {
            let width = oriented(sizes[0], t.rotation)[0];
            t.zoom = (((view[0] - margin) / width).clamp(0.4, 2.5) * 20.).round() / 20.;
        }
        if self.viewport == view
            && self.margin == margin
            && self.zoom == t.zoom
            && self.rotation == t.rotation
        {
            return;
        }
        let rotated = self.rotation_changed(t.rotation);
        let old = anchor.or_else(|| self.anchor(t, [self.viewport[0] / 2., 24.]));
        self.viewport = view;
        self.margin = margin;
        self.rotation = t.rotation;
        self.zoom = t.zoom;
        self.pages.clear();
        let saved = t.page.clamp(1, sizes.len());
        let rescaled = old.is_none() && saved_zoom > 0. && saved_zoom != t.zoom;
        let mut old_y = 24.;
        let mut y = 24.;
        let mut overflow = 0_f32;
        for (i, &size) in sizes.iter().enumerate() {
            let [width, height] = oriented(size, t.rotation);
            let [w, h] = [width, height].map(|d| (d * t.zoom).max(1.));
            if rescaled && i < saved {
                // Only page content scales. Rebuild the old page origin with
                // its fixed gaps and preserve the offset inside the saved page.
                let old_h = (height * saved_zoom).max(1.);
                if i + 1 == saved {
                    t.top = y - 24. + (t.top + 24. - old_y) * (h / old_h);
                    t.left *= t.zoom / saved_zoom;
                }
                old_y += old_h + 24.;
            }
            let x = if w <= view[0] {
                (view[0] - w) / 2.
            } else {
                overflow = overflow.max(w + margin - view[0]);
                margin / 2.
            };
            self.pages.push(Rect { x, y, w, h });
            y += h + 24.;
        }
        self.max = [overflow, (y + 40. - view[1]).max(0.)];
        if rotated {
            t.left = 0.;
        }
        if anchor.is_none()
            && let Some(dest) = self.destination
        {
            match dest {
                Destination::Page(point) => self.go(t, saved, point),
                Destination::Match { first, bounds } => self.reveal_bounds(t, saved, first, bounds),
            }
            return;
        }
        if rotated {
            self.go(t, saved, None);
            return;
        }
        if let Some(anchor) = old {
            let p = self.pages[anchor.page - 1];
            let [x, y] = p.at(anchor.point);
            let scale = self.pan_scale(p);
            if scale > 0. {
                t.left = (x - anchor.screen[0]) / scale;
            }
            t.top = y - anchor.screen[1];
        }
        self.clamp_offsets(t);
        self.follow_scroll(t);
        // Restore and fit-width changes should keep the selected page in view.
        // Only a deliberate zoom around another point may move away from it.
        if anchor.is_none() {
            if self.visible(t).contains(&saved) {
                t.page = saved;
            } else {
                self.go(t, saved, None);
            }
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
    fn a_page_touching_the_bottom_edge_is_only_prefetched() {
        let mut layout = Layout::default();
        let mut tab = SavedTab {
            fit: false,
            zoom: 1.,
            ..Default::default()
        };
        for height in [839., 840., 841.] {
            layout.update(&[[612., 792.]; 24], &mut tab, [760., height], 960., None);
            layout.go(&mut tab, 18, None);
            assert_eq!(
                layout.visible(&tab),
                if height > 840. { 18..20 } else { 18..19 }
            );
        }
    }

    #[test]
    fn cursor_zoom_and_virtualization() {
        let mut layout = Layout::default();
        let mut tab = SavedTab::default();
        let pages = vec![[612., 792.]; 10_000];
        let viewport = [856., 671.];
        layout.update(&pages, &mut tab, viewport, 1080., None);
        assert_eq!(tab.zoom, 1.3);
        layout.go(&mut tab, 9500, None);
        assert_eq!(layout.visible(&tab), 9500..9501);
        let cursor = [125., 333.];
        let pos = layout.page(9500, &tab).relative(cursor);
        tab.fit = false;
        tab.zoom = 2.;
        let anchor = layout.anchor(&tab, cursor);
        layout.update(&pages, &mut tab, viewport, 1080., anchor);
        let new = layout.page(9500, &tab).relative(cursor);
        for i in 0..2 {
            assert!((new[i] - pos[i]).abs() < 0.001);
        }
        layout.scroll(&mut tab, 0., f32::MAX);
        assert_eq!(tab.page, 10000);
    }

    #[test]
    fn foldout_pan_keeps_narrow_pages_centered_and_destinations_visible() {
        let pages = [[612., 792.], [2304., 1296.], [1000., 1000.]];
        let mut layout = Layout::default();
        let mut tab = SavedTab::default();
        layout.update(&pages, &mut tab, [760., 671.], 960., None);
        let cover = layout.page(1, &tab);
        assert!(cover.x >= 0.);
        assert_eq!(cover.x + cover.w / 2., 380.);
        assert_eq!(
            layout.scroll(&mut tab, f32::MAX, 0.),
            ScrollChange::ScrollbarOnly
        );
        assert_eq!(layout.page(1, &tab), cover);
        for n in [2, 3] {
            let page = layout.page(n, &tab);
            assert!((page.x + page.w - 736.).abs() < 0.001);
        }

        layout.go(&mut tab, 2, Some([0.6, 0.4]));
        let foldout = layout.page(2, &tab);
        let link = foldout.at([0.6, 0.4]);
        assert!((link[0] - 24.).abs() < 0.001);
        assert!((foldout.relative(link)[0] - 0.6).abs() < 0.001);
        assert_eq!(layout.scroll(&mut tab, -36., 0.), ScrollChange::Content);
        layout.reveal_match(&mut tab, 3, &[[0.2, 0.1, 0.3, 0.2]]);
        let found = layout.page(3, &tab);
        assert!(found.at([0.2, 0.1])[0] >= 0. && found.at([0.3, 0.2])[0] <= 760.);
        assert_eq!(layout.page(1, &tab).x, cover.x);
    }

    #[test]
    fn equal_viewports_still_update_horizontal_page_margins() {
        let mut layout = Layout::default();
        let pages = [[612., 792.]];
        let viewport = [760., 671.];
        let mut tab = SavedTab {
            fit: false,
            zoom: 2.,
            ..Default::default()
        };
        for (window_width, sidebar, inset) in
            [(960., true, 24.), (984., true, 32.), (760., false, 24.)]
        {
            tab.sidebar = sidebar;
            layout.update(&pages, &mut tab, viewport, window_width, None);
            assert_eq!(layout.max_scroll()[0], 1224. + 2. * inset - viewport[0]);
            layout.scroll(&mut tab, f32::MAX, 0.);
            let page = layout.page(1, &tab);
            assert_eq!(page.x + page.w, viewport[0] - inset);
        }
    }

    #[test]
    fn restoring_fit_width_after_a_display_change_keeps_the_reading_position() {
        let pages = [[612., 792.]; 24];
        let mut tab = SavedTab::default();
        let mut layout = Layout::default();
        layout.update(&pages, &mut tab, [1096., 800.], 1320., None);
        assert_eq!(tab.zoom, 1.7);
        layout.go(&mut tab, 12, None);
        layout.scroll(&mut tab, 0., 220.);
        let position = layout.page(12, &tab).relative([0., 24.])[1];
        for (width, window_width, zoom) in [
            (560., 760., 0.85),
            (760., 960., 1.15),
            (737., 961., 1.1),
            (1096., 1320., 1.7),
        ] {
            let mut restored = Layout::default();
            restored.update(&pages, &mut tab, [width, 580.], window_width, None);
            assert_eq!(tab.zoom, zoom);
            assert_eq!(tab.page, 12);
            assert!(restored.visible(&tab).contains(&12));
            assert!((restored.page(12, &tab).relative([0., 24.])[1] - position).abs() < 0.001);
        }
        // A stale position from a replaced file cannot override its saved page.
        tab.top = 10.;
        let mut restored = Layout::default();
        restored.update(&pages, &mut tab, [1096., 580.], 1320., None);
        assert_eq!(tab.page, 12);
        assert!(restored.visible(&tab).contains(&12));
    }

    #[test]
    fn fit_width_keeps_an_outline_destination_until_the_reader_scrolls() {
        let mut layout = Layout::default();
        let mut tab = SavedTab::default();
        let mut pages = [[612., 792.]; 24];
        let point = [32. / 500., 720. / 792.];
        pages[23] = [500., 792.];
        layout.update(&pages, &mut tab, [560., 765.], 760., None);
        layout.go(&mut tab, 24, Some(point));
        let before = (tab.page, tab.left, tab.top);
        layout.scroll(&mut tab, 36., 0.);
        layout.scroll(&mut tab, 0., 50.);
        assert_eq!((tab.page, tab.left, tab.top), before);
        // A landscape page elsewhere in the PDF adds horizontal travel
        // even though the destination page fits and stays centered.
        pages[2] = [792., 612.];
        layout = Layout::default();
        layout.update(&pages, &mut tab, [560., 765.], 760., None);
        layout.go(&mut tab, 24, Some(point));
        let paper = layout.page(24, &tab);
        layout.scroll(&mut tab, 36., 0.);
        assert_eq!(tab.left, 36.);
        assert_eq!(layout.page(24, &tab), paper);
        for width in [560., 760., 560., 760.] {
            layout.update(&pages, &mut tab, [width, 765.], 760., None);
            let y = layout.page(24, &tab).at(point)[1];
            assert!((0.0..765.).contains(&y), "y = {y}");
        }
        layout.scroll(&mut tab, 0., -5000.);
        let scrolled = tab.page;
        layout.update(&pages, &mut tab, [560., 765.], 760., None);
        assert_eq!(tab.page, scrolled);
        assert!(layout.page(scrolled, &tab).y < 765.);
    }

    #[test]
    fn a_tall_match_shows_its_first_line_then_both_when_they_fit() {
        let mut layout = Layout::default();
        let mut tab = SavedTab {
            fit: false,
            zoom: 1.,
            rotation: 180,
            ..Default::default()
        };
        let lines = [[0.10, 0.1, 0.3, 0.12], [0.2, 0.8, 0.5, 0.82]];
        layout.reveal_match(&mut tab, 2, &lines);
        for height in [400., 800., 400.] {
            layout.update(&[[600., 1000.]; 3], &mut tab, [700., height], 900., None);
            assert!(layout.contains_rect(&tab, 2, lines[0]));
            assert_eq!(layout.contains_rect(&tab, 2, lines[1]), height == 800.);
        }
    }

    #[test]
    fn scrolling_links_and_find_share_the_active_page_offset() {
        let mut layout = Layout::default();
        let mut tab = SavedTab {
            fit: false,
            zoom: 1.,
            ..Default::default()
        };
        layout.update(&[[900., 1000.]; 4], &mut tab, [600., 500.], 800., None);
        layout.scroll(&mut tab, 0., 900.);
        assert_eq!(tab.page, 2);
        layout.go(&mut tab, 2, Some([0.33, 0.8]));
        let heading = layout.page(2, &tab).at([0.33, 0.8]);
        assert_eq!(heading, [24., 24.]);
        layout.go(&mut tab, 2, Some([0.6, 0.99]));
        layout.scroll(&mut tab, 0., 1.);
        assert_eq!(tab.page, 2);
        layout.reveal_match(&mut tab, 3, &[[0.25, 0.5, 0.4, 0.52]]);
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
        layout.update(&pages, &mut tab, viewport, 960., None);
        layout.go(&mut tab, 24, None);
        let offset = tab.top;
        let mut restored = Layout::default();
        restored.update(&pages, &mut tab, viewport, 960., None);
        assert_eq!((tab.page, tab.top), (24, offset));
        restored.reveal_match(&mut tab, 12, &[[0.1, 0.04, 0.3, 0.06]]);
        Layout::default().update(&pages, &mut tab, viewport, 960., None);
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
