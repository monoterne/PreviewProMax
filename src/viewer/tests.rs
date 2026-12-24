//! test gpui focus, input and rendering with a real worker and isolated files, preferences and
//! clipboard
use super::{Duration, SavedWindow, Shape, Storage, Tool, Viewer};
use crate::{
    annotations::{COLORS, Style},
    appearance::Appearance,
    menus,
    smoke::PDF,
};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, point, px, size};
use gpui::{TestAppContext, VisualTestContext, WindowAppearance};
use std::time::Instant;
use tempfile::TempDir;

pub(crate) fn mount(cx: &mut TestAppContext) -> (TempDir, Entity<Viewer>, &mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("viewer.pdf");
    std::fs::write(&path, PDF).unwrap();
    let store = Storage::isolated(dir.path().join("profile")).unwrap();
    cx.background_executor.allow_parking();
    cx.update(menus::setup);
    let (view, cx) = cx.add_window_view(|w, cx| {
        Viewer::new(store, SavedWindow::default(), vec![path], None, w, cx)
    });
    cx.simulate_resize(size(px(960.), px(760.)));
    // wait for the resized raster before changing links or focus because the old frame stays
    // visible
    wait(&view, cx, "initial page and thumbnail", |v| {
        let tab = v.tab();
        tab.text.contains_key(&1)
            && tab.image(1, true).is_some()
            && tab.wanted.iter().all(|key| tab.rasters.contains_key(key))
    });
    (dir, view, cx)
}

#[track_caller]
pub(crate) fn wait(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
    what: &str,
    ready: impl Fn(&Viewer) -> bool,
) {
    wait_until(cx, what, |cx| view.read_with(cx, |v, _| ready(v)));
}

#[track_caller]
pub(crate) fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    ready: impl Fn(&mut VisualTestContext) -> bool,
) {
    // the mupdf worker is a real os thread outside gpui's virtual test clock
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[track_caller]
pub(crate) fn type_target_query(view: &Entity<Viewer>, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("t a r g e t");
    wait(view, cx, "72 matches for 'target'", |v| {
        v.tab().hits.len() == 72
    });
}

fn primary(cx: &mut VisualTestContext, key: &str) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(&format!("{modifier}-{key}"));
}

#[gpui::test]
fn keyboard_navigation_and_virtualized_pages(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("right");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 2);
    cx.simulate_keystrokes("g");
    cx.simulate_keystrokes("2 4");
    cx.simulate_keystrokes("enter");
    wait(&view, cx, "last page", |v| {
        v.tab().image(24, false).is_some()
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 24);
        assert!(v.tab().image(1, false).is_none());
        assert!(!v.tab().text.contains_key(&1));
    });
    cx.simulate_resize(size(px(760.), px(560.)));
    cx.simulate_scale_factor_change(2.);
    cx.simulate_keystrokes("shift-r");
    if !view.read_with(cx, |v, _| v.dark) {
        cx.simulate_keystrokes("d");
    }
    wait(&view, cx, "rotated dark paper and thumbnail", |v| {
        v.dark_paper
            && [true, false].into_iter().all(|thumbnail| {
                v.tab()
                    .rasters
                    .keys()
                    .any(|k| k.page == 24 && k.thumbnail == thumbnail && k.rotation == 90)
            })
    });
    cx.simulate_keystrokes("l");
    wait(&view, cx, "light paper in dark appearance", |v| {
        v.dark
            && !v.dark_paper
            && v.tab()
                .rasters
                .keys()
                .any(|k| !k.thumbnail && k.rotation == 90)
    });
}

#[gpui::test]
fn inactive_cache_gives_recent_tabs_priority_without_growing_past_its_budget(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = mount(cx);
    view.update(cx, |v, _| {
        let (&key, raster) = v.tabs[0]
            .rasters
            .iter()
            .find(|(k, _)| !k.thumbnail)
            .unwrap();
        let raster = raster.clone();
        for last_active in [1, 3, 2] {
            v.tabs.push(super::Tab {
                last_active,
                rasters: [(key, raster.clone())].into(),
                ..Default::default()
            });
        }
        v.trim_inactive_rasters(raster.bytes());
        assert!(v.tabs[0].rasters.contains_key(&key));
        assert!(v.tabs[1].rasters.is_empty());
        assert!(v.tabs[2].rasters.contains_key(&key));
        assert!(v.tabs[3].rasters.is_empty());
    });
}

#[gpui::test]
fn navigation_shortcuts_leave_the_view_alone_at_its_limits(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    for (page, key, scroll) in [(1, "left pageup", 100.), (24, "right pagedown", 100.)] {
        view.update(cx, |v, cx| {
            v.jump(page, None, cx);
            v.scroll(0., scroll, cx);
        });
        let before = view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.page, page);
            v.tab().state.top
        });
        cx.simulate_keystrokes(key);
        view.read_with(cx, |v, _| {
            assert_eq!((v.tab().state.page, v.tab().state.top), (page, before));
        });
    }

    cx.simulate_resize(size(px(480.), px(760.)));
    view.read_with(cx, |v, _| {
        assert!(v.tab().state.fit);
        assert_eq!(v.tab().state.zoom, 0.4);
    });
    primary(cx, "-");
    view.read_with(cx, |v, _| assert!(v.tab().state.fit));
    primary(cx, "=");
    view.read_with(cx, |v, _| {
        assert!(!v.tab().state.fit);
        assert!(v.tab().state.zoom > 0.4);
    });
}

#[gpui::test]
fn closing_find_keeps_a_visible_match_but_respects_later_scrolling(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_resize(size(px(760.), px(900.)));
    cx.simulate_keystrokes("shift-r shift-r");
    primary(cx, "f");
    type_target_query(&view, cx);
    view.update_in(cx, |v, w, cx| {
        v.tab().engine.as_ref().unwrap().pause(true);
        v.select_hit(69, w, cx);
        w.focus(&v.focus, cx);
    });
    cx.run_until_parked();
    let check_match = |v: &Viewer| {
        let t = v.tab();
        assert_eq!((t.state.page, t.state.rotation), (24, 180));
        let [x, y, r, b] = t.hits[69].rects[0];
        let page = t.layout.page(24, &t.state);
        for at in [[x, y], [r, b]] {
            let [x, y] = page.at(crate::layout::rotate(at, 180));
            assert!((0.0..=v.view[0]).contains(&x), "x = {x}");
            assert!((0.0..=v.view[1]).contains(&y), "y = {y}");
        }
    };
    view.read_with(cx, |v, _| check_match(v));
    cx.simulate_keystrokes("b");
    view.read_with(cx, |v, _| {
        assert!(!v.tab().state.sidebar);
        check_match(v);
        v.tab().engine.as_ref().unwrap().pause(false);
    });
    wait(&view, cx, "rotated match", |v| !v.tab().holding);
    // keep the find index for f3, but a new page jump takes precedence
    cx.simulate_keystrokes("b");
    for page in [18, 24] {
        view.update(cx, |v, cx| v.jump(page, None, cx));
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("b");
    view.read_with(cx, |v, _| {
        let t = v.tab();
        assert_eq!(t.state.selected, Some(69));
        assert!(t.layout.page(24, &t.state).y >= 0.);
    });
    view.update(cx, |v, cx| v.scroll(0., -5000., cx));
    let scrolled = view.read_with(cx, |v, _| v.tab().state.page);
    assert!(scrolled < 24);
    cx.simulate_keystrokes("b");
    view.read_with(cx, |v, _| assert_eq!(v.tab().state.page, scrolled));
}

#[gpui::test]
fn find_focus_wrapping_and_tab_restoration(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    assert!(view.read_with(cx, |v, _| v.tab().saved_state().results_view.is_none()));
    type_target_query(&view, cx);
    assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none()));
    cx.simulate_keystrokes("enter");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.selected), Some(0));
    for key in ["f3", "alt-f3", "ctrl-f3", "cmd-f3"] {
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: key == "f3",
            prefer_character_input: false,
        });
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().state.selected),
            Some(0),
            "{key}"
        );
    }
    cx.simulate_keystrokes("f3");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.selected), Some(1));
    cx.simulate_keystrokes("shift-f3 shift-enter");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.selected), Some(71));
    wait(&view, cx, "Find scroll", |v| {
        v.tab().image(24, false).is_some()
    });
    primary(cx, "t");
    view.read_with(cx, |v, _| {
        assert!(v.tab().info.is_none());
        assert!(v.tabs[0].wanted.is_empty());
        assert!(v.tabs[0].displayed.is_empty());
        assert!(v.tabs[0].image(24, false).is_some());
    });
    cx.simulate_keystrokes("ctrl-tab");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.tab().state.panel, "search");
        assert_eq!(v.search.read(cx).content, "target");
        assert_eq!(v.tab().state.selected, Some(71));
    });
    primary(cx, "f");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().state.panel.clone()),
        "pages"
    );
    view.update_in(cx, |v, w, cx| {
        assert!(v.tab().saved_state().results_view.is_some());
        v.command("find", w, cx);
        v.command("clearFind", w, cx);
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.tab().saved_state().results_view.is_none()));
}

