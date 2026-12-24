use gpui::{Svg, svg};

pub fn icon(name: &str) -> Svg {
    let body = match name {
        "moon" => r#"<path d="M20.5 14.4A9 9 0 0 1 9.6 3.5a9 9 0 1 0 10.9 10.9Z"/>"#,
        "sun" => {
            r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/>"#
        }
        "invert" => {
            r#"<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16Z" fill="currentColor" stroke="none"/>"#
        }
        "pencil" => r#"<path d="m15 4 5 5M4 20l5-1L20 8a2 2 0 0 0-5-5L4 14v6Z"/>"#,
        "rectangle" => r#"<rect x="4" y="5" width="16" height="14" rx="2"/>"#,
        "circle" => r#"<circle cx="12" cy="12" r="8"/>"#,
        "drawingTools" => {
            r#"<circle cx="12" cy="12" r="10"/><path d="m8 21 1-9 3-7 3 7 1 9M9 13h6"/>"#
        }
        "selectText" => r#"<path d="M5 3 20 13l-7 1 4 7-3 1-4-7-5 5Z"/>"#,
        "underline" => r#"<path d="M6 4v7a6 6 0 0 0 12 0V4M4 21h16"/>"#,
        "strikethrough" => {
            r#"<path d="M17 7c-1-5-11-4-10 1 0 2 3 3 5 4s5 2 5 4c1 5-10 6-11 0M3 12h18"/>"#
        }
        "removeMarkup" => r#"<path d="M4 5h16M12 5v10M8 20h7M3 21 21 3"/>"#,
        "check" => r#"<path d="m5 12 4.5 4.5L19 7" stroke-width="2.5"/>"#,
        "eraser" => {
            r#"<path d="m7 21-4.3-4.3a2.4 2.4 0 0 1 0-3.4L13.3 2.7a2.4 2.4 0 0 1 3.4 0l4.6 4.6a2.4 2.4 0 0 1 0 3.4L11 21H7ZM6.5 9.5l8 8M11 21h10"/>"#
        }
        "undo" => r#"<path d="m9 14-5-5 5-5M4 9h11a5 5 0 0 1 0 10h-2"/>"#,
        "redo" => r#"<path d="m15 4 5 5-5 5m5-5H9a5 5 0 0 0 0 10h2"/>"#,
        "highlighter" => {
            r#"<path d="m9 11 7-7 5 5-7 7M9 11l5 5-3 3-5-5 3-3ZM3 21h8M6 14l-3 6 6-3"/>"#
        }
        "file" => {
            r#"<path d="M7 2.75h6l4.25 4.25V20a1.25 1.25 0 0 1-1.25 1.25H7A1.25 1.25 0 0 1 5.75 20V4A1.25 1.25 0 0 1 7 2.75Z"/><path d="M13 3v4.5h4.25M8.5 12h6M8.5 15.5h6"/>"#
        }
        "window" => {
            r#"<rect x="7" y="7" width="14" height="14" rx="2"/><path d="M16 7V4a1 1 0 0 0-1-1H4a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h3"/>"#
        }
        "windowMaximize" => r#"<rect x="4" y="4" width="16" height="16"/>"#,
        "windowClose" => r#"<path d="m4 4 16 16M20 4 4 20"/>"#,
        "folder" => {
            r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z"/>"#
        }
        "panel" => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#,
        "search" => r#"<circle cx="10.8" cy="10.8" r="6.2"/><path d="m15.5 15.5 5 5"/>"#,
        "minus" => r#"<path d="M5 12h14"/>"#,
        "plus" => r#"<path d="M5 12h14M12 5v14"/>"#,
        "chevronLeft" => r#"<path d="m15 18-6-6 6-6"/>"#,
        "chevronRight" => r#"<path d="m9 18 6-6-6-6"/>"#,
        "rotate" => r#"<path d="M20 11a8 8 0 1 1-2.6-5.9M20 4v5h-5"/>"#,
        "fit" => {
            r#"<path d="M8 3H4a1 1 0 0 0-1 1v4m13-5h4a1 1 0 0 1 1 1v4M3 16v4a1 1 0 0 0 1 1h4m13-5v4a1 1 0 0 1-1 1h-4"/>"#
        }
        _ => unreachable!("unknown icon {name}"),
    };
    svg().data(format!(r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#).as_bytes())
}
