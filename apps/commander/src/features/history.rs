//! Operation history and undo (HistoryDialog.svelte).
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use cmdr_core::{BatchSummary, Origin};
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, EventEmitter, FocusHandle, FontWeight, KeyDownEvent, Pixels,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::format::{format_date, group};
use crate::i18n::{t, tf};
use crate::theme::theme;
use crate::ui::list::{ListState, SCROLLBAR_W, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};
use crate::views::ui_font;

pub const COMMANDS: &[Command] = &[Command::new("view.history", ("작업 기록", "History"), &["Ctrl+H"], open)];

const LIMIT: usize = 200;
/// High enough for two lines of the command. All rows are equally high, as the list needs it.
const ROW_H: Pixels = px(38.);
const HEAD_H: Pixels = px(26.);
/// Window height that the table cannot have: margins, title, padding and footer of the dialog.
const AROUND: Pixels = px(186.);

type History = Result<Vec<BatchSummary>, String>;

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let history = app.history(LIMIT, cx);
    let commander = cx.entity();
    let (finished, claimed) = (app.queue.finished, app.queue.claimed());
    app.open_modal(window, cx, |_, cx| {
        let after_work = cx.observe(&commander, |this: &mut HistoryDialog, app, cx| {
            let now = app.read(cx);
            let (finished, claimed) = (now.queue.finished, now.queue.claimed());
            this.claim(claimed);
            if std::mem::replace(&mut this.finished, finished) != finished {
                let history = app.update(cx, |app, cx| app.history(LIMIT, cx));
                this.load(history, cx);
            }
            cx.notify();
        });
        let mut this = HistoryDialog {
            rows: None,
            problem: None,
            list: ListState::new(),
            visible: Rc::default(),
            close: cx.focus_handle(),
            finished,
            claimed,
            loading: Task::ready(()),
            _after_work: after_work,
        };
        this.load(history, cx);
        this
    });
}

struct Row {
    batch: BatchSummary,
    /// Of the undo button.
    focus: FocusHandle,
    /// It runs right now, or its undoing waits in the queue.
    claimed: bool,
}

impl Row {
    fn can_undo(&self) -> bool {
        self.batch.undoable && !self.batch.undone && !self.claimed
    }
}

struct HistoryDialog {
    /// None until the history has been read.
    rows: Option<Vec<Row>>,
    problem: Option<String>,
    list: ListState,
    /// First row on screen and the one after the last, as of the last frame.
    visible: Rc<Cell<(usize, usize)>>,
    close: FocusHandle,
    /// [`Queue::finished`](super::queue::Queue) as of the last look.
    finished: u64,
    /// Batches that still run or are about to be undone.
    claimed: HashSet<String>,
    loading: Task<()>,
    _after_work: Subscription,
}