fn location(view: &Entity<Viewer>, cx: &VisualTestContext, relative: [f32; 2]) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let [x, y] = v.tab().layout.page(1, &v.tab().state).at(relative);
        point(px(x + v.side), px(y + v.top))
    })
}

fn drag(cx: &mut VisualTestContext, a: Point<Pixels>, b: Point<Pixels>) {
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
}

fn glyph(view: &Entity<Viewer>, cx: &VisualTestContext, i: usize) -> Point<Pixels> {
    let [l, t, r, b] = view.read_with(cx, |v, _| v.tab().text[&1].glyphs[i].rect);
    location(view, cx, [(l + r) / 2., (t + b) / 2.])
}

#[gpui::test]
fn text_tools_apply_on_release_and_stay_ready_for_another_drag(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    click_button(cx, "drawingTools");
    click_button(cx, "highlighter");
    let [a, b, c, d] = [0, 3, 6, 10].map(|i| glyph(&view, cx, i));
    cx.simulate_click(a, Modifiers::none());
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert!(v.selection.is_some());
        assert!(v.edits().unwrap().markup().is_empty());
    });
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    click_button(cx, "green");
    drag(cx, d, c);
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Highlight));
        assert!(v.selection.is_none() && v.toast.is_none());
        let marks = v.edits().unwrap().markup();
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].range, Some(0..4));
        assert_eq!(marks[0].style, Style::Highlight(COLORS[3]));
        assert_eq!(marks[1].range, Some(6..11));
        assert_eq!(marks[1].style, Style::Highlight(COLORS[1]));
    });
    click_button(cx, "undo");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().markup().len()),
        1
    );
    for (name, style) in [
        ("underline", Style::Underline),
        ("strikethrough", Style::Strike),
    ] {
        click_button(cx, name);
        drag(cx, c, d);
        view.read_with(cx, |v, _| {
            assert_eq!(v.edits().unwrap().markup().last().unwrap().style, style);
            assert!(v.selection.is_none());
        });
    }
    click_button(cx, "selectText");
    drag(cx, c, d);
    click_button(cx, "removeMarkup");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().markup().len()),
        1
    );
}

#[gpui::test]
fn selected_text_accepts_one_shot_highlights_without_arming_a_tool(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let [a, b] = [0, 3].map(|i| glyph(&view, cx, i));
    drag(cx, a, b);
    cx.simulate_keystrokes("m");
    view.read_with(cx, |v, _| {
        assert!(v.tab().tools.active.is_none());
        assert_eq!(
            v.edits().unwrap().markup()[0].style,
            Style::Highlight(COLORS[3])
        );
    });
    drag(cx, a, b);
    click_button(cx, "drawingTools");
    click_button(cx, "pink");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Select));
        assert_eq!(
            v.edits().unwrap().markup()[0].style,
            Style::Highlight(COLORS[4])
        );
        assert_eq!(v.tab().tools.ink, COLORS[0]);
    });
}

#[gpui::test]
fn changing_tools_cancels_the_unfinished_gesture(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("m");
    let [a, b] = [0, 3].map(|i| glyph(&view, cx, i));
    for command in ["p", "m", "escape"] {
        cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
        cx.simulate_keystrokes(command);
        cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |v, _| {
            assert!(v.selection.is_none() && v.selecting.is_none() && v.stroke.is_none());
            assert!(v.edits().unwrap().drawings().is_empty());
            assert!(v.edits().unwrap().markup().is_empty());
        });
    }
}

#[gpui::test]
fn tools_and_colors_belong_to_each_tab(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 3 0 m 5");
    view.update_in(cx, |v, w, cx| {
        v.open_paths(vec![dir.path().join("viewer.pdf")], w, cx)
    });
    wait(&view, cx, "second tab", |v| {
        v.active == 1 && v.tab().info.is_some()
    });
    view.read_with(cx, |v, _| {
        let tools = &v.tab().tools;
        assert!(tools.active.is_none());
        assert_eq!(
            (tools.ink, tools.width, tools.highlight),
            (COLORS[0], 4., COLORS[3])
        );
    });
    cx.simulate_keystrokes("r 2 ctrl-tab");
    view.read_with(cx, |v, _| {
        let tools = &v.tab().tools;
        assert_eq!(tools.active, Some(Tool::Highlight));
        assert_eq!(
            (tools.ink, tools.width, tools.highlight),
            (COLORS[2], 8., COLORS[4])
        );
    });
    cx.simulate_keystrokes("ctrl-tab");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Draw(Shape::Rectangle)));
        assert_eq!(v.tab().tools.ink, COLORS[1]);
    });
}

#[gpui::test]
fn mouse_selection_and_drawing_history_follow_the_document(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 1 8");
    let a = location(&view, cx, [0.4, 0.15]);
    let b = location(&view, cx, [0.6, 0.25]);
    drag(cx, a, b);
    cx.simulate_keystrokes("x");
    view.read_with(cx, |v, _| {
        let ink = v.edits().unwrap().drawings();
        assert_eq!(ink.len(), 1);
        assert_eq!(ink[0].kind, Shape::Pencil);
        assert_eq!(ink[0].color, COLORS[0]);
        assert_eq!(ink[0].width, 2.);
    });
    let [a, b] = [0, 5].map(|i| glyph(&view, cx, i));
    drag(cx, a, b);
    primary(cx, "c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "Page 1");
    cx.simulate_keystrokes("shift-y");
    view.read_with(cx, |v, _| {
        let marks = v.edits().unwrap().markup();
        assert_eq!(marks[0].style, Style::Highlight(COLORS[3]));
        assert_eq!(marks[0].range, Some(0..6));
    });
    primary(cx, "t");
    cx.simulate_keystrokes("ctrl-shift-tab");
    primary(cx, "f");
    cx.simulate_keystrokes("a");
    primary(cx, "z");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.query, "");
        assert_eq!(v.edits().unwrap().markup().len(), 1);
    });
    cx.simulate_keystrokes("escape");
    primary(cx, "z");
    view.read_with(cx, |v, _| {
        assert!(v.edits().unwrap().markup().is_empty());
        assert_eq!(v.edits().unwrap().drawings().len(), 1);
    });
    primary(cx, "shift-z");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().markup().len()),
        1
    );
}

fn encrypted_pdf(dir: &TempDir) -> std::path::PathBuf {
    use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
    let encrypted = dir.path().join("encrypted.pdf");
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_owner_password("owner")
        .set_user_password("reader");
    let mut file = std::fs::File::create(&encrypted).unwrap();
    PdfDocument::from_copied_bytes(PDF)
        .unwrap()
        .write_to_with_options(&mut file, options)
        .unwrap();
    encrypted
}

