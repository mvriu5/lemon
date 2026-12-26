// Adapted from Zed Industries' GPUI 0.3 examples/input.rs (Apache-2.0).
// See licenses/gpui-APACHE.txt. Added wrapping, caret scrolling, and form actions.
use std::{
    cell::Cell,
    ops::Range,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions,
    div, fill, point, prelude::*, px, relative, rgb, rgba, size,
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
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        SendInput,
        NewLine,
        Up,
        Down,
        SelectUp,
        SelectDown,
    ]
);

pub struct Input {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<TextLayout>,
    single_line: bool,
    masked: bool,
    is_selecting: bool,
    composer: bool,
    pub motion: Cell<bool>,
    pulse_start: Instant,
    pulse_scheduled: bool,
    badges: Vec<crate::timecode::Mark>,
}

pub struct Submit;
impl EventEmitter<Submit> for Input {}
pub struct Edited;
impl EventEmitter<Edited> for Input {}

impl Input {
    pub fn new(placeholder: impl Into<String>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into().into(),
            selected_range: 0..0,
            marked_range: None,
            selection_reversed: false,
            last_layout: None,
            single_line: false,
            masked: false,
            is_selecting: false,
            composer: false,
            motion: Cell::new(true),
            pulse_start: Instant::now(),
            pulse_scheduled: false,
            badges: vec![],
        }
    }
    pub fn composer(mut self) -> Self {
        self.composer = true;
        self
    }
    fn edited(&mut self, cx: &mut Context<Self>) {
        if self.composer {
            self.badges = crate::timecode::marks(&self.content);
            self.pulse_start = Instant::now();
            cx.emit(Edited);
        }
        cx.notify()
    }

    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self.single_line()
    }

    pub fn value(&self) -> String {
        self.content.to_string()
    }

    pub fn set_value(&mut self, value: String, cx: &mut Context<Self>) {
        let value = self.normalize(&value);
        self.selected_range = value.len()..value.len();
        self.content = value.into();
        self.marked_range = None;
        self.selection_reversed = false;
        self.last_layout = None;
        self.is_selecting = false;
        self.edited(cx);
    }

    fn normalize(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.single_line {
            text.replace('\n', " ")
        } else {
            text
        }
    }

    fn vertical(&mut self, direction: f32, select: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(layout) = &self.last_layout else {
            return;
        };
        let mut pos = layout.position(self.cursor_offset());
        pos.y += layout.height * (direction + 0.5);
        let index = self.index_for_mouse_position(pos);
        if select {
            self.select_to(index, window, cx)
        } else {
            self.move_to(index, window, cx)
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
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();
        if event.click_count >= 3 {
            self.select_all(&SelectAll, window, cx);
            return;
        }
        if event.click_count == 2 {
            let at = self.index_for_mouse_position(event.position);
            if let Some(span) = self
                .badges
                .iter()
                .find(|m| m.span.contains(&at))
                .map(|m| m.span.clone())
            {
                self.move_to(span.start, window, cx);
                self.select_to(span.end, window, cx);
                return;
            }
            if let Some((start, word)) = self
                .content
                .split_word_bound_indices()
                .find(|(start, word)| *start + word.len() > at)
            {
                let end = start + word.len();
                self.move_to(start, window, cx);
                self.select_to(end, window, cx);
                return;
            }
        }

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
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
        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.pulse_start = Instant::now();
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

        let Some(layout) = &self.last_layout else {
            return 0;
        };
        if layout.content != self.content {
            return self.cursor_offset();
        }
        let mut y = layout.origin.y;
        let mut offset = 0;
        if position.y < y {
            return 0;
        }
        for line in &layout.lines {
            let bottom = y + line.size(layout.height).height;
            if position.y < bottom {
                let local = point(position.x - layout.origin.x, position.y - y);
                let hit = offset
                    + line
                        .closest_index_for_position(local, layout.height)
                        .unwrap_or_else(|i| i);
                return self.content.floor_char_boundary(hit);
            }
            offset += line.len() + 1;
            y = bottom;
        }
        self.content.len()
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.pulse_start = Instant::now();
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
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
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
}
impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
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
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = self.normalize(new_text);
        let new_text = new_text.as_str();
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        self.edited(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        self.edited(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        if layout.content != self.content {
            return None;
        }
        layout.fragments(range).into_iter().next()
    }
    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.last_layout
            .as_ref()
            .filter(|l| l.content == self.content)
            .map(|l| l.fragments(self.range_from_utf16(&range_utf16)))
            .unwrap_or_default()
    }
    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_for_mouse_position(position)))
    }
}

