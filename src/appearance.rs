use gpui::{App, Global, WindowAppearance};

/// All windows share the manual toggle until the system switches modes.
pub struct Appearance {
    system_dark: bool,
    pub dark: bool,
}

impl Global for Appearance {}

impl Appearance {
    pub fn refresh(cx: &mut App) {
        Self::follow(cx.window_appearance(), cx);
    }

    pub fn follow(system: WindowAppearance, cx: &mut App) {
        let dark = matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        // Focus, decorations and accent color can all change without a mode switch.
        if cx
            .try_global::<Self>()
            .is_none_or(|a| a.system_dark != dark)
        {
            cx.set_global(Self {
                system_dark: dark,
                dark,
            });
        }
    }

    pub fn toggle(cx: &mut App) {
        let mode = cx.global_mut::<Self>();
        mode.dark = !mode.dark;
    }
}

// GPUI's Win32 window cache depends on WM_SETTINGCHANGE/ImmersiveColorSet.
// Also listen for the native color event and query UISettings on the UI thread.
#[cfg(windows)]
pub fn watch_colors(cx: &mut App) -> windows::core::Result<()> {
    use windows::{Foundation::TypedEventHandler, UI::ViewManagement::UISettings};

    let settings = UISettings::new()?;
    let (send, receive) = async_channel::bounded(1);
    let token = settings.ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
        let _ = send.try_send(());
        Ok(())
    }))?;
    cx.on_app_quit(move |_| {
        let _ = settings.RemoveColorValuesChanged(token);
        std::future::ready(())
    })
    .detach();
    cx.spawn(async move |cx| {
        while receive.recv().await.is_ok() {
            cx.update(Appearance::refresh);
        }
    })
    .detach();
    Ok(())
}

// Keep the native caption in sync even when the window missed WM_SETTINGCHANGE.
#[cfg(windows)]
pub fn set_title_bar(w: &gpui::Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    };

    let Ok(handle) = HasWindowHandle::window_handle(w) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let value = i32::from(dark);
    // SAFETY: The HWND is borrowed from the live window. DWM copies the BOOL synchronously.
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(raw.hwnd.get() as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&value).cast(),
            size_of_val(&value) as u32,
        );
    }
}
