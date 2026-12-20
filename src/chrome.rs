#[cfg(any(windows, target_os = "linux"))]
mod caption;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod prompt;

use crate::{
    annotations::{COLORS, Shape, highlight_color},
    controls::{SWATCHES, WIDTHS},
    i18n::{plural, tr},
    icons::icon,
    menus,
    viewer::{Popup, Tool, Viewer},
};
use gpui::{prelude::*, *};
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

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

    pub fn control_shadow(self) -> Vec<BoxShadow> {
        shadow(1., 2., if self.dark { 0.12 } else { 0.05 })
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

const TAB_ACTIONS_WIDTH: f32 = 108.;
const MIN_TAB_WIDTH: f32 = 120.;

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
                        // The legacy strip can be shorter than the window.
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
    fn closing_gap(&self, left: f32, right: f32, t: Theme) -> Option<Div> {
        (self.progress < 1. && right - left > 2.).then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(px(4.))
                .w(px(right - left))
                .h(px(32.))
                .when(*ADAPTIVE, |el| el.rounded_full().border_1())
                .when(!*ADAPTIVE, |el| el.rounded(px(8.)).border_2())
                .border_color(rgb(t.border))
                .bg(rgb(t.panel))
                .opacity(1. - self.progress)
        })
    }
}

static ADAPTIVE: LazyLock<bool> = LazyLock::new(|| {
    if !cfg!(target_os = "macos") {
        return false;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(base) = exe.parent().and_then(|d| d.parent())
        && base.join("Info.plist").is_file()
    {
        return base.join("Resources/Assets.car").is_file();
    }
    true
});

fn row() -> Div {
    div().flex().flex_row().items_center().gap(px(4.))
}
fn stack() -> Div {
    div().flex().flex_col()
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
        .rounded_full()
        .bg(rgb(t.subtle))
        .text_color(rgb(t.muted))
        .border_1()
        .border_color(rgb(t.strong))
        .child(label)
}
struct Tip(String, Theme);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.1;
        let tip = div()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(t.border))
            .shadow(t.panel_shadow())
            .bg(rgb(t.panel))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .text_color(rgb(t.text))
            .child(self.0.clone());
        if motion_enabled(cx) {
            tip.with_animation(
                "tooltip-appear",
                Animation::new(Duration::from_millis(90)).with_easing(ease_out_quint()),
                |tip, progress| tip.opacity(0.7 + 0.3 * progress),
            )
            .into_any_element()
        } else {
            tip.into_any_element()
        }
    }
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

pub(crate) fn tooltip(
    name: &'static str,
    title: impl std::fmt::Display,
    t: Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let help = format!(
        "{}  {}",
        title,
        hint(name).replace(
            "Mod",
            if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            }
        )
    );
    move |_, cx| cx.new(|_| Tip(help.clone(), t)).into()
}

pub(crate) fn action(
    id: &'static str,
    name: &'static str,
    t: Theme,
    enabled: bool,
    w: &mut Window,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    control(id, name, t, enabled, w, cx).0
}

#[derive(Default)]
struct ButtonState {
    hovered: bool,
    released: Option<Instant>,
}

