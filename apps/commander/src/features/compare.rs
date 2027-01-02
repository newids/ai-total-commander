//! Comparing two folders and making them alike. The core compares in the background; what the person
//! chooses becomes a plan, which goes through the preview like any other.
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use cmdr_core::{Cancel, Compared, Comparison, Entry, ItemKind, Likeness, Pair, Side, compare};
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Role, Subscription, Task, Window, div, prelude::*, px,
};

use crate::app::{Commander, Continuation};
use crate::commands::Command;
use crate::features::viewer;
use crate::flow::Submit;
use crate::format::{format_date, format_size, group};
use crate::i18n::{core_error, pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::paths::{basename, fold, resolve_path};
use crate::plan::user_plan;
use crate::state::compare::{Action, Mode, choices, operations, propose, replaces_newer};
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::list::{ListState, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, checkbox, cut, field};

pub const COMMANDS: &[Command] =
    &[Command::new("compare.folders", ("폴더 비교와 동기화", "Compare and sync folders"), &["Shift+F2"], open)];

const ROW_H: Pixels = px(26.);
/// How often the progress is shown.
const TICK: Duration = Duration::from_millis(100);
const WIDTH: f32 = 1060.;
/// Narrower than this, the dates are left out.
const WIDE: Pixels = px(900.);

const SUBFOLDERS: usize = 0;
const CONTENTS: usize = 1;
/// Shows what is the same too.
const SAME: usize = 2;

const START: usize = 0;
const SWAP: usize = 1;
const PLAN: usize = 2;
const VIEW_LEFT: usize = 3;
const VIEW_RIGHT: usize = 4;
const CLOSE: usize = 5;

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let folders = app.folders_to_compare();
    let dialog = match app.compare.clone() {
        Some(dialog) => dialog,
        None => cx.new(|cx| CompareDialog::new(window, cx)),
    };
    app.compare = Some(dialog.clone());
    dialog.update(cx, |this, cx| this.start_from(folders, cx));
    app.show_modal(&dialog, window, cx);
}

impl Commander {
    /// Two folders selected in one list, or those of the two lists. Empty where there is none: the
    /// linked list shows what is in the first one.
    fn folders_to_compare(&self) -> [String; 2] {
        if self.tab().archive().is_none()
            && let [a, b] = &self.tab().targets()[..]
            && a.is_dir
            && b.is_dir
        {
            return [a.path.clone(), b.path.clone()];
        }
        let path = |side: usize| {
            let tab = self.panes[side].tab();
            let usable = self.panels.shown.lists[side] && !self.is_linked(side) && tab.archive().is_none();
            if usable { tab.path.clone() } else { String::new() }
        };
        [path(0), path(1)]
    }
}

#[derive(Default)]
struct Run {
    tally: Compared,
    cancel: Cancel,
}

/// Stops the comparison when it is dropped.
struct Running(Arc<Run>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.cancel.request();
    }
}

#[derive(Clone, PartialEq)]
enum State {
    New,
    Running,
    Done,
    Stopped,
    Failed(String),
}

pub struct CompareDialog {
    /// Left, right.
    inputs: [Entity<TextInput>; 2],
    options: [bool; 3],
    mode: Mode,
    /// What the results are for.
    compared: Comparison,
    state: State,
    run: Option<Running>,
    /// The comparison goes on only while this is kept.
    task: Task<()>,
    pairs: Vec<Pair>,
    /// One for each pair.
    actions: Vec<Action>,
    /// The pairs that are shown.
    rows: Vec<usize>,
    index: usize,
    list: ListState,
    results_focus: FocusHandle,
    option_focus: [FocusHandle; 3],
    mode_focus: [FocusHandle; 3],
    buttons: [FocusHandle; 6],
    _subscriptions: Vec<Subscription>,
}

