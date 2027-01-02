//! File viewer: text, bytes or picture. Files are read where the person looks, so their size does
//! not matter.
mod hex;
mod text;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use cmdr_core::{Entry, FileBytes};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Role, ScrollEvent, Task,
    Window, canvas, div, img, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::format::{format_size, group};
use crate::i18n::{core_error, pick, t};
use crate::keymap::chord_of;
use crate::state::file_preview::{Picture, picture};
use crate::theme::theme;
use crate::ui::input::TextInput;
use crate::ui::list::SCROLLBAR_W;
use crate::ui::modal::{Frame, Modal};
use crate::ui::scrollbar::scrollbar;
use crate::ui::widgets::{Kind, Press, button, field, tip};
use crate::views::mono_font;
use hex::{COPY_MAX, Hex, as_text, parse_place};
use text::Text;

pub const COMMANDS: &[Command] = &[
    Command::new("file.view", ("보기", "View"), &["F3"], |app, window, cx| open(app, None, window, cx)),
    Command::new("file.viewHex", ("HEX로 보기", "View as HEX"), &["Shift+F3"], |app, window, cx| {
        open(app, Some(Mode::Hex), window, cx);
    }),
];

const FONT: Pixels = px(12.5);
const LINE: Pixels = px(19.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Hex,
    Image,
}

const MODES: [Mode; 3] = [Mode::Text, Mode::Hex, Mode::Image];

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Text => pick("텍스트", "Text"),
            Mode::Hex => "HEX",
            Mode::Image => pick("이미지", "Image"),
        }
    }
}

/// `mode`: instead of the one that suits the file.
fn open(app: &mut Commander, mode: Option<Mode>, window: &mut Window, cx: &mut Context<Commander>) {
    let Some(entry) = app.tab().current().filter(|e| !e.is_dir).cloned() else {
        return app.say(t("msg.noFile"), false, cx);
    };
    view(app, entry, mode, window, cx);
}

pub fn show(app: &mut Commander, entry: Entry, window: &mut Window, cx: &mut Context<Commander>) {
    view(app, entry, None, window, cx);
}

fn view(app: &mut Commander, entry: Entry, mode: Option<Mode>, window: &mut Window, cx: &mut Context<Commander>) {
    app.remember_file(&entry.path);
    app.open_modal(window, cx, |window, cx| ViewerDialog::new(entry, mode, window, cx));
}

pub struct ViewerDialog {
    entry: Entry,
    /// None while it is being opened, and when that failed.
    file: Option<Arc<FileBytes>>,
    problem: Option<String>,
    mode: Mode,
    /// Made when they are first shown.
    text: Option<Text>,
    hex: Option<Hex>,
    picture: Option<Picture>,
    /// Said in the footer until the next key.
    note: Option<String>,
    /// Where to go to.
    place: Entity<TextInput>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Follows the pointer while the button is down.
    drag: Option<Task<()>>,
    pointer: Point<Pixels>,
    view: FocusHandle,
    close: FocusHandle,
}