#[gpui::test]
fn password_protected_find_state_stays_in_memory(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let encrypted = encrypted_pdf(&dir);
    view.read_with(cx, |v, _| {
        let older = SavedWindow {
            tabs: vec![super::SavedTab {
                path: encrypted.clone(),
                query: "private-old-query".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        v.store.save(older.clone()).unwrap();
        v.store.archive(&older.id, None).unwrap();
    });
    primary(cx, "f");
    cx.simulate_keystrokes("a b e");
    view.update_in(cx, |v, w, cx| v.open_paths(vec![encrypted], w, cx));
    wait(&view, cx, "password prompt", |v| v.modal == Some(false));
    cx.simulate_keystrokes("r e a d e r enter");
    wait(&view, cx, "unlocked PDF", |v| v.tabs.len() == 2);
    primary(cx, "f");
    type_target_query(&view, cx);
    view.update_in(cx, |v, w, cx| {
        v.select_hit(69, w, cx);
        v.save(false);
        assert_eq!(v.tab().state.query, "target");
        assert_eq!(v.tab().state.selected, Some(69));
        assert!(v.tab().state.results_top > 0.);
        assert!(v.tab().state.results_view.is_some());
    });

    let profile = dir.path().join("profile");
    let json = std::fs::read_to_string(profile.join("sessions.json")).unwrap();
    assert!(!json.contains("private-old-query"));
    assert!(!json.contains("target"));
    assert!(!json.contains("reader"));
    let saved = Storage::isolated(profile).unwrap().restore();
    let tabs = &saved[0].tabs;
    assert_eq!(tabs[0].query, "abe");
    assert_eq!(tabs[1].page, 24);
    assert!(tabs[1].query.is_empty());
    assert_eq!(tabs[1].selected, None);
    assert_eq!(tabs[1].results_top, 0.);
    assert_eq!(tabs[1].results_view, None);
}

#[gpui::test]
fn invalid_files_and_canceled_passwords_keep_the_active_pdf(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let original = view.read_with(cx, |v, _| v.tab().id);
    let bad = dir.path().join("invalid.pdf");
    std::fs::write(&bad, b"invalid").unwrap();
    let encrypted = encrypted_pdf(&dir);
    primary(cx, "f");
    cx.simulate_keystrokes("a b");
    view.update_in(cx, |v, w, cx| v.open_paths(vec![bad], w, cx));
    wait(&view, cx, "rejected document", |v| v.pending.is_none());
    cx.simulate_keystrokes("e");
    view.update_in(cx, |v, w, cx| {
        assert!(v.search.read(cx).focus_handle.is_focused(w));
        assert_eq!(v.search.read(cx).content, "abe");
        assert!(v.tab().tools.active.is_none());
        v.open_paths(vec![encrypted.clone()], w, cx);
    });
    wait(&view, cx, "password prompt", |v| v.modal == Some(false));
    primary(cx, "o");
    assert_eq!(view.read_with(cx, |v, _| v.modal), Some(false));
    cx.simulate_keystrokes("b a d enter");
    wait(&view, cx, "wrong password retry", |v| v.modal == Some(true));
    cx.simulate_keystrokes("r e a d e r tab");
    enter(cx);
    wait(&view, cx, "Cancel via keyboard", |v| v.pending.is_none());
    view.update_in(cx, |v, w, cx| {
        assert!(v.search.read(cx).focus_handle.is_focused(w));
        assert!(v.modal.is_none());
        assert!(v.password.read(cx).content.is_empty());
        assert_eq!(v.tabs.len(), 1);
        assert_eq!(v.tab().id, original);
        assert!(v.tab().image(1, false).is_some());
        v.open_paths(vec![encrypted], w, cx);
    });

    use gpui::{ExternalPaths, FileDropEvent};
    wait(&view, cx, "second password prompt", |v| {
        v.modal == Some(false)
    });
    let dropped = dir.path().join("dropped.pdf");
    std::fs::write(&dropped, PDF).unwrap();
    let position = point(px(420.), px(300.));
    cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(vec![dropped.clone()].into()),
    });
    cx.simulate_event(FileDropEvent::Submit { position });
    view.read_with(cx, |v, _| {
        assert_eq!(v.modal, Some(false));
        assert_eq!(v.tabs.len(), 1);
    });
    cx.simulate_keystrokes("escape");
    wait(&view, cx, "dropped document", |v| v.pending.is_none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.tabs.len(), 2);
        assert_eq!(v.tab().state.path, dropped);
    });
}

#[gpui::test]
fn palette_width_shapes_and_eraser_on_rotated_paper(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("r");
    for (index, expected) in COLORS.iter().enumerate() {
        cx.simulate_keystrokes(&(index + 1).to_string());
        assert_eq!(view.read_with(cx, |v, _| v.tab().tools.ink), *expected);
    }
    let a = location(&view, cx, [0.35, 0.15]);
    let b = location(&view, cx, [0.55, 0.35]);
    cx.simulate_keystrokes("2 0");
    drag(cx, a, b);
    cx.simulate_keystrokes("c 4 9");
    drag(cx, a, b);
    let center = view.read_with(cx, |v, _| {
        let drawings = v.edits().unwrap().drawings();
        assert_eq!(drawings.len(), 2);
        let (rectangle, circle) = (&drawings[0], &drawings[1]);
        assert_eq!(
            (rectangle.kind, rectangle.color, rectangle.width),
            (Shape::Rectangle, COLORS[1], 8.)
        );
        assert_eq!(
            (circle.kind, circle.color, circle.width),
            (Shape::Circle, COLORS[3], 4.)
        );
        let [a, b] = [circle.points[0], circle.points[1]];
        let [w, h] = v.tab().info.as_ref().unwrap().pages[0];
        assert!(((b[0] - a[0]) * w - (b[1] - a[1]) * h).abs() < 0.001);
        [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
    });
    cx.simulate_keystrokes("shift-r");
    wait(&view, cx, "rotated paper", |v| {
        v.tab()
            .rasters
            .keys()
            .any(|k| k.page == 1 && !k.thumbnail && k.rotation == 90)
    });
    let rotated = location(&view, cx, crate::layout::rotate(center, 90));
    cx.simulate_keystrokes("e");
    cx.simulate_click(rotated, Modifiers::none());
    view.read_with(cx, |v, _| {
        let drawings = v.edits().unwrap().drawings();
        assert_eq!(drawings.len(), 1);
        assert_eq!(drawings[0].kind, Shape::Rectangle);
    });
    primary(cx, "z");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().drawings().len()),
        2
    );
}

// send key release explicitly to activate buttons after simulated presses
pub(crate) fn enter(cx: &mut VisualTestContext) {
    activate_button(cx, "enter");
}

fn activate_button(cx: &mut VisualTestContext, key: &'static str) {
    cx.run_until_parked();
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
    });
    cx.run_until_parked();
}

#[gpui::test]
fn markup_covers_unloaded_pages_and_undo_is_atomic(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let count = |v: &Viewer| v.edits().unwrap().markup().len();
    assert!(view.read_with(cx, |v, _| !v.tab().text.contains_key(&24)));
    primary(cx, "a");
    cx.simulate_keystrokes("shift-y");
    wait(&view, cx, "all selected pages", |v| count(v) == 24);
    primary(cx, "z");
    assert_eq!(view.read_with(cx, |v, _| count(v)), 0);
    primary(cx, "shift-z");
    assert_eq!(view.read_with(cx, |v, _| count(v)), 24);
    primary(cx, "a");
    cx.simulate_keystrokes("shift-backspace");
    assert_eq!(view.read_with(cx, |v, _| count(v)), 0);
    primary(cx, "z");
    assert_eq!(view.read_with(cx, |v, _| count(v)), 24);
}

