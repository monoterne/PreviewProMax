//! run on a metal mac with `cargo test --features visual --bin preview-pro-max visual::` using
//! isolated viewer textures without native title bar buttons
#![cfg(target_os = "macos")]

use crate::{
    appearance::Appearance,
    chrome::Theme,
    menus, smoke,
    storage::{Preferences, SavedWindow, Storage},
    viewer::Viewer,
};
use anyhow::{Result, ensure};
use gpui::{AppContext, HeadlessAppContext, WindowHandle, px, size};
use image::RgbaImage;
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

struct Capture {
    app: HeadlessAppContext,
    window: WindowHandle<Viewer>,
    width: u32,
    scale: u32,
    dark: bool,
}

impl Capture {
    fn open(root: &Path, width: u32, scale: u32, dark: bool) -> Result<Self> {
        let store = Storage::isolated(root.join("profile"))?;
        store.save_preferences(Preferences {
            light_pages: false,
            invert_images: false,
        })?;
        let mut app = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(()),
            gpui::platform::current_headless_renderer,
        );
        app.update(menus::setup);
        let window = app.open_window(size(px(width as f32), px(760.)), |w, cx| {
            cx.new(|cx| {
                Viewer::new(
                    store,
                    SavedWindow::default(),
                    vec![root.join("1.pdf")],
                    None,
                    w,
                    cx,
                )
            })
        })?;
        app.simulate_window_scale_factor_change(window.into(), scale as f32);
        if window.update(&mut app, |v, _, _| v.dark)? != dark {
            app.update(Appearance::toggle);
        }
        Ok(Self {
            app,
            window,
            width,
            scale,
            dark,
        })
    }

    fn command(&mut self, command: &'static str) -> Result<()> {
        self.window
            .update(&mut self.app, |v, w, cx| v.command(command, w, cx))
    }

    fn wait(&mut self, ready: impl Fn(&Viewer) -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.run_until_parked();
            self.app
                .update_window(self.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
            if self.window.update(&mut self.app, |v, _, _| ready(v))? {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "Viewer was not ready for capture"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn frame(&mut self, advance_ms: u64) -> Result<RgbaImage> {
        self.app.advance_clock(Duration::from_millis(advance_ms));
        self.app
            .update_window(self.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        self.app.capture_screenshot(self.window.into())
    }

    fn input(&mut self, event: gpui::PlatformInput) -> Result<()> {
        self.app.update_window(self.window.into(), |_, w, cx| {
            w.dispatch_event(event, cx);
        })?;
        self.app.run_until_parked();
        Ok(())
    }

    fn click(&mut self, x: f32, y: f32) -> Result<()> {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
        let position = point(px(x), px(y));
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }))?;
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }))
    }

    fn capture(&mut self, name: &str) -> Result<RgbaImage> {
        self.wait(|v| {
            let tab = v.tab();
            v.modal.is_some()
                || matches!(name, "welcome" | "drop")
                || (tab.info.is_some()
                    && !tab.searching
                    && !tab.wanted.is_empty()
                    && tab.wanted.iter().all(|key| tab.rasters.contains_key(key)))
        })?;
        // a drop or password prompt is captured on entry over the settled welcome screen
        let image = if matches!(name, "drop" | "password") {
            self.app.capture_screenshot(self.window.into())?
        } else {
            self.frame(220)?
        };
        assert_eq!(
            image.dimensions(),
            (self.width * self.scale, 760 * self.scale)
        );
        let theme = if self.dark { "dark" } else { "light" };
        image.save(format!(
            ".tmp/visual/{name}-{}-{theme}-{}x.png",
            self.width, self.scale
        ))?;
        Ok(image)
    }

    fn pixel(&self, image: &RgbaImage, [x, y]: [f32; 2]) -> u32 {
        let [r, g, b, a] = image
            .get_pixel(x as u32 * self.scale, y as u32 * self.scale)
            .0;
        assert_eq!(a, 255);
        u32::from_be_bytes([0, r, g, b])
    }

    fn page_point(&mut self, page: usize, position: [f32; 2]) -> Result<[f32; 2]> {
        self.window.update(&mut self.app, |v, _, _| {
            let t = v.tab();
            let [x, y] = t.layout.page(page, &t.state).at(position);
            [x + v.side, y + v.top]
        })
    }

    fn pages_and_find(&mut self) -> Result<()> {
        let image = self.capture("pages")?;
        let toolbar = if self.width <= 800 { 94. } else { 48. };
        let top = toolbar + 37.;
        // a single tab stays compact even on a wide window and a retina display
        let palette = Theme::new(self.dark);
        assert_eq!(self.pixel(&image, [50., toolbar + 10.]), palette.panel);
        assert_eq!(self.pixel(&image, [225., toolbar + 10.]), palette.viewer);
        assert_eq!(self.pixel(&image, [50., toolbar + 34.]), palette.viewer);
        assert_eq!(
            self.pixel(&image, [4., top + 55.]),
            Theme::new(self.dark).subtle
        );
        // require a central svg stroke because the tinted background alone can pass
        let fill = Theme::new(self.dark).soft;
        let x0 = if self.width <= 960 { 92 } else { 96 };
        assert_eq!(self.pixel(&image, [(x0 + 5) as f32, 24.]), fill);
        let mut strokes = 0;
        for y in 16..32 {
            for x in x0 + 8..x0 + 24 {
                if self.pixel(&image, [x as f32, y as f32]) != fill {
                    strokes += 1;
                }
            }
        }
        ensure!(strokes > 15, "Missing toolbar icon");
        let page = self.page_point(1, [0.65, 0.12])?;
        assert_eq!(
            self.pixel(&image, page),
            if self.dark { 0x232428 } else { 0xffffff }
        );
        self.command("find")?;
        self.window.update(&mut self.app, |v, w, cx| {
            v.search
                .update(cx, |field, cx| field.set("target".into(), w, cx));
        })?;
        self.wait(|v| v.tab().hits.len() == 72)?;
        let find = self.capture("find")?;
        let rect = self
            .window
            .update(&mut self.app, |v, _, _| v.tab().hits[0].rects[0])?;
        let [left, top] = self.page_point(1, [rect[0], rect[1]])?;
        let [right, bottom] = self.page_point(1, [rect[2], rect[3]])?;
        let painted = (top as u32..bottom as u32).any(|y| {
            (left as u32..right as u32).any(|x| {
                let p = [x as f32, y as f32];
                self.pixel(&find, p) != self.pixel(&image, p)
            })
        });
        ensure!(painted, "First search hit was not highlighted");
        Ok(())
    }

    fn panels(&mut self, root: &Path) -> Result<()> {
        self.command("contents")?;
        self.capture("contents")?;
        self.command("pages")?;
        self.window
            .update(&mut self.app, |v, w, cx| v.go(2, Some([0.5, 0.5]), w, cx))?;
        let preserved = self.capture("preserved")?;
        let center = self.page_point(2, [0.5, 0.5])?;
        assert_eq!(self.pixel(&preserved, center), 0xff0000);
        if self.dark {
            self.command("invertImages")?;
            let inverted = self.capture("inverted")?;
            assert_ne!(self.pixel(&inverted, center), 0xff0000);
        }
        self.command("newTab")?;
        self.capture("welcome")?;
        self.app.update_window(self.window.into(), |_, w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::FileDrop(gpui::FileDropEvent::Entered {
                    position: gpui::point(px(300.), px(300.)),
                    paths: gpui::ExternalPaths(vec![root.join("1.pdf")].into()),
                }),
                cx,
            );
        })?;
        let overlay = self.capture("drop")?;
        assert_eq!(
            self.pixel(&overlay, [560., 380.]),
            Theme::new(self.dark).panel
        );
        self.app.update_window(self.window.into(), |_, w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::FileDrop(gpui::FileDropEvent::Exited),
                cx,
            );
        })?;

        use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
        let mut options = PdfWriteOptions::default();
        options
            .set_encryption(Encryption::Aes256)
            .set_owner_password("owner")
            .set_user_password("reader");
        let path = root.join("locked.pdf");
        PdfDocument::from_copied_bytes(smoke::PDF)?
            .write_to_with_options(&mut fs::File::create(&path)?, options)?;
        self.window
            .update(&mut self.app, |v, w, cx| v.open_paths(vec![path], w, cx))?;
        self.wait(|v| v.modal == Some(false))?;
        self.capture("password")?;
        Ok(())
    }
}

