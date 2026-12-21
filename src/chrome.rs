#[cfg(any(windows, target_os = "linux"))]
mod caption;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod prompt;
#[cfg(windows)]
pub(crate) mod winui;

use crate::{
    annotations::{COLORS, Shape, highlight_color},
    controls::{SWATCHES, WIDTHS},
    i18n::{plural, tr},
    icons::icon,
    menus,
    viewer::{Popup, Tool, Viewer},
};
use gpui::component::{
    ActiveTheme, Disableable, Selectable, Sizable, Size as ControlSize, StyleSized,
    Theme as KitTheme, ThemeMode,
    button::{Button, ButtonVariant, ButtonVariants},
    h_flex,
    tooltip::Tooltip,
    v_flex,
};
use gpui::{prelude::*, *};
#[cfg(target_os = "macos")]
use std::sync::LazyLock;
use std::time::Duration;

#[cfg(any(windows, target_os = "linux"))]
const CAPTION_BUTTON_WIDTH: f32 = 46.;
#[cfg(windows)]
pub(crate) const WINDOW_CONTROLS_WIDTH: f32 = 3. * CAPTION_BUTTON_WIDTH;
#[cfg(all(not(windows), any(not(target_os = "linux"), test)))]
pub(crate) const WINDOW_CONTROLS_WIDTH: f32 = 0.;

#[derive(Clone, Copy)]
pub struct Theme {
    pub motion: bool,
    dark: bool,
    pub panel: u32,
    pub subtle: u32,
    pub hover: u32,
    pub active: u32,
    pub viewer: u32,
    pub border: u32,
    pub strong: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub soft: u32,
}
impl Theme {
    fn toolbar_surface(self) -> Rgba {
        #[cfg(windows)]
        if crate::appearance::acrylic() {
            return rgb(self.viewer).alpha(if self.dark { 0.93 } else { 0.86 });
        }
        rgb(self.viewer)
    }

    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                motion: false,
                dark,
                panel: 0x292c30,
                subtle: 0x222529,
                hover: 0x353940,
                active: 0x363c46,
                viewer: 0x1d1f22,
                border: 0x34383e,
                strong: 0x4a505a,
                text: 0xe7e9ed,
                muted: 0xa0a6b0,
                accent: 0x94b7fa,
                soft: 0x293a55,
            }
        } else {
            Self {
                motion: false,
                dark,
                panel: 0xffffff,
                subtle: 0xf6f7f8,
                hover: 0xeceef1,
                active: 0xe9edf4,
                viewer: 0xeef0f2,
                border: 0xe0e3e7,
                strong: 0xc8cdd4,
                text: 0x24272c,
                muted: 0x656c76,
                accent: 0x3264c5,
                soft: 0xe8effc,
            }
        }
    }

    // Keep the PDF surfaces and Kit controls on the same palette, including
    // when the user overrides the system appearance with D.
    pub(crate) fn apply(self, cx: &mut App) {
        KitTheme::change(
            if self.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
        KitTheme::update(cx, |kit| {
            kit.radius = px(6.);
            kit.radius_lg = px(10.);
            kit.shadow = false;
            kit.background = rgb(self.panel).into();
            kit.foreground = rgb(self.text).into();
            kit.border = rgb(self.border).into();
            kit.input = rgb(self.strong).into();
            kit.ring = rgb(self.accent).into();
            kit.muted = rgb(self.subtle).into();
            kit.muted_foreground = rgb(self.muted).into();
            kit.popover = kit.background;
            kit.popover_foreground = kit.foreground;
            kit.button = kit.background;
            kit.button_foreground = kit.foreground;
            kit.button_hover = rgb(self.hover).into();
            kit.button_active = rgb(self.active).into();
            kit.secondary_hover = kit.button_hover;
            kit.secondary_active = rgb(self.soft).into();
            kit.button_primary = kit.ring;
            kit.button_primary_hover = rgb(self.accent).blend(rgb(self.text).alpha(0.10)).into();
            kit.button_primary_active = rgb(self.accent).blend(rgb(self.text).alpha(0.20)).into();
            kit.button_primary_foreground = kit.background;
        });
    }

    pub fn page_shadow(self) -> Vec<BoxShadow> {
        shadow(1., 4., if self.dark { 0.25 } else { 0.12 })
    }

    fn panel_shadow(self) -> Vec<BoxShadow> {
        shadow(4., 12., if self.dark { 0.20 } else { 0.08 })
    }
}

fn shadow(y: f32, blur: f32, alpha: f32) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(y), hsla(0., 0., 0., alpha)).blur_radius(px(blur))]
}

const TAB_PADDING: f32 = 16. + 12.;
const TAB_ACTIONS_WIDTH: f32 = 2. * (32. + 8.);
const MIN_TAB_WIDTH: f32 = 80.;
const MAX_GPUI_TAB_WIDTH: f32 = 200.;
const TAB_BAR_INSET: f32 = 4.;
const TAB_BAR_TRIM: f32 = 2. * TAB_BAR_INSET + 1.; // Padding and bottom border.
pub(crate) const GPUI_TAB_BAR_HEIGHT: f32 = 28. + TAB_BAR_TRIM;

// All tab edges share one clock to keep adjacent hit boxes apart. A new
// open/close starts at the last painted edges, even during a prior resize.
struct TabResize {
    restart: bool,
    progress: f32,
    end: f32,
}

impl TabResize {
    fn frame(count: usize, avail: f32, end: f32, w: &mut Window, cx: &App) -> Self {
        w.with_global_id("tab-resize".into(), |key, w| {
            w.with_element_state(key, |previous, w| {
                let (old_count, old_width, old_end, mut start) =
                    previous.unwrap_or((count, avail, end, None));
                let restart = count != old_count && avail == old_width;
                if avail != old_width {
                    start = None;
                } else if restart {
                    start = Some((cx.background_executor().now(), old_end));
                }
                let mut frame = Self {
                    restart,
                    progress: 1.,
                    end,
                };
                if let Some((time, from)) = start {
                    let elapsed = cx.background_executor().now().duration_since(time);
                    let fraction = elapsed.as_secs_f32() / 0.16;
                    if fraction < 1. {
                        w.request_animation_frame();
                        frame.progress = 1. - (1. - fraction).powi(3);
                        frame.end = from + (end - from) * frame.progress;
                    } else {
                        start = None;
                    }
                }
                let next = (count, avail, frame.end, start);
                (frame, next)
            })
        })
    }

