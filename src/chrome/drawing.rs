use super::{Theme, action, icon, icon_action, row, tr};
use crate::{
    annotations::{COLORS, highlight_color},
    controls::{SWATCHES, WIDTHS},
    viewer::{Tool, Viewer},
};
use gpui::{
    component::{Selectable, button::ButtonVariants},
    prelude::*,
    *,
};
use std::time::Duration;

const WRAP: f32 = 860.;

pub(super) fn height(width: f32) -> f32 {
    if width < WRAP { 82. } else { 46. }
}

fn separator(t: Theme) -> Div {
    div().w(px(1.)).h(px(20.)).mx(px(6.)).bg(rgb(t.border))
}

impl Viewer {
    pub(super) fn drawing_bar(
        &self,
        active: Tool,
        width: f32,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tools = &self.tab().tools;
        let labeled = width >= 1060. || (560.0..WRAP).contains(&width);
        let show_done = width >= 960. || labeled;
        let mut buttons = row().gap(px(2.));
        for (i, tool) in Tool::ALL.into_iter().enumerate() {
            let name = tool.name();
            if matches!(name, "pencil" | "underline") {
                buttons = buttons.child(separator(t));
            }
            let selected = active == tool;
            let show_name = labeled && matches!(name, "pencil" | "highlighter");
            buttons = buttons.child(
                action(name, name, true, cx)
                    .track_focus(&self.tool_buttons[i])
                    .toggled(selected)
                    .when(selected, |el| el.primary())
                    .h(px(34.))
                    .when(!show_name, |el| el.w(px(34.)).p_0())
                    .child(icon(name).size(px(19.)).text_color(rgb(if selected {
                        t.panel
                    } else {
                        t.text
                    })))
                    .when(show_name, |el| el.child(tr(name))),
            );
        }
        let selection = self.has_selection();
        buttons = buttons.child(
            icon_action("removeMarkup", selection, cx)
                .size(px(34.))
                .child(icon("removeMarkup").size(px(19.)).text_color(rgb(t.text))),
        );

        let highlight = self.uses_highlighter();
        let ink = self.uses_ink();
        let color = if highlight {
            tools.highlight
        } else {
            tools.ink
        };
        let mut colors = row()
            .gap_0()
            .id("colors")
            .role(Role::Group)
            .aria_label(tr("toolColor"));
        for (name, value) in SWATCHES.into_iter().zip(COLORS) {
            let selected = color == value && (ink || highlight);
            let fill = if highlight {
                highlight_color(value)
            } else {
                value
            };
            let dark = value == COLORS[5] || (!highlight && matches!(name, "green" | "blue"));
            colors = colors.child(
                icon_action(name, ink || highlight, cx)
                    .when(highlight, |el| {
                        let label = format!("{} · {}", tr("highlighter"), tr(name));
                        el.tooltip(super::help(name, &label))
                            .accessibility_label(label)
                    })
                    .size(px(30.))
                    .rounded(px(15.))
                    .toggled(selected)
                    .when(selected, |el| el.border_2().border_color(rgb(t.text)))
                    .child(
                        row()
                            .justify_center()
                            .size(px(21.))
                            .rounded_full()
                            .bg(rgb(fill))
                            .border_1()
                            .border_color(rgb(t.text).alpha(0.25))
                            .when(selected, |el| {
                                el.child(icon("check").size(px(15.)).text_color(if dark {
                                    white()
                                } else {
                                    black()
                                }))
                            }),
                    ),
            );
        }
        let mut widths = row()
            .gap(px(2.))
            .id("widths")
            .role(Role::Group)
            .aria_label(tr("lineWidth"));
        for (name, stroke) in WIDTHS {
            let selected = ink && tools.width == stroke;
            widths = widths.child(
                icon_action(name, ink, cx)
                    .size(px(32.))
                    .selected(selected)
                    .toggled(selected)
                    .child(
                        div()
                            .w(px(20.))
                            .h(px(stroke))
                            .rounded_full()
                            .bg(rgb(if selected { t.accent } else { t.text })),
                    ),
            );
        }
        let edits = self.edits();
        let mut options = row()
            .gap(px(2.))
            .child(colors)
            .child(separator(t))
            .child(widths)
            .child(separator(t));
        for (name, enabled, focus) in [
            (
                "undo",
                edits.is_some_and(|e| e.can_undo()),
                &self.undo_button,
            ),
            (
                "redo",
                edits.is_some_and(|e| e.can_redo()),
                &self.redo_button,
            ),
        ] {
            options = options.child(
                icon_action(name, enabled, cx)
                    .size(px(32.))
                    .when(enabled, |el| el.track_focus(focus))
                    .child(icon(name).size(px(18.)).text_color(rgb(t.text))),
            );
        }
        let options = options.child(separator(t)).child(
            action("doneDrawing", "doneDrawing", true, cx)
                .track_focus(&self.done_tool)
                .h(px(32.))
                .when(!show_done, |el| el.w(px(32.)).p_0())
                .child(icon("check").size(px(18.)).text_color(rgb(t.accent)))
                .when(show_done, |el| el.child(tr("done"))),
        );
        let bar = row()
            .id("drawing-bar")
            .role(Role::Toolbar)
            .aria_orientation(accesskit::Orientation::Horizontal)
            .aria_label(tr("drawingTools"))
            .track_focus(&self.drawing_focus)
            .w_full()
            .h(px(height(width)))
            .flex_shrink_0()
            .justify_center()
            .gap(px(2.))
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .when(width < WRAP, |el| el.flex_col())
            .child(buttons)
            .when(width >= WRAP, |el| el.child(separator(t)))
            .child(options);
        if t.motion {
            bar.with_animation(
                "drawing-appear",
                Animation::new(Duration::from_millis(145)).with_easing(ease_out_quint()),
                |bar, progress| bar.opacity(0.65 + 0.35 * progress),
            )
            .into_any_element()
        } else {
            bar.into_any_element()
        }
    }
}
