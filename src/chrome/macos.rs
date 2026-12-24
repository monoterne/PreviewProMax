//! native controls delegate commands and document state to gpui
use crate::{frame, i18n::tr, viewer::Viewer};
use block2::RcBlock;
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
    NSWindowToolbarStyle, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString, ns_string,
};
use objc2_uniform_type_identifiers::UTTypePDF;
use std::cell::Cell;

pub(crate) fn make_default_pdf_viewer(viewer: &mut Viewer, w: &Window, cx: &mut Context<Viewer>) {
    let app = NSBundle::mainBundle().bundleURL();
    if app.pathExtension().as_deref() != Some(ns_string!("app")) {
        viewer.message(tr("openAppBundle"), w, cx);
        return;
    }

    // appkit can complete on a background thread after asking for consent
    let (send, receive) = async_channel::bounded(1);
    let completion = RcBlock::new(move |error: *mut NSError| {
        let _ = send.try_send(error.is_null());
    });
    NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenContentType_completionHandler(
        &app,
        // safety: the system pdf type is an immutable constant
        unsafe { UTTypePDF },
        Some(&completion),
    );
    cx.spawn_in(w, async move |view, cx| {
        let message = match receive.recv().await {
            Ok(true) => tr("defaultPdfViewer"),
            _ => tr("defaultPdfViewerUnchanged"),
        };
        let _ = view.update_in(cx, |v, w, cx| v.message(message, w, cx));
    })
    .detach();
}

const BUTTONS: &[(&str, &str)] = &[
    ("toggleSidebar", "sidebar.left"),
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
    // safety: nsobject allows subclassing and appkit invokes delegates and actions on the main
    // thread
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
    // fixed gaps separate glass groups and flexible gaps flank navigation
    let mut ids = Vec::new();
    for &(command, _) in BUTTONS {
        // safety: both are immutable appkit constants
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
        // safety: nsobject's default initializer takes no arguments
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

        super::listen_for_commands(receiver, w, cx);
        Some(delegate)
    }

    fn make_item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let name = id.to_string();
        let index = BUTTONS.iter().position(|&(command, _)| command == name)?;
        let (command, symbol) = BUTTONS[index];
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(self.mtm()), id);
        item.setTag(index as isize);
        // safety: the viewer retains the delegate and the command selector takes one object
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(performCommand:)));
        }
        item.setAutovalidates(false);
        // request padding for borderless sequoia items because only glass supplies it
        // automatically
        if !item.isBordered() {
            item.setBordered(true);
        }
        item.setNavigational(command == "toggleSidebar");
        match command {
            "pageNumber" | "toggleSidebar" | "find" => {
                item.setVisibilityPriority(NSToolbarItemVisibilityPriorityHigh)
            }
            "lightPages" | "invertImages" => {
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

    // check targets under --ui-test before command handling can open dialogs or windows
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
            // safety: the target implements this selector for an object sender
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
        // fullscreen and toolbar changes resize appkit's usable content area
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
                    "open" | "toggleSidebar" | "darkMode" | "lightPages" | "invertImages"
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
    // voiceover and overflow use the label
    item.setTitle(&NSString::from_str(&value));
    item.setLabel(&NSString::from_str(&format!("{} · {value}", tr(name))));
}
