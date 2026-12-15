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
                || name == "welcome"
                || (tab.info.is_some()
                    && !tab.searching
                    && !tab.wanted.is_empty()
                    && tab.wanted.iter().all(|key| tab.rasters.contains_key(key)))
        })?;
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
        let top = if self.width <= 800 { 129. } else { 89. };
        assert_eq!(
            self.pixel(&image, [4., top + 55.]),
            Theme::new(self.dark).subtle
        );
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
        assert_ne!(image, find);
        Ok(())
    }

    fn panels(&mut self, root: &Path) -> Result<()> {
        self.command("pages")?;
        self.command("drawingTools")?;
        self.capture("tools")?;
        self.command("highlighter")?;
        self.capture("markup")?;
        self.command("highlighter")?;
        self.command("contents")?;
        self.capture("contents")?;
        self.command("pages")?;
        self.window
            .update(&mut self.app, |v, w, cx| v.go(2, Some([0.5, 0.5]), w, cx))?;
        let preserved = self.capture("preserved")?;
        let center = self.page_point(2, [0.5, 0.5])?;
        assert_eq!(self.pixel(&preserved, center), 0xff0000);
        self.command("invertImages")?;
        let inverted = self.capture("inverted")?;
        assert_ne!(self.pixel(&inverted, center), 0xff0000);
        self.command("newTab")?;
        self.capture("welcome")?;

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
    for width in [760, 960, 1320] {
        for scale in [1, 2] {
            for dark in [false, true] {
                let root = tempfile::tempdir()?;
                fs::write(root.path().join("1.pdf"), smoke::PDF)?;
                let mut capture = Capture::open(root.path(), width, scale, dark)?;
                capture.pages_and_find()?;
                if width == 1320 && dark && scale == 1 {
                    capture.panels(root.path())?;
                }
            }
        }
    }
    Ok(())
}
