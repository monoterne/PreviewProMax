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
    NSApplication, NSEventModifierFlags, NSImage, NSMenu, NSMenuItem, NSMenuToolbarItem, NSToolbar,
    NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem,
    NSToolbarItemVisibilityPriorityHigh, NSToolbarItemVisibilityPriorityLow,
    NSToolbarSpaceItemIdentifier, NSWindowTitleVisibility, NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSSet, NSString, ns_string};
use std::cell::Cell;

const BUTTONS: &[(&str, &str)] = &[
    ("toggleSidebar", "sidebar.left"),
    ("previousPage", "chevron.left"),
    ("pageNumber", ""),
    ("nextPage", "chevron.right"),
    ("zoomOut", "minus.magnifyingglass"),
    ("fitWidth", ""),
    ("zoomIn", "plus.magnifyingglass"),
    ("rotatePages", "rotate.right"),
    ("drawingTools", "pencil.tip.crop.circle"),
    ("find", "magnifyingglass"),
    ("open", "folder"),
    ("moreActions", "ellipsis.circle"),
];

const MENU: &[&str] = &[
    "newTab",
    "newWindow",
    "darkMode",
    "lightPages",
    "invertImages",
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
            let command = if let Some(item) = sender.downcast_ref::<NSToolbarItem>() {
                BUTTONS.get(item.tag() as usize).map(|&(name, _)| name)
            } else if let Some(item) = sender.downcast_ref::<NSMenuItem>() {
                MENU.get(item.tag() as usize).copied()
            } else {
                None
            };
            if let Some(command) = command {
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
            "previousPage" | "rotatePages" => {
                ids.push(unsafe { NSToolbarFlexibleSpaceItemIdentifier }.to_owned())
            }
            "zoomOut" | "find" => ids.push(unsafe { NSToolbarSpaceItemIdentifier }.to_owned()),
            _ => {}
        }
        ids.push(NSString::from_str(command));
    }
    NSArray::from_retained_slice(&ids)
}

fn help(command: &str, label: &str) -> Retained<NSString> {
    let shortcut = super::hint(command).replace("Mod", "⌘");
    NSString::from_str(format!("{label}  {shortcut}").trim_end())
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
        let item = if command == "moreActions" {
            let more =
                NSMenuToolbarItem::initWithItemIdentifier(NSMenuToolbarItem::alloc(self.mtm()), id);
            more.setMenu(&self.more_menu());
            more.setShowsIndicator(false);
            more.into_super()
        } else {
            let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(self.mtm()), id);
            item.setTag(index as isize);
            // SAFETY: The target implements performCommand: with one object
            // parameter. The viewer retains the delegate for the window.
            unsafe {
                item.setTarget(Some(self));
                item.setAction(Some(sel!(performCommand:)));
            }
            item
        };
        item.setAutovalidates(false);
        // Sequoia and apps linked against its SDK default to borderless
        // items. Ask AppKit for the native button padding in that case.
        // Glass already supplies it, including on newer macOS releases.
        if !item.isBordered() {
            item.setBordered(true);
        }
        item.setNavigational(command == "toggleSidebar");
        match command {
            "pageNumber" | "moreActions" | "toggleSidebar" => {
                item.setVisibilityPriority(NSToolbarItemVisibilityPriorityHigh)
            }
            "rotatePages" | "open" => {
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

    fn more_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        menu.setAutoenablesItems(false);
        for (index, &name) in MENU.iter().enumerate() {
            if name == "darkMode" {
                menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
            }
            let title = NSString::from_str(tr(name));
            // These equivalents are scoped to this popup. Plain letters in a
            // text field must still reach GPUI while the menu is closed.
            let shortcut = super::hint(name);
            let (key, flags) = match shortcut.strip_prefix("Mod ") {
                Some(key) => (key, NSEventModifierFlags::Command),
                None => (shortcut, NSEventModifierFlags::empty()),
            };
            // SAFETY: Same target/action signature as the toolbar buttons.
            let item = unsafe {
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &title,
                    Some(sel!(performCommand:)),
                    &NSString::from_str(&key.to_ascii_lowercase()),
                );
                item.setTarget(Some(self));
                item
            };
            item.setKeyEquivalentModifierMask(flags);
            item.setTag(index as isize);
            item.setToolTip(Some(&help(name, tr(name))));
        }
        menu
    }

    // Run only under --ui-test, before the viewer starts consuming commands.
    // Check the installed targets without opening a file picker or extra windows.
    fn check_actions(&self, bar: &NSToolbar, inbox: &async_channel::Receiver<&str>) {
        let app = NSApplication::sharedApplication(self.mtm());
        let check =
            |sender: &AnyObject, target: Option<Retained<AnyObject>>, action, name: &str| {
                let target = target
                    .as_deref()
                    .and_then(AnyObject::downcast_ref::<Self>)
                    .unwrap();
                assert!(std::ptr::eq(target, self));
                assert_eq!(action, Some(sel!(performCommand:)), "{name}");
                // SAFETY: The target and selector have been checked, and both
                // supported sender classes are objects accepted by performCommand:.
                assert!(unsafe {
                    app.sendAction_to_from(sel!(performCommand:), Some(target), Some(sender))
                });
                assert_eq!(inbox.try_recv().unwrap(), name);
            };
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
            if name == "moreActions" {
                let more = item.downcast_ref::<NSMenuToolbarItem>().unwrap();
                let mut entries = MENU.iter();
                for entry in more.menu().itemArray() {
                    if !entry.isSeparatorItem() {
                        let name = entries.next().unwrap();
                        assert_eq!(entry.title().to_string(), tr(name));
                        check(&entry, entry.target(), entry.action(), name);
                    }
                }
                assert!(entries.next().is_none());
            } else {
                check(&item, item.target(), item.action(), name);
            }
        }
        assert!(commands.next().is_none() && inbox.is_empty());
        println!("AppKit toolbar and menu actions passed");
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
        self.ivars().last.set(Some(state));
        for item in bar.items() {
            let id = item.itemIdentifier().to_string();
            let Some(&(name, _)) = BUTTONS.iter().find(|&&(name, _)| name == id) else {
                continue;
            };
            let hidden = state.count == 0 && !matches!(name, "open" | "moreActions");
            if item.isHidden() != hidden {
                item.setHidden(hidden);
            }
            let enabled = !state.modal && !hidden && v.navigation_available(name);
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
                "moreActions" => {
                    if let Some(more) = item.downcast_ref::<NSMenuToolbarItem>() {
                        update_menu(&more.menu(), state);
                    }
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

fn update_menu(menu: &NSMenu, state: State) {
    for entry in menu.itemArray() {
        if entry.isSeparatorItem() {
            continue;
        }
        let (enabled, checked) = match MENU.get(entry.tag() as usize).copied() {
            Some("darkMode") => (true, state.dark),
            Some("lightPages") => (state.dark, state.dark && !state.dark_paper),
            Some("invertImages") => (state.dark_paper, state.dark_paper && state.invert),
            _ => (true, false),
        };
        entry.setEnabled(enabled && !state.modal);
        entry.setState(checked.into());
    }
}
