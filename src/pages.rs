#[cfg(test)]
mod drag_tests;
pub(crate) mod scrollbar;

use crate::{
    annotations::{Drawing, Shape},
    chrome::Theme,
    i18n::tr,
    layout::{Rect, ScrollChange, ZoomAnchor, rotate},
    overlay::{PageContent, text_cursor},
    pdf::{RenderKey, Target},
    sidebar,
    viewer::{Operation, PageImages, Selection, Tab, Tool, Viewer},
};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Duration};

pub struct TextDrag {
    start: (usize, usize),
    position: Option<Point<Pixels>>,
    scroll: Option<Task<()>>,
}

// pointer samples belong to the page as it was drawn on mouse-down
#[derive(Clone, Copy, PartialEq)]
struct PageFrame {
    tab: u64,
    page: usize,
    bounds: Rect,
    rotation: u16,
    origin: [f32; 2],
    window: Size<Pixels>,
}

impl PageFrame {
    fn current(self, viewer: &Viewer, w: &Window) -> bool {
        self.tab == viewer.tab().id && self == viewer.page_frame(self.page, w)
    }
}

pub struct Stroke {
    frame: PageFrame,
    drawing: Drawing,
}

// preserve painted bounds and shared pixels during jumps and sidebar resizes
pub struct DisplayedPage {
    pub page: usize,
    bounds: Rect,
    rotation: u16,
    image: Option<PageImages>,
    selection: Vec<[f32; 4]>,
    selected: Option<usize>,
}

impl Tab {
    fn painted_pages(&self) -> impl Iterator<Item = (&DisplayedPage, Rect)> {
        let [w, h] = self.layout.viewport;
        let [old_w, old_h] = self.displayed_viewport;
        // crop width evenly and trim unloaded space above images before clipping pixels
        let dx = (w - old_w).min(0.) / 2.;
        let dy = if h < old_h
            && let Some(first) = self.displayed.iter().find(|p| p.image.is_some())
        {
            (h - old_h).max(-first.bounds.y.max(0.))
        } else {
            0.
        };
        self.displayed.iter().map(move |page| {
            let mut bounds = page.bounds;
            bounds.x += dx;
            bounds.y += dy;
            (page, bounds)
        })
    }

    pub fn hold_view(&mut self) {
        self.holding = self.displayed.iter().any(|page| page.image.is_some());
    }

    fn update_display(&mut self, selection: Option<Selection>) {
        if self.holding {
            return;
        }
        self.displayed.clear();
        self.displayed_viewport = self.layout.viewport;
        for page in self.layout.visible(&self.state) {
            let rects = selection.and_then(|sel| {
                let text = self.text.get(&page)?;
                Some(text.rects(sel.range(page, text.glyphs.len())?))
            });
            self.displayed.push(DisplayedPage {
                page,
                bounds: self.layout.page(page, &self.state),
                rotation: self.state.rotation,
                image: self.image(page, false).cloned(),
                selection: rects.unwrap_or_default(),
                selected: self.state.selected,
            });
        }
    }

