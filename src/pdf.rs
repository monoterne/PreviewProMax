//! one worker owns each document and its mupdf handles, and viewport changes cancel stale work
//! even mid-render
mod document;
mod legacy;
mod raster;
#[cfg(test)]
mod tests;
mod text;

pub use document::{Info, Link, Outline, Target};
pub use raster::{Raster, RenderKey};
pub use text::{Glyph, Hit, PageText};

use crate::annotations::{Markup, Removal, Style};
use anyhow::{Result, ensure};
use async_channel::{Receiver, Sender};
use mupdf::{Font, FontHints, FontLoader, pdf::PdfDocument};
use same_file::Handle;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};
use text::{Output, Search, Selection};

// missing postscript names trigger a full windows font scan before fallback
const BASE14: [&str; 14] = [
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Symbol",
    "ZapfDingbats",
];

struct Base14Fonts;

impl FontLoader for Base14Fonts {
    fn load_font(&self, name: &str, hints: FontHints) -> Option<Font> {
        // use constant font names because mupdf treats unknown names as paths
        let builtin = BASE14.into_iter().find(|&font| font == name)?;
        let font = Font::new(builtin).ok()?;
        if (hints.bold && !font.is_bold()) || (hints.italic && !font.is_italic()) {
            return None;
        }
        Some(font)
    }
}

// configure the shared store and loader before any worker obtains a context
static CONFIGURED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    mupdf::set_font_loader(Base14Fonts);
    mupdf::set_store_max_size(64 << 20).is_ok()
});

fn open_document(path: &Path) -> Result<PdfDocument> {
    ensure!(*CONFIGURED, "Unable to initialize the PDF cache");
    #[cfg(windows)]
    let path = path.to_str().ok_or(mupdf::Error::InvalidUtf8)?;
    Ok(PdfDocument::open(path)?)
}

#[derive(Debug)]
pub enum MarkupResult {
    Add(Vec<Markup>, HashMap<usize, PageText>),
    Remove(Removal),
}

#[derive(Debug)]
pub enum Event {
    Password { wrong: bool },
    Opened(Info),
    Failed(String),
    Rendered(Raster),
    RenderFailed(RenderKey, String),
    Copied(u64, String),
    CopyFailed(u64, String),
    Markup(u64, MarkupResult),
    MarkupFailed(u64, String),
    Found(u64, Vec<Hit>),
    FindFailed(u64, String),
}

#[derive(Default)]
struct Requests {
    password: Option<String>,
    pages: Vec<RenderKey>,
    legacy_pages: HashSet<usize>,
    find: Option<(u64, String)>,
    copy: Option<Selection>,
    markup: Option<Selection>,
    paused: bool,
    cancel_copy: bool,
}

impl Requests {
    fn cancel_copy(&mut self) {
        self.copy = None;
        self.cancel_copy = true;
    }

    fn superseded(&self, job: &Selection) -> bool {
        match job.output {
            Output::Copy(_) => self.cancel_copy || self.copy.is_some(),
            Output::Markup(..) | Output::Remove(..) => self.markup.is_some(),
        }
    }
}

pub struct Engine {
    pending: Arc<Mutex<Requests>>,
    wake: mpsc::SyncSender<()>,
    events: Sender<Event>,
}

impl Engine {
    pub fn open(path: PathBuf) -> (Self, Receiver<Event>) {
        let (wake, ready) = mpsc::sync_channel(1);
        // backpressure bounds retained pixel data if the ui is busy
        let (events, receiver) = async_channel::bounded(1);
        let pending = Arc::new(Mutex::new(Requests::default()));
        let worker = Worker {
            pending: pending.clone(),
            events: events.clone(),
            ready,
        };
        let started = thread::Builder::new().name("PDF".into()).spawn(move || {
            if let Err(error) = worker.run(&path) {
                let _ = worker
                    .events
                    .send_blocking(Event::Failed(error.to_string()));
            }
            worker.events.close();
        });
        if let Err(error) = started {
            let _ = events.try_send(Event::Failed(error.to_string()));
            events.close();
        }
        (
            Self {
                pending,
                wake,
                events,
            },
            receiver,
        )
    }

    pub fn password(&self, password: String) {
        self.pending.lock().unwrap().password = Some(password);
        let _ = self.wake.try_send(());
    }

    /// register imported text selections before requesting rasters
    pub fn legacy_pages(&self, pages: impl IntoIterator<Item = usize>) {
        self.pending.lock().unwrap().legacy_pages = pages.into_iter().collect();
    }

    /// request missing pages and thumbnails in priority order or pass an empty list to stop
    /// rendering
    pub fn request(&self, pages: Vec<RenderKey>) {
        self.pending.lock().unwrap().pages = pages;
        let _ = self.wake.try_send(());
    }

    /// inclusive endpoints can span unseen pages, with the maximum index marking page end
    pub fn copy(&self, id: u64, start: (usize, usize), end: (usize, usize)) {
        let mut pending = self.pending.lock().unwrap();
        if !pending.paused {
            pending.copy = Some(Selection::new(id, start, end, Output::Copy(String::new())));
            let _ = self.wake.try_send(());
        }
    }

    pub fn cancel_copy(&self) {
        self.pending.lock().unwrap().cancel_copy();
        let _ = self.wake.try_send(());
    }

    /// resolve every page in the selection before delivering a single edit
    pub fn markup(&self, id: u64, start: (usize, usize), end: (usize, usize), style: Style) {
        self.pending.lock().unwrap().markup = Some(Selection::new(
            id,
            start,
            end,
            Output::Markup(style, Vec::new(), HashMap::new()),
        ));
        let _ = self.wake.try_send(());
    }