impl CompareDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |label| cx.new(|cx| TextInput::new(label, "compare.hint", window, cx));
        let inputs = [input("compare.left"), input("compare.right")];
        let mut subscriptions: Vec<_> =
            inputs.iter().map(|input| cx.subscribe(input, |_, _, _: &InputChanged, cx| cx.notify())).collect();
        subscriptions.push(cx.subscribe_self(|this, _: &DismissEvent, _| this.stop()));
        Self {
            inputs,
            options: [true, false, false],
            mode: Mode::default(),
            compared: Comparison::default(),
            state: State::New,
            run: None,
            task: Task::ready(()),
            pairs: Vec::new(),
            actions: Vec::new(),
            rows: Vec::new(),
            index: 0,
            list: ListState::new(),
            results_focus: cx.focus_handle(),
            option_focus: std::array::from_fn(|_| cx.focus_handle()),
            mode_focus: std::array::from_fn(|_| cx.focus_handle()),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _subscriptions: subscriptions,
        }
    }

    /// Keeps the results if they are for the same folders.
    fn start_from(&mut self, folders: [String; 2], cx: &mut Context<Self>) {
        if self.state == State::Done && folders == [self.compared.left.as_str(), self.compared.right.as_str()] {
            return;
        }
        self.reset();
        for (input, folder) in self.inputs.iter().zip(&folders) {
            input.update(cx, |input, cx| input.set_text(folder, folder.len()..folder.len(), cx));
        }
    }

    fn reset(&mut self) {
        self.run = None;
        self.task = Task::ready(());
        self.state = State::New;
        self.compared = Comparison::default();
        self.pairs.clear();
        self.actions.clear();
        self.rows.clear();
        self.index = 0;
    }

    fn text(&self, at: usize, cx: &App) -> String {
        self.inputs[at].read(cx).text().trim().to_string()
    }

    fn typed(&self, cx: &App) -> Comparison {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let folder = |at| resolve_path(&app.tree_folder(), &self.text(at, cx), &app.home);
        Comparison {
            left: folder(0),
            right: folder(1),
            subfolders: self.options[SUBFOLDERS],
            contents: self.options[CONTENTS],
        }
    }

    fn can_start(&self, cx: &App) -> bool {
        !self.text(0, cx).is_empty() && !self.text(1, cx).is_empty()
    }

    fn run_is_on(&self) -> bool {
        self.state == State::Running
    }

    /// The folders and options are still those of the results.
    fn is_current(&self, cx: &App) -> bool {
        self.state == State::Done && self.typed(cx) == self.compared
    }

    fn stop(&mut self) {
        if self.run_is_on() {
            self.reset();
            self.state = State::Stopped;
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        self.reset();
        self.compared = self.typed(cx);
        self.state = State::Running;
        self.list = ListState::new();
        self.buttons[START].focus(window, cx);
        let run = Arc::new(Run::default());
        self.run = Some(Running(run.clone()));
        let what = self.compared.clone();
        let mut job = cx.background_spawn(async move {
            let mut pairs = compare(&what, &run.cancel, &run.tally);
            if let Ok(Some(pairs)) = &mut pairs {
                pairs.sort_by_cached_key(|pair| fold(&pair.path).replace(['/', '\\'], "\0"));
            }
            pairs
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            loop {
                let wait = cx.background_executor().timer(TICK);
                let end = match futures::future::select(&mut job, wait).await {
                    futures::future::Either::Left((end, _)) => Some(end),
                    futures::future::Either::Right(_) => None,
                };
                let over = end.is_some();
                let shown = this.update_in(cx, |this, window, cx| {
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

    fn finish(&mut self, result: Result<Option<Vec<Pair>>, String>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(Some(pairs)) => {
                self.pairs = pairs;
                self.state = State::Done;
                self.propose_all();
                self.update_rows();
                if !self.rows.is_empty() && self.buttons[START].is_focused(window) {
                    self.results_focus.focus(window, cx);
                }
            }
            Ok(None) => self.state = State::Stopped,
            Err(e) => self.state = State::Failed(e),
        }
    }

    fn propose_all(&mut self) {
        self.actions = self.pairs.iter().map(|pair| propose(self.mode, pair)).collect();
    }

    fn update_rows(&mut self) {
        let here = self.rows.get(self.index).copied();
        let shown = |pair: &Pair| self.options[SAME] || pair.state != Likeness::Same;
        self.rows = (0..self.pairs.len()).filter(|&at| shown(&self.pairs[at])).collect();
        let at = here.map_or(0, |here| self.rows.partition_point(|&at| at < here));
        self.index = at.min(self.rows.len().saturating_sub(1));
        self.list.reveal(self.index);
    }

    fn current(&self) -> Option<&Pair> {
        self.rows.get(self.index).map(|&at| &self.pairs[at])
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        self.index = index.clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.index);
        cx.notify();
    }

    /// Takes the next action that is possible for the row under the cursor.
    fn next_action(&mut self, cx: &mut Context<Self>) {
        let Some(&at) = self.rows.get(self.index) else { return };
        let all = choices(&self.pairs[at]);
        let now = all.iter().position(|action| *action == self.actions[at]).unwrap_or(0);
        self.actions[at] = all[(now + 1) % all.len()];
        cx.notify();
    }

    fn set_action(&mut self, wanted: &[Action], cx: &mut Context<Self>) {
        let Some(&at) = self.rows.get(self.index) else { return };
        if let Some(action) = choices(&self.pairs[at]).into_iter().find(|action| wanted.contains(action)) {
            self.actions[at] = action;
            cx.notify();
        }
    }

    fn swap(&mut self, cx: &mut Context<Self>) {
        let texts = [self.text(1, cx), self.text(0, cx)];
        self.reset();
        for (input, text) in self.inputs.iter().zip(&texts) {
            input.update(cx, |input, cx| input.set_text(text, text.len()..text.len(), cx));
        }
        cx.notify();
    }

    fn view(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.current().and_then(|pair| entry_of(pair, right)) else { return };
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| viewer::show(app, entry, window, cx)));
    }

    /// How many items go right, left and to the trash. What is replaced is not counted as trash.
    fn counts(&self) -> [usize; 3] {
        let n = |wanted: &[Action]| self.actions.iter().filter(|action| wanted.contains(action)).count();
        [n(&[Action::ToRight]), n(&[Action::ToLeft]), n(&[Action::TrashLeft, Action::TrashRight])]
    }

    fn can_plan(&self, cx: &App) -> bool {
        self.is_current(cx) && self.actions.iter().any(|action| *action != Action::Skip)
    }

    /// Hands the plan to the preview. Cancelling it comes back here; running it makes the results old.
    fn plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_plan(cx) {
            return;
        }
        let ops = operations(self.pairs.iter().zip(self.actions.iter().copied()));
        let command = pick("폴더 동기화", "Folder sync");
        let plan = user_plan(ops, format!("{command}: {} ↔ {}", self.compared.left, self.compared.right));
        let (this, app) = (cx.entity(), Commander::handle(cx));
        cx.emit(DismissEvent);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                app.compare = None;
                let back: Continuation = Box::new(move |app, window, cx| {
                    app.compare = Some(this.clone());
                    app.show_modal(&this, window, cx);
                });
                app.submit(plan, Submit { on_cancel: Some(back), ..Submit::preview() }, window, cx);
            });
        });
    }

    fn status(&self, cx: &App) -> String {
        let n = |state| group(self.pairs.iter().filter(|pair| pair.state == state).count() as u64);
        match &self.state {
            State::New => pick(
                "크기와 수정한 날짜로 비교합니다. 숨김 항목도 비교하고, 링크는 따라가지 않습니다.",
                "Compares by size and date. Hidden items are compared too; links are not followed.",
            )
            .into(),
            State::Running => {
                let tally = self.run.as_ref().map(|run| &run.0.tally);
                let items = group(tally.map_or(0, |t| t.items.load(Relaxed)));
                let bytes = tally.map_or(0, |t| t.bytes.load(Relaxed));
                let read = if bytes == 0 { String::new() } else { format!(", {}", format_size(bytes)) };
                pick(&format!("비교하는 중. 항목 {items}개 확인{read}"), &format!("Comparing. {items} items checked{read}"))
                    .into()
            }
            State::Stopped => pick("비교를 중지했습니다.", "Stopped.").into(),
            State::Failed(e) => e.clone(),
            State::Done if !self.is_current(cx) => pick(
                "폴더나 조건을 바꿨습니다. 다시 비교하면 결과에 반영됩니다.",
                "The folders or options have changed. Compare again to update the results.",
            )
            .into(),
            State::Done if self.pairs.iter().all(|pair| pair.state == Likeness::Same) => {
                pick("두 폴더가 같습니다.", "The folders are the same.").into()
            }
            State::Done => {
                use Likeness::{Clash, Different, LeftNewer, OnlyLeft, OnlyRight, RightNewer, Same, Unknown};
                let all = [OnlyLeft, OnlyRight, LeftNewer, RightNewer, Different, Clash, Unknown, Same];
                let some = all.into_iter().map(|state| (state, n(state))).filter(|(_, n)| n != "0");
                some.map(|(state, n)| format!("{} {n}", state_text(state))).collect::<Vec<_>>().join(", ")
            }
        }
    }

    /// What the plan would do.
    fn summary(&self) -> String {
        let [right, left, trash] = self.counts().map(|n| group(n as u64));
        let pair = pick("오른쪽으로 복사", "Copy to the right");
        let back = pick("왼쪽으로 복사", "copy to the left");
        format!("{pair} {right}, {back} {left}, {} {trash}", pick("휴지통으로 이동", "move to the trash"))
    }

    /// How many newer files would be replaced by older ones.
    fn warning(&self) -> Option<String> {
        let all = self.pairs.iter().zip(&self.actions);
        let n = group(all.filter(|(pair, action)| replaces_newer(pair, **action)).count() as u64);
        let text = || pick(&format!("최신 파일을 이전 파일로 바꾸는 항목 {n}"), &format!("newer files replaced by older ones {n}")).into();
        (n != "0").then(text)
    }

    fn option(&self, at: usize, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        checkbox(id, label, self.options[at], &self.option_focus[at], cx.listener(move |this, _: &Press, _, cx| {
            if at != SAME && this.run_is_on() {
                return;
            }
            this.options[at] = !this.options[at];
            if at == SAME {
                this.update_rows();
            }
            cx.notify();
        }))
    }

    fn render_modes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let modes = Mode::ALL.into_iter().enumerate().map(|(i, mode)| {
            let on = self.mode == mode;
            let choose = cx.listener(move |this, _: &Press, _, cx| {
                this.mode = mode;
                this.propose_all();
                cx.notify();
            });
            let kind = if on { Kind::Primary } else { Kind::Normal };
            button(["sync-both", "sync-update", "sync-mirror"][i], mode.label(), kind, false, &self.mode_focus[i], choose)
                .role(Role::RadioButton)
                .aria_selected(on)
        });
        let modes: Vec<_> = modes.collect();
        div()
            .id("sync-modes")
            .role(Role::RadioGroup)
            .aria_label(pick("동기화 방법", "How to sync"))
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(modes)
    }

    fn render_results(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.results_focus.is_focused(window);
        let wide = window.viewport_size().width >= WIDE;
        let this = cx.entity();
        let rows = virtual_list("pairs", self.rows.len(), &self.list, move |range: Range<usize>, _, cx| {
            range.map(|ix| draw_row(ix, this.read(cx), focused, wide, &this)).collect()
        });
        let empty = self.rows.is_empty();
        let head = columns(
            wide,
            div().child(pick("이름", "Name")),
            [
                div().text_right().child(pick("왼쪽 크기", "Left size")),
                div().child(pick("왼쪽 수정한 날짜", "Left modified")),
            ],
            div().child(pick("할 일", "Action")),
            [
                div().text_right().child(pick("오른쪽 크기", "Right size")),
                div().child(pick("오른쪽 수정한 날짜", "Right modified")),
            ],
            div().child(pick("비교 결과", "Result")),
        );
        let none = pick("다른 항목이 없습니다.", "There are no differences.");
        div()
            .id("compare-results")
            .role(Role::List)
            .aria_label(pick("비교한 항목", "Compared items"))
            .track_focus(&self.results_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(110.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .rounded(px(4.))
            .overflow_hidden()
            .child(head.flex_none().h(ROW_H).text_color(c.dim).bg(c.raised))
            .when(empty && self.state == State::Done, |el| el.child(div().p(px(10.)).text_color(c.dim).child(none)))
            .when(!empty, |el| el.child(rows))
            .into_any_element()
    }
}

/// For the viewer. None where there is no file.
fn entry_of(pair: &Pair, right: bool) -> Option<Entry> {
    let (path, side) = if right { (&pair.right, pair.on_right) } else { (&pair.left, pair.on_left) };
    let stat = side.filter(|side| side.kind == ItemKind::File)?.stat?;
    Some(Entry {
        name: basename(path).into(),
        path: path.clone(),
        is_dir: false,
        is_symlink: false,
        hidden: false,
        size: stat.size,
        modified_ms: stat.mtime_ns.map(|ns| ns / 1_000_000),
    })
}

fn state_text(state: Likeness) -> &'static str {
    match state {
        Likeness::Same => pick("같음", "Same"),
        Likeness::LeftNewer => pick("왼쪽이 최신", "Left is newer"),
        Likeness::RightNewer => pick("오른쪽이 최신", "Right is newer"),
        Likeness::Different => pick("내용이 다름", "Different"),
        Likeness::OnlyLeft => pick("왼쪽에만 있음", "Only left"),
        Likeness::OnlyRight => pick("오른쪽에만 있음", "Only right"),
        Likeness::Clash => pick("종류가 다름", "Different kinds"),
        Likeness::Unknown => pick("비교하지 못함", "Not compared"),
    }
}

