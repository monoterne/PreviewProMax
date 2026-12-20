//! Tabs displaying the same document share one ordered edit history in this window.
//! Only extraction needs the worker. Later gestures wait behind it, including Undo.
use super::{Annotations, Drawing, Event, Info, RenderKey, Selection, Tab, Viewer};
use crate::{
    annotations::{Layers, Markup, Style},
    i18n::tr,
    pdf::MarkupResult,
};
use gpui::{Context, PromptButton, PromptLevel, Window};
use std::collections::{HashSet, VecDeque};

pub enum Operation {
    Draw(Drawing),
    Erase(usize, [f32; 2], [f32; 2]),
    Resolve(Selection, Option<Style>),
    Clear,
    Undo,
    Redo,
}

pub(super) struct History {
    pub annotations: Annotations,
    pending: VecDeque<Operation>,
    owner: u64,
    wrote: bool,
    awaiting_legacy: HashSet<usize>,
}

impl History {
    pub(super) fn new(annotations: Annotations) -> Self {
        Self {
            annotations,
            pending: VecDeque::new(),
            owner: 0,
            wrote: false,
            awaiting_legacy: HashSet::new(),
        }
    }

    pub(super) fn sync(&mut self, tab: &Tab) -> anyhow::Result<()> {
        let changed = self.annotations.sync()?;
        let pages = self.annotations.legacy_pages();
        if pages.is_empty() {
            return Ok(());
        }
        // Each tab has its own worker, even when it shares this history.
        tab.engine
            .as_ref()
            .unwrap()
            .legacy_pages(pages.iter().copied());
        if changed {
            for (&page, text) in &tab.text {
                if !text.legacy_offsets.is_empty() {
                    self.annotations.resolve_legacy(page, text);
                }
            }
            self.awaiting_legacy = self
                .annotations
                .markup()
                .iter()
                .filter(|m| m.legacy.is_some() && m.rects.is_empty())
                .map(|m| m.page)
                .filter(|page| tab.wanted.iter().any(|k| !k.thumbnail && k.page == *page))
                .collect();
            self.refresh_legacy(tab, None);
        }
        Ok(())
    }

    // A cross-window undo can introduce an imported mark after the page was
    // rendered, or while it is still rendering without offsets. Retry once.
    pub(super) fn refresh_legacy(&mut self, tab: &Tab, arriving: Option<RenderKey>) {
        if self.awaiting_legacy.is_empty() {
            return;
        }
        let mut retry = false;
        let mut requested = Vec::new();
        for key in &tab.wanted {
            // While zooming, text from the previous resolution can still
            // be cached. Wait for the current request before retrying it.
            let ready = arriving == Some(*key) || tab.rasters.contains_key(key);
            let stale = ready
                && !key.thumbnail
                && tab.text.get(&key.page).is_some_and(|text| {
                    self.awaiting_legacy.remove(&key.page) && text.legacy_offsets.is_empty()
                });
            retry |= stale;
            // request() replaces the queue, so keep outstanding work too.
            if stale || (!ready && !tab.failed.contains(key)) {
                requested.push(*key);
            }
        }
        if retry {
            tab.engine.as_ref().unwrap().request(requested);
        }
    }

