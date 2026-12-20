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
    /// Main pages use straight alpha for ink over the viewer's paper color.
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

// Replay clips on the mask's draw device. A solid image uses MuPDF's image
// grid fitting and lets us measure coverage without decoding the photo again.
struct ImageMask {
    draw: Device,
    pixels: Pixmap,
    white: Image,
}

impl ImageMask {
    fn new(width: u32, height: u32) -> Result<Self> {
        let gray = Colorspace::device_gray();
        let mut pixels = Pixmap::new_with_w_h(&gray, width as i32, height as i32, false)?;
        pixels.clear_with(0)?;
        let draw = Device::from_pixmap(&pixels)?;
        let mut white = Pixmap::new_with_w_h(&gray, 1, 1, false)?;
        white.clear_with(255)?;
        Ok(Self {
            draw,
            pixels,
            white: Image::from_pixmap(&white)?,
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
            self.paint(|m| m.draw.fill_image(&m.white, &matrix, alpha, cp));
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

fn paper_ink(light: &mut [u8], dark: &mut [u8], mask: Option<&[u8]>, thumbnail: bool) {
    let light = light.as_chunks_mut::<4>().0;
    for (index, pixel) in dark.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let image_coverage = mask.map_or(0, |mask| mask[index]);
        if image_coverage == 255 {
            continue;
        }
        if image_coverage != 0 {
            *pixel = blend_image_edge(*pixel, image_coverage, thumbnail);
            continue;
        }
        // Separate neutral ink from white paper, including antialiased edges.
        // GPUI can then put any solid fill behind the same glyphs without a
        // new page render or a third texture.
        if !thumbnail && pixel[0] == pixel[1] && pixel[1] == pixel[2] {
            let ink = 255 - pixel[0];
            light[index] = [0, 0, 0, ink];
            *pixel = [255, 255, 255, (f32::from(ink) * 1.15).round() as u8];
            continue;
        }
        if *pixel == [255; 4] {
            *pixel = [40, 36, 35, 255];
            continue;
        }
        // Remove the shared white component from colored edges too. Otherwise
        // the original paper leaves a white outline around colored lettering.
        let [b, g, r, _] = *pixel;
        if !thumbnail {
            let paper = b.min(g).min(r);
            let alpha = 255 - paper;
            let ink = |c: u8| (u16::from(c - paper) * 255 / u16::from(alpha)) as u8;
            light[index] = [ink(b), ink(g), ink(r), alpha];
        }

        // Invert, hue-rotate, brighten, then screen over #232428. Factor out
        // the largest channel's coverage to retain the same color on dark paper.
        let coverage = inverted_ink([b, g, r].map(|v| 255 - v), 255);
        let alpha = if thumbnail {
            255.
        } else {
            coverage[0].max(coverage[1]).max(coverage[2]).ceil().max(1.)
        };
        let channel = |v: f32, bg: f32| (bg + v * ((255. - bg) / alpha)).round() as u8;
        *pixel = [
            channel(coverage[0], 40.),
            channel(coverage[1], 36.),
            channel(coverage[2], 35.),
            alpha as u8,
        ];
    }
}

fn inverted_ink(ink: [u8; 3], limit: u8) -> [f32; 3] {
    let [b, g, r] = ink.map(f32::from);
    let sum = 0.426 * r + 1.43 * g + 0.144 * b;
    [b, g, r].map(|v| ((sum - v) * 1.15).clamp(0., f32::from(limit)))
}

fn blend_image_edge([b, g, r, _]: [u8; 4], coverage: u8, thumbnail: bool) -> [u8; 4] {
    // The light render includes white paper in each partially covered pixel.
    // Subtract that white to recover premultiplied image color. Any additional
    // darkness is treated as page ink, e.g. a line under a transparent stamp.
    let uncovered = 255 - coverage;
    let color = [b, g, r];
    let image = color.map(|v| f32::from(v.saturating_sub(uncovered)));
    let ink = inverted_ink(color.map(|v| uncovered.saturating_sub(v)), uncovered);
    let coverage = f32::from(coverage);
    let alpha = if thumbnail {
        255.
    } else {
        coverage + ink[0].max(ink[1]).max(ink[2]).ceil()
    };
    let channel = |i: usize, paper: f32| {
        let premultiplied =
            image[i] + (ink[i] * (255. - paper) + (alpha - coverage) * paper) / 255.;
        (premultiplied * (255. / alpha)).round() as u8
    };
    [
        channel(0, 40.),
        channel(1, 36.),
        channel(2, 35.),
        alpha as u8,
    ]
}

#[test]
fn paper_separates_from_black_and_colored_edges_without_changing_photos() {
    // BGRA pixels for half-covered black and red, solid red, and a photo.
    let original = [
        127, 127, 127, 255, 127, 127, 255, 255, 0, 0, 255, 255, 150, 150, 150, 255,
    ];
    let mut light = original;
    let mut dark = original;
    let mask = Some(&[0, 0, 0, 255][..]);
    paper_ink(&mut light, &mut dark, mask, false);
    assert_eq!(light[..8], [0, 0, 0, 128, 0, 0, 255, 128]);
    assert_eq!(light[8..], original[8..]);
    assert_eq!(dark[12..], original[12..]);

    // Compositing the transparent page over ordinary dark paper should still
    // match the thumbnail, which has its paper baked in.
    let mut thumbnail = original;
    let mut opaque = original;
    paper_ink(&mut opaque, &mut thumbnail, mask, true);
    assert_eq!(opaque, original);
    for (ink, expected) in dark
        .as_chunks::<4>()
        .0
        .iter()
        .zip(thumbnail.as_chunks::<4>().0)
    {
        let alpha = f32::from(ink[3]) / 255.;
        for (i, paper) in [40., 36., 35.].into_iter().enumerate() {
            let displayed = f32::from(ink[i]) * alpha + paper * (1. - alpha);
            assert!((displayed - f32::from(expected[i])).abs() < 1.);
        }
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
        .is_some_and(|mask| mask.samples().iter().all(|&coverage| coverage == 255));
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
            paper_ink(
                &mut light[start * 4..],
                band.samples_mut(),
                mask.as_ref().map(|mask| &mask.samples()[start..]),
                key.thumbnail,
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
