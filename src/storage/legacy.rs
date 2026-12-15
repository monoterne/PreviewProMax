//! Import the reference viewer's sessions and localStorage keys. All lookups
//! stay within application-specific directories. SQLite opens disposable copies
//! so even WAL recovery cannot touch the previous installation's data.
use super::{LegacyFrame, Preferences, Sessions, WindowFrame};
use crate::annotations::Layers;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub(super) fn frame<'de, D: Deserializer<'de>>(d: D) -> Result<Option<WindowFrame>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if let Some(descriptor) = value.get("descriptor").and_then(|v| v.as_str()) {
        // AppKit stores window and screen rectangles with a bottom-left origin.
        let numbers = descriptor
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>();
        if let Ok(v) = numbers
            && v.len() >= 8
            && v.iter().all(|n| n.is_finite())
            && v[2] > 0.
            && v[3] > 0.
        {
            return Ok(Some(WindowFrame {
                position: Some([v[0] - v[4], v[5] + v[7] - v[1] - v[3]]),
                size: [v[2], v[3]],
                legacy: Some(LegacyFrame::AppKit([v[4], v[5], v[6], v[7]])),
                display: None,
            }));
        }
        return Ok(None);
    }
    Ok(serde_json::from_value::<WindowFrame>(value)
        .ok()
        .filter(|f| f.size.iter().all(|n| *n > 0. && n.is_finite())))
}

pub(super) fn sessions(root: &Path) -> Option<Sessions> {
    let path = root.join("sessions.json");
    if root.is_symlink() || path.is_symlink() {
        return None;
    }
    let mut sessions: Sessions = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    // Only the old Tauri profile used physical desktop coordinates. Existing
    // native sessions also use "kind": "desktop" but already contain points.
    for frame in sessions.frames_mut() {
        frame.legacy.get_or_insert(LegacyFrame::Physical);
    }
    Some(sessions)
}

type Items = BTreeMap<String, String>;

fn fingerprint(key: &str) -> Option<&str> {
    key.strip_prefix("pdf-markup:")
        .or_else(|| key.strip_prefix("pdf-drawings:"))
        .filter(|s| !s.is_empty())
}

fn relevant(key: &str) -> bool {
    matches!(key, "light-pages" | "invert-images") || fingerprint(key).is_some()
}

pub(super) fn import(root: Option<&Path>, db: &mut Connection) -> Result<Preferences> {
    let mut items = Items::new();
    if let Some(root) = root
        && root.is_dir()
        && !root.is_symlink()
    {
        #[cfg(any(not(windows), test))]
        webkit(root, &mut items)?;
        #[cfg(any(windows, test))]
        webview2(root, &mut items)?;
    }
    let mut documents = BTreeMap::<&str, Layers>::new();
    for (key, value) in &items {
        if let Some(id) = fingerprint(key) {
            documents.entry(id).or_default().import(key, value);
        }
    }
    let tx = db.transaction()?;
    for (id, layers) in documents {
        tx.execute(
            "INSERT OR IGNORE INTO documents(fingerprint, revision, data) VALUES (?1, 1, ?2)",
            params![id, serde_json::to_string(&layers)?],
        )?;
    }
    tx.commit()?;
    Ok(Preferences {
        dark: None,
        light_pages: items.get("light-pages").is_some_and(|s| s == "true"),
        invert_images: items.get("invert-images").is_none_or(|s| s != "false"),
    })
}

fn utf16(data: &[u8]) -> Option<String> {
    let (pairs, extra) = data.as_chunks::<2>();
    if !extra.is_empty() {
        return None;
    }
    char::decode_utf16(pairs.iter().copied().map(u16::from_le_bytes))
        .collect::<Result<String, _>>()
        .ok()
}

fn sqlite(path: &Path, read: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
    if path.is_symlink() || !path.is_file() {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let copy = temp.path().join("storage.sqlite");
    fs::copy(path, &copy)?;
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    let wal = Path::new(&wal);
    if !wal.is_symlink() && wal.is_file() {
        fs::copy(wal, temp.path().join("storage.sqlite-wal"))?;
    }
    let db = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema = OFF")?;
    read(&db)
}

#[cfg(any(not(windows), test))]
fn read_webkit(path: &Path, items: &mut Items) -> Result<()> {
    use rusqlite::types::ValueRef;
    sqlite(path, |db| {
        let mut statement = db.prepare("SELECT key, value FROM ItemTable")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let Ok(key) = row.get::<_, String>(0) else {
                continue;
            };
            if !relevant(&key) {
                continue;
            }
            let value = match row.get_ref(1)? {
                ValueRef::Blob(bytes) => utf16(bytes),
                ValueRef::Text(bytes) => String::from_utf8(bytes.to_vec()).ok(),
                _ => None,
            };
            if let Some(value) = value {
                items.insert(key, value);
            }
        }
        Ok(())
    })
}

