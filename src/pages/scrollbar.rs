//! Overlay scrollbars for virtualized lists. Offsets belong to the document
//! or sidebar, so dragging uses the same path as scrolling with a wheel.
use crate::{chrome::Theme, viewer::Viewer};
use gpui::{prelude::*, *};
use std::time::Duration;

pub const TRACK: f32 = 10.;

#[derive(Default)]
pub struct State {
    grab: Option<f32>,
    previous: f32,
    hide: Option<Task<()>>,
}

impl State {
    fn show(&mut self, position: f32, cx: &mut Context<Self>) {
        self.previous = position;
        self.hide = Some(cx.spawn(async |bar, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(850))
                .await;
            let _ = bar.update(cx, |bar, cx| {
                bar.hide = None;
                cx.notify();
            });
        }));
    }
}

pub struct Scrollbar {
    pub axis: Axis,
    pub viewport: f32,
    pub max: f32,
    pub position: f32,
    // The sidebar starts below its tabs. Document tracks share a corner.
    pub inset: f32,
    pub corner: f32,
}

impl Scrollbar {
    pub fn render(
        self,
        theme: &Theme,
        state: Entity<State>,
        cx: &mut Context<Viewer>,
        scroll: impl Fn(&mut Viewer, f32, &mut Context<Viewer>) + Copy + 'static,
    ) -> impl IntoElement {
        let Self {
            axis,
            viewport,
            max,
            position,
            inset,
            corner,
        } = self;
        let length = viewport - corner;
        let thumb = (length * viewport / (viewport + max))
            .max(24.)
            .min(length * 0.9);
        let scale = (length - thumb) / max;
        let start = position.clamp(0., max) * scale;
        let local = move |v: &Viewer, p: Point<Pixels>| {
            let origin = if axis == Axis::Horizontal {
                v.side
            } else {
                v.top
            };
            f32::from(p.along(axis)) - origin - inset
        };
        let hide = cx.should_auto_hide_scrollbars();
        if hide && position != state.read(cx).previous {
            state.update(cx, |bar, cx| bar.show(position, cx));
        }
        let visible = !hide || state.read(cx).grab.is_some() || state.read(cx).hide.is_some();
        let pressed = state.clone();
        let press = cx.listener(move |v, e: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let at = local(v, e.position);
            let grab = if (start..=start + thumb).contains(&at) {
                at - start
            } else {
                thumb / 2.
            };
            pressed.update(cx, |bar, cx| {
                bar.grab = Some(grab);
                cx.notify();
            });
            scroll(v, ((at - grab) / scale).clamp(0., max), cx);
        });
        let dragged = state.clone();
        let drag = cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if let Some(grab) = dragged.read(cx).grab {
                let at = local(v, e.position);
                scroll(v, ((at - grab) / scale).clamp(0., max), cx);
            }
        });
        let release = move |_: &MouseUpEvent, _: &mut Window, cx: &mut App| {
            if state.read(cx).grab.is_some() {
                state.update(cx, |bar, cx| {
                    bar.grab = None;
                    cx.notify();
                });
            }
        };
        let handle = div().absolute().rounded_full().bg(rgb(theme.muted));
        let track = div().absolute();
        let (track, handle) = match axis {
            Axis::Vertical => (
                track.right_0().top_0().w(px(TRACK)).h(px(length)),
                handle.right(px(2.)).top(px(start)).w(px(6.)).h(px(thumb)),
            ),
            Axis::Horizontal => (
                track.bottom_0().left_0().h(px(TRACK)).w(px(length)),
                handle.bottom(px(2.)).left(px(start)).h(px(6.)).w(px(thumb)),
            ),
        };
        track
            .opacity(if visible { 0.65 } else { 0. })
            .hover(|style| style.opacity(1.))
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, press)
            .on_mouse_up(MouseButton::Left, release.clone())
            .on_mouse_up_out(MouseButton::Left, release)
            .child(handle)
            // Keep tracking the thumb even outside this narrow hitbox.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            if phase.bubble() && e.dragging() {
                                drag(e, w, cx);
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use crate::viewer::{Selection, tests::mount};
    use gpui::{
        Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
        VisualTestContext, point, px,
    };

    fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }

    #[gpui::test]
    fn auto_hide_restarts_when_scrolling_continues(cx: &mut TestAppContext) {
        use gpui::AppContext;
        use std::time::Duration;
        let bar = cx.new(|_| super::State::default());
        for top in [24., 48.] {
            bar.update(cx, |bar, cx| bar.show(top, cx));
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            assert!(bar.read_with(cx, |bar, _| bar.hide.is_some()));
        }
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert!(bar.read_with(cx, |bar, _| bar.hide.is_none()));
    }

    #[gpui::test]
    fn drag_both_axes_and_wheel_over_the_thumb(cx: &mut TestAppContext) {
        let (_dir, view, cx) = mount(cx);
        view.update(cx, |v, cx| {
            v.zoom(2.5, None, cx);
            v.scroll(-10_000., -10_000., cx);
            v.selection = Some(Selection {
                start: (1, 0),
                end: (1, 1),
            });
        });
        cx.run_until_parked();
        let (x, y, right, bottom) = view.read_with(cx, |v, _| {
            (v.side, v.top, v.side + v.view[0], v.top + v.view[1])
        });
        // Both drags end outside the original track, one over the sidebar.
        drag(
            cx,
            point(px(x + 6.), px(bottom - 5.)),
            point(px(right), px(y + 50.)),
        );
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert!(t.state.left > 0.);
            assert_eq!(t.state.left, t.layout.max_scroll()[0]);
            assert_eq!(t.state.top, 0.);
        });
        drag(
            cx,
            point(px(right - 5.), px(y + 6.)),
            point(px(50.), px(bottom)),
        );
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert_eq!([t.state.left, t.state.top], t.layout.max_scroll());
            assert_eq!(t.state.page, 24);
            assert!(t.state.thumbnail_top > 0.);
            assert!(v.selection.is_some() && v.selecting.is_none());
        });
        cx.simulate_event(ScrollEvent {
            position: point(px(right - 5.), px(bottom - 20.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(48.))),
            ..Default::default()
        });
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert_eq!(t.state.top, t.layout.max_scroll()[1] - 48.);
        });
        cx.simulate_keystrokes("home");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 1);
    }
}