/// The same widths for the head and the rows.
fn columns(wide: bool, name: Div, left: [Div; 2], action: Div, right: [Div; 2], state: Div) -> Div {
    let fixed = |el: Div, width: f32| el.flex_none().w(px(width)).truncate();
    let side = |[size, date]: [Div; 2]| {
        div().flex().flex_none().gap(px(10.)).child(fixed(size, 72.)).when(wide, |el| el.child(fixed(date, 122.)))
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .w_full()
        .px(px(8.))
        .child(name.flex_1().min_w_0())
        .child(side(left))
        .child(fixed(action, 104.))
        .child(side(right))
        .child(fixed(state, 104.))
}

fn draw_side(side: Option<Side>, newer: bool) -> [Div; 2] {
    let c = theme();
    let size = match side {
        None => String::new(),
        Some(Side { kind: ItemKind::Folder, .. }) => pick("폴더", "Folder").into(),
        Some(Side { kind: ItemKind::Link, .. }) => pick("링크", "Link").into(),
        Some(side) => side.stat.map(|stat| format_size(stat.size)).unwrap_or_default(),
    };
    let date = format_date(side.and_then(|side| side.stat?.mtime_ns).map(|ns| ns / 1_000_000));
    let date = div().child(date);
    let date = if newer { date.font_weight(FontWeight::SEMIBOLD) } else { date.text_color(c.dim) };
    [div().text_right().text_color(c.dim).child(size), date]
}

fn draw_row(ix: usize, dialog: &CompareDialog, focused: bool, wide: bool, this: &Entity<CompareDialog>) -> AnyElement {
    let c = theme();
    let at = dialog.rows[ix];
    let (pair, action) = (&dialog.pairs[at], dialog.actions[at]);
    let current = ix == dialog.index;
    let kind = pair.on_left.or(pair.on_right).map(|side| side.kind);
    let glyph = match kind {
        Some(ItemKind::Folder) => "folder",
        Some(ItemKind::Link) => "link",
        _ => "file",
    };
    let fixed = choices(pair).len() == 1;
    let tint = match action {
        Action::Skip => c.dim,
        Action::ToRight | Action::ToLeft => c.accent,
        Action::TrashLeft | Action::TrashRight => c.warn,
    };
    let select = {
        let this = this.clone();
        move |next: bool, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                this.move_to(ix as isize, cx);
                this.results_focus.focus(window, cx);
                if next {
                    this.next_action(cx);
                }
            });
            window.prevent_default();
            cx.stop_propagation();
        }
    };
    let press = select.clone();
    let name = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(icon(glyph, 14., if glyph == "file" { c.dim } else { c.accent }))
        .child(cut(pair.path.clone()).when(current && focused, |el| el.font_weight(FontWeight::SEMIBOLD)));
    // The whole cell is the button; the frame shows that it can be pressed.
    let act = div().when(!fixed, |el| {
        el.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(21.))
                .px(px(6.))
                .border_1()
                .border_color(c.line)
                .rounded(px(3.))
                .hover(|s| s.border_color(c.accent))
                .text_color(if action == Action::Skip { c.dim } else { c.text })
                .child(icon(action.icon(), 13., tint))
                .child(cut(action.label()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| press(true, window, cx)),
        )
    });
    let state = div().text_color(if matches!(pair.state, Likeness::Clash | Likeness::Unknown) { c.warn } else { c.dim });
    columns(
        wide,
        name,
        draw_side(pair.on_left, pair.state == Likeness::LeftNewer),
        act,
        draw_side(pair.on_right, pair.state == Likeness::RightNewer),
        state.child(state_text(pair.state)),
    )
    .id(("pair", ix))
    .role(Role::ListItem)
    .aria_label(format!("{}, {}, {}", pair.path, state_text(pair.state), action.label()))
    .h(ROW_H)
    .when(current, |el| el.bg(c.cursor))
    .on_mouse_down(MouseButton::Left, move |_, window, cx| select(false, window, cx))
    .into_any_element()
}