    fn bounds(&self, id: u64, x: f32, width: f32, w: &mut Window) -> [f32; 2] {
        w.with_global_id(("tab-size", id).into(), |key, w| {
            w.with_element_state(key, |previous, _| {
                let new = [self.end, 0.];
                let (from, last) = previous.unwrap_or((new, new));
                let from = if self.restart { last } else { from };
                let current = if self.progress == 1. {
                    [x, width]
                } else {
                    [
                        from[0] + (x - from[0]) * self.progress,
                        from[1] + (width - from[1]) * self.progress,
                    ]
                };
                (current, (from, current))
            })
        })
    }

    // Only the background recedes into the gap. A closed tab loses its
    // document, label, focus and click handlers immediately.
    fn closing_gap(
        &self,
        left: f32,
        right: f32,
        height: f32,
        t: Theme,
        radius: Pixels,
    ) -> Option<Div> {
        (self.progress < 1. && right - left > 2.).then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(px(TAB_BAR_INSET))
                .w(px(right - left))
                .h(px(height))
                .rounded(radius)
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.panel))
                .opacity(1. - self.progress)
        })
    }
}

fn row() -> Div {
    h_flex().gap_1()
}
fn stack() -> Div {
    v_flex()
}

// The viewer owns IME composition, password masking and search history.
// Only the field frame and sizing are shared with Kit.
pub(crate) fn field(size: ControlSize, focused: bool, cx: &App) -> Div {
    let theme = cx.theme();
    row()
        .input_h(size)
        .input_px(size)
        .rounded(theme.radius)
        .border_1()
        .border_color(if focused { theme.ring } else { theme.input })
        .bg(theme.background)
}

pub(crate) fn motion_enabled(cx: &App) -> bool {
    #[cfg(target_os = "macos")]
    {
        static SUPPORTED: LazyLock<bool> = LazyLock::new(|| {
            objc2_foundation::NSProcessInfo::processInfo()
                .operatingSystemVersion()
                .majorVersion
                >= 26
        });
        *SUPPORTED
            && !cx.reduce_motion()
            && !objc2_app_kit::NSWorkspace::sharedWorkspace()
                .accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cx;
        false
    }
}

// A near-critically damped response. GPUI preserves velocity if the next
// selection arrives before the previous one settles.
pub(crate) fn selection_spring(target: f32) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(2200., 82., 1.))
        .to(target)
        .with_epsilon(0.004)
}

fn keycap(label: &'static str, t: Theme) -> Div {
    row()
        .justify_center()
        .text_size(px(10.))
        .min_w(px(16.))
        .h(px(16.))
        .px(px(3.))
        .rounded_sm()
        .bg(rgb(t.subtle))
        .text_color(rgb(t.muted))
        .border_1()
        .border_color(rgb(t.strong))
        .child(label)
}
fn hint(action: &str) -> &'static str {
    match action {
        "pages" => "T",
        "contents" => "O",
        "previousMatch" => "⇧ Enter  ⇧ F3",
        "nextMatch" => "Enter  F3",
        "cancel" => "Esc",
        "previousPage" => "←  PgUp",
        "nextPage" => "→  PgDn",
        "zoomOut" => "Mod −",
        "zoomIn" => "Mod +",
        "fitWidth" => "V",
        "pageNumber" => "G",
        "open" => "Mod O",
        "submit" => "Enter",
        "openDocuments" => "Ctrl+Tab  Ctrl+Shift+Tab",
        "closeDocument" => "Mod W",
        "red" => "1",
        "green" => "2  ⇧ G",
        "blue" => "3  ⇧ B",
        "yellow" => "4  ⇧ Y",
        "pink" => "5  ⇧ P",
        "black" => "6",
        "white" => "7",
        "lineWidth" => "8  9  0",
        "newTab" => "Mod T",
        "newWindow" => "Mod N",
        "drawingTools" => "A",
        "rotatePages" => "⇧ R",
        "find" => "Mod F",
        "darkMode" => "D",
        "lightPages" => "L",
        "invertImages" => "I",
        "toggleSidebar" => "B",
        "pencil" => "P",
        "rectangle" => "R",
        "circle" => "C",
        "eraser" => "E",
        "highlighter" => "M",
        "undo" => "Mod Z",
        "redo" => "Mod ⇧ Z",
        "underline" => "U",
        "strikethrough" => "S",
        "removeMarkup" => "⇧ ⌫",
        "doneDrawing" => "X",
        "thin" => "8",
        "medium" => "9",
        "thick" => "0",
        _ => "",
    }
}

pub(crate) fn help(name: &str, title: impl std::fmt::Display) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    match hint(name) {
        "" => title.to_string(),
        hint => format!("{title}  {}", hint.replace("Mod", modifier)),
    }
}

fn tooltip(
    name: &'static str,
    title: impl std::fmt::Display,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = help(name, title);
    move |w, cx| Tooltip::new(text.clone()).build(w, cx)
}