#[gpui::test]
fn closing_a_restoring_window_archives_its_complete_tab_list(cx: &mut TestAppContext) {
    let (dir, first, source) = mount(cx);
    let store = first.update(source, |v, _| {
        v.save(false);
        v.store.clone()
    });
    let live = store.restore();
    let mut saved = SavedWindow {
        tabs: live[0].tabs.clone(),
        active: 1,
        ..Default::default()
    };
    saved.tabs.push(super::SavedTab {
        path: encrypted_pdf(&dir),
        page: 17,
        ..Default::default()
    });
    store.save(saved.clone()).unwrap();

    let mut app = source.cx.clone();
    let (second, target) =
        app.add_window_view(|w, cx| Viewer::new(store.clone(), saved.clone(), vec![], None, w, cx));
    wait(&second, target, "startup password", |v| v.modal.is_some());
    // saving on deactivation must leave both windows set to reopen
    second.update(target, |v, _| v.deactivate());
    assert_eq!(store.restore().len(), 2);
    assert!(target.simulate_close());
    target.update(|w, _| w.remove_window());
    target.run_until_parked();

    let reopened = Storage::isolated(dir.path().join("profile")).unwrap();
    let open = reopened.restore();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, live[0].id);
    let recent = reopened
        .recent()
        .into_iter()
        .find(|w| w.id == saved.id)
        .unwrap();
    assert_eq!(recent.tabs, saved.tabs);
    assert_eq!(recent.active, saved.active);
}

#[gpui::test]
fn quitting_during_a_manual_restore_keeps_the_live_window(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let saved = SavedWindow {
        tabs: vec![super::SavedTab {
            path: encrypted_pdf(&dir),
            page: 17,
            ..Default::default()
        }],
        ..Default::default()
    };
    view.update_in(cx, |v, w, cx| {
        v.store.save(saved.clone()).unwrap();
        v.store.archive(&saved.id, None).unwrap();
        // start a manual restore before the delayed save for this page runs
        v.go(7, None, w, cx);
        v.command("newTab", w, cx);
        v.restore(saved.clone(), w, cx);
    });
    wait(&view, cx, "manual restore password", |v| v.modal.is_some());
    assert!(cx.simulate_close());
    let reopened = Storage::isolated(dir.path().join("profile")).unwrap();
    let live = reopened.restore();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].tabs[0].page, 7);
    assert!(
        reopened
            .recent()
            .iter()
            .any(|w| w.id == saved.id && w.tabs == saved.tabs)
    );
}

#[gpui::test]
fn incomplete_startup_preserves_the_original_window_in_recents(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile");
    let store = Storage::isolated(profile.clone()).unwrap();
    let first = dir.path().join("first.pdf");
    let missing = dir.path().join("offline.pdf");
    std::fs::write(&first, PDF).unwrap();
    let saved = SavedWindow {
        tabs: vec![
            super::SavedTab {
                path: first.clone(),
                ..Default::default()
            },
            super::SavedTab {
                path: missing.clone(),
                page: 17,
                ..Default::default()
            },
        ],
        active: 1,
        ..Default::default()
    };
    store.save(saved.clone()).unwrap();
    cx.background_executor.allow_parking();
    cx.update(menus::setup);
    let (view, cx) =
        cx.add_window_view(|w, cx| Viewer::new(store, saved.clone(), vec![], None, w, cx));
    wait(&view, cx, "partial startup", |v| v.restoring.is_none());
    view.update(cx, |v, _| v.save(false));
    std::fs::write(&missing, PDF).unwrap();
    let reopened = Storage::isolated(profile).unwrap();
    let live = reopened.restore();
    assert_eq!(live.len(), 1);
    assert_ne!(live[0].id, saved.id);
    assert_eq!(live[0].tabs.len(), 1);
    assert_eq!(live[0].tabs[0].path, first);
    let original = reopened
        .recent()
        .into_iter()
        .find(|w| w.id == saved.id)
        .unwrap();
    assert_eq!(original.tabs, saved.tabs);
    view.update_in(cx, |v, w, cx| v.restore(original, w, cx));
    wait(&view, cx, "reconnected document", |v| v.pending.is_none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.path, missing);
        assert_eq!(v.tab().state.page, 17);
    });
}

#[gpui::test]
fn restore_tracks_the_original_slot_when_files_are_missing(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let tab = |name: &str| super::SavedTab {
        path: dir.path().join(name),
        ..Default::default()
    };
    for name in ["first.pdf", "last.pdf"] {
        std::fs::write(dir.path().join(name), PDF).unwrap();
    }
    for tabs in [
        vec![tab("gone.pdf"), tab("first.pdf"), tab("last.pdf")],
        vec![tab("gone.pdf")],
    ] {
        view.update_in(cx, |v, w, cx| {
            v.restore(
                SavedWindow {
                    frame: Some(super::WindowFrame {
                        size: if tabs.len() > 1 {
                            [900., 600.]
                        } else {
                            [800., 500.]
                        },
                        ..Default::default()
                    }),
                    tabs,
                    active: 1,
                    ..Default::default()
                },
                w,
                cx,
            )
        });
        wait(&view, cx, "restored documents", |v| {
            v.pending.is_none() && v.restoring.is_none()
        });
        cx.update(|w, _| {
            assert_eq!(
                w.window_bounds().get_bounds().size,
                size(px(900.), px(600.))
            )
        });
        view.read_with(cx, |v, _| {
            assert_eq!(v.tabs.len(), 3);
            assert_eq!(v.tab().state.path, dir.path().join("first.pdf"));
        });
    }
}

#[gpui::test]
fn later_navigation_cancels_pending_find_and_new_tabs_start_in_reading_mode(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = mount(cx);
    view.update_in(cx, |v, w, cx| {
        v.tab_mut().searching = true;
        v.move_hit(1, w, cx);
        assert!(v.tab().pending_hit.is_some());
        v.go(3, None, w, cx);
        assert!(v.tab().pending_hit.is_none());
        for command in ["zoomIn", "fitWidth", "rotatePages"] {
            v.move_hit(1, w, cx);
            v.command(command, w, cx);
            assert!(v.tab().pending_hit.is_none(), "{command}");
        }
        v.move_hit(1, w, cx);
    });
    cx.simulate_keystrokes("e");
    assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_some()));
    primary(cx, "t");
    view.read_with(cx, |v, _| {
        assert!(v.tab().tools.active.is_none());
        assert!(v.tabs[0].pending_hit.is_none());
    });
}