#[test]
fn viewer() -> Result<()> {
    fs::create_dir_all(".tmp/visual")?;
    for width in [480, 640, 760, 820, 960, 961, 1320] {
        for scale in [1, 2] {
            for dark in [false, true] {
                let root = tempfile::tempdir()?;
                fs::write(root.path().join("1.pdf"), smoke::PDF)?;
                let mut capture = Capture::open(root.path(), width, scale, dark)?;
                capture.pages_and_find()?;
                if width == 1320 && scale == 1 {
                    capture.panels(root.path())?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn drawing_bar_shows_ink_and_highlight_swatches() -> Result<()> {
    use crate::annotations::{COLORS, highlight_color};
    fs::create_dir_all(".tmp/visual")?;
    for width in [480, 860, 1320] {
        for dark in [false, true] {
            let root = tempfile::tempdir()?;
            fs::write(root.path().join("1.pdf"), smoke::PDF)?;
            let mut capture = Capture::open(root.path(), width, 1, dark)?;
            capture.wait(|v| v.tab().image(1, false).is_some())?;
            let top = capture
                .window
                .update(&mut capture.app, |v, _, _| v.top as u32)?;
            for (name, command) in [("tools", "pencil"), ("markup", "highlighter")] {
                capture.command(command)?;
                let frame = capture.capture(name)?;
                let bottom = capture
                    .window
                    .update(&mut capture.app, |v, _, _| v.top as u32)?;
                let painted = |color| {
                    (top..bottom).any(|y| {
                        (0..width)
                            .filter(|&x| capture.pixel(&frame, [x as f32, y as f32]) == color)
                            .count()
                            >= 10
                    })
                };
                assert!(painted(Theme::new(dark).accent));
                for color in COLORS {
                    assert!(
                        painted(if command == "highlighter" {
                            highlight_color(color)
                        } else {
                            color
                        }),
                        "{name} at {width}: {color:x}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn text_fills_keep_the_ink_crisp_on_both_papers() -> Result<()> {
    use crate::{
        annotations::{COLORS, highlight_color},
        viewer::Selection,
    };
    fs::create_dir_all(".tmp/visual")?;
    for (width, scale, dark) in [(760, 2, false), (1320, 1, true)] {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
        let mut capture = Capture::open(dir.path(), width, scale, dark)?;
        capture.wait(|v| v.tab().text.contains_key(&1))?;
        let select = |capture: &mut Capture, line| {
            capture.window.update(&mut capture.app, |v, _, cx| {
                let text = &v.tab().text[&1];
                let start = text.glyphs.partition_point(|g| g.line < line);
                let end = text.glyphs.partition_point(|g| g.line <= line);
                let rect = text.rects(start..end)[0];
                v.selection = Some(Selection {
                    start: (1, start),
                    end: (1, end - 1),
                });
                cx.notify();
                rect
            })
        };
        let check = |capture: &mut Capture,
                     frame: &RgbaImage,
                     rect: [f32; 4],
                     background: u32,
                     foreground: u32|
         -> Result<()> {
            let [left, top] = capture.page_point(1, [rect[0], rect[1]])?;
            let [right, bottom] = capture.page_point(1, [rect[2], rect[3]])?;
            let mut ink = 0;
            let mut paper = 0;
            let px = |x: f32| (x * scale as f32).round() as u32;
            for y in px(top) + 1..px(bottom) - 1 {
                for x in px(left) + 1..px(right) - 1 {
                    let [r, g, b, _] = frame[(x, y)].0;
                    let color = u32::from_be_bytes([0, r, g, b]);
                    ink += usize::from(color == foreground);
                    paper += usize::from(color == background);
                }
            }
            assert!(
                ink > 5 && paper > 100,
                "dark={dark}, ink={ink}, paper={paper}"
            );
            Ok(())
        };
        let first = select(&mut capture, 0)?;
        let frame = capture.capture("selection")?;
        check(
            &mut capture,
            &frame,
            first,
            if dark { 0x2458a6 } else { 0x9acaff },
            if dark { 0xffffff } else { 0 },
        )?;
        let mut samples = Vec::new();
        for (line, swatch) in [3, 1, 2, 4, 0, 5, 6].into_iter().enumerate() {
            let rect = select(&mut capture, line)?;
            capture.command(crate::controls::SWATCHES[swatch])?;
            samples.push((rect, swatch));
        }
        let frame = capture.capture("highlight")?;
        for (rect, swatch) in samples {
            check(
                &mut capture,
                &frame,
                rect,
                highlight_color(COLORS[swatch]),
                if swatch == 5 { 0xffffff } else { 0 },
            )?;
        }
    }
    Ok(())
}

#[test]
fn scrolling_keeps_the_gap_and_both_page_shadows() -> Result<()> {
    for (scale, dark) in [(1, false), (2, true)] {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
        let mut capture = Capture::open(dir.path(), 1320, scale, dark)?;
        capture.wait(|v| v.tab().image(1, false).is_some())?;
        capture.window.update(&mut capture.app, |v, _, cx| {
            let t = v.tab();
            let bottom = t.layout.page(1, &t.state).at([0., 1.])[1];
            v.scroll(0., bottom - 300.25, cx);
        })?;
        capture.wait(|v| v.tab().image(2, false).is_some())?;
        let image = capture.frame(220)?;
        let [x, y] = capture.page_point(1, [0.5, 1.])?;
        let margin = Theme::new(dark).viewer;
        assert_eq!(capture.pixel(&image, [x, y + 12.]), margin);
        for offset in [2., 22.] {
            let shadow = capture.pixel(&image, [x, y + offset]);
            assert!(shadow > 0 && shadow < margin);
        }
        for offset in [-5., 29.] {
            assert_eq!(
                capture.pixel(&image, [x, y + offset]),
                if dark { 0x232428 } else { 0xffffff }
            );
        }
    }
    Ok(())
}

#[test]
fn tabs_resize_from_their_current_edges_on_open_and_close() -> Result<()> {
    for (width, dark, count) in [(760, false, 4), (1320, true, 7)] {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
        let mut capture = Capture::open(dir.path(), width, 1, dark)?;
        capture.wait(|v| v.tab().image(1, true).is_some())?;
        let animate = capture.app.update(|cx| crate::chrome::motion_enabled(cx));
        // fill the strip beyond the width cap before exercising shrink and grow
        for _ in 1..count {
            capture.command("newTab")?;
        }
        capture.frame(0)?;
        let filled = capture.frame(220)?;
        // scan the top of the first tab, above the title and close button
        let edge = |image: &RgbaImage| {
            let fill = image[(60, 57)];
            (61..width).find(|&x| image[(x, 57)] != fill).unwrap()
        };
        let wide = edge(&filled);
        capture.command("newTab")?;
        let start = edge(&capture.frame(0)?);
        let shrinking = edge(&capture.frame(40)?);
        capture.command("closeTab")?;
        let reversed = edge(&capture.frame(0)?);
        let growing = edge(&capture.frame(40)?);
        assert_eq!(edge(&capture.frame(180)?), wide);

        capture.app.update(|cx| cx.set_reduce_motion(true));
        capture.command("newTab")?;
        let narrow = edge(&capture.frame(0)?);
        assert_eq!(edge(&capture.frame(220)?), narrow);
        assert!(narrow < wide);
        if animate {
            assert_eq!(start, wide);
            assert!(narrow < shrinking && shrinking < wide);
            assert!(reversed.abs_diff(shrinking) <= 1);
            assert!(reversed < growing && growing < wide);
        } else {
            assert_eq!(
                (start, shrinking, reversed, growing),
                (narrow, narrow, wide, wide)
            );
        }
    }
    Ok(())
}

#[test]
fn filling_a_blank_tab_mid_resize_keeps_its_moving_edge() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("1.pdf");
    fs::write(&path, smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 1, true)?;
    capture.wait(|v| v.tab().image(1, true).is_some())?;
    capture.command("newTab")?;
    capture.frame(0)?;
    capture.frame(220)?;
    capture
        .window
        .update(&mut capture.app, |v, w, cx| v.close_tab(0, w, cx))?;
    capture.frame(0)?;
    // scan above the labels for the rightmost solid tab fill beside the fading gap
    let edge = |image: &RgbaImage| {
        let fill = image[(180, 57)];
        (0..180).rev().find(|&x| image[(x, 57)] != fill).unwrap()
    };
    let before = edge(&capture.frame(40)?);
    let blank = capture.window.update(&mut capture.app, |v, w, cx| {
        let id = v.tab().id;
        v.open_paths(vec![path], w, cx);
        id
    })?;
    capture.wait(|v| v.tab().info.is_some())?;
    assert_ne!(
        capture
            .window
            .update(&mut capture.app, |v, _, _| v.tab().id)?,
        blank
    );
    assert_eq!(edge(&capture.frame(0)?), before);
    let settled = edge(&capture.frame(180)?);
    if capture.app.update(|cx| crate::chrome::motion_enabled(cx)) {
        assert!(settled < before);
    }
    Ok(())
}

#[test]
fn closing_the_middle_tab_moves_the_hit_target_with_its_neighbor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 1, true)?;
    capture.wait(|v| v.tab().image(1, true).is_some())?;
    capture.command("newTab")?;
    capture.command("newTab")?;
    let last = capture.window.update(&mut capture.app, |v, w, cx| {
        let last = v.tab().id;
        assert_ne!(last, v.tabs[1].id);
        v.activate(0, w, cx);
        last
    })?;
    capture.frame(0)?;
    capture.frame(220)?;
    capture.click(402., 66.)?; // close the middle tab
    capture.frame(0)?;
    capture.window.update(&mut capture.app, |v, _, _| {
        assert_eq!(v.tabs.len(), 2);
        assert_eq!(v.tabs[1].id, last);
    })?;
    // ignore clicks on the fading background but accept them when the last tab reaches it
    if capture.app.update(|cx| crate::chrome::motion_enabled(cx)) {
        capture.click(360., 66.)?;
        assert_eq!(
            capture
                .window
                .update(&mut capture.app, |v, _, _| v.active)?,
            0
        );
    }
    capture.frame(60)?;
    capture.click(360., 66.)?;
    assert_eq!(
        capture
            .window
            .update(&mut capture.app, |v, _, _| v.tab().id)?,
        last
    );
    Ok(())
}

#[test]
fn switching_tabs_paints_cached_pages_and_animates_the_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let other = dir.path().join("2.pdf");
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    fs::write(&other, smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 2, true)?;
    let ready = |v: &Viewer| {
        let t = v.tab();
        !t.wanted.is_empty() && t.wanted.iter().all(|key| t.rasters.contains_key(key))
    };
    capture.wait(ready)?;
    let first = capture.app.capture_screenshot(capture.window.into())?;
    capture.window.update(&mut capture.app, |v, w, cx| {
        v.open_paths(vec![other], w, cx)
    })?;
    capture.wait(|v| v.active == 1 && ready(v))?;
    capture.window.update(&mut capture.app, |v, w, cx| {
        v.go(2, Some([0.5, 0.5]), w, cx)
    })?;
    capture.wait(|v| !v.tab().holding && ready(v))?;
    let second = capture.frame(220)?;
    let show_tab = |capture: &mut Capture, index| -> Result<RgbaImage> {
        capture.window.update(&mut capture.app, |v, w, cx| {
            v.activate(index, w, cx);
            v.tab().engine.as_ref().unwrap().pause(true);
        })?;
        capture.frame(0)
    };
    let pixels_match = |a: &RgbaImage, b: &RgbaImage| {
        (180..1440).all(|y| (20..2600).all(|x| a.get_pixel(x, y) == b.get_pixel(x, y)))
    };
    assert!(!pixels_match(&first, &second));
    let restored = show_tab(&mut capture, 0)?;
    assert!(pixels_match(&restored, &first));
    let middle = capture.frame(35)?;
    let settled = capture.frame(185)?;
    assert!(pixels_match(&restored, &middle));
    assert!(pixels_match(&restored, &settled));
    let animate = capture.app.update(|cx| crate::chrome::motion_enabled(cx));
    // both the outgoing and incoming tab fills change behind their stationary labels
    for x in [100, 520] {
        let fill = |image: &RgbaImage| image[(x, 132)];
        assert_eq!(fill(&restored) != fill(&middle), animate);
        assert_eq!(fill(&middle) != fill(&settled), animate);
    }
    assert!(pixels_match(&show_tab(&mut capture, 1)?, &second));
    Ok(())
}

#[test]
fn drawing_bar_opens_with_short_motion_and_respects_reduce_motion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 1, true)?;
    capture.wait(|v| {
        let t = v.tab();
        !t.wanted.is_empty() && t.wanted.iter().all(|key| t.rasters.contains_key(key))
    })?;
    let animate = capture.app.update(|cx| crate::chrome::motion_enabled(cx));
    let different_pixels = |a: &RgbaImage, b: &RgbaImage| {
        (86..129)
            .flat_map(|y| (180..1120).map(move |x| (x, y)))
            .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
            .count()
    };
    capture.command("drawingTools")?;
    let first = capture.frame(0)?;
    let settled = capture.frame(150)?;
    assert_eq!(different_pixels(&first, &settled) > 10, animate);
    assert_eq!(different_pixels(&capture.frame(150)?, &settled), 0);

    capture.command("drawingTools")?;
    assert!(different_pixels(&capture.frame(0)?, &settled) > 10);
    capture.app.update(|cx| cx.set_reduce_motion(true));
    capture.command("drawingTools")?;
    let reduced = capture.frame(0)?;
    assert_eq!(different_pixels(&reduced, &capture.frame(150)?), 0);
    assert_eq!(different_pixels(&reduced, &settled), 0);
    Ok(())
}

#[test]
fn sidebar_selection_slides_and_can_reverse_in_place() -> Result<()> {
    for (width, dark) in [(760, false), (1320, true)] {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
        let mut capture = Capture::open(dir.path(), width, 1, dark)?;
        capture.wait(|v| v.tab().image(1, true).is_some())?;
        let animate = capture.app.update(|cx| crate::chrome::motion_enabled(cx));
        let y = if width <= 800 { 152 } else { 106 };
        // sample the top of the pill above all three labels
        let [_, r, g, b] = Theme::new(dark).panel.to_be_bytes();
        let pill = |image: &RgbaImage| {
            (14..200)
                .find(|&x| image[(x, y)].0 == [r, g, b, 255])
                .expect("visible sidebar selection")
        };
        let start = pill(&capture.frame(220)?);
        capture.command("contents")?;
        let first = pill(&capture.frame(0)?);
        let middle = pill(&capture.frame(35)?);
        capture.command("pages")?;
        let reversed = pill(&capture.frame(0)?);
        assert_eq!(pill(&capture.frame(220)?), start);
        capture.app.update(|cx| cx.set_reduce_motion(true));
        capture.command("contents")?;
        let end = pill(&capture.frame(0)?);
        assert!(end > start + 90);
        assert_eq!(end, pill(&capture.frame(220)?));
        if animate {
            assert_eq!(first, start);
            assert!(start < middle && middle < end);
            assert!(reversed.abs_diff(middle) < 3);
        } else {
            assert_eq!((first, middle, reversed), (end, end, start));
        }
    }
    Ok(())
}

#[test]
fn toolbar_button_responds_to_hover_and_click_without_delaying_the_action() -> Result<()> {
    use gpui::{MouseMoveEvent, PlatformInput, point};
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 1, true)?;
    capture.wait(|v| v.tab().image(1, true).is_some())?;
    let animate = capture.app.update(|cx| crate::chrome::motion_enabled(cx));
    let position = point(px(112.), px(24.));
    let changed = |a: &RgbaImage, b: &RgbaImage| {
        (10..38).any(|y| (98..126).any(|x| a.get_pixel(x, y) != b.get_pixel(x, y)))
    };
    let idle = capture.frame(220)?;
    capture.input(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        ..Default::default()
    }))?;
    let first = capture.frame(0)?;
    let hover = capture.frame(160)?;
    assert!(changed(&idle, &hover));
    assert_eq!(changed(&first, &hover), animate);
    capture.click(112., 24.)?;
    let released = capture.frame(0)?;
    assert!(
        capture
            .window
            .update(&mut capture.app, |v, _, _| !v.tab().state.sidebar)?
    );
    let settled = capture.frame(160)?;
    assert_eq!(changed(&released, &settled), animate);
    capture.app.update(|cx| cx.set_reduce_motion(true));
    capture.click(112., 24.)?;
    let reduced = capture.frame(0)?;
    // the tooltip appears after 500 ms of total pointer dwell
    assert!(!changed(&reduced, &capture.frame(150)?));
    Ok(())
}

#[test]
fn page_arrows_dim_at_both_ends() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    for dark in [false, true] {
        let mut capture = Capture::open(dir.path(), 1320, 1, dark)?;
        capture.wait(|v| v.tab().image(1, false).is_some())?;
        let first = capture.app.capture_screenshot(capture.window.into())?;
        capture
            .window
            .update(&mut capture.app, |v, w, cx| v.go(24, None, w, cx))?;
        capture.wait(|v| !v.tab().holding && v.tab().image(24, false).is_some())?;
        let last = capture.app.capture_screenshot(capture.window.into())?;

        let panel_blue = Theme::new(dark).panel as u8;
        let contrast = |image: &RgbaImage, xs: std::ops::Range<u32>| {
            (17..32)
                .flat_map(|y| xs.clone().map(move |x| (x, y)))
                .map(|(x, y)| image.get_pixel(x, y).0[2].abs_diff(panel_blue))
                .max()
                .unwrap()
        };
        for (disabled, enabled, xs) in [(&first, &last, 515..535), (&last, &first, 618..639)] {
            let dim = contrast(disabled, xs.clone());
            let full = contrast(enabled, xs);
            assert!(
                dim > 10 && f32::from(dim) < f32::from(full) * 0.75,
                "{dim} vs {full}, dark={dark}"
            );
        }
    }
    Ok(())
}

