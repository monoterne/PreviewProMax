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
                    dark: true,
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

use crate::viewer::Viewer;
use gpui::{App, Context, Window};

// A sleeping display suspends GPUI's display link. Only in --ui-test,
// keep laying out the real window while macOS withholds presentation.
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
            2 => tab.image(1, false).is_some() && tab.state.selected == Some(0),
            _ => false,
        };
        if !ready {
            return;
        }
        self.test_step += 1;
        println!(
            "UI check {} passed on page {}",
            self.test_step,
            self.tab().state.page
        );
        let weak = cx.weak_entity();
        let advance = move |w: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |v, cx| match v.test_step {
                1 => {
                    v.go(24, None, w, cx);
                    v.command("find", w, cx);
                    v.search.update(cx, |i, cx| i.set("target".into(), w, cx));
                }
                2 => {
                    v.command("darkMode", w, cx);
                    v.command("rotatePages", w, cx);
                    v.move_hit(1, w, cx);
                }
                3 => {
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
