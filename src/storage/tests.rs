use super::*;
use crate::{
    annotations::{Annotations, Style},
    pdf::{Glyph, PageText},
};

fn window(name: &str) -> SavedWindow {
    SavedWindow {
        tabs: vec![SavedTab {
            path: name.into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn old_theme_overrides_expire_without_losing_page_preferences() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sessions.json");
    for dark in [true, false] {
        let session = serde_json::json!({
            "imported": true,
            "preferences": { "dark": dark, "lightPages": true, "invertImages": false }
        });
        fs::write(&path, session.to_string())?;
        let store = Storage::isolated(dir.path().into())?;
        let prefs = store.preferences();
        assert!(prefs.light_pages && !prefs.invert_images);
        store.save_preferences(prefs)?;
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        assert!(saved["preferences"].get("dark").is_none());
    }
    Ok(())
}

#[test]
fn restores_open_windows_in_launch_order_and_archives_last_nonempty_tabs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::load(dir.path().into(), None, None)?;
    let mut a = window("one.pdf");
    a.tabs.push(SavedTab {
        path: "Deuxième.pdf".into(),
        page: 11,
        zoom: 2.,
        rotation: 270,
        fit: false,
        top: 135.,
        left: 17.,
        sidebar: false,
        panel: "search".into(),
        query: "target".into(),
        selected: Some(5),
        thumbnail_top: 24.,
        results_top: 345.,
        results_view: Some([200., 513.]),
    });
    a.active = 1;
    let b = window("three.pdf");
    storage.save(a.clone())?;
    storage.clone().save(b.clone())?;
    storage.save(a.clone())?;
    let open = storage.restore();
    assert_eq!(open[0].tabs, a.tabs);
    assert_eq!(open[0].active, 1);
    assert_eq!(open[1].id, b.id);
    let frame = WindowFrame {
        position: Some([-1500., 80.]),
        size: [800., 600.],
        display: Some([12; 16]),
        ..Default::default()
    };
    a.tabs.clear();
    a.frame = Some(frame);
    storage.save(a.clone())?;
    let prefs = Preferences {
        light_pages: true,
        invert_images: false,
    };
    storage.save_preferences(prefs)?;
    drop(storage);
    let reopened = Storage::load(dir.path().into(), None, None)?;
    assert_eq!(reopened.preferences(), prefs);
    assert_eq!(reopened.restore(), open[1..]);
    assert_eq!(reopened.last_frame(), Some(frame));
    let recent = reopened.recent();
    assert_eq!(recent[0].id, a.id);
    assert_eq!(recent[0].tabs, open[0].tabs);
    assert_eq!(recent[0].frame, Some(frame));
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_utf8_paths_keep_the_whole_session_writable() -> Result<()> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut saved = window("Deuxième.pdf");
    saved.tabs.push(SavedTab {
        path: OsStr::from_bytes(b"scans/\xff.pdf").into(),
        page: 17,
        ..Default::default()
    });
    storage.save(saved.clone())?;
    let prefs = Preferences {
        light_pages: true,
        ..Default::default()
    };
    storage.save_preferences(prefs)?;
    drop(storage);
    let snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("sessions.json"))?)?;
    assert_eq!(snapshot["windows"][0]["tabs"][0]["path"], "Deuxième.pdf");
    let reopened = Storage::isolated(dir.path().into())?;
    assert_eq!(reopened.restore()[0].tabs, saved.tabs);
    assert_eq!(reopened.preferences(), prefs);
    Ok(())
}

#[test]
fn failed_startup_keeps_even_an_old_window_available_in_recents() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let first = window("offline.pdf");
    storage.save(first.clone())?;
    for _ in 0..RECENT_LIMIT {
        storage.save(window("later.pdf"))?;
    }
    assert!(storage.recent().iter().all(|w| w.id != first.id));
    storage.save_replacing(SavedWindow::default(), Some(&first.id))?;
    let reopened = Storage::isolated(dir.path().into())?;
    assert_eq!(reopened.recent()[0].tabs, first.tabs);
    assert!(reopened.restore().iter().all(|w| w.id != first.id));
    Ok(())
}

#[test]
fn recent_limit_never_drops_live_windows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::load(dir.path().into(), None, None)?;
    let first = window("first.pdf");
    storage.save(first.clone())?;
    for _ in 0..25 {
        let w = window("later.pdf");
        storage.save(w.clone())?;
        storage.archive(&w.id, None)?;
    }
    assert_eq!(storage.recent().len(), 20);
    assert_eq!(storage.restore()[0].id, first.id);
    Ok(())
}