impl HistoryDialog {
    fn load(&mut self, history: Task<History>, cx: &mut Context<Self>) {
        self.loading = cx.spawn(async move |this, cx| {
            let history = history.await;
            this.update(cx, |this, cx| {
                this.show(history, cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn show(&mut self, history: History, cx: &mut Context<Self>) {
        let batches = match history {
            Ok(batches) => batches,
            Err(e) => {
                self.problem = Some(e);
                return;
            }
        };
        self.problem = None;
        // A batch keeps its handle, so that the focus stays on its button.
        let old = self.rows.take().unwrap_or_default();
        let mut old: HashMap<_, _> = old.into_iter().map(|row| (row.batch.batch_id, row.focus)).collect();
        let row = |batch: BatchSummary| {
            let focus = old.remove(&batch.batch_id).unwrap_or_else(|| cx.focus_handle());
            Row { batch, focus, claimed: false }
        };
        self.rows = Some(batches.into_iter().map(row).collect());
        self.claim(self.claimed.clone());
    }

    fn claim(&mut self, claimed: HashSet<String>) {
        for row in self.rows.iter_mut().flatten() {
            row.claimed = claimed.contains(&row.batch.batch_id);
        }
        self.claimed = claimed;
    }

    fn rows(&self) -> &[Row] {
        self.rows.as_deref().unwrap_or_default()
    }

    fn table(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = theme();
        let count = self.rows().len();
        let room = (window.viewport_size().height - AROUND - HEAD_H).max(ROW_H * 2.);
        let this = cx.entity();
        let visible = self.visible.clone();
        let rows = virtual_list("batches", count, &self.list, move |range: Range<usize>, _, cx| {
            // The list also asks for its first row alone, to measure it, but before the visible ones.
            visible.set((range.start, range.end));
            let rows = &this.read(cx).rows()[range.clone()];
            range.zip(rows).map(|(ix, row)| draw_row(ix, row)).collect()
        });
        let head = columns([
            div().child(t("history.time")),
            div().child(t("history.origin")),
            div().child(t("history.command")),
            div().child(t("history.counts")),
            div().child(t("history.state")),
        ]);
        div()
            .flex()
            .flex_col()
            .flex_none()
            // The rows that are scrolled out of sight are not drawn, and a button that has just been
            // disabled takes no focus. If the focus were nowhere, keys would not reach the dialog.
            // For the buttons on screen, being drawn later, the list below wins.
            .child(div().absolute().size_0().children(self.rows().iter().map(|row| div().track_focus(&row.focus))))
            .child(
                head.flex_none()
                    .h(HEAD_H)
                    .mr(SCROLLBAR_W)
                    .border_b_1()
                    .border_color(c.line)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.dim),
            )
            .child(div().flex().flex_none().h((ROW_H * count as f32).min(room)).child(rows))
    }
}

/// The cells of the header or of a row.
fn columns([time, origin, command, counts, state]: [Div; 5]) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(time.flex_none().w(px(114.)))
        .child(origin.flex_none().w(px(86.)))
        .child(command.flex_1().min_w_0())
        .child(counts.flex_none().w(px(84.)))
        .child(state.flex().flex_none().items_center().justify_end().gap(px(8.)).w(px(122.)))
}

fn draw_row(ix: usize, row: &Row) -> AnyElement {
    let c = theme();
    let batch = &row.batch;
    let command: SharedString = batch.command.clone().unwrap_or_else(|| "-".into()).into();
    let hint = command.clone();
    let state = if batch.undone || batch.undoable {
        let undo = {
            let batch = batch.clone();
            move |_: &Press, window: &mut Window, cx: &mut App| {
                Commander::handle(cx).update(cx, |app, cx| {
                    if !app.busy {
                        app.undo(batch.clone(), window, cx);
                    }
                });
            }
        };
        div()
            .when(batch.undone, |el| el.child(div().text_color(c.dim).child(t("history.undone"))))
            .child(button("undo", t("undo.ok"), Kind::Normal, !row.can_undo(), &row.focus, undo).h(px(24.)).px(px(10.)))
    } else {
        div().text_color(c.dim).child(t("history.fixed"))
    };
    columns([
        div().child(format_date(Some(batch.timestamp_ms))),
        div().child(t(origin_key(batch.origin))),
        div().child(
            div()
                .id("command")
                .line_height(px(16.))
                .line_clamp(2)
                .text_ellipsis()
                .child(command)
                .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into()),
        ),
        div()
            .line_height(px(16.))
            .child(format!("{} / {}", group(batch.done_count as u64), group(batch.op_count as u64)))
            .when(batch.failed_count > 0, |el| {
                let failed = tf("history.failed", &[("n", batch.failed_count.into())]);
                el.child(div().text_color(c.bad).child(failed))
            }),
        state,
    ])
    .id(("batch", ix))
    .w_full()
    .h(ROW_H)
    .border_b_1()
    .border_color(c.line)
    .into_any_element()
}

fn origin_key(origin: Origin) -> &'static str {
    match origin {
        Origin::User => "origin.user",
        Origin::Ai => "origin.ai",
        Origin::Mcp => "origin.mcp",
    }
}

/// The whole command, for when its row is too small.
struct Hint(SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        // Tooltips are drawn outside the main view, so they do not get its text style.
        div()
            .font(ui_font())
            .text_size(px(13.))
            .line_height(px(18.2))
            .max_w(px(560.))
            .px(px(8.))
            .py(px(4.))
            .bg(c.raised)
            .text_color(c.text)
            .border_1()
            .border_color(c.field_line)
            .rounded(px(4.))
            .child(self.0.clone())
    }
}

/// Which of `count` undo buttons Up or Down goes to. `at` is None while none of them has the focus.
fn next_button(at: Option<usize>, down: bool, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match at {
        None => 0,
        Some(at) if down => (at + 1).min(last),
        Some(at) => at.saturating_sub(1),
    })
}