#[gpui::test]
fn roving_focus_reveals_tabs_before_activation(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_resize(size(px(1440.), px(600.)));
    for _ in 0..9 {
        primary(cx, "t");
    }
    assert_eq!(view.read_with(cx, |v, _| v.tab_offset), 0.);
    cx.simulate_resize(size(px(640.), px(600.)));
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.tab_offset > 0.));
    view.update_in(cx, |v, w, cx| w.focus(&v.tab_focus, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("home right left");
    view.read_with(cx, |v, _| {
        assert_eq!((v.active, v.tab_cursor), (9, 0));
        assert_eq!(v.tab_offset, 0.);
    });
    enter(cx);
    assert_eq!(view.read_with(cx, |v, _| v.active), 0);
    cx.simulate_keystrokes("end");
    view.read_with(cx, |v, _| {
        assert_eq!((v.active, v.tab_cursor), (0, 9));
        assert!(v.tab_offset > 0.);
        assert_eq!(v.tab().state.page, 1);
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: point(px(120.), px(104.)),
        delta: gpui::ScrollDelta::Pixels(point(px(20000.), px(0.))),
        ..Default::default()
    });
    view.update_in(cx, |v, w, _| {
        assert_eq!(v.tab_offset, 0.);
        assert_eq!(v.active, 0);
        assert!(v.tab_cursor < 9 && v.tab_focus.is_focused(w));
    });
    cx.simulate_keystrokes("right");
    enter(cx);
    view.read_with(cx, |v, _| assert_eq!(v.active, v.tab_cursor));
}

#[gpui::test]
fn keyboard_reveals_links_outside_the_visible_part_of_a_page(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    view.update(cx, |v, cx| {
        let tab = v.tab_mut();
        let links = tab.links.get_mut(&1).unwrap();
        links.retain(|l| l.target == crate::pdf::Target::Page(12));
        let mut hidden = links[0].clone();
        hidden.rect = [0.1, 0.93, 0.4, 0.96];
        hidden.target = crate::pdf::Target::Page(20);
        links.push(hidden);
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-tab");
    view.read_with(cx, |v, _| {
        let t = v.tab();
        let [_, y] = t.layout.page(1, &t.state).at([0.4, 0.96]);
        assert!(y > 0. && y <= v.view[1]);
    });
    enter(cx);
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 20);
}

#[gpui::test]
fn blank_paper_and_cancelled_link_click_do_nothing(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let blank = location(&view, cx, [0.65, 0.24]);
    cx.simulate_click(blank, Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.selection.is_none()));
    let center = view.read_with(cx, |v, _| {
        let [x, y, r, b] = v.tab().links[&1]
            .iter()
            .find(|l| l.target == crate::pdf::Target::Page(12))
            .unwrap()
            .rect;
        [(x + r) / 2., (y + b) / 2.]
    });
    let link = location(&view, cx, center);
    drag(cx, link, blank);
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 1);
    cx.simulate_click(link, Modifiers::none());
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 12);
}

fn click_button(cx: &mut VisualTestContext, name: &'static str) {
    let bounds = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

#[gpui::test]
fn drawing_bar_stays_open_across_edits_and_navigation(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let dark = view.read_with(cx, |v, _| v.dark);
    click_button(cx, "drawingTools");
    click_button(cx, "pencil");
    let pt = location(&view, cx, [0.3, 0.2]);
    cx.simulate_click(pt, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.edits().unwrap().drawings()[0].color, COLORS[0]);
        assert_eq!(v.tab().tools.active, Some(Tool::Draw(Shape::Pencil)));
    });
    click_button(cx, "darkMode");
    click_button(cx, "nextPage");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 2);
        assert_ne!(v.dark, dark);
        assert_eq!(v.tab().tools.active, Some(Tool::Draw(Shape::Pencil)));
    });
    click_button(cx, "eraser");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().tools.active),
        Some(Tool::Erase)
    );
    click_button(cx, "drawingTools");
    assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none()));
}

#[gpui::test]
fn drawing_controls_fit_and_accept_clicks_at_all_widths(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    for width in [480., 560., 680., 801., 859., 860., 960., 1060., 1320.] {
        if cfg!(windows) && width < 680. {
            continue;
        }
        cx.simulate_resize(size(px(width), px(320.)));
        let top = view.read_with(cx, |v, _| v.top);
        click_button(cx, "drawingTools");
        let bottom = view.read_with(cx, |v, _| v.top);
        for id in [
            "selectText",
            "pencil",
            "highlighter",
            "removeMarkup",
            "red",
            "white",
            "thick",
            "doneDrawing",
        ] {
            let b = cx.debug_bounds(id).unwrap();
            assert!(
                b.left() >= px(0.)
                    && b.right() <= px(width)
                    && b.top() >= px(top)
                    && b.bottom() <= px(bottom),
                "{id} at {width}: {b:?}"
            );
        }
        click_button(cx, "pencil");
        click_button(cx, "green");
        click_button(cx, "thick");
        click_button(cx, "highlighter");
        click_button(cx, "blue");
        view.read_with(cx, |v, _| {
            let tools = &v.tab().tools;
            assert_eq!(tools.active, Some(Tool::Highlight));
            assert_eq!(
                (tools.ink, tools.width, tools.highlight),
                (COLORS[1], 8., COLORS[2])
            );
        });
        click_button(cx, "doneDrawing");
        assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none()));
    }
}

#[gpui::test]
fn edits_wait_for_prior_markup_including_undo_and_quit(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    view.update_in(cx, |v, w, cx| {
        v.command("selectAll", w, cx);
        v.command("underline", w, cx);
        v.command("selectAll", w, cx);
        v.command("strikethrough", w, cx);
        v.selection = Some(super::Selection {
            start: (1, 0),
            end: (1, 3),
        });
        v.command("underline", w, cx);
        v.command("undo", w, cx);
        v.finish_writes(0).unwrap();
        let marks = v.edits().unwrap().markup();
        assert_eq!(marks.len(), 48);
        assert!(marks[..24].iter().all(|m| m.style == Style::Underline));
        assert!(marks[24..].iter().all(|m| m.style == Style::Strike));
        v.command("redo", w, cx);
        assert_eq!(v.edits().unwrap().markup().len(), 49);
    });
}

#[gpui::test]
fn pending_markup_survives_switch_and_close(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let (store, key) = view.update_in(cx, |v, w, cx| {
        let key = v.tab().info.as_ref().unwrap().fingerprint.clone();
        v.command("selectAll", w, cx);
        v.command("underline", w, cx);
        v.command("newTab", w, cx);
        v.close_tab(0, w, cx);
        assert_eq!(v.tabs.len(), 2);
        (v.store.clone(), key)
    });
    wait(&view, cx, "close after saving", |v| {
        v.tabs.len() == 1 && v.histories.is_empty()
    });
    assert_eq!(
        super::Annotations::open(&store, &key)
            .unwrap()
            .markup()
            .len(),
        24
    );
}

#[gpui::test]
fn duplicate_tabs_share_history_and_background_close_keeps_selection(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let first = location(&view, cx, [0.45, 0.20]);
    cx.simulate_keystrokes("p 1");
    cx.simulate_click(first, Modifiers::none());
    view.update_in(cx, |v, w, cx| {
        v.open_paths(vec![dir.path().join("viewer.pdf")], w, cx)
    });
    wait(&view, cx, "duplicate tab", |v| {
        v.active == 1 && v.tab().text.contains_key(&1)
    });
    primary(cx, "z");
    assert!(view.read_with(cx, |v, _| v.edits().unwrap().drawings().is_empty()));
    primary(cx, "shift-z");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().drawings().len()),
        1
    );
    view.update_in(cx, |v, w, cx| {
        v.selection = Some(super::Selection {
            start: (1, 0),
            end: (1, 4),
        });
        v.close_tab(0, w, cx);
    });
    cx.simulate_keystrokes("u");
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().markup().len()),
        1
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui::test]
fn tab_strip_actions_follow_the_last_tab_and_the_window_edge(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.update(|_, cx| {
        cx.set_reduce_motion(true);
        cx.set_global(crate::Profile(view.read(cx).store.clone()));
    });
    // at 960 points two 200-point tabs and a four-point gap should leave the old plus target
    // inactive
    let click = |cx: &mut VisualTestContext, x| {
        let y = view.read_with(cx, |v, _| v.top - 19.);
        cx.simulate_click(point(px(x), px(y)), Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, 240.);
    assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 2);
    click(cx, 240.);
    assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 2);
    click(cx, 444.);
    assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 3);
    // once the strip scrolls, both actions keep their own hit targets
    cx.simulate_resize(size(px(680.), px(560.)));
    for _ in 0..6 {
        primary(cx, "t");
    }
    click(cx, 612.);
    assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 10);
    click(cx, 652.);
    assert_eq!(cx.cx.update(|app| app.windows().len()), 2);
    assert_eq!(view.read_with(cx, |v, _| v.tabs.len()), 10);
}