impl EventEmitter<DismissEvent> for CompareDialog {}

impl Modal for CompareDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.88), ..Frame::new(pick("폴더 비교와 동기화", "Compare and sync folders")).width(WIDTH) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let on = self.run_is_on();
        let mut stops: Vec<_> = self.inputs.iter().map(|input| input.read(cx).focus.clone()).collect();
        if !on {
            stops.push(self.buttons[SWAP].clone());
        }
        stops.extend(self.option_focus.iter().cloned());
        if on || self.can_start(cx) {
            stops.push(self.buttons[START].clone());
        }
        stops.extend(self.mode_focus.iter().cloned());
        if !self.rows.is_empty() {
            stops.push(self.results_focus.clone());
        }
        if self.can_plan(cx) {
            stops.push(self.buttons[PLAN].clone());
        }
        for (right, at) in [(false, VIEW_LEFT), (true, VIEW_RIGHT)] {
            if self.current().is_some_and(|pair| entry_of(pair, right).is_some()) {
                stops.push(self.buttons[at].clone());
            }
        }
        stops.push(self.buttons[CLOSE].clone());
        stops
    }

    /// The results, the button to get them, or the folder that is missing.
    fn initial_focus(&self, cx: &App) -> Option<FocusHandle> {
        if !self.rows.is_empty() {
            return Some(self.results_focus.clone());
        }
        let missing = (0..2).find(|&at| self.text(at, cx).is_empty());
        Some(missing.map_or_else(|| self.buttons[START].clone(), |at| self.inputs[at].read(cx).focus.clone()))
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let on = self.run_is_on();
        let side = |at: usize, label: &str| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(div().flex_none().text_color(c.dim).child(t(label)))
                .child(field(&self.inputs[at], window, cx).flex_1().min_w_0())
        };
        let (left, right) = (side(0, "compare.left"), side(1, "compare.right"));
        let swap = cx.listener(|this, _: &Press, _, cx| this.swap(cx));
        let swap = button("swap", pick("좌우 바꾸기", "Swap"), Kind::Normal, on, &self.buttons[SWAP], swap);
        let (label, disabled) =
            if on { (pick("중지", "Stop"), false) } else { (pick("비교", "Compare"), !self.can_start(cx)) };
        let kind = if on || self.is_current(cx) { Kind::Normal } else { Kind::Primary };
        let press = cx.listener(|this, _: &Press, window, cx| {
            if this.run_is_on() {
                this.stop();
                cx.notify();
            } else {
                this.start(window, cx);
            }
        });
        let bad = matches!(self.state, State::Failed(_));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(div().flex().items_center().gap(px(10.)).child(left).child(swap).child(right))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(self.option(SUBFOLDERS, "subfolders", pick("하위 폴더 포함", "Include subfolders"), cx))
                    .child(self.option(CONTENTS, "contents", pick("파일 내용까지 비교", "Compare the contents of files"), cx))
                    .child(self.option(SAME, "same", pick("같은 항목도 표시", "Show what is the same"), cx))
                    .child(div().flex_1())
                    .child(button("compare", label, kind, disabled, &self.buttons[START], press)),
            )
            .child(
                div()
                    .id("compare-status")
                    .role(Role::Status)
                    .text_color(if bad { c.bad } else { c.dim })
                    .child(self.status(cx)),
            )
            .child(self.render_modes(cx))
            .child(div().text_color(c.dim).child(self.mode.explain()))
            .child(self.render_results(window, cx))
            .when(!self.rows.is_empty(), |el| {
                let line = div().id("sync-summary").role(Role::Status).flex().flex_wrap().gap_x(px(12.));
                let warning = self.warning().map(|text| {
                    div().flex().items_center().gap(px(5.)).text_color(c.warn).child(icon("conflict", 14., c.warn)).child(text)
                });
                el.child(line.child(self.summary()).children(warning))
            })
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = |right| self.current().is_some_and(|pair| entry_of(pair, right).is_some());
        let (left, right) = (file(false), file(true));
        let plan = cx.listener(|this, _: &Press, window, cx| this.plan(window, cx));
        let view_left = cx.listener(|this, _: &Press, window, cx| this.view(false, window, cx));
        let view_right = cx.listener(|this, _: &Press, window, cx| this.view(true, window, cx));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let (b, ready) = (&self.buttons, self.can_plan(cx));
        let row = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .child(button("plan", pick("계획 보기", "Show the plan"), Kind::Primary, !ready, &b[PLAN], plan))
            .child(button("left", pick("왼쪽 보기 (F3)", "View left (F3)"), Kind::Normal, !left, &b[VIEW_LEFT], view_left))
            .child(button(
                "right",
                pick("오른쪽 보기 (Shift+F3)", "View right (Shift+F3)"),
                Kind::Normal,
                !right,
                &b[VIEW_RIGHT],
                view_right,
            ))
            .child(button("close", t("btn.close"), Kind::Normal, false, &b[CLOSE], close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if let "F3" | "Shift+F3" = chord.as_str() {
            if !e.is_held {
                self.view(chord != "F3", window, cx);
            }
            return true;
        }
        if self.inputs.iter().any(|input| input.read(cx).focus.is_focused(window)) {
            if chord == "Enter" {
                if !e.is_held && !self.run_is_on() {
                    self.start(window, cx);
                }
                return true;
            }
            return false;
        }
        if !self.results_focus.is_focused(window) {
            return false;
        }
        let here = self.index as isize;
        let page = self.list.page_rows_of(ROW_H) as isize;
        let to = match chord.as_str() {
            "Up" => here - 1,
            "Down" => here + 1,
            "PageUp" => here - page,
            "PageDown" => here + page,
            "Home" => 0,
            "End" => isize::MAX,
            other => {
                match other {
                    "Space" if !e.is_held => self.next_action(cx),
                    "Right" => self.set_action(&[Action::ToRight], cx),
                    "Left" => self.set_action(&[Action::ToLeft], cx),
                    "Delete" => self.set_action(&[Action::TrashLeft, Action::TrashRight], cx),
                    "Enter" if !e.is_held => self.plan(window, cx),
                    "Space" | "Enter" => {}
                    _ => return false,
                }
                return true;
            }
        };
        self.move_to(to, cx);
        true
    }
}
