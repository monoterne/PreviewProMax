use super::{Link, PageText, document};
use anyhow::{Result, ensure};
use mupdf::{
    ColorParams, Colorspace, Device, DisplayList, Image, Matrix, NativeDevice, Path, Pixmap, Rect,
    StrokeState, Text, pdf::PdfDocument,
};
use std::{cell::RefCell, num::NonZeroI32, rc::Rc};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RenderKey {
    pub page: usize,
    /// Desired width after rotation, in physical pixels.
    pub width: u32,
    pub rotation: u16,
    pub invert_images: bool,
    pub thumbnail: bool,
}

#[derive(Debug)]
pub struct Raster {
    pub key: RenderKey,
    pub width: u32,
    pub height: u32,
    /// Two presentations of the same MuPDF draw, with identical glyph geometry.
    pub light: Vec<u8>,
    /// Full-page scans with preserved image colors reuse the original.
    pub dark: Option<Vec<u8>>,
    pub text: Option<PageText>,
    pub links: Vec<Link>,
}

fn transform(bounds: Rect, key: RenderKey) -> Result<(Matrix, u32, u32)> {
    // Match the web viewer's 8 MP ceiling. Cap either dimension separately
    // for very tall plots and GPU texture limits. Apply caps before rounding.
    ensure!(
        key.rotation.is_multiple_of(90) && key.width > 0,
        "Invalid page request"
    );
    let mut ctm = Matrix::new_rotate(key.rotation.into());
    let rotated = bounds.transform(&ctm);
    let w = f64::from(rotated.width());
    let h = f64::from(rotated.height());
    ensure!(
        w > 0. && w.is_finite() && h > 0. && h.is_finite(),
        "Invalid page"
    );
    let scale = (f64::from(key.width) / w)
        .min(8192. / w.max(h))
        .min((8_000_000. / (w * h)).sqrt());
    let width = ((w * scale).round() as u32).max(1);
    let height = ((h * scale).round() as u32).clamp(1, 8_000_000 / width);
    ctm.concat(Matrix::new_translate(-rotated.x0, -rotated.y0))
        .concat(Matrix::new_scale(
            width as f32 / rotated.width(),
            height as f32 / rotated.height(),
        ));
    Ok((ctm, width, height))
}

// Replay clips on the mask's own draw device. Replace each photo with its
// transformed unit square so MuPDF clips it without decoding it a second time.
struct ImageMask {
    draw: Device,
    pixels: Pixmap,
    gray: Colorspace,
    square: Path,
}

impl ImageMask {
    fn new(width: u32, height: u32) -> Result<Self> {
        let gray = Colorspace::device_gray();
        let mut pixels = Pixmap::new_with_w_h(&gray, width as i32, height as i32, false)?;
        pixels.clear_with(0)?;
        let draw = Device::from_pixmap(&pixels)?;
        let mut square = Path::new()?;
        square.rect(0., 0., 1., 1.)?;
        Ok(Self {
            draw,
            pixels,
            gray,
            square,
        })
    }
}

struct Images {
    width: u32,
    height: u32,
    mask: Option<Result<ImageMask>>,
    painted: bool,
}

impl Images {
    // Text-only pages normally need no mask. The callbacks can't return an
    // error, so keep the first draw failure for the caller of list.run().
    fn paint(&mut self, f: impl FnOnce(&ImageMask) -> Result<(), mupdf::Error>) {
        let state = self
            .mask
            .get_or_insert_with(|| ImageMask::new(self.width, self.height));
        if let Ok(mask) = state
            && let Err(error) = f(mask)
        {
            *state = Err(error.into());
        }
    }
}

impl NativeDevice for Images {
    fn fill_image(&mut self, _: &Image, matrix: Matrix, alpha: f32, cp: ColorParams) {
        if alpha > 0. {
            self.painted = true;
            self.paint(|m| {
                m.draw
                    .fill_path(&m.square, false, &matrix, &m.gray, &[1.], 1., cp)
            });
        }
    }

    fn clip_path(&mut self, path: &Path, even_odd: bool, matrix: Matrix, _: Rect) {
        self.paint(|m| m.draw.clip_path(path, even_odd, &matrix));
    }

    fn clip_stroke_path(&mut self, path: &Path, stroke: &StrokeState, matrix: Matrix, _: Rect) {
        self.paint(|m| m.draw.clip_stroke_path(path, stroke, &matrix));
    }

    fn clip_text(&mut self, text: &Text, matrix: Matrix, _: Rect) {
        self.paint(|m| m.draw.clip_text(text, &matrix));
    }

    fn clip_stroke_text(&mut self, text: &Text, stroke: &StrokeState, matrix: Matrix, _: Rect) {
        self.paint(|m| m.draw.clip_stroke_text(text, stroke, &matrix));
    }

