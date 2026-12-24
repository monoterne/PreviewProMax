//! gpui owns windows, tabs, documents and commands while winui controls share one reactor sta
//! dispatcher
use super::{Theme, WINDOW_CONTROLS_WIDTH, caption, help, label_key, row};
use crate::{i18n::tr, viewer::Viewer};
use gpui::{Context, Div, Window, div, prelude::*, px, rgb};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    ptr::null_mut,
    sync::{LazyLock, Mutex},
};
use windows::Win32::System::{
    Threading::GetCurrentThreadId, WindowsProgramming::IsApiSetImplemented,
};
use windows_reactor::*;
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, HWND},
    Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
    },
    Storage::Packaging::Appx::GetPackagesByPackageFamily,
    UI::{
        Input::KeyboardAndMouse::{
            SetFocus, VK_0, VK_9, VK_A, VK_ESCAPE, VK_F3, VK_F6, VK_NEXT, VK_OEM_MINUS,
            VK_OEM_PLUS, VK_PRIOR, VK_Z,
        },
        WindowsAndMessaging::*,
    },
};

const HEIGHT: f32 = 48.;
const CAPTION_HEIGHT: f32 = 36.;

// skip reactor's install prompt on incompatible systems
static AVAILABLE: LazyLock<bool> = LazyLock::new(|| {
    let family = windows_sys::w!("Microsoft.WindowsAppRuntime.2_8wekyb3d8bbwe");
    let (mut count, mut length) = (0, 0);
    // safety: query sizes before supplying both buffers together
    unsafe {
        if !IsApiSetImplemented(windows::core::s!("api-ms-win-appmodel-runtime-l1-1-5")).as_bool() {
            return false;
        }
        if GetPackagesByPackageFamily(family, &mut count, null_mut(), &mut length, null_mut())
            != ERROR_INSUFFICIENT_BUFFER
        {
            return false;
        }
        let mut names = vec![null_mut(); count as usize];
        let mut buffer = vec![0; length as usize];
        if GetPackagesByPackageFamily(
            family,
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        ) != 0
        {
            return false;
        }
        buffer
            .split(|c| *c == 0)
            .any(|s| compatible(&String::from_utf16_lossy(s)))
    }
});

fn compatible(name: &str) -> bool {
    let mut parts = name.split('_').skip(1);
    let Some(version) = parts.next() else {
        return false;
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let mut numbers = version.split('.').map(str::parse::<u16>);
    let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch))) =
        (numbers.next(), numbers.next(), numbers.next())
    else {
        return false;
    };
    parts.next() == Some(arch) && (major, minor, patch) >= (2, 6, 4)
}

pub(crate) fn requested() -> bool {
    !cfg!(feature = "gpui-toolbar") && *AVAILABLE
}

#[derive(Clone)]
struct Request {
    parent: isize,
    ready: async_channel::Sender<ComponentCompletion<Message>>,
    commands: async_channel::Sender<&'static str>,
}

impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        self.ready.same_channel(&other.ready)
    }
}