    fn schedule(&mut self, view: [f32; 2], invert_images: bool, w: &mut Window) {
        let Some(info) = &self.info else { return };
        let t = &mut self.state;
        let count = info.pages.len();
        let old_page = t.page;
        let rotated = self.layout.rotation_changed(t.rotation);
        let restore = self.layout.viewport == [0.; 2] && t.thumbnail_top == 0.;
        let window_width = f32::from(w.viewport_size().width);
        self.layout.update(&info.pages, t, view, window_width, None);
        let visible = self.layout.visible(t);
        let scale = w.scale_factor();
        let rotation = t.rotation;
        let thumbnails = t.sidebar && t.panel == "pages";
        let key = |page, width: f32, thumbnail| RenderKey {
            page,
            width: (width * scale).round().max(1.) as u32,
            rotation,
            invert_images,
            thumbnail,
        };
        let mut wanted = visible
            .clone()
            .map(|n| key(n, self.layout.page(n, t).w, false))
            .collect::<Vec<_>>();
        // wait only for visible pages and stop on error
        let swap = self.holding
            && wanted
                .iter()
                .all(|k| self.rasters.contains_key(k) || self.failed.contains(k));
        if swap {
            self.holding = false;
        }
        let neighbors = [visible.end, visible.start.saturating_sub(1)];
        if thumbnails && (old_page != t.page || rotated || restore) {
            sidebar::reveal(self, view[1]);
        }
        if thumbnails {
            wanted.extend(
                sidebar::thumbnails(self, view[1])
                    .into_iter()
                    .map(|(n, width)| key(n, width, true)),
            );
        }
        for n in neighbors {
            if n > 0 && n <= count {
                // prefetch at most one screen each way because each zoomed page can hold two 8
                // mp surfaces
                let page = self.layout.page(n, &self.state);
                if page.y < 2. * view[1] && page.y + page.h > -view[1] {
                    wanted.push(key(n, page.w, false));
                }
            }
        }
        let changed = wanted != self.wanted;
        if !swap && !changed {
            return;
        }
        // retain the old viewport for instant return and release it on swap even for identical
        // requests
        let held = |n| self.holding && self.displayed.iter().any(|page| page.page == n);
        self.failed.retain(|k| wanted.contains(k));
        self.rasters.retain(|k, image| {
            // keep the last frame during a pinch or an image inversion change
            let keep = k.rotation == rotation
                && ((!k.thumbnail && held(k.page))
                    || wanted
                        .iter()
                        .any(|next| k.page == next.page && k.thumbnail == next.thumbnail));
            if !keep {
                image.release(w);
            }
            keep
        });
        let retained = |n: &usize| held(*n) || wanted.iter().any(|k| !k.thumbnail && k.page == *n);
        self.text.retain(|n, _| retained(n));
        self.links.retain(|n, _| retained(n));
        self.link_focus.retain(|n, _| retained(n));
        if !changed {
            return;
        }
        let missing = wanted
            .iter()
            .copied()
            .filter(|k| !self.rasters.contains_key(k) && !self.failed.contains(k))
            .collect();
        self.engine.as_ref().unwrap().request(missing);
        self.wanted = wanted;
    }
}

// draw both adjacent shadows in gaps and only the nearest shadow in side margins
fn paint_margins(view: Bounds<Pixels>, pages: &[Bounds<Pixels>], theme: Theme, w: &mut Window) {
    let shadows = theme.page_shadow();
    let mut paint = |a, b, adjacent: [Option<Bounds<Pixels>>; 2]| {
        let bounds = Bounds::from_corners(a, b).intersect(&view);
        if bounds.is_empty() {
            return;
        }
        w.paint_quad(fill(bounds, rgb(theme.viewer)));
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            for paper in adjacent.into_iter().flatten() {
                w.paint_drop_shadows(paper, Default::default(), &shadows);
            }
        });
    };
    let mut top = view.top();
    let mut previous = None;
    for &p in pages {
        let left = point(view.left(), p.top());
        let right = point(view.right(), p.bottom());
        paint(
            point(view.left(), top),
            point(view.right(), p.top()),
            [previous, Some(p)],
        );
        paint(left, p.bottom_left(), [Some(p), None]);
        paint(p.top_right(), right, [Some(p), None]);
        top = p.bottom();
        previous = Some(p);
    }
    paint(
        point(view.left(), top),
        view.bottom_right(),
        [previous, None],
    );
}

impl Viewer {
    pub fn scroll(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let height = self.view[1];
        let tab = self.tab_mut();
        let previous = tab.state.page;
        if tab.info.is_none() {
            return;
        }
        match tab.layout.scroll(&mut tab.state, dx, dy) {
            ScrollChange::None => return,
            ScrollChange::ScrollbarOnly => {}
            ScrollChange::Content => tab.pending_hit = None,
        }
        if previous != tab.state.page {
            sidebar::reveal_thumbnail(tab, height);
        }
        self.changed(cx);
    }
    pub(crate) fn reveal_focused_link(&mut self, w: &Window, cx: &mut Context<Self>) {
        let height = self.view[1];
        let t = self.tab_mut();
        for n in t.layout.visible(&t.state) {
            let Some(i) = t
                .link_focus
                .get(&n)
                .and_then(|handles| handles.iter().position(|f| f.is_focused(w)))
            else {
                continue;
            };
            let Some(link) = t.links.get(&n).and_then(|links| links.get(i)) else {
                return;
            };
            if !t.layout.contains_rect(&t.state, n, link.rect) {
                t.pending_hit = None;
                t.layout.reveal_match(&mut t.state, n, &[link.rect]);
                sidebar::reveal_thumbnail(t, height);
                self.changed(cx);
            }
            return;
        }
    }