#[gpui::test]
fn tab_clicks_before_a_redraw_still_target_the_original_tabs(cx: &mut TestAppContext) {
    use gpui::{MouseDownEvent, MouseUpEvent, PlatformInput};
    let (_dir, view, cx) = mount(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    // at this width four tabs share the strip just below the width cap
    cx.simulate_resize(size(px(900.), px(760.)));
    for _ in 0..3 {
        primary(cx, "t");
    }
    let second = view.read_with(cx, |v, _| v.tabs[1].id);
    cx.update(|w, cx| {
        // dispatch in a single update to keep the previous frame's listeners
        let click = |x, click_count, w: &mut gpui::Window, cx: &mut gpui::App| {
            let position = point(px(x), px(68.));
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
        };
        click(790., 1, w, cx); // close the last tab twice
        click(790., 2, w, cx);
        click(193., 1, w, cx); // close the first tab
        click(310., 1, w, cx); // activate the original second tab
        assert_eq!(view.read(cx).tabs.len(), 2);
        assert_eq!(view.read(cx).tab().id, second);
        click(591., 1, w, cx); // close the original third tab twice
        click(591., 2, w, cx);
        assert_eq!(view.read(cx).tabs.len(), 1);
        assert_eq!(view.read(cx).tab().id, second);
    });
    assert_eq!(cx.cx.update(|app| app.windows().len()), 1);
}

#[gpui::test]
fn explicitly_closing_the_last_tab_archives_the_window(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let store = view.read_with(cx, |v, _| v.store.clone());
    primary(cx, "w");
    assert_eq!(store.recent().len(), 1);
    assert!(store.restore().is_empty());
}

#[gpui::test]
fn late_copy_after_deactivation_does_not_replace_the_clipboard(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    view.update_in(cx, |v, w, cx| {
        v.command("selectAll", w, cx);
        v.command("copy", w, cx);
        let id = v.tab().id;
        let generation = v.tab().copy_id;
        v.deactivate();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("newer".into()));
        v.event(id, super::Event::Copied(generation, "late".into()), w, cx);
    });
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "newer");
}

#[gpui::test]
fn arrows_switch_tools_and_escape_returns_to_the_toolbar(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("a");
    enter(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().tools.active),
        Some(Tool::Draw(Shape::Pencil))
    );
    cx.simulate_keystrokes("3 right");
    activate_button(cx, "space");
    view.read_with(cx, |v, _| {
        let tools = &v.tab().tools;
        assert_eq!(tools.active, Some(Tool::Highlight));
        assert_eq!((tools.ink, tools.highlight), (COLORS[2], COLORS[3]));
    });
    cx.simulate_keystrokes("2 e m");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Highlight));
        assert_eq!(v.tab().tools.highlight, COLORS[1]);
    });
    cx.simulate_keystrokes("m");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().tools.active),
        Some(Tool::Select)
    );
    cx.simulate_keystrokes("escape");
    view.update_in(cx, |v, w, _| {
        assert!(v.tab().tools.active.is_none());
        assert!(v.tools_button.is_focused(w));
    });
}

#[gpui::test]
fn x11_shortcuts_recover_from_a_release_in_another_window(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let dark = view.update(cx, |v, _| {
        v.x11_keys = Some(Default::default());
        v.dark
    });
    cx.simulate_keystrokes("d");
    assert_ne!(view.read_with(cx, |v, _| v.dark), dark);
    view.update(cx, |v, _| v.deactivate());
    cx.simulate_keystrokes("d");
    assert_eq!(view.read_with(cx, |v, _| v.dark), dark);
}

#[gpui::test]
fn held_keys_repeat_navigation_but_not_appearance_toggles(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("d");
    let dark = view.read_with(cx, |v, _| v.dark);
    for key in ["d", "right"] {
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
    }
    view.read_with(cx, |v, _| {
        assert_eq!((v.dark, v.tab().state.page), (dark, 2))
    });
}

#[gpui::test]
fn panning_an_offscreen_foldout_does_not_cancel_queued_find(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    // give the shared scrollbar some travel while the last pages stay centered
    view.update(cx, |v, _| {
        v.tab_mut().info.as_mut().unwrap().pages[2] = [792., 612.];
    });
    cx.simulate_resize(size(px(760.), px(900.)));
    view.update(cx, |v, cx| v.jump(24, None, cx));
    wait(&view, cx, "last page", |v| {
        v.tab().image(24, false).is_some()
    });
    view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(true));
    primary(cx, "f");
    cx.simulate_keystrokes("t a r g e t enter");
    view.read_with(cx, |v, _| assert_eq!(v.tab().pending_hit, Some(1)));
    cx.simulate_event(gpui::ScrollEvent {
        position: point(px(420.), px(400.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-36.), px(0.))),
        ..Default::default()
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.left, 36.);
        assert_eq!(v.tab().pending_hit, Some(1));
        v.tab().engine.as_ref().unwrap().pause(false);
    });
    wait(&view, cx, "first result", |v| {
        !v.tab().searching && !v.tab().holding
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.selected, Some(0));
        assert_eq!(v.tab().state.page, 1);
    });
}

#[gpui::test]
fn find_and_page_entry_follow_the_last_requested_destination(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    type_target_query(&view, cx);
    cx.simulate_keystrokes("escape g 1 2 shift-f3 tab");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.tab().state.page, 24);
        assert_eq!(v.number.read(cx).content, "24");
    });
    view.update(cx, |v, _| v.tab_mut().searching = true);
    cx.simulate_keystrokes("escape g 2 f3");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.tab().pending_hit, Some(1));
        assert!(!v.number.read(cx).edited());
    });
    cx.simulate_keystrokes("backspace");
    assert!(view.read_with(cx, |v, _| v.tab().pending_hit.is_none()));
}

#[gpui::test]
fn tab_can_leave_drawing_controls_without_closing_them(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("a escape up tab");
    view.update_in(cx, |v, w, cx| {
        assert_eq!(v.tab().tools.active, Some(Tool::Select));
        assert!(!v.drawing_focus.contains_focused(w, cx));
    });
    cx.simulate_keystrokes("shift-tab");
    view.update_in(cx, |v, w, _| assert!(v.done_tool.is_focused(w)));
}

#[gpui::test]
fn editing_page_field_commits_on_blur_and_escape_cancels(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("g 1 2 tab");
    view.update_in(cx, |v, w, cx| {
        assert_eq!(v.tab().state.page, 12);
        assert!(!v.number.read(cx).focus_handle.is_focused(w));
        assert!(!v.focus.is_focused(w));
    });
    cx.simulate_keystrokes("escape g 1 8 escape");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.tab().state.page, 12);
        assert_eq!(v.number.read(cx).content, "12");
    });
    cx.simulate_keystrokes("g 4");
    cx.simulate_click(point(px(430.), px(510.)), Modifiers::none());
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 4);
}

#[gpui::test]
fn edits_in_find_and_page_entry_supersede_late_pdf_copies(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    for command in ["c", "x"] {
        for field in ["find", "pageNumber"] {
            let generation = view.update_in(cx, |v, w, cx| {
                v.command(field, w, cx);
                v.tab().copy_id
            });
            cx.simulate_keystrokes("1 2");
            primary(cx, "a");
            primary(cx, command);
            view.update_in(cx, |v, w, cx| {
                v.event(
                    v.tab().id,
                    super::Event::Copied(generation, "late".into()),
                    w,
                    cx,
                );
            });
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "12");
            cx.simulate_keystrokes("escape");
        }
    }
}

