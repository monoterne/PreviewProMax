//! Composite page-local overlays after the paper raster. Page rotation applies
//! to geometry only. Stroke widths remain in logical display pixels.
use crate::{
    annotations::{Annotations, Drawing, Shape, Style},
    layout::rotate,
    pdf::Hit,
};
use gpui::{
    Bounds, ContentMask, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point,
    StrokeOptions, Styled, Window, canvas, fill, point, px, rgb, rgba, size,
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

pub fn overlay(
    page: usize,
    rotation: u16,
    annotations: Option<&Annotations>,
    stroke: Option<&Drawing>,
    selection: &[[f32; 4]],
    hits: &[Hit],
    selected: Option<usize>,
) -> impl IntoElement + use<> {
    // Capture only this page's geometry, without cloning search snippets or
    // retaining any part of the full text layer in the paint callback.
    let mut marks = Vec::new();
    if let Some(annotations) = annotations {
        for mark in annotations.markup().iter().filter(|m| m.page == page) {
            marks.extend(mark.rects.iter().enumerate().map(|(i, r)| {
                (
                    *r,
                    mark.style,
                    mark.directions.get(i).copied().unwrap_or_default(),
                )
            }));
        }
    }
    let mut shades = Vec::new();
    let start = hits.partition_point(|h| h.page < page);
    for (index, hit) in hits
        .iter()
        .enumerate()
        .skip(start)
        .take_while(|(_, h)| h.page == page)
    {
        let color = if selected == Some(index) {
            0xff9d00d9
        } else {
            0xffc13980
        };
        shades.extend(hit.rects.iter().map(|r| (*r, color)));
    }
    shades.extend(selection.iter().map(|r| (*r, 0x2f6feb59)));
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
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (rect, style, direction) in marks {
                    let rect = paper.rect(rect);
                    window.paint_quad(match style {
                        Style::Highlight(rgb) => fill(rect, rgba((rgb << 8) | 0x8c)),
                        Style::Underline => fill(paper.line(rect, direction, true), rgb(0xe98b28)),
                        Style::Strike => fill(paper.line(rect, direction, false), rgb(0xdf6464)),
                    });
                }
                for (rect, color) in shades {
                    window.paint_quad(fill(paper.rect(rect), rgba(color)));
                }
                for drawing in drawings {
                    paper.draw(&drawing, window);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
