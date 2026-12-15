use super::*;
use serde_json::Value;

#[derive(Deserialize)]
struct OldDrawing {
    page: usize,
    kind: Shape,
    points: Vec<[f32; 2]>,
    rotation: u16,
    color: String,
    width: f32,
}

fn palette(color: &str) -> Option<u32> {
    let rgb = u32::from_str_radix(color.strip_prefix('#')?, 16).ok()?;
    (color.len() == 7 && COLORS.contains(&rgb)).then_some(rgb)
}

fn drawing(value: Value) -> Option<Drawing> {
    let old: OldDrawing = serde_json::from_value(value).ok()?;
    let mut drawing = Drawing {
        page: old.page,
        kind: old.kind,
        points: old.points,
        color: palette(&old.color)?,
        width: old.width,
    };
    if !drawing.valid() || !matches!(old.rotation, 0 | 90 | 180 | 270) {
        return None;
    }
    // SVG points were saved in the rotation in effect during the stroke.
    for p in &mut drawing.points {
        for _ in 0..old.rotation / 90 {
            *p = [p[1], 1. - p[0]];
        }
    }
    Some(drawing)
}

fn markup(value: Value) -> Option<Markup> {
    let page = usize::try_from(value["page"].as_u64()?).ok()?;
    let style = match value["kind"].as_str()? {
        "highlight" => Style::Highlight(palette(value["color"].as_str()?)?),
        "underline" => Style::Underline,
        "strike" => Style::Strike,
        // The first four highlighter swatches predate the drawing palette.
        "yellow" => Style::Highlight(0xffdd3d),
        "green" => Style::Highlight(0x6ed78f),
        "blue" => Style::Highlight(0x69b4ff),
        "pink" => Style::Highlight(0xff87b9),
        _ => return None,
    };
    let r: LegacyRange = serde_json::from_value(value).ok()?;
    if page == 0 || (r.start_item, r.start_offset) >= (r.end_item, r.end_offset) {
        return None;
    }
    Some(Markup {
        page,
        style,
        legacy: Some(r),
        ..Default::default()
    })
}

impl Layers {
    pub(crate) fn import(&mut self, key: &str, data: &str) {
        let Ok(items) = serde_json::from_str::<Vec<Value>>(data) else {
            return;
        };
        if key.starts_with("pdf-drawings:") {
            self.drawings = items.into_iter().filter_map(drawing).collect();
        } else {
            self.markup = items.into_iter().filter_map(markup).collect();
        }
    }
}
