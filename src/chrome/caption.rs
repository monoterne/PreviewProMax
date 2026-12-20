use super::{CAPTION_BUTTON_WIDTH, Theme, row, tooltip};
use crate::{i18n::tr, icons::icon, viewer::Viewer};
use gpui::{prelude::*, *};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_SYSCOMMAND,
};

fn controls(w: &Window) -> impl Iterator<Item = WindowButton> {
    let capabilities = w.window_controls();
    [
        capabilities.minimize.then_some(WindowButton::Minimize),
        capabilities.maximize.then_some(WindowButton::Maximize),
        Some(WindowButton::Close),
    ]
    .into_iter()
    .flatten()
}

#[cfg(target_os = "linux")]
pub(super) fn width(w: &Window) -> f32 {
    if matches!(w.window_decorations(), Decorations::Client { .. }) {
        controls(w).count() as f32 * CAPTION_BUTTON_WIDTH
    } else {
        0.
    }
}

pub(super) fn buttons(t: Theme, w: &Window, cx: &Context<Viewer>) -> Div {
    let text = if w.is_window_active() {
        t.text
    } else {
        t.muted
    };
    let buttons = controls(w).map(|button| {
        let (label, symbol) = match button {
            WindowButton::Minimize => ("menu.minimize", "minus"),
            WindowButton::Maximize if w.is_maximized() => ("menu.restoreWindow", "window"),
            WindowButton::Maximize => ("menu.maximizeWindow", "windowMaximize"),
            WindowButton::Close => ("menu.closeWindow", "windowClose"),
        };
        let title = tr(label);
        let close = button == WindowButton::Close;
        let element = row()
            .id(label)
            .group(label)
            .w(px(CAPTION_BUTTON_WIDTH))
            .h_full()
            .justify_center()
            .border_1()
            .border_color(transparent_black())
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
            );
        bind(element, button, w, cx)
    });
    row()
        .absolute()
        .top_0()
        .right_0()
        .h(px(36.))
        .gap_0()
        .occlude()
        .children(buttons)
}

#[cfg(windows)]
fn bind(
    element: Stateful<Div>,
    button: WindowButton,
    w: &Window,
    _: &Context<Viewer>,
) -> Stateful<Div> {
    let (area, command) = match button {
        WindowButton::Minimize => (WindowControlArea::Min, SC_MINIMIZE),
        WindowButton::Maximize if w.is_maximized() => (WindowControlArea::Max, SC_RESTORE),
        WindowButton::Maximize => (WindowControlArea::Max, SC_MAXIMIZE),
        WindowButton::Close => (WindowControlArea::Close, SC_CLOSE),
    };
    element
        .window_control_area(area)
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
}

#[cfg(target_os = "linux")]
fn bind(
    element: Stateful<Div>,
    button: WindowButton,
    _: &Window,
    cx: &Context<Viewer>,
) -> Stateful<Div> {
    element.on_click(cx.listener(move |view, _, w, cx| match button {
        WindowButton::Minimize => w.minimize_window(),
        WindowButton::Maximize => w.zoom_window(),
        WindowButton::Close => {
            if view.closing(w, cx, cx.windows().len() > 1) {
                w.remove_window();
            }
        }
    }))
}

pub(super) fn drag_area() -> Div {
    let area = div().absolute().inset_0();
    #[cfg(windows)]
    let area = area.window_control_area(WindowControlArea::Drag);
    #[cfg(target_os = "linux")]
    let area = area
        .on_mouse_down(MouseButton::Left, |event, w, _| {
            if event.click_count == 2 && w.window_controls().maximize {
                w.zoom_window();
            } else {
                w.start_window_move();
            }
        })
        .on_mouse_down(MouseButton::Right, |event, w, _| {
            if w.window_controls().window_menu {
                w.show_window_menu(event.position);
            }
        });
    area
}

#[cfg(target_os = "linux")]
pub(super) fn resize_edges(tiling: Tiling) -> impl Iterator<Item = Div> {
    let grip = px(6.);
    let edge = |bounds: Div, direction, cursor| {
        bounds
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                w.start_window_resize(direction);
            })
    };
    let horizontal = || div().absolute().left(grip).right(grip).h(grip);
    let vertical = || div().absolute().top(grip).bottom(grip).w(grip);
    let corner = || div().absolute().size(grip);
    [
        (!tiling.top).then(|| {
            edge(
                horizontal().top_0(),
                ResizeEdge::Top,
                CursorStyle::ResizeUpDown,
            )
        }),
        (!tiling.bottom).then(|| {
            edge(
                horizontal().bottom_0(),
                ResizeEdge::Bottom,
                CursorStyle::ResizeUpDown,
            )
        }),
        (!tiling.left).then(|| {
            edge(
                vertical().left_0(),
                ResizeEdge::Left,
                CursorStyle::ResizeLeftRight,
            )
        }),
        (!tiling.right).then(|| {
            edge(
                vertical().right_0(),
                ResizeEdge::Right,
                CursorStyle::ResizeLeftRight,
            )
        }),
        (!tiling.top && !tiling.left).then(|| {
            edge(
                corner().top_0().left_0(),
                ResizeEdge::TopLeft,
                CursorStyle::ResizeUpLeftDownRight,
            )
        }),
        (!tiling.top && !tiling.right).then(|| {
            edge(
                corner().top_0().right_0(),
                ResizeEdge::TopRight,
                CursorStyle::ResizeUpRightDownLeft,
            )
        }),
        (!tiling.bottom && !tiling.left).then(|| {
            edge(
                corner().bottom_0().left_0(),
                ResizeEdge::BottomLeft,
                CursorStyle::ResizeUpRightDownLeft,
            )
        }),
        (!tiling.bottom && !tiling.right).then(|| {
            edge(
                corner().bottom_0().right_0(),
                ResizeEdge::BottomRight,
                CursorStyle::ResizeUpLeftDownRight,
            )
        }),
    ]
    .into_iter()
    .flatten()
}
