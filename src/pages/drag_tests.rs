use crate::viewer::{
    Viewer,
    tests::{mount, type_target_query, wait},
};
use gpui::{
    Modifiers, MouseButton::Left, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};
use std::time::Duration;

fn first_glyph(v: &Viewer) -> Point<Pixels> {
    let tab = v.tab();
    let [l, t, r, b] = tab.text[&1].glyphs[0].rect;
    let [x, y] = tab
        .layout
        .page(1, &tab.state)
        .at([(l + r) / 2., (t + b) / 2.]);
    point(px(x + v.side), px(y + v.top))
}

fn hold(cx: &mut VisualTestContext, ticks: usize) {
    for _ in 0..ticks {
        cx.executor().advance_clock(Duration::from_millis(17));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn text_cursor_follows_lines_and_stays_during_a_drag(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let cursor = |cx: &VisualTestContext| {
        cx.cx
            .read(|app| app.debug_state()["windows"][0]["cursor_style"].clone())
    };
    let start = view.read_with(cx, |v, _| first_glyph(v));
    let blank = start + point(px(320.), px(0.));
    cx.simulate_mouse_move(start, None, Modifiers::none());
    assert_eq!(cursor(cx), "IBeam");
    cx.simulate_mouse_down(start, Left, Modifiers::none());
    cx.simulate_mouse_move(blank, Left, Modifiers::none());
    assert_eq!(cursor(cx), "IBeam");
    cx.simulate_mouse_up(blank, Left, Modifiers::none());
    assert_ne!(cursor(cx), "IBeam");
    cx.simulate_keystrokes("p 1");
    cx.simulate_mouse_move(start, None, Modifiers::none());
    assert_ne!(cursor(cx), "IBeam");
}

#[gpui::test]
fn drawing_tracks_moves_and_release_over_the_sidebar(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("r 1");
    let [start, moved, released] = view.read_with(cx, |v, _| {
        let t = v.tab();
        let page = t.layout.page(1, &t.state);
        [[0.25, 0.15], [-0.1, 0.25], [-0.2, 0.35]].map(|at| {
            let [x, y] = page.at(at);
            point(px(x + v.side), px(y + v.top))
        })
    });
    cx.simulate_mouse_down(start, Left, Modifiers::none());
    cx.simulate_mouse_move(moved, Left, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert!(f32::from(moved.x) < v.side);
        let [x, y] = v.stroke.as_ref().unwrap().drawing.points[1];
        assert_eq!(x, 0.);
        assert!((y - 0.25).abs() < 0.001);
    });
    cx.simulate_mouse_up(released, Left, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert!(v.stroke.is_none());
        let [x, y] = v.edits().unwrap().drawings()[0].points[1];
        assert_eq!(x, 0.);
        assert!((y - 0.35).abs() < 0.001);
    });
}

#[gpui::test]
fn holding_past_the_window_selects_new_pages_until_release(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let (start, end) = view.read_with(cx, |v, _| {
        let t = v.tab();
        assert!(!t.layout.visible(&t.state).contains(&2));
        let p = first_glyph(v);
        (p, point(p.x, px(v.top + v.view[1] + 30.)))
    });
    cx.simulate_mouse_down(start, Left, Modifiers::none());
    cx.simulate_mouse_move(end, Left, Modifiers::none());
    hold(cx, 40);
    let scroll = view.read_with(cx, |v, _| {
        let selection = v.selection.unwrap();
        assert_eq!(selection.start, (1, 0));
        assert_eq!(selection.end.0, 2);
        v.tab().state.top
    });
    cx.simulate_mouse_up(end, Left, Modifiers::none());
    hold(cx, 3);
    view.read_with(cx, |v, _| {
        assert!(v.selecting.is_none());
        assert_eq!(v.selection.unwrap().end.0, 2);
        assert_eq!(v.tab().state.top, scroll);
    });
}

