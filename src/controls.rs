use crate::{
    annotations::{COLORS, Shape, Style},
    i18n::tr,
    sidebar,
    storage::SavedWindow,
    viewer::{Operation, Selection, Tab, Tool, Viewer},
};
use gpui::{prelude::*, *};

pub const TOOL_KEYS: &[(&str, &str)] = &[
    ("a", "drawingTools"),
    ("p", "pencil"),
    ("m", "highlighter"),
    ("r", "rectangle"),
    ("c", "circle"),
    ("e", "eraser"),
    ("u", "underline"),
    ("s", "strikethrough"),
    ("x", "doneDrawing"),
];
pub const SWATCHES: [&str; 7] = ["red", "green", "blue", "yellow", "pink", "black", "white"];
pub const HIGHLIGHT_KEYS: [(&str, usize); 4] = [
    ("shift-y", 3),
    ("shift-g", 1),
    ("shift-b", 2),
    ("shift-p", 4),
];
pub const WIDTHS: [(&str, f32); 3] = [("thin", 2.), ("medium", 4.), ("thick", 8.)];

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
        self.jump(page, pos, cx);
        if self.number.read(cx).edited() {
            self.reset_number(w, cx);
        }
        w.focus(&self.focus, cx);
    }
    fn entered_page(&self, step: i8, cx: &App) -> usize {
        let input = self.number.read(cx);
        let value = input.content.trim().parse::<f64>().unwrap_or_default();
        // arrows step to integers while enter and blur round to nearest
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
    pub(crate) fn has_selection(&self) -> bool {
        self.selection.is_some() && self.selecting.is_none()
    }

    pub(crate) fn uses_ink(&self) -> bool {
        matches!(self.tab().tools.active, Some(Tool::Select | Tool::Draw(_)))
            && !self.has_selection()
    }

    pub(crate) fn uses_highlighter(&self) -> bool {
        self.tab().tools.active == Some(Tool::Highlight) || self.has_selection()
    }

    fn set_tool(&mut self, tool: Option<Tool>) {
        self.stroke = None;
        if self.selecting.take().is_some() || matches!(tool, Some(Tool::Draw(_) | Tool::Erase)) {
            self.selection = None;
        }
        self.tab_mut().tools.active = tool;
    }

    fn tool_button(&self, tool: Tool) -> &FocusHandle {
        let i = Tool::ALL.iter().position(|&t| t == tool).unwrap();
        &self.tool_buttons[i]
    }

    fn choose_tool(&mut self, tool: Tool, w: &mut Window, cx: &mut Context<Self>) {
        let tools = &self.tab().tools;
        if self.has_selection()
            && let Some(style) = tool.style(tools.highlight)
        {
            self.set_tool(tools.active.map(|_| Tool::Select));
            self.markup(Some(style), w, cx);
        } else {
            self.set_tool(Some(if tools.active == Some(tool) {
                Tool::Select
            } else {
                tool
            }));
        }
        if self.drawing_focus.contains_focused(w, cx) {
            w.focus(self.tool_button(tool), cx);
        } else {
            w.focus(&self.focus, cx);
        }
    }

    pub(crate) fn highlight_with(&mut self, color: u32, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_mut().tools.highlight = color;
        if self.tab().tools.active != Some(Tool::Highlight) || self.has_selection() {
            self.choose_tool(Tool::Highlight, w, cx);
        }
        cx.notify();
    }

    pub(crate) fn markup(&mut self, style: Option<Style>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selection.take() else {
            self.message(tr("selectTextFirst"), w, cx);
            return;
        };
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
            "drawingTools" if self.tab().tools.active.is_none() => {
                self.set_tool(Some(Tool::Select));
                w.focus(self.tool_button(Tool::Draw(Shape::Pencil)), cx);
            }
            "drawingTools" | "doneDrawing" => {
                self.set_tool(None);
                w.focus(
                    if name == "drawingTools" {
                        self.tools_return_focus()
                    } else {
                        &self.focus
                    },
                    cx,
                );
            }
            "undo" | "redo" => {
                // mouse-up must not commit a new edit after history changed
                self.stroke = None;
                if self.selecting.take().is_some() {
                    self.selection = None;
                }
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
            "removeMarkup" => self.markup(None, w, cx),
            _ if let Some(tool) = Tool::ALL.into_iter().find(|t| t.name() == name) => {
                self.choose_tool(tool, w, cx);
            }
            _ if let Some(i) = SWATCHES.iter().position(|&v| v == name) => {
                if self.uses_highlighter() {
                    return self.highlight_with(COLORS[i], w, cx);
                }
                if self.uses_ink() {
                    self.tab_mut().tools.ink = COLORS[i];
                }
            }
            _ if self.uses_ink()
                && let Some(&(_, width)) = WIDTHS.iter().find(|(key, _)| *key == name) =>
            {
                self.tab_mut().tools.width = width;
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
            if m.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            self.reveal_focused_link(w, cx);
            return;
        }
        if k == "tab" && m.control {
            let n = self.tabs.len();
            self.activate((self.active + if m.shift { n - 1 } else { 1 }) % n, w, cx);
            return;
        }
        if k == "escape" {
            if search {
                self.command("pages", w, cx);
            } else if number {
                self.reset_number(w, cx);
            } else {
                self.tab_mut().pending_hit = None;
                let in_toolbar = self.drawing_focus.contains_focused(w, cx);
                self.set_tool(None);
                self.selection = None;
                if in_toolbar {
                    w.focus(self.tools_return_focus(), cx);
                    cx.notify();
                    return;
                }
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
            // enter and tab share the page field's blur handler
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
                if self.tab().tools.active.is_none() {
                    self.set_tool(Some(Tool::Select));
                }
                w.focus(
                    if k == "up" {
                        &self.done_tool
                    } else {
                        &self.tool_buttons[0]
                    },
                    cx,
                );
                cx.stop_propagation();
                cx.notify();
            } else if self.drawing_focus.contains_focused(w, cx) && k != "space" {
                let first = &self.tool_buttons[0];
                if matches!(k, "left" | "up") {
                    if first.is_focused(w) {
                        w.focus(&self.done_tool, cx);
                    } else {
                        w.focus_prev(cx);
                    }
                } else if self.done_tool.is_focused(w) {
                    w.focus(first, cx);
                } else {
                    w.focus_next(cx);
                }
                cx.stop_propagation();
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
                _ if self.tab().info.is_some()
                    && let Some(&(_, i)) = HIGHLIGHT_KEYS
                        .iter()
                        .find(|(key, _)| key.strip_prefix("shift-") == Some(k)) =>
                {
                    self.highlight_with(COLORS[i], w, cx);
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
                _ if let Some(&(_, name)) = TOOL_KEYS.iter().find(|(key, _)| *key == k) => name,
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
                _ if self.tab().tools.active.is_some() => match k.parse::<usize>() {
                    Ok(n @ 1..=7) => SWATCHES[n - 1],
                    Ok(n @ (0 | 8 | 9)) => WIDTHS[(n + 2) % 10].0,
                    _ => return,
                },
                _ => return,
            }
        };
        self.command(name, w, cx);
        cx.stop_propagation();
    }
}