fn label_key(name: &'static str) -> &'static str {
    match name {
        "undo" => "menu.undo",
        "redo" => "menu.redo",
        "find" => "findInDocument",
        "open" => "openPdf",
        "submit" => "open",
        _ => name,
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn listen_for_commands(
    receiver: async_channel::Receiver<&'static str>,
    w: &Window,
    cx: &mut Context<Viewer>,
) {
    // Native controls may fire from inside a platform window callback or on
    // the WinUI dispatcher. Always deliver to the originating GPUI window.
    cx.spawn_in(w, async move |viewer, cx| {
        while let Ok(name) = receiver.recv().await {
            if viewer
                .update_in(cx, |v, w, cx| {
                    if v.modal.is_some() {
                        return;
                    }
                    if name != "drawingTools" {
                        v.popup = None;
                    }
                    w.focus(&v.focus, cx);
                    v.commit_number(w, cx);
                    v.command(name, w, cx);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

pub(crate) fn action(
    id: &'static str,
    name: &'static str,
    enabled: bool,
    cx: &mut Context<Viewer>,
) -> Button {
    let title = tr(label_key(name));
    Button::new(id)
        .ghost()
        .accessibility_label(title)
        .tab_stop(enabled)
        .disabled(!enabled)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(name != "drawingTools", |el| el.tooltip(help(name, title)))
        .when(enabled, |el| {
            el.on_click(cx.listener(move |v, _, w, cx| v.command(name, w, cx)))
        })
}

fn hover_state(
    id: ElementId,
    w: &mut Window,
    cx: &mut App,
) -> (bool, impl Fn(&bool, &mut Window, &mut App) + use<>) {
    let state = w.use_keyed_state(id, cx, |_, _| false);
    let hovered = *state.read(cx);
    (hovered, move |over, _, cx| {
        state.update(cx, |value, cx| {
            *value = *over;
            cx.notify();
        });
    })
}

fn icon_action(name: &'static str, enabled: bool, cx: &mut Context<Viewer>) -> Button {
    action(name, name, enabled, cx)
        .size_with(ControlSize::Medium)
        .p_0()
        .flex_shrink_0()
        .when(!enabled, |el| el.opacity(0.4))
}

fn glyph(symbol: &'static str, selected: bool, cx: &App) -> Svg {
    let theme = cx.theme();
    icon(symbol).size(px(17.)).text_color(if selected {
        theme.ring
    } else {
        theme.muted_foreground
    })
}

impl Viewer {
    fn navigation(&self, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab = self.tab();
        let total = tab.info.as_ref().unwrap().pages.len();
        let number = self.number.read(cx).focus_handle.clone();
        let number_focused = number.is_focused(w);
        let nav = |name, symbol, cx: &mut Context<Self>| {
            let selected = name == "fitWidth" && tab.state.fit;
            icon_action(name, self.command_available(name), cx)
                .selected(selected)
                .child(glyph(symbol, selected, cx))
        };
        row()
            .id("navigation")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .rounded(cx.theme().radius_lg)
            .h(px(38.))
            .px(px(4.))
            .bg(rgb(t.panel))
            .border_1()
            .border_color(rgb(t.border))
            .child(nav("previousPage", "chevronLeft", cx))
            .child(
                field(ControlSize::Small, number_focused, cx)
                    .id("page-field")
                    .role(Role::TextInput)
                    .aria_label(tr("pageNumber"))
                    .tooltip(tooltip("pageNumber", tr("pageNumber")))
                    .w(px(36.))
                    .px(px(4.))
                    .text_center()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&number, cx))
                    .child(self.number.clone()),
            )
            .child(div().text_color(rgb(t.muted)).child(format!("/ {total}")))
            .child(nav("nextPage", "chevronRight", cx))
            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(rgb(t.border)))
            .child(nav("zoomOut", "minus", cx))
            .child(
                div()
                    .w(px(40.))
                    .text_size(px(12.))
                    .text_center()
                    .child(format!("{:.0}%", 100. * tab.state.zoom)),
            )
            .child(nav("zoomIn", "plus", cx))
            .child(nav("fitWidth", "fit", cx).toggled(tab.state.fit))
    }

    fn tool_name(&self) -> Option<&'static str> {
        Some(match self.tool? {
            Tool::Draw(Shape::Pencil) => "pencil",
            Tool::Draw(Shape::Circle) => "circle",
            Tool::Draw(Shape::Rectangle) => "rectangle",
            Tool::Erase => "eraser",
        })
    }

    fn drawing_control(&self, button: Button, t: Theme, cx: &mut Context<Self>) -> Div {
        let label = self
            .tool_name()
            .map(|name| tr("activeDrawingTool").replace("{tool}", tr(name)))
            .unwrap_or_else(|| tr("drawingTools").into());
        let control = row().relative().child(
            button
                .track_focus(&self.tools_button)
                .accessibility_label(label.clone())
                .tooltip(help("drawingTools", label)),
        );
        self.with_palette(control, t, cx)
    }

    fn with_palette(&self, control: Div, t: Theme, cx: &mut Context<Self>) -> Div {
        if self.popup.is_none() || self.modal.is_some() {
            return control;
        }
        // Both the toggle and the deferred panel belong to the palette.
        // Outside clicks still reach their target.
        let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let panel = bounds.clone();
        control
            .child(deferred(self.popup(t, cx)))
            .on_children_prepainted(move |children, _, _| {
                panel.set(children.last().copied());
            })
            .on_mouse_down_out(cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                if !bounds.get().is_some_and(|b| b.contains(&e.position)) {
                    v.popup = None;
                    w.focus(&v.focus, cx);
                    cx.notify();
                }
            }))
    }

    fn toolbar(&self, width: f32, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let tab = self.tab();
        let doc = tab.info.is_some();
        let narrow = width <= 800.;
        #[cfg(target_os = "linux")]
        let caption_width = if w.is_fullscreen() {
            0.
        } else {
            caption::width(w)
        };
        #[cfg(not(target_os = "linux"))]
        let caption_width = if w.is_fullscreen() {
            0.
        } else {
            WINDOW_CONTROLS_WIDTH
        };
        let client_caption = caption_width > 0.;
        let padding = if width <= 960. { 12. } else { 16. };
        let left = if cfg!(target_os = "macos") && !w.is_fullscreen() {
            padding + 80.
        } else {
            padding
        };
        let tool = self.tool_name().unwrap_or("pencil");
        let mut control = |name, symbol, selected: bool, enabled: bool, cx: &mut Context<Self>| {
            let icon = glyph(symbol, selected, cx);
            let el = icon_action(name, enabled, cx).selected(selected);
            let el = match name {
                "toggleSidebar" | "find" => el.aria_expanded(selected),
                "drawingTools" => el
                    .aria_expanded(self.popup.is_some())
                    .toggled(self.tool.is_some()),
                "darkMode" | "lightPages" | "invertImages" => el.toggled(selected),
                _ => return el.child(icon),
            };
            if !enabled {
                return el.child(icon);
            }
            // Kit keeps the selected background fixed on hover. Give the
            // glyph feedback without moving the label or the hit target.
            let (hovered, on_hover) =
                hover_state((ElementId::from("toolbar-hover"), name).into(), w, cx);
            let scale = if hovered {
                if selected { 1.14 } else { 1.06 }
            } else {
                1.
            };
            let transform =
                |icon: Svg, s| icon.with_transformation(Transformation::scale(size(s, s)));
            // The Kit tooltip already uses the button's hover listener.
            let surface = row()
                .id("glyph")
                .size_full()
                .justify_center()
                .on_hover(on_hover);
            el.child(if t.motion {
                surface.child(icon.with_spring("scale", selection_spring(scale), transform))
            } else {
                surface.child(transform(icon, scale))
            })
        };
        let color_name = COLORS
            .iter()
            .position(|&c| Some(c) == self.color)
            .map(|i| SWATCHES[i])
            .unwrap_or("noColor");
        let swatch = row()
            .id("color-preview")
            .role(Role::Image)
            .aria_label(tr("toolColor"))
            .aria_description(tr(color_name))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .size(px(32.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(rgb(t.strong))
            .justify_center()
            .bg(rgb(self.color.map_or(t.panel, |color| {
                if self.tool.is_none() && matches!(self.popup, None | Some(Popup::Markup)) {
                    highlight_color(color)
                } else {
                    color
                }
            })))
            .when(self.color.is_none(), |el| {
                el.border_color(rgb(t.border))
                    .child(icon("noColor").text_color(rgb(t.muted)).size(px(24.)))
            });
        let title_width = if narrow {
            width - left - 350. - caption_width
        } else {
            width / 2. - left - 215.
        };
        // Eight icon buttons, seven gaps and clearance from the navigation group.
        let right = padding + 8. * 32. + 7. * 4. + 8. + caption_width;
        let shift = if narrow {
            0.
        } else {
            (right + 158. - width / 2.).max(0.)
        };
        let bar = row()
            .relative()
            .w_full()
            .h(px(self.top - GPUI_TAB_BAR_HEIGHT))
            .flex_shrink_0();
        #[cfg(any(windows, target_os = "linux"))]
        let bar = bar.when(client_caption, |el| el.child(caption::drag_area()));
        let mut bar = bar
            .child(
                row()
                    .absolute()
                    .left(px(left))
                    .top(px(8.))
                    .gap(px(8.))
                    .child(
                        control("toggleSidebar", "panel", doc && tab.state.sidebar, doc, cx)
                            .when(client_caption, |el| el.occlude()),
                    )
                    .when(doc, |el| {
                        el.child(
                            div()
                                .max_w(px((title_width - shift).max(0.)))
                                .truncate()
                                .child(tab.name()),
                        )
                    }),
            )
            .child(
                row()
                    .absolute()
                    .right(px(padding + caption_width))
                    .top(px(8.))
                    .when(client_caption, |el| el.occlude())
                    .when(doc, |el| {
                        el.child(swatch)
                            .child(self.drawing_control(
                                control(
                                    "drawingTools",
                                    tool,
                                    self.popup.is_some() || self.tool.is_some(),
                                    true,
                                    cx,
                                ),
                                t,
                                cx,
                            ))
                            .child(control(
                                "find",
                                "search",
                                tab.state.sidebar && tab.state.panel == "search",
                                true,
                                cx,
                            ))
                            .child(control("rotatePages", "rotate", false, true, cx))
                    })
                    .child(control("darkMode", "moon", self.dark, true, cx))
                    .child(control(
                        "lightPages",
                        "sun",
                        self.dark && !self.dark_paper,
                        self.command_available("lightPages"),
                        cx,
                    ))
                    .child(control(
                        "invertImages",
                        "invert",
                        self.dark_paper && self.invert,
                        self.command_available("invertImages"),
                        cx,
                    ))
                    .child(control("open", "folder", false, true, cx)),
            )
            .when(doc, |el| {
                el.child(
                    row()
                        .absolute()
                        .left(px(-shift))
                        .top(px(if narrow { 48. } else { 5. }))
                        .w_full()
                        .justify_center()
                        .child(
                            self.navigation(t, w, cx)
                                .when(client_caption, |el| el.occlude()),
                        ),
                )
            });
        #[cfg(any(windows, target_os = "linux"))]
        if client_caption {
            bar = bar.child(caption::buttons(t, w, cx));
        }
        if cfg!(target_os = "macos") {
            bar = bar.on_mouse_down(MouseButton::Left, |e, w, _| {
                if e.click_count == 2 {
                    w.zoom_window()
                } else {
                    w.start_window_move()
                }
            });
        }
        bar
    }
    fn tab_bar(
        &mut self,
        width: f32,
        height: f32,
        t: Theme,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab_height = height - TAB_BAR_TRIM;
        let avail = width - TAB_PADDING - TAB_ACTIONS_WIDTH;
        let count = self.tabs.len() as f32;
        let each = ((avail + 4.) / count - 4.).clamp(MIN_TAB_WIDTH, MAX_GPUI_TAB_WIDTH);
        let end = (each + 4.) * count - 4.;
        let max = (end - avail).max(0.);
        let active = self.tab_cursor as f32 * (each + 4.);
        if self.reveal_tab {
            self.tab_offset = self
                .tab_offset
                .clamp((active + each - avail).max(0.), active);
            self.reveal_tab = false;
        }
        self.tab_offset = self.tab_offset.clamp(0., max);
        // A scrolled strip needs its final geometry immediately for reveal
        // and keyboard navigation. At the minimum width the tabs no longer resize.
        let resize =
            (t.motion && max < 0.01).then(|| TabResize::frame(self.tabs.len(), avail, end, w, cx));
        // The plus follows the moving right edge of the last tab. Both
        // actions stay outside the scroll viewport when the strip fills up.
        let strip = if cfg!(any(windows, target_os = "macos")) {
            resize.as_ref().map_or(end, |r| r.end).min(avail)
        } else {
            avail
        };
        let mut tabs = row()
            .id("tabs")
            .role(Role::TabList)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                let len = v.tabs.len();
                let next = match e.keystroke.key.as_str() {
                    "home" => 0,
                    "end" => len - 1,
                    "left" => (v.tab_cursor + len - 1) % len,
                    "right" => (v.tab_cursor + 1) % len,
                    _ => return,
                };
                cx.stop_propagation();
                v.tab_cursor = next;
                v.reveal_tab = true;
                cx.notify();
                w.focus(&v.tab_focus, cx);
            }))
            .aria_label(tr("openDocuments"))
            .w(px(strip))
            .flex_shrink_0()
            .h(px(height - 1.))
            .overflow_hidden()
            .on_scroll(cx.listener(move |v, e: &ScrollEvent, _, cx| {
                let p = e.delta.pixel_delta(px(40.));
                v.tab_offset = (v.tab_offset - f32::from(p.x + p.y)).clamp(0., max);
                // Keep a keyboard stop on the visible strip without activating the tab.
                let first = (v.tab_offset / (each + 4.)).ceil() as usize;
                let last = ((v.tab_offset + avail - each) / (each + 4.)).floor() as usize;
                v.tab_cursor = v
                    .tab_cursor
                    .clamp(first, last.max(first))
                    .min(v.tabs.len() - 1);
                cx.notify();
            }));
        let mut next_left = 0.;
        for (i, tab) in self.tabs.iter().enumerate() {
            let x = (each + 4.) * i as f32 - self.tab_offset;
            if x + each < 0. || x > avail {
                continue;
            }
            let [x, tab_width] = if let Some(resize) = &resize {
                let [left, size] = resize.bounds(tab.strip_id, x, each, w);
                tabs = tabs.children(resize.closing_gap(
                    next_left,
                    left - 4.,
                    tab_height,
                    t,
                    cx.theme().radius,
                ));
                next_left = left + size + 4.;
                [left, size]
            } else {
                [x, each]
            };
            // The previous frame can still receive clicks after another tab closes.
            let id = tab.id;
            let title = tab.name();
            let is_active = i == self.active;
            let close = tr("closeDocument").replace("{name}", &title);
            let item = row()
                .id(("tab", tab.strip_id))
                .role(Role::Tab)
                .aria_selected(is_active)
                .aria_label(title.clone())
                .tooltip(tooltip("openDocuments", title.clone()))
                .absolute()
                .left(px(x))
                .top(px(TAB_BAR_INSET))
                .w(px(tab_width))
                .h(px(tab_height))
                .when(tab_width < MIN_TAB_WIDTH, |el| {
                    el.overflow_hidden().opacity(tab_width / MIN_TAB_WIDTH)
                })
                .when(i == self.tab_cursor, |el| el.track_focus(&self.tab_focus))
                .cursor_pointer()
                .border_color(rgb(t.border))
                .bg(rgb(t.subtle))
                .text_color(rgb(t.muted))
                .when(!t.motion, |el| el.hover(move |s| s.bg(rgb(t.hover))))
                .rounded(cx.theme().radius)
                .border_1()
                .px(px(6.))
                .when(is_active, |el| {
                    el.bg(rgb(t.panel))
                        .border_color(rgb(t.strong))
                        .text_color(rgb(t.text))
                })
                .focus_visible(move |s| s.border_color(rgb(t.accent)))
                .on_click(cx.listener(move |v, _, w, cx| {
                    if let Some(index) = v.tab_index(id) {
                        v.activate(index, w, cx);
                        w.focus(&v.tab_focus, cx);
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .pl(px(24.))
                        .text_center()
                        .child(title),
                )
                .child(
                    Button::new(("close", tab.strip_id))
                        .ghost()
                        .when(is_active, |el| el.tooltip(help("closeDocument", &close)))
                        .accessibility_label(close)
                        .tab_stop(i == self.tab_cursor)
                        .with_size(ControlSize::Small)
                        .p_0()
                        .size(px(22.))
                        .child("×")
                        .on_click(cx.listener(move |v, _, w, cx| {
                            cx.stop_propagation();
                            if let Some(index) = v.tab_index(id) {
                                v.close_tab(index, w, cx);
                            }
                        })),
                );
            tabs = if t.motion {
                let (hovered, on_hover) = hover_state(("tab-hover", tab.strip_id).into(), w, cx);
                let item = item.on_hover(on_hover);
                // One spring crosses from hover through idle to selected.
                let target = if is_active {
                    1.
                } else if hovered {
                    -1.
                } else {
                    0.
                };
                tabs.child(item.with_spring(
                    ("tab-selection", tab.strip_id),
                    selection_spring(target),
                    move |item, position| {
                        let amount = position.clamp(0., 1.);
                        let edge = rgb(t.border).blend(rgb(t.strong).alpha(amount));
                        let fill = rgb(t.subtle)
                            .blend(rgb(t.hover).alpha((-position).clamp(0., 1.)))
                            .blend(rgb(t.panel).alpha(amount));
                        let highlight = if is_active {
                            4. * amount * (1. - amount)
                        } else {
                            0.
                        };
                        item.bg(fill.blend(rgb(t.soft).alpha(highlight)))
                            .border_color(edge.blend(rgb(t.accent).alpha(0.7 * highlight)))
                    },
                ))
            } else {
                tabs.child(item)
            };
        }
        if let Some(resize) = resize {
            tabs = tabs.children(resize.closing_gap(
                next_left,
                resize.end,
                tab_height,
                t,
                cx.theme().radius,
            ));
        }
        row()
            .h(px(height))
            .w_full()
            .flex_shrink_0()
            .pl(px(16.))
            .pr(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(tabs)
            .child(icon_action("newTab", true, cx).child(glyph("plus", false, cx)))
            .child(
                row()
                    .flex_1()
                    .justify_end()
                    .child(icon_action("newWindow", true, cx).child(glyph("window", false, cx))),
            )
    }
}

fn recent_names(tabs: &[crate::storage::SavedTab]) -> (String, String) {
    let names = tabs
        .iter()
        .map(|tab| {
            tab.path
                .file_name()
                .map_or_else(|| tr("document").into(), |s| s.to_string_lossy())
        })
        .collect::<Vec<_>>();
    let title = if names.len() > 3 {
        plural("moreDocuments", names.len() - 3).replace("{names}", &names[..3].join(", "))
    } else {
        names.join(", ")
    };
    (title, names.join("\n"))
}

// Reveal a new keyboard target once, leaving subsequent wheel scrolling alone.
#[track_caller]
fn keyboard_focus_changed(w: &mut Window, cx: &mut App) -> bool {
    let last = w.use_state(cx, |_, _| None);
    let target = w
        .focused(cx)
        .map(|handle| (handle.downgrade(), w.viewport_size()));
    if *last.read(cx) == target {
        return false;
    }
    last.update(cx, |previous, _| *previous = target);
    w.last_input_was_keyboard()
}

impl Viewer {
    fn welcome(&self, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let outer = w.use_state(cx, |_, _| ScrollHandle::new());
        let choose = w.use_state(cx, |_, cx| cx.focus_handle().tab_stop(true));
        let mut focused = choose.read(cx).is_focused(w).then_some(0);
        let mut body = stack()
            .items_center()
            .justify_center()
            .min_h_full()
            .p(px(32.))
            .child(
                row()
                    .size(px(44.))
                    .justify_center()
                    .mb(px(12.))
                    .child(icon("file").size(px(24.)).text_color(rgb(t.muted))),
            )
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb(px(16.))
                    .child(tr("openAPdf")),
            )
            .child(
                action("choose", "open", true, cx)
                    .track_focus(choose.read(cx))
                    .accessibility_label(tr("chooseFile"))
                    .primary()
                    .child(
                        icon("folder")
                            .text_color(cx.theme().button_primary_foreground)
                            .size(px(16.)),
                    )
                    .child(tr("chooseFile")),
            )
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .child(tr("dropHere")),
            );
        let recent = self.store.recent();
        if !recent.is_empty() {
            let mut list = stack()
                .id("recent-windows")
                .track_scroll(&self.recent_scroll)
                .w_full()
                .max_w(px(520.))
                .max_h(px(((self.top + self.view[1]) * 0.4).min(300.)))
                .flex_shrink_0()
                .overflow_y_scroll()
                .mt(px(32.))
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr("previouslyOpenWindows")),
                );
            for (i, saved) in recent.into_iter().enumerate() {
                let (title, names) = recent_names(&saved.tabs);
                let handle = w.use_keyed_state(
                    (ElementId::from("recent"), saved.id.clone()),
                    cx,
                    |_, cx| cx.focus_handle().tab_stop(true),
                );
                if handle.read(cx).is_focused(w) {
                    focused = Some(i + 1); // The list heading is child zero.
                }
                list = list.child(
                    Button::new(handle.read(cx))
                        .track_focus(handle.read(cx))
                        .tab_stop(true)
                        .accessibility_label(title.clone())
                        .tooltip(names)
                        .h_10()
                        .flex_shrink_0()
                        .child(div().w_full().truncate().child(title))
                        .on_click(cx.listener(move |v, _, w, cx| v.restore(saved.clone(), w, cx))),
                );
            }
            body = body.child(list);
        }
        // A short window also scrolls the welcome screen around the list.
        if keyboard_focus_changed(w, cx)
            && let Some(i) = focused
        {
            if i == 0 {
                outer.read(cx).scroll_to_top_of_item(0);
            } else {
                outer.read(cx).scroll_to_bottom();
                self.recent_scroll.scroll_to_item(i);
            }
        }
        div()
            .id("welcome")
            .track_scroll(outer.read(cx))
            .size_full()
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }
    fn popup(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let markup = self.popup == Some(Popup::Markup);
        let mut panel = stack()
            .id("popup")
            .track_scroll(&self.palette_scroll)
            .track_focus(&self.palette_focus)
            .max_h(px((self.top + self.view[1] - 56.).max(60.)))
            .overflow_y_scroll()
            .occlude()
            .absolute()
            .top(px(40.))
            .right_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .bg(rgb(t.panel))
            .rounded(cx.theme().radius_lg)
            .p(px(8.))
            .border_1()
            .border_color(rgb(t.border))
            .shadow(t.panel_shadow())
            .w(px(248.))
            .gap(px(8.));
        let mut tools = row().gap(px(4.)).mb(px(4.));
        for (name, symbol) in [
            ("pencil", "pencil"),
            ("rectangle", "rectangle"),
            ("circle", "circle"),
            ("highlighter", "highlight"),
            ("eraser", "eraser"),
        ] {
            let active = self.tool_name() == Some(name) || (name == "highlighter" && markup);
            let mut dot = div().size(px(8.)).rounded_full();
            if let Some(color) = self.color
                && name != "eraser"
            {
                let color = if name == "highlighter" {
                    highlight_color(color)
                } else {
                    color
                };
                dot = dot.bg(rgb(color)).border_1().border_color(rgb(t.muted));
            }
            tools = tools.child(
                row().flex_1().justify_center().child(
                    action(name, name, true, cx)
                        .p_0()
                        .w(px(36.))
                        .h(px(54.))
                        .selected(active)
                        .when(name == "pencil", |el| el.track_focus(&self.first_tool))
                        .when(name == "highlighter", |el| {
                            el.track_focus(&self.highlighter).aria_expanded(markup)
                        })
                        .when(name != "highlighter", |el| {
                            el.toggled(self.tool_name() == Some(name))
                        })
                        .child(
                            stack()
                                .items_center()
                                .gap_0p5()
                                .child(
                                    icon(symbol)
                                        .text_color(rgb(if active { t.accent } else { t.text }))
                                        .size(px(18.)),
                                )
                                .child(dot)
                                .child(keycap(hint(name), t)),
                        ),
                ),
            );
        }
        panel = panel.child(tools);
        if markup {
            for name in ["underline", "strikethrough", "removeMarkup"] {
                panel = panel.child(
                    action(name, name, true, cx).child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(tr(name))
                            .child(keycap(hint(name), t)),
                    ),
                );
            }
        }
        let edits = self.edits();
        panel = panel.child(
            row()
                .justify_between()
                .child(
                    div()
                        .pl(px(4.))
                        .text_size(px(12.))
                        .text_color(rgb(t.muted))
                        .child(tr("color")),
                )
                .child(
                    row()
                        .child(
                            icon_action("undo", edits.is_some_and(|e| e.can_undo()), cx)
                                .child(glyph("undo", false, cx))
                                .when(edits.is_some_and(|e| e.can_undo()), |el| {
                                    el.track_focus(&self.undo_button)
                                })
                                .size(px(24.)),
                        )
                        .child(
                            icon_action("redo", edits.is_some_and(|e| e.can_redo()), cx)
                                .child(glyph("redo", false, cx))
                                .when(edits.is_some_and(|e| e.can_redo()), |el| {
                                    el.track_focus(&self.redo_button)
                                })
                                .size(px(24.)),
                        ),
                ),
        );
        let mut colors = row().justify_center();
        for (i, name) in SWATCHES.iter().enumerate() {
            let color = COLORS[i];
            colors = colors.child(
                stack()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        action(name, name, true, cx)
                            .track_focus(&self.swatches[i])
                            .toggled(self.color == Some(color))
                            .with_size(ControlSize::Small)
                            .p_0()
                            .size_6()
                            .rounded(px(12.))
                            .when(self.color == Some(color), |el| {
                                el.border_2().border_color(cx.theme().ring)
                            })
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .bg(rgb(if markup {
                                        highlight_color(color)
                                    } else {
                                        color
                                    }))
                                    .border_1()
                                    .border_color(rgb(t.strong)),
                            ),
                    )
                    .child(keycap(["1", "2", "3", "4", "5", "6", "7"][i], t)),
            );
        }
        panel = panel.child(
            colors.child(
                icon_action("resetColor", true, cx)
                    .child(glyph("noColor", false, cx))
                    .with_size(ControlSize::Small)
                    .size_6()
                    .mb(px(18.)),
            ),
        );
        if !markup {
            panel = panel.child(
                row()
                    .justify_between()
                    .text_color(rgb(t.muted))
                    .text_size(px(12.))
                    .px(px(4.))
                    .child(tr("lineWidth"))
                    .child(row().children(["8", "9", "0"].into_iter().map(|n| keycap(n, t)))),
            );
            if self.popup == Some(Popup::Width) {
                for (i, name) in WIDTHS.into_iter().enumerate() {
                    panel = panel.child(
                        action(name, name, true, cx)
                            .track_focus(&self.widths[i])
                            .with_size(ControlSize::Small)
                            .h_7()
                            .label(tr(name)),
                    );
                }
            } else {
                let name = if self.width == 2. {
                    "thin"
                } else if self.width == 4. {
                    "medium"
                } else {
                    "thick"
                };
                panel = panel.child(
                    action("lineWidth", "lineWidth", true, cx)
                        .track_focus(&self.width_button)
                        .mx_1()
                        .with_variant(ButtonVariant::Default)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(tr(name))
                                .child(icon("chevrons").size(px(12.)).text_color(rgb(t.text))),
                        ),
                );
            }
            panel = panel.child(
                action("doneDrawing", "doneDrawing", true, cx)
                    .track_focus(&self.done_tool)
                    .mt_1()
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(tr("doneDrawing"))
                            .child(keycap("X", t)),
                    ),
            );
        }
        if t.motion {
            panel
                .with_animation(
                    "palette-appear",
                    Animation::new(Duration::from_millis(145)).with_easing(ease_out_quint()),
                    |panel, progress| {
                        panel
                            .top(px(35. + 5. * progress))
                            .opacity(0.82 + 0.18 * progress)
                    },
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
    fn dialog(&self, t: Theme, wrong: bool, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        row()
            .id("prompt")
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_pinch(|_, _, cx| cx.stop_propagation())
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., 0.45))
            .justify_center()
            .child(
                stack()
                    .w(px(360.))
                    .p(px(24.))
                    .rounded(cx.theme().radius_lg)
                    .bg(rgb(t.panel))
                    .border_1()
                    .border_color(rgb(t.border))
                    .shadow(shadow(8., 28., 0.18))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .mb(px(8.))
                            .child(tr("passwordRequired")),
                    )
                    .child(
                        div()
                            .text_color(rgb(t.muted))
                            .mb(px(16.))
                            .child(tr(if wrong {
                                "incorrectPassword"
                            } else {
                                "enterPassword"
                            })),
                    )
                    .child(div().mb(px(6.)).child(tr("password")))
                    .child(
                        field(
                            ControlSize::Medium,
                            self.password.read(cx).focus_handle.is_focused(w),
                            cx,
                        )
                        .id("password-field")
                        .role(Role::TextInput)
                        .aria_label(tr("password"))
                        .child(self.password.clone()),
                    )
                    .child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(20.))
                            .child(
                                action("cancel", "cancel", true, cx)
                                    .track_focus(&self.cancel_focus)
                                    .with_variant(ButtonVariant::Default)
                                    .label(tr("cancel")),
                            )
                            .child(
                                action("submit", "submit", true, cx)
                                    .track_focus(&self.submit_focus)
                                    .primary()
                                    .label(tr("open")),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = w.viewport_size();
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        let t = Theme {
            motion: motion_enabled(cx),
            ..Theme::new(self.dark)
        };
        // A hidden Win32 window initially reports CW_USEDEFAULT for its size.
        // Leave the document and tab positions alone until a tab can fit.
        if width < TAB_PADDING + TAB_ACTIONS_WIDTH + MIN_TAB_WIDTH || height <= 0. {
            return stack().id("root").size_full().bg(rgb(t.viewer));
        }
        if self.view[0] + self.side != width {
            if !self.tab_focus.is_focused(w) {
                self.tab_cursor = self.active;
            }
            self.reveal_tab = true;
        }
        #[cfg(target_os = "macos")]
        let native_height = self.native_toolbar.as_ref().and_then(|bar| bar.height(w));
        #[cfg(windows)]
        let native_height = self.native_toolbar.as_ref().map(|_| winui::height(self, w));
        #[cfg(not(any(windows, target_os = "macos")))]
        let native_height: Option<f32> = None;
        let tab_bar_height = if cfg!(target_os = "macos") && native_height.is_some() {
            32. + TAB_BAR_TRIM
        } else {
            GPUI_TAB_BAR_HEIGHT
        };
        let toolbar_height =
            native_height.unwrap_or(if width <= 800. && self.tab().info.is_some() {
                94.
            } else {
                48.
            });
        self.top = toolbar_height + tab_bar_height;
        self.side = if self.tab().info.is_none() || !self.tab().state.sidebar {
            0.
        } else if width <= 960. {
            200.
        } else {
            224.
        };
        self.view = [(width - self.side).max(1.), (height - self.top).max(1.)];
        if self.popup.is_none() {
            self.palette_scroll.set_offset(Point::default());
        } else if keyboard_focus_changed(w, cx) {
            if self.done_tool.is_focused(w) || self.widths.iter().any(|f| f.is_focused(w)) {
                self.palette_scroll.scroll_to_bottom();
            } else {
                self.palette_scroll.set_offset(Point::default());
            }
        }
        let mut root = stack()
            .id("root")
            .relative()
            .size_full()
            .overflow_hidden()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(rgb(t.text))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key));
        // GPUI converts file entry into a drag and submission into a left
        // mouse-up. Neither a keyboard shortcut nor a palette should require
        // the root element to be hovered for a window-level drop.
        let files = w.use_state(cx, |_, _| Vec::new());
        let entered = files.clone();
        let exited = files.clone();
        let submit = cx.listener(move |v, _: &MouseUpEvent, w, cx| {
            if files.read(cx).is_empty() || !cx.stop_active_drag(w) {
                return;
            }
            cx.stop_propagation();
            let paths = files.update(cx, |files, _| std::mem::take(files));
            // The window's open queue waits for any pending password prompt.
            v.open_paths(paths, w, cx);
        });
        root = root
            .on_drag_move(move |event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let paths = event.drag(cx).paths();
                if paths != entered.read(cx).as_slice() {
                    let paths = paths.to_vec();
                    entered.update(cx, |files, _| *files = paths);
                }
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        w.on_mouse_event(move |e: &FileDropEvent, phase, _, cx| {
                            if phase.capture()
                                && matches!(e, FileDropEvent::Exited | FileDropEvent::Ended)
                            {
                                exited.update(cx, |files, _| files.clear());
                            }
                        });
                        w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                            if phase.capture()
                                && e.button == MouseButton::Left
                                && bounds.contains(&e.position)
                            {
                                submit(e, w, cx);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            );
        {
            if native_height.is_some() {
                #[cfg(windows)]
                {
                    root = root.child(winui::caption(self, t, w, cx));
                }
                #[cfg(target_os = "macos")]
                {
                    root = root.child(
                        div()
                            .flex_shrink_0()
                            .h(px(toolbar_height))
                            .bg(rgb(t.viewer)),
                    );
                }
            } else {
                root = root.child(self.toolbar(width, t, w, cx).bg(t.toolbar_surface()));
            }
            root = root.child(
                self.tab_bar(width, tab_bar_height, t, w, cx)
                    .bg(rgb(t.viewer)),
            );
            let (side, view) = (self.side, self.view);
            let mut content = row().w_full().h(px(view[1])).gap(px(0.)).overflow_hidden();
            if self.tab().info.is_some() {
                let pages = self.pages(t, w, cx);
                if side > 0. {
                    content = content.child(self.sidebar(side, view[1], t, w, cx));
                }
                content = content.child(pages);
            } else {
                // Fill the complete New Tab viewport, including the area
                // outside its scrollable body. Only the toolbar uses acrylic.
                content = content.bg(rgb(t.viewer)).child(self.welcome(t, w, cx));
            }
            root = root.child(content);
        }
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(bar) = &self.native_toolbar {
            // Page layout can change both the current page and fit-width zoom.
            bar.update(self, w);
        }
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(top) = native_height
            && self.modal.is_none()
            && let Some(info) = &self.tab().info
        {
            if self.popup.is_some() {
                #[cfg(windows)]
                let right =
                    (width - self.native_toolbar.as_ref().unwrap().center("drawingTools") - 124.)
                        .max(12.);
                #[cfg(target_os = "macos")]
                let right = 12.;
                let anchor = div().absolute().top(px(top - 36.)).right(px(right));
                root = root.child(self.with_palette(anchor, t, cx));
            } else if self.number.read(cx).focus_handle.is_focused(w) {
                let page_input = row()
                    .id("page-field")
                    .role(Role::TextInput)
                    .aria_label(tr("pageNumber"))
                    .occlude()
                    .p(px(8.))
                    .gap(px(8.))
                    .bg(rgb(t.panel))
                    .rounded(cx.theme().radius_lg)
                    .shadow(t.panel_shadow())
                    .on_mouse_down_out(cx.listener(|v, _, w, cx| w.focus(&v.focus, cx)))
                    .child(tr("pageNumber"))
                    .child(
                        field(ControlSize::Small, true, cx)
                            .w(px(52.))
                            .px_1()
                            .child(self.number.clone()),
                    )
                    .child(format!("/ {}", info.pages.len()));
                #[cfg(windows)]
                let shift = self.native_toolbar.as_ref().unwrap().center("pageNumber") - width / 2.;
                #[cfg(target_os = "macos")]
                let shift = 0.;
                root = root.child(
                    row()
                        .absolute()
                        .top(px(top + 4.))
                        .left(px(shift))
                        .w_full()
                        .justify_center()
                        .child(page_input),
                );
            }
        }
        #[cfg(target_os = "linux")]
        if !w.is_fullscreen()
            && !w.is_maximized()
            && let Decorations::Client { tiling } = w.window_decorations()
        {
            root = root.children(caption::resize_edges(tiling));
        }
        if let Some(wrong) = self.modal {
            root = root.child(self.dialog(t, wrong, w, cx));
        }
        if cx.has_active_drag() {
            root = root.child(
                row()
                    .absolute()
                    .inset_0()
                    .bg(hsla(0., 0., 0., 0.65))
                    .justify_center()
                    .child(
                        stack()
                            .items_center()
                            .min_w(px(250.))
                            .gap(px(10.))
                            .p(px(24.))
                            .bg(rgb(t.panel))
                            .rounded(cx.theme().radius_lg)
                            .border_1()
                            .border_color(rgb(t.border))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon("file").size(px(28.)).text_color(rgb(t.text)))
                            .child(tr("dropToOpen")),
                    ),
            );
        }
        if let Some(message) = &self.toast {
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(20.))
                    .w_full()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px((width * 0.9).min(500.)))
                            .rounded(cx.theme().radius_lg)
                            .px(px(14.))
                            .py(px(10.))
                            .border_1()
                            .border_color(rgb(t.border))
                            .bg(rgb(t.panel))
                            .shadow(shadow(2., 8., 0.12))
                            .child(message.clone()),
                    ),
            );
        }
        self.test_frame(w, cx);
        menus::bind(root, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{plural, recent_names};
    use crate::storage::SavedTab;

    #[test]
    fn recent_labels_preview_three_documents_and_describe_all_of_them() {
        let tabs = ["A.pdf", "B.pdf", "C.pdf", "D.pdf"].map(|name| SavedTab {
            path: std::path::Path::new("folder").join(name),
            ..Default::default()
        });
        assert_eq!(recent_names(&tabs[..3]).0, "A.pdf, B.pdf, C.pdf");
        let (title, names) = recent_names(&tabs);
        assert_eq!(
            title,
            plural("moreDocuments", 1).replace("{names}", "A.pdf, B.pdf, C.pdf")
        );
        assert_eq!(names, "A.pdf\nB.pdf\nC.pdf\nD.pdf");
    }
}
