//! Composite highlights, PDF ink and drawings in page space. Rotation applies
//! to geometry only. Stroke widths remain in logical display pixels.
use crate::{
    annotations::{Annotations, COLORS, Drawing, Shape, Style, highlight_color},
    layout::rotate,
    pdf::{Hit, PageText},
    viewer::PageImages,
};
use gpui::{
    Bounds, ContentMask, CursorStyle, HitboxBehavior, IntoElement, LineCap, LineJoin, PathBuilder,
    PathStyle, Pixels, Point, StrokeOptions, Styled, Window, canvas, fill, point, px, rgb, size,
};

#[derive(Clone, Copy)]
struct Paper {
    bounds: Bounds<Pixels>,
    rotation: u16,
}

impl Paper {
    fn at(self, normalized: [f32; 2]) -> Point<Pixels> {
        let [x, y] = rotate(normalized, self.rotation);
        self.bounds.origin + point(self.bounds.size.width * x, self.bounds.size.height * y)
    }

    fn rect(self, [x0, y0, x1, y1]: [f32; 4]) -> Bounds<Pixels> {
        let a = self.at([x0, y0]);
        let b = self.at([x1, y1]);
        Bounds::from_corners(
            point(a.x.min(b.x), a.y.min(b.y)),
            point(a.x.max(b.x), a.y.max(b.y)),
        )
    }

    fn line(self, mut rect: Bounds<Pixels>, direction: u16, underline: bool) -> Bounds<Pixels> {
        let angle = (self.rotation + direction % 360) % 360;
        let (origin, extent) = if angle.is_multiple_of(180) {
            (&mut rect.origin.y, &mut rect.size.height)
        } else {
            (&mut rect.origin.x, &mut rect.size.width)
        };
        let width = px(2.);
        if !underline {
            *origin += (*extent - width) / 2.;
        } else if matches!(angle, 0 | 270) {
            *origin += *extent - width;
        }
        *extent = width;
        rect
    }

