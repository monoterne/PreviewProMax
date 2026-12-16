//! Run on a Metal-capable Mac with `cargo test --features visual --bin preview-pro-max visual::`.
//! GPUI renders the actual viewer into textures. No user windows, profile, or
//! documents participate. Native title bar buttons are drawn by macOS separately.
#![cfg(target_os = "macos")]

use crate::{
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
            dark: Some(dark),
            light_pages: false,
            invert_images: false,
        })?;
        let mut app = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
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
        if matches!(name, "tools" | "swatches" | "markup" | "tab-title") {
            // Settle these overlays without advancing the clock for other captures.
            self.app.advance_clock(Duration::from_millis(150));
            self.app
                .update_window(self.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        }
        let image = self.app.capture_screenshot(self.window.into())?;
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
        let top = if self.width <= 800 { 135. } else { 89. };
        assert_eq!(
            self.pixel(&image, [4., top + 55.]),
            Theme::new(self.dark).subtle
        );
        // The middle of the active sidebar button must contain an SVG
        // stroke. A tinted circular background alone used to pass this test.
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
        self.command("pages")?;
        self.command("drawingTools")?;
        self.capture("tools")?;
        self.command("red")?;
        let selected = self.capture("swatches")?;
        // The palette ends directly below the drawing button, even when
        // the localized Open label changes the toolbar width.
        let red = crate::annotations::COLORS[0];
        let right = (0..self.width)
            .rev()
            .find(|&x| self.pixel(&selected, [x as f32, 24.]) == red)
            .expect("toolbar color preview") as f32
            + 38.;
        for offset in [218., 171., 124., 77.] {
            assert_eq!(self.pixel(&selected, [right - offset, 85.]), red);
        }
        assert_ne!(self.pixel(&selected, [right - 30., 85.]), red);
        self.command("highlighter")?;
        self.capture("markup")?;
        self.command("drawingTools")?;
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
fn palette_opens_with_short_motion_and_respects_reduce_motion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("1.pdf"), smoke::PDF)?;
    let mut capture = Capture::open(dir.path(), 1320, 1, true)?;
    capture.wait(|v| {
        let t = v.tab();
        !t.wanted.is_empty() && t.wanted.iter().all(|key| t.rasters.contains_key(key))
    })?;
    let animate = capture.app.update(|cx| crate::chrome::overlay_motion(cx));
    let frame = |capture: &mut Capture, advance| {
        capture.app.advance_clock(Duration::from_millis(advance));
        capture
            .app
            .update_window(capture.window.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        capture.app.capture_screenshot(capture.window.into())
    };
    let different_pixels = |a: &RgbaImage, b: &RgbaImage| {
        (44..370)
            .flat_map(|y| (780..1060).map(move |x| (x, y)))
            .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
            .count()
    };
    capture.command("drawingTools")?;
    let first = frame(&mut capture, 0)?;
    let settled = frame(&mut capture, 150)?;
    assert_eq!(different_pixels(&first, &settled) > 10, animate);
    assert_eq!(different_pixels(&frame(&mut capture, 150)?, &settled), 0);

    capture.command("drawingTools")?;
    assert!(different_pixels(&frame(&mut capture, 0)?, &settled) > 10);
    capture.app.update(|cx| cx.set_reduce_motion(true));
    capture.command("drawingTools")?;
    let reduced = frame(&mut capture, 0)?;
    assert_eq!(different_pixels(&reduced, &frame(&mut capture, 150)?), 0);
    assert_eq!(different_pixels(&reduced, &settled), 0);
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
        // Force two uncached jumps before the worker can return either page.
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
    // Locate the fixture's red square inside page two's thumbnail.
    let initial = capture.app.capture_screenshot(capture.window.into())?;
    let thumb_y = (180..760)
        .find(|&y| capture.pixel(&initial, [112., y as f32]) == 0xff0000)
        .expect("missing thumbnail image") as f32
        + 5.;
    let mut times = Vec::new();
    for i in 0..20 {
        let start = Instant::now();
        capture.command("darkMode")?;
        // Inspect exactly one draw, without letting the PDF worker catch up.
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

/// Synchronous, simulated scrolling on the real scene and Metal renderer.
/// Set PPM_BENCH_PDF to a synthetic document, optionally PPM_BENCH_THEME=dark.
/// cargo test --release --features visual --bin preview-pro-max visual::scroll -- --ignored --nocapture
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

    // Include isolated profile, window and renderer setup, document open and
    // the first GPU readback. Exclude fixture generation and PNG encoding.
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

        // Rebuild the scene until the page and its current thumbnail are
        // present. Readback synchronizes GPU completion, unlike draw() alone.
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
    // Beyond the tab itself, require enough width for both the filename and shortcuts.
    let changed = (118..151)
        .flat_map(|y| (360..620).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .count();
    ensure!(changed > 2500, "No full tab title appeared after hovering");
    Ok(())
}
