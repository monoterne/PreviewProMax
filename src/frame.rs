//! GPUI saves logical bounds, relative to the window's screen on macOS.
//! Display IDs are process-local. Only persist the platform's stable UUID.
use crate::storage::{LegacyFrame, Storage, WindowFrame};
use gpui::{App, Bounds, DisplayId, Pixels, PlatformDisplay, Window, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "macos")]
pub(crate) use platform::native;

fn uuid(display: &dyn PlatformDisplay) -> Option<[u8; 16]> {
    display.uuid().ok().map(|id| *id.as_bytes())
}

pub fn capture(w: &Window, cx: &App) -> WindowFrame {
    let b = w.window_bounds().get_bounds();
    let display = platform::current(w, cx);
    WindowFrame {
        position: Some([b.origin.x.into(), b.origin.y.into()]),
        size: [b.size.width.into(), b.size.height.into()],
        display: display.as_deref().and_then(uuid),
        legacy: None,
    }
}

fn convert(frame: WindowFrame, cx: &App, scale: f32) -> WindowFrame {
    if frame.legacy.is_none() {
        return frame;
    }
    let display = cx
        .displays()
        .into_iter()
        .find(|display| {
            if let Some(LegacyFrame::AppKit(screen)) = frame.legacy {
                return platform::matches_screen(display.id(), screen);
            }
            let scale = platform::scale(display.id(), scale);
            frame.position.is_some_and(|[x, y]| {
                display
                    .bounds()
                    .contains(&point(px(x / scale), px(y / scale)))
            })
        })
        .or_else(|| cx.primary_display());
    let mut logical = frame.logical(
        display
            .as_ref()
            .map_or(scale, |d| platform::scale(d.id(), scale)),
    );
    logical.display = display.as_deref().and_then(uuid);
    logical
}

pub fn migrate(store: &Storage, cx: &App, scale: f32) {
    if let Err(error) = store.migrate_frames(|frame| convert(frame, cx, scale)) {
        eprintln!("Unable to save imported window bounds: {error}");
    }
}

pub fn minimum_size() -> gpui::Size<Pixels> {
    if cfg!(target_os = "macos") {
        // Allow macOS half-screen tiles on smaller displays.
        size(px(480.), px(320.))
    } else {
        size(px(680.), px(440.))
    }
}

pub fn placement(frame: Option<WindowFrame>, cx: &App) -> (Option<DisplayId>, Bounds<Pixels>) {
    let frame = frame.unwrap_or(WindowFrame {
        size: [1080., 760.],
        ..Default::default()
    });
    let position = frame.position.map(|[x, y]| point(px(x), px(y)));
    let display = cx.displays().into_iter().find(|d| {
        if frame.display.is_some() {
            uuid(&**d) == frame.display
        } else {
            position.is_some_and(|p| d.bounds().contains(&p))
        }
    });
    let position = display.as_ref().and(position);
    let display = display.or_else(|| cx.primary_display());
    let [width, height] = frame.size;
    let dimensions = size(px(width), px(height)).max(&minimum_size());
    let id = display.as_ref().map(|d| d.id());
    let mut bounds = Bounds::centered(id, dimensions, cx);
    if let (Some(position), Some(display)) = (position, display) {
        let area = display.visible_bounds();
        let limit = area.bottom_right() - gpui::Point::from(bounds.size);
        bounds.origin = position.clamp(&area.origin, &limit);
    }
    (id, bounds)
}

