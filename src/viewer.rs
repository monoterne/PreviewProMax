pub(crate) mod distribution;
mod edits;
use edits::History;
pub use edits::Operation;

use crate::{
    annotations::{Annotations, COLORS, Drawing, Shape, Style},
    appearance::Appearance,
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

// cache small search results and rebuild larger sets from the query
const INACTIVE_SEARCH_BUDGET: usize = 2 * 1024 * 1024;
const INACTIVE_RASTER_BUDGET: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub struct PageImages {
    light: Arc<RenderImage>,
    dark: Option<Arc<RenderImage>>,
}

impl PageImages {
    pub fn paper(&self, dark: bool) -> Arc<RenderImage> {
        if dark && let Some(image) = &self.dark {
            return image.clone();
        }
        self.light.clone()
    }

    pub fn background(dark: bool) -> Rgba {
        rgb(if dark { 0x232428 } else { 0xffffff })
    }

    // send mupdf frames directly to the gpui atlas so the linker can drop generic decoders
    pub fn render(&self, dark: bool, fit: ObjectFit) -> Canvas<()> {
        let image = self.paper(dark);
        let size = image.size(0);
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let dest = fit.get_bounds(bounds, size);
                if let Err(error) =
                    window.paint_image(bounds, dest, Default::default(), image, 0, false)
                {
                    window.paint_quad(fill(bounds, Self::background(dark)));
                    eprintln!("Unable to paint PDF image: {error}");
                }
            },
        )
        .size_full()
        .aspect_ratio(size.width.0 as f32 / size.height.0 as f32)
    }

    pub fn release(&self, w: &mut Window) {
        let _ = w.drop_image(self.light.clone());
        if let Some(image) = &self.dark {
            let _ = w.drop_image(image.clone());
        }
    }

    pub fn bytes(&self) -> usize {
        std::iter::once(&self.light)
            .chain(&self.dark)
            .map(|img| img.as_bytes(0).unwrap().len())
            .sum()
    }
}

