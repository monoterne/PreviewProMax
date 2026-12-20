mod images;

use super::{Link, PageText, document};
use anyhow::{Result, ensure};
use images::Band;
use mupdf::{Colorspace, Device, IRect, Matrix, Pixmap, Rect, pdf::PdfDocument};
use std::ops::Range;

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
    /// Image-only pages can use the same straight-alpha pixels over either paper.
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

type Pixel = [u8; 4];
const DARK_PAPER: Pixel = [40, 36, 35, 255];
const CLEAR_INK: Pixel = [255, 255, 255, 0];

// Most text pages are blank paper. Handle 64 bytes of white at a time
// outside image bounds, where white cannot be part of a photo.
fn paper_ink(light: &mut [Pixel], dark: &mut [Pixel], thumbnail: bool) {
    let (light, remaining_light) = light.as_chunks_mut::<16>();
    let (dark, remaining_dark) = dark.as_chunks_mut::<16>();
    for (paper, pixels) in light.iter_mut().zip(dark) {
        if pixels.as_flattened() == [255; 64] {
            if thumbnail {
                pixels.copy_from_slice(&[DARK_PAPER; 16]);
            } else {
                paper.as_flattened_mut().fill(0);
                pixels.copy_from_slice(&[CLEAR_INK; 16]);
            }
        } else {
            convert_pixels(paper, pixels, None, thumbnail);
        }
    }
    convert_pixels(remaining_light, remaining_dark, None, thumbnail);
}

fn convert_pixels(
    light: &mut [Pixel],
    dark: &mut [Pixel],
    images: Option<&[Pixel]>,
    thumbnail: bool,
) {
    let mut previous = None;
    for (index, pixel) in dark.iter_mut().enumerate() {
        let image = images.map_or([0; 4], |layer| layer[index]);
        if image[3] == 255 {
            continue;
        }
        // Flat fills and repeated image samples often span a whole run.
        let source = (*pixel, image);
        if let Some((key, light_pixel, dark_pixel)) = previous
            && source == key
        {
            light[index] = light_pixel;
            *pixel = dark_pixel;
            continue;
        }
        if image[3] != 0 {
            *pixel = blend_image_edge(*pixel, image, thumbnail);
        } else {
            page_ink(&mut light[index], pixel, thumbnail);
        }
        previous = Some((source, light[index], *pixel));
    }
}

