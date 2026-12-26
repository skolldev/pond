//! One line of text to write in, on paper: the name of this computer, and an address.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    Role, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::actions::{Paste, main_key};
use crate::theme::{self, Theme};

actions!(
    field,
    [
        Backspace,
        Delete,
        DeleteWord,
        DeleteToStart,
        Left,
        Right,
        WordLeft,
        WordRight,
        Start,
        End,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectToStart,
        SelectToEnd,
        SelectAll,
        Cut,
        Copy,
        /// Done with it.
        Submit,
    ]
);

pub fn bind_keys(cx: &mut App) {
    const FIELD: Option<&str> = Some("Field");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, FIELD),
        KeyBinding::new("shift-backspace", Backspace, FIELD),
        KeyBinding::new("delete", Delete, FIELD),
        KeyBinding::new("alt-backspace", DeleteWord, FIELD),
        KeyBinding::new(main_key!("backspace"), DeleteToStart, FIELD),
        KeyBinding::new("left", Left, FIELD),
        KeyBinding::new("right", Right, FIELD),
        KeyBinding::new("alt-left", WordLeft, FIELD),
        KeyBinding::new("alt-right", WordRight, FIELD),
        KeyBinding::new("up", Start, FIELD),
        KeyBinding::new("down", End, FIELD),
        KeyBinding::new("home", Start, FIELD),
        KeyBinding::new("end", End, FIELD),
        KeyBinding::new(main_key!("left"), Start, FIELD),
        KeyBinding::new(main_key!("right"), End, FIELD),
        KeyBinding::new("shift-left", SelectLeft, FIELD),
        KeyBinding::new("shift-right", SelectRight, FIELD),
        KeyBinding::new("alt-shift-left", SelectWordLeft, FIELD),
        KeyBinding::new("alt-shift-right", SelectWordRight, FIELD),
        KeyBinding::new(main_key!("shift-left"), SelectToStart, FIELD),
        KeyBinding::new(main_key!("shift-right"), SelectToEnd, FIELD),
        KeyBinding::new(main_key!("a"), SelectAll, FIELD),
        KeyBinding::new(main_key!("x"), Cut, FIELD),
        KeyBinding::new(main_key!("c"), Copy, FIELD),
        KeyBinding::new("enter", Submit, FIELD),
    ]);
}

pub enum FieldEvent {
    Submitted,
    /// The focus left it.
    Left,
}

