//! A document and all its MuPDF handles live on one worker thread. The UI sends
//! the current viewport, not a stream of individual page requests. Replacing it
//! immediately invalidates obsolete work, even while the worker is rasterizing.
mod document;
mod raster;
#[cfg(test)]
mod tests;
mod text;

pub use document::{Info, Link, Outline, Target};
pub use raster::{Raster, RenderKey};
pub use text::{Glyph, Hit, PageText};

use anyhow::{Result, ensure};
use async_channel::{Receiver, Sender};
use mupdf::pdf::PdfDocument;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};
use text::{CopySelection, Search};

// This resource store is shared across documents and windows. Configure it
// before any worker obtains a context, even during concurrent startup opens.
static CONFIGURED: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| mupdf::set_store_max_size(64 << 20).is_ok());

fn open_document(path: &Path) -> Result<PdfDocument> {
    ensure!(*CONFIGURED, "Unable to initialize the PDF cache");
    #[cfg(windows)]
    let path = path.to_str().ok_or(mupdf::Error::InvalidUtf8)?;
    Ok(PdfDocument::open(path)?)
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
    Found(u64, Vec<Hit>),
    FindFailed(u64, String),
}

#[derive(Default)]
struct Requests {
    password: Option<String>,
    pages: Vec<RenderKey>,
    find: Option<(u64, String)>,
    copy: Option<CopySelection>,
}

pub struct Engine {
    pending: Arc<Mutex<Requests>>,
    wake: mpsc::SyncSender<()>,
    events: Sender<Event>,
}

impl Engine {
    pub fn open(path: PathBuf) -> (Self, Receiver<Event>) {
        let (wake, ready) = mpsc::sync_channel(1);
        // Backpressure bounds retained pixel data if the UI is busy.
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

    /// All missing pages and thumbnails, highest priority first. Pass an
    /// empty vector to stop rendering a background tab.
    pub fn request(&self, pages: Vec<RenderKey>) {
        self.pending.lock().unwrap().pages = pages;
        let _ = self.wake.try_send(());
    }

    /// Inclusive page/glyph endpoints. usize::MAX selects through page end.
    /// The selection may span pages that have never been rendered.
    pub fn copy(&self, id: u64, start: (usize, usize), end: (usize, usize)) {
        self.pending.lock().unwrap().copy = Some(CopySelection::new(id, start, end));
        let _ = self.wake.try_send(());
    }

    /// Replaces the previous search. Empty queries cancel without a reply.
    pub fn find(&self, id: u64, query: String) {
        self.pending.lock().unwrap().find = Some((id, query));
        let _ = self.wake.try_send(());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Unblock a pending send. Dropping self.wake also wakes an idle worker.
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

    fn run(&self, path: &Path) -> Result<()> {
        let mut document = open_document(path)?;
        self.authenticate(&mut document)?;
        let info = document::info(&document, path, || self.events.is_closed())?;
        let pages = info.pages.clone();
        self.post(Event::Opened(info))?;
        let mut search = None;
        let mut copy = None;
        while !self.events.is_closed() {
            let (page, query, selection) = {
                let mut pending = self.pending.lock().unwrap();
                (
                    pending.pages.first().copied(),
                    pending.find.take(),
                    pending.copy.take(),
                )
            };
            if let Some((id, query)) = query {
                search = Search::new(id, &query);
            }
            if selection.is_some() {
                copy = selection;
            }
            if let Some(key) = page {
                let wanted = || {
                    !self.events.is_closed() && self.pending.lock().unwrap().pages.contains(&key)
                };
                let result = raster::render(&document, &pages, key, wanted);
                if wanted() {
                    self.pending.lock().unwrap().pages.retain(|p| *p != key);
                    self.post(match result {
                        Ok(raster) => Event::Rendered(raster),
                        Err(error) => Event::RenderFailed(key, error.to_string()),
                    })?;
                }
            }

            // Each text job gets one page per turn. Scrolling never queues
            // behind an entire document's worth of extraction.
            if let Some(active) = &mut copy {
                let step = active.step(&document, pages.len());
                if !matches!(step, Ok(false)) {
                    let finished = copy.take().unwrap();
                    if self.pending.lock().unwrap().copy.is_none() {
                        self.post(match step {
                            Ok(_) => Event::Copied(finished.id, finished.value),
                            Err(error) => Event::CopyFailed(finished.id, error.to_string()),
                        })?;
                    }
                }
            }
            if let Some(active) = &mut search {
                if self.pending.lock().unwrap().find.is_some() {
                    continue;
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
            } else if page.is_none() && copy.is_none() {
                self.ready.recv()?;
            }
        }
        Ok(())
    }
}
