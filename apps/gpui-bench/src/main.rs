//! The Commander AI main screen drawn with GPUI, for comparing memory use with the Tauri build.
//! It lists folders, renames (F2) and has a command line for `cd`. Tabs, the drive button and the
//! function keys are drawn but do nothing. Layout, colours and texts follow apps/desktop/src.
#![windows_subsystem = "windows"]

mod edit;
mod icons;
mod input;
mod pane;
mod rename;
mod sort;
mod text;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use cmdr_core::{Engine, Entry, home_dir, list_dir};
use gpui::{
    App, Bounds, Context, Div, Entity, FocusHandle, Font, FontFallbacks, FontWeight, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Rgba, ScrollStrategy, SharedString, Svg,
    TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, fill, font, point,
    prelude::*, px, rgb, size, svg, uniform_list,
};
use gpui_platform::application;
use jiff::tz::TimeZone;

use input::TextInput;
use pane::Pane;
use rename::RenameDialog;
use text::{basename, format_date, format_size, group, resolve_path, split_ext};

const TITLE: &str = "Commander AI (GPUI)";

/// The dark theme of app.css.
mod theme {
    pub const BG: u32 = 0x121518;
    pub const PANEL: u32 = 0x1a1e22;
    pub const RAISED: u32 = 0x22272c;
    pub const LINE: u32 = 0x333a41;
    pub const FIELD_LINE: u32 = 0x76818d;
    pub const TEXT: u32 = 0xd8dde3;
    pub const DIM: u32 = 0x98a3ae;
    pub const ACCENT: u32 = 0x7ab0e0;
    pub const ACCENT_TEXT: u32 = 0x10202f;
    pub const CURSOR: u32 = 0x26384a;
    pub const SELECTED: u32 = 0x33291f;
    pub const SELECTED_TEXT: u32 = 0xefa970;
    pub const BAD: u32 = 0xf19088;
    pub const SCROLL_TRACK: u32 = 0x2c2c2c;
    pub const SCROLL_THUMB: u32 = 0x9f9f9f;
}
use theme::*;

const ROW: Pixels = px(23.);
const EXT_W: Pixels = px(62.);
const SIZE_W: Pixels = px(76.);
const DATE_W: Pixels = px(122.);
const SCROLLBAR_W: Pixels = px(15.);

struct Commander {
    panes: [Pane; 2],
    active: usize,
    focus: FocusHandle,
    tz: TimeZone,
    /// Side whose scrollbar thumb is held, and where on the thumb.
    drag: Option<(usize, Pixels)>,
    /// None when the journal could not be opened.
    engine: Option<Arc<Engine>>,
    rename: Option<RenameDialog>,
    command: Entity<TextInput>,
}