#[gpui::test]
fn zoom_keeps_find_selection_and_escape_cancels_late_navigation(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    cx.simulate_keystrokes("t a r g e t");
    primary(cx, "a");
    wait(&view, cx, "results", |v| v.tab().hits.len() == 72);
    let initial = view.read_with(cx, |v, _| v.tab().state.zoom);
    primary(cx, "=");
    primary(cx, "c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "target");
    view.update_in(cx, |v, w, cx| {
        assert!(v.search.read(cx).focus_handle.is_focused(w));
        assert!(v.tab().state.zoom > initial);
        v.tab_mut().searching = true;
    });
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(view.read_with(cx, |v, _| v.tab().pending_hit), Some(-1));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.panel, "pages");
        assert_eq!(v.tab().hits.len(), 72);
        assert!(v.tab().pending_hit.is_none());
    });
}

#[gpui::test]
fn same_tab_keeps_selection_and_highlight_shortcut_disarms_eraser(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "a");
    cx.simulate_keystrokes("ctrl-tab");
    assert!(view.read_with(cx, |v, _| v.selection.is_some()));
    cx.simulate_click(point(px(70.), px(68.)), Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.selection.is_some()));
    cx.simulate_keystrokes("escape p 1");
    let pt = location(&view, cx, [0.3, 0.2]);
    cx.simulate_click(pt, Modifiers::none());
    cx.simulate_keystrokes("e shift-y");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Highlight));
        assert_eq!(v.tab().tools.highlight, COLORS[3]);
        assert_eq!(v.tab().tools.ink, COLORS[0]);
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_click(pt, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert!(v.tab().tools.active.is_none());
        assert_eq!(v.edits().unwrap().drawings().len(), 1);
    });
}

#[gpui::test]
fn blank_tab_only_visits_available_toolbar_controls(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "t");
    for (dark, stops) in [(false, 2), (true, 4)] {
        if view.read_with(cx, |v, _| v.dark) != dark {
            cx.simulate_keystrokes("d");
        }
        view.update_in(cx, |v, w, _| assert!(v.focus.is_focused(w)));
        for _ in 0..stops {
            cx.simulate_keystrokes("tab");
            view.update_in(cx, |v, w, _| assert!(!v.tab_focus.is_focused(w)));
        }
        cx.simulate_keystrokes("tab");
        view.update_in(cx, |v, w, _| assert!(v.tab_focus.is_focused(w)));
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn shortcuts_survive_drawing_undo_and_redo(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 1");
    let pt = location(&view, cx, [0.3, 0.2]);
    cx.simulate_click(pt, Modifiers::none());
    cx.simulate_keystrokes("a up left");
    enter(cx);
    view.update_in(cx, |v, w, cx| {
        assert!(v.edits().unwrap().drawings().is_empty());
        assert!(v.drawing_focus.contains_focused(w, cx));
        assert!(v.redo_button.is_focused(w));
    });
    enter(cx);
    view.update_in(cx, |v, w, _| {
        assert_eq!(v.edits().unwrap().drawings().len(), 1);
        assert!(v.undo_button.is_focused(w));
    });
    cx.simulate_keystrokes("escape escape right");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 2);
}

#[gpui::test]
fn scrolling_the_focused_result_away_keeps_shortcuts(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    type_target_query(&view, cx);
    cx.simulate_keystrokes("shift-enter");
    wait(&view, cx, "final page", |v| {
        v.tab().image(24, false).is_some()
    });
    view.update_in(cx, |v, w, cx| w.focus(&v.focus, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-tab end");
    assert!(view.read_with(cx, |v, _| v.tab().state.results_top > 0.));
    cx.simulate_event(gpui::ScrollEvent {
        position: point(px(120.), px(460.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(20000.))),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.results_top), 0.);
    cx.simulate_keystrokes("home");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 1);
}

#[gpui::test]
fn arrows_wrap_in_the_drawing_bar_in_a_short_window(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_resize(size(px(480.), px(320.)));
    cx.simulate_keystrokes("a left left");
    view.update_in(cx, |v, w, _| {
        assert!(v.done_tool.is_focused(w));
        assert!(v.view[1] > 100.);
    });
    cx.simulate_keystrokes("right");
    view.update_in(cx, |v, w, _| assert!(v.tool_buttons[0].is_focused(w)));
    cx.simulate_keystrokes("left");
    enter(cx);
    assert!(view.read_with(cx, |v, _| v.tab().tools.active.is_none()));
}

#[gpui::test]
fn recent_keyboard_focus_is_visible_before_restoring_a_window(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let store = view.read_with(cx, |v, _| v.store.clone());
    for i in 0..16 {
        let path = dir.path().join(format!("window-{i}.pdf"));
        std::fs::write(&path, PDF).unwrap();
        store
            .save(SavedWindow {
                tabs: vec![super::SavedTab {
                    path,
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
    }
    primary(cx, "t");
    let recent = store.recent();
    let visible = |v: &Viewer, i: usize| {
        let scroll = &v.recent_scroll;
        let list = scroll.bounds();
        assert_eq!(list.size.height, px(((v.top + v.view[1]) * 0.4).min(300.)));
        let row = scroll.bounds_for_item(i + 1).unwrap();
        let top = row.top() + scroll.offset().y;
        let bottom = row.bottom() + scroll.offset().y;
        assert!(
            top >= list.top().max(px(v.top)) && bottom <= list.bottom().min(px(v.top + v.view[1])),
            "row {i} at {top:?}..{bottom:?} in {list:?}, viewport {:?}",
            v.view
        );
    };
    let last = recent.len() - 1;
    cx.simulate_keystrokes("shift-tab");
    view.read_with(cx, |v, _| visible(v, last));
    let scroll = view.read_with(cx, |v, _| v.recent_scroll.clone());
    let before = scroll.offset().y;
    cx.simulate_event(gpui::ScrollEvent {
        position: scroll.bounds().center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(144.))),
        ..Default::default()
    });
    assert!(scroll.offset().y > before);
    cx.simulate_resize(size(px(480.), px(320.)));
    view.read_with(cx, |v, _| visible(v, last));
    for i in (0..last).rev() {
        cx.simulate_keystrokes("shift-tab");
        view.read_with(cx, |v, _| visible(v, i));
    }
    cx.simulate_keystrokes("shift-tab");
    for i in 0..=last {
        cx.simulate_keystrokes("tab");
        view.read_with(cx, |v, _| visible(v, i));
    }
    enter(cx);
    wait(&view, cx, "last recent window", |v| {
        v.tab().state.path == recent[last].tabs[0].path
    });
}

#[gpui::test]
fn recent_window_waits_for_an_incoming_document(cx: &mut TestAppContext) {
    let (dir, view, cx) = mount(cx);
    let [incoming, first, last] = ["incoming.pdf", "first.pdf", "last.pdf"].map(|file| {
        let path = dir.path().join(file);
        std::fs::write(&path, PDF).unwrap();
        path
    });
    primary(cx, "t");
    view.update_in(cx, |v, w, cx| {
        v.open_paths(vec![incoming.clone()], w, cx);
        v.restore(
            SavedWindow {
                tabs: [first.clone(), last.clone()]
                    .map(|path| super::SavedTab {
                        path,
                        ..Default::default()
                    })
                    .into(),
                active: 0,
                frame: Some(super::WindowFrame {
                    size: [860., 550.],
                    ..Default::default()
                }),
                ..Default::default()
            },
            w,
            cx,
        );
        assert!(v.restoring.is_none());
    });
    wait(&view, cx, "queued restore", |v| v.pending.is_none());
    view.update_in(cx, |v, w, _| {
        assert_eq!(
            v.tabs[1..]
                .iter()
                .map(|t| t.state.path.clone())
                .collect::<Vec<_>>(),
            [incoming, first.clone(), last]
        );
        assert_eq!(v.tab().state.path, first);
        assert_eq!(
            w.window_bounds().get_bounds().size,
            size(px(860.), px(550.))
        );
    });
}

#[gpui::test]
fn palette_arrow_keys_and_field_shortcuts_move_focus_without_scrolling(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("a escape right down");
    view.update_in(cx, |v, w, _| {
        assert!(v.tool_buttons[0].is_focused(w));
        assert_eq!(v.tab().state.top, 0.);
    });
    cx.simulate_keystrokes("escape up");
    view.update_in(cx, |v, w, _| assert!(v.done_tool.is_focused(w)));
    primary(cx, "f");
    cx.simulate_keystrokes("t a r g e t escape");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().tools.active, Some(Tool::Select));
        assert_eq!(v.tab().state.panel, "pages");
        assert_eq!(v.tab().state.query, "target");
    });
    cx.simulate_keystrokes("e a g");
    view.update_in(cx, |v, w, cx| {
        assert!(v.tab().tools.active.is_none());
        assert!(v.number.read(cx).focus_handle.is_focused(w));
    });
}