    fn local(&self, pos: Point<Pixels>) -> [f32; 2] {
        [f32::from(pos.x) - self.side, f32::from(pos.y) - self.top]
    }
    fn normalized(&self, page: usize, pos: [f32; 2]) -> [f32; 2] {
        let t = self.tab();
        let p = t.layout.page(page, &t.state).relative(pos);
        rotate(p.map(|x| x.clamp(0., 1.)), 360 - t.state.rotation)
    }
    fn page_frame(&self, page: usize, w: &Window) -> PageFrame {
        let t = self.tab();
        PageFrame {
            tab: t.id,
            page,
            bounds: t.layout.page(page, &t.state),
            rotation: t.state.rotation,
            origin: [self.side, self.top],
            window: w.viewport_size(),
        }
    }
    fn cancel_moved_stroke(&mut self, w: &Window) {
        if self
            .stroke
            .as_ref()
            .is_some_and(|s| !s.frame.current(self, w))
        {
            self.stroke = None;
        }
    }
    fn press(
        &mut self,
        frame: PageFrame,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !frame.current(self, w) {
            cx.stop_propagation();
            return;
        }
        let page = frame.page;
        w.focus(&self.focus, cx);
        self.selection = None;
        self.selecting = None;
        let pos = self.normalized(page, self.local(e.position));
        let tab = self.tab();
        match tab.tools.active {
            Some(Tool::Draw(kind)) => {
                let points = if kind == Shape::Pencil {
                    vec![pos]
                } else {
                    vec![pos, pos]
                };
                self.stroke = Some(Stroke {
                    frame,
                    drawing: Drawing {
                        page,
                        kind,
                        width: tab.tools.width,
                        color: tab.tools.ink,
                        points,
                    },
                });
            }
            Some(Tool::Erase) => {
                let size = tab.info.as_ref().unwrap().pages[page - 1].map(|s| s * tab.state.zoom);
                self.edit(Operation::Erase(page, pos, size), w, cx);
            }
            _ => {
                if let Some(text) = tab.text.get(&page)
                    && let Some(i) = text.nearest(pos)
                {
                    let [left, top, right, bottom] = text.glyphs[i].rect;
                    let slop = (bottom - top) * 0.25;
                    if pos[0] < left - slop
                        || pos[0] > right + slop
                        || pos[1] < top - slop
                        || pos[1] > bottom + slop
                    {
                        cx.notify();
                        return;
                    }
                    let mut a = i;
                    let mut b = i;
                    if e.click_count == 2 {
                        let word = text.word_at(i);
                        a = word.start;
                        b = word.end - 1;
                    } else if e.click_count >= 3 {
                        let glyphs = &text.glyphs;
                        while a > 0 && glyphs[a - 1].line == glyphs[i].line {
                            a -= 1;
                        }
                        while b + 1 < glyphs.len() && glyphs[b + 1].line == glyphs[i].line {
                            b += 1;
                        }
                    }
                    if e.click_count == 1 {
                        self.selecting = Some(TextDrag {
                            start: (page, i),
                            position: None,
                            scroll: None,
                        });
                    } else {
                        self.selection = Some(Selection {
                            start: (page, a),
                            end: (page, b),
                        });
                        self.apply_text_tool(w, cx);
                    }
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn drag(&mut self, pos: Point<Pixels>, w: &Window, cx: &mut Context<Self>) {
        // a release can arrive before gpui paints the changed layout
        self.cancel_moved_stroke(w);
        if let Some(page) = self.stroke.as_ref().map(|s| s.frame.page) {
            let mut end = self.normalized(page, self.local(pos));
            let size = self.tab().info.as_ref().unwrap().pages[page - 1];
            let d = &mut self.stroke.as_mut().unwrap().drawing;
            match d.kind {
                Shape::Pencil if d.points.len() < 10000 => d.points.push(end),
                Shape::Pencil => {}
                Shape::Rectangle => d.points[1] = end,
                Shape::Circle => {
                    let p = d.points[0];
                    let delta = [(end[0] - p[0]) * size[0], (end[1] - p[1]) * size[1]];
                    let diameter = delta[0].abs().min(delta[1].abs());
                    for i in 0..2 {
                        end[i] = p[i] + delta[i].signum() * diameter / size[i];
                    }
                    d.points[1] = end.map(|x| x.clamp(0., 1.));
                }
            }
            cx.notify();
        } else if let Some(drag) = &mut self.selecting {
            drag.position = Some(pos);
            cx.notify();
        }
    }
    fn extend_selection(&mut self, start: (usize, usize), pos: Point<Pixels>) {
        let t = self.tab();
        let [x, y] = self.local(pos);
        let y = y.clamp(0., self.view[1]);
        let Some(page) = t.layout.nearest_visible(&t.state, y) else {
            return;
        };
        let p = self.normalized(page, [x.clamp(0., self.view[0]), y]);
        if let Some(index) = t.text.get(&page).and_then(|text| text.nearest(p)) {
            self.selection = Some(Selection {
                start,
                end: (page, index),
            });
        }
    }
    fn edge_scroll(&self, pos: Point<Pixels>) -> [f32; 2] {
        let t = self.tab();
        let at = self.local(pos);
        let offset = [t.state.left, t.state.top];
        let max = t.layout.max_scroll();
        [0, 1].map(|i| {
            let edge = 24_f32.min(self.view[i] / 2.);
            let delta = at[i] - at[i].clamp(edge, self.view[i] - edge);
            (delta * 0.5)
                .clamp(-18., 18.)
                .clamp(-offset[i], max[i] - offset[i])
        })
    }
    fn refresh_selection(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = &self.selecting else { return };
        let Some(pos) = drag.position else { return };
        // the text at the edge can arrive after the pointer has stopped
        self.extend_selection(drag.start, pos);
        let delta = self.edge_scroll(pos);
        let drag = self.selecting.as_mut().unwrap();
        if delta == [0.; 2] {
            drag.scroll = None;
        } else if drag.scroll.is_none() {
            // dropping the drag cancels the next tick, including on escape
            drag.scroll = Some(cx.spawn(async move |v, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let _ = v.update(cx, |v, cx| {
                    if let Some(drag) = &mut v.selecting
                        && let Some(pos) = drag.position
                    {
                        drag.scroll = None;
                        let [dx, dy] = v.edge_scroll(pos);
                        v.scroll(dx, dy, cx);
                    }
                });
            }));
        }
    }
    fn apply_text_tool(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let tools = &self.tab().tools;
        if self.selection.is_some()
            && let Some(style) = tools.active.and_then(|tool| tool.style(tools.highlight))
        {
            self.markup(Some(style), w, cx);
        }
    }

    fn finish_drag(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.selecting.take() {
            if drag.position.is_some() {
                self.extend_selection(drag.start, e.position);
                self.apply_text_tool(w, cx);
            }
            cx.notify();
        }
        if self.stroke.is_some() {
            self.drag(e.position, w, cx);
        }
        if let Some(stroke) = self.stroke.take() {
            self.edit(Operation::Draw(stroke.drawing), w, cx);
        }
    }

    pub fn pages(&mut self, theme: Theme, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.view;
        let dark = self.dark_paper;
        let invert = self.invert;
        // gpui reports blur after drawing, too late to preserve the input here
        let editing = self.number.read(cx).focus_handle.is_focused(w);
        if !editing {
            self.commit_number(w, cx);
        }
        self.tab_mut().schedule(view, invert, w);
        self.cancel_moved_stroke(w);
        self.refresh_selection(cx);
        let selection = self.selection;
        self.tab_mut().update_display(selection);
        let t = self.tab();
        if !editing {
            let page = t.state.page.to_string();
            if self.number.read(cx).content.as_ref() != page.as_str() {
                self.number.update(cx, |field, cx| field.set(page, w, cx));
            }
        }
        let pinch = w.use_keyed_state(("pinch", t.id as usize), cx, |_, _| None::<ZoomAnchor>);
        let drag = cx.listener(|v, e: &MouseMoveEvent, w, cx| v.drag(e.position, w, cx));
        let release = cx.listener(Self::finish_drag);
        let selecting = self.selecting.is_some();
        // use gpui's final, pixel-aligned rectangles for the background too
        let paper = Rc::new(Cell::new(Vec::new()));
        let measured = paper.clone();
        let mut sheets = div()
            .absolute()
            .inset_0()
            .on_children_prepainted(move |pages, _, _| measured.set(pages));
        let mut container = div()
            .id("viewer")
            .relative()
            .overflow_hidden()
            .w(px(view[0]))
            .h(px(view[1]))
            // a click that commits a page number still targets the old page
            .capture_any_mouse_down(cx.listener(|v, e: &MouseDownEvent, w, cx| {
                if e.button == MouseButton::Left && v.number.read(cx).edited() {
                    let top = v.tab().state.top;
                    w.focus(&v.focus, cx);
                    v.commit_number(w, cx);
                    if v.tab().state.top != top {
                        cx.stop_propagation();
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, w, cx| {
                    v.selection = None;
                    w.focus(&v.focus, cx);
                    cx.notify();
                }),
            )
            // keep an active drag when the pointer leaves the page or window
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        paint_margins(bounds, &paper.take(), theme, w);
                        if selecting {
                            w.set_window_cursor_style(CursorStyle::IBeam);
                        }
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            if phase.capture() && e.dragging() {
                                drag(e, w, cx);
                            }
                        });
                        w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                            if phase.capture() && e.button == MouseButton::Left {
                                release(e, w, cx);
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(36.));
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                if e.modifiers.control || e.modifiers.platform {
                    let t = v.tab();
                    let anchor = t.layout.anchor(&t.state, v.local(e.position));
                    v.zoom(t.state.zoom * (dy * 0.002).exp(), anchor, cx);
                } else if e.modifiers.shift && dx == 0. {
                    v.scroll(-dy, 0., cx);
                } else {
                    v.scroll(-dx, -dy, cx);
                }
            }))
            // check document bounds during capture because key presses suppress gpui hover
            .capture_pinch(cx.listener(move |v, e: &PinchEvent, _, cx| {
                let at = v.local(e.position);
                let inside = (0.0..view[0]).contains(&at[0]) && (0.0..view[1]).contains(&at[1]);
                let t = v.tab();
                // keep the original pinch anchor across reversals and scroll limits
                let anchor = pinch.update(cx, |fixed, _| {
                    if !inside || v.modal.is_some() || e.phase == TouchPhase::Cancelled {
                        *fixed = None;
                        return None;
                    }
                    if e.phase == TouchPhase::Started || fixed.is_none() {
                        *fixed = t.layout.anchor(&t.state, at);
                    }
                    if e.phase == TouchPhase::Ended {
                        fixed.take()
                    } else {
                        *fixed
                    }
                });
                if anchor.is_some() && e.delta != 0. && e.delta.is_finite() {
                    v.zoom(t.state.zoom * (1. + e.delta), anchor, cx);
                }
            }));
        for (displayed, p) in t.painted_pages() {
            let n = displayed.page;
            let mut page = div()
                .id(("page", n))
                .aria_label(tr("page").replace("{page}", &n.to_string()))
                .absolute()
                .left(px(p.x))
                .top(px(p.y))
                .w(px(p.w))
                .h(px(p.h))
                .overflow_hidden()
                .bg(PageImages::background(dark))
                .when(!t.holding, |page| {
                    let frame = self.page_frame(n, w);
                    page.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e, w, cx| v.press(frame, e, w, cx)),
                    )
                });
            let drawing = matches!(t.tools.active, Some(Tool::Draw(_) | Tool::Erase));
            if let Some(image) = &displayed.image {
                page = page
                    .when(drawing, |el| el.cursor(CursorStyle::Crosshair))
                    .child(
                        PageContent {
                            page: n,
                            rotation: displayed.rotation,
                            dark,
                            image,
                            annotations: self.edits(),
                            stroke: self.stroke.as_ref().map(|s| &s.drawing),
                            selection: &displayed.selection,
                            highlight: (selecting && t.tools.active == Some(Tool::Highlight))
                                .then_some(t.tools.highlight),
                            hits: &t.hits,
                            selected: displayed.selected,
                        }
                        .render(),
                    );
                if !t.holding
                    && !drawing
                    && let Some(text) = t.text.get(&n)
                {
                    page = page.child(text_cursor(text, displayed.rotation));
                }
            } else if t.failed.iter().any(|k| k.page == n && !k.thumbnail) {
                page = page.child(tr("unableToRenderPage"));
            }
            if !t.holding
                && matches!(t.tools.active, None | Some(Tool::Select))
                && let Some(links) = t.links.get(&n)
            {
                for (i, link) in links.iter().enumerate() {
                    let [x, y, r, b] = link.rect;
                    let a = rotate([x, y], t.state.rotation);
                    let b = rotate([r, b], t.state.rotation);
                    let left = a[0].min(b[0]) * p.w;
                    let top = a[1].min(b[1]) * p.h;
                    let width = (a[0] - b[0]).abs() * p.w;
                    let height = (a[1] - b[1]).abs() * p.h;
                    if width == 0. || height == 0. {
                        continue;
                    }
                    let target = link.target.clone();
                    let position = link.position;
                    let label = match &target {
                        Target::Url(url) => url.clone(),
                        Target::Page(page) => tr("page").replace("{page}", &page.to_string()),
                    };
                    page = page.child(
                        div()
                            .id(("link", i))
                            .role(Role::Link)
                            .aria_label(format!("{} · {label}", tr("pdfLink")))
                            .absolute()
                            .left(px(left))
                            .top(px(top))
                            .w(px(width))
                            .h(px(height))
                            .cursor_pointer()
                            .track_focus(&t.link_focus[&n][i])
                            .border_1()
                            .border_color(transparent_black())
                            .hover(move |s| s.bg(rgba(0x739fea33)))
                            .focus_visible(move |s| s.border_color(rgb(theme.accent)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |v, _, w, cx| match &target {
                                Target::Url(url) => cx.open_url(url),
                                Target::Page(page) => v.go(*page, position, w, cx),
                            })),
                    );
                }
            }
            sheets = sheets.child(page);
            container = container.child(
                div()
                    .absolute()
                    .left(px(p.x))
                    .top(px(p.y + p.h + 4.))
                    .w(px(p.w))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(n.to_string()),
            );
        }
        container = container.child(sheets);
        // avoid intercepting the last few pixels of a selection or drawing
        if self.selecting.is_none() && self.stroke.is_none() {
            let max = t.layout.max_scroll();
            for (i, axis) in [Axis::Horizontal, Axis::Vertical].into_iter().enumerate() {
                let corner = if max[1 - i] > 0. {
                    scrollbar::TRACK
                } else {
                    0.
                };
                if max[i] <= 0. || view[i] <= corner {
                    continue;
                }
                let key = ["document-scroll-x", "document-scroll-y"][i];
                let state =
                    w.use_keyed_state((key, t.id as usize), cx, |_, _| scrollbar::State::default());
                let bar = scrollbar::Scrollbar {
                    axis,
                    viewport: view[i],
                    max: max[i],
                    position: [t.state.left, t.state.top][i],
                    inset: 0.,
                    corner,
                };
                container = container.child(bar.render(&theme, state, cx, move |v, next, cx| {
                    let tab = v.tab();
                    match axis {
                        Axis::Horizontal => v.scroll(next - tab.state.left, 0., cx),
                        Axis::Vertical => v.scroll(0., next - tab.state.top, cx),
                    }
                }));
            }
        }
        container.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use crate::viewer::tests::mount;
    use gpui::{
        Modifiers, PinchEvent, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, point, px,
    };