impl Commander {
    fn new(start: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut panes = [Pane::new(&start), Pane::new(&start)];
        let engine = match Engine::open(&data_dir()) {
            Ok(engine) => Some(Arc::new(engine)),
            Err(e) => {
                panes[0].error = Some(format!("journal: {e}").into());
                None
            }
        };
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            panes,
            active: 0,
            focus,
            tz: TimeZone::system(),
            drag: None,
            engine,
            rename: None,
            command: cx.new(|cx| TextInput::new("명령줄", "cd 경로", window, cx)),
        };
        this.load(0, start.clone(), None, cx);
        this.load(1, start, None, cx);
        this
    }

    fn load(&mut self, side: usize, path: String, focus_name: Option<String>, cx: &mut Context<Self>) {
        let seq = self.panes[side].begin_load();
        cx.notify();
        let listing = cx.background_executor().spawn(async move {
            list_dir(&path).map(|mut listing| {
                sort::sort_entries(&mut listing.entries);
                listing
            })
        });
        cx.spawn(async move |this, cx| {
            let result = listing.await.map_err(|e| e.to_string());
            this.update(cx, |this, cx| {
                if this.panes[side].finish_load(seq, result, focus_name) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        let pane = &self.panes[self.active];
        match pane.current() {
            None => self.up(cx),
            Some(e) if e.is_dir => {
                let path = e.path.clone();
                self.load(self.active, path, None, cx);
            }
            Some(_) => {}
        }
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        let Some(listing) = &self.panes[self.active].listing else { return };
        let Some(parent) = listing.parent.clone() else { return };
        let from = basename(&listing.path).to_string();
        self.load(self.active, parent, Some(from), cx);
    }

    /// Clears the marks and puts the cursor on the new name. The other pane may show the same folder.
    fn reload_after_rename(&mut self, side: usize, name: String, cx: &mut Context<Self>) {
        self.panes[side].clear_selection();
        let path = self.panes[side].path.to_string();
        if self.panes[1 - side].path == self.panes[side].path {
            self.load(1 - side, path.clone(), None, cx);
        }
        self.load(side, path, Some(name), cx);
    }

    fn command_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "enter" if !e.is_held => {
                let typed = self.command.read(cx).text().trim().to_string();
                if typed.is_empty() {
                    return;
                }
                let target = match typed.split_at_checked(2) {
                    Some((cd, rest)) if cd.eq_ignore_ascii_case("cd") && rest.trim_start() != rest => rest,
                    Some((cd, "")) if cd.eq_ignore_ascii_case("cd") => "~",
                    _ => &typed,
                };
                let path = resolve_path(&self.panes[self.active].path, target, &home_dir());
                self.load(self.active, path, None, cx);
            }
            "escape" => {}
            _ => return,
        }
        cx.stop_propagation();
        self.command.update(cx, |input, cx| input.set_text("", 0..0, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        // Keys typed into a field or a dialog bubble through here too.
        if !self.focus.is_focused(window) || m.alt || m.platform {
            return;
        }
        if m.shift {
            if !m.control && e.keystroke.key == "f6" && !e.is_held {
                self.start_rename(window, cx);
            }
            return;
        }
        let pane = &mut self.panes[self.active];
        let cursor = pane.cursor as isize;
        match (m.control, e.keystroke.key.as_str()) {
            (true, "r") if !e.is_held => {
                let path = pane.path.to_string();
                self.load(self.active, path, None, cx);
            }
            (true, "e") if !e.is_held => self.command.read(cx).focus.clone().focus(window, cx),
            (true, _) => return,
            (_, "f2") if !e.is_held => self.start_rename(window, cx),
            (_, "up") => pane.move_to(cursor - 1),
            (_, "down") => pane.move_to(cursor + 1),
            (_, "pageup") => pane.move_to(cursor - page_rows(pane)),
            (_, "pagedown") => pane.move_to(cursor + page_rows(pane)),
            (_, "home") => pane.move_to(0),
            (_, "end") => pane.move_to(isize::MAX),
            (_, "space") => pane.toggle(pane.cursor),
            (_, "insert") => {
                pane.toggle(pane.cursor);
                pane.move_to(cursor + 1);
            }
            (_, "tab") if !e.is_held => self.active = 1 - self.active,
            (_, "enter") if !e.is_held => self.open(cx),
            (_, "backspace") if !e.is_held => self.up(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn row_down(&mut self, side: usize, ix: usize, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.active = side;
        let pane = &mut self.panes[side];
        if e.modifiers.control && e.click_count == 1 {
            pane.toggle(ix);
        }
        pane.move_to(ix as isize);
        if e.click_count == 2 {
            self.open(cx);
        }
        cx.notify();
    }

    fn scrollbar_down(&mut self, side: usize, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(thumb) = Thumb::of(&self.panes[side]) else { return };
        let y = e.position.y - thumb.track.origin.y;
        let on_thumb = y >= thumb.top && y <= thumb.top + thumb.height;
        let grab = if on_thumb { y - thumb.top } else { thumb.height / 2. };
        self.drag = Some((side, grab));
        self.drag_to(e.position.y, cx);
    }

    fn drag_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some((side, grab)) = self.drag else { return };
        let pane = &self.panes[side];
        let Some(thumb) = Thumb::of(pane) else { return };
        let part = (y - thumb.track.origin.y - grab) / (thumb.track.size.height - thumb.height);
        let handle = pane.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), -(handle.max_offset().y * part.clamp(0., 1.))));
        cx.notify();
    }

    // ---- drawing ----

    fn render_pane(&self, side: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.panes[side];
        let active = self.active == side;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(if active { ACCENT } else { LINE }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.active = side;
                    cx.notify();
                }),
            )
            .child(render_tabs(pane, active))
            .child(render_path(pane, active))
            .when_some(pane.error.clone(), |el, error| {
                el.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .text_color(rgb(BAD))
                        .child(icon("conflict", 14., BAD))
                        .child(div().font_weight(FontWeight::BOLD).flex_none().child("폴더를 열지 못했습니다"))
                        .child(div().flex_1().min_w_0().child(error)),
                )
            })
            .child(render_head())
            .child(self.render_list(side, cx))
            .child(render_status(pane))
    }

    fn render_list(&self, side: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.panes[side];
        let empty = pane.listing.as_ref().is_some_and(|l| l.entries.is_empty());
        let scroll = pane.scroll.clone();
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    ("list", side),
                    pane.count(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range.map(|ix| this.render_row(side, ix, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&pane.scroll)
                .flex_1()
                .min_w_0()
                .h_full(),
            )
            .child(
                div()
                    .w(SCROLLBAR_W)
                    .h_full()
                    .flex_none()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e, _, cx| this.scrollbar_down(side, e, cx)),
                    )
                    // Painted after the list, so it sees this frame's scroll position.
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let Some(thumb) = Thumb::of_handle(&scroll) else { return };
                                window.paint_quad(fill(bounds, rgb(SCROLL_TRACK)));
                                let at = Bounds::new(
                                    point(bounds.origin.x + px(4.), bounds.origin.y + thumb.top),
                                    size(px(7.), thumb.height),
                                );
                                window.paint_quad(fill(at, rgb(SCROLL_THUMB)).corner_radii(px(3.5)));
                            },
                        )
                        .size_full(),
                    ),
            )
            .when(empty, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(36.))
                        .left(px(24.))
                        .text_color(rgb(DIM))
                        .child("빈 폴더입니다"),
                )
            })
    }

    fn render_row(&self, side: usize, ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.panes[side];
        let active = self.active == side;
        let entry = pane.row_at(ix);
        let selected = entry.is_some_and(|e| pane.is_selected(e));
        let cursor = ix == pane.cursor;
        div()
            .id(ix)
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(ROW)
            .when(cursor && active && !selected, |el| el.bg(rgb(CURSOR)))
            .when(selected, |el| el.bg(rgb(SELECTED)).text_color(rgb(SELECTED_TEXT)))
            .map(|el| match entry {
                Some(e) => self.render_entry(el, e, selected),
                None => el.child(
                    name_cell()
                        .child(div().w(px(13.)).flex_none())
                        .child(icon("up", 14., TEXT))
                        .child(".."),
                ),
            })
            // An overlay, because a border on the row itself would shift its content.
            .when(cursor, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(px(if active { 1.5 } else { 1. }))
                        .border_color(rgb(if active { ACCENT } else { LINE })),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e, _, cx| this.row_down(side, ix, e, cx)),
            )
    }

    fn render_command_line(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focused = self.command.read(cx).focus.is_focused(window);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .pl(px(8.))
            .pr(px(4.))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { LINE }))
            .bg(rgb(PANEL))
            .on_key_down(cx.listener(Self::command_key))
            .child(
                div()
                    .max_w(gpui::relative(0.4))
                    .truncate()
                    .text_color(rgb(DIM))
                    .child(format!("{}>", self.panes[self.active].path)),
            )
            .child(self.command.clone())
    }

    fn render_entry<E: ParentElement>(&self, row: E, e: &Entry, selected: bool) -> E {
        let (base, ext) = split_ext(&e.name, e.is_dir);
        let tint = |normal| if selected { SELECTED_TEXT } else { normal };
        let glyph = match (e.is_symlink, e.is_dir) {
            (true, _) => "link",
            (_, true) => "folder",
            _ => "file",
        };
        let size: SharedString = match (e.is_symlink, e.is_dir) {
            (true, _) => "링크".into(),
            (_, true) => "폴더".into(),
            _ => format_size(e.size).into(),
        };
        let dim = rgb(tint(DIM));
        row.child(
            name_cell()
                .when(e.hidden, |el| el.opacity(0.72))
                .child(
                    div()
                        .w(px(13.))
                        .flex_none()
                        .when(selected, |el| el.child(icon("check", 12., SELECTED_TEXT))),
                )
                .child(icon(glyph, 14., tint(if e.is_dir { ACCENT } else { DIM })))
                .child(div().min_w_0().truncate().child(base.to_string())),
        )
        .child(cell(EXT_W, dim).child(ext.to_string()))
        .child(cell(SIZE_W, dim).text_right().child(size))
        .child(cell(DATE_W, dim).text_right().child(format_date(e.modified_ms, &self.tz)))
    }
}

