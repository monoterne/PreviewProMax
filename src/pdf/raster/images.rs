use anyhow::Result;
use mupdf::{
    BlendMode, ColorParams, Colorspace, Device, DisplayList, Function, IRect, Image, Matrix,
    NativeDevice, Path, Pixmap, Rect, Shade, StrokeState, Text,
};
use std::{cell::RefCell, num::NonZeroI32, rc::Rc};

pub(super) enum Band {
    Ink,
    // Preserve the actual alpha of an image-only band over either paper.
    Images,
    // The full page draw includes ink, but photos cover the whole background.
    Opaque,
    Mixed(Pixmap),
}

// A dry replay distinguishes scans and text from mixed bands. Only mixed
// bands need a second surface to isolate the premultiplied image colors.
#[derive(Default)]
struct Images {
    draw: Option<Device>,
    error: Option<mupdf::Error>,
    area: IRect,
    tile_depth: usize,
    ink: bool,
    mask_depth: usize,
    // A clip or translucent group can expose the true color at any edge.
    // After either, use the source images for the rest of the band.
    proxy: Option<Image>,
}

impl Images {
    fn run(self, list: &DisplayList, ctm: &Matrix, bounds: IRect) -> Result<Self> {
        let images = Rc::new(RefCell::new(self));
        let device = Device::from_native(images.clone())?;
        list.run(&device, ctm, bounds.into())?;
        drop(device);
        let mut images = images.take();
        if let Some(error) = images.error.take() {
            return Err(error.into());
        }
        Ok(images)
    }

    // Native callbacks cannot return errors. Report the first one after replay.
    fn paint(&mut self, f: impl FnOnce(&Device) -> Result<(), mupdf::Error>) {
        if let Some(draw) = &self.draw
            && self.error.is_none()
        {
            self.error = f(draw).err();
        }
    }

    // Paint vector marks only when they define the shape of a soft mask.
    fn mark(&mut self, f: impl FnOnce(&Device) -> Result<(), mupdf::Error>) {
        if self.mask_depth > 0 {
            self.paint(f);
        } else {
            self.ink = true;
        }
    }
}

impl NativeDevice for Images {
    fn fill_image(&mut self, image: &Image, matrix: Matrix, alpha: f32, cp: ColorParams) {
        if alpha <= 0. {
            return;
        }
        let Some(draw) = &self.draw else {
            if self.mask_depth == 0 {
                // A tiling pattern repeats outside its source image's bounds.
                let rect = Rect::new(0., 0., 1., 1.).transform(&matrix);
                self.area = if self.tile_depth > 0 {
                    IRect::INF
                } else {
                    self.area.union(rect.into())
                };
            }
            return;
        };
        // An opaque photo only needs to mark its footprint. Keep MuPDF's
        // grid fitting without decoding the photo twice.
        if self.error.is_none() {
            let source = self
                .proxy
                .as_ref()
                .filter(|_| alpha == 1. && image.mask().is_none())
                .unwrap_or(image);
            self.error = draw.fill_image(source, &matrix, alpha, cp).err();
        }
    }

    fn fill_path(
        &mut self,
        path: &Path,
        even_odd: bool,
        matrix: Matrix,
        cs: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.mark(|d| d.fill_path(path, even_odd, &matrix, cs, color, alpha, cp));
    }

    fn stroke_path(
        &mut self,
        path: &Path,
        stroke: &StrokeState,
        matrix: Matrix,
        cs: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.mark(|d| d.stroke_path(path, stroke, &matrix, cs, color, alpha, cp));
    }

    fn fill_text(
        &mut self,
        text: &Text,
        matrix: Matrix,
        cs: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.mark(|d| d.fill_text(text, &matrix, cs, color, alpha, cp));
    }

    fn stroke_text(
        &mut self,
        text: &Text,
        stroke: &StrokeState,
        matrix: Matrix,
        cs: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.mark(|d| d.stroke_text(text, stroke, &matrix, cs, color, alpha, cp));
    }

    fn fill_shade(&mut self, shade: &Shade, matrix: Matrix, alpha: f32, cp: ColorParams) {
        self.mark(|d| d.fill_shade(shade, &matrix, alpha, cp));
    }

