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
use gpui::{Context, Window};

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
        let weak = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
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
        });
        cx.notify();
    }
}