impl Render for Commander {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.drag.is_some() {
                    if e.dragging() {
                        this.drag_to(e.position.y, cx);
                    } else {
                        this.drag = None;
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(4.))
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font(ui_font())
            .text_size(px(13.))
            .line_height(px(18.2))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(4.))
                    .child(self.render_pane(0, cx))
                    .child(self.render_pane(1, cx)),
            )
            .child(self.render_command_line(window, cx))
            .child(render_keys())
            .children(self.rename.as_ref().map(|dialog| dialog.render(cx)))
    }
}

/// Same families as --font in app.css.
fn ui_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Malgun Gothic".into()])),
        ..font("Segoe UI")
    }
}

fn icon(name: &'static str, side: f32, color: u32) -> Svg {
    svg().path(name).size(px(side)).flex_none().text_color(rgb(color))
}

fn name_cell() -> Div {
    div().flex().flex_1().items_center().gap(px(5.)).min_w_0().pl(px(2.)).pr(px(6.))
}

fn cell(width: Pixels, color: Rgba) -> Div {
    div().w(width).flex_none().px(px(6.)).truncate().text_color(color)
}

fn icon_button(name: &'static str, side: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(3.))
        .hover(|s| s.bg(rgb(CURSOR)))
        .child(icon(name, side, DIM))
}