#[derive(Clone)]
enum Message {
    Open(Request),
    Attached(bool),
    Positioned,
    Focus,
    Render(State),
    Command(&'static str),
    Close,
}

// queue concurrent restores until a winui component can open windows
#[derive(Default)]
struct Dispatcher {
    started: bool,
    waiting: Vec<Request>,
    windows: Vec<(isize, ComponentCompletion<Message>)>,
}
static DISPATCHER: LazyLock<Mutex<Dispatcher>> = LazyLock::new(Default::default);

// route document shortcuts back to the viewer when xaml takes focus and keep navigation keys
// native
unsafe extern "system" fn focus_keys(code: i32, action: usize, data: isize) -> isize {
    // safety: nonnegative hook codes provide a mutable message on our reactor dispatcher
    unsafe {
        if code >= 0 && action == PM_REMOVE as usize {
            let msg = &mut *(data as *mut MSG);
            let key = msg.wParam as u16;
            let shortcut = msg.message == WM_KEYDOWN
                && matches!(key,
                VK_A..=VK_Z | VK_0..=VK_9 | VK_PRIOR | VK_NEXT | VK_F3 | VK_OEM_PLUS | VK_OEM_MINUS);
            if shortcut
                || matches!(
                    (msg.message, key),
                    (WM_KEYUP, VK_ESCAPE) | (WM_KEYDOWN, VK_F6)
                )
            {
                let root = GetAncestor(msg.hwnd, GA_ROOT);
                let viewer = DISPATCHER
                    .try_lock()
                    .is_ok_and(|d| d.windows.iter().any(|(id, _)| *id == root as isize));
                if viewer && root != msg.hwnd {
                    SetFocus(root);
                    if shortcut && PostMessageW(root, WM_KEYDOWN, msg.wParam, msg.lParam) != 0 {
                        msg.message = WM_NULL;
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, action, data)
    }
}

fn open(request: Request) {
    let mut dispatcher = DISPATCHER.lock().unwrap();
    if let Some((_, sender)) = dispatcher.windows.first() {
        let _ = sender.clone().complete(Message::Open(request));
    } else if dispatcher.started {
        dispatcher.waiting.push(request);
    } else {
        dispatcher.started = true;
        std::thread::spawn(move || {
            // safety: run only on the toolbar dispatcher thread
            let keys = unsafe {
                SetWindowsHookExW(
                    WH_GETMESSAGE,
                    Some(focus_keys),
                    null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if let Err(error) = App::run_component::<Bar>(request) {
                eprintln!("WinUI unavailable: {error}");
            }
            if !keys.is_null() {
                unsafe {
                    UnhookWindowsHookEx(keys);
                }
            }
            let mut dispatcher = DISPATCHER.lock().unwrap();
            dispatcher.waiting.clear();
            dispatcher.started = false;
        });
    }
}

pub(crate) struct Toolbar {
    sender: ComponentCompletion<Message>,
    last: Cell<Option<State>>,
}

impl Drop for Toolbar {
    fn drop(&mut self) {
        let _ = self.sender.clone().complete(Message::Close);
    }
}

impl Toolbar {
    pub(super) fn center(&self, name: &str) -> f32 {
        let state = self.last.get().expect("toolbar updated before overlays");
        state.layout.center(name)
    }

    pub(crate) fn focus(&self) {
        let _ = self.sender.clone().complete(Message::Focus);
    }
    pub(crate) fn install(w: &mut Window, cx: &mut Context<Viewer>) {
        if !requested() {
            return;
        }
        let Ok(handle) = HasWindowHandle::window_handle(w) else {
            return;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        // safety: gpui keeps the window alive during this call, and waiting for a visible
        // parent prevents blank children
        if unsafe { IsWindowVisible(raw.hwnd.get() as HWND) } == 0 {
            cx.on_next_frame(w, |_, w, cx| Self::install(w, cx));
            return;
        }
        let (ready, result) = async_channel::bounded(1);
        let (commands, receiver) = async_channel::unbounded();
        let parent = raw.hwnd.get();
        open(Request {
            parent,
            ready,
            commands,
        });
        cx.spawn_in(w, async move |viewer, cx| {
            let Ok(sender) = result.recv().await else {
                return;
            };
            let toolbar = Toolbar {
                sender,
                last: Cell::new(None),
            };
            let _ = viewer.update_in(cx, |v, w, cx| {
                // keep parent repaints out of the winui child
                // safety: the viewer still owns this window on the gpui thread
                unsafe {
                    let hwnd = parent as HWND;
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    SetWindowLongW(hwnd, GWL_STYLE, (style | WS_CLIPCHILDREN) as i32);
                }
                v.native_toolbar = Some(toolbar);
                super::listen_for_commands(receiver, w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn update(&self, v: &Viewer, w: &Window) {
        let state = State::new(v, w);
        if self.last.replace(Some(state)) != Some(state) {
            let _ = self.sender.clone().complete(Message::Render(state));
        }
    }
}

struct Bar {
    parent: isize,
    state: Option<State>,
    first: ElementRef<Button>,
}

impl Drop for Bar {
    fn drop(&mut self) {
        DISPATCHER
            .lock()
            .unwrap()
            .windows
            .retain(|(id, _)| *id != self.parent);
    }
}

fn attach(child: HWND, parent: HWND) -> bool {
    // safety: use the reactor sta's own handle and recheck the parent in case gpui closed it
    unsafe {
        ShowWindow(child, SW_HIDE);
        if IsWindow(parent) == 0 {
            return false;
        }
        let style = GetWindowLongW(child, GWL_STYLE) as u32;
        SetWindowLongW(
            child,
            GWL_STYLE,
            ((style & !(WS_OVERLAPPEDWINDOW | WS_POPUP)) | WS_CHILD | WS_CLIPSIBLINGS) as i32,
        );
        SetParent(child, parent);
        GetParent(child) == parent
    }
}

impl Component for Bar {
    type Input = Request;
    type Message = Message;

    fn create(input: &Request, cx: &ComponentContext<Self>) -> Self {
        let mut dispatcher = DISPATCHER.lock().unwrap();
        dispatcher.windows.push((input.parent, cx.completion()));
        for request in dispatcher.waiting.drain(..) {
            let _ = cx.open_window::<Self>(request);
        }
        let parent = input.parent;
        let _ =
            cx.run_window(move |handle| Message::Attached(attach(handle.as_raw(), parent as HWND)));
        Self {
            parent,
            state: None,
            first: ElementRef::new(),
        }
    }

    fn update(&mut self, message: Message, cx: &ComponentContext<Self>) {
        match message {
            Message::Open(request) => {
                let _ = cx.open_window::<Self>(request);
            }
            Message::Attached(ok) => {
                if !ok || cx.input().ready.try_send(cx.completion()).is_err() {
                    let _ = cx.close_window();
                }
            }
            Message::Render(state) => {
                if self.state.is_none_or(|s| s.layout != state.layout) {
                    let layout = state.layout;
                    let initial = self.state.is_none();
                    let parent = self.parent;
                    let _ = cx.run_window(move |handle| {
                        // safety: the hwnd is borrowed only during this callback
                        unsafe {
                            layout.clip_groups(handle.as_raw());
                            SetWindowPos(
                                handle.as_raw(),
                                HWND_TOP,
                                layout.px(MARGIN),
                                layout.px(layout.top()),
                                layout.px(layout.width),
                                layout.px(HEIGHT),
                                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                            );
                            if initial {
                                SetFocus(parent as HWND);
                            }
                        }
                        Message::Positioned
                    });
                }
                self.state = Some(state);
            }
            Message::Positioned => {}
            Message::Focus => {
                let _ = self.first.request_focus();
            }
            Message::Command(name) => {
                // restore native focus before gpui selects a text field
                unsafe {
                    SetFocus(self.parent as HWND);
                }
                let _ = cx.input().commands.try_send(name);
            }
            Message::Close => {
                let _ = cx.close_window();
            }
        }
    }

    fn view(&self, _: &Request, cx: &mut ViewContext<Self>) -> View {
        // theme controls individually because the child window has no title bar to style
        let mut visuals = WindowVisuals::new().initial_position(ScreenPoint::new(-32000, -32000));
        if crate::appearance::acrylic() {
            visuals = visuals.backdrop(SystemBackdrop::Acrylic);
        }
        cx.window_visuals(visuals);
        self.state.map_or_else(
            || Grid::new().into(),
            |state| state.controls(cx, &self.first),
        )
    }
}

// keep commands in tab order and leave new tab and window actions on the shared strip
const GROUPS: &[&[(&str, &str)]] = &[
    &[("toggleSidebar", "\u{e8a0}")],
    &[
        ("previousPage", "\u{e76b}"),
        ("pageNumber", ""),
        ("nextPage", "\u{e76c}"),
    ],
    &[
        ("zoomOut", "\u{e71f}"),
        ("fitWidth", ""),
        ("zoomIn", "\u{e8a3}"),
    ],
    &[
        ("drawingTools", "\u{edfb}"),
        ("find", "\u{e721}"),
        ("rotatePages", "\u{e7ad}"),
    ],
    &[
        ("darkMode", "\u{e708}"),
        ("lightPages", "\u{e706}"),
        ("invertImages", "\u{e7a1}"),
    ],
    &[("open", "\u{e8b7}")],
];

#[derive(Clone, Copy, Default, PartialEq)]
struct Group {
    x: f32,
    width: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    groups: [Group; GROUPS.len()],
    icon_width: f32,
    page_width: f32,
    width: f32,
    scale: f32,
    stacked: bool,
}

const MARGIN: f32 = 10.;
const BUTTON_HEIGHT: f32 = 34.;
const BUTTON_TOP: f32 = (HEIGHT - BUTTON_HEIGHT) / 2.;

impl Layout {
    fn for_window(v: &Viewer, w: &Window) -> Self {
        Self::new(
            v.tab().info.as_ref().map_or(0, |info| info.pages.len()),
            w.viewport_size().width.into(),
            w.scale_factor(),
            w.is_fullscreen(),
        )
    }

    fn new(count: usize, width: f32, scale: f32, fullscreen: bool) -> Self {
        let row_width = width - 2. * MARGIN;
        let inline = row_width
            - if fullscreen {
                0.
            } else {
                WINDOW_CONTROLS_WIDTH
            };
        let mut layout = Self {
            groups: [Group::default(); GROUPS.len()],
            icon_width: 40.,
            page_width: 54. + 16. * (count.max(1).ilog10() as f32),
            width: inline,
            scale,
            stacked: false,
        };
        // shrink gaps before moving the filename and buttons to separate rows
        let mut gap = 16.;
        let mut length = layout.measure(count, gap);
        if length + 120. > inline {
            layout.icon_width = 32.;
            gap = 10.;
            length = layout.measure(count, gap);
        }
        if length + 96. > inline {
            layout.stacked = true;
            layout.width = row_width;
        }
        let free = (layout.width - length).max(0.);
        let middle = layout.groups[1].width + gap + layout.groups[2].width;
        let centered = ((row_width - middle) / 2.).round() - layout.icon_width - gap;
        let title = centered.clamp(if layout.stacked { 0. } else { free.min(96.) }, free);
        let mut x = 0.;
        for (area, commands) in layout.groups.iter_mut().zip(GROUPS) {
            if area.width == 0. {
                continue;
            }
            match commands[0].0 {
                "previousPage" => x += title,
                "drawingTools" => x += free - title,
                "darkMode" if count == 0 => x += free,
                _ => {}
            }
            area.x = x;
            x += area.width + gap;
        }
        layout
    }

    fn measure(&mut self, count: usize, gap: f32) -> f32 {
        let mut length = 0.;
        for (index, commands) in GROUPS.iter().enumerate() {
            if count == 0 && !matches!(commands[0].0, "toggleSidebar" | "darkMode" | "open") {
                continue;
            }
            let width = commands
                .iter()
                .map(|&(id, _)| self.button_width(id))
                .sum::<f32>();
            self.groups[index].width = width;
            length += width + gap;
        }
        length - gap
    }

    fn button_width(&self, id: &str) -> f32 {
        match id {
            "pageNumber" => self.page_width,
            "fitWidth" => 56.,
            _ => self.icon_width,
        }
    }

    fn px(self, dip: f32) -> i32 {
        (dip * self.scale).round() as i32
    }

    fn top(self) -> f32 {
        if self.stacked { CAPTION_HEIGHT } else { 0. }
    }

    fn center(self, target: &str) -> f32 {
        for (area, group) in self.groups.iter().zip(GROUPS) {
            let mut x = MARGIN + area.x;
            for &(id, _) in *group {
                let width = self.button_width(id);
                if id == target {
                    return x + width / 2.;
                }
                x += width;
            }
        }
        unreachable!("unknown toolbar button {target}")
    }

    fn visible_groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(|g| g.width > 0.)
    }

    // limit the child window to buttons so the filename and gaps stay draggable
    fn clip_groups(self, hwnd: HWND) {
        // safety: combining copies temporary regions and windows takes ownership only on
        // success
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_null() {
                return;
            }
            for area in self.visible_groups() {
                let part = CreateRoundRectRgn(
                    self.px(area.x),
                    self.px(BUTTON_TOP),
                    self.px(area.x + area.width) + 1,
                    self.px(BUTTON_TOP + BUTTON_HEIGHT) + 1,
                    self.px(8.),
                    self.px(8.),
                );
                if part.is_null() {
                    DeleteObject(region);
                    return;
                }
                let ok = CombineRgn(region, region, part, RGN_OR) != 0;
                DeleteObject(part);
                if !ok {
                    DeleteObject(region);
                    return;
                }
            }
            if SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct ButtonState {
    enabled: bool,
    selected: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct State {
    layout: Layout,
    page: usize,
    count: usize,
    zoom: i32,
    dark: bool,
    buttons: [[ButtonState; 3]; GROUPS.len()],
    tool: Option<&'static str>,
}

impl State {
    fn new(v: &Viewer, w: &Window) -> Self {
        let tab = v.tab();
        let mut buttons = [[ButtonState::default(); 3]; GROUPS.len()];
        for (states, group) in buttons.iter_mut().zip(GROUPS) {
            for (button, &(name, _)) in states.iter_mut().zip(*group) {
                button.enabled = v.modal.is_none() && v.command_available(name);
                button.selected = match name {
                    "toggleSidebar" => tab.state.sidebar && tab.info.is_some(),
                    "fitWidth" => tab.state.fit,
                    "drawingTools" => v.popup.is_some() || v.tool.is_some(),
                    "find" => tab.state.sidebar && tab.state.panel == "search",
                    "darkMode" => v.dark,
                    "lightPages" => v.dark && !v.dark_paper,
                    "invertImages" => v.dark_paper && v.invert,
                    _ => false,
                };
            }
        }
        Self {
            layout: Layout::for_window(v, w),
            page: tab.state.page,
            count: tab.info.as_ref().map_or(0, |info| info.pages.len()),
            zoom: (tab.state.zoom * 100.).round() as i32,
            dark: v.dark,
            buttons,
            tool: v.tool_name(),
        }
    }

    fn controls(self, cx: &ViewContext<Bar>, first: &ElementRef<Button>) -> View {
        let theme = Theme::new(self.dark);
        let color = |hex: u32| Color::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        let foreground = color(theme.text);
        let mut tint = color(theme.viewer);
        if crate::appearance::acrylic() {
            tint.a = if self.dark { 237 } else { 220 };
        }
        // winui fades the fill but switches the border immediately
        let mut feedback = ResourceOverrides::new();
        if !crate::appearance::high_contrast() {
            let overlay = |a| Color { a, ..foreground };
            feedback = feedback
                .set("ButtonBorderThemeThickness", Thickness::uniform(0.))
                .set("SubtleButtonBackground", overlay(0))
                .set("SubtleButtonBackgroundPointerOver", overlay(20))
                .set("SubtleButtonBackgroundPressed", overlay(32));
        }
        let mut groups = Vec::<View>::new();
        let mut focus_set = false;
        for (i, group) in GROUPS.iter().enumerate() {
            let area = self.layout.groups[i];
            if area.width == 0. {
                continue;
            }
            let mut buttons = Vec::<View>::new();
            for (j, &(name, glyph)) in group.iter().enumerate() {
                let ButtonState { enabled, selected } = self.buttons[i][j];
                let label = tr(label_key(name));
                let value = match name {
                    "pageNumber" => Some(format!("{} / {}", self.page, self.count)),
                    "fitWidth" => Some(format!("{}%", self.zoom)),
                    _ => None,
                };
                let description = match (name, self.tool) {
                    ("drawingTools", Some(tool)) => {
                        tr("activeDrawingTool").replace("{tool}", tr(tool))
                    }
                    _ => value
                        .as_ref()
                        .map_or_else(|| label.to_string(), |s| format!("{label} · {s}")),
                };
                let ink: Brush = if !enabled {
                    color(if self.dark { 0x898c90 } else { 0xa2a6a9 }).into()
                } else if selected && !self.dark {
                    ThemeBrush::AccentText.into()
                } else if selected {
                    color(theme.accent).into()
                } else {
                    foreground.into()
                };
                let content: View = match value {
                    Some(text) => TextBlock::new()
                        .text(text)
                        .font_size(14.)
                        .font_weight(FontWeight::MEDIUM)
                        .foreground(ink)
                        .into(),
                    None => FontIcon::new()
                        .glyph(glyph)
                        .font_size(16.)
                        .foreground(ink)
                        .into(),
                };
                let mut button = Button::new()
                    .resource_overrides(feedback.clone())
                    .style(ButtonStyle::Subtle)
                    .width(self.layout.button_width(name) as f64)
                    .height(BUTTON_HEIGHT as f64)
                    .min_width(0.)
                    .min_height(0.)
                    .padding(0.)
                    .content(content)
                    .is_enabled(enabled)
                    .automation_id(name)
                    .automation_name(&description)
                    .on_click(cx.message(Message::Command(name)));
                if enabled && !focus_set {
                    button = button.element_ref(first);
                    focus_set = true;
                }
                // keep selection and field colors beneath the native hover and press states
                let mut base = Border::new().corner_radius(4.);
                if selected && enabled {
                    base = base.background(color(theme.soft));
                } else if matches!(name, "pageNumber" | "fitWidth") {
                    base = base.background(color(theme.panel));
                }
                buttons.push(base.content(button.tooltip(help(name, description))).into());
            }
            groups.push(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .vertical_alignment(VerticalAlignment::Center)
                    .margin(Thickness::new(area.x as f64, 0., 0., 0.))
                    .children(buttons)
                    .into(),
            );
        }
        Grid::new().background(tint).children(groups).into()
    }
}

pub(super) fn height(v: &Viewer, w: &Window) -> f32 {
    Layout::for_window(v, w).top() + HEIGHT
}

pub(super) fn caption(v: &Viewer, t: Theme, w: &Window, cx: &Context<Viewer>) -> Div {
    let tab = v.tab();
    let title = if tab.info.is_some() {
        tab.name()
    } else {
        crate::TITLE.to_owned()
    };
    let layout = Layout::for_window(v, w);
    let (left, right, height) = if layout.stacked {
        (
            14.,
            f32::from(w.viewport_size().width) - WINDOW_CONTROLS_WIDTH - 8.,
            CAPTION_HEIGHT,
        )
    } else {
        (
            MARGIN + layout.icon_width + 8.,
            MARGIN
                + layout
                    .groups
                    .iter()
                    .skip(1)
                    .find(|area| area.width > 0.)
                    .unwrap()
                    .x
                - 10.,
            HEIGHT,
        )
    };
    row()
        .relative()
        .w_full()
        .h(px(layout.top() + HEIGHT))
        .flex_shrink_0()
        .bg(t.toolbar_surface())
        .child(caption::drag_area())
        // keep the caption hit test out of the native button groups
        .children(layout.visible_groups().map(|area| {
            div()
                .absolute()
                .left(px(MARGIN + area.x))
                .top(px(layout.top() + BUTTON_TOP))
                .w(px(area.width))
                .h(px(BUTTON_HEIGHT))
                .occlude()
        }))
        .children(layout.groups.windows(2).filter_map(|pair| {
            let [a, b] = [pair[0], pair[1]];
            let space = b.x - a.x - a.width;
            (a.width > 0. && b.width > 0. && space <= 16.).then(|| {
                div()
                    .absolute()
                    .left(px(MARGIN + b.x - space / 2.))
                    .top(px(layout.top() + (HEIGHT - 18.) / 2.))
                    .w(px(1.))
                    .h(px(18.))
                    .bg(rgb(t.strong).alpha(0.7))
            })
        }))
        .child(
            row()
                .absolute()
                .left(px(left))
                .top_0()
                .h(px(height))
                .max_w(px((right - left).max(0.)))
                .overflow_hidden()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
        .when(!w.is_fullscreen(), |bar| {
            bar.child(caption::buttons(t, w, cx))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_runtime_requires_the_matching_architecture_and_version() {
        let (arch, other) = if cfg!(target_arch = "aarch64") {
            ("arm64", "x64")
        } else {
            ("x64", "arm64")
        };
        let package = |v, cpu| format!("Microsoft.WindowsAppRuntime.2_{v}_{cpu}__8wekyb3d8bbwe");
        assert!(compatible(&package("2.6.4.0", arch)));
        assert!(compatible(&package("2.10.0.0", arch)));
        assert!(!compatible(&package("2.6.3.99", arch)));
        assert!(!compatible(&package("2.7.0.0", other)));
        assert!(!compatible(""));
    }

    #[test]
    fn native_commands_stay_reachable_without_duplicating_tab_actions() {
        let expected = [
            "toggleSidebar",
            "previousPage",
            "pageNumber",
            "nextPage",
            "zoomOut",
            "fitWidth",
            "zoomIn",
            "drawingTools",
            "find",
            "rotatePages",
            "darkMode",
            "lightPages",
            "invertImages",
            "open",
        ];
        for width in [680., 780., 900., 1080., 1720.] {
            for scale in [1., 1.25, 1.5, 2.] {
                for count in [0, 4, 24, 321, 9876, 100000] {
                    let layout = Layout::new(count, width, scale, false);
                    let mut visible = Vec::new();
                    let mut end = 0.;
                    for (area, commands) in layout.groups.iter().zip(GROUPS) {
                        if area.width == 0. {
                            continue;
                        }
                        assert!(commands.len() <= 3);
                        assert!(area.x >= end);
                        end = area.x + area.width;
                        assert!(end <= layout.width);
                        if !layout.stacked {
                            assert!(end + MARGIN <= width - WINDOW_CONTROLS_WIDTH);
                        }
                        for &(name, _) in *commands {
                            let center = layout.center(name) - MARGIN;
                            assert!(center > area.x && center < end);
                            visible.push(name);
                        }
                    }
                    if count == 0 {
                        assert_eq!(
                            visible,
                            [
                                "toggleSidebar",
                                "darkMode",
                                "lightPages",
                                "invertImages",
                                "open"
                            ]
                        );
                    } else {
                        assert_eq!(visible, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn wide_window_centers_navigation_and_keeps_tools_at_right() {
        let wide = Layout::new(4, 1720., 1., false);
        assert!(!wide.stacked);
        let middle = (wide.groups[1].x + wide.groups[2].x + wide.groups[2].width) / 2. + MARGIN;
        assert_eq!(middle, 860.);
        assert_eq!(wide.groups[5].x + wide.groups[5].width, wide.width);
        assert!(Layout::new(4, 680., 1., false).stacked);
    }
}
