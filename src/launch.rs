//! Route launch requests to one viewer per profile. Finder supplies file URLs
//! through AppKit. Linux and Windows launch a new process for every request.
#[cfg(target_os = "macos")]
use crate::open_in_front as forward;
use crate::storage::Storage;
use anyhow::Result;
#[cfg(not(target_os = "macos"))]
use instance::forward;
use std::path::PathBuf;

pub fn run(mut paths: Vec<PathBuf>, test: Option<PathBuf>) -> Result<()> {
    for path in &mut paths {
        *path = std::path::absolute(&*path)?;
    }
    let (send, receive) = async_channel::unbounded::<Vec<PathBuf>>();
    let root = Storage::root()?;
    let instance = instance::open(&root, send.clone())?;
    let store = match &instance {
        Some(_) => Some(Storage::open()?),
        // Finder delivers files through AppKit while the second copy starts.
        None if cfg!(target_os = "macos") && paths.is_empty() => None,
        None => return instance::post(&root, paths),
    };

    let app = gpui_platform::application();
    #[cfg(target_os = "macos")]
    let app = if store.is_none() {
        // Collect the startup event without showing a second Dock icon.
        app.with_windowing(gpui::WindowingRequest::Headless)
    } else {
        app
    };
    #[cfg(target_os = "macos")]
    if test.is_none() {
        let reopen = send.clone();
        app.on_open_urls(move |urls| {
            let paths = local_files(urls);
            if !paths.is_empty() {
                let _ = send.try_send(paths);
            }
        });
        app.on_reopen(move |_| {
            let _ = reopen.try_send(Vec::new());
        });
    }
    app.run(move |cx| {
        // Merge early Finder events into the initial session. Other platforms
        // must deliver each launch separately, including empty requests.
        #[cfg(target_os = "macos")]
        while let Ok(files) = receive.try_recv() {
            paths.extend(files);
        }
        let Some(store) = store else {
            if let Err(error) = instance::post(&root, paths) {
                eprintln!("Forwarding launch request failed: {error}");
            }
            cx.quit();
            return;
        };
        cx.set_app_identity("com.previewpromax.viewer", crate::TITLE);
        #[cfg(target_os = "linux")]
        crate::chrome::prompt::setup(cx);
        crate::menus::setup(cx);
        crate::start(store, paths, test, cx);
        cx.spawn(async move |cx| {
            while let Ok(files) = receive.recv().await {
                cx.update(|cx| forward(files, cx));
            }
        })
        .detach();
    });
    Ok(())
}

#[cfg(target_os = "macos")]
fn local_files(urls: Vec<String>) -> Vec<PathBuf> {
    urls.into_iter()
        .filter_map(|s| url::Url::parse(&s).ok()?.to_file_path().ok())
        .collect()
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn finder_preserves_file_order_and_decodes_names_once() {
    let files = local_files(vec![
        "file:///tmp/one%20file.pdf".into(),
        "https://example.com/remote.pdf".into(),
        "file:///tmp/%C5%A1%2520.pdf".into(),
    ]);
    assert_eq!(
        files,
        [
            PathBuf::from("/tmp/one file.pdf"),
            PathBuf::from("/tmp/š%20.pdf")
        ]
    );
}

#[cfg(test)]
#[gpui::test]
fn second_launch_opens_blank_window_but_files_and_reopen_use_the_front(
    cx: &mut gpui::TestAppContext,
) {
    use crate::Viewer;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forwarded file.pdf");
    std::fs::write(&path, crate::smoke::PDF).unwrap();
    let store = Storage::isolated(dir.path().join("profile")).unwrap();
    cx.background_executor.allow_parking();
    cx.update(|cx| {
        crate::menus::setup(cx);
        crate::start(store, vec![], None, cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(cx.windows().len(), 1);
        instance::forward(vec![], cx);
    });
    cx.run_until_parked();
    let front = cx.update(|cx| {
        let windows = cx.windows();
        assert_eq!(windows.len(), 2);
        let front = windows[1].downcast::<Viewer>().unwrap();
        assert!(front.read(cx).unwrap().tab().info.is_none());
        front.update(cx, |_, w, _| w.activate_window()).unwrap();
        front
    });
    cx.run_until_parked();
    cx.update(|cx| instance::forward(vec![path.clone()], cx));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| front.read(cx).unwrap().tab().state.path == path) {
            break;
        }
        assert!(Instant::now() < deadline, "forwarded PDF did not open");
        std::thread::sleep(Duration::from_millis(2));
    }
    // A macOS Dock reopen activates the existing window.
    #[cfg(target_os = "macos")]
    cx.update(|cx| forward(vec![], cx));
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(cx.windows().len(), 2);
        assert_eq!(front.read(cx).unwrap().tab().state.path, path);
    });
}

mod instance {
    use anyhow::Result;
    use async_channel::Sender;
    use notify::{RecommendedWatcher, RecursiveMode, Watcher};
    use std::fs::{self, File, TryLockError};
    use std::path::{Path, PathBuf};

    // The lock is held for the run loop's lifetime and released by the OS on
    // crash. The inbox works across Flatpak sandboxes and needs no network.
    pub struct Primary {
        _watcher: RecommendedWatcher,
        _lock: File,
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub(super) fn forward(paths: Vec<PathBuf>, cx: &mut gpui::App) {
        if paths.is_empty() {
            crate::open_window(Default::default(), paths, None, cx);
            cx.activate(true);
        } else {
            crate::open_in_front(paths, cx);
        }
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    struct LaunchPath(#[serde(with = "crate::storage::file_path")] PathBuf);

    // Publish the entire list atomically, including an empty reopen request.
    pub fn post(root: &Path, paths: Vec<PathBuf>) -> Result<()> {
        let mut packet = tempfile::Builder::new()
            .prefix("open-")
            .suffix(".json")
            .tempfile_in(root)?;
        let files = paths.into_iter().map(LaunchPath).collect::<Vec<_>>();
        serde_json::to_writer(&mut packet, &files)?;
        let dest = root.join("inbox").join(packet.path().file_name().unwrap());
        packet.into_temp_path().persist_noclobber(dest)?;
        Ok(())
    }

    pub fn open(root: &Path, send: Sender<Vec<PathBuf>>) -> Result<Option<Primary>> {
        let inbox = root.join("inbox");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&inbox)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("viewer.lock"))?;
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error.into()),
            Ok(()) => {}
        }