    fn clip_image_mask(&mut self, image: &Image, matrix: Matrix, _: Rect) {
        self.paint(|m| m.draw.clip_image_mask(image, &matrix));
    }

    fn begin_mask(&mut self, area: Rect, _: bool, _: &Colorspace, _: &[f32], _: ColorParams) {
        // A soft mask also consumes a pop_clip. Limit it to its bounds here.
        self.paint(|m| {
            let mut path = Path::new()?;
            path.rect(area.x0, area.y0, area.x1, area.y1)?;
            m.draw.clip_path(&path, false, &Matrix::IDENTITY)
        });
    }

    fn pop_clip(&mut self) {
        self.paint(|m| m.draw.pop_clip());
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
        // Omit cache IDs so the mask never shares tiles with the color draw.
        self.paint(|m| {
            m.draw
                .begin_tile(area, view, x_step, y_step, &ctm, None, None)
                .map(|_| ())
        });
        None
    }

    fn end_tile(&mut self) {
        self.paint(|m| m.draw.end_tile());
    }
}

fn image_mask(list: &DisplayList, ctm: &Matrix, width: u32, height: u32) -> Result<Option<Pixmap>> {
    let images = Rc::new(RefCell::new(Images {
        width,
        height,
        mask: None,
        painted: false,
    }));
    let device = Device::from_native(images.clone())?;
    list.run(&device, ctm, Rect::new(0., 0., width as f32, height as f32))?;
    drop(device);
    let mut images = images.borrow_mut();
    let mask = images.mask.take().transpose()?;
    Ok(mask.filter(|_| images.painted).map(|m| m.pixels))
}

fn darken(pixels: &mut [u8], mask: Option<&[u8]>) {
    // Invert, hue-rotate 180 degrees, brighten, then screen over #232428.
    // The hue matrix has the same weighted sum minus each input channel.
    fn channel(value: f32, background: f32) -> u8 {
        (background + (value * 1.15).clamp(0., 255.) * ((255. - background) / 255.)).round() as u8
    }
    for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if mask.is_some_and(|mask| mask[index] != 0) {
            continue;
        }
        if *pixel == [255; 4] {
            *pixel = [40, 36, 35, 255];
            continue;
        }
        let [b, g, r] = [pixel[0], pixel[1], pixel[2]].map(|v| f32::from(255 - v));
        let sum = 0.426 * r + 1.43 * g + 0.144 * b;
        pixel[0] = channel(sum - b, 40.);
        pixel[1] = channel(sum - g, 36.);
        pixel[2] = channel(sum - r, 35.);
    }
}

pub(super) fn render(
    document: &PdfDocument,
    pages: &[[f32; 2]],
    key: RenderKey,
    legacy: bool,
    wanted: impl Fn() -> bool,
) -> Result<Option<Raster>> {
    ensure!((1..=pages.len()).contains(&key.page), "Invalid page number");
    let page = document.load_page((key.page - 1) as i32)?;
    let bounds = page.bounds()?;
    let (ctm, width, height) = transform(bounds, key)?;
    let list = page.to_display_list(true)?;
    if !wanted() {
        return Ok(None);
    }
    let mask = if key.invert_images {
        None
    } else {
        image_mask(&list, &ctm, width, height)?
    };

    // The worker exclusively owns MuPDF. Replay in bands for bounded scratch
    // memory and cancellation points without sharing a raw fz_cookie pointer.
    let colorspace = Colorspace::device_bgr();
    let bytes = (width * height * 4) as usize;
    let mut light = Vec::with_capacity(bytes);
    let preserved_scan = mask
        .as_ref()
        .is_some_and(|mask| !mask.samples().contains(&0));
    let mut dark = (!preserved_scan).then(|| Vec::with_capacity(bytes));
    let rows = (1_048_576 / width).min(height);
    for y in (0..height).step_by(rows as usize) {
        if !wanted() {
            return Ok(None);
        }
        let count = rows.min(height - y);
        let mut band = Pixmap::new(&colorspace, 0, y as i32, width as i32, count as i32, true)?;
        band.clear_with(255)?;
        let draw = Device::from_pixmap(&band)?;
        list.run(&draw, &ctm, band.rect().into())?;
        drop(draw);
        light.extend_from_slice(band.samples());
        if let Some(dark) = &mut dark {
            let start = (y * width) as usize;
            darken(
                band.samples_mut(),
                mask.as_ref().map(|mask| &mask.samples()[start..]),
            );
            dark.extend_from_slice(band.samples());
        }
    }
    if !wanted() {
        return Ok(None);
    }
    let (text, links) = if key.thumbnail {
        (None, Vec::new())
    } else {
        let text = PageText::read(&page, legacy).ok();
        let links = document::links(&page, bounds, pages).unwrap_or_default();
        (text, links)
    };
    Ok(Some(Raster {
        key,
        width,
        height,
        light,
        dark,
        text,
        links,
    }))
}
