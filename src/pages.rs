pub(crate) mod scrollbar;

use crate::{
    annotations::{Drawing, Shape},
    chrome::Theme,
    i18n::tr,
    layout::rotate,
    overlay::overlay,
    pdf::{RenderKey, Target},
    sidebar,
    viewer::{Operation, Selection, Tab, Tool, Viewer},
};
use gpui::{prelude::*, *};

impl Tab {
    fn schedule(&mut self, view: [f32; 2], dark: bool, invert_images: bool, w: &mut Window) {
        let Some(info) = &self.info else { return };
        let t = &mut self.state;
        let count = info.pages.len();
        let old_page = t.page;
        let rotated = self.layout.rotation_changed(t.rotation);
        self.layout.update(&info.pages, t, view, None);
        let visible = self.layout.visible(t);
        let scale = w.scale_factor();
        let rotation = t.rotation;
        let thumbnails = t.sidebar && t.panel == "pages";
        let key = |page, width: f32, thumbnail| RenderKey {
            page,
            width: (width * scale).round().max(1.) as u32,
            rotation,
            dark,
            invert_images: dark && invert_images,
            thumbnail,
        };
        let mut wanted = visible
            .clone()
            .map(|n| key(n, self.layout.page(n, t).w, false))
            .collect::<Vec<_>>();
        let neighbors = [visible.end, visible.start.saturating_sub(1)];
        if old_page != t.page || (rotated && thumbnails) {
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
                wanted.push(key(n, self.layout.page(n, &self.state).w, false));
            }
        }
        if wanted == self.wanted {
            return;
        }
        self.failed.retain(|k| wanted.contains(k));
        self.rasters.retain(|k, image| {
            // During pinch keep the previous resolution until its replacement arrives.
            let keep = wanted.iter().any(|next| {
                k.page == next.page
                    && k.thumbnail == next.thumbnail
                    && k.rotation == next.rotation
                    && k.dark == next.dark
                    && k.invert_images == next.invert_images
            });
            if !keep {
                let _ = w.drop_image(image.clone());
            }
            keep
        });
        let retained = |n: &usize| wanted.iter().any(|k| !k.thumbnail && k.page == *n);
        self.text.retain(|n, _| retained(n));
        self.links.retain(|n, _| retained(n));
        let missing = wanted
            .iter()
            .copied()
            .filter(|k| !self.rasters.contains_key(k) && !self.failed.contains(k))
            .collect();
        self.engine.as_ref().unwrap().request(missing);
        self.wanted = wanted;
    }
}

