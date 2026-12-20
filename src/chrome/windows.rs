use super::{CAPTION_BUTTON_WIDTH, Theme, row, tooltip};
use crate::{i18n::tr, icons::icon};
use gpui::{prelude::*, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_SYSCOMMAND,
};

pub(super) fn buttons(t: Theme, w: &Window) -> Div {
    let (zoom_label, zoom_icon, zoom_command) = if w.is_maximized() {
        ("menu.restoreWindow", "window", SC_RESTORE)
    } else {
        ("menu.maximizeWindow", "windowMaximize", SC_MAXIMIZE)
    };
    let text = if w.is_window_active() {
        t.text
    } else {
        t.muted
    };
    let button = |label: &'static str, symbol, area, command: u32| {
        let title = tr(label);
        let close = area == WindowControlArea::Close;
        row()
            .id(label)
            .group(label)
            .w(px(CAPTION_BUTTON_WIDTH))
            .h_full()
            .justify_center()
            .border_1()
            .border_color(transparent_black())
            .window_control_area(area)
            .role(Role::Button)
            .aria_label(title)
            .tooltip(tooltip(label, title, t))
            .focusable()
            .tab_stop(false)
            .focus_visible(move |s| s.border_color(rgb(t.accent)))
            .hover(move |s| {
                if close {
                    s.bg(rgb(0xc42b1c))
                } else {
                    s.bg(rgb(t.hover))
                }
            })
            .child(
                icon(symbol)
                    .size(px(14.))
                    .text_color(rgb(text))
                    .when(close, |el| el.group_hover(label, |s| s.text_color(white()))),
            )
            .on_click(move |event, w, cx| {
                // GPUI handles mouse clicks through the native caption hit test.
                if !matches!(event, ClickEvent::Mouse(_))
                    && let Ok(handle) = HasWindowHandle::window_handle(w)
                    && let RawWindowHandle::Win32(raw) = handle.as_raw()
                {
                    // SAFETY: GPUI owns a live HWND. The system command takes no pointer arguments.
                    unsafe { PostMessageW(raw.hwnd.get() as _, WM_SYSCOMMAND, command as _, 0) };
                    cx.stop_propagation();
                }
            })
    };
    row()
        .absolute()
        .top_0()
        .right_0()
        .h(px(36.))
        .gap_0()
        .occlude()
        .child(button(
            "menu.minimize",
            "minus",
            WindowControlArea::Min,
            SC_MINIMIZE,
        ))
        .child(button(
            zoom_label,
            zoom_icon,
            WindowControlArea::Max,
            zoom_command,
        ))
        .child(button(
            "menu.closeWindow",
            "windowClose",
            WindowControlArea::Close,
            SC_CLOSE,
        ))
}