    fn fill_image_mask(
        &mut self,
        image: &Image,
        matrix: Matrix,
        cs: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.mark(|d| d.fill_image_mask(image, &matrix, cs, color, alpha, cp));
    }

    fn clip_path(&mut self, path: &Path, even_odd: bool, matrix: Matrix, _: Rect) {
        self.proxy = None;
        self.paint(|d| d.clip_path(path, even_odd, &matrix));
    }

    fn clip_stroke_path(&mut self, path: &Path, stroke: &StrokeState, matrix: Matrix, _: Rect) {
        self.proxy = None;
        self.paint(|d| d.clip_stroke_path(path, stroke, &matrix));
    }

    fn clip_text(&mut self, text: &Text, matrix: Matrix, _: Rect) {
        self.proxy = None;
        self.paint(|d| d.clip_text(text, &matrix));
    }

    fn clip_stroke_text(&mut self, text: &Text, stroke: &StrokeState, matrix: Matrix, _: Rect) {
        self.proxy = None;
        self.paint(|d| d.clip_stroke_text(text, stroke, &matrix));
    }

    fn clip_image_mask(&mut self, image: &Image, matrix: Matrix, _: Rect) {
        self.proxy = None;
        self.paint(|d| d.clip_image_mask(image, &matrix));
    }

    fn begin_mask(
        &mut self,
        area: Rect,
        luminosity: bool,
        cs: &Colorspace,
        color: &[f32],
        cp: ColorParams,
    ) {
        self.proxy = None;
        self.mask_depth += 1;
        self.paint(|d| d.begin_mask(area, luminosity, cs, color, cp));
    }

    fn end_mask(&mut self, transfer: &Function) {
        self.paint(|d| d.end_mask(Some(transfer)));
        self.mask_depth = self.mask_depth.saturating_sub(1);
    }

    fn begin_group(
        &mut self,
        area: Rect,
        cs: &Colorspace,
        isolated: bool,
        knockout: bool,
        mode: BlendMode,
        alpha: f32,
    ) {
        if alpha != 1. {
            self.proxy = None;
        }
        self.paint(|d| d.begin_group(area, cs, isolated, knockout, mode, alpha));
    }

    fn end_group(&mut self) {
        self.paint(|d| d.end_group());
    }

    fn pop_clip(&mut self) {
        self.paint(|d| d.pop_clip());
    }

    fn begin_tile(
        &mut self,
        area: Rect,
        view: Rect,
        x_step: f32,
        y_step: f32,
        ctm: Matrix,
        _: Option<NonZeroI32>,
        _: Option<NonZeroI32>,
    ) -> Option<NonZeroI32> {
        self.tile_depth += 1;
        // Omit cache IDs so the mask never shares tiles with the color draw.
        self.paint(|d| {
            d.begin_tile(area, view, x_step, y_step, &ctm, None, None)
                .map(|_| ())
        });
        None
    }

    fn end_tile(&mut self) {
        self.tile_depth = self.tile_depth.saturating_sub(1);
        self.paint(|d| d.end_tile());
    }
}

pub(super) fn classify(list: &DisplayList, ctm: &Matrix, band: IRect) -> Result<Band> {
    let content = Images::default().run(list, ctm, band)?;
    if !content.ink {
        return Ok(Band::Images);
    }
    let bounds = content.area.intersect(&band);
    if bounds.is_empty() {
        return Ok(Band::Ink);
    }

    let mut pixels = Pixmap::new_with_rect(&Colorspace::device_bgr(), bounds, true)?;
    pixels.clear()?;
    let mut white = Pixmap::new_with_w_h(&Colorspace::device_gray(), 1, 1, false)?;
    white.clear_with(255)?;
    Images {
        draw: Some(Device::from_pixmap(&pixels)?),
        proxy: Some(Image::from_pixmap(&white)?),
        ..Default::default()
    }
    .run(list, ctm, bounds)?;
    if bounds == band
        && pixels
            .samples()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255)
    {
        Ok(Band::Opaque)
    } else {
        Ok(Band::Mixed(pixels))
    }
}