#[test]
fn sidebar_jump_keeps_the_last_frame_until_the_destination_is_ready() -> Result<()> {
    for (width, dark) in [(760, false), (1320, true)] {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
        let mut capture = Capture::open(dir.path(), width, 1, dark)?;
        let ready = |v: &Viewer| {
            let t = v.tab();
            !t.wanted.is_empty() && t.wanted.iter().all(|k| t.rasters.contains_key(k))
        };
        capture.wait(ready)?;
        let before = capture.app.capture_screenshot(capture.window.into())?;
        let side = capture.window.update(&mut capture.app, |v, _, _| {
            v.tab().engine.as_ref().unwrap().pause(true);
            v.side as u32
        })?;
        // force two uncached jumps before the worker can return either page
        for page in [18, 24] {
            capture
                .window
                .update(&mut capture.app, |v, w, cx| v.go(page, None, w, cx))?;
            capture
                .app
                .update_window(capture.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
            let pending = capture.app.capture_screenshot(capture.window.into())?;
            assert!(
                (160..700).all(|y| (side + 12..width - 20)
                    .all(|x| pending.get_pixel(x, y) == before.get_pixel(x, y))),
                "changed the document while waiting for page {page}"
            );
        }
        capture.command("toggleSidebar")?;
        capture
            .app
            .update_window(capture.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        let wider = capture.app.capture_screenshot(capture.window.into())?;
        assert!(
            (160..700).all(|y| (12..width - side - 20)
                .all(|x| wider.get_pixel(x, y) == before.get_pixel(side + x, y))),
            "lost the held page when the sidebar closed"
        );
        capture.command("toggleSidebar")?;
        capture.window.update(&mut capture.app, |v, _, _| {
            v.tab().engine.as_ref().unwrap().pause(false);
        })?;
        capture.wait(ready)?;
        let after = capture.app.capture_screenshot(capture.window.into())?;
        assert!((160..700).any(|y| {
            (side + 12..width - 20).any(|x| after.get_pixel(x, y) != before.get_pixel(x, y))
        }));
        capture.window.update(&mut capture.app, |v, _, _| {
            assert_eq!(v.tab().state.page, 24);
            assert!(v.tab().image(24, false).is_some());
            assert!(v.tab().image(18, false).is_none());
            assert!(v.tab().image(1, false).is_none());
        })?;
    }
    Ok(())
}

#[test]
fn theme_switch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 2, false)?;
    let ready = |v: &Viewer| {
        let tab = v.tab();
        tab.state.page == 2
            && !tab.wanted.is_empty()
            && tab.wanted.iter().all(|k| tab.rasters.contains_key(k))
    };
    capture.wait(|v| v.tab().info.is_some())?;
    capture.window.update(&mut capture.app, |v, w, cx| {
        v.go(2, Some([0.5, 0.5]), w, cx)
    })?;
    capture.wait(ready)?;
    let center = capture.page_point(2, [0.5, 0.5])?;
    let paper = capture.page_point(2, [0.7, 0.5])?;
    // locate the fixture's red square inside page two's thumbnail
    let initial = capture.app.capture_screenshot(capture.window.into())?;
    let thumb_y = (180..760)
        .find(|&y| capture.pixel(&initial, [112., y as f32]) == 0xff0000)
        .expect("missing thumbnail image") as f32
        + 5.;
    let mut times = Vec::new();
    for i in 0..20 {
        let start = Instant::now();
        if i < 10 {
            use gpui::WindowAppearance::{Dark, Light};
            let system = if i % 2 == 0 { Dark } else { Light };
            capture.app.update(|cx| Appearance::follow(system, cx));
        } else {
            capture.command("darkMode")?;
        }
        // inspect exactly one draw, without letting the pdf worker catch up
        capture
            .app
            .update_window(capture.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        assert!(
            capture
                .window
                .update(&mut capture.app, |v, _, _| ready(v))?
        );
        let image = capture.app.capture_screenshot(capture.window.into())?;
        times.push(start.elapsed().as_secs_f64() * 1000.);
        let background = if i % 2 == 0 { 0x232428 } else { 0xffffff };
        assert_eq!(capture.pixel(&image, center), 0xff0000);
        assert_eq!(capture.pixel(&image, paper), background);
        assert_eq!(capture.pixel(&image, [112., thumb_y]), 0xff0000);
        assert_eq!(capture.pixel(&image, [145., thumb_y]), background);
        assert_eq!(
            capture.pixel(&image, [4., 144.]),
            Theme::new(i % 2 == 0).subtle
        );
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "20 switches including Metal readback, p50 {:.2} ms, p95 {:.2} ms",
        times[9], times[18]
    );
    Ok(())
}

/// benchmark metal scrolling on synthetic pdfs with an optional dark theme
/// cargo test --release --features visual --bin preview-pro-max visual::scroll -- --ignored
/// --nocapture
#[test]
#[ignore = "manual scrolling and raster retention measurement"]
fn scroll() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("1.pdf");
    if let Some(source) = std::env::var_os("PPM_BENCH_PDF") {
        fs::copy(source, path)?;
    } else {
        fs::write(path, smoke::PDF)?;
    }
    let dark = std::env::var("PPM_BENCH_THEME").as_deref() == Ok("dark");

    // time setup through first gpu readback without fixture generation or png encoding
    let start = Instant::now();
    let mut capture = Capture::open(dir.path(), 1080, 1, dark)?;
    let ready = |view: &Viewer| {
        let tab = view.tab();
        tab.info.is_some()
            && !tab.wanted.is_empty()
            && tab.image(tab.state.page, true).is_some()
            && tab
                .layout
                .visible(&tab.state)
                .all(|n| tab.image(n, false).is_some())
    };
    capture.wait(ready)?;
    let first = capture.app.capture_screenshot(capture.window.into())?;
    let first_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(first.dimensions(), (1080, 760));
    drop(first);

    let mut frames = Vec::new();
    let mut peak_images = 0;
    let mut peak_bytes = 0;
    let mut peak_text = 0;
    loop {
        let start = Instant::now();
        let moved = capture.window.update(&mut capture.app, |v, _, cx| {
            let previous = v.tab().state.top;
            v.scroll(0., v.view[1] * 0.88, cx);
            v.tab().state.top > previous
        })?;
        if !moved {
            break;
        }

        // redraw until page and thumbnail appear and use readback to wait for gpu completion
        capture.wait(ready)?;
        let frame = capture.app.capture_screenshot(capture.window.into())?;
        frames.push(start.elapsed().as_secs_f64() * 1000.);
        assert_eq!(frame.dimensions(), (1080, 760));
        capture.window.update(&mut capture.app, |v, _, _| {
            let tab = v.tab();
            assert!(tab.rasters.keys().all(|key| tab.wanted.contains(key)));
            assert!(tab.text.keys().chain(tab.links.keys()).all(|page| {
                tab.wanted
                    .iter()
                    .any(|key| !key.thumbnail && key.page == *page)
            }));
            let bytes = tab.rasters.values().map(|img| img.bytes()).sum::<usize>();
            peak_images = peak_images.max(tab.rasters.len());
            peak_bytes = peak_bytes.max(bytes);
            peak_text = peak_text.max(tab.text.len());
        })?;
    }
    let count = capture.window.update(&mut capture.app, |v, _, _| {
        let tab = v.tab();
        let count = tab.info.as_ref().unwrap().pages.len();
        assert!(tab.layout.visible(&tab.state).contains(&count));
        if count > 10 {
            assert!(tab.rasters.keys().all(|key| key.page != 1));
            assert!(!tab.text.contains_key(&1));
        }
        count
    })?;
    ensure!(!frames.is_empty(), "Document does not scroll");
    frames.sort_by(f64::total_cmp);
    let p95 = frames[(frames.len() * 95).div_ceil(100) - 1];
    let peak_mib = peak_bytes as f64 / (1024. * 1024.);
    eprintln!(
        "{count} pages, dark={dark}, first {first_ms:.2} ms, {} steps, p50 {:.2} ms, p95 {p95:.2} ms, peak {peak_images} rasters ({peak_mib:.2} MiB) and {peak_text} text pages",
        frames.len(),
        frames[frames.len() / 2]
    );
    Ok(())
}

#[test]
fn truncated_tab_tooltip() -> Result<()> {
    fs::create_dir_all(".tmp/visual")?;
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(root.path(), 760, 1, true)?;
    capture.wait(|v| v.tab().info.is_some())?;
    let mut files = Vec::new();
    for year in 2025..=2028 {
        let path = root
            .path()
            .join(format!("Annual financial report {year}.pdf"));
        fs::write(&path, smoke::PDF)?;
        files.push(path);
    }
    capture
        .window
        .update(&mut capture.app, |v, w, cx| v.open_paths(files, w, cx))?;
    capture.wait(|v| v.tabs.len() == 5)?;
    let before = capture.capture("tabs")?;
    capture
        .app
        .update_window(capture.window.into(), |_, w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: gpui::point(px(192.), px(114.)),
                    ..Default::default()
                }),
                cx,
            );
        })?;
    capture.app.run_until_parked();
    capture.app.advance_clock(Duration::from_secs(1));
    let after = capture.capture("tab-title")?;
    // reserve room for the tab, filename and shortcuts
    let changed = (118..151)
        .flat_map(|y| (360..620).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .count();
    ensure!(changed > 2500, "No full tab title appeared after hovering");
    Ok(())
}