#[test]
fn migrates_appkit_and_desktop_frames_without_touching_sessions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path();
    let sessions = r#"{
        "windows":[{"id":"abc","tabs":[{"path":"fixture.pdf","page":4,"zoom":1.5,"rotation":90,"fit":false,"top":222.5,"left":3}],
        "active":0,"updated":12,"frame":{"kind":"macos","descriptor":"-1480 200 900 600 -1600 0 1600 900 "}}],
        "open":["abc"],"lastFrame":{"kind":"desktop","position":null,"size":[950,620]}}"#;
    fs::write(old.join("sessions.json"), sessions)?;
    let storage = Storage::load(old.join("native"), Some(old), None)?;
    let mut restored = storage.restore().remove(0);
    assert_eq!(restored.frame.unwrap().position, Some([120., 100.]));
    assert_eq!(restored.tabs[0].top, 222.5);
    assert_eq!(restored.tabs[0].panel, "pages");
    assert_eq!(storage.last_frame().unwrap().size, [950., 620.]);
    restored.tabs[0].page = 9;
    storage.save(restored)?;
    let reopened = Storage::load(old.join("native"), Some(old), None)?;
    assert_eq!(reopened.restore()[0].tabs[0].page, 9);
    assert_eq!(fs::read_to_string(old.join("sessions.json"))?, sessions);
    Ok(())
}

#[test]
fn scales_only_tauri_desktop_frames_once_including_recent_and_last() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path();
    let desktop = r#"{"kind":"desktop","position":[-2560,200],"size":[1600,1000]}"#;
    let snapshot = format!(
        r#"{{"windows":[{{"id":"recent","tabs":[{{"path":"fixture.pdf"}}],
        "active":0,"updated":12,"frame":{desktop}}}],"lastFrame":{desktop}}}"#
    );
    fs::write(old.join("sessions.json"), &snapshot)?;
    let native = old.join("native");
    // Interruption after import must not lose the source units.
    drop(Storage::load(native.clone(), Some(old), None)?);
    let store = Storage::load(native.clone(), Some(old), None)?;
    store.migrate_frames(|frame| frame.logical(2.))?;
    let expected = WindowFrame {
        position: Some([-1280., 100.]),
        size: [800., 500.],
        ..Default::default()
    };
    assert_eq!(store.recent()[0].frame, Some(expected));
    assert_eq!(store.last_frame(), Some(expected));
    drop(store);
    let reopened = Storage::load(native.clone(), Some(old), None)?;
    reopened.migrate_frames(|_| panic!("converted a second time"))?;
    assert_eq!(reopened.last_frame(), Some(expected));
    drop(reopened);
    fs::write(native.join("sessions.json"), &snapshot)?;
    let existing = Storage::load(native, Some(old), None)?;
    existing.migrate_frames(|_| panic!("converted a native frame"))?;
    assert_eq!(existing.last_frame().unwrap().size, [1600., 1000.]);
    assert_eq!(fs::read_to_string(old.join("sessions.json"))?, snapshot);
    Ok(())
}

#[test]
fn a_retried_webkit_import_preserves_explicit_native_preferences() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let origin = root.join("Default/top/origin-hash");
    let local = origin.join("LocalStorage");
    fs::create_dir_all(&local)?;
    fs::write(origin.join("origin"), b"tauri\0localhost")?;
    let previous = Connection::open(local.join("localstorage.sqlite3"))?;
    previous.execute_batch("CREATE TABLE unrelated (a INTEGER)")?;
    let load = |name| Storage::load(root.join(name), None, Some(root));
    for name in ["untouched", "edited"] {
        let store = load(name)?;
        assert!(!store.sessions().imported);
        if name == "edited" {
            store.save_preferences(Preferences::default())?;
        }
    }
    previous.execute_batch("CREATE TABLE ItemTable (key TEXT, value BLOB)")?;
    for (key, value) in [("light-pages", "true"), ("invert-images", "false")] {
        let bytes: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        previous.execute("INSERT INTO ItemTable VALUES (?1,?2)", params![key, bytes])?;
    }
    let retry = load("untouched")?;
    assert!(retry.sessions().imported);
    assert_eq!(
        retry.preferences(),
        Preferences {
            light_pages: true,
            invert_images: false
        }
    );
    assert_eq!(load("edited")?.preferences(), Preferences::default());
    Ok(())
}

