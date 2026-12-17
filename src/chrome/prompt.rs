// GPUI's X11 and Wayland fallback has mouse-only buttons. Keep the platform
// dialogs on macOS and Windows, and use GPUI's focus restoration on Linux.
use super::*;

pub(crate) fn setup(cx: &mut App) {
    cx.set_prompt_builder(|_, message, detail, actions, handle, w, cx| {
        let prompt = cx.new(|cx| Prompt {
            message: message.to_owned(),
            detail: detail.map(str::to_owned),
            buttons: actions
                .iter()
                .map(|a| (a.clone(), cx.focus_handle()))
                .collect(),
        });
        handle.with_view(prompt, w, cx)
    });
}

struct Prompt {
    message: String,
    detail: Option<String>,
    buttons: Vec<(PromptButton, FocusHandle)>,
}

impl EventEmitter<PromptResponse> for Prompt {}

impl Focusable for Prompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.buttons[0].1.clone()
    }
}

impl Render for Prompt {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::new(
            w.root::<Viewer>()
                .flatten()
                .is_some_and(|v| v.read(cx).dark),
        );
        let buttons = self.buttons.iter().enumerate().map(|(i, (action, focus))| {
            row()
                .id(i)
                .track_focus(focus)
                .role(Role::Button)
                .aria_label(action.label().clone())
                .cursor_pointer()
                .rounded_full()
                .border_1()
                .border_color(rgb(t.strong))
                .h(px(32.))
                .px(px(12.))
                .hover(move |el| el.bg(rgb(t.hover)))
                .focus(move |el| el.border_color(rgb(t.accent)).bg(rgb(t.soft)))
                .child(action.label().clone())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(i))))
                .on_key_down(cx.listener(move |p, e: &KeyDownEvent, w, cx| {
                    cx.stop_propagation();
                    // A held Enter must not answer the next file's prompt.
                    if e.is_held {
                        return;
                    }
                    let n = p.buttons.len();
                    let next = match e.keystroke.key.as_str() {
                        "escape" => {
                            if let Some(cancel) = p.buttons.iter().position(|(a, _)| a.is_cancel())
                            {
                                cx.emit(PromptResponse(cancel));
                            }
                            return;
                        }
                        "enter" | "space" => return cx.emit(PromptResponse(i)),
                        "tab" if e.keystroke.modifiers.shift => (i + n - 1) % n,
                        "left" | "up" => (i + n - 1) % n,
                        "tab" | "right" | "down" => (i + 1) % n,
                        _ => return,
                    };
                    w.focus(&p.buttons[next].1, cx);
                }))
        });
        row()
            .size_full()
            .occlude()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.45))
            .child(
                stack()
                    .id("import-dialog")
                    .role(Role::Dialog)
                    .aria_label(self.message.clone())
                    .w(px(420.))
                    .max_w_full()
                    .max_h_full()
                    .p(px(24.))
                    .rounded(px(20.))
                    .bg(rgb(t.panel))
                    .text_color(rgb(t.text))
                    .text_size(px(14.))
                    .border_1()
                    .border_color(rgb(t.border))
                    .shadow(shadow(8., 28., 0.18))
                    .child(
                        stack()
                            .id("message")
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.message.clone()),
                            )
                            .children(
                                self.detail
                                    .clone()
                                    .map(|s| div().mt(px(8.)).text_color(rgb(t.muted)).child(s)),
                            ),
                    )
                    .child(
                        row()
                            .flex_none()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(20.))
                            .children(buttons),
                    ),
            )
    }
}