fn track_hover(
    el: Stateful<Div>,
    id: impl Into<ElementId>,
    w: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, Entity<ButtonState>) {
    let state = w.use_keyed_state(id, cx, |_, _| ButtonState::default());
    let hover = state.clone();
    let el = el.on_hover(move |over, _, cx| {
        hover.update(cx, |state, cx| {
            state.hovered = *over;
            cx.notify();
        });
    });
    (el, state)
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

fn control(
    id: &'static str,
    name: &'static str,
    t: Theme,
    enabled: bool,
    w: &mut Window,
    cx: &mut Context<Viewer>,
) -> (Stateful<Div>, f32) {
    let title = tr(label_key(name));
    let el = row()
        .id(id)
        .role(Role::Button)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .aria_label(title)
        .justify_center()
        .border_1()
        .border_color(transparent_black())
        .rounded(px(12.))
        .text_color(rgb(t.text))
        .when(name != "drawingTools", |el| {
            el.tooltip(tooltip(name, title, t))
        });
    if !enabled {
        return (el.opacity(0.4).cursor_default(), 1.);
    }
    let el = el
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .active(move |el| el.bg(rgb(t.active)))
        .focus_visible(move |s| s.border_color(rgb(t.accent)))
        .on_click(cx.listener(move |v, _, w, cx| v.command(name, w, cx)));
    if SWATCHES.contains(&name) {
        return (el.hover(move |s| s.border_color(rgb(t.text))), 1.);
    }
    if !t.motion {
        return (el.hover(move |s| s.bg(rgb(t.hover))), 1.);
    }

    let (el, state) = track_hover(el, (ElementId::from("button"), id), w, cx);
    let hovered = state.read(cx).hovered;
    // A quick click can start and finish between display frames. Give
    // activation its own short release without waiting to run the command.
    let mut press = 0.;
    if let Some(start) = state.read(cx).released {
        let elapsed = cx.background_executor().now().duration_since(start);
        let progress = elapsed.as_secs_f32() / 0.14;
        if progress < 1. {
            press = (1. - progress).powi(3);
            w.request_animation_frame();
        }
    }
    let el = el
        .on_click(move |_, _, cx| {
            state.update(cx, |state, cx| {
                state.released = Some(cx.background_executor().now());
                cx.notify();
            });
        })
        .child(div().absolute().rounded_full().with_spring(
            "button-highlight",
            selection_spring(f32::from(hovered)),
            move |layer, amount| {
                let amount = amount.clamp(0., 1.);
                layer.inset(px(3. * (1. - amount) + press)).bg(rgb(t.hover)
                    .blend(rgb(t.accent).alpha(0.23 * press))
                    .alpha((0.72 * amount + press).min(1.)))
            },
        ));
    (el, 1. - 0.19 * press)
}

fn button(
    name: &'static str,
    symbol: &'static str,
    t: Theme,
    selected: bool,
    enabled: bool,
    w: &mut Window,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    let (control, scale) = control(name, name, t, enabled, w, cx);
    let control = control.size(px(32.)).flex_shrink_0().rounded_full();
    let glyph = icon(symbol).size(px(18.)).flex_shrink_0();
    let tint = if name == "open" { t.text } else { t.muted };
    let target = f32::from(selected);
    let paint = move |glyph: Svg, amount: f32| {
        // Transform the SVG in the renderer so the hit target and labels never move.
        let scale = scale.min(1. - 0.16 * (target - amount).abs());
        glyph
            .text_color(rgb(tint).blend(rgb(t.accent).alpha(amount.clamp(0., 1.))))
            .when(scale != 1., |icon| {
                icon.with_transformation(Transformation::scale(size(scale, scale)))
            })
    };
    if t.motion && enabled {
        control.child(glyph.with_spring("selection", selection_spring(target), paint))
    } else {
        control.child(paint(glyph, target))
    }
}

impl Viewer {
    fn navigation(&self, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab = self.tab();
        let total = tab.info.as_ref().unwrap().pages.len();
        let number = self.number.read(cx).focus_handle.clone();
        let number_focused = number.is_focused(w);
        let mut nav = |name, symbol, cx: &mut Context<Self>| {
            button(
                name,
                symbol,
                t,
                name == "fitWidth" && tab.state.fit,
                self.navigation_available(name),
                w,
                cx,
            )
            .text_color(rgb(t.muted))
        };
        row()
            .id("navigation")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .rounded_full()
            .h(px(38.))
            .px(px(4.))
            .bg(rgb(t.panel))
            .border_1()
            .border_color(rgb(t.border))
            .shadow(t.control_shadow())
            .child(nav("previousPage", "chevronLeft", cx))
            .child(
                row()
                    .id("page-field")
                    .role(Role::TextInput)
                    .aria_label(tr("pageNumber"))
                    .tooltip(tooltip("pageNumber", tr("pageNumber"), t))
                    .w(px(36.))
                    .px(px(4.))
                    .h(px(28.))
                    .text_center()
                    .rounded_full()
                    .when(number_focused, |el| {
                        el.border_1().border_color(rgb(t.accent))
                    })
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
            .child(
                nav("fitWidth", "fit", cx)
                    .aria_toggled(tab.state.fit.into())
                    .when(tab.state.fit, |el| {
                        el.bg(rgb(t.soft))
                            .border_color(rgb(t.strong))
                            .text_color(rgb(t.accent))
                    }),
            )
    }
    fn tool_name(&self) -> Option<&'static str> {
        Some(match self.tool? {
            Tool::Draw(Shape::Pencil) => "pencil",
            Tool::Draw(Shape::Circle) => "circle",
            Tool::Draw(Shape::Rectangle) => "rectangle",
            Tool::Erase => "eraser",
        })
    }

    fn drawing_control(
        &self,
        button: Stateful<Div>,
        t: Theme,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = self
            .tool_name()
            .map(|name| tr("activeDrawingTool").replace("{tool}", tr(name)))
            .unwrap_or_else(|| tr("drawingTools").into());
        let control = row().relative().child(
            button
                .track_focus(&self.tools_button)
                .aria_label(label.clone())
                .tooltip(tooltip("drawingTools", label, t)),
        );
        self.with_palette(control, t, w, cx)
    }

    fn with_palette(&self, control: Div, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.popup.is_none() || self.modal.is_some() {
            return control;
        }
        // Both the toggle and the deferred panel belong to the palette.
        // Outside clicks still reach their target.
        let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let panel = bounds.clone();
        control
            .child(deferred(self.popup(t, w, cx)))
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
        let control = |name,
                       symbol,
                       selected: bool,
                       enabled: bool,
                       w: &mut Window,
                       cx: &mut Context<Self>| {
            button(name, symbol, t, selected, enabled, w, cx)
                .map(|el| match name {
                    "toggleSidebar" | "find" => el.aria_expanded(selected),
                    "drawingTools" => el
                        .aria_expanded(self.popup.is_some())
                        .aria_toggled(self.tool.is_some().into()),
                    "darkMode" | "lightPages" | "invertImages" => el.aria_toggled(selected.into()),
                    _ => el,
                })
                .shadow(t.control_shadow())
                .border_color(rgb(t.border))
                .bg(rgb(t.panel))
                .text_color(rgb(t.muted))
                .when(selected, |el| {
                    el.bg(rgb(t.soft))
                        .text_color(rgb(t.accent))
                        .border_color(rgb(t.strong))
                })
        };
        let open = control("open", "folder", false, true, w, cx)
            .text_color(rgb(t.text))
            .border_color(rgb(t.strong))
            .when(width > 960., |el| {
                el.w_auto().px(px(12.)).gap(px(8.)).child(tr("open"))
            });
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
                el.shadow(t.control_shadow())
                    .border_color(rgb(t.border))
                    .child(icon("noColor").text_color(rgb(t.muted)).size(px(24.)))
            });
        let title_width = if narrow {
            width - left - 350. - caption_width
        } else {
            width / 2. - left - 215.
        };
        // Leave room for the localized Open button on mid-sized windows.
        let right = (if width <= 960. { 304. } else { 386. }) + caption_width;
        let shift = if narrow {
            0.
        } else {
            (right + 158. - width / 2.).max(0.)
        };
        let bar = row()
            .relative()
            .w_full()
            .h(px(self.top - 41.))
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
                        control(
                            "toggleSidebar",
                            "panel",
                            doc && tab.state.sidebar,
                            doc,
                            w,
                            cx,
                        )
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
                                    w,
                                    cx,
                                ),
                                t,
                                w,
                                cx,
                            ))
                            .child(control(
                                "find",
                                "search",
                                tab.state.sidebar && tab.state.panel == "search",
                                true,
                                w,
                                cx,
                            ))
                            .child(control("rotatePages", "rotate", false, true, w, cx))
                    })
                    .child(control("darkMode", "moon", self.dark, true, w, cx))
                    .child(control(
                        "lightPages",
                        "sun",
                        self.dark && !self.dark_paper,
                        self.dark,
                        w,
                        cx,
                    ))
                    .child(control(
                        "invertImages",
                        "invert",
                        self.dark_paper && self.invert,
                        self.dark_paper,
                        w,
                        cx,
                    ))
                    .child(open),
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
    fn tab_bar(&mut self, width: f32, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let avail = width - TAB_ACTIONS_WIDTH;
        let count = self.tabs.len() as f32;
        let each = ((avail + 4.) / count - 4.).clamp(
            if *ADAPTIVE { 80. } else { MIN_TAB_WIDTH },
            if *ADAPTIVE { width } else { 200. },
        );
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
            .w(px(avail))
            .h(px(40.))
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
                tabs = tabs.children(resize.closing_gap(next_left, left - 4., t));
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
                .tooltip(tooltip("openDocuments", title.clone(), t))
                .absolute()
                .left(px(x))
                .top(px(4.))
                .w(px(tab_width))
                .h(px(32.))
                .when(tab_width < 80., |el| {
                    el.overflow_hidden().opacity(tab_width / 80.)
                })
                .when(i == self.tab_cursor, |el| el.track_focus(&self.tab_focus))
                .cursor_pointer()
                .border_color(rgb(t.border))
                .bg(rgb(t.subtle))
                .text_color(rgb(t.muted))
                .when(!t.motion, |el| el.hover(move |s| s.bg(rgb(t.hover))))
                .when(*ADAPTIVE, |el| el.rounded_full().border_1().px(px(6.)))
                .when(!*ADAPTIVE, |el| el.rounded(px(8.)).border_2().px(px(4.)))
                .when(is_active, |el| {
                    el.bg(rgb(t.panel))
                        .border_color(rgb(t.strong))
                        .text_color(rgb(t.text))
                        .shadow(t.control_shadow())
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
                        .pl(px(if *ADAPTIVE { 24. } else { 8. }))
                        .when(*ADAPTIVE, |el| el.text_center())
                        .child(title),
                )
                .child(
                    row()
                        .id(("close", tab.strip_id))
                        .when(is_active, |el| {
                            el.tooltip(tooltip("closeDocument", close.clone(), t))
                        })
                        .aria_label(close)
                        .focusable()
                        .tab_stop(i == self.tab_cursor)
                        .focus_visible(move |s| s.bg(rgb(t.soft)).text_color(rgb(t.accent)))
                        .role(Role::Button)
                        .size(px(22.))
                        .justify_center()
                        .rounded_full()
                        .hover(move |s| s.bg(rgb(t.hover)))
                        .text_color(rgb(t.muted))
                        .child("×")
                        .on_click(cx.listener(move |v, _, w, cx| {
                            cx.stop_propagation();
                            if let Some(index) = v.tab_index(id) {
                                v.close_tab(index, w, cx);
                            }
                        })),
                );
            tabs = if t.motion {
                let (item, state) = track_hover(item, ("tab-hover", tab.strip_id), w, cx);
                // One spring crosses from hover through idle to selected.
                let target = if is_active {
                    1.
                } else if state.read(cx).hovered {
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
            tabs = tabs.children(resize.closing_gap(next_left, resize.end, t));
        }
        row()
            .h(px(41.))
            .w_full()
            .flex_shrink_0()
            .pl(px(16.))
            .pr(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(tabs)
            .child(button("newTab", "plus", t, false, true, w, cx).text_color(rgb(t.muted)))
            .child(button("newWindow", "window", t, false, true, w, cx).text_color(rgb(t.muted)))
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
                action("choose", "open", t, true, w, cx)
                    .track_focus(choose.read(cx))
                    .aria_label(tr("chooseFile"))
                    .h(px(32.))
                    .px(px(12.))
                    .rounded_full()
                    .bg(rgb(t.panel))
                    .border_color(rgb(t.strong))
                    .shadow(t.control_shadow())
                    .gap(px(8.))
                    .child(icon("folder").text_color(rgb(t.text)).size(px(16.)))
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
                    row()
                        .id(handle.read(cx))
                        .track_focus(handle.read(cx))
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label(title.clone())
                        .aria_description(names.clone())
                        .tooltip(move |_, cx| cx.new(|_| Tip(names.clone(), t)).into())
                        .rounded(px(12.))
                        .px(px(12.))
                        .gap(px(8.))
                        .h(px(40.))
                        .flex_shrink_0()
                        .border_1()
                        .border_color(rgb(t.border))
                        .hover(move |s| s.bg(rgb(t.hover)))
                        .focus_visible(move |s| s.border_color(rgb(t.accent)))
                        .child(div().truncate().child(title))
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
    fn popup(&self, t: Theme, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
            .rounded(px(20.))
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
                    action(name, name, t, true, w, cx)
                        .flex_col()
                        .w(px(36.))
                        .h(px(54.))
                        .gap(px(2.))
                        .when(name == "pencil", |el| el.track_focus(&self.first_tool))
                        .when(name == "highlighter", |el| {
                            el.track_focus(&self.highlighter).aria_expanded(markup)
                        })
                        .when(name != "highlighter", |el| {
                            el.aria_toggled((self.tool_name() == Some(name)).into())
                        })
                        .when(active, |el| el.bg(rgb(t.soft)))
                        .child(
                            icon(symbol)
                                .text_color(rgb(if active { t.accent } else { t.text }))
                                .size(px(18.)),
                        )
                        .child(dot)
                        .child(keycap(hint(name), t)),
                ),
            );
        }
        panel = panel.child(tools);
        if markup {
            for name in ["underline", "strikethrough", "removeMarkup"] {
                panel = panel.child(
                    action(name, name, t, true, w, cx)
                        .justify_between()
                        .px(px(8.))
                        .h(px(32.))
                        .child(tr(name))
                        .child(keycap(hint(name), t)),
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
                            button(
                                "undo",
                                "undo",
                                t,
                                false,
                                edits.is_some_and(|e| e.can_undo()),
                                w,
                                cx,
                            )
                            .when(edits.is_some_and(|e| e.can_undo()), |el| {
                                el.track_focus(&self.undo_button)
                            })
                            .size(px(24.)),
                        )
                        .child(
                            button(
                                "redo",
                                "redo",
                                t,
                                false,
                                edits.is_some_and(|e| e.can_redo()),
                                w,
                                cx,
                            )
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
                        action(name, name, t, true, w, cx)
                            .track_focus(&self.swatches[i])
                            .aria_toggled((self.color == Some(color)).into())
                            .size(px(24.))
                            .rounded_full()
                            .bg(rgb(if markup {
                                highlight_color(color)
                            } else {
                                color
                            }))
                            .border_color(rgb(t.strong))
                            .when(self.color == Some(color), |el| {
                                let ring = div()
                                    .absolute()
                                    .inset(px(-4.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(rgb(t.accent));
                                if t.motion {
                                    el.child(
                                        ring.with_animation(
                                            "swatch-ring",
                                            Animation::new(Duration::from_millis(130))
                                                .with_easing(ease_out_quint()),
                                            |ring, p| {
                                                ring.inset(px(-1. - 3. * p))
                                                    .opacity(0.55 + 0.45 * p)
                                            },
                                        ),
                                    )
                                } else {
                                    el.child(ring)
                                }
                            }),
                    )
                    .child(keycap(["1", "2", "3", "4", "5", "6", "7"][i], t)),
            );
        }
        panel = panel.child(
            colors.child(
                button("resetColor", "noColor", t, false, true, w, cx)
                    .size(px(24.))
                    .border_color(rgb(t.strong))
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
                        action(name, name, t, true, w, cx)
                            .track_focus(&self.widths[i])
                            .h(px(28.))
                            .child(tr(name)),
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
                    action("lineWidth", "lineWidth", t, true, w, cx)
                        .track_focus(&self.width_button)
                        .mx(px(4.))
                        .justify_between()
                        .h(px(32.))
                        .rounded(px(6.))
                        .px(px(8.))
                        .border_color(rgb(t.border))
                        .child(tr(name))
                        .child(icon("chevrons").size(px(12.)).text_color(rgb(t.text))),
                );
            }
            panel = panel.child(
                action("doneDrawing", "doneDrawing", t, true, w, cx)
                    .track_focus(&self.done_tool)
                    .mt(px(4.))
                    .h(px(33.))
                    .border_0()
                    .border_t_1()
                    .border_color(rgb(t.border))
                    .px(px(8.))
                    .justify_between()
                    .child(tr("doneDrawing"))
                    .child(keycap("X", t)),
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
                    .rounded(px(20.))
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
                        row()
                            .id("password-field")
                            .role(Role::TextInput)
                            .aria_label(tr("password"))
                            .h(px(34.))
                            .px(px(12.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(
                                if self.password.read(cx).focus_handle.is_focused(w) {
                                    t.accent
                                } else {
                                    t.border
                                },
                            ))
                            .child(self.password.clone()),
                    )
                    .child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(20.))
                            .child(
                                action("cancel", "cancel", t, true, w, cx)
                                    .track_focus(&self.cancel_focus)
                                    .bg(rgb(t.panel))
                                    .rounded_full()
                                    .shadow(t.control_shadow())
                                    .border_color(rgb(t.strong))
                                    .h(px(32.))
                                    .px(px(12.))
                                    .child(tr("cancel")),
                            )
                            .child(
                                action("submit", "submit", t, true, w, cx)
                                    .track_focus(&self.submit_focus)
                                    .bg(rgb(t.panel))
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded_full()
                                    .shadow(t.control_shadow())
                                    .border_color(rgb(t.strong))
                                    .child(tr("open")),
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
        if width < TAB_ACTIONS_WIDTH + MIN_TAB_WIDTH || height <= 0. {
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
        #[cfg(not(target_os = "macos"))]
        let native_height: Option<f32> = None;
        let show_tabs = native_height.is_none() || self.tabs.len() > 1;
        let toolbar_height =
            native_height.unwrap_or(if width <= 800. && self.tab().info.is_some() {
                94.
            } else {
                48.
            });
        self.top = toolbar_height + if show_tabs { 41. } else { 0. };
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
            .when(self.tab().info.is_none(), |root| root.bg(rgb(t.viewer)))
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
                root = root.child(
                    div()
                        .flex_shrink_0()
                        .h(px(toolbar_height))
                        .bg(rgb(t.viewer)),
                );
            } else {
                root = root.child(self.toolbar(width, t, w, cx).bg(rgb(t.viewer)));
            }
            if show_tabs {
                root = root.child(self.tab_bar(width, t, w, cx).bg(rgb(t.viewer)));
            }
            let (side, view) = (self.side, self.view);
            let mut content = row().w_full().h(px(view[1])).gap(px(0.)).overflow_hidden();
            if self.tab().info.is_some() {
                let pages = self.pages(t, w, cx);
                if side > 0. {
                    content = content.child(self.sidebar(side, view[1], t, w, cx));
                }
                content = content.child(pages);
            } else {
                content = content.child(self.welcome(t, w, cx));
            }
            root = root.child(content);
        }
        #[cfg(target_os = "macos")]
        if let Some(bar) = &self.native_toolbar {
            // Page layout can change both the current page and fit-width zoom.
            bar.update(self, w);
        }
        #[cfg(target_os = "macos")]
        if let Some(top) = native_height
            && self.modal.is_none()
            && let Some(info) = &self.tab().info
        {
            if self.popup.is_some() {
                let anchor = div().absolute().top(px(top - 36.)).right(px(12.));
                root = root.child(self.with_palette(anchor, t, w, cx));
            } else if self.number.read(cx).focus_handle.is_focused(w) {
                let field = row()
                    .id("page-field")
                    .role(Role::TextInput)
                    .aria_label(tr("pageNumber"))
                    .occlude()
                    .p(px(8.))
                    .gap(px(8.))
                    .bg(rgb(t.panel))
                    .rounded(px(12.))
                    .shadow(t.panel_shadow())
                    .on_mouse_down_out(cx.listener(|v, _, w, cx| w.focus(&v.focus, cx)))
                    .child(tr("pageNumber"))
                    .child(
                        row()
                            .w(px(52.))
                            .h(px(26.))
                            .px(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.accent))
                            .child(self.number.clone()),
                    )
                    .child(format!("/ {}", info.pages.len()));
                root = root.child(
                    row()
                        .absolute()
                        .top(px(top + 4.))
                        .w_full()
                        .justify_center()
                        .child(field),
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
                            .rounded(px(20.))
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
                            .rounded(px(20.))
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