#[gpui::test]
fn escape_stops_selection_and_edge_scroll_before_release(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let start = view.read_with(cx, |v, _| first_glyph(v));
    let end = point(start.x, px(759.));
    cx.simulate_mouse_down(start, Left, Modifiers::none());
    cx.simulate_mouse_move(end, Left, Modifiers::none());
    hold(cx, 2);
    let scroll = view.read_with(cx, |v, _| {
        assert!(v.selection.is_some() && v.tab().state.top > 0.);
        v.tab().state.top
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_move(start, Left, Modifiers::none());
    cx.simulate_mouse_move(end, Left, Modifiers::none());
    hold(cx, 3);
    view.read_with(cx, |v, _| {
        assert!(v.selecting.is_none() && v.selection.is_none());
        assert_eq!(v.tab().state.top, scroll);
    });
    cx.simulate_mouse_up(end, Left, Modifiers::none());
}

#[gpui::test]
fn jumping_back_to_the_held_page_restores_input_without_rendering(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 1");
    view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(true));
    for page in [18, 1] {
        view.update(cx, |v, cx| v.jump(page, None, cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| assert_eq!(v.tab().holding, page == 18));
    }
    let at = view.read_with(cx, |v, _| first_glyph(v));
    cx.simulate_mouse_down(at, Left, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert!(v.stroke.is_some());
        assert!(v.tab().links.contains_key(&1));
        v.tab().engine.as_ref().unwrap().pause(false);
    });
    cx.simulate_mouse_up(at, Left, Modifiers::none());
}

#[gpui::test]
fn committing_a_page_number_cannot_draw_or_erase_on_the_old_page(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let at = point(px(450.), px(300.));
    let end = point(px(550.), px(350.));
    view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(true));
    cx.simulate_keystrokes("p 1 g 1 2");
    cx.simulate_mouse_down(at, Left, Modifiers::none());
    cx.simulate_mouse_move(end, Left, Modifiers::none());
    cx.simulate_mouse_up(end, Left, Modifiers::none());
    // The old frame is still on screen and must not accept a new stroke.
    cx.simulate_click(at, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 12);
        assert!(v.tab().holding);
        assert!(v.edits().unwrap().drawings().is_empty());
        v.tab().engine.as_ref().unwrap().pause(false);
    });
    wait(&view, cx, "page 12 drawn", |v| !v.tab().holding);
    cx.simulate_click(at, Modifiers::none());
    view.read_with(cx, |v, _| {
        let drawings = v.edits().unwrap().drawings();
        assert_eq!(drawings.len(), 1);
        assert_eq!(drawings[0].page, 12);
    });
    cx.simulate_keystrokes("e g 1");
    cx.simulate_click(at, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 1);
        assert_eq!(v.edits().unwrap().drawings().len(), 1);
    });
    // A keyboard jump while the button is down must also leave page 1 alone.
    wait(&view, cx, "page 1 drawn", |v| !v.tab().holding);
    cx.simulate_keystrokes("p");
    cx.simulate_mouse_down(at, Left, Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.stroke.is_some()));
    cx.simulate_keystrokes("right");
    cx.simulate_mouse_up(end, Left, Modifiers::none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 2);
        assert_eq!(v.edits().unwrap().drawings().len(), 1);
    });
}

#[gpui::test]
fn undo_and_redo_cancel_an_unfinished_stroke(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let start = view.read_with(cx, |v, _| first_glyph(v));
    let end = point(start.x + px(42.), start.y + px(45.));
    cx.simulate_keystrokes("p 1");
    cx.simulate_click(start, Modifiers::none());
    let original = view.read_with(cx, |v, _| v.edits().unwrap().drawings().to_vec());
    assert_eq!(original.len(), 1);
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    for key in ["z", "shift-z"] {
        cx.simulate_mouse_down(start, Left, Modifiers::none());
        cx.simulate_mouse_move(end, Left, Modifiers::none());
        assert!(view.read_with(cx, |v, _| v.stroke.is_some()));
        cx.simulate_keystrokes(&format!("{modifier}-{key}"));
        cx.simulate_mouse_up(end, Left, Modifiers::none());
        view.read_with(cx, |v, _| {
            let edits = v.edits().unwrap();
            if key == "z" {
                assert!(edits.drawings().is_empty());
                assert!(edits.can_redo());
            } else {
                assert_eq!(edits.drawings(), original);
                assert!(!edits.can_redo());
            }
        });
    }
}

#[gpui::test]
fn a_stroke_cannot_span_changes_of_page_coordinates(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    view.update_in(cx, |v, w, cx| v.command("find", w, cx));
    type_target_query(&view, cx);
    cx.simulate_keystrokes("escape p 1");
    let start = point(px(450.), px(320.));
    for action in ["shift-f3", "shift-r", "ctrl-=", "down", "b", "resize"] {
        cx.simulate_keystrokes("home");
        wait(&view, cx, "first page ready for drawing", |v| {
            !v.tab().holding
        });
        cx.simulate_mouse_down(start, Left, Modifiers::none());
        assert!(view.read_with(cx, |v, _| v.stroke.is_some()), "{action}");
        if action == "resize" {
            cx.simulate_resize(gpui::size(px(740.), px(640.)));
        } else {
            cx.simulate_keystrokes(action);
        }
        if action == "shift-f3" {
            assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 24);
        }
        assert!(view.read_with(cx, |v, _| v.stroke.is_none()), "{action}");
        cx.simulate_mouse_up(start, Left, Modifiers::none());
        view.read_with(cx, |v, _| {
            assert!(v.edits().unwrap().drawings().is_empty(), "{action}");
        });
    }
    cx.simulate_click(start, Modifiers::none());
    assert_eq!(
        view.read_with(cx, |v, _| v.edits().unwrap().drawings().len()),
        1
    );
}

#[gpui::test]
fn release_before_the_next_frame_checks_for_scroll(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 1");
    let position = view.read_with(cx, |v, _| first_glyph(v));
    cx.simulate_mouse_down(position, Left, Modifiers::none());
    view.update_in(cx, |v, w, cx| {
        assert!(v.stroke.is_some());
        v.scroll(0., 250., cx);
        v.finish_drag(
            &gpui::MouseUpEvent {
                position,
                button: Left,
                ..Default::default()
            },
            w,
            cx,
        );
        assert!(v.edits().unwrap().drawings().is_empty());
    });
}

#[gpui::test]
fn double_click_selects_the_word_and_triple_click_selects_the_line(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    let position = view.read_with(cx, |v, _| first_glyph(v));
    for (click_count, expected) in [(2, "Page"), (3, "Page 1")] {
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: Left,
            click_count,
            ..Default::default()
        });
        cx.simulate_mouse_up(position, Left, Modifiers::none());
        view.read_with(cx, |v, _| {
            let text = &v.tab().text[&1];
            let range = v.selection.unwrap().range(1, text.glyphs.len()).unwrap();
            assert_eq!(text.copy(range), expected);
        });
    }
}
