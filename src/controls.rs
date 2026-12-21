use crate::{
    annotations::{COLORS, Shape, Style},
    i18n::tr,
    sidebar,
    storage::SavedWindow,
    viewer::{Operation, Popup, Selection, Tab, Tool, Viewer},
};
use gpui::{prelude::*, *};

pub const SWATCHES: [&str; 7] = ["red", "green", "blue", "yellow", "pink", "black", "white"];
pub const WIDTHS: [&str; 3] = ["thin", "medium", "thick"];

impl Viewer {
    pub(crate) fn has_native_toolbar(&self) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        return self.native_toolbar.is_some();
        #[cfg(not(any(windows, target_os = "macos")))]
        false
    }

    pub(crate) fn tools_return_focus(&self) -> &FocusHandle {
        if self.has_native_toolbar() {
            &self.focus
        } else {
            &self.tools_button
        }
    }

    pub(crate) fn command_available(&self, command: &str) -> bool {
        let tab = self.tab();
        match command {
            "toggleSidebar" => tab.info.is_some(),
            "lightPages" => self.dark,
            "invertImages" => self.dark_paper,
            "previousPage" => tab.state.page > 1,
            "nextPage" => tab
                .info
                .as_ref()
                .is_some_and(|info| tab.state.page < info.pages.len()),
            "zoomIn" => tab.state.zoom < 3.,
            "zoomOut" => tab.state.zoom > 0.4,
            _ => true,
        }
    }

    pub(super) fn reset_number(&self, w: &Window, cx: &mut Context<Self>) {
        let page = self.tab().state.page.to_string();
        self.number.update(cx, |field, cx| field.set(page, w, cx));
    }
    pub fn go(
        &mut self,
        page: usize,
        pos: Option<[f32; 2]>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.jump(page, pos, cx);
        if self.number.read(cx).edited() {
            self.reset_number(w, cx);
        }
        w.focus(&self.focus, cx);
    }
    fn entered_page(&self, step: i8, cx: &App) -> usize {
        let input = self.number.read(cx);
        let value = input.content.trim().parse::<f64>().unwrap_or_default();
        // Arrow keys step to the next integer. Enter and blur round to the nearest.
        let page = match step {
            1 => value.floor() + 1.,
            -1 => value.ceil() - 1.,
            _ => value.round(),
        };
        let total = self.tab().info.as_ref().map_or(1, |info| info.pages.len());
        (page as usize).min(total).max(1)
    }
    pub(super) fn commit_number(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.number.read(cx).edited() {
            self.jump(self.entered_page(0, cx), None, cx);
            self.reset_number(w, cx);
        }
    }
    pub(crate) fn jump(&mut self, page: usize, pos: Option<[f32; 2]>, cx: &mut Context<Self>) {
        self.stroke = None;
        self.selecting = None;
        let height = self.view[1];
        let tab = self.tab_mut();
        if tab.info.is_none() {
            return;
        }
        tab.pending_hit = None;
        tab.hold_view();
        tab.layout.go(&mut tab.state, page, pos);
        sidebar::reveal_thumbnail(tab, height);
        self.changed(cx);
    }
    pub fn move_hit(&mut self, step: isize, w: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab_mut();
        if tab.searching {
            tab.pending_hit = Some(step);
            if self.number.read(cx).edited() {
                self.reset_number(w, cx);
            }
            return;
        }
        if tab.hits.is_empty() {
            return;
        }
        let current = tab
            .state
            .selected
            .map(|i| i as isize)
            .unwrap_or(if step < 0 { 0 } else { -1 });
        let next = (current + step).rem_euclid(tab.hits.len() as isize) as usize;
        self.select_hit(next, w, cx)
    }
    pub fn select_hit(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let height = self.view[1];
        if i >= self.tab().hits.len() {
            return;
        }
        self.stroke = None;
        self.selecting = None;
        let tab = self.tab_mut();
        tab.hold_view();
        let hit = &tab.hits[i];
        tab.state.selected = Some(i);
        tab.layout
            .reveal_match(&mut tab.state, hit.page, &hit.rects);
        sidebar::reveal(tab, height);
        self.reset_number(w, cx);
        self.changed(cx);
    }
    pub fn zoom(
        &mut self,
        zoom: f32,
        anchor: Option<crate::layout::ZoomAnchor>,
        cx: &mut Context<Self>,
    ) {
        let view = self.view;
        let window_width = view[0] + self.side;
        let t = self.tab_mut();
        let Some(info) = &t.info else { return };
        t.pending_hit = None;
        let previous = t.state.page;
        let anchor = anchor.or_else(|| t.layout.anchor(&t.state, view.map(|d| d / 2.)));
        t.state.zoom = zoom.clamp(0.4, 3.);
        t.state.fit = false;
        t.layout
            .update(&info.pages, &mut t.state, view, window_width, anchor);
        if previous != t.state.page {
            sidebar::reveal_thumbnail(t, view[1]);
        }
        self.changed(cx);
    }
    fn stop_drawing(&mut self) {
        self.tool = None;
        self.stroke = None;
    }
    fn show_highlighter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_drawing();
        self.popup = Some(Popup::Markup);
        let current = COLORS
            .iter()
            .position(|&c| Some(c) == self.color)
            .unwrap_or(0);
        w.focus(&self.swatches[current], cx);
    }
    fn markup(&mut self, style: Option<Style>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selection.take() else {
            self.message(tr("selectTextFirst"), w, cx);
            return;
        };
        if self.popup.take().is_some() {
            w.focus(self.tools_return_focus(), cx);
        }
        let tab = self.tab();
        if style.is_none()
            && sel.start == (1, 0)
            && sel.end == (tab.info.as_ref().unwrap().pages.len(), usize::MAX)
        {
            self.edit(Operation::Clear, w, cx);
        } else {
            self.edit(Operation::Resolve(sel, style), w, cx);
        }
    }
    fn copy(&mut self, cx: &mut App) {
        let Some(sel) = self.selection else { return };
        let tab = self.tab_mut();
        tab.copy_id += 1;
        if sel.start.0 != sel.end.0 || !tab.text.contains_key(&sel.start.0) {
            tab.engine
                .as_ref()
                .unwrap()
                .copy(tab.copy_id, sel.start, sel.end);
            return;
        }
        let page = sel.start.0;
        let text = &tab.text[&page];
        let Some(range) = sel.range(page, text.glyphs.len()) else {
            return;
        };
        let text = text.copy(range);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
    fn pick(&mut self, w: &Window, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("open").into()),
        });
        cx.spawn_in(w, async move |v, cx| {
            let result = choice.await;
            let _ = v.update_in(cx, |v, w, cx| match result {
                Ok(Ok(Some(paths))) => v.open_paths(paths, w, cx),
                Ok(Ok(None)) => {}
                _ => v.message(tr("unableToOpenFile"), w, cx),
            });
        })
        .detach();
    }

    pub fn command(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            match name {
                "cancel" => self.finish_open(w, cx),
                "submit" => self.submit(w, cx),
                _ => {}
            }
            return;
        }
        if matches!(
            name,
            "toggleSidebar" | "pages" | "contents" | "find" | "pageNumber"
        ) {
            self.popup = None;
        }
        let doc = self.tab().info.is_some();
        if !self.command_available(name) {
            return;
        }
        let page = self.tab().state.page;
        let zoom = self.tab().state.zoom;
        let h = self.view[1];
        match name {
            "newTab" => {
                let id = self.next_tab_id();
                self.tabs.push(Tab {
                    id,
                    strip_id: id,
                    ..Tab::default()
                });
                self.activate(self.tabs.len() - 1, w, cx);
            }
            "newWindow" => crate::open_window(SavedWindow::default(), vec![], None, cx),
            "closeTab" => return self.close_tab(self.active, w, cx),
            "closeWindow" => {
                if self.closing(w, cx, true) {
                    w.remove_window();
                }
                return;
            }
            "open" => self.pick(w, cx),
            "darkMode" => return crate::appearance::Appearance::toggle(cx),
            "lightPages" | "invertImages" => {
                let mut prefs = self.store.preferences();
                if name == "lightPages" {
                    prefs.light_pages = !prefs.light_pages;
                } else {
                    prefs.invert_images = !prefs.invert_images;
                }
                if let Err(e) = self.store.save_preferences(prefs) {
                    eprintln!("{e}");
                } else {
                    self.update_other_windows(w, cx, |v, w, cx| {
                        v.appearance(w, cx);
                        cx.notify();
                    });
                }
                self.appearance(w, cx);
            }
            _ if !doc => return,
            "copy" => self.copy(cx),
            "selectAll" => {
                self.selection = Some(Selection {
                    start: (1, 0),
                    end: (self.tab().info.as_ref().unwrap().pages.len(), usize::MAX),
                });
            }
            "toggleSidebar" => {
                let t = self.tab_mut();
                t.state.sidebar = !t.state.sidebar;
                if t.state.sidebar {
                    sidebar::reveal(t, h);
                } else {
                    t.pending_hit = None;
                }
                w.focus(&self.focus, cx);
            }
            "pages" | "contents" | "find" => {
                let t = self.tab_mut();
                t.state.sidebar = true;
                if name != "find" {
                    t.pending_hit = None;
                }
                t.state.panel = if name == "find" { "search" } else { name }.into();
                sidebar::reveal(t, h);
                if name == "find" {
                    self.search.update(cx, |i, cx| i.select(w, cx));
                } else {
                    w.focus(&self.focus, cx);
                }
            }
            "clearFind" => self.search.update(cx, |i, cx| {
                i.set(String::new(), w, cx);
                i.select(w, cx);
            }),
            "previousMatch" => self.move_hit(-1, w, cx),
            "nextMatch" => self.move_hit(1, w, cx),
            "previousPage" => self.go(page - 1, None, w, cx),
            "nextPage" => self.go(page + 1, None, w, cx),
            "pageNumber" => self.number.update(cx, |i, cx| i.select(w, cx)),
            "zoomIn" => self.zoom(zoom + 0.15, None, cx),
            "zoomOut" => self.zoom(zoom - 0.15, None, cx),
            "fitWidth" => {
                let tab = self.tab_mut();
                tab.pending_hit = None;
                tab.state.fit = true;
            }
            "rotatePages" => {
                let tab = self.tab_mut();
                tab.pending_hit = None;
                tab.state.rotation = (tab.state.rotation + 90) % 360;
            }
            "drawingTools" if self.popup.is_some() => {
                self.popup = None;
                w.focus(self.tools_return_focus(), cx);
            }
            "drawingTools" => {
                self.popup = Some(Popup::Drawing);
                w.focus(&self.first_tool, cx);
            }
            "highlighter" if self.popup == Some(Popup::Markup) => {
                self.popup = Some(Popup::Drawing);
                w.focus(&self.highlighter, cx);
            }
            "highlighter" => {
                self.show_highlighter(w, cx);
            }
            "lineWidth" => {
                self.popup = Some(Popup::Width);
                let i = if self.width == 2. {
                    0
                } else if self.width == 4. {
                    1
                } else {
                    2
                };
                w.focus(&self.widths[i], cx);
            }
            "pencil" | "rectangle" | "circle" | "eraser" | "doneDrawing" => {
                let tool = match name {
                    "pencil" => Some(Tool::Draw(Shape::Pencil)),
                    "rectangle" => Some(Tool::Draw(Shape::Rectangle)),
                    "circle" => Some(Tool::Draw(Shape::Circle)),
                    "eraser" => Some(Tool::Erase),
                    _ => None,
                };
                self.stroke = None;
                self.tool = if self.tool == tool { None } else { tool };
                self.popup = None;
                w.focus(&self.focus, cx);
            }
            "resetColor" => {
                self.color = None;
                self.popup = None;
                w.focus(self.tools_return_focus(), cx);
            }
            "undo" | "redo" => {
                // Mouse-up must not commit a new edit after history changed.
                self.stroke = None;
                let operation = if name == "undo" {
                    Operation::Undo
                } else {
                    Operation::Redo
                };
                self.edit(operation, w, cx);
                if let Some(edits) = self.edits() {
                    if self.undo_button.is_focused(w) && !edits.can_undo() && edits.can_redo() {
                        w.focus(&self.redo_button, cx);
                    } else if self.redo_button.is_focused(w)
                        && !edits.can_redo()
                        && edits.can_undo()
                    {
                        w.focus(&self.undo_button, cx);
                    }
                }
            }
            "underline" => self.markup(Some(Style::Underline), w, cx),
            "strikethrough" => self.markup(Some(Style::Strike), w, cx),
            "removeMarkup" => self.markup(None, w, cx),
            _ if SWATCHES.contains(&name) => {
                let color = COLORS[SWATCHES.iter().position(|v| *v == name).unwrap()];
                self.color = Some(color);
                if self.popup == Some(Popup::Markup) {
                    self.markup(Some(Style::Highlight(color)), w, cx);
                }
            }
            _ if WIDTHS.contains(&name) => {
                self.width = match name {
                    "thin" => 2.,
                    "medium" => 4.,
                    _ => 8.,
                };
                if self.popup == Some(Popup::Width) {
                    self.popup = Some(Popup::Drawing);
                    w.focus(&self.width_button, cx);
                }
            }
            _ => return,
        }
        self.changed(cx);
    }
    pub fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let number = self.number.read(cx).focus_handle.is_focused(w);
        let search = self.search.read(cx).focus_handle.is_focused(w);
        if (search && self.search.read(cx).composing())
            || (number && self.number.read(cx).composing())
            || (self.modal.is_some() && self.password.read(cx).composing())
        {
            return;
        }
        if (matches!(k, "f3" | "escape" | "tab") || (!number && !search && self.modal.is_none()))
            && !matches!(
                k,
                "left"
                    | "right"
                    | "up"
                    | "down"
                    | "space"
                    | "pageup"
                    | "pagedown"
                    | "="
                    | "+"
                    | "-"
            )
            && self.repeated_key(e)
        {
            cx.stop_propagation();
            return;
        }
        if self.modal.is_some() {
            let input = &self.password.read(cx).focus_handle;
            match k {
                "tab" => {
                    let order = [input, &self.cancel_focus, &self.submit_focus];
                    let index = order.iter().position(|f| f.is_focused(w)).unwrap_or(0);
                    let next = order[(index + if m.shift { 2 } else { 1 }) % 3].clone();
                    w.focus(&next, cx);
                }
                "enter" if input.is_focused(w) => self.submit(w, cx),
                "escape" => self.finish_open(w, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        #[cfg(windows)]
        if k == "f6"
            && !m.modified()
            && let Some(bar) = &self.native_toolbar
        {
            bar.focus();
            cx.stop_propagation();
            return;
        }
        if k == "f3" && (m.control || m.alt || m.platform) {
            return;
        }
        if matches!(k, "tab" | "escape" | "f3") || (k == "enter" && (number || search)) {
            cx.stop_propagation();
        }
        if k == "tab" && !m.control {
            if m.shift && self.popup.is_some() && self.first_tool.is_focused(w) {
                w.focus(self.tools_return_focus(), cx);
            } else if m.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            self.reveal_focused_link(w, cx);
            if self.popup.is_some() && !self.palette_focus.contains_focused(w, cx) {
                // A deferred panel renders after the rest of the window. Resume
                // the toolbar's order when leaving its last control.
                if !m.shift {
                    w.focus(self.tools_return_focus(), cx);
                    w.focus_next(cx);
                }
                self.popup = None;
                cx.notify();
            }
            return;
        }
        if k == "tab" && m.control {
            let n = self.tabs.len();
            self.activate((self.active + if m.shift { n - 1 } else { 1 }) % n, w, cx);
            return;
        }
        if k == "escape" {
            if self.popup.take().is_some() {
                w.focus(self.tools_return_focus(), cx);
                cx.notify();
                return;
            }
            if search {
                self.command("pages", w, cx);
            } else if number {
                self.reset_number(w, cx);
            } else {
                self.tab_mut().pending_hit = None;
                self.tool = None;
                self.selection = None;
                self.selecting = None;
                self.stroke = None;
            }
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if number && matches!(k, "up" | "down") && !m.modified() {
            let step = if k == "up" { 1 } else { -1 };
            let page = self.entered_page(step, cx).to_string();
            self.number.update(cx, |input, cx| {
                if input.content.as_ref() != page {
                    input.select(w, cx);
                    input.replace_text_in_range(None, &page, w, cx);
                }
            });
            cx.stop_propagation();
            return;
        }
        if k == "enter" && number && !self.number.read(cx).composing() {
            // Enter and Tab share the page field's blur handler.
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if k == "f3" || (k == "enter" && search && !self.search.read(cx).composing()) {
            self.move_hit(if m.shift { -1 } else { 1 }, w, cx);
            return;
        }
        if !self.focus.is_focused(w) && matches!(k, "left" | "right" | "up" | "down" | "space") {
            if self.tools_button.is_focused(w) && matches!(k, "up" | "down") {
                self.popup = Some(Popup::Drawing);
                w.focus(
                    if k == "up" {
                        &self.done_tool
                    } else {
                        &self.first_tool
                    },
                    cx,
                );
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if m.alt {
            return;
        }
        let name = if m.platform || m.control {
            match k {
                "=" | "+" => "zoomIn",
                "-" => "zoomOut",
                _ => return,
            }
        } else if search || number {
            return;
        } else if m.shift {
            match k {
                "r" => "rotatePages",
                "backspace" => "removeMarkup",
                "b" | "g" | "y" | "p" if self.tab().info.is_some() => {
                    self.stop_drawing();
                    let color = COLORS[match k {
                        "b" => 2,
                        "g" => 1,
                        "p" => 4,
                        _ => 3,
                    }];
                    self.color = Some(color);
                    self.markup(Some(Style::Highlight(color)), w, cx);
                    self.changed(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
        } else {
            match k {
                "b" => "toggleSidebar",
                "t" => "pages",
                "o" => "contents",
                "pageup" | "left" => "previousPage",
                "pagedown" | "right" => "nextPage",
                "v" => "fitWidth",
                "g" => "pageNumber",
                "d" => "darkMode",
                "i" => "invertImages",
                "l" => "lightPages",
                "a" => "drawingTools",
                "p" => "pencil",
                "r" => "rectangle",
                "c" => "circle",
                "e" => "eraser",
                "x" => "doneDrawing",
                "m" => "highlighter",
                "u" => "underline",
                "s" => "strikethrough",
                "up" | "down" | "space" if self.tab().info.is_some() => {
                    let dy = match k {
                        "up" => -48.,
                        "down" => 48.,
                        _ => self.view[1] * 0.88,
                    };
                    self.scroll(0., dy, cx);
                    return;
                }
                "home" if self.tab().info.is_some() => {
                    self.go(1, None, w, cx);
                    return;
                }
                "end" if self.tab().info.is_some() => {
                    self.go(usize::MAX, None, w, cx);
                    return;
                }
                _ if self.tool.is_some() || self.popup.is_some() => match k.parse::<usize>() {
                    Ok(n @ 1..=7) => SWATCHES[n - 1],
                    Ok(n @ (0 | 8 | 9)) => WIDTHS[(n + 2) % 10],
                    _ => return,
                },
                _ => return,
            }
        };
        self.command(name, w, cx);
        cx.stop_propagation();
    }
}