impl ViewerDialog {
    fn new(entry: Entry, mode: Option<Mode>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let of = entry.clone();
        let read = cx.background_spawn(async move {
            // Refuses files that are only in the cloud, before anything reads them.
            let file = FileBytes::open(&of.path).map_err(|e| core_error(&e))?;
            Ok::<_, String>((Arc::new(file), picture(&of)))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((file, picture)) => {
                        let suits = match &picture {
                            Some(_) => Mode::Image,
                            None if file.is_text() => Mode::Text,
                            None => Mode::Hex,
                        };
                        (this.file, this.picture) = (Some(file), picture);
                        this.switch(mode.unwrap_or(suits), cx);
                    }
                    Err(e) => this.problem = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            entry,
            file: None,
            problem: None,
            mode: mode.unwrap_or(Mode::Text),
            text: None,
            hex: None,
            picture: None,
            note: None,
            place: cx.new(|cx| TextInput::new("view.place", "view.placeHint", window, cx)),
            bounds: Rc::default(),
            drag: None,
            pointer: Point::default(),
            view: cx.focus_handle(),
            close: cx.focus_handle(),
        }
    }

    fn can(&self, mode: Mode) -> bool {
        match mode {
            Mode::Text => self.file.as_ref().is_some_and(|file| file.is_text()),
            Mode::Hex => self.file.is_some(),
            Mode::Image => self.picture.is_some(),
        }
    }

    /// Stays at the same place in the file.
    fn switch(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone().filter(|_| self.can(mode)) else { return };
        self.drag = None;
        match mode {
            Mode::Text => {
                let place = self.hex.as_ref().filter(|_| self.mode == Mode::Hex).map(|hex| hex.top);
                let new = self.text.is_none();
                let text = self.text.get_or_insert_with(|| Text::new(file, cx));
                if let Some(at) = place.filter(|at| !new || *at > 0) {
                    text.go(at, cx);
                }
            }
            Mode::Hex => {
                let place = self.text.as_ref().filter(|_| self.mode == Mode::Text).map(Text::offset);
                let hex = self.hex.get_or_insert_with(|| Hex::new(file));
                if let Some(at) = place {
                    hex.go(at);
                }
            }
            Mode::Image => {}
        }
        self.mode = mode;
        cx.notify();
    }

    fn next_mode(&mut self, cx: &mut Context<Self>) {
        let at = MODES.iter().position(|mode| *mode == self.mode).unwrap_or(0);
        let next = (1..MODES.len()).map(|by| MODES[(at + by) % MODES.len()]).find(|mode| self.can(*mode));
        if let Some(next) = next {
            self.switch(next, cx);
        }
    }

    fn go_to_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let Some(at) = parse_place(self.place.read(cx).text(), file.readable()) else {
            self.note = Some(pick("1200, 0x4B0, 50% 처럼 입력하세요.", "Enter a place like 1200, 0x4B0 or 50%.").into());
            return;
        };
        match (self.mode, &mut self.text, &mut self.hex) {
            (Mode::Text, Some(text), _) => text.go(at, cx),
            (Mode::Hex, _, Some(hex)) => {
                hex.go(at);
                hex.selection = (at < file.readable()).then_some((at, at));
            }
            _ => return,
        }
        self.view.focus(window, cx);
    }

    // ---- the pointer ----

