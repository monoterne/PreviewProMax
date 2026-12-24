use crate::{input, viewer::Viewer};
use gpui::{
    App, Context, Div, KeyBinding, KeyContext, KeyDownEvent, Stateful, Window, actions, prelude::*,
};

actions!(
    viewer,
    [NewTab, NewWindow, Open, CloseTab, CloseWindow, Find]
);

#[cfg(target_os = "macos")]
actions!(
    viewer,
    [
        About,
        MakeDefaultPdfViewer,
        Hide,
        HideOthers,
        Quit,
        Minimize,
        Zoom,
        Fullscreen
    ]
);

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = viewer, no_json)]
struct DrawingCommand(&'static str);

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = viewer, no_json)]
struct ToolColor(&'static str);

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = viewer, no_json)]
struct LineWidth(&'static str);

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = viewer, no_json)]
struct HighlightColor(u32);

// share explicit shortcut modifiers with native menus
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

// keep menu shortcuts registered but activate them on key down before gpui loses repeat state
const MENU: &str = "ViewerMenu";

pub fn setup(cx: &mut App) {
    input::setup(cx);
    let menu = Some(MENU);
    let edit = Some("ViewerMenu || TextInput");
    cx.bind_keys([
        KeyBinding::new(primary!("t"), NewTab, menu),
        KeyBinding::new(primary!("n"), NewWindow, menu),
        KeyBinding::new(primary!("o"), Open, menu),
        KeyBinding::new(primary!("w"), CloseTab, menu),
        KeyBinding::new(primary!("shift-w"), CloseWindow, menu),
        KeyBinding::new(primary!("f"), Find, menu),
        KeyBinding::new(primary!("z"), input::Undo, edit),
        KeyBinding::new(primary!("shift-z"), input::Redo, edit),
        KeyBinding::new(primary!("x"), input::Cut, Some("TextInput")),
        KeyBinding::new(primary!("c"), input::Copy, edit),
        KeyBinding::new(primary!("v"), input::Paste, Some("TextInput")),
        KeyBinding::new(primary!("a"), input::SelectAll, edit),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new(primary!("y"), input::Redo, edit),
    ]);
    #[cfg(target_os = "macos")]
    macos(cx);
}

fn shortcut(
    viewer: &mut Viewer,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<Viewer>,
) {
    let modifiers = event.keystroke.modifiers;
    if event.prefer_character_input || !(modifiers.platform || modifiers.control) {
        return;
    }
    let mut menu = KeyContext::default();
    menu.add(MENU);
    let (bindings, _) = cx
        .key_bindings()
        .borrow()
        .bindings_for_input(std::slice::from_ref(&event.keystroke), &[menu]);
    if let Some(binding) = bindings.first() {
        cx.stop_propagation();
        if !viewer.repeated_key(event) {
            window.dispatch_action(binding.action().boxed_clone(), cx);
        }
    }
}