fn render_tabs(pane: &Pane, active: bool) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(26.))
        .bg(rgb(BG))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .h_full()
                .min_w_0()
                .max_w(px(190.))
                .px(px(10.))
                .border_r_1()
                .border_color(rgb(LINE))
                .bg(rgb(PANEL))
                .when(active, |el| {
                    el.font_weight(FontWeight::SEMIBOLD)
                        .child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(rgb(ACCENT)))
                })
                .child(div().min_w_0().truncate().child(basename(&pane.path).to_string())),
        )
        .child(icon_button("plus", 12.))
}

fn render_path(pane: &Pane, active: bool) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(28.))
        .px(px(2.))
        .border_b_1()
        .border_color(rgb(LINE))
        .when(active, |el| el.bg(rgb(CURSOR)))
        .child(icon_button("drive", 14.))
        .child(div().flex_1().min_w_0().px(px(6.)).truncate().child(pane.path.clone()))
}

fn render_head() -> impl IntoElement {
    let col = |label: &'static str| {
        div().flex().flex_none().items_center().h_full().px(px(6.)).child(label)
    };
    let side_col = |label, width| col(label).w(width).border_l_1().border_color(rgb(LINE));
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.))
        .pr(SCROLLBAR_W)
        .border_b_1()
        .border_color(rgb(LINE))
        .bg(rgb(RAISED))
        .text_color(rgb(DIM))
        .child(col("이름").flex_1().min_w_0().gap(px(4.)).child(icon("up", 10., DIM)))
        .child(side_col("확장자", EXT_W))
        .child(side_col("크기", SIZE_W))
        .child(side_col("수정한 날짜", DATE_W))
}

fn render_status(pane: &Pane) -> impl IntoElement + use<> {
    let (count, bytes) = pane.selection();
    let left = if count > 0 {
        div()
            .font_weight(FontWeight::BOLD)
            .child(format!("{}개 선택, {}", group(count), format_size(bytes)))
    } else {
        div().child(format!("폴더 {}개, 파일 {}개", group(pane.dirs), group(pane.files)))
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .h(px(24.))
        .px(px(8.))
        .border_t_1()
        .border_color(rgb(LINE))
        .bg(rgb(RAISED))
        .child(left.flex_none())
        .when(pane.loading, |el| el.child(div().text_color(rgb(DIM)).child("읽는 중")))
}

fn render_keys() -> impl IntoElement {
    let keys = [("F3", "보기"), ("F5", "복사"), ("F6", "이동"), ("F7", "새 폴더"), ("F8", "삭제")];
    div().flex().flex_none().gap(px(4.)).children(keys.map(|(key, label)| {
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(26.))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(3.))
            .bg(rgb(RAISED))
            .hover(|s| s.border_color(rgb(ACCENT)))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(ACCENT)).child(key))
            .child(label)
    }))
}

/// Scrollbar thumb, relative to its track.
struct Thumb {
    track: Bounds<Pixels>,
    top: Pixels,
    height: Pixels,
}

impl Thumb {
    fn of(pane: &Pane) -> Option<Self> {
        Self::of_handle(&pane.scroll)
    }

    /// None while everything fits.
    fn of_handle(scroll: &gpui::UniformListScrollHandle) -> Option<Self> {
        let state = scroll.0.borrow();
        let track = state.base_handle.bounds();
        let max = state.base_handle.max_offset().y;
        let view = track.size.height;
        if max <= px(0.) || view <= px(0.) {
            return None;
        }
        let height = (view * (view / (view + max))).max(px(20.)).min(view);
        let part = (-state.base_handle.offset().y / max).clamp(0., 1.);
        Some(Self { track, top: (view - height) * part, height })
    }
}

fn page_rows(pane: &Pane) -> isize {
    let height = pane.scroll.0.borrow().base_handle.bounds().size.height;
    ((height / ROW).floor() as isize - 1).max(1)
}

/// Separate from the Tauri app's "dev.commanderai.app", so its journal is never touched.
fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("dev.commanderai.gpui-bench")
}

fn main() {
    let start = std::env::args().nth(1).unwrap_or_else(home_dir);
    application().with_assets(icons::Icons).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Commander::new(start, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

/// Moves the list just far enough to show `ix`.
fn reveal(scroll: &gpui::UniformListScrollHandle, ix: usize) {
    scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
}
