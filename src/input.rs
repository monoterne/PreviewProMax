// Adapted from GPUI 0.3.0 examples/input.rs (Apache-2.0).
use std::{collections::VecDeque, ops::Range};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, rgba, size,
};

use unicode_segmentation::*;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        SelectHome,
        SelectEnd,
    ]
);

const MASK: &str = "•";

fn masked_offset(content: &str, offset: usize) -> usize {
    content
        .grapheme_indices(true)
        .take_while(|(i, _)| *i < offset)
        .count()
        * MASK.len()
}

fn unmasked_offset(content: &str, offset: usize) -> usize {
    content
        .grapheme_indices(true)
        .nth(offset / MASK.len())
        .map_or(content.len(), |(i, _)| i)
}

struct Snapshot {
    content: SharedString,
    selection: Range<usize>,
    reversed: bool,
}

pub struct TextInput {
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    secret: bool,
    pub focus_handle: FocusHandle,
    pub content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    drag_position: Option<Point<Pixels>>,
}

pub struct ClipboardWrite;
impl gpui::EventEmitter<ClipboardWrite> for TextInput {}

impl TextInput {
    pub fn edited(&self) -> bool {
        !self.undo.is_empty()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selection: self.selected_range.clone(),
            reversed: self.selection_reversed,
        }
    }

    fn remember_edit(&mut self) {
        // Treat all updates and the commit of a composition as a single edit.
        if self.composing() {
            return;
        }
        self.redo.clear();
        if self.undo.len() == 100 {
            self.undo.pop_front();
        }
        self.undo.push_back(self.snapshot());
    }

    fn restore(&mut self, state: Snapshot, window: &Window, cx: &mut Context<Self>) {
        self.content = state.content;
        self.selected_range = state.selection;
        self.selection_reversed = state.reversed;
        self.marked_range = None;
        self.last_layout = None;
        self.drag_position = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.undo.pop_back() {
            self.redo.push(self.snapshot());
            self.restore(state, window, cx);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.redo.pop() {
            self.undo.push_back(self.snapshot());
            self.restore(state, window, cx);
        }
    }

    fn display_index(&self, offset: usize) -> usize {
        if self.secret {
            masked_offset(&self.content, offset)
        } else {
            offset
        }
    }

    fn text_index(&self, offset: usize) -> usize {
        if self.secret {
            unmasked_offset(&self.content, offset)
        } else {
            self.content
                .floor_char_boundary(offset.min(self.content.len()))
        }
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut range = self.selected_range.clone();
        if range.is_empty() {
            range.start = range.start.min(offset);
            range.end = range.end.max(offset);
        }
        if range.is_empty() {
            window.play_system_bell();
            return;
        }
        self.replace_text_in_range(Some(self.range_to_utf16(&range)), "", window, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.drag_position = Some(event.position);
        window.request_virtual_keyboard();

        let index = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else if event.click_count >= 3 || (self.secret && event.click_count == 2) {
            self.select_all(&SelectAll, window, cx);
        } else if event.click_count == 2 {
            if let Some((start, word)) = self
                .content
                .split_word_bound_indices()
                .find(|(start, s)| *start + s.len() > index)
            {
                let end = start + word.len();
                self.move_to(start, window, cx);
                self.select_to(end, window, cx);
            }
        } else {
            self.move_to(index, window, cx)
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            cx.emit(ClipboardWrite);
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.selected_range.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        self.text_index(line.closest_index_for_x(position.x - bounds.left()))
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(range_utf16.start);
        start..self.offset_from_utf16(range_utf16.end).max(start)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    // Treat a masked password as one word, as for a double-click.
    fn previous_word(&self) -> usize {
        if self.secret {
            return 0;
        }
        let cursor = self.cursor_offset();
        self.content
            .split_word_bound_indices()
            .rev()
            .find(|(i, word)| *i < cursor && !word.trim().is_empty())
            .map_or(0, |(i, _)| i)
    }

    fn next_word(&self) -> usize {
        if self.secret {
            return self.content.len();
        }
        let cursor = self.cursor_offset();
        self.content
            .split_word_bound_indices()
            .find(|(i, word)| i + word.len() > cursor && !word.trim().is_empty())
            .map_or(self.content.len(), |(i, word)| i + word.len())
    }

    fn single_line(&self, value: String) -> String {
        if !value.contains(['\r', '\n']) {
            return value;
        }
        if self.secret {
            value.replace(['\r', '\n'], "")
        } else {
            value.replace("\r\n", " ").replace(['\r', '\n'], " ")
        }
    }

    fn replace(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) -> Range<usize> {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        self.remember_edit();
        let mut content = self.content.to_string();
        let text = self.single_line(new_text.to_owned());
        content.replace_range(range.clone(), &text);
        self.content = content.into();
        self.selection_reversed = false;
        self.last_layout = None;
        range.start..range.start + text.len()
    }

    pub fn set(&mut self, value: String, window: &Window, cx: &mut Context<Self>) {
        self.undo.clear();
        self.redo.clear();
        self.content = self.single_line(value).into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_layout = None;
        self.last_bounds = None;
        self.drag_position = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        let text = &self.content[range];
        Some(if self.secret {
            MASK.repeat(text.encode_utf16().count())
        } else {
            text.to_owned()
        })
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A single-line field may receive the platform's default text input
        // after a navigation or submit key. Do not edit the query a second time.
        if matches!(new_text, "\n" | "\r" | "\r\n" | "\t") {
            return;
        }
        let replaced = self.replace(range_utf16, new_text);
        self.selected_range = replaced.end..replaced.end;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replace(range_utf16, new_text);
        self.marked_range = (!range.is_empty()).then_some(range.clone());
        let insertion = self.range_to_utf16(&range);
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                let at = |offset: usize| insertion.start + offset.min(insertion.len());
                self.range_from_utf16(&(at(selected.start)..at(selected.end)))
            })
            .unwrap_or(range.end..range.end);

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let bounds = self.last_bounds.unwrap_or(bounds);
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(self.display_index(range.start)),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(self.display_index(range.end)),
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        let index = last_layout.closest_index_for_x(line_point.x);
        Some(self.offset_to_utf16(self.text_index(index)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    bounds: Bounds<Pixels>,
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let display_range =
            |r: &Range<usize>| input.display_index(r.start)..input.display_index(r.end);
        let selected_range = display_range(&input.selected_range);
        let cursor = input.display_index(input.cursor_offset());
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), style.color.opacity(0.55))
        } else {
            let shown = if input.secret {
                MASK.repeat(content.graphemes(true).count()).into()
            } else {
                content
            };
            (shown, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref().map(display_range) {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = line.x_for_index(cursor);
        let mut bounds = bounds;
        if style.text_align == gpui::TextAlign::Center && line.width + px(3.) <= bounds.size.width {
            bounds.origin.x += (bounds.size.width - line.width) / 2.;
        } else {
            bounds.origin.x -= (cursor_pos - bounds.size.width + px(3.)).max(px(0.));
        }
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    style.color,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    rgba(0x2f6feb59),
                )),
                None,
            )
        };
        PrepaintState {
            bounds,
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        // The field's hover ends at its border. Keep tracking through release
        // and use the unscrolled bounds to reach either end of a long line.
        let field = self.input.clone();
        let drag = move |pos: Point<Pixels>, release: bool, w: &Window, cx: &mut App| {
            let Some(last) = field.read(cx).drag_position else {
                return;
            };
            field.update(cx, |input, cx| {
                input.drag_position = (!release).then_some(pos);
                // A stationary release must preserve a double-click selection.
                if last == pos || !input.focus_handle.is_focused(w) {
                    return;
                }
                let offset = if pos.x < bounds.left() {
                    0
                } else if pos.x > bounds.right() {
                    input.content.len()
                } else {
                    input.index_for_mouse_position(pos)
                };
                input.select_to(offset, w, cx);
            });
        };
        let moved = drag.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase.capture() && e.dragging() {
                moved(e.position, false, w, cx);
            }
        });
        window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
            if phase.capture() && e.button == MouseButton::Left {
                drag(e.position, true, w, cx);
            }
        });
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let bounds = prepaint.bounds;
        let line = prepaint.line.take().unwrap();
        let _ = line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|input, _: &SelectHome, w, cx| input.select_to(0, w, cx)))
            .on_action(cx.listener(|input, _: &SelectEnd, w, cx| {
                input.select_to(input.content.len(), w, cx)
            }))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(
                cx.listener(|input, _: &WordLeft, w, cx| {
                    input.move_to(input.previous_word(), w, cx)
                }),
            )
            .on_action(
                cx.listener(|input, _: &WordRight, w, cx| input.move_to(input.next_word(), w, cx)),
            )
            .on_action(cx.listener(|input, _: &SelectWordLeft, w, cx| {
                input.select_to(input.previous_word(), w, cx)
            }))
            .on_action(cx.listener(|input, _: &SelectWordRight, w, cx| {
                input.select_to(input.next_word(), w, cx)
            }))
            .on_action(cx.listener(|input, _: &DeleteWordLeft, w, cx| {
                input.delete_to(input.previous_word(), w, cx)
            }))
            .on_action(cx.listener(|input, _: &DeleteWordRight, w, cx| {
                input.delete_to(input.next_word(), w, cx)
            }))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .overflow_hidden()
            .line_height(px(18.))
            .text_size(px(13.))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: &'static str, secret: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            placeholder: placeholder.into(),
            secret,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_bounds: None,
            last_layout: None,
            drag_position: None,
        })
    }

    pub fn select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag_position = None;
        window.focus(&self.focus_handle, cx);
        self.select_all(&SelectAll, window, cx);
    }

    pub fn composing(&self) -> bool {
        self.marked_range.is_some()
    }
}

