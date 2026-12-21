//! Native window controls. The GPUI viewer owns the commands and document state.
use crate::{frame, i18n::tr, viewer::Viewer};
use gpui::{Context, Window};
use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSImage, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode,
    NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem, NSToolbarItemVisibilityPriorityHigh,
    NSToolbarItemVisibilityPriorityLow, NSToolbarSpaceItemIdentifier, NSWindowTitleVisibility,
    NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSSet, NSString, ns_string};
use std::cell::Cell;

const BUTTONS: &[(&str, &str)] = &[
    ("toggleSidebar", "sidebar.left"),
    ("newTab", "plus"),
    ("newWindow", "plus.rectangle.on.rectangle"),
    ("previousPage", "chevron.left"),
    ("pageNumber", ""),
    ("nextPage", "chevron.right"),
    ("zoomOut", "minus.magnifyingglass"),
    ("fitWidth", ""),
    ("zoomIn", "plus.magnifyingglass"),
    ("drawingTools", "pencil.tip.crop.circle"),
    ("find", "magnifyingglass"),
    ("rotatePages", "rotate.right"),
    ("darkMode", "moon"),
    ("lightPages", "sun.max"),
    ("invertImages", "circle.lefthalf.filled"),
    ("open", "folder"),
];

#[derive(Clone, Copy, PartialEq)]
struct State {
    page: usize,
    count: usize,
    zoom: f32,
    modal: bool,
    dark: bool,
    dark_paper: bool,
    invert: bool,
    drawing: bool,
    tool: Option<&'static str>,
}

pub(crate) struct ToolbarData {
    commands: async_channel::Sender<&'static str>,
    last: Cell<Option<State>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit calls this
    // delegate and the target/action methods only on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "PPMToolbarDelegate"]
    #[ivars = ToolbarData]
    pub(crate) struct Toolbar;

    unsafe impl NSObjectProtocol for Toolbar {}

    unsafe impl NSToolbarDelegate for Toolbar {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn defaults(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            identifiers()
        }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _: &NSToolbar, id: &NSString, _: bool) -> Option<Retained<NSToolbarItem>> {
            self.make_item(id)
        }
    }

    impl Toolbar {
        #[unsafe(method(performCommand:))]
        fn perform(&self, sender: &AnyObject) {
            if let Some(item) = sender.downcast_ref::<NSToolbarItem>()
                && let Some(&(command, _)) = BUTTONS.get(item.tag() as usize)
            {
                let _ = self.ivars().commands.try_send(command);
            }
        }
    }
);

fn identifiers() -> Retained<NSArray<NSString>> {
    // Fixed spaces separate glass groups. Flexible spaces flank navigation.
    let mut ids = Vec::new();
    for &(command, _) in BUTTONS {
        // SAFETY: Both are immutable AppKit constants.
        match command {
            "previousPage" | "drawingTools" => {
                ids.push(unsafe { NSToolbarFlexibleSpaceItemIdentifier }.to_owned())
            }
            "zoomOut" | "darkMode" | "open" => {
                ids.push(unsafe { NSToolbarSpaceItemIdentifier }.to_owned())
            }
            _ => {}
        }
        ids.push(NSString::from_str(command));
    }
    NSArray::from_retained_slice(&ids)
}

fn help(command: &str, label: &str) -> Retained<NSString> {
    NSString::from_str(&super::help(command, label))
}

fn set_symbol(item: &NSToolbarItem, name: &str, label: &str) {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(label)),
    );
    item.setImage(image.as_deref());
}

impl Toolbar {
    pub(crate) fn install(
        w: &Window,
        cx: &mut Context<Viewer>,
        ui_test: bool,
    ) -> Option<Retained<Self>> {
        if cfg!(feature = "gpui-toolbar") {
            return None;
        }
        let window = frame::native(w)?;
        let main = window.mtm();
        let (commands, receiver) = async_channel::unbounded();
        let this = Self::alloc(main).set_ivars(ToolbarData {
            commands,
            last: Cell::new(None),
        });
        // SAFETY: NSObject's default initializer takes no arguments.
        let delegate: Retained<Self> = unsafe { msg_send![super(this), init] };
        let bar =
            NSToolbar::initWithIdentifier(NSToolbar::alloc(main), ns_string!("PreviewToolbar"));
        bar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        bar.setAllowsDisplayModeCustomization(false);
        bar.setCenteredItemIdentifiers(&NSSet::from_slice(&[
            ns_string!("previousPage"),
            ns_string!("pageNumber"),
            ns_string!("nextPage"),
            ns_string!("zoomOut"),
            ns_string!("fitWidth"),
            ns_string!("zoomIn"),
        ]));
        bar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
        window.setTitleVisibility(NSWindowTitleVisibility::Visible);
        window.setToolbar(Some(&bar));
        bar.setVisible(true);
        if ui_test {
            delegate.check_actions(&bar, &receiver);
        }

        // AppKit can invoke an action during a window callback. Dispatch it
        // after that callback, to the owning window even if focus has moved.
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
        Some(delegate)
    }

