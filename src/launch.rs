//! Route launch requests to one viewer per profile. Finder supplies file URLs
//! through AppKit. Linux and Windows launch a new process for every request.
use crate::storage::Storage;
use anyhow::Result;
use std::path::PathBuf;

pub fn run(mut paths: Vec<PathBuf>, test: Option<PathBuf>) -> Result<()> {
    for path in &mut paths {
        *path = std::path::absolute(&*path)?;
    }
    let (send, receive) = async_channel::unbounded::<Vec<PathBuf>>();
    #[cfg(not(target_os = "macos"))]
    let _instance = if test.is_none() {
        let Some(instance) = instance::open(&Storage::root()?, &paths, send)? else {
            return Ok(());
        };
        Some(instance)
    } else {
        None
    };

    let store = Storage::open()?;
    let app = gpui_platform::application();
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
        cx.set_app_identity("com.previewpromax.viewer", crate::TITLE);
        crate::menus::setup(cx);
        // Finder can send openURLs before applicationDidFinishLaunching.
        while let Ok(files) = receive.try_recv() {
            paths.extend(files);
        }
        crate::start(store, paths, test, cx);
        cx.spawn(async move |cx| {
            while let Ok(files) = receive.recv().await {
                cx.update(|cx| crate::forward(files, cx));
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

#[cfg(any(not(target_os = "macos"), test))]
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

    pub fn open(
        root: &Path,
        paths: &[PathBuf],
        send: Sender<Vec<PathBuf>>,
    ) -> Result<Option<Primary>> {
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
            Err(TryLockError::WouldBlock) => {
                // Commit the entire list atomically, including an empty request
                // to activate the window. No watcher sees an incomplete write.
                let mut packet = tempfile::Builder::new()
                    .prefix("open-")
                    .suffix(".json")
                    .tempfile_in(root)?;
                serde_json::to_writer(&mut packet, paths)?;
                let dest = inbox.join(packet.path().file_name().unwrap());
                packet.into_temp_path().persist_noclobber(dest)?;
                return Ok(None);
            }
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
                && let Ok(files) = serde_json::from_slice(&bytes)
            {
                let _ = send.try_send(files);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn forwards_only_within_one_profile_and_releases_lock() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let (send, receive) = async_channel::unbounded();
        let first = open(a.path(), &[], send.clone()).unwrap().unwrap();
        let _independent = open(b.path(), &[], send.clone()).unwrap().unwrap();
        let paths = [PathBuf::from("first file.pdf"), PathBuf::from("š.pdf")];
        assert!(open(a.path(), &paths, send.clone()).unwrap().is_none());
        for _ in 0..100 {
            if !receive.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(receive.try_recv().unwrap(), paths);
        drop(first);
        let _restart = open(a.path(), &[], send).unwrap().unwrap();
        assert!(receive.is_empty());
    }
}