        let dir = inbox.clone();
        let receiver = send.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event) if event.kind.is_access() || event.kind.is_remove() => {}
                Ok(_) => {
                    if let Err(error) = drain(&dir, &receiver) {
                        eprintln!("Reading launch requests failed: {error}");
                    }
                }
                Err(error) => eprintln!("Watching for launches failed: {error}"),
            })?;
        watcher.watch(&inbox, RecursiveMode::NonRecursive)?;
        // Recover any requests that arrived before watch() or during shutdown.
        drain(&inbox, &send)?;
        Ok(Some(Primary {
            _watcher: watcher,
            _lock: lock,
        }))
    }

    fn drain(inbox: &Path, send: &Sender<Vec<PathBuf>>) -> std::io::Result<()> {
        for entry in fs::read_dir(inbox)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("open-")
                || !name.ends_with(".json")
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            let path = entry.path();
            let Ok(bytes) = fs::read(&path) else { continue };
            // Only the first reader removes a packet and delivers it.
            if fs::remove_file(&path).is_ok()
                && let Ok(files) = serde_json::from_slice::<Vec<LaunchPath>>(&bytes)
            {
                let _ = send.try_send(files.into_iter().map(|file| file.0).collect());
            }
        }
        Ok(())
    }

    #[cfg(all(test, unix))]
    #[test]
    fn forwards_non_utf8_paths_in_order() -> Result<()> {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let dir = tempfile::tempdir()?;
        let inbox = dir.path().join("inbox");
        fs::create_dir(&inbox)?;
        let paths = [
            PathBuf::from("first.pdf"),
            OsStr::from_bytes(b"scans/\xff.pdf").into(),
        ];
        post(dir.path(), paths.to_vec())?;
        let (send, receive) = async_channel::unbounded();
        drain(&inbox, &send)?;
        assert_eq!(receive.try_recv()?, paths);
        Ok(())
    }

    #[cfg(all(test, target_os = "macos"))]
    #[test]
    fn second_cli_process_forwards_before_opening_storage() {
        let file = PathBuf::from("forwarded file.pdf");
        if let Some(profile) = std::env::var_os("PPM_TEST_SECOND_LAUNCH") {
            assert_eq!(std::env::var_os("PPM_PROFILE_DIR"), Some(profile));
            return super::run(vec![file], None).unwrap();
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join(&file), crate::smoke::PDF).unwrap();
        // Fail immediately if the child tries to open storage or start a GUI.
        fs::create_dir(root.join("annotations.sqlite3")).unwrap();
        let owner = File::create(root.join("viewer.lock")).unwrap();
        owner.lock().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("launch::instance::second_cli_process_forwards_before_opening_storage")
            .current_dir(&root)
            .env("PPM_PROFILE_DIR", &root)
            .env("PPM_TEST_SECOND_LAUNCH", &root)
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        let (send, receive) = async_channel::unbounded();
        drain(&root.join("inbox"), &send).unwrap();
        assert_eq!(receive.try_recv().unwrap(), [root.join(file)]);
        assert!(receive.is_empty());
    }

    #[cfg(test)]
    #[test]
    fn forwards_only_within_one_profile_and_releases_lock() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let (send, receive) = async_channel::unbounded();
        let first = open(a.path(), send.clone()).unwrap().unwrap();
        let _independent = open(b.path(), send.clone()).unwrap().unwrap();
        let paths = [PathBuf::from("first file.pdf"), PathBuf::from("š.pdf")];
        for request in [paths.as_slice(), &[]] {
            assert!(open(a.path(), send.clone()).unwrap().is_none());
            post(a.path(), request.to_vec()).unwrap();
            for _ in 0..100 {
                if !receive.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert_eq!(receive.try_recv().unwrap(), request);
        }
        drop(first);
        let _restart = open(a.path(), send).unwrap().unwrap();
        assert!(receive.is_empty());
    }
}

#[cfg(test)]
#[gpui::test]
fn startup_files_open_in_the_front_restored_window(cx: &mut gpui::TestAppContext) {
    use crate::{SavedWindow, Viewer, storage::SavedTab};
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let store = Storage::isolated(dir.path().join("profile")).unwrap();
    let [back, front, requested] = ["back.pdf", "front.pdf", "requested.pdf"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, crate::smoke::PDF).unwrap();
        path
    });
    for path in [back, front.clone()] {
        store
            .save(SavedWindow {
                tabs: vec![SavedTab {
                    path,
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
    }
    cx.background_executor.allow_parking();
    cx.update(|cx| {
        crate::menus::setup(cx);
        crate::start(store, vec![requested.clone()], None, cx);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 2);
            let views = windows
                .iter()
                .map(|w| w.downcast::<Viewer>().unwrap().read(cx).unwrap());
            let Some(view) = views.into_iter().find(|v| v.tab().state.path == requested) else {
                return false;
            };
            assert_eq!(view.tabs[0].state.path, front);
            #[cfg(not(target_os = "linux"))]
            assert_eq!(cx.active_window(), windows.last().copied());
            true
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "startup document was never shown"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