    fn draw(self, drawing: &Drawing, window: &mut Window) {
        let Some(&start) = drawing.points.first() else {
            return;
        };
        let a = self.at(start);
        let width = px(drawing.width);
        let color = rgb(drawing.color);
        if drawing.points.len() == 1 {
            let dot = Bounds::centered_at(a, size(width, width));
            window.paint_quad(fill(dot, color).corner_radii(width / 2.));
            return;
        }

        let mut path = PathBuilder::stroke(width).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: drawing.width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        }));
        let b = self.at(drawing.points[1]);
        match drawing.kind {
            Shape::Pencil => {
                path.move_to(a);
                for &p in &drawing.points[1..] {
                    path.line_to(self.at(p));
                }
            }
            Shape::Rectangle => {
                path.move_to(a);
                path.line_to(point(b.x, a.y));
                path.line_to(b);
                path.line_to(point(a.x, b.y));
                path.close();
            }
            Shape::Circle => {
                let radii = point((a.x - b.x).abs() / 2., (a.y - b.y).abs() / 2.);
                if radii.x == px(0.) || radii.y == px(0.) {
                    return;
                }
                let y = (a.y + b.y) / 2.;
                path.move_to(point(a.x, y));
                path.arc_to(radii, px(0.), false, true, point(b.x, y));
                path.arc_to(radii, px(0.), false, true, point(a.x, y));
                path.close();
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

pub fn text_cursor(text: &PageText, rotation: u16) -> impl IntoElement + use<> {
    let lines = text.rects(0..text.glyphs.len());
    canvas(
        move |bounds, window, _| {
            let paper = Paper { bounds, rotation };
            let visible = window.content_mask().bounds;
            lines
                .into_iter()
                .map(|line| paper.rect(line).intersect(&visible))
                .filter(|rect| !rect.is_empty())
                .map(|rect| window.insert_hitbox(rect, HitboxBehavior::Normal))
                .collect::<Vec<_>>()
        },
        |_, lines, window, _| {
            for line in lines {
                window.set_cursor_style(CursorStyle::IBeam, &line);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub struct PageContent<'a> {
    pub page: usize,
    pub rotation: u16,
    pub dark: bool,
    pub image: &'a PageImages,
    pub annotations: Option<&'a Annotations>,
    pub stroke: Option<&'a Drawing>,
    pub selection: &'a [[f32; 4]],
    pub hits: &'a [Hit],
    pub selected: Option<usize>,
}

impl PageContent<'_> {
    pub fn render(self) -> impl IntoElement + use<> {
        let Self {
            page,
            rotation,
            dark,
            image,
            annotations,
            stroke,
            selection,
            hits,
            selected,
        } = self;
        // Hold only this page's geometry and shared textures for the paint callback.
        let image = image.clone();
        let mut fills = Vec::new();
        let mut lines = Vec::new();
        if let Some(annotations) = annotations {
            for mark in annotations.markup().iter().filter(|m| m.page == page) {
                for (i, &rect) in mark.rects.iter().enumerate() {
                    match mark.style {
                        Style::Highlight(color) => {
                            fills.push((rect, highlight_color(color), color == COLORS[5]))
                        }
                        Style::Underline | Style::Strike => lines.push((
                            rect,
                            mark.directions.get(i).copied().unwrap_or_default(),
                            mark.style == Style::Underline,
                        )),
                    }
                }
            }
        }
        let start = hits.partition_point(|h| h.page < page);
        for (index, hit) in hits
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, h)| h.page == page)
        {
            let color = if selected == Some(index) {
                0xffab32
            } else {
                0xffdf8c
            };
            fills.extend(hit.rects.iter().map(|r| (*r, color, false)));
        }
        let blue = if dark { 0x2458a6 } else { 0x9acaff };
        fills.extend(selection.iter().map(|r| (*r, blue, dark)));
        let drawings: Vec<_> = annotations
            .into_iter()
            .flat_map(Annotations::drawings)
            .chain(stroke)
            .filter(|d| d.page == page)
            .cloned()
            .collect();

        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let paper = Paper { bounds, rotation };
                let ink = |window: &mut Window, white| {
                    if let Err(error) = window.paint_image(
                        bounds,
                        bounds,
                        Default::default(),
                        image.paper(white),
                        0,
                        false,
                    ) {
                        eprintln!("Unable to paint PDF image: {error}");
                    }
                };
                // Paint the background before the ink. Where the fill needs a
                // different ink color, clip the other presentation of the same
                // raster to the line, keeping its subpixel alignment unchanged.
                // Allow a physical pixel for ascenders and overhanging glyphs
                // that reach the very edge of MuPDF's character boxes.
                let inset = px(1. / window.scale_factor());
                let background = |rect| paper.rect(rect).dilate(inset);
                let split = fills
                    .iter()
                    .position(|&(_, _, white)| white != dark)
                    .unwrap_or(fills.len());
                let (base, contrasting) = fills.split_at(split);
                for &(rect, color, _) in base {
                    window.paint_quad(fill(background(rect), rgb(color)));
                }
                ink(window, dark);
                for &(rect, color, white) in contrasting {
                    let rect = background(rect);
                    if !window.content_mask().bounds.intersects(&rect) {
                        continue;
                    }
                    window.paint_quad(fill(rect, rgb(color)));
                    window.with_content_mask(Some(ContentMask { bounds: rect }), |w| ink(w, white));
                }
                for (rect, direction, underline) in lines {
                    let color = if underline { 0xe98b28 } else { 0xdf6464 };
                    window.paint_quad(fill(
                        paper.line(paper.rect(rect), direction, underline),
                        rgb(color),
                    ));
                }
                for drawing in drawings {
                    paper.draw(&drawing, window);
                }
            },
        )
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_underlines_follow_the_baseline_without_scaling() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(400.), px(200.)));
        for (rotation, x, y, w, h) in [
            (0, 110., 118., 100., 2.),
            (90, 210., 70., 2., 50.),
            (180, 210., 120., 100., 2.),
            (270, 208., 120., 2., 50.),
        ] {
            let paper = Paper { bounds, rotation };
            let rect = paper.rect([0.25, 0.25, 0.5, 0.5]);
            assert_eq!(
                paper.line(rect, 0, true),
                Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
            );
            assert_eq!(paper.line(rect, 0, false).center(), rect.center());
            let intrinsic = Paper {
                bounds,
                rotation: (rotation + 270) % 360,
            };
            for underline in [true, false] {
                assert_eq!(
                    paper.line(rect, 0, underline),
                    intrinsic.line(rect, 90, underline)
                );
            }
        }
    }
}
