use crate::pdf::{Engine, Event, RenderKey};
use anyhow::{Result, bail, ensure};

pub const PDF: &[u8] = include_bytes!("../tests/fixtures/native/viewer.pdf");

pub fn engine() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("viewer.pdf");
    std::fs::write(&path, PDF)?;
    let (engine, rx) = Engine::open(path);
    let (mut rendered, mut found) = (false, false);
    while !rendered || !found {
        match rx.recv_blocking()? {
            Event::Opened(info) => {
                ensure!(info.pages.len() == 24);
                engine.request(vec![RenderKey {
                    page: 1,
                    width: 612,
                    rotation: 0,
                    invert_images: false,
                    thumbnail: false,
                }]);
                engine.find(1, "target".into());
            }
            Event::Rendered(r) => {
                ensure!(r.width == 612 && r.height == 792 && r.text.is_some());
                rendered = true;
            }
            Event::Found(1, hits) => {
                ensure!(hits.len() == 72);
                found = true;
            }
            other => bail!("unexpected engine response {other:?}"),
        }
    }
    println!("24 pages, 72 hits, rendered 612x792");
    Ok(())
}

use crate::{
    annotations::Shape,
    viewer::{Tool, Viewer},
};
use gpui::{App, Context, Window};

// keep ui tests laying out the window while display sleep suspends presentation
#[cfg(target_os = "macos")]
pub fn drive_hidden_window(w: &Window, cx: &App) {
    w.spawn(cx, async |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            if cx
                .update(|w, cx| {
                    if !w.is_visible() {
                        w.draw(cx).clear(cx);
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

impl Viewer {
    pub fn test_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.test.is_none() {
            return;
        }
        let tab = self.tab();
        let ready = match self.test_step {
            0 => tab.image(1, false).is_some() && tab.image(1, true).is_some(),
            1 => tab.image(24, false).is_some() && tab.hits.len() == 72,
            2 => {
                tab.image(1, false).is_some()
                    && tab.state.selected == Some(0)
                    && tab.tools.active == Some(Tool::Draw(Shape::Pencil))
            }
            3 => tab.tools.active == Some(Tool::Highlight),
            _ => false,
        };
        if !ready {
            return;
        }
        #[cfg(windows)]
        if crate::chrome::winui::requested() && !self.has_native_toolbar() {
            // wait for asynchronous winui attachment and exercise the child window before
            // continuing
            return;
        }
        if self.test_step == 1 {
            assert!(self.search.read(cx).focus_handle.is_focused(w));
        }
        #[cfg(target_os = "macos")]
        if cfg!(feature = "gpui-toolbar") {
            assert!(!self.has_native_toolbar());
            assert!(crate::frame::native(w).unwrap().toolbar().is_none());
        } else {
            let bar = crate::frame::native(w)
                .and_then(|window| window.toolbar())
                .expect("missing AppKit toolbar");
            assert!(bar.isVisible());
            let item = |name: &str| {
                bar.items()
                    .into_iter()
                    .find(|i| i.itemIdentifier().to_string() == name)
                    .unwrap_or_else(|| panic!("missing toolbar item {name}"))
            };
            assert_eq!(
                item("pageNumber").title().to_string(),
                format!("{} / 24", tab.state.page)
            );
            assert_eq!(
                item("fitWidth").title().to_string(),
                format!("{:.0}%", tab.state.zoom * 100.)
            );
            for button in bar.items() {
                let id = button.itemIdentifier().to_string();
                assert!(!matches!(id.as_str(), "newTab" | "newWindow"));
            }
            for (name, enabled) in [
                ("darkMode", true),
                ("lightPages", self.dark),
                ("invertImages", self.dark_paper),
            ] {
                let button = item(name);
                assert!(!button.isHidden(), "{name}");
                assert!(button.image().is_some(), "{name}");
                assert_eq!(button.label().to_string(), crate::i18n::tr(name));
                assert_eq!(button.isEnabled(), enabled, "{name}");
            }
            for name in ["previousPage", "nextPage", "zoomIn", "zoomOut"] {
                assert_eq!(
                    item(name).isEnabled(),
                    self.command_available(name),
                    "{name}"
                );
            }
        }
        self.test_step += 1;
        println!(
            "UI check {} passed on page {}",
            self.test_step,
            self.tab().state.page
        );
        let step = self.test_step;
        let weak = cx.weak_entity();
        let advance = move |w: &mut Window, cx: &mut App| {
            // dispatch through window focus to catch focus stranded on hidden or removed
            // controls
            let find = if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            };
            let keys: &[&str] = match step {
                1 => &["end", find],
                2 => &["escape", "d", "shift-r", "p"],
                3 => &["m"],
                4 => &["x"],
                _ => &[],
            };
            let dark = cx.global::<crate::appearance::Appearance>().dark;
            for key in keys {
                w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            }
            let _ = weak.update(cx, |v, cx| match step {
                1 => {
                    v.search.update(cx, |i, cx| i.set("target".into(), w, cx));
                }
                2 => {
                    assert_ne!(cx.global::<crate::appearance::Appearance>().dark, dark);
                    assert_eq!(v.tab().state.rotation, 90);
                    v.move_hit(1, w, cx);
                }
                4 => {
                    assert!(v.tab().tools.active.is_none());
                    let marker = v.test.as_ref().unwrap();
                    if let Err(e) = std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(marker)
                        .and_then(|mut f| std::io::Write::write_all(&mut f, b"ok\n"))
                    {
                        eprintln!("{e}");
                    }
                    cx.quit();
                }
                _ => {}
            });
        };
        if w.is_visible() {
            w.on_next_frame(advance);
        } else {
            println!("Window occluded, checked offscreen layout");
            w.defer(cx, advance);
        }
        cx.notify();
    }
}