    pub(super) fn saving(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(super) fn owned_by(&self, id: u64) -> bool {
        self.saving() && self.owner == id
    }
    fn advance(&mut self, tab: &Tab) -> anyhow::Result<Option<&'static str>> {
        let mut message = None;
        while let Some(op) = self.pending.pop_front() {
            let wrote = match op {
                Operation::Resolve(selection, style) => {
                    self.sync(tab)?;
                    let page = selection.start.0;
                    if page == selection.end.0
                        && let Some(text) = tab.text.get(&page)
                        && let Some(range) = selection.range(page, text.glyphs.len())
                        && (!self.annotations.legacy_pages().contains(&page)
                            || !text.legacy_offsets.is_empty())
                    {
                        let item = Markup::from_text(page, style.unwrap_or_default(), text, range);
                        self.wrote |= if style.is_some() {
                            self.annotations
                                .mark_with_text(vec![item], |_| Some(text))?
                        } else {
                            self.annotations.remove(&[item])?
                        };
                        continue;
                    }
                    self.owner = tab.id;
                    let engine = tab.engine.as_ref().unwrap();
                    if let Some(style) = style {
                        engine.markup(tab.id, selection.start, selection.end, style);
                    } else {
                        engine.remove_markup(tab.id, selection.start, selection.end);
                    }
                    self.pending.push_front(op);
                    break;
                }
                Operation::Draw(d) => self.annotations.draw(d)?,
                Operation::Erase(n, p, size) => self.annotations.erase(n, p, size)?,
                Operation::Clear => self.annotations.remove_all()?,
                Operation::Undo => {
                    let undone = self
                        .annotations
                        .undo_with_text(|page| tab.text.get(&page))?;
                    if undone {
                        message = Some(tr("editUndone"));
                    }
                    undone
                }
                Operation::Redo => {
                    let redone = self.annotations.redo()?;
                    if redone {
                        message = Some(tr("editRedone"));
                    }
                    redone
                }
            };
            self.wrote |= wrote;
        }
        Ok(message)
    }

    pub(super) fn resolved(
        &mut self,
        tab: &Tab,
        result: MarkupResult,
    ) -> anyhow::Result<Option<&'static str>> {
        let Some(Operation::Resolve(_, style)) = self.pending.pop_front() else {
            anyhow::bail!("unexpected selection result")
        };
        self.wrote |= match (style, result) {
            (Some(_), MarkupResult::Add(items, partial)) => self
                .annotations
                .mark_with_text(items, |page| partial.get(&page))?,
            (None, MarkupResult::Remove(selection)) => self.annotations.remove_pages(selection)?,
            _ => anyhow::bail!("wrong selection result"),
        };
        self.advance(tab)
    }
}