    #[gpui::test]
    fn shortening_a_window_keeps_the_only_loaded_page_visible(cx: &mut TestAppContext) {
        use crate::viewer::tests::wait;
        use gpui::size;
        let (_dir, view, cx) = mount(cx);
        view.update(cx, |v, cx| v.jump(18, None, cx));
        wait(&view, cx, "page 18 and its neighbors", |v| {
            let t = v.tab();
            !t.holding && t.image(17, false).is_some()
        });
        view.update(cx, |v, cx| {
            v.tab().engine.as_ref().unwrap().pause(true);
            v.scroll(0., -1360., cx);
        });
        cx.run_until_parked();
        view.update(cx, |v, cx| {
            assert!(v.tab().image(16, false).is_none());
            v.jump(24, None, cx);
        });
        cx.run_until_parked();
        for height in [440., 760., 440.] {
            cx.simulate_resize(size(px(960.), px(height)));
            view.read_with(cx, |v, _| {
                let t = v.tab();
                assert!(t.holding);
                let (page, p) = t
                    .painted_pages()
                    .find(|(page, _)| page.image.is_some())
                    .unwrap();
                assert_eq!(page.page, 17);
                assert!(p.y < v.view[1] && p.y + p.h > 0., "y = {}", p.y);
            });
        }
        view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(false));
        wait(&view, cx, "page 24", |v| !v.tab().holding);
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 24);
    }

    #[gpui::test]
    fn narrowing_a_window_during_a_jump_keeps_the_held_paper_visible(cx: &mut TestAppContext) {
        use crate::viewer::tests::wait;
        use gpui::size;
        let (_dir, view, cx) = mount(cx);
        cx.simulate_resize(size(px(1320.), px(760.)));
        view.update(cx, |v, cx| v.zoom(0.4, None, cx));
        wait(&view, cx, "small pages", |v| {
            let t = v.tab();
            t.wanted.iter().all(|key| t.rasters.contains_key(key))
        });
        view.update(cx, |v, cx| {
            v.tab().engine.as_ref().unwrap().pause(true);
            v.jump(18, None, cx);
        });
        cx.run_until_parked();
        for width in [480., 1320., 480.] {
            cx.simulate_resize(size(px(width), px(760.)));
            view.read_with(cx, |v, _| {
                let t = v.tab();
                assert!(t.holding);
                let [w, h] = v.view;
                assert!(
                    t.painted_pages().any(|(page, p)| {
                        page.image.is_some()
                            && p.x >= 0.
                            && p.x + p.w <= w
                            && p.y < h
                            && p.y + p.h > 0.
                    }),
                    "no paper in {w} × {h}"
                );
            });
        }
        view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(false));
        wait(&view, cx, "page 18", |v| !v.tab().holding);
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 18);
    }

    #[gpui::test]
    fn file_drops_after_keys_and_over_a_palette_open_once(cx: &mut TestAppContext) {
        use gpui::{ExternalPaths, FileDropEvent};
        let (dir, view, cx) = mount(cx);
        let position = point(px(420.), px(300.));
        let enter = |path| FileDropEvent::Entered {
            position,
            paths: ExternalPaths(vec![path].into()),
        };
        let copy = |name| {
            let path = dir.path().join(name);
            std::fs::copy(dir.path().join("viewer.pdf"), &path).unwrap();
            path
        };
        cx.simulate_keystrokes("d");
        cx.simulate_event(enter(copy("cancelled.pdf")));
        cx.simulate_event(FileDropEvent::Exited);
        for (i, name) in ["keyboard.pdf", "palette.pdf"].into_iter().enumerate() {
            if i == 1 {
                cx.simulate_keystrokes("a");
                cx.simulate_mouse_move(position, None, Modifiers::none());
                assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_some()));
            }
            let path = copy(name);
            cx.simulate_event(enter(path.clone()));
            cx.simulate_event(FileDropEvent::Pending { position });
            cx.simulate_event(FileDropEvent::Submit { position });
            crate::viewer::tests::wait(&view, cx, name, |v| v.tabs.len() >= i + 2);
            view.read_with(cx, |v, _| {
                assert_eq!(v.tabs.len(), i + 2);
                assert_eq!(v.tab().state.path, path);
            });
        }
    }

    #[gpui::test]
    fn fit_width_uses_the_window_breakpoint_and_preserves_scroll(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        cx.simulate_keystrokes("g 1 2 enter down down");
        let position = |v: &crate::viewer::Viewer| {
            let t = v.tab();
            assert_eq!(t.state.page, 12);
            t.layout.page(12, &t.state).relative([0., 24.])[1]
        };
        let before = view.read_with(cx, |v, _| {
            assert_eq!((v.side, v.tab().state.zoom), (200., 1.15));
            position(v)
        });
        assert!(before > 0.);
        for (width, side, zoom) in [(961., 224., 1.1), (960., 200., 1.15)] {
            cx.simulate_resize(gpui::size(px(width), px(760.)));
            view.read_with(cx, |v, _| {
                assert_eq!((v.side, v.tab().state.zoom), (side, zoom));
                assert!((position(v) - before).abs() < 0.001);
            });
        }
    }

    #[gpui::test]
    fn pinch_and_scroll_after_keyboard_navigation_respect_document_bounds(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        cx.simulate_keystrokes("right");
        let (zoom, top) = view.read_with(cx, |v, _| (v.tab().state.zoom, v.tab().state.top));
        let position = point(px(420.), px(300.));
        let pinch = PinchEvent {
            position,
            delta: 0.2,
            phase: TouchPhase::Started,
            ..Default::default()
        };
        for outside in [point(px(100.), px(300.)), point(px(420.), px(20.))] {
            cx.simulate_event(PinchEvent {
                position: outside,
                ..pinch.clone()
            });
        }
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.zoom), zoom);
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-36.))),
            ..Default::default()
        });
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.top), top + 36.);
        cx.simulate_event(pinch.clone());
        let next = view.read_with(cx, |v, _| v.tab().state.zoom);
        assert!((next - zoom * 1.2).abs() < 0.001);

        cx.simulate_keystrokes("a");
        assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_some()));
        cx.simulate_event(pinch.clone());
        let next = next * 1.2;
        assert!((view.read_with(cx, |v, _| v.tab().state.zoom) - next).abs() < 0.001);
        view.update(cx, |v, cx| {
            v.modal = Some(false);
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_event(pinch);
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.zoom), next);
    }

    #[gpui::test]
    fn repeated_keyboard_and_toolbar_zoom_keep_viewport_center(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| v.go(12, None, w, cx));
        cx.run_until_parked();
        let (center, point, zoom) = view.read_with(cx, |v, _| {
            let t = v.tab();
            let center = v.view.map(|d| d / 2.);
            (
                center,
                t.layout.page(12, &t.state).relative(center),
                t.state.zoom,
            )
        });
        let shortcut = if cfg!(target_os = "macos") {
            "cmd-="
        } else {
            "ctrl-="
        };
        for step in 1..=10 {
            if step <= 9 {
                cx.simulate_keystrokes(shortcut);
            } else {
                view.update_in(cx, |v, w, cx| v.command("zoomOut", w, cx));
            }
            view.read_with(cx, |v, _| {
                let t = v.tab();
                let steps = if step <= 9 { step } else { 8 };
                assert!((t.state.zoom - zoom - steps as f32 * 0.15).abs() < 0.001);
                let [x, y] = t.layout.page(12, &t.state).at(point);
                let drift = (x - center[0]).hypot(y - center[1]);
                assert!(drift < 3., "step {step} drifted {drift} px");
            });
        }
    }

    #[gpui::test]
    fn wheel_zoom_stays_at_the_pointer(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        cx.simulate_keystrokes("d");
        let at = [0.35, 0.2];
        let (position, pointer, zoom) = view.read_with(cx, |v, _| {
            let t = v.tab();
            let [x, y] = t.layout.page(1, &t.state).at(at);
            (point(px(v.side + x), px(v.top + y)), [x, y], t.state.zoom)
        });
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(140.))),
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            ..Default::default()
        });
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert!(t.state.zoom > zoom);
            let [x, y] = t.layout.page(1, &t.state).at(at);
            assert!((x - pointer[0]).hypot(y - pointer[1]) < 3.);
        });
    }

    #[gpui::test]
    fn pinch_reversals_and_centroid_jitter_keep_the_same_page_anchor(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| v.go(12, None, w, cx));
        cx.run_until_parked();
        let at = [0.5, 0.4];
        let (origin, center, zoom) = view.read_with(cx, |v, _| {
            let t = v.tab();
            (
                [v.side, v.top],
                t.layout.page(12, &t.state).at(at),
                t.state.zoom,
            )
        });
        let pinch = |phase, delta, jitter: f32| PinchEvent {
            position: point(
                px(origin[0] + center[0] + jitter),
                px(origin[1] + center[1] - jitter),
            ),
            phase,
            delta,
            ..Default::default()
        };
        cx.simulate_event(pinch(TouchPhase::Started, 0., 0.));
        let mut previous = 1.;
        let mut offsets = Vec::new();
        for (scale, jitter) in [
            (1.08, 0.),
            (1.16, 0.),
            (1.09, 0.),
            (0.65, 8.),
            (1.25, -6.),
            (1.19, 10.),
        ] {
            cx.simulate_event(pinch(TouchPhase::Moved, scale / previous - 1., jitter));
            view.read_with(cx, |v, _| {
                let t = v.tab();
                assert!((t.state.zoom - zoom * scale).abs() < 0.001);
                let [x, y] = t.layout.page(12, &t.state).at(at);
                let dx = if scale < 1. { 0. } else { x - center[0] };
                offsets.push(dx.hypot(y - center[1]));
            });
            previous = scale;
        }
        cx.simulate_event(pinch(TouchPhase::Ended, 0., 0.));
        assert!(offsets.iter().all(|d| *d < 3.), "{offsets:?}");

        // the first event can zoom before a narrow page can reach the off-center anchor
        let second = [center[0] + 100., center[1] - 100.];
        let at = view.read_with(cx, |v, _| {
            let t = v.tab();
            t.layout.page(12, &t.state).relative(second)
        });
        cx.simulate_event(pinch(TouchPhase::Started, -0.5, 100.));
        cx.simulate_event(pinch(TouchPhase::Moved, 1.5, 80.));
        cx.simulate_event(pinch(TouchPhase::Ended, 0., 80.));
        view.read_with(cx, |v, _| {
            let t = v.tab();
            let [x, y] = t.layout.page(12, &t.state).at(at);
            assert!((x - second[0]).hypot(y - second[1]) < 3.);
        });
    }
}