#[cfg(any(not(windows), test))]
fn webkit(root: &Path, items: &mut Items) -> Result<()> {
    // Older WKWebView and WebKitGTK use an origin in the file name.
    for folder in ["LocalStorage", "localstorage"] {
        let directory = root.join(folder);
        if directory.is_symlink() {
            continue;
        }
        read_webkit(&directory.join("tauri_localhost_0.localstorage"), items)?;
    }
    // Unified WebKit storage nests two hashed origins under Default (macOS)
    // or storage (Linux). Only inspect the LocalStorage database there.
    for layout in ["Default", "storage"] {
        let base = root.join(layout);
        if base.is_symlink() || !base.is_dir() {
            continue;
        }
        for top in fs::read_dir(base)? {
            let top = top?;
            if !top.file_type()?.is_dir() {
                continue;
            }
            for origin in fs::read_dir(top.path())? {
                let origin = origin?;
                if !origin.file_type()?.is_dir() {
                    continue;
                }
                let metadata = origin.path().join("origin");
                if metadata.is_symlink() {
                    continue;
                }
                if metadata.is_file() {
                    let bytes = fs::read(metadata)?;
                    if !bytes.windows(5).any(|s| s == b"tauri")
                        || !bytes.windows(9).any(|s| s == b"localhost")
                    {
                        continue;
                    }
                }
                let dir = origin.path().join("LocalStorage");
                if !dir.is_symlink() {
                    read_webkit(&dir.join("localstorage.sqlite3"), items)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn blink(bytes: &[u8]) -> Option<String> {
    match bytes.split_first()? {
        (0, bytes) => utf16(bytes),
        (1, bytes) => Some(bytes.iter().copied().map(char::from).collect()),
        _ => None,
    }
}

#[cfg(any(windows, test))]
fn webview2(root: &Path, items: &mut Items) -> Result<()> {
    use std::io::Read;
    let profile = root.join("EBWebView").join("Default");
    if root.join("EBWebView").is_symlink() || profile.is_symlink() {
        return Ok(());
    }

    let path = profile.join("LocalStorage");
    if !path.is_symlink() && path.is_file() {
        // Recent Chromium builds store larger localStorage values as Zstd.
        return sqlite(&path, |db| {
            let mut query = db.prepare(
                "SELECT key, value, value_compression_type FROM map_entries
                 JOIN maps ON map_id = row_id
                 WHERE CAST(storage_key AS TEXT) IN ('http://tauri.localhost/', 'https://tauri.localhost/')"
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let Some(key) = blink(row.get_ref(0)?.as_blob()?).filter(|k| relevant(k)) else {
                    continue;
                };
                let bytes = row.get_ref(1)?.as_blob()?;
                let value = match row.get::<_, i64>(2)? {
                    0 => blink(bytes),
                    1 => {
                        let Ok(decoder) = ruzstd::decoding::StreamingDecoder::new(bytes) else {
                            continue;
                        };
                        let mut value = Vec::new();
                        decoder.take(16 * 1024 * 1024).read_to_end(&mut value)?;
                        blink(&value)
                    }
                    _ => None,
                };
                if let Some(value) = value {
                    items.insert(key, value);
                }
            }
            Ok(())
        });
    }

    let local = profile.join("Local Storage");
    let level = local.join("leveldb");
    if local.is_symlink() || level.is_symlink() || !level.is_dir() {
        return Ok(());
    }
    // Sequence numbers span both compacted tables and the active write log.
    // Include tombstones when choosing the last version of a key.
    let mut latest = BTreeMap::<String, (u64, Option<String>)>::new();
    for entry in fs::read_dir(level)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let records = match path.extension().and_then(|s| s.to_str()) {
            Some("ldb" | "sst") => leveldb_core::parse_table_bytes(&fs::read(&path)?, &path)?,
            Some("log") => leveldb_core::parse_log_bytes(&fs::read(&path)?, &path)?,
            _ => continue,
        };
        for record in records {
            let raw = record
                .key
                .strip_prefix(b"_http://tauri.localhost\0")
                .or_else(|| record.key.strip_prefix(b"_https://tauri.localhost\0"));
            let Some(key) = raw.and_then(blink).filter(|k| relevant(k)) else {
                continue;
            };
            if latest.get(&key).is_none_or(|(seq, _)| *seq < record.seq) {
                let value = if record.deleted {
                    None
                } else {
                    blink(&record.value)
                };
                latest.insert(key, (record.seq, value));
            }
        }
    }
    for (key, (_, value)) in latest {
        if let Some(value) = value {
            items.insert(key, value);
        }
    }
    Ok(())
}