impl Viewer {
    pub(super) fn confirm_legacy(
        &mut self,
        id: u64,
        info: Info,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (layers, revision) = match Layers::legacy_candidate(&self.store, &info) {
            Ok(Some(layers)) => layers,
            Ok(None) => return self.complete_open(info, w, cx),
            Err(error) => {
                eprintln!("{error}");
                self.message(tr("unableToSaveMarkup"), w, cx);
                return self.complete_open(info, w, cx);
            }
        };
        // Keep this tab pending so a batch of files can only show one prompt at a time.
        let tab = self.pending.as_ref().unwrap();
        let mut details = tab.state.path.display().to_string();
        if info.legacy_fingerprint.is_some() {
            details.push_str("\n\n");
            details.push_str(tr("legacyAnnotationsHint"));
        }
        if revision != 0 {
            details.push_str("\n\n");
            details.push_str(tr("mergeAnnotationsHint"));
        }
        // A release delivered to the separate prompt bypasses the viewer.
        if let Some(keys) = &mut self.x11_keys {
            keys.clear();
        }
        let answer = w.prompt(
            PromptLevel::Info,
            &tr("legacyAnnotations").replace("{file}", &tab.name()),
            Some(&details),
            &[
                PromptButton::cancel(tr("skipAnnotations")),
                PromptButton::new(tr("copyAnnotations")),
            ],
            cx,
        );
        cx.spawn_in(w, async move |view, cx| {
            let choice = answer.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if v.pending.as_ref().is_none_or(|tab| tab.id != id) {
                    return;
                }
                if let Ok(index) = choice
                    && let Err(error) =
                        layers.resolve_import(&v.store, &info.fingerprint, revision, index == 1)
                {
                    eprintln!("{error}");
                    v.message(tr("unableToSaveMarkup"), w, cx);
                }
                v.complete_open(info, w, cx);
            });
        })
        .detach();
    }

    pub fn edits(&self) -> Option<&Annotations> {
        self.histories
            .get(&self.tab().info.as_ref()?.fingerprint)
            .map(|h| &h.annotations)
    }

    pub fn edit(&mut self, operation: Operation, w: &Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        let Some(info) = &tab.info else { return };
        let Some(history) = self.histories.get_mut(&info.fingerprint) else {
            self.message(tr("unableToSaveMarkup"), w, cx);
            return;
        };
        history.pending.push_back(operation);
        if history.pending.len() == 1 {
            let result = history.advance(tab);
            self.edit_result(self.active, result, w, cx);
        }
    }

    pub(super) fn edit_result(
        &mut self,
        index: usize,
        result: anyhow::Result<Option<&'static str>>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(info) = &self.tabs[index].info
            && let Some(history) = self.histories.get_mut(&info.fingerprint)
        {
            if result.is_err() {
                // In particular, do not undo an earlier edit if this selection failed.
                history.pending.clear();
            }
            if std::mem::take(&mut history.wrote) {
                let key = info.fingerprint.clone();
                self.update_other_windows(w, cx, move |v, w, cx| {
                    if v.tab()
                        .info
                        .as_ref()
                        .is_some_and(|info| info.fingerprint == key)
                    {
                        v.sync(w, cx);
                        cx.notify();
                    }
                });
            }
        }
        match result {
            Err(error) => {
                eprintln!("{error}");
                self.message(tr("unableToSaveMarkup"), w, cx);
            }
            Ok(Some(text)) if index == self.active => self.message(text, w, cx),
            _ => {}
        }
        cx.notify();
    }

    // GPUI destroys windows before polling asynchronous quit handlers. Drain only
    // outstanding writes while their workers and receivers are still alive.
    pub(super) fn finish_writes(&mut self, index: usize) -> anyhow::Result<()> {
        let tab = &self.tabs[index];
        let Some(history) = tab
            .info
            .as_ref()
            .and_then(|i| self.histories.get_mut(&i.fingerprint))
        else {
            return Ok(());
        };
        if history.pending.is_empty() || history.owner != tab.id {
            return Ok(());
        }
        tab.engine.as_ref().unwrap().pause(true);
        let events = tab.events.as_ref().unwrap();
        while !history.pending.is_empty() {
            // The foreground listener can still own the next wakeup, but cannot
            // run during shutdown. A second blocking receiver would miss it.
            let event = match events.try_recv() {
                Ok(event) => event,
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                Err(async_channel::TryRecvError::Closed) => anyhow::bail!("document worker closed"),
            };
            match event {
                Event::Markup(_, items) => {
                    history.resolved(tab, items)?;
                }
                Event::MarkupFailed(_, error) | Event::Failed(error) => anyhow::bail!("{error}"),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::tests::{mount, wait, wait_until};
    use gpui::TestAppContext;

    #[gpui::test]
    fn matching_prefixes_require_a_separate_choice_and_never_share_edits(cx: &mut TestAppContext) {
        import_pair(cx, None);
    }

    #[gpui::test]
    fn linux_import_dialog_accepts_keyboard_choices_and_resumes_queue(cx: &mut TestAppContext) {
        import_pair(cx, Some(["tab escape", "tab enter"]));
    }

    #[gpui::test]
    fn linux_import_dialog_defaults_to_skip_and_supports_reverse_tab(cx: &mut TestAppContext) {
        import_pair(cx, Some(["enter", "shift-tab space"]));
    }

    fn import_pair(cx: &mut TestAppContext, keys: Option<[&'static str; 2]>) {
        if keys.is_some() {
            cx.update(crate::chrome::prompt::setup);
        }
        let (dir, view, cx) = mount(cx);
        let mut bytes = crate::smoke::PDF.to_vec();
        let page = bytes.windows(8).position(|s| s == b"(Page 3)").unwrap();
        assert!(page > 1024);
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        for (file, label) in [(&a, b'A'), (&b, b'B')] {
            bytes[page + 6] = label;
            std::fs::write(file, &bytes).unwrap();
        }
        let mark = Markup {
            page: 3,
            rects: vec![[0.1, 0.1, 0.3, 0.2]],
            ..Default::default()
        };
        let legacy = view.update_in(cx, |v, w, cx| {
            let key = v
                .tab()
                .info
                .as_ref()
                .unwrap()
                .legacy_fingerprint
                .clone()
                .unwrap();
            let mut original = Annotations::open(&v.store, &key).unwrap();
            original.mark(vec![mark.clone()]).unwrap();
            v.open_paths(vec![a.clone(), b.clone()], w, cx);
            key
        });
        let prompts = cx.clone();
        if let Some(keys) = keys {
            for (index, keys) in keys.into_iter().enumerate() {
                wait_until(cx, "annotation prompt", |cx| {
                    cx.update(|w, _| w.has_active_prompt())
                });
                if index == 1 {
                    // A key still held from the previous dialog must not answer this one.
                    for key in ["enter", "space"] {
                        let keystroke = gpui::Keystroke::parse(key).unwrap();
                        cx.simulate_event(gpui::KeyDownEvent {
                            keystroke: keystroke.clone(),
                            is_held: true,
                            prefer_character_input: false,
                        });
                        cx.simulate_event(gpui::KeyUpEvent { keystroke });
                        cx.run_until_parked();
                        assert!(cx.update(|w, _| w.has_active_prompt()), "held {key}");
                    }
                }
                for key in keys.split_whitespace() {
                    cx.simulate_keystrokes(key);
                    if matches!(key, "enter" | "space" | "escape") {
                        // X11 repeats do not set is_held. Only the release should answer.
                        cx.simulate_keystrokes(key);
                        assert!(cx.update(|w, _| w.has_active_prompt()));
                    }
                    cx.simulate_event(gpui::KeyUpEvent {
                        keystroke: gpui::Keystroke::parse(key).unwrap(),
                    });
                }
            }
        } else {
            for (file, choice) in [("a.pdf", "skipAnnotations"), ("b.pdf", "copyAnnotations")] {
                wait(&view, cx, "annotation prompt", |_| {
                    prompts.has_pending_prompt()
                });
                assert!(cx.pending_prompt().unwrap().0.contains(file));
                cx.simulate_prompt_answer(tr(choice));
            }
        }
        wait(&view, cx, "queued files", |v| v.pending.is_none());
        view.update_in(cx, |v, w, cx| {
            assert_eq!(v.histories.len(), 3);
            assert_eq!(v.edits().unwrap().markup(), std::slice::from_ref(&mark));
            v.edit(Operation::Clear, w, cx);
            assert!(v.edits().unwrap().markup().is_empty());
            assert_eq!(
                Annotations::open(&v.store, &legacy).unwrap().markup(),
                &[mark]
            );
            v.close_tab(2, w, cx);
            assert!(v.edits().unwrap().markup().is_empty());
            v.close_tab(1, w, cx);
            v.open_paths(vec![a, b], w, cx);
        });
        wait(&view, cx, "reopen", |v| {
            v.pending.is_none() || prompts.has_pending_prompt()
        });
        assert!(!cx.has_pending_prompt());
        view.read_with(cx, |v, _| {
            assert_eq!(v.tabs.len(), 3);
            assert!(v.edits().unwrap().markup().is_empty());
        });
    }

    fn imported_marks(v: &Viewer, data: &str) -> Annotations {
        // Seed the isolated profile with the unresolved geometry left by import.
        let key = &v.tab().info.as_ref().unwrap().fingerprint;
        let db =
            rusqlite::Connection::open(v.store.directory().join("annotations.sqlite3")).unwrap();
        db.execute(
            "INSERT INTO documents(fingerprint, revision, data) VALUES (?1, 1, ?2)",
            rusqlite::params![key, data],
        )
        .unwrap();
        Annotations::open(&v.store, key).unwrap()
    }

    fn imported_underline(v: &Viewer) -> Annotations {
        imported_marks(
            v,
            r#"{"drawings":[],"markup":[{"page":24,"style":"underline","rects":[],
            "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}}]}"#,
        )
    }

    fn assert_underline(v: &Viewer) {
        let text = &v.tab().text[&24];
        let range = text.legacy_range(0, 0, 0, 4).unwrap();
        let expected = text.rects(range.clone());
        assert!(!expected.is_empty());
        let mark = &v.edits().unwrap().markup()[0];
        assert_eq!(mark.range, Some(range));
        assert_eq!(mark.rects, expected);
    }

    fn clear_then_undo(cx: &mut TestAppContext, duplicate: bool) {
        let (dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| {
            imported_underline(v);
            v.sync(w, cx);
            assert!(!v.tab().text.contains_key(&24));
            v.command("selectAll", w, cx);
            v.command("removeMarkup", w, cx);
            assert!(v.edits().unwrap().markup().is_empty());
            if duplicate {
                v.open_paths(vec![dir.path().join("viewer.pdf")], w, cx);
            }
        });
        if duplicate {
            wait(&view, cx, "duplicate tab", |v| v.active == 1);
        }
        view.update_in(cx, |v, w, cx| v.go(24, None, w, cx));
        wait(&view, cx, "last page text", |v| {
            v.tab().text.contains_key(&24)
        });
        view.update_in(cx, |v, w, cx| {
            v.command("undo", w, cx);
            // Inspect before another frame or worker event can repair the mark.
            assert_underline(v);
        });
        if duplicate {
            view.update_in(cx, |v, w, cx| v.go(1, None, w, cx));
            wait(&view, cx, "unload last page", |v| {
                !v.tab().text.contains_key(&24)
            });
            view.update_in(cx, |v, w, cx| v.go(24, None, w, cx));
            wait(&view, cx, "reload last page", |v| {
                v.tab().text.contains_key(&24)
            });
            view.read_with(cx, |v, _| assert_underline(v));
        }
    }

    #[gpui::test]
    fn recoloring_unseen_pages_splits_imported_endpoints_and_undo_restores_them(
        cx: &mut TestAppContext,
    ) {
        use crate::annotations::COLORS;
        let (_dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| {
            let data = r#"{"drawings":[],"markup":[
                {"page":1,"style":{"highlight":16768317},"rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}},
                {"page":12,"style":{"highlight":16768317},"rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}},
                {"page":24,"style":{"highlight":16768317},"rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}}
            ]}"#;
            imported_marks(v, data);
            v.sync(w, cx);
            v.selection = Some(Selection {
                start: (24, 1),
                end: (1, 2),
            });
        });
        cx.simulate_keystrokes("shift-b");
        wait(&view, cx, "recolor across pages", |v| {
            v.histories.values().all(|h| !h.saving())
        });
        view.update_in(cx, |v, w, cx| {
            let marks = v.edits().unwrap().markup();
            assert_eq!(marks.len(), 26);
            assert_eq!(marks[0].range, Some(0..2));
            assert_eq!(marks[24].range, Some(2..4));
            assert_eq!(
                marks
                    .iter()
                    .filter(|m| m.style == Style::Highlight(COLORS[2]))
                    .count(),
                24
            );
            assert!(!v.tab().text.contains_key(&24));
            v.command("undo", w, cx);
            let marks = v.edits().unwrap().markup();
            assert_eq!(marks.len(), 3);
            assert!(marks.iter().all(|m| m.legacy.is_some()));
            v.command("redo", w, cx);
            assert_eq!(v.edits().unwrap().markup().len(), 26);
        });
    }

    #[gpui::test]
    fn remove_selection_covers_unseen_imports_and_only_overlapping_endpoints(
        cx: &mut TestAppContext,
    ) {
        let (_dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| {
            // Page 24 hasn't been rendered. It has two imported marks
            // on "Page 24", one touching the selection and one outside it.
            let data = r#"{"drawings":[],"markup":[
                {"page":1,"style":"underline","rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}},
                {"page":12,"style":"underline","rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}},
                {"page":24,"style":"underline","rects":[],
                 "legacy":{"startItem":0,"startOffset":0,"endItem":0,"endOffset":4}},
                {"page":24,"style":"strike","rects":[],
                 "legacy":{"startItem":0,"startOffset":5,"endItem":0,"endOffset":7}}
            ]}"#;
            imported_marks(v, data);
            v.sync(w, cx);
            assert!(!v.tab().text.contains_key(&12));
            assert!(!v.tab().text.contains_key(&24));
            // A reversed drag, inclusive of the first four glyphs on page 24.
            v.selection = Some(Selection {
                start: (24, 3),
                end: (1, 4),
            });
        });
        cx.simulate_keystrokes("shift-backspace");
        wait(&view, cx, "remove selection", |v| {
            v.selection.is_none() && v.histories.values().all(|h| !h.saving())
        });
        let saved = view.update_in(cx, |v, w, cx| {
            let key = v.tab().info.as_ref().unwrap().fingerprint.clone();
            let saved = Annotations::open(&v.store, &key).unwrap();
            let marks = saved.markup();
            assert_eq!(marks.len(), 2);
            assert_eq!(marks[0].page, 1);
            assert_eq!((marks[1].page, marks[1].style), (24, Style::Strike));
            assert!(!v.tab().text.contains_key(&12));
            v.go(12, None, w, cx);
            saved
        });
        wait(&view, cx, "visit middle page", |v| {
            v.tab().text.contains_key(&12)
        });
        view.update_in(cx, |v, w, cx| {
            assert_eq!(v.edits().unwrap().markup(), saved.markup());
            v.command("undo", w, cx);
            let marks = v.edits().unwrap().markup();
            assert_eq!(marks.len(), 4);
            assert_eq!(marks[1].page, 12);
            assert_eq!(marks[1].range, Some(0..4));
            assert!(marks.iter().all(|m| m.legacy.is_some()));
            assert!(!v.edits().unwrap().can_undo());
            v.command("redo", w, cx);
            assert_eq!(v.edits().unwrap().markup(), saved.markup());
        });
    }

    #[gpui::test]
    fn undo_positions_a_cleared_imported_underline_on_an_already_loaded_page(
        cx: &mut TestAppContext,
    ) {
        clear_then_undo(cx, false);
    }

    #[gpui::test]
    fn undo_restores_imported_underline_in_a_duplicate_opened_after_clear(cx: &mut TestAppContext) {
        clear_then_undo(cx, true);
    }

    #[gpui::test]
    fn sync_restores_imported_underline_on_a_previously_unmarked_page(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        let mut other = view.update_in(cx, |v, w, cx| {
            let mut other = imported_underline(v);
            other.remove_all().unwrap();
            v.sync(w, cx);
            v.go(24, None, w, cx);
            other
        });
        wait(&view, cx, "last page text", |v| {
            v.tab().text.contains_key(&24)
        });
        view.update_in(cx, |v, w, cx| {
            assert!(v.tab().text[&24].legacy_offsets.is_empty());
            other.undo().unwrap();
            v.sync(w, cx);
        });
        wait(&view, cx, "legacy offsets", |v| {
            !v.tab().text[&24].legacy_offsets.is_empty()
        });
        view.read_with(cx, |v, _| assert_underline(v));
    }

    #[gpui::test]
    fn windows_receive_completed_edits_even_after_the_source_switches_tabs(
        cx: &mut TestAppContext,
    ) {
        let (dir, first, source) = mount(cx);
        let store = first.read_with(source, |v, _| v.store.clone());
        let path = dir.path().join("viewer.pdf");
        let mut app = source.cx.clone();
        let (second, target) = app.add_window_view(|w, cx| {
            Viewer::new(store, Default::default(), vec![path], None, w, cx)
        });
        wait(&second, target, "second window", |v| {
            v.tab().text.contains_key(&1)
        });
        first.update_in(source, |v, w, cx| {
            v.command("selectAll", w, cx);
            v.command("underline", w, cx);
            v.command("newTab", w, cx);
        });
        wait(&second, target, "worker edits from another window", |v| {
            v.edits().unwrap().markup().len() == 24
        });
        first.update_in(source, |v, w, cx| v.activate(0, w, cx));
        second.update_in(target, |v, w, cx| {
            assert!(!v.edits().unwrap().can_undo());
            v.command("selectAll", w, cx);
            v.command("removeMarkup", w, cx);
        });
        wait(&first, source, "removal from another window", |v| {
            v.edits().unwrap().markup().is_empty()
        });
        assert!(!first.read_with(source, |v, _| v.edits().unwrap().can_undo()));
    }
}