struct TextLayout {
    lines: Vec<WrappedLine>,
    content: SharedString,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    height: Pixels,
}

impl TextLayout {
    fn position(&self, mut index: usize) -> Point<Pixels> {
        let mut pos = self.origin;
        for line in &self.lines {
            if index <= line.len() {
                return pos
                    + line
                        .position_for_index(index, self.height)
                        .unwrap_or_default();
            }
            index -= line.len() + 1;
            pos.y += line.size(self.height).height;
        }
        pos
    }
    fn fragments(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut start = self.position(range.start);
        let end = self.position(range.end);
        let mut fragments = Vec::new();
        while start.y < end.y - self.height * 0.5 {
            fragments.push(Bounds::new(
                start,
                size((self.bounds.right() - start.x).max(px(1.)), self.height),
            ));
            start.x = self.bounds.left();
            start.y += self.height;
        }
        fragments.push(Bounds::new(
            start,
            size((end.x - start.x).max(px(1.)), self.height),
        ));
        fragments
    }
}

struct TextElement {
    input: Entity<Input>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<TextLayout>;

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
        style.size.height = relative(1.).into();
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

        let cursor = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), rgb(0x90949e).into())
        } else if input.masked {
            // Keep byte offsets aligned even when a pasted token contains UTF-8.
            ("*".repeat(content.len()).into(), style.color)
        } else {
            (content.clone(), style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref() {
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
        } else if !input.badges.is_empty() {
            let mut runs = Vec::new();
            let mut start = 0;
            for mark in &input.badges {
                if start < mark.span.start {
                    runs.push(TextRun {
                        len: mark.span.start - start,
                        ..run.clone()
                    })
                }
                let mut badge = run.clone();
                badge.len = mark.span.len();
                badge.color = rgb(0x33465d).into();
                badge.font.weight = gpui::FontWeight::MEDIUM;
                runs.push(badge);
                start = mark.span.end;
            }
            if start < display_text.len() {
                runs.push(TextRun {
                    len: display_text.len() - start,
                    ..run
                })
            }
            runs
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());

        let wrap = (!input.single_line).then(|| (bounds.size.width - px(2.)).max(px(1.)));
        let lines = window
            .text_system()
            .shape_text(display_text, font_size, &runs, wrap, None)
            .ok()?
            .into_vec();
        let height = window.line_height().max(px(1.));
        let mut layout = TextLayout {
            lines,
            content,
            bounds,
            origin: bounds.origin,
            height,
        };
        let caret = layout.position(cursor);
        if input.single_line {
            layout.origin.y += ((bounds.size.height - height) * 0.5).max(px(0.));
            let old = input
                .last_layout
                .as_ref()
                .map(|l| l.bounds.left() - l.origin.x)
                .unwrap_or_default();
            let width = layout.lines.first().map(|l| l.width()).unwrap_or_default();
            let scroll = old
                .min(caret.x - bounds.left())
                .max(caret.x + px(2.) - bounds.right());
            layout.origin.x -= scroll.min(width + px(2.) - bounds.size.width).max(px(0.));
        } else {
            let old = input
                .last_layout
                .as_ref()
                .map(|l| l.bounds.top() - l.origin.y)
                .unwrap_or_default();
            let total = layout
                .lines
                .iter()
                .fold(px(0.), |h, line| h + line.size(height).height);
            let scroll = old
                .min(caret.y - bounds.top())
                .max(caret.y + height - bounds.bottom());
            layout.origin.y -= scroll
                .min(total - bounds.size.height)
                .min(caret.y - bounds.top())
                .max(px(0.));
        }
        Some(layout)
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
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let Some(layout) = prepaint.take() else {
            return;
        };
        let selected = self.input.read(cx).selected_range.clone();
        let focused = focus_handle.is_focused(window);
        for badge in &self.input.read(cx).badges {
            for mut rect in layout.fragments(badge.span.clone()) {
                if rect.size.width <= px(1.) || !rect.intersects(&bounds) {
                    continue;
                }
                rect.origin.x -= px(1.5);
                rect.size.width += px(3.);
                rect.origin.y += px(1.);
                rect.size.height -= px(2.);
                window.paint_quad(fill(rect, rgb(0xe6ebf1)).corner_radii(px(5.)));
            }
        }
        if focused && !selected.is_empty() {
            for rect in layout.fragments(selected.clone()) {
                if rect.intersects(&bounds) {
                    window.paint_quad(fill(rect, rgba(0x558cff42)));
                }
            }
        }
        let mut origin = layout.origin;
        for line in &layout.lines {
            let bottom = origin.y + line.size(layout.height).height;
            if origin.y > bounds.bottom() {
                break;
            }
            if bottom >= bounds.top() {
                let _ = line.paint(
                    origin,
                    layout.height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            origin.y = bottom;
        }
        if focused && selected.is_empty() {
            let input = self.input.read(cx);
            let mut opacity = 1.;
            if input.composer
                && input.motion.get()
                && !cx.reduce_motion()
                && window.is_window_active()
            {
                // Only wake the focused input. A keystroke immediately restores a solid caret.
                let t = (input.pulse_start.elapsed().as_secs_f32() - 0.25).max(0.);
                opacity = 0.57 + 0.43 * (t * std::f32::consts::TAU / 1.14).cos();
                if !input.pulse_scheduled {
                    self.input.update(cx, |s, cx| {
                        s.pulse_scheduled = true;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(48))
                                .await;
                            let _ = this.update(cx, |s, cx| {
                                s.pulse_scheduled = false;
                                cx.notify()
                            });
                        })
                        .detach();
                    });
                }
            }
            let mut pos = layout.position(selected.start);
            pos.y += px(2.);
            window.paint_quad(
                fill(
                    Bounds::new(pos, size(px(1.6), (layout.height - px(4.)).max(px(1.)))),
                    rgb(0x26292f).opacity(opacity),
                )
                .corner_radii(px(1.)),
            );
        }
        self.input
            .update(cx, |input, _| input.last_layout = Some(layout));
    }
}

impl Render for Input {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_action(cx.listener(|_: &mut Self, _: &SendInput, _, cx| cx.emit(Submit)))
            .on_action(cx.listener(|this: &mut Self, _: &NewLine, w, cx| {
                if !this.single_line {
                    this.replace_text_in_range(None, "\n", w, cx)
                }
            }))
            .on_action(
                cx.listener(|this: &mut Self, _: &Up, w, cx| this.vertical(-1., false, w, cx)),
            )
            .on_action(
                cx.listener(|this: &mut Self, _: &Down, w, cx| this.vertical(1., false, w, cx)),
            )
            .on_action(
                cx.listener(|this: &mut Self, _: &SelectUp, w, cx| this.vertical(-1., true, w, cx)),
            )
            .on_action(
                cx.listener(|this: &mut Self, _: &SelectDown, w, cx| {
                    this.vertical(1., true, w, cx)
                }),
            )
            .size_full()
            .overflow_hidden()
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub fn init(cx: &mut App) {
    let context = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
        KeyBinding::new("enter", SendInput, context),
        KeyBinding::new("shift-enter", NewLine, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
    ]);
}
