#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod appearance;
mod chrome;
mod controls;
mod frame;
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
        // A Windows GUI process can start with no attached standard error.
        // Leave the panic at the requested test output path in that case.
        #[cfg(windows)]
        {
            let path = marker.clone();
            let default = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                use std::io::Write;
                if let Ok(mut file) = std::fs::File::create_new(&path) {
                    let _ = writeln!(file, "{info}");
                }
                default(info);
            }));
        }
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
    #[cfg(windows)]
    if let Err(error) = appearance::watch_colors(cx) {
        eprintln!("Unable to watch Windows color changes: {error}");
    }
    #[cfg(not(target_os = "linux"))]
    frame::migrate(&store, cx, 1.);
    let mut sessions = store.restore();
    cx.set_global(Profile(store));
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit()
        }
    })
    .detach();
    // Restore in launch order. The last window comes to the front, so give
    // it any files requested at startup as well as the saved tabs.
    let front = sessions.pop().unwrap_or_default();
    for session in sessions {
        open_window(session, Vec::new(), None, cx);
    }
    open_window(front, paths, test, cx);
    cx.activate(true);
}

fn open_in_front(paths: Vec<PathBuf>, cx: &mut App) {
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

fn open_window(mut session: SavedWindow, paths: Vec<PathBuf>, test: Option<PathBuf>, cx: &mut App) {
    let store = cx.global::<Profile>().0.clone();
    let frame = session.frame.or_else(|| store.last_frame());
    let (display_id, bounds) = frame::placement(frame.filter(|f| f.legacy.is_none()), cx);
    let options = WindowOptions {
        display_id,
        // On macOS and Windows GPUI can keep the window hidden until the
        // initial draw. Linux maps the surface to obtain its output scale.
        show: cfg!(target_os = "linux"),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(frame::minimum_size()),
        #[cfg(windows)]
        window_background: if appearance::acrylic() {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            appears_transparent: cfg!(any(target_os = "macos", windows)),
            traffic_light_position: None,
        }),
        #[cfg(target_os = "linux")]
        window_decorations: std::env::var("XDG_CURRENT_DESKTOP")
            .ok()
            .filter(|desktops| {
                desktops
                    .split(':')
                    .any(|name| matches!(name, "GNOME" | "KDE"))
            })
            .map(|_| WindowDecorations::Client),
        #[cfg(target_os = "linux")]
        icon: ::image::load_from_memory(include_bytes!("../packaging/icons/128x128.png"))
            .ok()
            .map(|img| std::sync::Arc::new(img.into_rgba8())),
        app_id: Some(std::env::var("FLATPAK_ID").unwrap_or_else(|_| "preview-pro-max".into())),
        ..Default::default()
    };
    cx.open_window(options, move |w, cx| {
        #[cfg(target_os = "linux")]
        {
            // Linux's output scale is available only after mapping the surface.
            // X11 also adds two pixels to x during GPUI window creation.
            let store = store.clone();
            w.on_next_frame(move |w, cx| {
                frame::migrate(&store, cx, w.scale_factor());
                if let Some(saved) = frame
                    && (saved.legacy.is_some() || cx.compositor_name() == "X11")
                {
                    frame::apply(saved, w, cx);
                }
            });
        }
        #[cfg(target_os = "macos")]
        if test.is_some() {
            smoke::drive_hidden_window(w, cx);
        }
        #[cfg(not(target_os = "linux"))]
        w.defer(cx, |w, _| w.activate_window());
        session.frame = Some(frame::capture(w, cx));
        cx.new(|cx| {
            let mut view = Viewer::new(store, session, paths, test, w, cx);
            if view.store.import_pending() {
                view.message(i18n::tr("importPending"), w, cx);
            }
            view
        })
    })
    .detach_and_log_err(cx);
}

#[cfg(all(test, feature = "visual"))]
mod visual;
