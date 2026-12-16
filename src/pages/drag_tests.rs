use crate::viewer::{Viewer, tests::mount};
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
        let [x, y] = v.stroke.as_ref().unwrap().points[1];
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
