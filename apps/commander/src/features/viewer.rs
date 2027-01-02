//! File viewer (ViewerDialog.svelte): the beginning of a file as wrapped text.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use cmdr_core::{Entry, TextPreview, read_text_preview};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, DismissEvent, EventEmitter, FocusHandle,
    HighlightStyle, IndentAdjustment, KeyDownEvent, LineFragment, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, StyledText, Task, TextLayout, Window, canvas,
    div, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::format::format_size;
use crate::i18n::{core_error, t, tf};
use crate::keymap::chord_of;
use crate::theme::theme;
use crate::ui::list::{ListState, SCROLLBAR_W, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};
use crate::views::mono_font;

pub const COMMANDS: &[Command] = &[Command::new("file.view", ("보기", "View"), &["F3"], open)];

const PREVIEW_BYTES: usize = 256 * 1024;
const FONT: Pixels = px(12.5);
const LINE: Pixels = px(19.);
/// Columns between tab stops, as in a browser.
const TAB: f32 = 8.;

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let Some(entry) = app.tab().current().filter(|e| !e.is_dir).cloned() else {
        return app.say(t("msg.noFile"), false, cx);
    };
    show(app, entry, window, cx);
}

pub fn show(app: &mut Commander, entry: Entry, window: &mut Window, cx: &mut Context<Commander>) {
    app.remember_file(&entry.path);
    app.open_modal(window, cx, |_, cx| ViewerDialog::new(entry, cx));
}

/// Text prepared for drawing: line ends are "\n" and tabs are spaces up to the next stop.
struct Document {
    text: String,
    /// Where the tabs were, for copying.
    tabs: Vec<Range<usize>>,
    /// What each row shows, without the line end.
    rows: Vec<Range<usize>>,
    /// The width `rows` were made for.
    width: Pixels,
}

impl Document {
    /// `advance` gives the width of a character.
    fn new(source: &str, mut advance: impl FnMut(char) -> f32) -> Self {
        let space = advance(' ').max(1.);
        let stop = space * TAB;
        let (mut text, mut tabs, mut x) = (String::with_capacity(source.len()), Vec::new(), 0.);
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => {
                    if c == '\r' {
                        chars.next_if_eq(&'\n');
                    }
                    text.push('\n');
                    x = 0.;
                }
                '\t' => {
                    let spaces = ((stop - x % stop) / space).round().max(1.);
                    let start = text.len();
                    text.extend(std::iter::repeat_n(' ', spaces as usize));
                    tabs.push(start..text.len());
                    x += spaces * space;
                }
                c => {
                    text.push(c);
                    x += advance(c);
                }
            }
        }
        Self { text, tabs, rows: Vec::new(), width: px(0.) }
    }

    /// Makes the rows. `breaks` gives the offsets where a line continues on the next row.
    fn wrap(&mut self, width: Pixels, mut breaks: impl FnMut(&str) -> Vec<usize>) {
        self.width = width;
        self.rows.clear();
        let mut start = 0;
        for line in self.text.split_terminator('\n') {
            let mut from = start;
            for at in breaks(line) {
                self.rows.push(from..start + at);
                from = start + at;
            }
            self.rows.push(from..start + line.len());
            start += line.len() + 1;
        }
    }

    fn row_of(&self, offset: usize) -> usize {
        self.rows.partition_point(|row| row.start <= offset).saturating_sub(1)
    }

    /// The text of a range as it was in the file, except for the line ends.
    fn copy(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        let mut from = range.start;
        let first = self.tabs.partition_point(|tab| tab.end <= range.start);
        for tab in self.tabs[first..].iter().take_while(|tab| tab.start < range.end) {
            out.push_str(&self.text[from..tab.start.max(from)]);
            out.push('\t');
            from = tab.end.min(range.end);
        }
        out.push_str(&self.text[from..range.end]);
        if cfg!(windows) { out.replace('\n', "\r\n") } else { out }
    }
}

enum Content {
    Loading,
    Binary,
    Failed(String),
    Text(Document),
}

/// What the last frame showed.
#[derive(Default)]
struct Shown {
    bounds: Cell<Bounds<Pixels>>,
    rows: RefCell<Vec<(usize, TextLayout)>>,
}

impl Shown {
    fn range(&self) -> Range<usize> {
        let rows = self.rows.borrow();
        rows.first().map_or(0, |row| row.0)..rows.last().map_or(0, |row| row.0 + 1)
    }
}

struct ViewerDialog {
    entry: Entry,
    content: Content,
    /// Size of the text when it is only the beginning of the file.
    cut_at: Option<u64>,
    list: ListState,
    shown: Rc<Shown>,
    /// Where the selection starts and where the pointer left it.
    selection: (usize, usize),
    /// Follows the pointer while the button is down.
    drag: Option<Task<()>>,
    pointer: Point<Pixels>,
    view: FocusHandle,
    close: FocusHandle,
}

