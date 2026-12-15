use crate::{
    annotations::{Annotations, Drawing, Shape},
    i18n::{plural, tr},
    input::TextInput,
    layout::Layout,
    pdf::{Engine, Event, Hit, Info, Link, PageText, RenderKey},
    storage::{SavedTab, SavedWindow, Storage, WindowFrame},
};
use gpui::{prelude::*, *};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

#[derive(Default)]
pub struct Tab {
    pub id: u64,
    pub state: SavedTab,
    pub info: Option<Info>,
    pub engine: Option<Engine>,
    pub edits: Option<Annotations>,
    pub layout: Layout,
    pub hits: Vec<Hit>,
    pub hit_rows: crate::sidebar::HitRows,
    pub searching: bool,
    pub search_error: bool,
    pub outline_top: f32,
    pub query_id: u64,
    pub copy_id: u64,
    pub markup_id: u64,
    pub removing: bool,
    pub pending_hit: Option<isize>,
    pub rasters: HashMap<RenderKey, Arc<RenderImage>>,
    pub wanted: Vec<RenderKey>,
    pub failed: HashSet<RenderKey>,
    pub text: HashMap<usize, PageText>,
    pub links: HashMap<usize, Vec<Link>>,
}
impl Tab {
    pub fn name(&self) -> String {
        self.state
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| tr("newTab").into())
    }
    pub fn image(&self, page: usize, thumbnail: bool) -> Option<Arc<RenderImage>> {
        self.rasters
            .iter()
            .find(|(k, _)| k.page == page && k.thumbnail == thumbnail)
            .map(|(_, i)| i.clone())
    }
    pub fn release(&mut self, w: &mut Window) {
        if let Some(engine) = &self.engine {
            engine.pause(true);
            engine.request(vec![]);
        }
        for (_, image) in self.rasters.drain() {
            let _ = w.drop_image(image);
        }
        self.copy_id += 1;
        self.pending_hit = None;
        self.wanted.clear();
        self.text.clear();
        self.links.clear();
        self.failed.clear();
    }
    pub fn search(&mut self) {
        self.query_id += 1;
        self.pending_hit = None;
        self.hits.clear();
        self.hit_rows = Default::default();
        self.searching = !self.state.query.trim().is_empty();
        self.search_error = false;
        self.engine
            .as_ref()
            .unwrap()
            .find(self.query_id, self.state.query.trim().to_owned());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Draw(Shape),
    Erase,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Drawing,
    Markup,
    Width,
}
#[derive(Clone, Copy)]
pub struct Selection {
    pub start: (usize, usize),
    pub end: (usize, usize),
}
impl Selection {
    pub fn range(self, page: usize, len: usize) -> Option<std::ops::Range<usize>> {
        let (a, b) = (self.start.min(self.end), self.start.max(self.end));
        if page < a.0 || page > b.0 {
            return None;
        }
        let start = if page == a.0 { a.1.min(len) } else { 0 };
        let end = if page == b.0 {
            b.1.saturating_add(1).min(len)
        } else {
            len
        };
        (start < end).then_some(start..end)
    }
}
// Keep the saved slot separate from the live tab index. A missing file
// (or a canceled password) must not select the document after it.
struct Restore {
    total: usize,
    active: usize,
    next: usize,
    selected: Option<u64>,
    missing: usize,
    frame: Option<WindowFrame>,
}
impl Restore {
    fn new(total: usize, active: usize, frame: Option<WindowFrame>) -> Option<Self> {
        (total > 0).then_some(Self {
            total,
            active,
            next: 0,
            selected: None,
            missing: 0,
            frame,
        })
    }
}
pub struct Viewer {
    pub store: Storage,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub focus: FocusHandle,
    pub tab_focus: FocusHandle,
    pub tab_cursor: usize,
    pub cancel_focus: FocusHandle,
    pub submit_focus: FocusHandle,
    pub search: Entity<TextInput>,
    pub number: Entity<TextInput>,
    pub password: Entity<TextInput>,
    pub dark: bool,
    pub dark_paper: bool,
    pub invert: bool,
    pub tool: Option<Tool>,
    pub color: Option<u32>,
    pub width: f32,
    pub popup: Option<Popup>,
    pub selection: Option<Selection>,
    pub selecting: Option<(usize, usize)>,
    pub stroke: Option<Drawing>,
    pub modal: Option<bool>,
    pub toast: Option<String>,
    pub top: f32,
    pub side: f32,
    pub view: [f32; 2],
    pub tab_offset: f32,
    pub reveal_tab: bool,
    pub test: Option<PathBuf>,
    pub test_step: usize,
    session: SavedWindow,
    serial: u64,
    queued: VecDeque<SavedTab>,
    pending: Option<Tab>,
    restoring: Option<Restore>,
    save_timer: Option<Task<()>>,
    toast_timer: Option<Task<()>>,
}