pub fn setup(cx: &mut App) {
    macro_rules! word {
        ($key:literal) => {
            if cfg!(target_os = "macos") {
                concat!("alt-", $key)
            } else {
                concat!("ctrl-", $key)
            }
        };
    }

    let field = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, field),
        KeyBinding::new("delete", Delete, field),
        KeyBinding::new("left", Left, field),
        KeyBinding::new("right", Right, field),
        KeyBinding::new("shift-left", SelectLeft, field),
        KeyBinding::new("shift-right", SelectRight, field),
        KeyBinding::new(word!("left"), WordLeft, field),
        KeyBinding::new(word!("right"), WordRight, field),
        KeyBinding::new(word!("shift-left"), SelectWordLeft, field),
        KeyBinding::new(word!("shift-right"), SelectWordRight, field),
        KeyBinding::new(word!("backspace"), DeleteWordLeft, field),
        KeyBinding::new(word!("delete"), DeleteWordRight, field),
        KeyBinding::new("home", Home, field),
        KeyBinding::new("end", End, field),
        KeyBinding::new("shift-home", SelectHome, field),
        KeyBinding::new("shift-end", SelectEnd, field),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-left", Home, field),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-right", End, field),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-left", SelectHome, field),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-right", SelectEnd, field),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, field),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    #[test]
    fn password_layout_uses_one_bullet_per_grapheme_and_reversible_carets() {
        let password = "xř🇨🇿e\u{301}";
        let mut offsets = password
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        offsets.push(password.len());
        assert_eq!(offsets.len(), 5);
        for (n, index) in offsets.into_iter().enumerate() {
            let masked = masked_offset(password, index);
            assert_eq!(masked, n * MASK.len());
            assert_eq!(unmasked_offset(password, masked), index);
        }
    }

    struct Host {
        field: Entity<TextInput>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .on_action(|_: &Undo, _, _| panic!("field undo propagated to document"))
                .on_action(|_: &Redo, _, _| panic!("field redo propagated to document"))
                .on_action(|_: &Copy, _, _| panic!("field copy propagated to document"))
                .child(self.field.clone())
        }
    }

    fn mount(cx: &mut TestAppContext, secret: bool) -> (Entity<TextInput>, &mut VisualTestContext) {
        cx.update(crate::menus::setup);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let field = TextInput::new("", secret, cx);
            window.focus(&field.read(cx).focus_handle.clone(), cx);
            Host { field }
        });
        (host.read_with(cx, |host, _| host.field.clone()), cx)
    }

    #[gpui::test]
    fn field_shortcuts_and_menu_actions_stay_in_the_field(cx: &mut TestAppContext) {
        let (field, cx) = mount(cx, false);
        cx.simulate_keystrokes("t");
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "t");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        });
        assert!(field.read_with(cx, |f, _| f.content.is_empty()));
        cx.dispatch_action(Undo);
        cx.dispatch_action(Redo);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Copy);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "t");
        cx.dispatch_action(Cut);
        assert!(field.read_with(cx, |f, _| f.content.is_empty()));
        cx.dispatch_action(Paste);
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "t");
    }

    fn word_key(cx: &mut VisualTestContext, key: &str) {
        let modifier = if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        };
        cx.simulate_keystrokes(&format!("{modifier}-{key}"));
    }

    #[gpui::test]
    fn word_commands_edit_the_focused_find_query(cx: &mut TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.dispatch_action(crate::menus::Find);
        cx.simulate_keystrokes("t w o space w o r d s");
        word_key(cx, "backspace");
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().state.query.clone()),
            "two "
        );
        cx.dispatch_action(Undo);
        word_key(cx, "left");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-right"
        } else {
            "shift-end"
        });
        cx.dispatch_action(Copy);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "words");
        word_key(cx, "delete");
        assert_eq!(
            view.read_with(cx, |v, _| v.tab().state.query.clone()),
            "two "
        );
    }

    #[gpui::test]
    fn word_selection_and_deletion_use_unicode_boundaries(cx: &mut TestAppContext) {
        let (field, cx) = mount(cx, false);
        let text = "Žofie  e\u{301}té";
        cx.update(|w, cx| field.update(cx, |f, cx| f.set(text.into(), w, cx)));
        word_key(cx, "shift-left");
        assert_eq!(
            field.read_with(cx, |f, _| f.selected_range.clone()),
            "Žofie  ".len()..text.len()
        );
        cx.simulate_keystrokes("left");
        word_key(cx, "delete");
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "Žofie  ");
        cx.dispatch_action(Undo);
        word_key(cx, "shift-right");
        cx.dispatch_action(Copy);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "e\u{301}té"
        );
        cx.simulate_keystrokes("left");
        word_key(cx, "right");
        assert_eq!(field.read_with(cx, |f, _| f.cursor_offset()), text.len());
    }

    #[gpui::test]
    fn password_word_selection_does_not_reveal_spaces(cx: &mut TestAppContext) {
        let (field, cx) = mount(cx, true);
        let secret = "two words";
        cx.update(|w, cx| field.update(cx, |f, cx| f.set(secret.into(), w, cx)));
        word_key(cx, "shift-left");
        assert_eq!(
            field.read_with(cx, |f, _| f.selected_range.clone()),
            0..secret.len()
        );
    }

    #[gpui::test]
    fn a_page_field_click_keeps_the_caret_between_digits(cx: &mut TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.simulate_keystrokes("g 1 4 enter g");
        let field = view.read_with(cx, |v, _| v.number.clone());
        let position = field.read_with(cx, |input, _| {
            assert_eq!(input.selected_range, 0..2);
            // Stay inside the caret's hit area when the field has a fractional origin.
            caret(input, 1) - point(px(0.25), px(0.))
        });
        cx.simulate_click(position, gpui::Modifiers::none());
        assert_eq!(field.read_with(cx, |f, _| f.selected_range.clone()), 1..1);
        cx.simulate_keystrokes("backspace enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 4);
        // The centered text can move horizontally. Click the wrapper above it.
        let padding = field.read_with(cx, |f, _| caret(f, 0) - point(px(0.), px(11.)));
        cx.simulate_click(padding, gpui::Modifiers::none());
        field.update_in(cx, |f, w, _| {
            assert!(f.focus_handle.is_focused(w));
            assert_eq!(f.selected_range, 1..1);
        });
    }

    fn caret(field: &TextInput, index: usize) -> Point<Pixels> {
        let bounds = field.last_bounds.unwrap();
        let x = field.last_layout.as_ref().unwrap().x_for_index(index);
        point(bounds.left() + x, bounds.center().y)
    }

    #[gpui::test]
    fn find_drag_outside_tracks_both_edges_and_keeps_double_clicks(cx: &mut TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.dispatch_action(crate::menus::Find);
        cx.simulate_keystrokes("a b c d e f g h");
        let field = view.read_with(cx, |v, _| v.search.clone());
        let start = field.read_with(cx, |f, _| caret(f, 4));
        let button = MouseButton::Left;
        let mods = gpui::Modifiers::none();
        let right = point(px(340.), start.y);
        let left = point(px(4.), start.y);
        cx.simulate_mouse_down(start, button, mods);
        cx.simulate_mouse_move(right, button, mods);
        assert_eq!(field.read_with(cx, |f, _| f.selected_range.clone()), 4..8);
        cx.simulate_mouse_up(right, button, mods);
        assert_eq!(field.read_with(cx, |f, _| f.selected_range.clone()), 4..8);
        cx.simulate_mouse_down(start, button, mods);
        cx.simulate_mouse_up(left, button, mods);
        assert_eq!(field.read_with(cx, |f, _| f.selected_range.clone()), 0..4);
        cx.simulate_event(MouseDownEvent {
            position: start,
            button,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_mouse_up(start, button, mods);
        assert_eq!(field.read_with(cx, |f, _| f.selected_range.clone()), 0..8);
    }

    #[gpui::test]
    fn page_field_steps_until_commit_and_clamps_rounded_input(cx: &mut TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.simulate_keystrokes("g 1 2 up");
        view.read_with(cx, |v, cx| {
            assert_eq!(v.number.read(cx).content, "13");
            assert!(v.number.read(cx).edited());
            assert_eq!(v.tab().state.page, 1);
        });
        cx.simulate_keystrokes("enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 13);
        cx.simulate_keystrokes("g down escape");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 13);
        for (keys, page) in [
            ("g down enter", 12),
            ("g 1 . 6 enter", 2),
            ("g 9 9 enter", 24),
            ("g - 3 enter", 1),
            ("g 1 . 5 tab", 2),
        ] {
            cx.simulate_keystrokes(keys);
            assert_eq!(
                view.read_with(cx, |v, _| v.tab().state.page),
                page,
                "{keys}"
            );
        }
    }

    #[gpui::test]
    fn composition_replaces_its_utf16_range_as_one_edit(cx: &mut TestAppContext) {
        let (field, cx) = mount(cx, false);
        cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                field.set("😀old".into(), window, cx);
                field.replace_and_mark_text_in_range(Some(2..5), "ni", Some(0..2), window, cx);
                assert!(field.composing());
                assert_eq!(field.marked_text_range(window, cx), Some(2..4));
                field.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
                field.replace_text_in_range(None, "日", window, cx);
                assert!(!field.composing());
                assert_eq!(field.content, "😀日");
            })
        });
        cx.dispatch_action(Undo);
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "😀old");
        cx.dispatch_action(Redo);
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "😀日");
        cx.simulate_keystrokes("backspace backspace");
        assert!(field.read_with(cx, |f, _| f.content.is_empty()));
    }

    #[gpui::test]
    fn password_is_never_copied_and_reset_clears_history(cx: &mut TestAppContext) {
        let (field, cx) = mount(cx, true);
        cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
        cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                field.replace_text_in_range(None, "sëcret", window, cx);
                field.select(window, cx);
                assert_eq!(
                    field.text_for_range(0..6, &mut None, window, cx),
                    Some(MASK.repeat(6))
                );
            })
        });
        cx.dispatch_action(Copy);
        cx.dispatch_action(Cut);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "kept");
        assert_eq!(field.read_with(cx, |f, _| f.content.clone()), "sëcret");
        cx.update(|window, cx| field.update(cx, |field, cx| field.set(String::new(), window, cx)));
        cx.dispatch_action(Undo);
        assert!(field.read_with(cx, |f, _| f.content.is_empty()));
    }
}