#[test]
fn imports_webkit_wal_utf16_legacy_palette_and_rotated_strokes_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let origin = root.join("Default/top/origin-hash");
    let local = origin.join("LocalStorage");
    fs::create_dir_all(&local)?;
    fs::write(origin.join("origin"), b"tauri\0localhost")?;
    let path = local.join("localstorage.sqlite3");
    let previous = Connection::open(&path)?;
    previous.execute_batch(
        "PRAGMA journal_mode = WAL; CREATE TABLE ItemTable (key TEXT, value BLOB)",
    )?;
    for (key, value) in [
        ("light-pages", "true"),
        ("invert-images", "false"),
        (
            "pdf-markup:08efceef948e5f1b6351aa1bdc83d71d",
            r##"[
            {"page":1,"kind":"pink","startItem":0,"startOffset":1,"endItem":1,"endOffset":2},
            {"page":1,"kind":"highlight","color":"#2672d9","startItem":0,"startOffset":0,"endItem":0,"endOffset":1},
            {"page":2,"kind":"unknown"}]"##,
        ),
        (
            "pdf-drawings:08efceef948e5f1b6351aa1bdc83d71d",
            r##"[
            null,{"page":1,"kind":"pencil","points":[[2,2]],"width":4,"rotation":0,"color":"#23834b"},
            {"id":"stroke","page":1,"kind":"rectangle","points":[[0.75,0.5],[1,1]],"width":8,"rotation":90,"color":"#23834b"}]"##,
        ),
    ] {
        let bytes: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        previous.execute("INSERT INTO ItemTable VALUES (?1,?2)", params![key, bytes])?;
    }
    let wal = local.join("localstorage.sqlite3-wal");
    let snapshot = (fs::read(&path)?, fs::read(&wal)?);
    let storage = Storage::load(root.join("native"), None, Some(root))?;
    assert_eq!(
        storage.preferences(),
        Preferences {
            light_pages: true,
            invert_images: false
        }
    );
    let key = "08efceef948e5f1b6351aa1bdc83d71d";
    let mut edits = Annotations::open(&storage, key)?;
    assert_eq!(edits.drawings().len(), 1);
    assert_eq!(edits.drawings()[0].points, [[0.5, 0.25], [1., 0.]]);
    assert_eq!(edits.markup().len(), 2);
    assert_eq!(edits.markup()[0].style, Style::Highlight(0xff87b9));
    assert_eq!(edits.markup()[1].style, Style::Highlight(0x2672d9));
    let text = PageText {
        directions: vec![0],
        legacy_offsets: vec![
            vec![Some(0), Some(1), Some(2)],
            vec![Some(2), None, Some(3)],
        ],
        glyphs: vec![
            Glyph {
                space_before: false,
                suppressed: false,
                ch: 'A',
                rect: [0., 0., 0.1, 0.1],
                line: 0,
            },
            Glyph {
                space_before: false,
                suppressed: false,
                ch: 'B',
                rect: [0.1, 0., 0.2, 0.1],
                line: 0,
            },
            Glyph {
                space_before: false,
                suppressed: false,
                ch: '😀',
                rect: [0., 0.1, 0.1, 0.2],
                line: 1,
            },
        ],
    };
    edits.resolve_legacy(1, &text);
    assert_eq!(edits.markup()[0].range, Some(1..3));
    assert_eq!(edits.markup()[0].rects.len(), 2);
    assert!(edits.erase(1, [0.75, 0.12], [600., 800.])?);
    let reopened = Storage::load(root.join("native"), None, Some(root))?;
    let latest = Annotations::open(&reopened, key)?;
    assert!(latest.drawings().is_empty());
    assert_eq!(latest.markup(), edits.markup());
    assert_eq!((fs::read(&path)?, fs::read(&wal)?), snapshot);
    Ok(())
}

#[test]
fn imports_only_active_webview2_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let local = root.join("EBWebView/Default/Local Storage/leveldb");
    fs::create_dir_all(&local)?;
    // Single synthetic LevelDB FULL record with a precomputed masked CRC32C.
    let mut log = 0xc47b96e2u32.to_le_bytes().to_vec();
    log.extend([188, 0, 1]);
    log.extend(18u64.to_le_bytes());
    log.extend(4u32.to_le_bytes());
    for (key, value) in [
        ("light-pages", Some("false")),
        ("light-pages", Some("true")),
        ("invert-images", Some("false")),
        ("invert-images", None),
    ] {
        let key = format!("_http://tauri.localhost\0\x01{key}");
        log.extend([u8::from(value.is_some()), key.len() as u8]);
        log.extend(key.as_bytes());
        if let Some(value) = value {
            log.extend([value.len() as u8 + 1, 1]);
            log.extend(value.as_bytes());
        }
    }
    let path = local.join("000007.log");
    fs::write(&path, &log)?;
    let storage = Storage::load(root.join("native"), None, Some(root))?;
    assert!(storage.preferences().light_pages);
    assert!(storage.preferences().invert_images);
    assert_eq!(fs::read(&path)?, log);
    assert_eq!(fs::read_dir(local)?.count(), 1);
    Ok(())
}