fn page_ink(light: &mut Pixel, pixel: &mut Pixel, thumbnail: bool) {
    if *pixel == [255; 4] {
        if thumbnail {
            *pixel = DARK_PAPER;
        } else {
            *light = [0; 4];
            *pixel = CLEAR_INK;
        }
        return;
    }
    // Separate neutral ink from white paper, including antialiased edges.
    // GPUI can then put any solid fill behind the same glyphs without a
    // new page render or a third texture.
    if !thumbnail && pixel[0] == pixel[1] && pixel[1] == pixel[2] {
        let ink = 255 - pixel[0];
        *light = [0, 0, 0, ink];
        *pixel = [255, 255, 255, (f32::from(ink) * 1.15).round() as u8];
        return;
    }
    // Remove the shared white component from colored edges too. Otherwise
    // the original paper leaves a white outline around colored lettering.
    let [b, g, r, _] = *pixel;
    if !thumbnail {
        let paper = b.min(g).min(r);
        let alpha = 255 - paper;
        let ink = |c: u8| (u16::from(c - paper) * 255 / u16::from(alpha)) as u8;
        *light = [ink(b), ink(g), ink(r), alpha];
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

fn inverted_ink(ink: [u8; 3], limit: u8) -> [f32; 3] {
    let [b, g, r] = ink.map(f32::from);
    let sum = 0.426 * r + 1.43 * g + 0.144 * b;
    [b, g, r].map(|v| ((sum - v) * 1.15).clamp(0., f32::from(limit)))
}

fn blend_image_edge(pixel: Pixel, image: Pixel, thumbnail: bool) -> Pixel {
    let coverage = image[3];
    let uncovered = 255 - coverage;
    // Subtract the actual image contribution before inverting underlying ink.
    let background =
        std::array::from_fn(|i| uncovered.saturating_sub(pixel[i].saturating_sub(image[i])));
    if !thumbnail && background.iter().all(|&v| v <= 1) {
        return straight_alpha(image);
    }
    let ink = inverted_ink(background, uncovered);
    let coverage = f32::from(coverage);
    let alpha = if thumbnail {
        255.
    } else {
        coverage + ink[0].max(ink[1]).max(ink[2]).ceil()
    };
    let channel = |i: usize, paper: f32| {
        let premultiplied =
            f32::from(image[i]) + (ink[i] * (255. - paper) + (alpha - coverage) * paper) / 255.;
        (premultiplied * (255. / alpha)).round() as u8
    };
    [
        channel(0, 40.),
        channel(1, 36.),
        channel(2, 35.),
        alpha as u8,
    ]
}

fn straight_alpha([b, g, r, a]: Pixel) -> Pixel {
    let alpha = u16::from(a);
    let channel = |v: u8| ((u16::from(v.min(a)) * 255 + alpha / 2) / alpha) as u8;
    [channel(b), channel(g), channel(r), a]
}

fn painted_span(row: &[Pixel]) -> Option<Range<usize>> {
    let first = row.iter().position(|p| p[3] != 0)?;
    let last = row.iter().rposition(|p| p[3] != 0)?;
    Some(first..last + 1)
}

// GPUI supplies both paper colors, including behind thumbnails. Leave
// opaque scans alone and convert translucent samples to straight alpha.
fn image_pixels(pixels: &mut [Pixel], width: usize) {
    for row in (0..pixels.len()).step_by(width) {
        let line = &mut pixels[row..row + width];
        let mut clear = false;
        for pixel in line.iter_mut() {
            match pixel[3] {
                255 => (),
                0 => clear = true,
                _ => *pixel = straight_alpha(*pixel),
            }
        }
        if clear && let Some(span) = painted_span(line) {
            extend_edges(pixels, width, row, span);
        }
    }
}

// GPUI filters straight RGB before applying alpha during a zoom. Extend
// the image color one texel into transparent paper so white ink at zero
// opacity cannot leak into a neighboring image sample.
fn extend_edges(pixels: &mut [Pixel], width: usize, row: usize, range: Range<usize>) {
    for x in range {
        let i = row + x;
        let [b, g, r, a] = pixels[i];
        if a == 0 {
            continue;
        }
        let mut extend = |index: usize| {
            if let Some(pixel) = pixels.get_mut(index)
                && pixel[3] == 0
            {
                *pixel = [b, g, r, 0];
            }
        };
        if x > 0 {
            extend(i - 1);
        }
        if x + 1 < width {
            extend(i + 1);
        }
        if row > 0 {
            extend(i - width);
        }
        extend(i + width);
    }
}

// Stamps and logos can be far apart. Keep all blank rows and margins
// on the text-only path, including the space between images.
fn mixed_band(
    light: &mut [Pixel],
    dark: &mut [Pixel],
    bounds: IRect,
    images: &Pixmap,
    thumbnail: bool,
) {
    let rect = images.rect();
    let width = bounds.width() as usize;
    let left = rect.x0 as usize;
    let start = (rect.y0 - bounds.y0) as usize * width;
    let image_rows = images
        .samples()
        .as_chunks::<4>()
        .0
        .chunks_exact(rect.width() as usize);
    let mut previous_end = 0;
    let mut edges = Vec::new();
    for (y, image) in image_rows.enumerate() {
        let Some(span) = painted_span(image) else {
            continue;
        };
        let row = start + y * width;
        let from = row + left + span.start;
        let to = row + left + span.end;
        if !thumbnail && (span.len() < image.len() || image.iter().any(|p| p[3] == 0)) {
            edges.push((row, left + span.start..left + span.end));
        }
        paper_ink(
            &mut light[previous_end..from],
            &mut dark[previous_end..from],
            thumbnail,
        );
        convert_pixels(
            &mut light[from..to],
            &mut dark[from..to],
            Some(&image[span]),
            thumbnail,
        );
        previous_end = to;
    }
    paper_ink(
        &mut light[previous_end..],
        &mut dark[previous_end..],
        thumbnail,
    );
    for (row, range) in edges {
        extend_edges(dark, width, row, range);
    }
}

#[test]
fn paper_separates_from_black_and_colored_edges_without_changing_photos() {
    // BGRA pixels for half-covered black and red, solid red, and a photo.
    let original = [
        [127, 127, 127, 255],
        [127, 127, 255, 255],
        [0, 0, 255, 255],
        [150, 150, 150, 255],
    ];
    let mut light = original;
    let mut dark = original;
    let images = [[0; 4], [0; 4], [0; 4], original[3]];
    convert_pixels(&mut light, &mut dark, Some(&images), false);
    assert_eq!(light[..2], [[0, 0, 0, 128], [0, 0, 255, 128]]);
    assert_eq!(light[2..], original[2..]);
    assert_eq!(dark[3], original[3]);

    // Compositing the transparent page over ordinary dark paper should still
    // match the thumbnail, which has its paper baked in.
    let mut thumbnail = original;
    let mut opaque = original;
    convert_pixels(&mut opaque, &mut thumbnail, Some(&images), true);
    assert_eq!(opaque, original);
    for (ink, expected) in dark.iter().zip(thumbnail) {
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

    // The worker exclusively owns MuPDF. Replay in bands for bounded scratch
    // memory and cancellation points without sharing a raw fz_cookie pointer.
    let colorspace = Colorspace::device_bgr();
    let bytes = (width * height * 4) as usize;
    let mut light = Vec::with_capacity(bytes);
    let mut dark: Option<Vec<u8>> = None;
    let rows = (1_048_576 / width).min(height);
    for y in (0..height).step_by(rows as usize) {
        if !wanted() {
            return Ok(None);
        }
        let count = rows.min(height - y);
        let bounds = IRect::new(0, y as i32, width as i32, (y + count) as i32);
        let content = if key.invert_images {
            Band::Ink
        } else {
            images::classify(&list, &ctm, bounds)?
        };
        let mut band = Pixmap::new_with_rect(&colorspace, bounds, true)?;
        if matches!(content, Band::Images) {
            band.clear()?;
        } else {
            band.clear_with(255)?;
        }
        let draw = Device::from_pixmap(&band)?;
        list.run(&draw, &ctm, bounds.into())?;
        drop(draw);
        if matches!(content, Band::Images) {
            image_pixels(band.samples_mut().as_chunks_mut::<4>().0, width as usize);
        }
        let start = light.len();
        light.extend_from_slice(band.samples());
        if !matches!(content, Band::Images | Band::Opaque) {
            // Allocate on the first band that differs and copy any shared prefix.
            dark.get_or_insert_with(|| {
                let mut pixels = Vec::with_capacity(bytes);
                pixels.extend_from_slice(&light[..start]);
                pixels
            });
            let light = light[start..].as_chunks_mut::<4>().0;
            let dark = band.samples_mut().as_chunks_mut::<4>().0;
            if let Band::Mixed(images) = &content {
                mixed_band(light, dark, bounds, images, key.thumbnail);
            } else {
                paper_ink(light, dark, key.thumbnail);
            }
        }
        if let Some(dark) = &mut dark {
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