    fn make_item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let name = id.to_string();
        let index = BUTTONS.iter().position(|&(command, _)| command == name)?;
        let (command, symbol) = BUTTONS[index];
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(self.mtm()), id);
        item.setTag(index as isize);
        // SAFETY: The target implements performCommand: with one object
        // parameter. The viewer retains the delegate for the window.
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(performCommand:)));
        }
        item.setAutovalidates(false);
        // Sequoia and apps linked against its SDK default to borderless
        // items. Ask AppKit for the native button padding in that case.
        // Glass already supplies it, including on newer macOS releases.
        if !item.isBordered() {
            item.setBordered(true);
        }
        item.setNavigational(command == "toggleSidebar");
        match command {
            "pageNumber" | "toggleSidebar" | "find" => {
                item.setVisibilityPriority(NSToolbarItemVisibilityPriorityHigh)
            }
            "newWindow" | "lightPages" | "invertImages" => {
                item.setVisibilityPriority(NSToolbarItemVisibilityPriorityLow)
            }
            _ => {}
        }
        let label = tr(super::label_key(command));
        item.setLabel(&NSString::from_str(label));
        item.setToolTip(Some(&help(command, label)));
        if !symbol.is_empty() {
            set_symbol(&item, symbol, label);
        }
        Some(item)
    }

    // Run only under --ui-test, before the viewer starts consuming commands.
    // Check the installed targets without opening a file picker or extra windows.
    fn check_actions(&self, bar: &NSToolbar, inbox: &async_channel::Receiver<&str>) {
        let app = NSApplication::sharedApplication(self.mtm());
        let mut commands = BUTTONS.iter();
        for item in bar.items() {
            let id = item.itemIdentifier().to_string();
            if !BUTTONS.iter().any(|&(name, _)| name == id) {
                continue;
            }
            let &(name, symbol) = commands.next().unwrap();
            assert_eq!(id, name);
            assert!(
                item.isBordered(),
                "missing native button padding for {name}"
            );
            assert!(symbol.is_empty() || item.image().is_some(), "{symbol}");
            let target = item.target().unwrap();
            assert!(std::ptr::eq(target.downcast_ref::<Self>().unwrap(), self));
            assert_eq!(item.action(), Some(sel!(performCommand:)), "{name}");
            // SAFETY: The target implements this selector for an object sender.
            assert!(unsafe {
                app.sendAction_to_from(sel!(performCommand:), Some(self), Some(&item))
            });
            assert_eq!(inbox.try_recv().unwrap(), name);
        }
        assert!(commands.next().is_none() && inbox.is_empty());
        println!("AppKit toolbar actions passed");
    }

    pub(crate) fn height(&self, w: &Window) -> Option<f32> {
        let window = frame::native(w)?;
        // GPUI uses a full-size content view. AppKit changes the usable
        // rectangle when entering fullscreen and when the toolbar collapses.
        let rect = window.contentLayoutRect();
        let height = window.contentView()?.bounds().size.height;
        Some((height - rect.origin.y - rect.size.height).max(0.) as f32)
    }

    pub(crate) fn update(&self, v: &Viewer, w: &Window) {
        let tab = v.tab();
        let state = State {
            page: tab.state.page,
            count: tab.info.as_ref().map_or(0, |info| info.pages.len()),
            zoom: tab.state.zoom,
            modal: v.modal.is_some(),
            dark: v.dark,
            dark_paper: v.dark_paper,
            invert: v.invert,
            drawing: v.popup.is_some() || v.tool.is_some(),
            tool: v.tool_name(),
        };
        let last = self.ivars().last.get();
        if last == Some(state) {
            return;
        }
        let Some(bar) = frame::native(w).and_then(|window| window.toolbar()) else {
            return;
        };
        let appearance_changed = last.is_none_or(|s| {
            (s.dark, s.dark_paper, s.invert) != (state.dark, state.dark_paper, state.invert)
        });
        self.ivars().last.set(Some(state));
        for item in bar.items() {
            let id = item.itemIdentifier().to_string();
            let Some(&(name, symbol)) = BUTTONS.iter().find(|&&(name, _)| name == id) else {
                continue;
            };
            let hidden = state.count == 0
                && !matches!(
                    name,
                    "open"
                        | "toggleSidebar"
                        | "newTab"
                        | "newWindow"
                        | "darkMode"
                        | "lightPages"
                        | "invertImages"
                );
            if item.isHidden() != hidden {
                item.setHidden(hidden);
            }
            let enabled = !state.modal && !hidden && v.command_available(name);
            if item.isEnabled() != enabled {
                item.setEnabled(enabled);
            }
            match name {
                "pageNumber"
                    if last.is_none_or(|s| (s.page, s.count) != (state.page, state.count)) =>
                {
                    set_value(&item, name, format!("{} / {}", state.page, state.count));
                }
                "fitWidth" if last.is_none_or(|s| s.zoom != state.zoom) => {
                    set_value(&item, name, format!("{:.0}%", state.zoom * 100.));
                }
                "drawingTools"
                    if last.is_none_or(|s| s.drawing != state.drawing || s.tool != state.tool) =>
                {
                    let label = state
                        .tool
                        .map(|tool| tr("activeDrawingTool").replace("{tool}", tr(tool)))
                        .unwrap_or_else(|| tr(name).to_string());
                    let symbol = if state.drawing {
                        "pencil.tip.crop.circle.fill"
                    } else {
                        "pencil.tip.crop.circle"
                    };
                    set_symbol(&item, symbol, &label);
                    item.setToolTip(Some(&help(name, &label)));
                }
                "darkMode" | "lightPages" | "invertImages" if appearance_changed => {
                    let icon = match name {
                        "darkMode" if state.dark => "moon.fill",
                        "lightPages" if state.dark && !state.dark_paper => "sun.max.fill",
                        "invertImages" if state.dark_paper && state.invert => {
                            "circle.righthalf.filled"
                        }
                        _ => symbol,
                    };
                    set_symbol(&item, icon, tr(name));
                }
                _ => {}
            }
        }
    }
}

fn set_value(item: &NSToolbarItem, name: &str, value: String) {
    // VoiceOver and the overflow menu use the label, not the visible title.
    item.setTitle(&NSString::from_str(&value));
    item.setLabel(&NSString::from_str(&format!("{} · {value}", tr(name))));
}
