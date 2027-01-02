//! A single-line text field with input-method support. The owner draws the box around it (see
//! `widgets::field`) and handles Enter, Escape and Tab, which this leaves to bubble up. It emits
//! [`InputChanged`] when the person edits the text.
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, GlobalElementId,
    InspectorElementId, KeyDownEvent, KeyUpEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ShapedLine, SharedString, Style,
    Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point,
    prelude::*, px, relative, size,
};

use super::edit::{EditBuffer, Move};
use crate::i18n::t;
use crate::theme::theme;

const DOT: &str = "•";
const CARET_W: Pixels = px(1.);

/// Also sent while a syllable is being composed.
pub struct InputChanged;

impl EventEmitter<InputChanged> for TextInput {}

pub struct TextInput {
    pub focus: FocusHandle,
    buffer: EditBuffer,
    /// The text of the last [`InputChanged`].
    told: String,
    label: SharedString,
    placeholder: SharedString,
    /// Shows dots, and gives the text to nobody but the app.
    masked: bool,
    /// How far the text is shifted left to keep the caret visible.
    scroll: Pixels,
    /// From the last paint, for hit testing and for placing the candidate window.
    line: Option<ShapedLine>,
    bounds: Bounds<Pixels>,
    dragging: bool,
    /// Text of the composition that the key being held down right now has ended.
    committed: Option<Range<usize>>,
    _subscriptions: [Subscription; 2],
}