#[derive(Default)]
pub struct Tab {
    pub id: u64,
    // replace the worker but preserve tab animation on load
    pub strip_id: u64,
    pub(crate) password_required: bool,
    pub(crate) last_active: usize,
    pub state: SavedTab,
    pub tools: DrawingTools,
    pub displayed: Vec<crate::pages::DisplayedPage>,
    pub displayed_viewport: [f32; 2],
    pub holding: bool,
    pub info: Option<Info>,
    pub engine: Option<Engine>,
    pub layout: Layout,
    pub hits: Vec<Hit>,
    pub thumbnail_rows: crate::sidebar::ThumbnailRows,
    pub hit_rows: crate::sidebar::HitRows,
    pub searching: bool,
    pub search_error: bool,
    pub outline_top: f32,
    pub query_id: u64,
    pub copy_id: u64,
    pub events: Option<async_channel::Receiver<Event>>,
    pub close_after_save: bool,
    pub pending_hit: Option<isize>,
    pub rasters: HashMap<RenderKey, PageImages>,
    pub wanted: Vec<RenderKey>,
    pub failed: HashSet<RenderKey>,
    pub text: HashMap<usize, PageText>,
    pub links: HashMap<usize, Vec<Link>>,
    pub link_focus: HashMap<usize, Vec<FocusHandle>>,
}
impl Tab {
    pub fn name(&self) -> String {
        self.state
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| tr("newTab").into())
    }
    pub fn image(&self, page: usize, thumbnail: bool) -> Option<&PageImages> {
        self.rasters
            .iter()
            .find(|(k, _)| k.page == page && k.thumbnail == thumbnail)
            .map(|(_, i)| i)
    }
    fn saved_state(&self) -> SavedTab {
        let mut state = self.state.clone();
        if self.password_required {
            state.clear_find();
        }
        state
    }

    fn large_search(&self) -> bool {
        let mut bytes = self.hits.capacity() * size_of::<Hit>() + self.hit_rows.bytes();
        if bytes > INACTIVE_SEARCH_BUDGET {
            return true;
        }
        self.hits.iter().any(|hit| {
            bytes += hit.snippet.capacity() + hit.rects.capacity() * size_of::<[f32; 4]>();
            bytes > INACTIVE_SEARCH_BUDGET
        })
    }

    fn suspend(&mut self, w: &mut Window) {
        if let Some(engine) = &self.engine {
            engine.pause(true);
            // queue a new generation while paused to reject late replies until search resumes
            if self.searching || self.large_search() {
                self.request_search();
            }
        }
        for image in self.rasters.values() {
            image.release(w);
        }
        let visible = self.layout.visible(&self.state);
        self.rasters.retain(|key, _| {
            key.rotation == self.state.rotation
                && if key.thumbnail {
                    self.wanted.contains(key)
                } else {
                    visible.contains(&key.page)
                }
        });
        self.copy_id += 1;
        self.pending_hit = None;
        self.displayed.clear();
        self.holding = false;
        self.wanted.clear();
        self.failed.clear();
        self.retain_cached_page_data();
    }
    fn retain_cached_page_data(&mut self) {
        let cached = |page: &usize| self.rasters.keys().any(|k| !k.thumbnail && k.page == *page);
        self.text.retain(|page, _| cached(page));
        self.links.retain(|page, _| cached(page));
        self.link_focus.retain(|page, _| cached(page));
    }
    fn cancel_copy(&mut self) {
        self.copy_id += 1;
        if let Some(engine) = &self.engine {
            engine.cancel_copy();
        }
    }
    pub fn search(&mut self) {
        self.layout.clear_match();
        self.request_search();
    }
    pub(crate) fn set_hits(&mut self, hits: Vec<Hit>) {
        self.hit_rows.rebuild(&hits);
        self.hits = hits;
    }
    fn request_search(&mut self) {
        self.query_id += 1;
        self.pending_hit = None;
        self.set_hits(Vec::new());
        self.searching = !self.state.query.trim().is_empty();
        self.search_error = false;
        self.engine
            .as_ref()
            .unwrap()
            .find(self.query_id, self.state.query.trim().to_owned());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Draw(Shape),
    Erase,
    Highlight,
    Underline,
    Strike,
}

impl Tool {
    pub const ALL: [Self; 8] = [
        Self::Select,
        Self::Draw(Shape::Pencil),
        Self::Highlight,
        Self::Draw(Shape::Rectangle),
        Self::Draw(Shape::Circle),
        Self::Erase,
        Self::Underline,
        Self::Strike,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "selectText",
            Self::Draw(Shape::Pencil) => "pencil",
            Self::Draw(Shape::Rectangle) => "rectangle",
            Self::Draw(Shape::Circle) => "circle",
            Self::Erase => "eraser",
            Self::Highlight => "highlighter",
            Self::Underline => "underline",
            Self::Strike => "strikethrough",
        }
    }

    pub fn style(self, highlight: u32) -> Option<Style> {
        match self {
            Self::Highlight => Some(Style::Highlight(highlight)),
            Self::Underline => Some(Style::Underline),
            Self::Strike => Some(Style::Strike),
            _ => None,
        }
    }
}

pub struct DrawingTools {
    // closing the toolbar always disarms its tool
    pub active: Option<Tool>,
    pub ink: u32,
    pub highlight: u32,
    pub width: f32,
}

