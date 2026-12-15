use crate::{input, viewer::Viewer};
use gpui::{App, Context, Div, KeyBinding, Stateful, actions, prelude::*};

actions!(
    viewer,
    [NewTab, NewWindow, Open, CloseTab, CloseWindow, Find]
);

#[cfg(target_os = "macos")]
actions!(
    viewer,
    [About, Hide, HideOthers, Quit, Minimize, Zoom, Fullscreen]
);

// KeyBinding::new parses static, explicit modifiers. These are also used to
// populate the native menu's displayed shortcut equivalents.
macro_rules! primary {
    ($key:literal, $action:expr) => {
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                concat!("cmd-", $key)
            } else {
                concat!("ctrl-", $key)
            },
            $action,
            None,
        )
    };
}

pub fn setup(cx: &mut App) {
    input::setup(cx);
    cx.bind_keys([
        primary!("t", NewTab),
        primary!("n", NewWindow),
        primary!("o", Open),
        primary!("w", CloseTab),
        primary!("shift-w", CloseWindow),
        primary!("f", Find),
        primary!("z", input::Undo),
        primary!("shift-z", input::Redo),
        primary!("x", input::Cut),
        primary!("c", input::Copy),
        primary!("v", input::Paste),
        primary!("a", input::SelectAll),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([primary!("y", input::Redo)]);
    #[cfg(target_os = "macos")]
    macos(cx);
}

#[cfg(target_os = "macos")]
fn macos(cx: &mut App) {
    use crate::i18n::tr;
    use gpui::{Menu, MenuItem as Item, OsAction, SystemMenuType};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    cx.on_action(|_: &About, _| {
        if let Some(main) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main).orderFrontStandardAboutPanel(None);
        }
    })
    .on_action(|_: &Hide, cx| cx.hide())
    .on_action(|_: &HideOthers, cx| cx.hide_other_apps())
    .on_action(|_: &Quit, cx| cx.quit());

    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", Fullscreen, None),
    ]);
    cx.set_menus([
        Menu::new(crate::TITLE).items([
            Item::action(tr("menu.about"), About),
            Item::separator(),
            Item::os_submenu(tr("menu.services"), SystemMenuType::Services),
            Item::separator(),
            Item::action(tr("menu.hide"), Hide),
            Item::action(tr("menu.hideOthers"), HideOthers),
            Item::separator(),
            Item::action(tr("menu.quit"), Quit),
        ]),
        Menu::new(tr("menu.file")).items([
            Item::action(tr("menu.newTab"), NewTab),
            Item::action(tr("menu.newWindow"), NewWindow),
            Item::action(tr("menu.open"), Open),
            Item::separator(),
            Item::action(tr("menu.closeTab"), CloseTab),
            Item::action(tr("menu.closeWindow"), CloseWindow),
        ]),
        Menu::new(tr("menu.edit")).items([
            Item::os_action(tr("menu.undo"), input::Undo, OsAction::Undo),
            Item::os_action(tr("menu.redo"), input::Redo, OsAction::Redo),
            Item::separator(),
            Item::os_action(tr("menu.cut"), input::Cut, OsAction::Cut),
            Item::os_action(tr("menu.copy"), input::Copy, OsAction::Copy),
            Item::os_action(tr("menu.paste"), input::Paste, OsAction::Paste),
            Item::os_action(tr("menu.selectAll"), input::SelectAll, OsAction::SelectAll),
            Item::separator(),
            Item::action(tr("menu.find"), Find),
        ]),
        Menu::new(tr("menu.window")).items([
            Item::action(tr("menu.minimize"), Minimize),
            Item::action(tr("menu.maximize"), Zoom),
            Item::action(tr("menu.fullscreen"), Fullscreen),
        ]),
    ]);
}

pub fn bind(root: Stateful<Div>, cx: &mut Context<Viewer>) -> Stateful<Div> {
    #[cfg(target_os = "macos")]
    let root = root
        .on_action(|_: &Minimize, window, _| window.minimize_window())
        .on_action(|_: &Zoom, window, _| window.zoom_window())
        .on_action(|_: &Fullscreen, window, _| window.toggle_fullscreen());

    // TextInput consumes the editing actions first when it has focus.
    root.on_action(cx.listener(|v, _: &NewTab, w, cx| v.command("newTab", w, cx)))
        .on_action(cx.listener(|v, _: &NewWindow, w, cx| v.command("newWindow", w, cx)))
        .on_action(cx.listener(|v, _: &Open, w, cx| {
            if v.modal.is_none() {
                v.command("open", w, cx)
            }
        }))
        .on_action(cx.listener(|v, _: &CloseTab, w, cx| v.command("closeTab", w, cx)))
        .on_action(cx.listener(|v, _: &CloseWindow, w, cx| v.command("closeWindow", w, cx)))
        .on_action(cx.listener(|v, _: &Find, w, cx| v.command("find", w, cx)))
        .on_action(cx.listener(|v, _: &input::Undo, w, cx| v.command("undo", w, cx)))
        .on_action(cx.listener(|v, _: &input::Redo, w, cx| v.command("redo", w, cx)))
        .on_action(cx.listener(|v, _: &input::Copy, w, cx| v.command("copy", w, cx)))
        .on_action(cx.listener(|v, _: &input::SelectAll, w, cx| v.command("selectAll", w, cx)))
}