/// The row to bring into sight for a key that scrolls.
fn scroll_target(key: &str, (first, end): (usize, usize), count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    // The rows at the edges may be cut off.
    let page = end.saturating_sub(first + 2).max(1);
    let row = match key {
        "up" => first.saturating_sub(1),
        "down" => end,
        "pageup" => first.saturating_sub(page),
        "pagedown" => end + page - 1,
        "home" => 0,
        "end" => last,
        _ => return None,
    };
    Some(row.min(last))
}

impl EventEmitter<DismissEvent> for HistoryDialog {}

impl Modal for HistoryDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(t("history.title")).width(820.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        let undo = self.rows().iter().filter(|row| row.can_undo()).map(|row| row.focus.clone());
        undo.chain([self.close.clone()]).collect()
    }

    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.close.clone())
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .min_h(px(160.))
            .children(self.problem.clone().map(|problem| div().text_color(c.bad).child(problem)))
            .map(|el| match &self.rows {
                None => el,
                Some(rows) if rows.is_empty() => el.child(div().text_color(c.dim).child(t("history.empty"))),
                Some(_) => el.child(self.table(window, cx)),
            })
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        Some(button("close", t("btn.close"), Kind::Normal, false, &self.close, close).into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.modifiers.modified() {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let buttons: Vec<_> = self.rows().iter().enumerate().filter(|(_, row)| row.can_undo()).collect();
        let at = buttons.iter().position(|(_, row)| row.focus.is_focused(window));
        let row = match key {
            "up" | "down" if !buttons.is_empty() => next_button(at, key == "down", buttons.len()).map(|to| {
                let (ix, row) = buttons[to];
                row.focus.focus(window, cx);
                ix
            }),
            // Only gets here when the button is out of sight: show what would be undone first.
            "enter" | "space" => at.map(|at| buttons[at].0),
            _ => scroll_target(key, self.visible.get(), self.rows().len()),
        };
        if let Some(row) = row {
            self.list.reveal(row);
        }
        row.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_through_the_buttons_and_stop_at_the_ends() {
        assert_eq!(next_button(None, true, 0), None);
        assert_eq!((next_button(None, true, 3), next_button(None, false, 3)), (Some(0), Some(0)));
        assert_eq!((next_button(Some(0), true, 3), next_button(Some(2), true, 3)), (Some(1), Some(2)));
        assert_eq!((next_button(Some(2), false, 3), next_button(Some(0), false, 3)), (Some(1), Some(0)));
    }

    #[test]
    fn scrolling_moves_the_edge_rows() {
        let seen = (20, 30);
        assert_eq!(scroll_target("down", seen, 100), Some(30));
        assert_eq!(scroll_target("up", seen, 100), Some(19));
        assert_eq!(scroll_target("pagedown", seen, 100), Some(37));
        assert_eq!(scroll_target("pageup", seen, 100), Some(12));
        assert_eq!((scroll_target("home", seen, 100), scroll_target("end", seen, 100)), (Some(0), Some(99)));
        assert_eq!((scroll_target("pagedown", seen, 31), scroll_target("pageup", (0, 5), 5)), (Some(30), Some(0)));
        assert_eq!((scroll_target("a", seen, 100), scroll_target("down", (0, 0), 0)), (None, None));
    }
}