impl Default for DrawingTools {
    fn default() -> Self {
        Self {
            active: None,
            ink: COLORS[0],
            highlight: COLORS[3],
            width: 4.,
        }
    }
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

// the marker starts counting restored slots only after earlier opens finish
enum FileRequest {
    Open(SavedTab),
    Restore(Restore),
    SourceNotice(distribution::Notice),
}

// missing files and canceled passwords must not shift the saved selection
struct Restore {
    total: usize,
    active: usize,
    next: usize,
    selected: Option<u64>,
    missing: usize,
    startup: bool,
    frame: Option<WindowFrame>,
}
impl Restore {
    fn new(saved: &SavedWindow, startup: bool) -> Option<Self> {
        let total = saved.tabs.len();
        (total > 0).then_some(Self {
            total,
            active: saved.active,
            next: 0,
            selected: None,
            missing: 0,
            startup,
            frame: if startup { None } else { saved.frame },
        })
    }
}
pub struct Viewer {
    #[cfg(windows)]
    pub(crate) native_toolbar: Option<crate::chrome::winui::Toolbar>,
    #[cfg(target_os = "macos")]
    pub(crate) native_toolbar: Option<objc2::rc::Retained<crate::chrome::macos::Toolbar>>,
    pub store: Storage,
    pub tabs: Vec<Tab>,
    histories: HashMap<String, History>,
    close_after_save: Option<bool>,
    pub active: usize,
    tab_switches: usize,
    pub focus: FocusHandle,
    pub tab_focus: FocusHandle,
    pub(crate) x11_keys: Option<HashSet<String>>,
    pub recent_scroll: ScrollHandle,
    pub drawing_focus: FocusHandle,
    pub tools_button: FocusHandle,
    pub tool_buttons: [FocusHandle; Tool::ALL.len()],
    pub done_tool: FocusHandle,
    pub undo_button: FocusHandle,
    pub redo_button: FocusHandle,
    pub tab_cursor: usize,
    pub cancel_focus: FocusHandle,
    pub submit_focus: FocusHandle,
    pub search: Entity<TextInput>,
    pub number: Entity<TextInput>,
    pub password: Entity<TextInput>,
    pub dark: bool,
    pub dark_paper: bool,
    pub invert: bool,
    pub selection: Option<Selection>,
    pub selecting: Option<crate::pages::TextDrag>,
    pub stroke: Option<crate::pages::Stroke>,
    pub modal: Option<bool>,
    before_password: Option<FocusHandle>,
    pub toast: Option<String>,
    pub top: f32,
    pub side: f32,
    pub view: [f32; 2],
    pub tab_offset: f32,
    pub reveal_tab: bool,
    pub test: Option<PathBuf>,
    pub test_step: usize,
    session: SavedWindow,
    partial_restore: Option<String>,
    serial: u64,
    queued: VecDeque<FileRequest>,
    showing_source_notice: bool,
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
        let password = TextInput::new("", true, cx);
        for field in [&search, &number] {
            cx.subscribe(field, |v, _, _: &crate::input::ClipboardWrite, _| {
                v.tab_mut().cancel_copy()
            })
            .detach();
        }
        cx.observe(&number, |v, input, cx| {
            if input.read(cx).edited() {
                v.tab_mut().pending_hit = None;
            }
        })
        .detach();
        cx.observe_in(&search, w, |v, input, _, cx| {
            let text = input.read(cx).content.to_string();
            let tab = v.tab_mut();
            if tab.info.is_some() && tab.state.query != text {
                tab.state.clear_find();
                tab.state.query = text;
                tab.search();
                v.changed(cx);
            }
        })
        .detach();
        // move focus to a live element in the same view when virtual rows or controls disappear
        cx.on_focus_lost(w, |v, w, cx| {
            if v.modal.is_some() {
                w.focus(&v.password.read(cx).focus_handle.clone(), cx);
            } else {
                w.focus(
                    w.focus_lost_restore_target(cx).as_ref().unwrap_or(&v.focus),
                    cx,
                );
            }
        })
        .detach();
        Appearance::refresh(cx);
        cx.observe_window_appearance(w, |_, _, cx| Appearance::refresh(cx))
            .detach();
        cx.observe_global_in::<Appearance>(w, |v, w, cx| {
            v.appearance(w, cx);
            cx.notify()
        })
        .detach();
        cx.observe_window_activation(w, |v, w, cx| {
            if w.is_window_active() {
                Appearance::refresh(cx);
                v.sync(w, cx);
            } else {
                v.deactivate();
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
            weak.update(cx, |v, cx| v.closing(w, cx, cx.windows().len() > 1))
                .unwrap_or(true)
        });
        cx.on_app_quit(|v, _| {
            for index in 0..v.tabs.len() {
                if let Err(e) = v.finish_writes(index) {
                    eprintln!("Failed to save pending markup: {e}");
                }
            }
            v.save(false);
            async {}
        })
        .detach();
        let restoring = Restore::new(&session, true);
        let queued = std::mem::take(&mut session.tabs)
            .into_iter()
            .map(FileRequest::Open)
            .collect();
        let mut v = Self {
            #[cfg(windows)]
            native_toolbar: None,
            #[cfg(target_os = "macos")]
            native_toolbar: crate::chrome::macos::Toolbar::install(w, cx, test.is_some()),
            store,
            focus,
            tab_focus: cx.focus_handle().tab_stop(true),
            x11_keys: (cx.compositor_name() == "X11").then(HashSet::new),
            recent_scroll: ScrollHandle::new(),
            drawing_focus: cx.focus_handle(),
            tools_button: cx.focus_handle().tab_stop(true),
            tool_buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            done_tool: cx.focus_handle().tab_stop(true),
            undo_button: cx.focus_handle().tab_stop(true),
            redo_button: cx.focus_handle().tab_stop(true),
            tab_cursor: 0,
            cancel_focus: cx.focus_handle().tab_stop(true),
            submit_focus: cx.focus_handle().tab_stop(true),
            search,
            number,
            password,
            tabs: vec![Tab::default()],
            histories: HashMap::new(),
            close_after_save: None,
            active: 0,
            tab_switches: 0,
            dark: false,
            dark_paper: false,
            invert: true,
            selection: None,
            selecting: None,
            stroke: None,
            modal: None,
            before_password: None,
            toast: None,
            top: 48. + crate::chrome::GPUI_TAB_BAR_HEIGHT,
            side: 0.,
            view: [1., 1.],
            tab_offset: 0.,
            reveal_tab: true,
            test,
            test_step: 0,
            restoring,
            queued,
            showing_source_notice: false,
            session,
            partial_restore: None,
            serial: 0,
            pending: None,
            save_timer: None,
            toast_timer: None,
        };
        v.appearance(w, cx);
        #[cfg(windows)]
        crate::chrome::winui::Toolbar::install(w, cx);
        v.open_paths(paths, w, cx);
        v
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub(crate) fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }
    // track keys per window across focus changes because x11 repeats arrive as fresh presses
    pub(crate) fn repeated_key(&mut self, event: &KeyDownEvent) -> bool {
        event.is_held
            || self
                .x11_keys
                .as_mut()
                .is_some_and(|keys| !keys.insert(event.keystroke.key.clone()))
    }
    fn deactivate(&mut self) {
        if let Some(keys) = &mut self.x11_keys {
            keys.clear();
        }
        self.selecting = None;
        self.stroke = None;
        self.tab_mut().cancel_copy();
        self.save(false);
    }
    pub fn appearance(&mut self, w: &mut Window, cx: &App) {
        let p = self.store.preferences();
        self.dark = cx.global::<Appearance>().dark;
        #[cfg(windows)]
        crate::appearance::set_title_bar(w, self.dark);
        #[cfg(target_os = "macos")]
        cx.global::<Appearance>().apply_to_window(w, cx);
        let dark_paper = self.dark && !p.light_pages;
        if self.dark_paper != dark_paper {
            // only the active paper needs a place in the gpu atlas
            for image in self.tab().rasters.values() {
                if image.dark.is_some() {
                    let _ = w.drop_image(image.paper(self.dark_paper));
                }
            }
            self.dark_paper = dark_paper;
        }
        self.invert = p.invert_images;
    }
    pub(super) fn update_other_windows(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
        update: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let source = w.window_handle();
        let store = self.store.clone();
        // let callbacks finish closing tabs before other windows reload the profile
        cx.defer(move |cx| {
            for handle in cx.windows() {
                if handle != source
                    && let Some(window) = handle.downcast::<Viewer>()
                {
                    let _ = window.update(cx, |v, w, cx| {
                        if v.store.directory() == store.directory() {
                            update(v, w, cx);
                        }
                    });
                }
            }
        });
    }
    fn sync(&mut self, w: &Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        if let Some(info) = &tab.info
            && let Some(history) = self.histories.get_mut(&info.fingerprint)
            && let Err(e) = history.sync(tab)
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
        if self.test.is_some() {
            return;
        }
        if self.restoring.is_some() {
            // archive the last complete window on close even during partial restore
            if archive {
                let id = self.partial_restore.as_deref().unwrap_or(&self.session.id);
                let empty = SavedWindow {
                    frame: self.session.frame,
                    ..Default::default()
                };
                if let Err(e) = self.store.save_replacing(empty, Some(id)) {
                    eprintln!("{e}");
                }
            }
            return;
        }
        self.session.tabs = self
            .tabs
            .iter()
            .filter(|t| t.info.is_some())
            .map(Tab::saved_state)
            .collect();
        self.session.active = self.tabs[..self.active]
            .iter()
            .filter(|t| t.info.is_some())
            .count()
            .min(self.session.tabs.len().saturating_sub(1));
        match self
            .store
            .save_replacing(self.session.clone(), self.partial_restore.as_deref())
        {
            Ok(()) => self.partial_restore = None,
            Err(e) => eprintln!("{e}"),
        }
        if archive && let Err(e) = self.store.archive(&self.session.id, self.session.frame) {
            eprintln!("{e}")
        }
    }
    pub fn closing(&mut self, w: &mut Window, cx: &mut Context<Self>, archive: bool) -> bool {
        if self.histories.values().any(History::saving) {
            self.close_after_save = Some(archive);
            self.message(tr("savingMarkup"), w, cx);
            return false;
        }
        self.save_timer = None;
        self.save(archive);
        self.tab_mut().suspend(w);
        true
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
    pub(crate) fn next_tab_id(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    pub fn activate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if self.active == index {
            self.tab_cursor = index;
            self.reveal_tab = true;
            cx.notify();
            return;
        }
        self.commit_number(w, cx);
        self.tab_mut().suspend(w);
        self.active = index;
        self.show_active(w, cx);
    }

    fn show_active(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_switches += 1;
        self.tab_mut().last_active = self.tab_switches;
        self.trim_inactive_rasters(INACTIVE_RASTER_BUDGET);
        let index = self.active;
        if let Some(engine) = &self.tab().engine {
            engine.pause(false);
        }
        self.tab_cursor = index;
        self.reveal_tab = true;
        self.selection = None;
        self.selecting = None;
        self.stroke = None;
        self.sync(w, cx);
        let tab = &mut self.tabs[index];
        if let Some(history) = tab
            .info
            .as_ref()
            .and_then(|info| self.histories.get(&info.fingerprint))
        {
            // regenerate missing offsets for shared highlights imported while inactive
            let legacy = history.annotations.legacy_pages();
            tab.rasters.retain(|key, _| {
                key.thumbnail
                    || !legacy.contains(&key.page)
                    || tab
                        .text
                        .get(&key.page)
                        .is_some_and(|text| !text.legacy_offsets.is_empty())
            });
        }
        let tab = self.tab();
        let title = if tab.info.is_some() && self.has_native_toolbar() {
            tab.name()
        } else if tab.info.is_some() {
            format!("{} — {}", tab.name(), crate::TITLE)
        } else {
            crate::TITLE.into()
        };
        w.set_window_title(&title);
        let query = tab.state.query.clone();
        self.search.update(cx, |i, cx| i.set(query, w, cx));
        self.reset_number(w, cx);
        w.focus(&self.focus, cx);
        self.changed(cx);
    }

    fn trim_inactive_rasters(&mut self, mut remaining: usize) {
        let mut inactive: Vec<_> = self
            .tabs
            .iter_mut()
            .enumerate()
            .filter(|(index, tab)| *index != self.active && !tab.rasters.is_empty())
            .map(|(_, tab)| tab)
            .collect();
        inactive.sort_unstable_by_key(|tab| std::cmp::Reverse(tab.last_active));
        for tab in inactive {
            let mut keys: Vec<_> = tab.rasters.keys().copied().collect();
            keys.sort_unstable_by_key(|key| (key.thumbnail, key.page.abs_diff(tab.state.page)));
            for key in keys {
                let bytes = tab.rasters[&key].bytes();
                if bytes <= remaining {
                    remaining -= bytes;
                } else {
                    tab.rasters.remove(&key);
                }
            }
            tab.retain_cached_page_data();
        }
    }
    pub fn close_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 {
            if self.closing(w, cx, true) {
                w.remove_window();
            }
            return;
        }
        let tab = &self.tabs[index];
        if let Some(info) = &tab.info {
            if self
                .histories
                .get(&info.fingerprint)
                .is_some_and(|h| h.owned_by(tab.id))
            {
                self.tabs[index].close_after_save = true;
                self.message(tr("savingMarkup"), w, cx);
                return;
            }
            if !self.tabs.iter().any(|other| {
                other.id != tab.id
                    && other
                        .info
                        .as_ref()
                        .is_some_and(|i| i.fingerprint == info.fingerprint)
            }) {
                self.histories.remove(&info.fingerprint);
            }
        }
        let switching = index == self.active;
        self.tabs.remove(index).suspend(w);
        self.active = (self.active - usize::from(index < self.active)).min(self.tabs.len() - 1);
        if switching {
            self.show_active(w, cx);
        } else {
            self.tab_cursor =
                (self.tab_cursor - usize::from(index < self.tab_cursor)).min(self.tabs.len() - 1);
            self.reveal_tab = true;
            self.changed(cx);
        }
    }
    pub fn restore(&mut self, saved: SavedWindow, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(restore) = Restore::new(&saved, false) {
            self.queued.push_back(FileRequest::Restore(restore));
            self.queued
                .extend(saved.tabs.into_iter().map(FileRequest::Open));
        }
        self.next(w, cx);
    }
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        self.queued.extend(paths.into_iter().map(|path| {
            FileRequest::Open(SavedTab {
                path,
                ..Default::default()
            })
        }));
        self.next(w, cx);
    }
    fn next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.showing_source_notice {
            return;
        }
        let state = loop {
            match self.queued.pop_front() {
                Some(FileRequest::Restore(restore)) => {
                    // finish any delayed save before loading a window from recents
                    self.save(false);
                    self.restoring = Some(restore);
                }
                Some(FileRequest::Open(state)) => break state,
                Some(FileRequest::SourceNotice(notice)) => {
                    return self.show_source_notice(notice, false, w, cx);
                }
                None => return,
            }
        };
        let id = self.next_tab_id();
        let (engine, rx) = Engine::open(state.path.clone());
        self.pending = Some(Tab {
            id,
            strip_id: id,
            state,
            engine: Some(engine),
            events: Some(rx.clone()),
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
        if let Some(previous) = self.before_password.take()
            && !opened
        {
            w.focus(&previous, cx);
        }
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
                    && let Some(index) = self.tab_index(id)
                {
                    if let Some(frame) = restore.frame
                        && !w.is_fullscreen()
                    {
                        crate::frame::apply(frame, w, cx);
                    }
                    self.activate(index, w, cx);
                }
                if restore.missing > 0 {
                    if restore.startup {
                        self.partial_restore = Some(std::mem::replace(
                            &mut self.session.id,
                            SavedWindow::default().id,
                        ));
                    }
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
    fn complete_open(&mut self, info: Info, w: &mut Window, cx: &mut Context<Self>) {
        let mut tab = self.pending.take().unwrap();
        tab.state.page = tab.state.page.clamp(1, info.pages.len());
        if !self.histories.contains_key(&info.fingerprint) {
            match Annotations::open(&self.store, &info.fingerprint) {
                Ok(edits) => {
                    self.histories
                        .insert(info.fingerprint.clone(), History::new(edits));
                }
                Err(e) => {
                    eprintln!("{e}");
                    self.message(tr("unableToSaveMarkup"), w, cx);
                }
            }
        }
        tab.thumbnail_rows = crate::sidebar::ThumbnailRows::new(&info.pages);
        tab.info = Some(info);
        if !tab.state.query.is_empty() {
            tab.search();
        }
        if self.tab().info.is_none() {
            tab.strip_id = self.tab().strip_id;
            self.tabs[self.active] = tab;
            self.show_active(w, cx);
        } else {
            self.tabs.push(tab);
            self.activate(self.tabs.len() - 1, w, cx);
        }
        self.finish_open(w, cx);
    }
    fn event(&mut self, id: u64, event: Event, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.as_ref().is_some_and(|t| t.id == id) {
            match event {
                Event::Opened(info) => self.confirm_legacy(id, info, w, cx),
                Event::Password { wrong } => {
                    let pending = self.pending.as_mut().unwrap();
                    if !pending.password_required {
                        pending.password_required = true;
                        if let Err(error) = self.store.forget_search(&pending.state.path) {
                            eprintln!("Failed to clear saved search: {error}");
                        }
                    }
                    if self.before_password.is_none() {
                        self.before_password = w.focused(cx);
                    }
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
        let Some(index) = self.tab_index(id) else {
            return;
        };
        let active = index == self.active;
        let tab = &mut self.tabs[index];
        match event {
            Event::Markup(job, _) | Event::MarkupFailed(job, _) if job == id => {
                let Some(history) = tab
                    .info
                    .as_ref()
                    .and_then(|i| self.histories.get_mut(&i.fingerprint))
                else {
                    return;
                };
                let result = match event {
                    Event::Markup(_, items) => history.resolved(tab, items),
                    Event::MarkupFailed(_, error) => Err(anyhow::anyhow!(error)),
                    _ => unreachable!(),
                };
                if result.is_err() {
                    self.close_after_save = None;
                    tab.close_after_save = false;
                }
                let done = !history.saving();
                let close = tab.close_after_save;
                self.edit_result(index, result, w, cx);
                if done
                    && let Some(archive) = self.close_after_save
                    && self.histories.values().all(|h| !h.saving())
                    && self.closing(w, cx, archive)
                {
                    w.remove_window();
                } else if done && close {
                    self.close_tab(index, w, cx);
                }
                return;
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
                tab.set_hits(hits);
                if active && self.side > 0. {
                    crate::sidebar::resize_results(tab, self.side, self.view[1]);
                }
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
                let missing_text =
                    !r.key.thumbnail && r.text.is_none() && !tab.text.contains_key(&page);
                if !r.key.thumbnail {
                    if let Some(text) = r.text {
                        tab.text.insert(page, text);
                        if let Some(history) = tab
                            .info
                            .as_ref()
                            .and_then(|i| self.histories.get_mut(&i.fingerprint))
                        {
                            history.annotations.resolve_legacy(page, &tab.text[&page]);
                            history.refresh_legacy(tab, Some(r.key));
                        }
                    }
                    tab.link_focus
                        .entry(page)
                        .or_default()
                        .resize_with(r.links.len(), || cx.focus_handle().tab_stop(true));
                    tab.links.insert(page, r.links);
                }
                let texture = |pixels| {
                    let buffer = image::RgbaImage::from_raw(r.width, r.height, pixels)
                        .expect("worker returned invalid raster dimensions");
                    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
                };
                tab.rasters.retain(|k, old| {
                    if k.page != page || k.thumbnail != r.key.thumbnail {
                        return true;
                    }
                    old.release(w);
                    false
                });
                tab.rasters.insert(
                    r.key,
                    PageImages {
                        light: texture(r.light),
                        dark: r.dark.map(texture),
                    },
                );
                if missing_text {
                    self.message(tr("unableToReadText"), w, cx);
                }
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