pub struct Field {
    focus: FocusHandle,
    label: SharedString,
    hint: SharedString,
    text: SharedString,
    selected: Range<usize>,
    reversed: bool,
    /// What an input method is still composing.
    marked: Option<Range<usize>>,
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the text is pushed to the left, so that the caret stays in view.
    pushed: Pixels,
    selecting: bool,
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(
        label: impl Into<SharedString>,
        hint: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            label: label.into(),
            hint: hint.into(),
            text: "".into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            line: None,
            bounds: None,
            pushed: px(0.),
            selecting: false,
        }
    }

    /// Tells [`FieldEvent::Left`] from now on, in the window it is shown in.
    pub fn watch_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_blur(&self.focus, window, |_, _, cx| cx.emit(FieldEvent::Left))
            .detach();
    }

    pub fn text(&self) -> &str {
        self.text.trim()
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.selected = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn go(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = to..to;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = to;
        } else {
            self.selected.end = to;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn before(&self, at: usize) -> usize {
        let mut letters = self.text.grapheme_indices(true).rev();
        letters
            .find_map(|(i, _)| (i < at).then_some(i))
            .unwrap_or(0)
    }

    fn after(&self, at: usize) -> usize {
        let mut letters = self.text.grapheme_indices(true);
        letters
            .find_map(|(i, _)| (i > at).then_some(i))
            .unwrap_or(self.text.len())
    }

    fn word_before(&self, at: usize) -> usize {
        let mut words = self.text.unicode_word_indices().rev();
        words.find_map(|(i, _)| (i < at).then_some(i)).unwrap_or(0)
    }

    fn word_after(&self, at: usize) -> usize {
        let mut words = self.text.unicode_word_indices();
        words
            .find_map(|(i, word)| (i + word.len() > at).then_some(i + word.len()))
            .unwrap_or(self.text.len())
    }

    /// Takes out what is selected, or else what lies up to `to`.
    fn cut_to(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select(to, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn at_point(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (&self.bounds, &self.line) else {
            return 0;
        };
        if self.text.is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left() + self.pushed)
    }

    fn at_utf16(&self, at: usize) -> usize {
        let mut wide = 0;
        for (index, letter) in self.text.char_indices() {
            if wide >= at {
                return index;
            }
            wide += letter.len_utf16();
        }
        self.text.len()
    }

    fn to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }

    fn range_of_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.at_utf16(range.start)..self.at_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }

    fn put(&mut self, range: Option<Range<usize>>, text: &str) -> usize {
        let range = range
            .map(|range| self.range_of_utf16(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let mut whole = self.text.to_string();
        // One line, whatever was pasted.
        let text = text.replace(['\n', '\r', '\t'], " ");
        whole.replace_range(range.clone(), &text);
        self.text = whole.into();
        range.start
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_of_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.put(range, text);
        let end = start + text.len();
        self.marked = None;
        self.go(end, window, cx);
        window.notify_text_input_changed(&self.focus);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.put(range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let wide = self.to_utf16(start);
        self.selected = selected.map_or(start + text.len()..start + text.len(), |range| {
            self.range_of_utf16(&(wide + range.start..wide + range.end))
        });
        self.reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.range_of_utf16(&range);
        let x = |at| bounds.left() + line.x_for_index(at) - self.pushed;
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(self.at_point(point)))
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(theme::mood(window.appearance()));
        let focused = self.focus.is_focused(window);
        div()
            .id("field")
            .key_context("Field")
            .track_focus(&self.focus)
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .aria_value(self.text.clone())
            .aria_placeholder(self.hint.clone())
            .on_action(cx.listener(|this, _: &Backspace, window, cx| {
                this.cut_to(this.before(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Delete, window, cx| {
                this.cut_to(this.after(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteWord, window, cx| {
                this.cut_to(this.word_before(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteToStart, window, cx| {
                this.cut_to(0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Left, window, cx| {
                let to = if this.selected.is_empty() {
                    this.before(this.caret())
                } else {
                    this.selected.start
                };
                this.go(to, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Right, window, cx| {
                let to = if this.selected.is_empty() {
                    this.after(this.caret())
                } else {
                    this.selected.end
                };
                this.go(to, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| {
                this.go(this.word_before(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| {
                this.go(this.word_after(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Start, window, cx| this.go(0, window, cx)))
            .on_action(cx.listener(|this, _: &End, window, cx| {
                this.go(this.text.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                this.select(this.before(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
                this.select(this.after(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, window, cx| {
                this.select(this.word_before(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, window, cx| {
                this.select(this.word_after(this.caret()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectToStart, window, cx| {
                this.select(0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectToEnd, window, cx| {
                this.select(this.text.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.go(0, window, cx);
                this.select(this.text.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.copy(cx);
                if !this.selected.is_empty() {
                    this.replace_text_in_range(None, "", window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.replace_text_in_range(None, text.trim(), window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Submitted)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let at = this.at_point(event.position);
                    match event.click_count {
                        2 => {
                            this.go(this.word_before(this.after(at)), window, cx);
                            this.select(this.word_after(at), window, cx);
                        }
                        3 => {
                            this.go(0, window, cx);
                            this.select(this.text.len(), window, cx);
                        }
                        _ if event.modifiers.shift => this.select(at, window, cx),
                        _ => {
                            this.selecting = true;
                            this.go(at, window, cx);
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.selecting && event.pressed_button == Some(MouseButton::Left) {
                    this.select(this.at_point(event.position), window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.selecting = false),
            )
            .cursor(CursorStyle::IBeam)
            .w_full()
            .h(px(30.))
            .px(px(9.))
            .flex()
            .items_center()
            .rounded(px(7.))
            .bg(theme.paper_ink.opacity(0.045))
            .border_1()
            .border_color(if focused {
                theme.leaf
            } else {
                theme.paper_ink.opacity(0.16)
            })
            .overflow_hidden()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(theme.paper_ink)
            .child(Line {
                field: cx.entity(),
                hint: theme.paper_soft,
                marks: theme.leaf,
            })
    }
}

/// The text itself, with its selection and its caret.
struct Line {
    field: Entity<Field>,
    hint: gpui::Hsla,
    marks: gpui::Hsla,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Option<(ShapedLine, PaintQuad, Pixels)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let style = window.text_style();
        let (text, color) = if field.text.is_empty() {
            (field.hint.clone(), self.hint)
        } else {
            (field.text.clone(), style.color)
        };
        let run = |len, marked: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: marked.then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        let runs: Vec<TextRun> = match &field.marked {
            Some(marked) => vec![
                run(marked.start, false),
                run(marked.len(), true),
                run(text.len() - marked.end, false),
            ],
            None => vec![run(text.len(), false)],
        };
        let runs: Vec<TextRun> = runs.into_iter().filter(|run| run.len > 0).collect();
        let size_of_text = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, size_of_text, &runs, None);

        let caret = line.x_for_index(field.caret());
        let mut pushed = field
            .pushed
            .min((line.width() - bounds.size.width + px(2.)).max(px(0.)));
        pushed = pushed.min(caret).max(caret - bounds.size.width + px(2.));
        let x = |at| bounds.left() + line.x_for_index(at) - pushed;
        let mark = if field.selected.is_empty() {
            let caret = Bounds::new(
                point(x(field.caret()), bounds.top()),
                size(px(1.5), bounds.size.height),
            );
            fill(caret, self.marks)
        } else {
            let selected = Bounds::from_corners(
                point(x(field.selected.start), bounds.top()),
                point(x(field.selected.end), bounds.bottom()),
            );
            fill(selected, self.marks.opacity(0.28))
        };
        Some((line, mark, pushed))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        ready: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        let Some((line, mark, pushed)) = ready.take() else {
            return;
        };
        if focus.is_focused(window) {
            window.paint_quad(mark);
        }
        let origin = point(bounds.left() - pushed, bounds.top());
        let height = window.line_height();
        let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
        self.field.update(cx, |field, _| {
            field.line = Some(line);
            field.bounds = Some(bounds);
            field.pushed = pushed;
        });
    }
}