    /// only partial endpoints need imported offsets, even on uncached pages
    pub fn remove_markup(&self, id: u64, start: (usize, usize), end: (usize, usize)) {
        let mut pending = self.pending.lock().unwrap();
        let output = Output::Remove(Removal::new(start.0.min(end.0), start.0.max(end.0)));
        pending.markup = Some(Selection::new(id, start, end, output));
        let _ = self.wake.try_send(());
    }

    /// background tabs pause search, finish edits and discard pending clipboard writes
    /// permanently
    pub fn pause(&self, paused: bool) {
        let mut pending = self.pending.lock().unwrap();
        pending.paused = paused;
        if paused {
            pending.pages.clear();
            pending.cancel_copy();
        }
        let _ = self.wake.try_send(());
    }

    /// replace the current search or cancel silently on an empty query
    pub fn find(&self, id: u64, query: String) {
        self.pending.lock().unwrap().find = Some((id, query));
        let _ = self.wake.try_send(());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // unblock pending sends and drop the wake channel to release idle workers
        self.events.close();
    }
}

struct Worker {
    pending: Arc<Mutex<Requests>>,
    ready: mpsc::Receiver<()>,
    events: Sender<Event>,
}

impl Worker {
    fn post(&self, event: Event) -> Result<()> {
        ensure!(self.events.send_blocking(event).is_ok(), "Viewer closed");
        Ok(())
    }

    fn authenticate(&self, document: &mut PdfDocument) -> Result<()> {
        if document.needs_password()? {
            self.post(Event::Password { wrong: false })?;
            loop {
                let password = self.pending.lock().unwrap().password.take();
                if let Some(password) = password {
                    if !password.contains('\0') && document.authenticate(&password)? {
                        break;
                    }
                    self.post(Event::Password { wrong: true })?;
                } else {
                    self.ready.recv()?;
                }
            }
        }
        Ok(())
    }

    fn load(&self, path: &Path) -> Result<(PdfDocument, Info)> {
        // check before opening so a named pipe cannot block the worker
        let before = path.metadata()?;
        ensure!(before.is_file(), "Expected a regular file");
        // recheck file identity after mupdf opens the path and retain the hashing handle
        // through password entry
        let source = Handle::from_path(path)?;
        let mut document = open_document(path)?;
        ensure!(
            source == Handle::from_path(path)?,
            "PDF replaced during open"
        );
        self.authenticate(&mut document)?;
        let info = document::info(&document, source.as_file(), || self.events.is_closed())?;
        let after = source.as_file().metadata()?;
        ensure!(
            before.len() == after.len() && before.modified()? == after.modified()?,
            "PDF modified during open"
        );
        Ok((document, info))
    }

    fn run(&self, path: &Path) -> Result<()> {
        let (document, info) = self.load(path)?;
        let pages = info.pages.clone();
        self.post(Event::Opened(info))?;
        let mut search = None;
        let mut copy = None;
        let mut markup = None;
        while !self.events.is_closed() {
            let (page, query) = {
                let mut pending = self.pending.lock().unwrap();
                if std::mem::take(&mut pending.cancel_copy) {
                    copy = None;
                }
                if pending.markup.is_some() {
                    markup = pending.markup.take();
                }
                if pending.paused {
                    if pending.find.is_some() {
                        // discard stale matches before sleeping and run the new query on resume
                        search = None;
                    }
                    if markup.is_none() {
                        drop(pending);
                        self.ready.recv()?;
                        continue;
                    }
                    (None, None)
                } else {
                    if pending.copy.is_some() {
                        copy = pending.copy.take();
                    }
                    let page = pending
                        .pages
                        .first()
                        .map(|key| (*key, pending.legacy_pages.contains(&key.page)));
                    (page, pending.find.take())
                }
            };
            if let Some((id, query)) = query {
                search = Search::new(id, &query);
                if search.is_none() && !query.trim().is_empty() {
                    self.post(Event::Found(id, Vec::new()))?;
                }
            }
            if let Some((key, legacy)) = page {
                let wanted = || {
                    !self.events.is_closed() && self.pending.lock().unwrap().pages.contains(&key)
                };
                // preserve fresh requests even when a canceled render has the same key
                if let Some(result) =
                    raster::render(&document, &pages, key, legacy, wanted).transpose()
                    && wanted()
                {
                    self.pending.lock().unwrap().pages.retain(|p| *p != key);
                    self.post(match result {
                        Ok(raster) => Event::Rendered(raster),
                        Err(error) => Event::RenderFailed(key, error.to_string()),
                    })?;
                }
            }

            // process one page per text job per turn to keep scrolling responsive
            for job in [&mut copy, &mut markup] {
                let Some(active) = job else { continue };
                let legacy = {
                    let pending = self.pending.lock().unwrap();
                    if pending.superseded(active) {
                        continue;
                    }
                    pending.legacy_pages.contains(&active.next.0)
                };
                let step = active.step(&document, pages.len(), legacy);
                if !matches!(step, Ok(false)) && !self.pending.lock().unwrap().superseded(active) {
                    self.post(job.take().unwrap().finish(step))?;
                }
            }
            if let Some(active) = &mut search {
                {
                    let pending = self.pending.lock().unwrap();
                    if pending.paused || pending.find.is_some() {
                        continue;
                    }
                }
                let done = active.step(&document);
                if done.is_err() || active.next_page > pages.len() {
                    let finished = search.take().unwrap();
                    if self.pending.lock().unwrap().find.is_none() {
                        self.post(match done {
                            Ok(()) => Event::Found(finished.id, finished.hits),
                            Err(error) => Event::FindFailed(finished.id, error.to_string()),
                        })?;
                    }
                }
            } else if page.is_none() && copy.is_none() && markup.is_none() {
                self.ready.recv()?;
            }
        }
        Ok(())
    }
}