    /// From the top left of the view.
    fn local(&self, at: Point<Pixels>) -> Point<Pixels> {
        at - self.bounds.get().origin
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(e.position);
        match self.mode {
            Mode::Text => {
                let Some(text) = &mut self.text else { return };
                text.press(at, e.position.x, e);
            }
            Mode::Hex => {
                let Some(hex) = &mut self.hex else { return };
                let Some(at) = hex.byte_at(at, advance(window)) else { return };
                hex.press(at, e);
            }
            Mode::Image => return,
        }
        self.view.focus(window, cx);
        self.pointer = e.position;
        // Also without a move: held below the text, the pointer keeps scrolling it.
        self.drag = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                if this.update_in(cx, |this, window, cx| this.follow(window, cx)).is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(self.pointer);
        match (self.mode, &mut self.text, &mut self.hex) {
            (Mode::Text, Some(text), _) => text.follow(at, self.pointer.x),
            (Mode::Hex, _, Some(hex)) => {
                if at.y < px(0.) {
                    hex.move_rows(-1);
                } else if at.y > self.bounds.get().size.height {
                    hex.move_rows(1);
                }
                let at = Point::new(at.x, at.y.min(self.bounds.get().size.height - px(1.)));
                if let (Some(at), Some(selection)) = (hex.byte_at(at, advance(window)), &mut hex.selection) {
                    selection.1 = at;
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Notes where the content is, and listens to the mouse everywhere while selecting.
    fn tracker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (shown, this, dragging) = (self.bounds.clone(), cx.entity(), self.drag.is_some());
        let resized = this.clone();
        canvas(
            move |bounds, _, cx| {
                if shown.replace(bounds).size != bounds.size {
                    cx.defer(move |cx| resized.update(cx, |_, cx| cx.notify()));
                }
            },
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let moved = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() {
                        moved.update(cx, |this, cx| {
                            this.pointer = e.position;
                            if e.dragging() {
                                this.follow(window, cx);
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

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let by = e.delta.pixel_delta(LINE).y;
        match (self.mode, &mut self.text, &mut self.hex) {
            (Mode::Text, Some(text), _) => text.wheel(by),
            (Mode::Hex, _, Some(hex)) => hex.wheel(by),
            _ => return,
        }
        cx.notify();
    }

    // ---- copying ----

    fn copy(&mut self, cx: &mut Context<Self>) {
        match (self.mode, &self.text, &self.hex, &self.file) {
            (Mode::Text, Some(text), ..) => {
                if let Some(copy) = text.copy() {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy));
                }
            }
            (Mode::Hex, _, Some(hex), Some(file)) => {
                let Some(range) = hex.selected() else { return };
                if range.end - range.start > COPY_MAX {
                    self.note = Some(pick("1 MB까지만 복사할 수 있습니다.", "Up to 1 MB can be copied.").into());
                    return;
                }
                let file = file.clone();
                let read = cx.background_spawn(async move { file.read(range.start, (range.end - range.start) as usize) });
                cx.spawn(async move |this, cx| {
                    let result = read.await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok(bytes) => cx.write_to_clipboard(ClipboardItem::new_string(as_text(&bytes))),
                            Err(e) => this.note = Some(core_error(&e)),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            _ => {}
        }
    }

    // ---- drawing ----

    /// Text, HEX and picture on the left, the place to go to on the right.
    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let modes = MODES.iter().filter(|mode| **mode != Mode::Image || self.picture.is_some()).map(|&mode| {
            let (on, can) = (mode == self.mode, self.can(mode));
            div()
                .id(mode.name())
                .role(Role::Tab)
                .aria_selected(on)
                .flex()
                .flex_none()
                .items_center()
                .h(px(26.))
                .px(px(12.))
                .border_1()
                .border_color(if on { c.accent } else { c.field_line })
                .rounded(px(4.))
                .bg(if on { c.cursor } else { c.raised })
                .when(!can, |el| el.opacity(0.5))
                .when(can && !on, |el| el.hover(|s| s.border_color(c.accent)))
                .child(mode.name())
                .tooltip(tip(pick("F4로 전환", "F4 switches")))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.switch(mode, cx);
                    this.view.focus(window, cx);
                }))
        });
        let modes: Vec<_> = modes.collect();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mb(px(8.))
            .child(div().flex().gap(px(6.)).children(modes))
            .when(self.mode != Mode::Image, |el| {
                let label = div().flex_none().text_color(c.dim).child(t("view.place"));
                let input = field(&self.place, window, cx).w(px(150.));
                el.child(div().flex().items_center().gap(px(8.)).child(label).child(input))
            })
    }

    fn info(&self) -> String {
        let mut parts = vec![format_size(self.entry.size)];
        let Some(file) = &self.file else { return parts.remove(0) };
        parts[0] = format_size(file.size());
        if file.readable() < file.size() {
            let size = format_size(file.readable());
            parts.push(pick(&format!("압축 파일 안이라 앞부분 {size}만 표시"), &format!("only the first {size}, as it is in an archive")).into());
        }
        match (self.mode, &self.text, &self.hex) {
            (Mode::Text, Some(text), _) => {
                let (at, shown) = text.scroll();
                if shown < 1. {
                    parts.push(format!("{:.0}%", at * 100.));
                }
            }
            (Mode::Hex, _, Some(hex)) => {
                if let Some(range) = hex.selected().filter(|range| range.end - range.start > 1) {
                    let n = group(range.end - range.start);
                    parts.push(pick(&format!("{n}바이트 선택"), &format!("{n} bytes selected")).into());
                } else if let Some((at, byte)) = hex.current() {
                    parts.push(format!("{} (0x{at:X})", group(at)));
                    parts.extend(byte.map(|byte| format!("{}: {byte}", pick("값", "value"))));
                }
            }
            _ => {}
        }
        parts.join(", ")
    }
}

/// Width of a character. All are equally wide.
fn advance(window: &Window) -> Pixels {
    let fonts = window.text_system();
    fonts.layout_width(fonts.resolve_font(&mono_font()), FONT, '0').max(px(1.))
}

impl EventEmitter<DismissEvent> for ViewerDialog {}

impl Modal for ViewerDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.85), ..Frame::new(self.entry.name.clone()).width(860.) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let place = (self.mode != Mode::Image).then(|| self.place.read(cx).focus.clone());
        [Some(self.view.clone()), place, Some(self.close.clone())].into_iter().flatten().collect()
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = self.bounds.get().size;
        let width = room.width - SCROLLBAR_W;
        match (self.mode, &mut self.text, &mut self.hex) {
            (Mode::Text, Some(text), _) => text.prepare(width, room.height, cx),
            (Mode::Hex, _, Some(hex)) => hex.prepare(width, room.height, advance(window), cx),
            _ => {}
        }
        let ring = self.view.is_focused(window) && window.last_input_was_keyboard();
        let c = theme();
        let note = |text: String| div().text_color(c.dim).child(text).into_any_element();
        let alert = |e: &String| div().id("error").role(Role::Alert).text_color(c.bad).child(e.clone()).into_any_element();
        let empty = self.file.as_ref().is_some_and(|file| file.size() == 0);
        let mut scroll = None;
        let mut below = None;
        let content = match (self.mode, &self.text, &self.hex) {
            _ if self.problem.is_some() => alert(self.problem.as_ref().unwrap_or(&String::new())),
            _ if empty => note(pick("빈 파일입니다.", "The file is empty.").into()),
            (Mode::Text, Some(text), _) if !text.is_loading() => {
                scroll = Some((text.scroll(), text.grab.clone()));
                below = text.problem.as_ref().map(alert);
                text.render().into_any_element()
            }
            (Mode::Hex, _, Some(hex)) => {
                scroll = Some((hex.scroll(), hex.grab.clone()));
                below = hex.problem.as_ref().map(alert);
                hex.render().into_any_element()
            }
            (Mode::Image, ..) if let Some(picture) = &self.picture => {
                let image = match picture {
                    Picture::File(path) => img(path.clone()),
                    Picture::Held(image) => img(image.clone()),
                };
                let broken = move || {
                    let text = pick("표시할 수 없는 이미지입니다.", "This picture cannot be shown.");
                    div().text_color(c.dim).child(text).into_any_element()
                };
                image.size_full().object_fit(ObjectFit::ScaleDown).with_fallback(broken).into_any_element()
            }
            _ => note(t("view.loading")),
        };
        let this = cx.entity();
        let bar = scroll.map(|((at, shown), grab)| {
            scrollbar(at, shown, &grab, move |part, _, cx| {
                this.update(cx, |this, cx| {
                    match (this.mode, &mut this.text, &mut this.hex) {
                        (Mode::Text, Some(text), _) => text.scroll_to(part, cx),
                        (Mode::Hex, _, Some(hex)) => hex.scroll_to(part),
                        _ => {}
                    }
                    cx.notify();
                });
            })
        });
        let pointer = self.mode != Mode::Image;
        let area = div()
            .id("view")
            .role(Role::Document)
            .aria_label(self.entry.name.clone())
            .track_focus(&self.view)
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.tracker(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .when(pointer, |el| {
                        el.font(mono_font())
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    })
                    .child(content),
            )
            .children(bar)
            .on_scroll(cx.listener(Self::wheel))
            // Around the text and not over it, like an outline.
            .when(ring, |el| {
                let ring = div().absolute().inset(px(-5.)).rounded(px(3.)).border_2();
                el.child(ring.border_color(c.accent))
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.toolbar(window, cx))
            .child(area)
            .children(below)
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme();
        let info = match &self.note {
            Some(note) => div().text_color(c.warn).child(note.clone()),
            None => div().text_color(c.dim).child(self.info()),
        };
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(info.min_w_0())
            .child(button("close", t("btn.close"), Kind::Normal, false, &self.close, close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        self.note = None;
        if matches!(chord.as_str(), "F3" | "Shift+F3") {
            // Not for the repeats of the press that opened the viewer.
            if !e.is_held {
                cx.emit(DismissEvent);
            }
            return true;
        }
        if chord == "F4" {
            if !e.is_held {
                self.next_mode(cx);
            }
            return true;
        }
        if chord == "Ctrl+G" && self.mode != Mode::Image {
            self.place.read(cx).focus.clone().focus(window, cx);
            return true;
        }
        if self.place.read(cx).focus.is_focused(window) {
            if chord == "Enter" && !e.is_held {
                self.go_to_place(window, cx);
            }
            return chord == "Enter";
        }
        if chord == "Ctrl+C" {
            self.copy(cx);
            return true;
        }
        match (self.mode, &mut self.text, &mut self.hex) {
            (Mode::Text, Some(text), _) => match chord.as_str() {
                "Up" => text.move_rows(-1.),
                "Down" => text.move_rows(1.),
                "PageUp" | "Shift+Space" => text.move_rows(-text.page()),
                "PageDown" | "Space" => text.move_rows(text.page()),
                "Home" | "Ctrl+Home" => text.go_to_start(cx),
                "End" | "Ctrl+End" => text.go_to_end(cx),
                "Ctrl+A" => {
                    if !text.select_all() {
                        let note = pick(
                            "큰 파일이라 지금까지 읽은 부분만 선택했습니다.",
                            "The file is large. Only what has been read so far is selected.",
                        );
                        self.note = Some(note.into());
                    }
                }
                _ => return false,
            },
            (Mode::Hex, _, Some(hex)) => match chord.as_str() {
                "Up" => hex.move_rows(-1),
                "Down" => hex.move_rows(1),
                "PageUp" | "Shift+Space" => hex.move_rows(-hex.page()),
                "PageDown" | "Space" => hex.move_rows(hex.page()),
                "Home" | "Ctrl+Home" => hex.go(0),
                "End" | "Ctrl+End" => hex.go(u64::MAX),
                "Ctrl+A" => {
                    let size = self.file.as_ref().map_or(0, |file| file.readable());
                    hex.selection = size.checked_sub(1).map(|last| (0, last));
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}
