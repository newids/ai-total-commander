//! Finding files by name and by what is in them. The core walks the folders in the background;
//! results appear while it does.
use std::ops::Range;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cmdr_core::{Cancel, Found, Line, Query, Tally, search};
use gpui::{
    AnyElement, App, ClickEvent, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, FontWeight,
    HighlightStyle, KeyDownEvent, MouseButton, Pixels, Role, StyledText, Subscription, Task, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::features::viewer;
use crate::format::group;
use crate::i18n::{core_error, pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::paths::{dirname, fold, resolve_path};
use crate::state::file_preview::is_zip;
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::list::{ListState, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, checkbox, cut, field};

pub const COMMANDS: &[Command] = &[Command::new("search.files", ("파일 찾기", "Find files"), &["Alt+F7"], open)];

const ROW_H: Pixels = px(25.);
/// With the line of text below the name.
const TALL_ROW_H: Pixels = px(44.);
/// How often new results are shown.
const TICK: Duration = Duration::from_millis(100);

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let folder = app.tree_folder();
    let dialog = match app.search.clone() {
        Some(dialog) => dialog,
        None => cx.new(|cx| SearchDialog::new(window, cx)),
    };
    app.search = Some(dialog.clone());
    dialog.update(cx, |this, cx| this.start_from(&folder, cx));
    app.show_modal(&dialog, window, cx);
}

/// What the search threads hand over.
#[derive(Default)]
struct Run {
    found: Mutex<Vec<Found>>,
    tally: Tally,
    cancel: Cancel,
}

/// Stops the search when it is dropped.
struct Running(Arc<Run>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.cancel.request();
    }
}

#[derive(Clone, PartialEq)]
enum State {
    /// Nothing has been searched yet.
    New,
    Running,
    Done,
    Stopped,
    Failed(String),
}

pub struct SearchDialog {
    /// Folder, name, text.
    inputs: [Entity<TextInput>; 3],
    /// Letter case, regular expression, hidden files.
    options: [bool; 3],
    /// What the results are for.
    query: Query,
    state: State,
    run: Option<Running>,
    /// The search goes on only while this is kept.
    task: Task<()>,
    results: Vec<Found>,
    index: usize,
    /// The person has moved the cursor, so the results stay where they are.
    moved: bool,
    list: ListState,
    results_focus: FocusHandle,
    option_focus: [FocusHandle; 3],
    /// Find or stop, go to, view, close.
    buttons: [FocusHandle; 4],
    _subscriptions: Vec<Subscription>,
}