impl Viewer {
    pub fn new(
        store: Storage,
        mut session: SavedWindow,
        paths: Vec<PathBuf>,
        test: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let search = TextInput::new(tr("searchText"), false, cx);
        let number = TextInput::new("", false, cx);
        let password = TextInput::new(tr("password"), true, cx);
        cx.observe_in(&search, w, |v, input, _, cx| {
            let text = input.read(cx).content.to_string();
            let tab = v.tab_mut();
            if tab.info.is_some() && tab.state.query != text {
                tab.state.query = text;
                tab.state.selected = None;
                tab.state.results_top = 0.;
                tab.search();
                v.changed(cx);
            }
        })
        .detach();
        cx.observe_window_appearance(w, |v, w, cx| {
            v.appearance(w);
            cx.notify()
        })
        .detach();
        cx.observe_window_activation(w, |v, w, cx| {
            if w.is_window_active() {
                v.appearance(w);
                v.sync(w, cx);
            } else {
                v.save(false);
            }
            cx.notify()
        })
        .detach();
        cx.observe_window_bounds(w, |v, w, cx| {
            if !w.is_fullscreen() {
                v.session.frame = Some(crate::frame::capture(w, cx));
            }
            v.changed(cx)
        })
        .detach();
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            let _ = weak.update(cx, |v, cx| v.closing(w, cx));
            true
        });
        cx.on_app_quit(|v, _| {
            v.save(false);
            async {}
        })
        .detach();
        let queued = std::mem::take(&mut session.tabs).into();
        let mut v = Self {
            store,
            focus,
            tab_focus: cx.focus_handle().tab_stop(true),
            tab_cursor: 0,
            cancel_focus: cx.focus_handle().tab_stop(true),
            submit_focus: cx.focus_handle().tab_stop(true),
            search,
            number,
            password,
            tabs: vec![Tab::default()],
            active: 0,
            dark: false,
            dark_paper: false,
            invert: true,
            tool: None,
            color: None,
            width: 4.,
            popup: None,
            selection: None,
            selecting: None,
            stroke: None,
            modal: None,
            toast: None,
            top: 89.,
            side: 0.,
            view: [1., 1.],
            tab_offset: 0.,
            reveal_tab: true,
            test,
            test_step: 0,
            restoring: Restore::new(VecDeque::len(&queued), session.active, None),
            queued,
            session,
            serial: 0,
            pending: None,
            save_timer: None,
            toast_timer: None,
        };
        v.appearance(w);
        v.open_paths(paths, w, cx);
        v
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub fn appearance(&mut self, w: &Window) {
        let p = self.store.preferences();
        self.dark = p.dark.unwrap_or(matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        self.dark_paper = self.dark && !p.light_pages;
        self.invert = p.invert_images;
    }
    fn sync(&mut self, w: &Window, cx: &mut Context<Self>) {
        if let Some(edits) = &mut self.tab_mut().edits
            && let Err(e) = edits.sync()
        {
            eprintln!("{e}");
            self.message(tr("unableToSaveMarkup"), w, cx);
        }
    }
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.save_timer = Some(cx.spawn(async |v, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = v.update(cx, |v, _| v.save(false));
        }));
        cx.notify();
    }
    fn save(&mut self, archive: bool) {
        if self.restoring.is_some() || self.test.is_some() {
            return;
        }
        self.session.tabs = self
            .tabs
            .iter()
            .filter(|t| t.info.is_some())
            .map(|t| t.state.clone())
            .collect();
        self.session.active = self.tabs[..self.active]
            .iter()
            .filter(|t| t.info.is_some())
            .count()
            .min(self.session.tabs.len().saturating_sub(1));
        if let Err(e) = self.store.save(self.session.clone()) {
            eprintln!("{e}")
        }
        if archive && let Err(e) = self.store.archive(&self.session.id, self.session.frame) {
            eprintln!("{e}")
        }
    }
    pub fn closing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_timer = None;
        self.save(cx.windows().len() > 1);
        self.tab_mut().release(w);
    }
    pub fn message(&mut self, text: &str, w: &Window, cx: &mut Context<Self>) {
        self.toast = Some(text.to_owned());
        self.toast_timer = Some(cx.spawn_in(w, async |v, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3500))
                .await;
            let _ = v.update(cx, |v, cx| {
                v.toast = None;
                cx.notify()
            });
        }));
        cx.notify();
    }
    pub fn activate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if self.active != index {
            self.tab_mut().release(w);
        }
        self.active = index;
        if let Some(engine) = &self.tab().engine {
            engine.pause(false);
        }
        self.tab_cursor = index;
        self.tool = None;
        self.reveal_tab = true;
        self.selection = None;
        self.selecting = None;
        self.stroke = None;
        self.popup = None;
        self.sync(w, cx);
        let tab = self.tab();
        let title = if tab.info.is_some() {
            format!("{} — {}", tab.name(), crate::TITLE)
        } else {
            crate::TITLE.into()
        };
        w.set_window_title(&title);
        let query = tab.state.query.clone();
        let page = tab.state.page.to_string();
        self.search.update(cx, |i, cx| i.set(query, w, cx));
        self.number.update(cx, |i, cx| i.set(page, w, cx));
        w.focus(&self.focus, cx);
        self.changed(cx);
    }
    pub fn close_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 {
            self.closing(w, cx);
            w.remove_window();
            return;
        }
        self.tabs.remove(index).release(w);
        self.active = (self.active - usize::from(index < self.active)).min(self.tabs.len() - 1);
        self.activate(self.active, w, cx);
    }
    pub fn restore(&mut self, saved: SavedWindow, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.restoring = Restore::new(saved.tabs.len(), saved.active, saved.frame);
        self.queued.extend(saved.tabs);
        self.next(w, cx);
    }
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        self.queued.extend(paths.into_iter().map(|path| SavedTab {
            path,
            ..Default::default()
        }));
        self.next(w, cx);
    }
    fn next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(state) = self.queued.pop_front() else {
            return;
        };
        self.serial += 1;
        let id = self.serial;
        let (engine, rx) = Engine::open(state.path.clone());
        self.pending = Some(Tab {
            id,
            state,
            engine: Some(engine),
            ..Default::default()
        });
        cx.spawn_in(w, async move |view, cx| {
            while let Ok(event) = rx.recv().await {
                if view
                    .update_in(cx, |v, w, cx| v.event(id, event, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    pub fn finish_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let opened = self.pending.take().is_none();
        self.modal = None;
        self.password
            .update(cx, |i, cx| i.set(String::new(), w, cx));
        w.focus(&self.focus, cx);
        if let Some(mut restore) = self.restoring.take() {
            if !opened {
                restore.missing += 1;
            } else if restore.next == restore.active || restore.selected.is_none() {
                restore.selected = Some(self.tab().id);
            }
            restore.next += 1;
            if restore.next < restore.total {
                self.restoring = Some(restore);
            } else {
                if let Some(id) = restore.selected
                    && let Some(index) = self.tabs.iter().position(|t| t.id == id)
                {
                    if let Some(frame) = restore.frame
                        && !w.is_fullscreen()
                    {
                        crate::frame::apply(frame, w, cx);
                    }
                    self.activate(index, w, cx);
                }
                if restore.missing > 0 {
                    self.message(&plural("unavailableFiles", restore.missing), w, cx);
                }
                self.changed(cx);
            }
        }
        self.next(w, cx);
        cx.notify();
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(engine) = self.pending.as_ref().and_then(|t| t.engine.as_ref()) {
            engine.password(self.password.read(cx).content.to_string());
            self.password
                .update(cx, |i, cx| i.set(String::new(), w, cx));
            self.modal = None;
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }
    fn event(&mut self, id: u64, event: Event, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.as_ref().is_some_and(|t| t.id == id) {
            match event {
                Event::Opened(info) => {
                    let mut tab = self.pending.take().unwrap();
                    tab.state.page = tab.state.page.clamp(1, info.pages.len());
                    match Annotations::open(&self.store, &info.fingerprint) {
                        Ok(edits) => tab.edits = Some(edits),
                        Err(e) => {
                            eprintln!("{e}");
                            self.message(tr("unableToSaveMarkup"), w, cx);
                        }
                    }
                    tab.info = Some(info);
                    if !tab.state.query.is_empty() {
                        tab.search();
                    }
                    let index = if self.tab().info.is_none() {
                        self.tabs[self.active] = tab;
                        self.active
                    } else {
                        self.tabs.push(tab);
                        self.tabs.len() - 1
                    };
                    self.activate(index, w, cx);
                    self.finish_open(w, cx);
                }
                Event::Password { wrong } => {
                    self.popup = None;
                    self.stroke = None;
                    self.selecting = None;
                    self.modal = Some(wrong);
                    self.password.update(cx, |i, cx| i.select(w, cx));
                    cx.notify();
                }
                Event::Failed(error) => {
                    eprintln!("{error}");
                    if self.restoring.is_none() {
                        self.message(tr("unsupportedPdf"), w, cx);
                    }
                    self.finish_open(w, cx);
                }
                _ => {}
            }
            return;
        }
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let active = index == self.active;
        let tab = &mut self.tabs[index];
        match event {
            Event::Markup(generation, items) if generation == tab.markup_id => {
                let result = tab
                    .edits
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("annotations unavailable"))
                    .and_then(|edits| {
                        if tab.removing {
                            edits.remove(&items)
                        } else {
                            edits.mark(items)
                        }
                    });
                if let Err(e) = result {
                    eprintln!("{e}");
                    self.message(tr("unableToSaveMarkup"), w, cx);
                }
            }
            Event::MarkupFailed(generation, error) if generation == tab.markup_id => {
                eprintln!("{error}");
                self.message(tr("unableToSaveMarkup"), w, cx);
            }
            Event::Copied(generation, text) if active && generation == tab.copy_id => {
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            Event::CopyFailed(generation, error) if active && generation == tab.copy_id => {
                eprintln!("{error}");
                self.message(tr("unableToCopy"), w, cx);
            }
            Event::Found(generation, hits) if generation == tab.query_id => {
                tab.hit_rows = crate::sidebar::HitRows::new(&hits);
                tab.hits = hits;
                tab.searching = false;
                tab.state.selected = tab.state.selected.filter(|i| *i < tab.hits.len());
                if active && let Some(step) = tab.pending_hit.take() {
                    self.move_hit(step, w, cx);
                }
            }
            Event::FindFailed(generation, error) if generation == tab.query_id => {
                eprintln!("{error}");
                tab.searching = false;
                tab.search_error = true;
            }
            Event::Rendered(r) if active && tab.wanted.contains(&r.key) => {
                let page = r.key.page;
                if !r.key.thumbnail {
                    if let Some(text) = r.text {
                        if let Some(edits) = &mut tab.edits {
                            edits.resolve_legacy(page, &text);
                        }
                        tab.text.insert(page, text);
                    }
                    tab.links.insert(page, r.links);
                }
                let Some(buffer) = image::RgbaImage::from_raw(r.width, r.height, r.bgra) else {
                    return;
                };
                let texture = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                tab.rasters.retain(|k, old| {
                    if k.page != page || k.thumbnail != r.key.thumbnail {
                        return true;
                    }
                    let _ = w.drop_image(old.clone());
                    false
                });
                tab.rasters.insert(r.key, texture);
            }
            Event::RenderFailed(key, error) if active && tab.wanted.contains(&key) => {
                eprintln!("{error}");
                tab.failed.insert(key);
                self.message(tr("unableToRenderPage"), w, cx);
            }
            _ => return,
        }
        cx.notify();
    }
}

#[cfg(test)]
pub(crate) mod tests;