pub fn apply(frame: WindowFrame, w: &mut Window, cx: &App) {
    let (display, bounds) = placement(Some(convert(frame, cx, w.scale_factor())), cx);
    if let Some(id) = display
        && platform::place(w, cx, id, bounds).is_some()
    {
        return;
    }
    // Wayland compositors decide toplevel positions; GPUI tests have no OS handle.
    w.resize(bounds.size);
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use objc2::{MainThreadMarker, rc::Retained};
    use objc2_app_kit::{NSScreen, NSView, NSWindow};
    use objc2_foundation::{NSNumber, ns_string};

    pub(crate) fn native(w: &Window) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(w).ok()?;
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
            return None;
        };
        MainThreadMarker::new()?;
        // SAFETY: GPUI's AppKit handle borrows its NSView for the handle's
        // lifetime. Access it only on the main thread and retain its window.
        unsafe { raw.ns_view.cast::<NSView>().as_ref() }.window()
    }

    fn id(screen: &NSScreen) -> Option<DisplayId> {
        let value = screen
            .deviceDescription()
            .objectForKey(ns_string!("NSScreenNumber"))?;
        Some(DisplayId::new(
            value.downcast_ref::<NSNumber>()?.unsignedIntValue().into(),
        ))
    }

    fn screen(display: DisplayId) -> Option<Retained<NSScreen>> {
        NSScreen::screens(MainThreadMarker::new()?)
            .into_iter()
            .find(|s| id(s) == Some(display))
    }

    pub(super) fn current(w: &Window, cx: &App) -> Option<std::rc::Rc<dyn PlatformDisplay>> {
        // AppKit move callbacks can precede GPUI's deferred display-change event.
        native(w)
            .and_then(|window| cx.find_display(id(window.screen().as_deref()?)?))
            .or_else(|| w.display(cx))
    }

    pub(super) fn matches_screen(display: DisplayId, saved: [f32; 4]) -> bool {
        screen(display).is_some_and(|s| {
            let frame = s.frame();
            [
                frame.origin.x as f32,
                frame.origin.y as f32,
                frame.size.width as f32,
                frame.size.height as f32,
            ] == saved
        })
    }

    pub(super) fn scale(_: DisplayId, fallback: f32) -> f32 {
        fallback
    }

    pub(super) fn place(
        w: &Window,
        cx: &App,
        display: DisplayId,
        bounds: Bounds<Pixels>,
    ) -> Option<()> {
        let window = native(w)?;
        let mut frame = screen(display)?.frame();
        frame.origin.x += f64::from(bounds.origin.x.as_f32());
        frame.origin.y += frame.size.height - f64::from(bounds.bottom().as_f32());
        frame.size.width = f64::from(bounds.size.width.as_f32());
        frame.size.height = f64::from(bounds.size.height.as_f32());
        // AppKit may synchronously deliver resize callbacks. Let this GPUI
        // update finish before changing the frame, just like Window::resize.
        cx.foreground_executor()
            .spawn(async move {
                window.setFrame_display(frame, true);
            })
            .detach();
        Some(())
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;

    pub(super) fn current(w: &Window, cx: &App) -> Option<std::rc::Rc<dyn PlatformDisplay>> {
        w.display(cx)
    }

    pub(super) fn matches_screen(_: DisplayId, _: [f32; 4]) -> bool {
        false
    }

    #[cfg(windows)]
    pub(super) fn scale(id: DisplayId, fallback: f32) -> f32 {
        use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        let (mut x, mut y) = (0, 0);
        // SAFETY: GPUI's Windows DisplayId is the live HMONITOR. Both
        // outputs are valid for the duration of this synchronous call.
        let hr = unsafe { GetDpiForMonitor(u64::from(id) as _, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        if hr >= 0 && x > 0 {
            x as f32 / 96.
        } else {
            fallback
        }
    }

    #[cfg(windows)]
    pub(super) fn place(
        w: &Window,
        cx: &App,
        display: DisplayId,
        bounds: Bounds<Pixels>,
    ) -> Option<()> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowPlacement, IsWindow, SW_SHOWNORMAL, SetWindowPlacement, WINDOWPLACEMENT,
        };
        let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
            return None;
        };
        let hwnd = raw.hwnd.get() as _;
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: The handle belongs to w. The initialized output has the required size.
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
            return None;
        }
        // GPUI's logical normal bounds exclude the window borders, distributed
        // evenly on both sides. Match its retrieve_window_placement conversion.
        let rect = &mut placement.rcNormalPosition;
        let old = w
            .window_bounds()
            .get_bounds()
            .to_device_pixels(w.scale_factor());
        let border_x = rect.right - rect.left - old.size.width.0;
        let border_y = rect.bottom - rect.top - old.size.height.0;
        let target = bounds.to_device_pixels(scale(display, w.scale_factor()));
        rect.left = target.origin.x.0 - border_x / 2;
        rect.top = target.origin.y.0 - border_y / 2;
        rect.right = rect.left + target.size.width.0 + border_x;
        rect.bottom = rect.top + target.size.height.0 + border_y;
        placement.showCmd = SW_SHOWNORMAL as u32;
        cx.foreground_executor()
            .spawn(async move {
                // SAFETY: This runs on the window thread after GPUI's update, with
                // a live HWND and a fully initialized WINDOWPLACEMENT.
                unsafe {
                    if IsWindow(hwnd) != 0 {
                        SetWindowPlacement(hwnd, &placement);
                    }
                }
            })
            .detach();
        Some(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn scale(_: DisplayId, fallback: f32) -> f32 {
        fallback
    }

    #[cfg(target_os = "linux")]
    pub(super) fn place(
        w: &mut Window,
        _: &App,
        _: DisplayId,
        bounds: Bounds<Pixels>,
    ) -> Option<()> {
        use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
        let RawWindowHandle::Xcb(raw) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
            return None;
        };
        let (connection, _) = x11rb::connect(None).ok()?;
        let b = bounds.to_device_pixels(w.scale_factor());
        // GPUI ignores ConfigureNotify origins when the size also changes.
        // Move first so it observes the correct position before any resize.
        let position = ConfigureWindowAux::new().x(b.origin.x.0).y(b.origin.y.0);
        connection
            .configure_window(raw.window.get(), &position)
            .ok()?
            .check()
            .ok()?;
        if w.window_bounds().get_bounds().size != bounds.size {
            w.resize(bounds.size);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn macos_tiles_keep_their_saved_size(cx: &mut TestAppContext) {
        assert_eq!(minimum_size(), size(px(480.), px(320.)));
        cx.update(|cx| {
            for [width, height] in [[640., 400.], [480., 320.]] {
                let frame = WindowFrame {
                    size: [width, height],
                    ..Default::default()
                };
                assert_eq!(
                    placement(Some(frame), cx).1.size,
                    size(px(width), px(height))
                );
            }
        });
    }

    #[gpui::test]
    fn restores_screen_local_origin_and_fits_after_disconnect(cx: &mut TestAppContext) {
        let secondary = DisplayId::new(214);
        cx.simulate_display_added(secondary, None);
        let mut saved = cx.update(|cx| {
            let frame = WindowFrame {
                display: uuid(&*cx.find_display(secondary).unwrap()),
                position: Some([120., 100.]),
                size: [900., 600.],
                ..Default::default()
            };
            let (id, bounds) = placement(Some(frame), cx);
            assert!(id == Some(secondary));
            assert_eq!(bounds.origin, point(px(120.), px(100.)));
            assert_eq!(bounds.size, size(px(900.), px(600.)));
            frame
        });
        cx.simulate_display_removed(secondary);
        cx.update(|cx| {
            let primary = cx.primary_display().unwrap();
            let (id, bounds) = placement(Some(saved), cx);
            assert!(id == Some(primary.id()));
            assert_eq!(bounds.center(), primary.visible_bounds().center());
            saved.size = [4096., 3072.];
            let (_, bounds) = placement(Some(saved), cx);
            assert_eq!(bounds, primary.visible_bounds());
        });
    }

    #[gpui::test]
    fn captures_display_and_restores_logical_dimensions(cx: &mut TestAppContext) {
        cx.add_empty_window().update(|w, cx| {
            let current = capture(w, cx);
            assert!(current.display.is_some());
            assert_eq!(current.display, uuid(&*w.display(cx).unwrap()));
            let saved = WindowFrame {
                position: Some([120., 100.]),
                size: [900., 600.],
                ..current
            };
            apply(saved, w, cx);
            assert_eq!(capture(w, cx).size, saved.size);
        });
    }
}