impl SearchDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |label, hint| cx.new(|cx| TextInput::new(label, hint, window, cx));
        let inputs = [
            input("search.folder", ""),
            input("search.name", "search.nameHint"),
            input("search.text", "search.textHint"),
        ];
        let mut subscriptions: Vec<_> =
            inputs.iter().map(|input| cx.subscribe(input, |_, _, _: &InputChanged, cx| cx.notify())).collect();
        // Closing keeps the results, but not the work.
        subscriptions.push(cx.subscribe_self(|this, _: &DismissEvent, _| this.stop()));
        Self {
            inputs,
            options: [false; 3],
            query: Query::default(),
            state: State::New,
            run: None,
            task: Task::ready(()),
            results: Vec::new(),
            index: 0,
            moved: false,
            list: ListState::new(),
            results_focus: cx.focus_handle(),
            option_focus: std::array::from_fn(|_| cx.focus_handle()),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _subscriptions: subscriptions,
        }
    }

    /// Searches the folder of the list, unless that is one the results are from.
    fn start_from(&mut self, folder: &str, cx: &mut Context<Self>) {
        let searched = &self.query.folder;
        let within = std::iter::successors(Some(folder), |up| dirname(up)).any(|up| up == searched);
        if within && !self.results.is_empty() {
            return;
        }
        self.results.clear();
        self.state = State::New;
        self.query = Query::default();
        self.inputs[0].update(cx, |input, cx| input.set_text(folder, folder.len()..folder.len(), cx));
        for input in &self.inputs[1..] {
            input.update(cx, |input, cx| {
                let text = input.text().to_string();
                input.set_text(&text, 0..text.len(), cx);
            });
        }
    }

    fn text(&self, at: usize, cx: &App) -> String {
        self.inputs[at].read(cx).text().trim().to_string()
    }

    fn typed(&self, cx: &App) -> Query {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let [case, regex, hidden] = self.options;
        Query {
            folder: resolve_path(&app.tree_folder(), &self.text(0, cx), &app.home),
            name: self.text(1, cx),
            // Blanks count, unless there is nothing else.
            text: if self.text(2, cx).is_empty() { String::new() } else { self.inputs[2].read(cx).text().to_string() },
            case,
            regex,
            hidden,
        }
    }

    fn can_start(&self, cx: &App) -> bool {
        !self.text(1, cx).is_empty() || !self.text(2, cx).is_empty()
    }

    /// At once; what has not been shown yet is lost.
    fn stop(&mut self) {
        if self.run_is_on() {
            self.halt();
            self.state = State::Stopped;
            self.task = Task::ready(());
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        self.stop();
        self.query = self.typed(cx);
        self.state = State::Running;
        self.results.clear();
        (self.index, self.moved) = (0, false);
        self.list = ListState::new();
        self.results_focus.focus(window, cx);
        let run = Arc::new(Run::default());
        self.run = Some(Running(run.clone()));
        let (query, work) = (self.query.clone(), run.clone());
        let mut job = cx.background_spawn(async move {
            let found = |hit| work.found.lock().unwrap_or_else(PoisonError::into_inner).push(hit);
            search(&query, &work.cancel, &work.tally, &found)
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            loop {
                let wait = cx.background_executor().timer(TICK);
                let end = futures::future::select(&mut job, wait).await;
                let end = match end {
                    futures::future::Either::Left((end, _)) => Some(end),
                    futures::future::Either::Right(_) => None,
                };
                let over = end.is_some();
                let shown = this.update_in(cx, |this, window, cx| {
                    let found = std::mem::take(&mut *run.found.lock().unwrap_or_else(PoisonError::into_inner));
                    this.results.extend(found);
                    if let Some(end) = end {
                        this.finish(end.map_err(|e| core_error(&e)), window, cx);
                    }
                    cx.notify();
                });
                if over || shown.is_err() {
                    return;
                }
            }
        });
        cx.notify();
    }

    fn finish(&mut self, result: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        self.state = match result {
            _ if self.halted() => State::Stopped,
            Ok(()) => State::Done,
            Err(e) => State::Failed(e),
        };
        if !self.moved {
            sort(&mut self.results);
        }
        if self.results.is_empty() && self.results_focus.is_focused(window) {
            let at = if self.text(1, cx).is_empty() { 2 } else { 1 };
            self.inputs[at].read(cx).focus.clone().focus(window, cx);
        }
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        self.index = index.clamp(0, self.results.len().saturating_sub(1) as isize) as usize;
        self.moved = true;
        self.list.reveal(self.index);
        cx.notify();
    }

    /// Shows the result in the file list.
    fn go(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.index) else { return };
        let path = hit.entry.path.clone();
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        cx.defer(move |cx| app.update(cx, |app, cx| app.go_to_file(&path, cx)));
    }

    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.index).filter(|hit| !hit.entry.is_dir) else { return };
        let entry = hit.entry.clone();
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| viewer::show(app, entry, window, cx)));
    }

    /// What has been done so far, and what was left out.
    fn status(&self) -> (String, Option<String>) {
        let tally = self.run.as_ref().map(|run| &run.0.tally);
        let n = |count: fn(&Tally) -> u64| tally.map_or(0, count);
        let (folders, files) = (group(n(|t| t.folders.load(Relaxed))), group(n(|t| t.files.load(Relaxed))));
        let found = group(self.results.len() as u64);
        let state = match &self.state {
            State::New => {
                let text = "하위 폴더까지 찾습니다. 압축 파일 안은 찾지 않고, 클라우드에만 있는 파일은 내용을 읽지 않습니다.";
                let en = "Searches subfolders too, but not inside archives. Files that are only in the cloud are not read.";
                return (pick(text, en).to_string(), None);
            }
            State::Failed(e) => return (e.clone(), None),
            State::Running => pick("찾는 중", "Searching"),
            State::Done => pick("찾기 완료", "Finished"),
            State::Stopped => {
                let text = pick("찾기를 중지했습니다", "Stopped");
                return (pick(&format!("{text}. 결과 {found}개"), &format!("{text}. {found} found")).to_string(), None);
            }
        };
        let text = pick(
            &format!("{state}. 결과 {found}개 (폴더 {folders}개, 파일 {files}개 확인)"),
            &format!("{state}. {found} found ({folders} folders, {files} files checked)"),
        )
        .to_string();
        let mut notes = Vec::new();
        if tally.is_some_and(|t| t.limited.load(Relaxed)) {
            notes.push(pick("결과가 많아 여기까지만 표시합니다", "There are more results than can be shown").to_string());
        }
        let (unreadable, cloud) = (n(|t| t.unreadable.load(Relaxed)), n(|t| t.cloud.load(Relaxed)));
        if unreadable > 0 {
            let n = group(unreadable);
            notes.push(pick(&format!("읽지 못한 항목 {n}개"), &format!("{n} could not be read")).to_string());
        }
        if cloud > 0 {
            let n = group(cloud);
            notes.push(pick(&format!("클라우드에만 있어 읽지 않은 파일 {n}개"), &format!("{n} only in the cloud, not read")).to_string());
        }
        (text, (!notes.is_empty()).then(|| notes.join(", ")))
    }

    fn option(&self, at: usize, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        checkbox(id, label, self.options[at], &self.option_focus[at], cx.listener(move |this, _: &Press, _, cx| {
            this.options[at] = !this.options[at];
            cx.notify();
        }))
    }

    fn render_results(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.results_focus.is_focused(window);
        let this = cx.entity();
        let rows = virtual_list("found", self.results.len(), &self.list, move |range: Range<usize>, _, cx| {
            range.map(|ix| draw_row(ix, this.read(cx), focused, &this)).collect()
        });
        let empty = self.results.is_empty();
        let none = pick("찾은 항목이 없습니다.", "Nothing was found.");
        div()
            .id("results")
            .role(Role::List)
            .aria_label(pick("찾은 항목", "Results"))
            .track_focus(&self.results_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(90.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .rounded(px(4.))
            .overflow_hidden()
            .when(empty && self.state == State::Done, |el| el.child(div().p(px(10.)).text_color(c.dim).child(none)))
            .when(!empty, |el| el.child(rows))
            .into_any_element()
    }
}

/// By folder, then by name.
fn sort(results: &mut [Found]) {
    results.sort_by_cached_key(|hit| (fold(dirname(&hit.entry.path).unwrap_or_default()), fold(&hit.entry.name)));
}

fn draw_row(ix: usize, dialog: &SearchDialog, focused: bool, this: &Entity<SearchDialog>) -> AnyElement {
    let c = theme();
    let hit = &dialog.results[ix];
    let e = &hit.entry;
    let current = ix == dialog.index;
    let glyph = match e {
        e if e.is_symlink => "link",
        e if e.is_dir => "folder",
        e if is_zip(e) => "archive",
        _ => "file",
    };
    let root = &dialog.query.folder;
    let folder = dirname(&e.path).unwrap_or_default();
    // The part that differs; the searched folder is shown above.
    let folder = match folder.strip_prefix(root.as_str()) {
        Some(rest) => rest.trim_start_matches(['/', '\\']),
        None => folder,
    };
    let (press, click) = (this.clone(), this.clone());
    div()
        .id(("found", ix))
        .role(Role::ListItem)
        .aria_label(e.path.clone())
        .flex()
        .flex_col()
        .justify_center()
        .w_full()
        .h(if dialog.query.text.is_empty() { ROW_H } else { TALL_ROW_H })
        .px(px(8.))
        .when(current, |el| el.bg(c.cursor))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            press.update(cx, |this, cx| {
                this.move_to(ix as isize, cx);
                this.results_focus.focus(window, cx);
            });
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |e: &ClickEvent, _, cx| {
            if e.click_count() == 2 {
                click.update(cx, |this, cx| this.go(cx));
            }
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .child(icon(glyph, 14., if glyph == "file" { c.dim } else { c.accent }))
                .child(
                    cut(e.name.clone())
                        .flex_none()
                        .max_w(gpui::relative(0.6))
                        .when(current && focused, |el| el.font_weight(FontWeight::SEMIBOLD)),
                )
                .child(cut(folder.to_string()).flex_1().text_right().text_color(c.dim)),
        )
        .children(hit.line.as_ref().map(draw_line))
        .into_any_element()
}

/// The line with what was found in bold.
fn draw_line(line: &Line) -> Div {
    let c = theme();
    let style = HighlightStyle {
        color: Some(c.text.into()),
        font_weight: Some(FontWeight::BOLD),
        background_color: Some(c.text_selection.into()),
        ..Default::default()
    };
    let marked = (!line.at.is_empty()).then(|| (line.at.clone(), style));
    div()
        .flex()
        .gap(px(6.))
        .pl(px(20.))
        .min_w_0()
        .text_color(c.dim)
        .child(div().flex_none().child(format!("{}:", group(line.number))))
        .child(div().min_w_0().truncate().child(StyledText::new(line.text.clone()).with_highlights(marked)))
}

impl EventEmitter<DismissEvent> for SearchDialog {}

impl Modal for SearchDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.85), ..Frame::new(pick("파일 찾기", "Find files")).width(860.) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let input = |at: usize| self.inputs[at].read(cx).focus.clone();
        let mut stops = vec![input(1), input(2), input(0)];
        stops.extend(self.option_focus.iter().cloned());
        if self.run_is_on() || self.can_start(cx) {
            stops.push(self.buttons[0].clone());
        }
        if self.run_is_on() || !self.results.is_empty() {
            stops.push(self.results_focus.clone());
        }
        if let Some(hit) = self.results.get(self.index) {
            stops.push(self.buttons[1].clone());
            if !hit.entry.is_dir {
                stops.push(self.buttons[2].clone());
            }
        }
        stops.push(self.buttons[3].clone());
        stops
    }

    /// The results of the last time, or the name.
    fn initial_focus(&self, cx: &App) -> Option<FocusHandle> {
        if self.results.is_empty() { self.stops(cx).into_iter().next() } else { Some(self.results_focus.clone()) }
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let row = |at: usize, label: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_none().w(px(76.)).text_color(c.dim).child(t(label)))
                .child(field(&self.inputs[at], window, cx).flex_1().min_w_0())
        };
        let fields = [row(1, "search.name"), row(2, "search.text"), row(0, "search.folder")];
        let on = self.run_is_on();
        let (label, disabled) =
            if on { (pick("중지", "Stop"), false) } else { (pick("찾기", "Find"), !self.can_start(cx)) };
        let press = cx.listener(move |this, _: &Press, window, cx| {
            if this.run_is_on() {
                this.halt();
                cx.notify();
            } else {
                this.start(window, cx);
            }
        });
        let (status, notes) = self.status();
        let bad = matches!(self.state, State::Failed(_));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .children(fields)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(self.option(0, "case", pick("대소문자 구분", "Match case"), cx))
                    .child(self.option(1, "regex", pick("내용을 정규식으로 찾기", "Text is a regular expression"), cx))
                    .child(self.option(2, "hidden", pick("숨김 항목 포함", "Include hidden items"), cx))
                    .child(div().flex_1())
                    .child(button("find", label, if on { Kind::Normal } else { Kind::Primary }, disabled, &self.buttons[0], press)),
            )
            .child(
                div()
                    .id("search-status")
                    .role(Role::Status)
                    .flex()
                    .flex_wrap()
                    .gap_x(px(12.))
                    .text_color(if bad { c.bad } else { c.dim })
                    .child(div().min_w_0().child(status))
                    .children(notes.map(|notes| div().text_color(c.warn).child(notes))),
            )
            .child(self.render_results(window, cx))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hit = self.results.get(self.index);
        let (any, file) = (hit.is_some(), hit.is_some_and(|hit| !hit.entry.is_dir));
        let go = cx.listener(|this, _: &Press, _, cx| this.go(cx));
        let view = cx.listener(|this, _: &Press, window, cx| this.view(window, cx));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("go", pick("목록에서 보기", "Show in list"), Kind::Normal, !any, &self.buttons[1], go))
            .child(button("view", pick("내용 보기 (F3)", "View (F3)"), Kind::Normal, !file, &self.buttons[2], view))
            .child(button("close", t("btn.close"), Kind::Normal, false, &self.buttons[3], close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_field = self.inputs.iter().any(|input| input.read(cx).focus.is_focused(window));
        let in_results = self.results_focus.is_focused(window);
        let chord = chord_of(e);
        if chord == "F3" {
            if !e.is_held {
                self.view(window, cx);
            }
            return true;
        }
        if in_field {
            return match chord.as_str() {
                "Enter" => {
                    if !e.is_held {
                        self.start(window, cx);
                    }
                    true
                }
                "Down" if !self.results.is_empty() => {
                    self.results_focus.focus(window, cx);
                    cx.notify();
                    true
                }
                _ => false,
            };
        }
        if !in_results {
            return false;
        }
        let here = self.index as isize;
        let page = self.list.page_rows_of(if self.query.text.is_empty() { ROW_H } else { TALL_ROW_H }) as isize;
        let to = match chord.as_str() {
            "Up" => here - 1,
            "Down" => here + 1,
            "PageUp" => here - page,
            "PageDown" => here + page,
            "Home" => 0,
            "End" => isize::MAX,
            "Enter" => {
                if !e.is_held {
                    self.go(cx);
                }
                return true;
            }
            _ => return false,
        };
        self.move_to(to, cx);
        true
    }
}

impl SearchDialog {
    fn run_is_on(&self) -> bool {
        self.state == State::Running
    }

    fn halted(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.0.cancel.requested())
    }

    /// Lets the search end by itself, so that what it has found is still shown.
    fn halt(&mut self) {
        if let Some(run) = &self.run {
            run.0.cancel.request();
        }
    }
}

#[cfg(test)]
mod tests {
    use cmdr_core::Entry;

    use super::*;
    use crate::paths::basename;

    #[test]
    fn results_are_sorted_by_folder_and_name() {
        let found = |path: &str| Found {
            entry: Entry {
                name: basename(path).into(),
                path: path.into(),
                is_dir: false,
                is_symlink: false,
                hidden: false,
                size: 0,
                modified_ms: None,
            },
            line: None,
        };
        let mut all = ["/d/z/a", "/d/B", "/d/c/x", "/d/a"].map(found);
        sort(&mut all);
        assert_eq!(all.map(|hit| hit.entry.path), ["/d/a", "/d/B", "/d/c/x", "/d/z/a"]);
    }
}