#[test]
fn imports_webview2_compressed_sqlite() -> Result<()> {
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let local = root.join("EBWebView/Default");
    fs::create_dir_all(&local)?;
    let db = Connection::open(local.join("LocalStorage"))?;
    db.execute_batch("CREATE TABLE maps(row_id INTEGER, storage_key BLOB);
        CREATE TABLE map_entries(map_id INTEGER, key BLOB, value BLOB, value_compression_type INTEGER);
        INSERT INTO maps VALUES(1, 'http://tauri.localhost/'),(2,'http://other.localhost/');")?;
    let value = compress_to_vec(&b"\x01true"[..], CompressionLevel::Fastest);
    db.execute(
        "INSERT INTO map_entries VALUES(1, ?1, ?2, 1), (2, ?1, ?3, 0)",
        params![b"\x01light-pages", value, b"\x01false"],
    )?;
    let storage = Storage::load(root.join("native"), None, Some(root))?;
    assert!(storage.preferences().light_pages);
    Ok(())
}

#[test]
fn unreadable_snapshot_is_preserved_and_does_not_block_new_sessions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let partial = br#"{"windows":["#;
    fs::write(root.join("sessions.json"), partial)?;
    let storage = Storage::load(root.into(), None, None)?;
    assert!(storage.restore().is_empty());
    storage.save(window("after.pdf"))?;
    let backup = fs::read_dir(root)?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with(".invalid.json")
        })
        .unwrap();
    assert_eq!(fs::read(backup.path())?, partial);
    let reopened = Storage::load(root.into(), None, None)?;
    assert_eq!(reopened.restore()[0].tabs[0].path, Path::new("after.pdf"));
    Ok(())
}

#[test]
fn failed_save_rolls_back_both_geometry_and_history() -> Result<()> {
    use crate::annotations::{COLORS, Drawing, Shape};
    let dir = tempfile::tempdir()?;
    let storage = Storage::load(dir.path().into(), None, None)?;
    let mut edits = Annotations::open(&storage, "read-only")?;
    let dot = Drawing {
        page: 1,
        kind: Shape::Pencil,
        width: 4.,
        color: COLORS[0],
        points: vec![[0.2, 0.7]],
    };
    edits.draw(dot.clone())?;
    storage
        .0
        .annotations
        .lock()
        .unwrap()
        .execute_batch("PRAGMA query_only=ON")?;
    assert!(edits.undo().is_err());
    assert!(edits.can_undo());
    assert!(!edits.can_redo());
    assert!(edits.draw(dot.clone()).is_err());
    assert_eq!(edits.drawings(), &[dot]);
    storage
        .0
        .annotations
        .lock()
        .unwrap()
        .execute_batch("PRAGMA query_only=OFF")?;
    assert!(edits.undo()?);
    assert!(edits.drawings().is_empty());
    Ok(())
}

#[test]
fn imports_only_the_webkitgtk_viewer_origin() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let local = root.join("localstorage");
    fs::create_dir_all(&local)?;
    let legacy = Connection::open(local.join("tauri_localhost_0.localstorage"))?;
    legacy.execute_batch(
        "CREATE TABLE ItemTable (key TEXT, value TEXT);
        INSERT INTO ItemTable VALUES('light-pages','true'),('invert-images','false');",
    )?;
    let unrelated = root.join("storage/top/other");
    fs::create_dir_all(unrelated.join("LocalStorage"))?;
    fs::write(unrelated.join("origin"), b"http\0other.example")?;
    let other = Connection::open(unrelated.join("LocalStorage/localstorage.sqlite3"))?;
    other.execute_batch(
        "CREATE TABLE ItemTable (key TEXT, value TEXT);
        INSERT INTO ItemTable VALUES('light-pages','false'),('invert-images','true');",
    )?;
    let storage = Storage::load(root.join("native"), None, Some(root))?;
    assert_eq!(
        storage.preferences(),
        Preferences {
            light_pages: true,
            invert_images: false,
        }
    );
    Ok(())
}