#[cfg(target_os = "macos")]
fn macos(cx: &mut App) {
    use crate::{
        annotations::COLORS,
        controls::{HIGHLIGHT_KEYS, SWATCHES, TOOL_KEYS, WIDTHS},
        i18n::tr,
        viewer::Tool,
    };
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
        KeyBinding::new("cmd-h", Hide, Some(MENU)),
        KeyBinding::new("cmd-alt-h", HideOthers, Some(MENU)),
        KeyBinding::new("cmd-q", Quit, Some(MENU)),
        KeyBinding::new("cmd-m", Minimize, Some(MENU)),
        KeyBinding::new("ctrl-cmd-f", Fullscreen, Some(MENU)),
    ]);
    cx.bind_keys(
        TOOL_KEYS
            .iter()
            .map(|&(key, name)| KeyBinding::new(key, DrawingCommand(name), Some(MENU))),
    );
    cx.bind_keys([KeyBinding::new(
        "shift-backspace",
        DrawingCommand("removeMarkup"),
        Some(MENU),
    )]);
    let mut colors = Vec::new();
    for (key, name) in ["1", "2", "3", "4", "5", "6", "7"]
        .into_iter()
        .zip(SWATCHES)
    {
        cx.bind_keys([KeyBinding::new(key, ToolColor(name), Some(MENU))]);
        colors.push(Item::action(tr(name), ToolColor(name)));
    }
    colors.push(Item::separator());
    for (key, i) in HIGHLIGHT_KEYS {
        let label = format!("{} · {}", tr("highlighter"), tr(SWATCHES[i]));
        cx.bind_keys([KeyBinding::new(key, HighlightColor(COLORS[i]), Some(MENU))]);
        colors.push(Item::action(label, HighlightColor(COLORS[i])));
    }
    let mut widths = Vec::new();
    for (key, (name, _)) in ["8", "9", "0"].into_iter().zip(WIDTHS) {
        cx.bind_keys([KeyBinding::new(key, LineWidth(name), Some(MENU))]);
        widths.push(Item::action(tr(name), LineWidth(name)));
    }
    let command = |name| Item::action(tr(name), DrawingCommand(name));
    let mut drawing = vec![command("drawingTools"), Item::separator()];
    drawing.extend(Tool::ALL.map(|tool| command(tool.name())));
    drawing.extend([
        command("removeMarkup"),
        Item::separator(),
        Item::submenu(Menu::new(tr("toolColor")).items(colors)),
        Item::submenu(Menu::new(tr("lineWidth")).items(widths)),
        Item::separator(),
        command("doneDrawing"),
    ]);
    cx.set_menus([
        Menu::new(crate::TITLE).items([
            Item::action(tr("menu.about"), About),
            Item::separator(),
            Item::action(tr("menu.makeDefaultPdfViewer"), MakeDefaultPdfViewer),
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
        Menu::new(tr("menu.markup")).items(drawing),
        Menu::new(tr("menu.window")).items([
            Item::action(tr("menu.minimize"), Minimize),
            Item::action(tr("menu.maximize"), Zoom),
            Item::action(tr("menu.fullscreen"), Fullscreen),
        ]),
    ]);
}

#[cfg(target_os = "macos")]
pub fn bind_drawing(
    root: Stateful<Div>,
    viewer: &Viewer,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    root.on_action(cx.listener(|v, action: &DrawingCommand, w, cx| v.command(action.0, w, cx)))
        .on_action(
            cx.listener(|v, action: &HighlightColor, w, cx| v.highlight_with(action.0, w, cx)),
        )
        .when(viewer.uses_ink() || viewer.uses_highlighter(), |el| {
            el.on_action(cx.listener(|v, action: &ToolColor, w, cx| v.command(action.0, w, cx)))
        })
        .when(viewer.uses_ink(), |el| {
            el.on_action(cx.listener(|v, action: &LineWidth, w, cx| v.command(action.0, w, cx)))
        })
}

pub fn bind(root: Stateful<Div>, cx: &mut Context<Viewer>) -> Stateful<Div> {
    #[cfg(target_os = "macos")]
    let root = root
        .on_action(cx.listener(|v, _: &MakeDefaultPdfViewer, w, cx| {
            crate::chrome::macos::make_default_pdf_viewer(v, w, cx)
        }))
        .on_action(|_: &Minimize, window, _| window.minimize_window())
        .on_action(|_: &Zoom, window, _| window.zoom_window())
        .on_action(|_: &Fullscreen, window, _| window.toggle_fullscreen());

    // focused text fields consume editing actions first
    root.capture_key_down(cx.listener(shortcut))
        .capture_key_up(cx.listener(|viewer, event: &gpui::KeyUpEvent, _, _| {
            if let Some(keys) = &mut viewer.x11_keys {
                keys.remove(&event.keystroke.key);
            }
        }))
        .on_action(cx.listener(|v, _: &NewTab, w, cx| v.command("newTab", w, cx)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::tests::mount;
    use gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn markup_menu_uses_the_toolbar_commands_and_shortcuts(cx: &mut TestAppContext) {
        use crate::viewer::Tool;
        let (_dir, view, cx) = mount(cx);
        cx.update(|w, cx| {
            let menus = cx.get_menus().unwrap();
            let markup = menus.iter().find(|menu| menu.name == crate::i18n::tr("menu.markup")).unwrap();
            for &(key, name) in crate::controls::TOOL_KEYS {
                assert!(markup.items.iter().any(|item| matches!(
                    item,
                    gpui::OwnedMenuItem::Action { action, .. }
                        if action.as_any().downcast_ref::<DrawingCommand>().is_some_and(|command| command.0 == name)
                            && w.is_action_available(action.as_ref(), cx)
                )));
                assert_eq!(crate::chrome::help(name, "").trim(), key.to_ascii_uppercase());
            }
        });
        cx.dispatch_action(DrawingCommand("highlighter"));
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().tools.active),
            Some(Tool::Highlight)
        );
        cx.dispatch_action(ToolColor("green"));
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().tools.highlight),
            crate::annotations::COLORS[1]
        );
        cx.update(|w, cx| assert!(!w.is_action_available(&LineWidth("thin"), cx)));
        cx.dispatch_action(DrawingCommand("pencil"));
        cx.dispatch_action(LineWidth("thin"));
        assert_eq!(view.read_with(cx, |v, _| v.tab().tools.width), 2.);
        cx.dispatch_action(DrawingCommand("doneDrawing"));
        assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none()));
        cx.dispatch_action(Find);
        cx.update(|w, cx| assert!(!w.is_action_available(&DrawingCommand("pencil"), cx)));
        cx.simulate_keystrokes("p m r c e u s x");
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().state.query.clone()),
            "pmrceusx"
        );
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn default_pdf_viewer_is_available_without_an_open_document(cx: &mut TestAppContext) {
        let (_dir, _view, cx) = mount(cx);
        cx.dispatch_action(NewTab);
        cx.update(|w, cx| {
            let menus = cx.get_menus().unwrap();
            assert!(menus[0].items.iter().any(|item| matches!(
                item,
                gpui::OwnedMenuItem::Action { name, action, disabled: false, .. }
                    if name == crate::i18n::tr("menu.makeDefaultPdfViewer")
                        && action.as_any().is::<MakeDefaultPdfViewer>()
                        && w.is_action_available(action.as_ref(), cx)
            )));
        });
    }

    fn held(cx: &mut VisualTestContext, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: true,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
    }

    #[gpui::test]
    fn x11_repeats_navigation_and_typing_but_not_commands(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        view.update(cx, |v, _| v.x11_keys = Some(Default::default()));
        // x11 sends two ordinary presses and one release for a held key
        let repeat = |cx: &mut VisualTestContext, key| {
            cx.simulate_keystrokes(key);
            cx.simulate_keystrokes(key);
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            });
            cx.run_until_parked();
        };
        let dark = view.read_with(cx, |v, _| v.dark);
        repeat(cx, "d");
        assert_ne!(view.read_with(cx, |v, _| v.dark), dark);
        repeat(cx, "d");
        assert_eq!(view.read_with(cx, |v, _| v.dark), dark);
        repeat(cx, "right");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 3);
        cx.dispatch_action(NewTab);
        cx.dispatch_action(NewTab);
        repeat(cx, primary!("w"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 2);
        repeat(cx, primary!("w"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 1);
        repeat(cx, primary!("f"));
        repeat(cx, "d");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.query.clone()), "dd");
    }

    #[gpui::test]
    fn tab_shortcuts_act_once_and_menu_actions_still_work(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        cx.dispatch_action(NewTab);
        cx.simulate_keystrokes(primary!("t"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 3);
        for key in [
            primary!("t"),
            primary!("w"),
            primary!("shift-w"),
            primary!("n"),
            primary!("o"),
        ] {
            held(cx, key);
            assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 3, "held {key}");
        }
        cx.simulate_keystrokes(primary!("w"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 2);
        cx.dispatch_action(CloseTab);
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 1);
    }

    #[gpui::test]
    fn file_shortcuts_open_a_picker_and_a_separate_window(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        cx.update(|_, cx| cx.set_global(crate::Profile(view.read(cx).store.clone())));
        cx.simulate_keystrokes(primary!("o"));
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files && options.multiple && !options.directories);
            None
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |v, _| v.tab().info.is_some()));
        cx.simulate_keystrokes(primary!("n"));
        assert_eq!(cx.cx.update(|app| app.windows().len()), 2);
        cx.simulate_keystrokes(primary!("shift-w"));
        assert_eq!(cx.cx.update(|app| app.windows().len()), 1);
    }

    #[gpui::test]
    fn toolbar_shortcuts_resume_after_typing_in_find(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        let dark = view.read_with(cx, |v, _| v.dark);
        cx.simulate_keystrokes(primary!("f"));
        cx.simulate_keystrokes("d l i a v b g");
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.query, "dliavbg");
            assert_eq!(v.dark, dark);
            assert!(v.tab().tools.active.is_none());
        });
        cx.simulate_keystrokes("escape b g 3 enter right pageup left pagedown");
        view.read_with(cx, |v, _| {
            assert!(!v.tab().state.sidebar);
            assert_eq!(v.tab().state.page, 3);
        });
        let zoom = view.read_with(cx, |v, _| v.tab().state.zoom);
        cx.simulate_keystrokes(primary!("+"));
        assert!(view.read_with(cx, |v, _| v.tab().state.zoom > zoom));
        cx.simulate_keystrokes(primary!("-"));
        assert!(view.read_with(cx, |v, _| (v.tab().state.zoom - zoom).abs() < 0.001));
        cx.simulate_keystrokes("v shift-r a");
        view.read_with(cx, |v, _| {
            assert!(v.tab().state.fit);
            assert_eq!(v.tab().state.rotation, 90);
            assert!(v.tab().tools.active.is_some());
        });
        cx.simulate_keystrokes("escape d");
        assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none() && v.dark != dark));
    }

    #[gpui::test]
    fn text_editing_keeps_repeat_without_repeating_viewer_commands(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        held(cx, primary!("a"));
        assert!(view.read_with(cx, |v, _| v.selection.is_none()));
        held(cx, primary!("f"));
        assert_ne!(
            view.read_with(cx, |v, _| v.tab().state.panel.clone()),
            "search"
        );
        cx.simulate_keystrokes(primary!("f"));
        cx.simulate_keystrokes("a b c");
        held(cx, "backspace");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.query.clone()), "ab");
        held(cx, primary!("t"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 1);
        held(cx, primary!("w"));
        assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 1);
        cx.simulate_keystrokes(primary!("z"));
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().state.query.clone()),
            "abc"
        );
        cx.dispatch_action(input::SelectAll);
        cx.dispatch_action(input::Copy);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "abc");
    }
}
