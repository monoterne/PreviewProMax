//! Shared profile for native windows. The old Tauri profile is an import source only.
pub mod file_path;
mod legacy;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_ID: &str = "com.previewpromax.viewer";
const RECENT_LIMIT: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    /// None follows the platform appearance, including changes while running.
    pub dark: Option<bool>,
    pub light_pages: bool,
    pub invert_images: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: None,
            light_pages: false,
            invert_images: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LegacyFrame {
    Physical,
    AppKit([f32; 4]),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "desktop")]
pub struct WindowFrame {
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<[u8; 16]>,
    // Import runs before GPUI knows which displays (and scales) are available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<LegacyFrame>,
}

impl WindowFrame {
    pub fn logical(mut self, scale: f32) -> Self {
        if self.legacy.take() == Some(LegacyFrame::Physical) {
            self.size = self.size.map(|v| v / scale);
            self.position = self.position.map(|p| p.map(|v| v / scale));
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedTab {
    #[serde(with = "file_path")]
    pub path: PathBuf,
    pub page: usize,
    pub zoom: f32,
    pub rotation: u16,
    pub fit: bool,
    pub top: f32,
    pub left: f32,
    pub sidebar: bool,
    pub panel: String,
    pub query: String,
    pub selected: Option<usize>,
    pub thumbnail_top: f32,
    pub results_top: f32,
    // The Find viewport can predate the window size if this tab is inactive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results_view: Option<[f32; 2]>,
}

impl SavedTab {
    pub fn clear_find(&mut self) {
        self.query.clear();
        self.selected = None;
        self.results_top = 0.;
        self.results_view = None;
    }
}

impl Default for SavedTab {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            page: 1,
            zoom: 1.25,
            rotation: 0,
            fit: true,
            top: 0.,
            left: 0.,
            sidebar: true,
            panel: "pages".into(),
            query: String::new(),
            selected: None,
            thumbnail_top: 0.,
            results_top: 0.,
            results_view: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindow {
    pub id: String,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    pub updated: u64,
    #[serde(default, deserialize_with = "legacy::frame")]
    pub frame: Option<WindowFrame>,
}

impl Default for SavedWindow {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            id: format!(
                "{:x}-{:x}",
                now.as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
            tabs: Vec::new(),
            active: 0,
            updated: 0,
            frame: None,
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Sessions {
    windows: Vec<SavedWindow>,
    open: Vec<String>,
    #[serde(deserialize_with = "legacy::frame")]
    last_frame: Option<WindowFrame>,
    // Absent while a failed legacy import can retry. A native save, even
    // of the defaults, takes precedence over any later import.
    preferences: Option<Preferences>,
    imported: bool,
    // Existing native profiles have already decided which windows to keep.
    retry_sessions: bool,
}

impl Sessions {
    fn frames_mut(&mut self) -> impl Iterator<Item = &mut WindowFrame> {
        self.windows
            .iter_mut()
            .filter_map(|window| window.frame.as_mut())
            .chain(&mut self.last_frame)
    }

    fn normalize(&mut self) {
        self.windows.retain_mut(|window| {
            window.tabs.retain(|tab| !tab.path.as_os_str().is_empty());
            window.active = window.active.min(window.tabs.len().saturating_sub(1));
            for tab in &mut window.tabs {
                tab.page = tab.page.max(1);
                tab.rotation = tab.rotation % 360 / 90 * 90;
                tab.zoom = tab.zoom.clamp(0.4, 3.);
            }
            !window.id.is_empty() && !window.tabs.is_empty()
        });
        self.windows.sort_by_key(|w| std::cmp::Reverse(w.updated));
        self.open
            .retain(|id| self.windows.iter().any(|w| &w.id == id));
        let mut rank = 0;
        self.windows.retain(|w| {
            rank += 1;
            rank <= RECENT_LIMIT || self.open.contains(&w.id)
        });
    }

    fn write(&self, dir: &Path) -> Result<()> {
        // Keep the last complete snapshot available to readers throughout a save.
        let mut pending = tempfile::NamedTempFile::new_in(dir)?;
        // A theme switch writes the full session. Batch the serializer's
        // small writes before the atomic rename.
        let mut output = BufWriter::new(pending.as_file_mut());
        serde_json::to_writer(&mut output, self)?;
        output.flush()?;
        drop(output);
        pending.persist(dir.join("sessions.json"))?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Storage(Arc<Profile>);

struct Profile {
    directory: PathBuf,
    sessions: Mutex<Sessions>,
    annotations: Mutex<Connection>,
}

impl Storage {
    pub fn root() -> Result<PathBuf> {
        let directory = if let Some(directory) = std::env::var_os("PPM_PROFILE_DIR") {
            PathBuf::from(directory)
        } else {
            dirs::config_dir()
                .context("missing config directory")?
                .join(APP_ID)
                .join("native")
        };
        fs::create_dir_all(&directory)?;
        Ok(directory)
    }

    /// Open an independent profile without consulting a Tauri installation.
    pub fn isolated(directory: PathBuf) -> Result<Self> {
        Self::load(directory, None, None)
    }

    pub fn open() -> Result<Self> {
        let directory = Self::root()?;
        if std::env::var_os("PPM_PROFILE_DIR").is_some() {
            return Self::isolated(directory);
        }
        #[cfg(target_os = "macos")]
        let web_data =
            dirs::home_dir().map(|dir| dir.join("Library/WebKit").join(APP_ID).join("WebsiteData"));
        #[cfg(not(target_os = "macos"))]
        let web_data = dirs::data_local_dir().map(|dir| dir.join(APP_ID));
        Self::load(directory.clone(), directory.parent(), web_data.as_deref())
    }

    fn load(
        directory: PathBuf,
        old_config: Option<&Path>,
        web_data: Option<&Path>,
    ) -> Result<Self> {
        fs::create_dir_all(&directory)?;
        let mut db = Connection::open(directory.join("annotations.sqlite3"))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS documents (
                fingerprint TEXT PRIMARY KEY NOT NULL,
                revision INTEGER NOT NULL,
                data TEXT NOT NULL
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS pending_imports (
                fingerprint TEXT PRIMARY KEY NOT NULL,
                data TEXT
            ) WITHOUT ROWID",
        )?;

        let path = directory.join("sessions.json");
        let first_run = !path.try_exists()?;
        let mut sessions: Sessions = if first_run {
            Sessions {
                retry_sessions: old_config.is_some(),
                ..Default::default()
            }
        } else {
            let bytes = fs::read(&path)?;
            match serde_json::from_slice(&bytes) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    // A damaged session must not block opening a new document.
                    // Preserve the original before allowing any further saves.
                    use std::io::Write;
                    let mut backup = tempfile::Builder::new()
                        .prefix("sessions-")
                        .suffix(".invalid.json")
                        .tempfile_in(&directory)?;
                    backup.write_all(&bytes)?;
                    backup.keep()?;
                    eprintln!("Unable to restore the previous session: {error}");
                    let snapshot = Sessions {
                        imported: true,
                        ..Default::default()
                    };
                    snapshot.write(&directory)?;
                    snapshot
                }
            }
        };
        let needs_write = !sessions.imported || sessions.retry_sessions;
        if sessions.retry_sessions
            && let Some(root) = old_config
        {
            match legacy::sessions(root, &mut sessions) {
                Ok(()) => sessions.retry_sessions = false,
                Err(error) => eprintln!("Unable to import previous windows: {error:#}"),
            }
        }
        sessions.normalize();
        if !sessions.imported {
            // A retry never overwrites a native edit, even an empty annotation list.
            match legacy::import(web_data, &mut db) {
                Ok(prefs) => {
                    sessions.preferences.get_or_insert(prefs);
                    sessions.imported = true;
                }
                Err(error) => eprintln!("Unable to import previous viewer data: {error:#}"),
            }
        }
        if needs_write {
            sessions.write(&directory)?;
        }
        Ok(Self(Arc::new(Profile {
            directory,
            sessions: Mutex::new(sessions),
            annotations: Mutex::new(db),
        })))
    }

    pub fn directory(&self) -> &Path {
        &self.0.directory
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.0.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, change: impl FnOnce(&mut Sessions)) -> Result<()> {
        let mut current = self.sessions();
        let mut next = current.clone();
        change(&mut next);
        next.normalize();
        next.write(self.directory())?;
        *current = next;
        Ok(())
    }

    pub fn import_pending(&self) -> bool {
        let sessions = self.sessions();
        sessions.retry_sessions || !sessions.imported
    }

    pub fn preferences(&self) -> Preferences {
        self.sessions().preferences.unwrap_or_default()
    }

    pub fn save_preferences(&self, preferences: Preferences) -> Result<()> {
        self.update(|s| s.preferences = Some(preferences))
    }

    /// Convert imported frames, including recent windows, in one snapshot.
    pub fn migrate_frames(&self, convert: impl Fn(WindowFrame) -> WindowFrame) -> Result<()> {
        if !self
            .sessions()
            .frames_mut()
            .any(|frame| frame.legacy.is_some())
        {
            return Ok(());
        }
        self.update(|sessions| {
            for frame in sessions.frames_mut().filter(|frame| frame.legacy.is_some()) {
                *frame = convert(*frame);
            }
        })
    }

    pub fn last_frame(&self) -> Option<WindowFrame> {
        self.sessions().last_frame
    }

    pub fn restore(&self) -> Vec<SavedWindow> {
        let sessions = self.sessions();
        sessions
            .open
            .iter()
            .filter_map(|id| sessions.windows.iter().find(|w| &w.id == id).cloned())
            .collect()
    }

    pub fn recent(&self) -> Vec<SavedWindow> {
        self.sessions()
            .windows
            .iter()
            .take(RECENT_LIMIT)
            .cloned()
            .collect()
    }

    /// Remove Find state left by older versions, including archived windows.
    pub fn forget_search(&self, path: &Path) -> Result<()> {
        let has_search = |tab: &SavedTab| {
            tab.path == path
                && (!tab.query.is_empty() || tab.selected.is_some() || tab.results_top != 0.)
        };
        if !self
            .sessions()
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .any(has_search)
        {
            return Ok(());
        }
        self.update(|s| {
            for tab in s.windows.iter_mut().flat_map(|w| &mut w.tabs) {
                if has_search(tab) {
                    tab.clear_find();
                }
            }
        })
    }

    /// Save a live window. Leaving it open here restores it at next launch.
    pub fn save(&self, window: SavedWindow) -> Result<()> {
        self.save_replacing(window, None)
    }

    /// Archive the full session and save its partial replacement in one write.
    pub fn save_replacing(&self, mut window: SavedWindow, original: Option<&str>) -> Result<()> {
        if window.tabs.is_empty() && original.is_none() {
            return self.archive(&window.id, window.frame);
        }
        ensure!(!window.id.is_empty(), "missing session ID");
        self.update(|s| {
            if let Some(frame) = window.frame {
                s.last_frame = Some(frame);
            } else if let Some(old) = s.windows.iter().find(|w| w.id == window.id) {
                window.frame = old.frame;
            }
            window.updated = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if let Some(id) = original {
                // A long-running window may have fallen below the Recents limit.
                if let Some(index) = s.windows.iter().position(|w| w.id == id) {
                    let mut full = s.windows.remove(index);
                    full.updated = window.updated;
                    s.windows.insert(0, full);
                }
                if window.tabs.is_empty() {
                    s.open.retain(|old| old != id);
                    return;
                }
                if let Some(slot) = s.open.iter_mut().find(|old| *old == id) {
                    *slot = window.id.clone();
                }
            }
            s.windows.retain(|w| w.id != window.id);
            if !s.open.contains(&window.id) {
                s.open.push(window.id.clone());
            }
            s.windows.insert(0, window);
        })
    }

    /// Close a window without discarding its last nonempty tab list.
    pub fn archive(&self, id: &str, frame: Option<WindowFrame>) -> Result<()> {
        self.update(|s| {
            s.open.retain(|old| old != id);
            if let Some(frame) = frame {
                s.last_frame = Some(frame);
                if let Some(saved) = s.windows.iter_mut().find(|w| w.id == id) {
                    saved.frame = Some(frame);
                }
            }
        })
    }

    pub(crate) fn legacy_edits(
        &self,
        key: &str,
        prefix: Option<&str>,
    ) -> Result<Option<(String, i64)>> {
        let db = self.0.annotations.lock().unwrap_or_else(|e| e.into_inner());
        // A pending import has newer native edits. For a digest we can only
        // identify its old prefix now, when the document is actually opened.
        Ok(db
            .query_row(
                "SELECT coalesce(p.data, old.data), d.revision
                 FROM pending_imports p JOIN documents d USING (fingerprint)
                 LEFT JOIN documents old ON old.fingerprint = ?2
                 WHERE p.fingerprint = ?1 AND (p.data IS NOT NULL OR old.data IS NOT NULL)
                 UNION ALL
                 SELECT data, 0 FROM documents WHERE fingerprint = ?2
                 AND NOT EXISTS (SELECT 1 FROM documents WHERE fingerprint = ?1)",
                params![key, prefix],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub(crate) fn resolve_import(
        &self,
        key: &str,
        revision: i64,
        data: Option<&str>,
    ) -> Result<()> {
        let mut db = self.0.annotations.lock().unwrap_or_else(|e| e.into_inner());
        let tx = db.transaction()?;
        ensure!(
            tx.execute("DELETE FROM pending_imports WHERE fingerprint = ?1", [key])? == 1,
            "another window already answered the import prompt"
        );
        if let Some(data) = data {
            ensure!(
                tx.execute(
                    "UPDATE documents SET data = ?1, revision = revision + 1
                     WHERE fingerprint = ?2 AND revision = ?3",
                    params![data, key, revision],
                )? == 1,
                "annotations changed in another window"
            );
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn read_edits(&self, key: &str, revision: i64) -> Result<Option<(i64, String)>> {
        let db = self.0.annotations.lock().unwrap_or_else(|e| e.into_inner());
        Ok(db
            .query_row(
                "SELECT revision, data FROM documents WHERE fingerprint = ?1 AND revision != ?2",
                params![key, revision],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub(crate) fn write_edits(&self, key: &str, revision: i64, data: &str) -> Result<()> {
        let db = self.0.annotations.lock().unwrap_or_else(|e| e.into_inner());
        let changed = db.execute(
            "INSERT INTO documents(fingerprint, revision, data) VALUES (?1, ?2 + 1, ?3)
             ON CONFLICT(fingerprint) DO UPDATE SET revision = excluded.revision, data = excluded.data
             WHERE documents.revision = ?2",
            params![key, revision, data],
        )?;
        ensure!(changed == 1, "annotations changed in another window");
        Ok(())
    }
}

#[cfg(test)]
mod tests;