impl Viewer {
    pub fn scroll(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let height = self.view[1];
        let tab = self.tab_mut();
        if tab.info.is_none() {
            return;
        }
        tab.pending_hit = None;
        let previous = tab.state.page;
        tab.layout.scroll(&mut tab.state, dx, dy);
        if previous != tab.state.page {
            sidebar::reveal(tab, height);
        }
        self.changed(cx);
    }
    fn local(&self, pos: Point<Pixels>) -> [f32; 2] {
        [f32::from(pos.x) - self.side, f32::from(pos.y) - self.top]
    }
    fn normalized(&self, page: usize, pos: Point<Pixels>) -> [f32; 2] {
        let t = self.tab();
        let p = t.layout.page(page, &t.state).relative(self.local(pos));
        rotate(p.map(|x| x.clamp(0., 1.)), 360 - t.state.rotation)
    }
    fn press(&mut self, page: usize, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        self.popup = None;
        self.selection = None;
        self.selecting = None;
        let pos = self.normalized(page, e.position);
        let tab = self.tab();
        match self.tool {
            Some(Tool::Draw(kind)) => {
                let Some(color) = self.color else {
                    self.message(tr("chooseDrawingColor"), w, cx);
                    return;
                };
                let points = if kind == Shape::Pencil {
                    vec![pos]
                } else {
                    vec![pos, pos]
                };
                self.stroke = Some(Drawing {
                    page,
                    kind,
                    width: self.width,
                    color,
                    points,
                });
            }
            Some(Tool::Erase) => {
                let size = tab.info.as_ref().unwrap().pages[page - 1].map(|s| s * tab.state.zoom);
                self.edit(Operation::Erase(page, pos, size), w, cx);
            }
            None => {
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
                    if e.click_count >= 2 {
                        let glyphs = &text.glyphs;
                        let word = |j: usize| {
                            glyphs[j].line == glyphs[i].line
                                && (e.click_count >= 3 || !glyphs[j].ch.is_whitespace())
                        };
                        while a > 0 && word(a - 1) {
                            a -= 1;
                        }
                        while b + 1 < glyphs.len() && word(b + 1) {
                            b += 1;
                        }
                    }
                    if e.click_count == 1 {
                        self.selecting = Some((page, i));
                    } else {
                        self.selection = Some(Selection {
                            start: (page, a),
                            end: (page, b),
                        });
                    }
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(page) = self.stroke.as_ref().map(|d| d.page) {
            let mut end = self.normalized(page, pos);
            let size = self.tab().info.as_ref().unwrap().pages[page - 1];
            let d = self.stroke.as_mut().unwrap();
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
        } else if let Some(start) = self.selecting {
            let t = self.tab();
            let y = self.local(pos)[1];
            let Some(page) = t.layout.visible(&t.state).find(|n| {
                let p = t.layout.page(*n, &t.state);
                y >= p.y && y <= p.y + p.h
            }) else {
                return;
            };
            let p = self.normalized(page, pos);
            if let Some(index) = t.text.get(&page).and_then(|text| text.nearest(p)) {
                self.selection = Some(Selection {
                    start,
                    end: (page, index),
                });
                cx.notify();
            }
        }
    }
    pub fn finish_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.selecting = None;
        if let Some(d) = self.stroke.take() {
            self.edit(Operation::Draw(d), w, cx);
        }
    }

    pub fn pages(&mut self, theme: Theme, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.view;
        let dark = self.dark_paper;
        let invert = self.invert;
        // GPUI reports blur after drawing, too late to preserve the input here.
        let editing = self.number.read(cx).focus_handle.is_focused(w);
        if !editing {
            self.commit_number(w, cx);
        }
        self.tab_mut().schedule(view, dark, invert, w);
        let t = self.tab();
        if !editing {
            let page = t.state.page.to_string();
            if self.number.read(cx).content.as_ref() != page.as_str() {
                self.number.update(cx, |field, cx| field.set(page, w, cx));
            }
        }
        let mut container = div()
            .id("viewer")
            .relative()
            .overflow_hidden()
            .w(px(view[0]))
            .h(px(view[1]))
            .bg(rgb(theme.viewer))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, w, cx| {
                    v.popup = None;
                    v.selection = None;
                    w.focus(&v.focus, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| v.drag(e.position, cx)))
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(36.));
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                if e.modifiers.control || e.modifiers.platform {
                    v.zoom(
                        v.tab().state.zoom * (dy * 0.002).exp(),
                        Some(v.local(e.position)),
                        cx,
                    );
                } else if e.modifiers.shift && dx == 0. {
                    v.scroll(-dy, 0., cx);
                } else {
                    v.scroll(-dx, -dy, cx);
                }
            }))
            .on_pinch(cx.listener(|v, e: &PinchEvent, _, cx| {
                v.zoom(
                    v.tab().state.zoom * (1. + e.delta),
                    Some(v.local(e.position)),
                    cx,
                );
            }));
        for n in t.layout.visible(&t.state) {
            let p = t.layout.page(n, &t.state);
            let selection = self
                .selection
                .and_then(|sel| {
                    let text = t.text.get(&n)?;
                    Some(text.rects(sel.range(n, text.glyphs.len())?))
                })
                .unwrap_or_default();
            let mut page = div()
                .id(("page", n))
                .aria_label(tr("page").replace("{page}", &n.to_string()))
                .absolute()
                .left(px(p.x))
                .top(px(p.y))
                .w(px(p.w))
                .h(px(p.h))
                .overflow_hidden()
                .shadow_sm()
                .bg(rgb(if dark { 0x232428 } else { 0xffffff }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e, w, cx| v.press(n, e, w, cx)),
                );
            if let Some(image) = t.image(n, false) {
                page = page.child(img(image).size_full().object_fit(ObjectFit::Fill));
            } else if t.failed.iter().any(|k| k.page == n && !k.thumbnail) {
                page = page.child(tr("unableToRenderPage"));
            }
            if self.tool.is_none()
                && let Some(links) = t.links.get(&n)
            {
                for (i, link) in links.iter().enumerate() {
                    let [x, y, r, b] = link.rect;
                    let a = rotate([x, y], t.state.rotation);
                    let b = rotate([r, b], t.state.rotation);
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
                            .left(px(a[0].min(b[0]) * p.w))
                            .top(px(a[1].min(b[1]) * p.h))
                            .w(px((a[0] - b[0]).abs() * p.w))
                            .h(px((a[1] - b[1]).abs() * p.h))
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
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
            container = container.child(page.child(overlay(
                n,
                t.state.rotation,
                self.edits(),
                self.stroke.as_ref(),
                &selection,
                &t.hits,
                t.state.selected,
            )));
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
        // Avoid intercepting the last few pixels of a selection or drawing.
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