impl ViewerDialog {
    fn new(entry: Entry, cx: &mut Context<Self>) -> Self {
        let (path, fonts) = (entry.path.clone(), cx.text_system().clone());
        let read = cx.background_spawn(async move {
            let TextPreview { text, truncated, binary, .. } =
                read_text_preview(&path, PREVIEW_BYTES).map_err(|e| core_error(&e))?;
            if binary {
                return Ok((Content::Binary, None));
            }
            let cut_at = truncated.then_some(text.len() as u64);
            let font = fonts.resolve_font(&mono_font());
            // Measuring one character is slow.
            let mut widths = HashMap::new();
            let document = Document::new(&text, |c| {
                *widths.entry(c).or_insert_with(|| fonts.layout_width(font, FONT, c).into())
            });
            Ok((Content::Text(document), cut_at))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                (this.content, this.cut_at) = result.unwrap_or_else(|e| (Content::Failed(e), None));
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            entry,
            content: Content::Loading,
            cut_at: None,
            list: ListState::new(),
            shown: Rc::default(),
            selection: (0, 0),
            drag: None,
            pointer: Point::default(),
            view: cx.focus_handle(),
            close: cx.focus_handle(),
        }
    }

    fn selected(&self) -> Range<usize> {
        let (a, b) = self.selection;
        a.min(b)..a.max(b)
    }

    /// Wraps the text again when the width has changed.
    fn wrap(&mut self, cx: &App) {
        let width = self.shown.bounds.get().size.width - SCROLLBAR_W;
        let Content::Text(document) = &mut self.content else { return };
        if width <= px(0.) || width == document.width {
            return;
        }
        let top = document.rows.get(self.shown.range().start).map(|row| row.start);
        let mut wrapper = cx.text_system().line_wrapper(mono_font(), FONT);
        document.wrap(width, |line| {
            let line = [LineFragment::text(line)];
            wrapper.wrap_line(&line, width, IndentAdjustment::NoIndent).map(|at| at.ix).collect()
        });
        if let Some(top) = top {
            self.list.reveal(document.row_of(top));
        }
    }

    /// The place in the text closest to a point. Above or below the rows it is the next row there,
    /// which also scrolls into view.
    fn offset_at(&self, at: Point<Pixels>) -> Option<usize> {
        let Content::Text(document) = &self.content else { return None };
        let (bounds, range) = (self.shown.bounds.get(), self.shown.range());
        let last = document.rows.len().checked_sub(1)?;
        if at.y < bounds.top() {
            let row = range.start.saturating_sub(1).min(last);
            self.list.reveal(row);
            return Some(document.rows[row].start);
        }
        if at.y >= bounds.bottom() {
            let row = range.end.min(last);
            self.list.reveal(row);
            return Some(document.rows[row].end);
        }
        let shown = self.shown.rows.borrow();
        let Some((row, layout)) = shown.iter().find(|(_, layout)| at.y < layout.bounds().bottom()) else {
            return Some(document.rows[last].end);
        };
        let line = layout.line_layout_for_index(0);
        let within = line.map_or(0, |line| {
            line.unwrapped_layout.closest_index_for_x(at.x - layout.bounds().left())
        });
        let row = document.rows.get(*row)?;
        Some((row.start + within).min(row.end))
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.offset_at(e.position) else { return };
        self.selection = (if e.modifiers.shift { self.selection.0 } else { at }, at);
        self.pointer = e.position;
        // Also without a move: held below the text, the pointer keeps scrolling it.
        self.drag = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                if this.update(cx, |this, cx| this.follow(cx)).is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.offset_at(self.pointer).filter(|at| *at != self.selection.1) {
            self.selection.1 = at;
            cx.notify();
        }
    }

    /// Notes where the text is, and listens to the mouse everywhere while selecting.
    fn tracker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (shown, this, dragging) = (self.shown.clone(), cx.entity(), self.drag.is_some());
        let resized = this.clone();
        canvas(
            move |bounds, _, cx| {
                if shown.bounds.replace(bounds).size.width != bounds.size.width {
                    cx.defer(move |cx| resized.update(cx, |_, cx| cx.notify()));
                }
            },
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let moved = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() {
                        moved.update(cx, |this, cx| {
                            this.pointer = e.position;
                            if e.dragging() {
                                this.follow(cx);
                            } else {
                                this.drag = None;
                            }
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    this.update(cx, |this, _| this.drag = None);
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn render_text(&self, count: usize, cx: &Context<Self>) -> AnyElement {
        let (this, shown) = (cx.entity(), self.shown.clone());
        let rows = virtual_list("view-rows", count, &self.list, move |range, _, cx| {
            let this = this.read(cx);
            let Content::Text(document) = &this.content else { return Vec::new() };
            let (selected, color) = (this.selected(), theme().text_selection);
            let mut layouts = shown.rows.borrow_mut();
            layouts.clear();
            range
                .map(|ix| {
                    let row = document.rows[ix].clone();
                    let mut text = document.text[row.clone()].to_string();
                    // A selected line end shows as a space, so that empty lines are marked too.
                    let line_end = document.text.as_bytes().get(row.end) == Some(&b'\n');
                    let mut end = row.end;
                    if line_end && selected.contains(&row.end) {
                        text.push(' ');
                        end += 1;
                    }
                    let marked = selected.start.max(row.start)..selected.end.min(end);
                    let highlight = (marked.start < marked.end).then(|| {
                        let style = HighlightStyle { background_color: Some(color.into()), ..Default::default() };
                        (marked.start - row.start..marked.end - row.start, style)
                    });
                    let text = StyledText::new(text).with_highlights(highlight);
                    layouts.push((ix, text.layout().clone()));
                    div().w_full().h(LINE).whitespace_nowrap().child(text).into_any_element()
                })
                .collect()
        });
        rows.font(mono_font())
            .text_size(FONT)
            .line_height(LINE)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .into_any_element()
    }
}

impl EventEmitter<DismissEvent> for ViewerDialog {}

impl Modal for ViewerDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.8), ..Frame::new(self.entry.name.clone()).width(860.) }
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        vec![self.view.clone(), self.close.clone()]
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.wrap(cx);
        let ring = self.view.is_focused(window) && window.last_input_was_keyboard();
        let c = theme();
        let note = |key| div().text_color(c.dim).child(t(key)).into_any_element();
        let content = match &self.content {
            Content::Loading => note("view.loading"),
            Content::Binary => note("view.binary"),
            Content::Failed(e) => {
                div().id("error").role(Role::Alert).text_color(c.bad).child(e.clone()).into_any_element()
            }
            Content::Text(document) => self.render_text(document.rows.len(), cx),
        };
        div()
            .id("view")
            .role(Role::Document)
            .aria_label(self.entry.name.clone())
            .track_focus(&self.view)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.tracker(cx))
            .child(content)
            // Around the text and not over it, like an outline.
            .when(ring, |el| {
                let ring = div().absolute().inset(px(-5.)).rounded(px(3.)).border_2();
                el.child(ring.border_color(c.accent))
            })
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut info = format_size(self.entry.size);
        if let Some(size) = self.cut_at {
            info = format!("{info} {}", tf("view.truncated", &[("size", format_size(size).into())]));
        }
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .child(div().text_color(theme().dim).child(info))
            .child(button("close", t("btn.close"), Kind::Normal, false, &self.close, close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if chord == "F3" {
            // Not for the repeats of the press that opened the viewer.
            if !e.is_held {
                cx.emit(DismissEvent);
            }
            return true;
        }
        let Content::Text(document) = &self.content else { return false };
        let Some(last) = document.rows.len().checked_sub(1) else { return false };
        let shown = self.shown.range();
        let page = shown.len().saturating_sub(2).max(1);
        let row = match chord.as_str() {
            "Up" => shown.start.saturating_sub(1),
            "Down" => shown.end,
            "PageUp" | "Shift+Space" => shown.start.saturating_sub(page),
            "PageDown" | "Space" => shown.end.saturating_sub(1) + page,
            "Home" | "Ctrl+Home" => 0,
            "End" | "Ctrl+End" => last,
            "Ctrl+A" => {
                self.selection = (0, document.text.len());
                return true;
            }
            "Ctrl+C" => {
                let range = self.selected();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(document.copy(range)));
                }
                return true;
            }
            _ => return false,
        };
        self.list.reveal(row.min(last));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hangul is two columns wide.
    fn document(source: &str) -> Document {
        Document::new(source, |c| if c.is_ascii() { 7. } else { 14. })
    }

    fn rows(document: &Document) -> Vec<&str> {
        document.rows.iter().map(|row| &document.text[row.clone()]).collect()
    }

    #[test]
    fn splits_and_wraps_lines() {
        let mut d = document("one\r\n\r\ntwo\rthree\n");
        d.wrap(px(100.), |_| Vec::new());
        assert_eq!(rows(&d), ["one", "", "two", "three"]);
        d.wrap(px(20.), |line| (2..line.len()).step_by(2).collect());
        assert_eq!(rows(&d), ["on", "e", "", "tw", "o", "th", "re", "e"]);
        assert_eq!(d.row_of(0), 0);
        assert_eq!(d.row_of(2), 1);
        assert_eq!(d.row_of(d.text.len()), 7);
        let mut empty = document("");
        empty.wrap(px(100.), |_| Vec::new());
        assert!(empty.rows.is_empty());
    }

    #[test]
    fn tabs_reach_the_next_stop_and_are_copied_as_tabs() {
        let d = document("a\tb\n가나\tc\n12345678\td");
        assert_eq!(d.text, "a       b\n가나    c\n12345678        d");
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(d.copy(0..d.text.len()), format!("a\tb{eol}가나\tc{eol}12345678\td"));
        // Starts and ends inside a tab.
        assert_eq!(d.copy(3..9), "\tb");
        assert_eq!(d.copy(0..4), "a\t");
        assert_eq!(d.copy(8..9), "b");
        assert_eq!(d.copy(2..5), "\t");
    }
}