impl TextInput {
    /// `label` (for screen readers) and `placeholder` are text keys or plain text.
    pub fn new(
        label: impl Into<SharedString>,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.buffer.unmark();
            this.dragging = false;
            cx.notify();
        });
        // Switching windows commits as well, but without a key that could be passed on.
        let activation = cx.observe_window_activation(window, |this, _, _| this.committed = None);
        Self {
            focus,
            buffer: EditBuffer::default(),
            told: String::new(),
            label: label.into(),
            placeholder: placeholder.into(),
            masked: false,
            scroll: px(0.),
            line: None,
            bounds: Bounds::default(),
            dragging: false,
            committed: None,
            _subscriptions: [blur, activation],
        }
    }

    pub fn masked(self) -> Self {
        Self { masked: true, ..self }
    }

    /// From an offset in the text to one in the line on the screen.
    fn text_to_line(&self, offset: usize) -> usize {
        if self.masked { self.text()[..offset].chars().count() * DOT.len() } else { offset }
    }

    fn line_to_text(&self, offset: usize) -> usize {
        if !self.masked {
            return offset;
        }
        self.text().char_indices().nth(offset / DOT.len()).map_or(self.text().len(), |(at, _)| at)
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_text(&mut self, text: &str, selection: Range<usize>, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        self.buffer.select(selection);
        self.told = text.to_string();
        cx.notify();
    }

    /// The Korean IME commits on Enter and Escape and then passes the key on. That key belonged to
    /// the composition: it must not submit or close anything, and Escape takes the text back.
    /// Returns true for such a key. Whoever handles keys before the field has to ask first.
    pub fn end_composition(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(committed) = self.committed.take() else { return false };
        match e.keystroke.key.as_str() {
            "enter" => {}
            "escape" => self.buffer.insert(Some(committed), ""),
            _ => return false,
        }
        self.changed(window, cx);
        true
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if m.alt || m.platform {
            return;
        }
        if self.end_composition(e, window, cx) {
            return cx.stop_propagation();
        }
        match (m.control, e.keystroke.key.as_str()) {
            (false, "left") => self.buffer.go(Move::Left, m.shift),
            (false, "right") => self.buffer.go(Move::Right, m.shift),
            (false, "home") => self.buffer.go(Move::Home, m.shift),
            (false, "end") => self.buffer.go(Move::End, m.shift),
            (false, "backspace") => self.buffer.delete(Move::Left),
            (false, "delete") if !m.shift => self.buffer.delete(Move::Right),
            (true, "a") => self.buffer.select(0..self.text().len()),
            (true, "c") => self.copy(cx),
            (true, "x") => {
                self.copy(cx);
                if !self.buffer.selection().is_empty() {
                    self.buffer.insert(None, "");
                }
            }
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.buffer.insert(None, &text);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        self.changed(window, cx);
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let text = self.buffer.selected_text();
        if !text.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        }
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.invalidate_character_coordinates();
        if self.told != self.buffer.text() {
            self.told = self.buffer.text().to_string();
            cx.emit(InputChanged);
        }
        cx.notify();
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.offset_at(e.position);
        if self.buffer.marked().is_some() {
            // Committing calls back into this field, which only works outside of an update.
            cx.spawn(async move |this, cx| {
                commit_composition();
                this.update(cx, |this, cx| {
                    this.committed = None;
                    this.buffer.set_head(offset, false);
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        self.buffer.set_head(offset, e.modifiers.shift);
        self.dragging = true;
        self.changed(window, cx);
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let x = position.x - self.bounds.left() + self.scroll;
        self.line.as_ref().map_or(0, |line| self.line_to_text(line.closest_index_for_x(x)))
    }
}

/// Makes the input method commit what it is composing in the focused window. GPUI has no call for it.
#[cfg(not(windows))]
fn commit_composition() {}

#[cfg(windows)]
fn commit_composition() {
    use windows_sys::Win32::UI::Input::{Ime::*, KeyboardAndMouse::GetFocus};
    // SAFETY: plain Win32 calls; the context is checked and released on the thread that got it.
    unsafe {
        let window = GetFocus();
        let ime = ImmGetContext(window);
        if !ime.is_null() {
            ImmNotifyIME(ime, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
            ImmReleaseContext(window, ime);
        }
    }
}

/// All ranges in this trait are UTF-16.
impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            return None;
        }
        let range = self.buffer.range_from_utf16(&range);
        *adjusted = Some(self.buffer.range_to_utf16(&range));
        Some(self.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_to_utf16(&self.buffer.selection()),
            reversed: self.buffer.is_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer.marked().map(|range| self.buffer.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composed = self.buffer.marked();
        let range = range.map(|r| self.buffer.range_from_utf16(&r));
        self.buffer.insert(range, text);
        self.committed = composed.map(|range| range.start..self.buffer.head());
        self.changed(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.buffer.range_from_utf16(&r));
        self.buffer.compose(range, text, selected.map(|s| s.end));
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.buffer.range_from_utf16(&range);
        let x = |offset| bounds.left() - self.scroll + line.x_for_index(self.text_to_line(offset));
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_at(position).min(self.text().len());
        Some(self.buffer.range_to_utf16(&(0..offset)).end)
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("text-input")
            .role(Role::TextInput)
            .aria_label(t(&self.label))
            .aria_value(if self.masked { String::new() } else { self.text().to_string() })
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .flex()
            .flex_1()
            .items_center()
            .min_w_0()
            .h_full()
            .px(px(8.))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, _: &KeyUpEvent, _, _| this.committed = None))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .child(TextLine(cx.entity()))
    }
}

/// The text, selection and caret of a [`TextInput`].
struct TextLine(Entity<TextInput>);

impl Element for TextLine {
    type RequestLayoutState = ();
    type PrepaintState = ShapedLine;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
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
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> ShapedLine {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        self.0.update(cx, |input, _| {
            let empty = input.text().is_empty();
            let shown: SharedString = match input.masked {
                _ if empty => t(&input.placeholder).into(),
                true => DOT.repeat(input.text().chars().count()).into(),
                false => input.text().to_string().into(),
            };
            let color = if empty { theme().dim } else { theme().text }.into();
            let marked = input.buffer.marked().unwrap_or(0..0);
            let marked = input.text_to_line(marked.start)..input.text_to_line(marked.end);
            let run = |len, underline| TextRun {
                len,
                font: style.font(),
                color,
                background_color: None,
                underline,
                strikethrough: None,
            };
            let underline = UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false };
            let runs: Vec<_> = [
                run(marked.start, None),
                run(marked.len(), Some(underline)),
                run(shown.len() - marked.end, None),
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect();
            let line = window.text_system().shape_line(shown, font_size, &runs, None);

            let width = if empty { px(0.) } else { line.width() };
            let caret = if empty { px(0.) } else { line.x_for_index(input.text_to_line(input.buffer.head())) };
            let room = bounds.size.width - CARET_W;
            input.scroll = input
                .scroll
                .max(caret - room)
                .min(caret)
                .min(width - room)
                .max(px(0.));
            input.bounds = bounds;
            input.line = (!empty).then(|| line.clone());
            line
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        line: &mut ShapedLine,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.0.read(cx);
        let focus = input.focus.clone();
        let focused = focus.is_focused(window);
        let selection = input.buffer.selection();
        let selection = input.text_to_line(selection.start)..input.text_to_line(selection.end);
        let head = input.text_to_line(input.buffer.head());
        let dragging = input.dragging;
        let has_text = !input.text().is_empty();
        let origin = point(bounds.left() - input.scroll, bounds.top());
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);

        let bar = |from: Pixels, width: Pixels| {
            Bounds::new(point(origin.x + from, origin.y), size(width, bounds.size.height))
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if focused && !selection.is_empty() {
                let from = line.x_for_index(selection.start);
                let to = line.x_for_index(selection.end);
                window.paint_quad(fill(bar(from, to - from), theme().text_selection));
            }
            let height = window.line_height();
            line.paint(origin, height, TextAlign::Left, None, window, cx).ok();
            if focused && selection.is_empty() {
                let x = if has_text { line.x_for_index(head) } else { px(0.) };
                window.paint_quad(fill(bar(x, CARET_W), theme().accent));
            }
        });

        // On the window, so that a drag keeps selecting outside the field.
        if dragging {
            let input = self.0.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    input.update(cx, |input, cx| {
                        input.dragging &= e.dragging();
                        if input.dragging {
                            input.buffer.set_head(input.offset_at(e.position), true);
                            input.changed(window, cx);
                        }
                    });
                }
            });
            let input = self.0.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                input.update(cx, |input, _| input.dragging = false);
            });
        }
    }
}