#[test]
fn retry_restores_previous_windows_once_and_keeps_new_native_tabs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("sessions.json");
    let load = || Storage::load(dir.path().join("native"), Some(dir.path()), None);
    fs::write(&old, b"{")?;
    let first = load()?;
    assert!(first.import_pending());
    let native = window("new.pdf");
    first.save(native.clone())?;
    drop(first);

    let data = r#"{"windows":[{"id":"previous","tabs":[{"path":"old.pdf","page":4}],"active":0,"updated":12}],"open":["previous"]}"#;
    fs::write(&old, data)?;
    let retry = load()?;
    assert!(!retry.import_pending());
    let live = retry.restore();
    assert_eq!(live.len(), 2);
    assert_eq!(live[0].tabs[0].page, 4);
    assert_eq!(live[1].id, native.id);
    retry.archive("previous", None)?;
    assert_eq!(load()?.restore(), live[1..]);
    assert_eq!(fs::read_to_string(old)?, data);
    Ok(())
}

#[cfg(unix)]
#[test]
fn inaccessible_legacy_folder_keeps_import_pending_until_access_returns() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let local = dir.path().join("Default/top/origin/LocalStorage");
    fs::create_dir_all(&local)?;
    let path = local.join("localstorage.sqlite3");
    Connection::open(&path)?.execute_batch(
        "CREATE TABLE ItemTable (key TEXT, value TEXT);
         INSERT INTO ItemTable VALUES ('light-pages', 'true')",
    )?;
    let load = || Storage::load(dir.path().join("native"), None, Some(dir.path()));
    fs::set_permissions(&local, fs::Permissions::from_mode(0o000))?;
    let readable = path.try_exists().is_ok();
    let result = load();
    fs::set_permissions(&local, fs::Permissions::from_mode(0o700))?;
    // Privileged test runners can read even a mode-000 directory.
    if !readable {
        assert!(result?.import_pending());
    }
    let retry = load()?;
    assert!(!retry.import_pending());
    assert!(retry.preferences().light_pages);
    Ok(())
}

#[test]
fn retry_offers_older_drawings_without_replacing_native_edits() -> Result<()> {
    use crate::{
        annotations::{COLORS, Drawing, Layers, Shape},
        pdf::Info,
    };
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let local = root.join("LocalStorage");
    fs::create_dir(&local)?;
    let path = local.join("tauri_localhost_0.localstorage");
    fs::write(&path, b"incomplete database")?;
    let load = || Storage::load(root.join("native"), None, Some(root));
    let first = load()?;
    assert!(first.import_pending());

    let id = "0123456789abcdef0123456789abcdef";
    let prefix = "1123456789abcdef0123456789abcdef";
    let digest = "sha256:native";
    let dot = Drawing {
        page: 2,
        kind: Shape::Pencil,
        width: 4.,
        color: COLORS[0],
        points: vec![[0.25, 0.27]],
    };
    for key in [id, digest] {
        Annotations::open(&first, key)?.draw(dot.clone())?;
    }
    drop(first);
    fs::remove_file(&path)?;
    let previous = Connection::open(&path)?;
    previous.execute_batch("CREATE TABLE ItemTable (key TEXT, value TEXT)")?;
    for key in [id, prefix] {
        previous.execute(
            "INSERT INTO ItemTable VALUES (?1, ?2)",
            params![format!("pdf-drawings:{key}"), r##"[{"page":1,"kind":"pencil","points":[[0.5,0.5]],"width":4,"rotation":0,"color":"#23834b"}]"##],
        )?;
    }
    drop(previous);
    let source = fs::read(&path)?;
    let retry = load()?;
    assert!(!retry.import_pending());
    for (key, legacy, copy) in [(id, None, true), (digest, Some(prefix.into()), false)] {
        let info = Info {
            fingerprint: key.into(),
            legacy_fingerprint: legacy,
            pages: vec![[612., 792.]; 3],
            outline: vec![],
            outline_error: false,
        };
        let prompt = || Layers::legacy_candidate(&retry, &info);
        let mut current = Annotations::open(&retry, key)?;
        assert_eq!(current.drawings(), std::slice::from_ref(&dot));
        let (old, rev) = prompt()?.unwrap();
        current.draw(Drawing {
            page: 3,
            ..dot.clone()
        })?;
        assert!(old.resolve_import(&retry, key, rev, true).is_err());
        let (old, rev) = prompt()?.unwrap();
        old.resolve_import(&retry, key, rev, copy)?;
        assert!(prompt()?.is_none());
        let saved = Annotations::open(&load()?, key)?;
        let pages: Vec<_> = saved.drawings().iter().map(|d| d.page).collect();
        assert_eq!(pages, if copy { vec![1, 2, 3] } else { vec![2, 3] });
    }
    assert_eq!(fs::read(&path)?, source);
    Ok(())
}