#[gpui::test]
fn hidden_window_waits_for_client_size(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let initial = view.read_with(cx, |v, _| v.view);
    // windows reports a placeholder size until it places the hidden window
    for width in [i32::MIN as f32, 0., 120.] {
        cx.simulate_resize(size(px(width), px(width)));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.view), initial);
    }
    cx.simulate_resize(size(px(860.), px(680.)));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.view[0] + v.side, 860.);
        assert_eq!(v.view[1] + v.top, 680.);
        assert_eq!(v.tab_offset, 0.);
    });
}

// force eviction without building a multi-megabyte result set
pub(crate) fn exceed_search_budget(tab: &mut super::Tab) {
    tab.hits[0].snippet.reserve(super::INACTIVE_SEARCH_BUDGET);
}

#[gpui::test]
fn inactive_tabs_drop_large_and_unfinished_searches_and_resume_at_the_same_hit(
    cx: &mut TestAppContext,
) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    type_target_query(&view, cx);
    view.update_in(cx, |v, w, cx| {
        let tab = v.tab_mut();
        let id = tab.id;
        let generation = tab.query_id;
        tab.state.selected = Some(20);
        tab.state.results_top = 700.;
        let hit = tab.hits[0].clone();
        exceed_search_budget(tab);
        v.command("newTab", w, cx);
        v.event(id, super::Event::Found(generation, vec![hit]), w, cx);
        assert_eq!(v.tabs[0].hits.capacity(), 0);
        assert_eq!(v.tabs[0].hit_rows.bytes(), 0);
        assert!(v.tabs[0].searching);
        v.activate(0, w, cx);
        // switch away before the worker can post the replacement results
        let retry = v.tab().query_id;
        v.activate(1, w, cx);
        assert_ne!(v.tabs[0].query_id, retry);
        v.activate(0, w, cx);
    });
    wait(&view, cx, "rebuilt results", |v| v.tab().hits.len() == 72);
    view.update_in(cx, |v, w, cx| {
        assert_eq!(v.tab().state.selected, Some(20));
        assert_eq!(v.tab().state.results_top, 700.);
        assert_eq!(v.tab().state.query, "target");
        v.activate(1, w, cx);
        assert_eq!(v.tabs[0].hits.len(), 72);
    });
}

#[gpui::test]
fn restored_find_scroll_survives_frames_before_results(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    for top in [6627., 700.] {
        view.update(cx, |v, cx| {
            let tab = v.tab_mut();
            tab.state.panel = "search".into();
            tab.state.query = "target".into();
            tab.state.selected = Some(71);
            tab.state.results_top = top;
            tab.state.page = 24;
            tab.searching = true;
            tab.hits.clear();
            tab.hit_rows = Default::default();
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.results_top), top);
        view.update(cx, |v, _| v.tab_mut().search());
        wait(&view, cx, "restored Find", |v| v.tab().hits.len() == 72);
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.selected, Some(71));
            assert_eq!(v.tab().state.results_top, top);
        });
    }
}

#[gpui::test]
fn theme_shortcuts_reuse_pages_and_thumbnails(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let images = |v: &Viewer| {
        [false, true].map(|thumbnail| v.tab().image(1, thumbnail).unwrap().paper(v.dark_paper).id)
    };
    let first = view.read_with(cx, |v, _| images(v));
    cx.simulate_keystrokes("d");
    let second = view.read_with(cx, |v, _| images(v));
    assert_ne!(first[0], second[0]);
    assert_ne!(first[1], second[1]);
    for expected in [first, second, first] {
        cx.simulate_keystrokes("d");
        assert_eq!(view.read_with(cx, |v, _| images(v)), expected);
    }
}

#[gpui::test]
fn system_theme_resumes_after_a_manual_toggle(cx: &mut TestAppContext) {
    use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};

    let (_dir, view, cx) = mount(cx);
    let system = |cx: &mut VisualTestContext, appearance, dark, paper| {
        cx.cx.update(|cx| Appearance::follow(appearance, cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| assert_eq!((v.dark, v.dark_paper), (dark, paper)));
    };
    system(cx, Dark, true, true);
    cx.simulate_keystrokes("d");
    // repeated reports of the same os mode preserve the manual choice
    system(cx, VibrantDark, false, false);
    system(cx, Light, false, false);
    system(cx, VibrantDark, true, true);
    cx.simulate_keystrokes("i l");
    system(cx, VibrantLight, false, false);
    cx.simulate_keystrokes("d");
    system(cx, Light, true, false);
    system(cx, Dark, true, false);
    system(cx, Light, false, false);
    system(cx, Dark, true, false);
    cx.simulate_keystrokes("l");
    view.read_with(cx, |v, _| assert!(v.dark_paper && !v.invert));
}

#[gpui::test]
fn appearance_repaints_other_windows_in_the_same_profile(cx: &mut TestAppContext) {
    use gpui::component::ActiveTheme;
    let check_theme = |cx: &gpui::App, dark: bool| {
        let palette = crate::chrome::Theme::new(dark);
        let theme = cx.theme();
        assert_eq!(theme.mode.is_dark(), dark);
        assert_eq!(theme.background, gpui::rgb(palette.panel).into());
        assert_eq!(theme.ring, gpui::rgb(palette.accent).into());
        assert_eq!(theme.button_primary, theme.ring);
    };
    let (dir, first, source) = mount(cx);
    let store = first.read_with(source, |v, _| v.store.clone());
    let mut app = source.cx.clone();
    let (second, target) = app.add_window_view(|w, cx| {
        Viewer::new(
            store,
            Default::default(),
            vec![dir.path().join("viewer.pdf")],
            None,
            w,
            cx,
        )
    });
    wait(&second, target, "second window", |v| {
        v.tab().image(1, true).is_some()
    });
    if first.read_with(source, |v, _| v.dark) {
        source.simulate_keystrokes("d");
    }
    for (command, dark, paper, invert) in [
        ("darkMode", true, true, true),
        ("lightPages", true, false, true),
        ("lightPages", true, true, true),
        ("invertImages", true, true, false),
        ("darkMode", false, false, false),
    ] {
        first.update_in(source, |v, w, cx| v.command(command, w, cx));
        target.run_until_parked();
        second.read_with(target, |v, cx| {
            check_theme(cx, dark);
            assert_eq!((v.dark, v.dark_paper, v.invert), (dark, paper, invert));
            let keys = &v.tab().wanted;
            assert!(keys.iter().any(|k| k.thumbnail));
            assert!(keys.iter().any(|k| !k.thumbnail));
            assert!(keys.iter().all(|k| k.invert_images == invert));
        });
    }
    for (appearance, dark) in [
        (WindowAppearance::Dark, true),
        (WindowAppearance::Light, false),
    ] {
        source.cx.update(|cx| Appearance::follow(appearance, cx));
        source.run_until_parked();
        for view in [&first, &second] {
            view.read_with(source, |v, cx| {
                check_theme(cx, dark);
                assert_eq!((v.dark, v.dark_paper, v.invert), (dark, dark, false));
            });
        }
    }
}
