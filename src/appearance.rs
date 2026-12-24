use gpui::{App, Global, WindowAppearance};

/// manual theme overrides apply to all windows until the system theme changes
pub struct Appearance {
    system_dark: bool,
    pub dark: bool,
}

impl Global for Appearance {}

#[cfg(windows)]
pub(crate) fn high_contrast() -> bool {
    use windows::UI::ViewManagement::AccessibilitySettings;
    AccessibilitySettings::new()
        .and_then(|s| s.HighContrast())
        .unwrap_or(true)
}

#[cfg(windows)]
pub(crate) fn acrylic() -> bool {
    use std::sync::LazyLock;
    use windows::UI::ViewManagement::UISettings;
    // match d3d and winui materials because transparent swap chains require directcomposition
    static ENABLED: LazyLock<bool> = LazyLock::new(|| {
        std::env::var_os("GPUI_DISABLE_DIRECT_COMPOSITION").is_none()
            && UISettings::new()
                .and_then(|s| s.AdvancedEffectsEnabled())
                .unwrap_or(false)
            && !high_contrast()
    });
    *ENABLED
}

impl Appearance {
    pub fn refresh(cx: &mut App) {
        Self::follow(cx.window_appearance(), cx);
    }

    pub fn follow(system: WindowAppearance, cx: &mut App) {
        let dark = matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        // focus, decorations and accents can change within a theme
        if cx
            .try_global::<Self>()
            .is_none_or(|a| a.system_dark != dark)
        {
            if !cx.has_global::<Self>() {
                gpui::init(cx);
            }
            crate::chrome::Theme::new(dark).apply(cx);
            cx.set_global(Self {
                system_dark: dark,
                dark,
            });
        }
    }

    pub fn toggle(cx: &mut App) {
        let mode = cx.global_mut::<Self>();
        mode.dark = !mode.dark;
        crate::chrome::Theme::new(mode.dark).apply(cx);
    }

    #[cfg(target_os = "macos")]
    pub fn apply_to_window(&self, w: &gpui::Window, cx: &App) {
        use objc2_app_kit::{
            NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        };
        let Some(window) = crate::frame::native(w) else {
            return;
        };
        let appearance = if self.system_dark == self.dark {
            None
        } else {
            // safety: both are immutable appkit appearance names
            let name = unsafe {
                if self.dark {
                    NSAppearanceNameDarkAqua
                } else {
                    NSAppearanceNameAqua
                }
            };
            NSAppearance::appearanceNamed(name)
        };
        // appkit reports appearance changes synchronously
        cx.foreground_executor()
            .spawn(async move {
                window.setAppearance(appearance.as_deref());
            })
            .detach();
    }
}

// query ui settings on the ui thread because gpui can miss win32 theme messages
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

// sync the caption even after missed theme messages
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
    // safety: the window is live and dwm copies the boolean synchronously
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(raw.hwnd.get() as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&value).cast(),
            size_of_val(&value) as u32,
        );
    }
}
