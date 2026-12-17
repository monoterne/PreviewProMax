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

// A missing file is normal on a clean install. Permission and I/O errors
// must leave migration pending. Never follow links into another profile.
fn kind(path: &Path) -> std::io::Result<Option<fs::FileType>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn directory(path: &Path) -> std::io::Result<bool> {
    Ok(kind(path)?.is_some_and(|t| t.is_dir()))
}

fn file(path: &Path) -> std::io::Result<bool> {
    Ok(kind(path)?.is_some_and(|t| t.is_file()))
}

pub(super) fn sessions(root: &Path, current: &mut Sessions) -> Result<()> {
    let path = root.join("sessions.json");
    if !directory(root)? || !file(&path)? {
        return Ok(());
    }
    let mut sessions: Sessions = serde_json::from_slice(&fs::read(path)?)?;
    // Only the old Tauri profile used physical desktop coordinates. Existing
    // native sessions also use "kind": "desktop" but already contain points.
    for frame in sessions.frames_mut() {
        frame.legacy.get_or_insert(LegacyFrame::Physical);
    }
    // A previous attempt may have left usable native windows and settings.
    sessions
        .windows
        .retain(|old| !current.windows.iter().any(|w| w.id == old.id));
    sessions.normalize();
    sessions.open.append(&mut current.open);
    current.open = sessions.open;
    current.windows.extend(sessions.windows);
    current.last_frame = current.last_frame.or(sessions.last_frame);
    Ok(())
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
        && directory(root)?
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
    if !documents.is_empty() {
        // A user could annotate an ID-less PDF before the old profile became
        // readable. Its prefix is unknown until it opens again.
        tx.execute(
            "INSERT OR IGNORE INTO pending_imports(fingerprint)
             SELECT fingerprint FROM documents WHERE fingerprint GLOB 'sha256:*'",
            [],
        )?;
    }
    for (id, layers) in documents {
        let data = serde_json::to_string(&layers)?;
        if tx.execute(
            "INSERT OR IGNORE INTO documents(fingerprint, revision, data) VALUES (?1, 1, ?2)",
            params![id, data],
        )? == 0
        {
            tx.execute(
                "INSERT OR IGNORE INTO pending_imports(fingerprint, data)
                 SELECT fingerprint, ?2 FROM documents WHERE fingerprint = ?1 AND data != ?2",
                params![id, data],
            )?;
        }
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
    if !file(path)? {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let copy = temp.path().join("storage.sqlite");
    fs::copy(path, &copy)?;
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    let wal = Path::new(&wal);
    if file(wal)? {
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
        let dir = root.join(folder);
        if !directory(&dir)? {
            continue;
        }
        read_webkit(&dir.join("tauri_localhost_0.localstorage"), items)?;
    }
    // Unified WebKit storage nests two hashed origins under Default (macOS)
    // or storage (Linux). Only inspect the LocalStorage database there.
    for layout in ["Default", "storage"] {
        let base = root.join(layout);
        if !directory(&base)? {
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
                let origin_type = kind(&metadata)?;
                if origin_type.is_some_and(|t| t.is_symlink()) {
                    continue;
                }
                if origin_type.is_some_and(|t| t.is_file()) {
                    let bytes = fs::read(metadata)?;
                    if !bytes.windows(5).any(|s| s == b"tauri")
                        || !bytes.windows(9).any(|s| s == b"localhost")
                    {
                        continue;
                    }
                }
                let dir = origin.path().join("LocalStorage");
                if directory(&dir)? {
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
    if !directory(&root.join("EBWebView"))? || !directory(&profile)? {
        return Ok(());
    }

    let path = profile.join("LocalStorage");
    if file(&path)? {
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
    if !directory(&local)? || !directory(&level)? {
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
