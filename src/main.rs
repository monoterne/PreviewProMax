#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod chrome;
mod controls;
mod i18n;
mod icons;
mod input;
mod launch;
mod menus;
mod overlay;
mod pages;
mod sidebar;
mod smoke;
mod viewer;

use gpui::{prelude::*, *};
use preview_pro_max::{annotations, layout, pdf, storage};
use std::path::PathBuf;
use storage::{SavedWindow, Storage};
use viewer::Viewer;

const TITLE: &str = "Preview Pro Max";
struct Profile(Storage);
impl Global for Profile {}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--smoke-test".as_ref()) {
        return smoke::engine();
    }
    if first.as_deref() == Some("--ui-test".as_ref()) {
        let marker = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing test output path"))?;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("viewer.pdf");
        std::fs::write(&path, smoke::PDF)?;
        // Executed on the startup thread before initializing any libraries.
        unsafe {
            std::env::set_var("PPM_PROFILE_DIR", temp.path());
        }
        return launch::run(vec![path], Some(marker.into()));
    }
    let paths = first
        .into_iter()
        .chain(args)
        .filter(|s| !s.to_string_lossy().starts_with("-psn_"))
        .map(|s| {
            url::Url::parse(&s.to_string_lossy())
                .ok()
                .and_then(|u| u.to_file_path().ok())
                .unwrap_or_else(|| PathBuf::from(s))
        })
        .collect();
    launch::run(paths, None)
}

fn start(store: Storage, paths: Vec<PathBuf>, test: Option<PathBuf>, cx: &mut App) {
    let sessions = store.restore();
    cx.set_global(Profile(store));
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit()
        }
    })
    .detach();
    if sessions.is_empty() {
        open_window(SavedWindow::default(), paths, test, cx);
    } else {
        let mut incoming = Some(paths);
        for session in sessions {
            open_window(session, incoming.take().unwrap_or_default(), None, cx);
        }
    }
    cx.activate(true);
}

fn forward(paths: Vec<PathBuf>, cx: &mut App) {
    let front = cx
        .active_window()
        .or_else(|| cx.window_stack()?.into_iter().next())
        .or_else(|| cx.windows().into_iter().next());
    if let Some(window) = front.and_then(|w| w.downcast::<Viewer>()) {
        let _ = window.update(cx, |v, w, cx| {
            w.activate_window();
            v.open_paths(paths, w, cx);
        });
    } else {
        open_window(SavedWindow::default(), paths, None, cx);
    }
    cx.activate(true);
}

fn open_window(session: SavedWindow, paths: Vec<PathBuf>, test: Option<PathBuf>, cx: &mut App) {
    let store = cx.global::<Profile>().0.clone();
    let frame = session.frame.or_else(|| store.last_frame());
    let [width, height] = frame.map(|f| f.size).unwrap_or([1080., 760.]);
    let mut bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    if let Some([x, y]) = frame.and_then(|f| f.position) {
        let p = point(px(x), px(y));
        if cx.displays().iter().any(|d| d.bounds().contains(&p)) {
            bounds.origin = p;
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(680.), px(440.))),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then_some(point(px(16.), px(16.))),
        }),
        #[cfg(target_os = "linux")]
        icon: ::image::load_from_memory(include_bytes!("../packaging/icons/128x128.png"))
            .ok()
            .map(|img| std::sync::Arc::new(img.into_rgba8())),
        app_id: Some(std::env::var("FLATPAK_ID").unwrap_or_else(|_| "preview-pro-max".into())),
        ..Default::default()
    };
    cx.open_window(options, move |w, cx| {
        cx.new(|cx| Viewer::new(store, session, paths, test, w, cx))
    })
    .detach_and_log_err(cx);
}

#[cfg(all(test, feature = "visual"))]
mod visual;
