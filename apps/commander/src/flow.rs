//! From a plan to its result: check, preview or confirm, run with progress, report, reload. The only
//! way the app changes files.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cmdr_core::{
    BatchResult, BatchSummary, Cancel, CoreError, Engine, Entry, OpKind, OpResult, OpStatus, Plan, PlanReport, Progress,
};
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::{AppContext, Context, Task, Window};

use crate::app::{Commander, Continuation, Side, journal_error};
use crate::dialogs::ask::AskDialog;
use crate::dialogs::confirm::ConfirmDialog;
use crate::dialogs::progress::{Current, ProgressDialog};
use crate::dialogs::prompt::PromptDialog;
use crate::dialogs::recover::RecoverDialog;
use crate::dialogs::result::ResultDialog;
use crate::format::format_date;
use crate::i18n::{issue_text, pick, t, tf};
use crate::matching::globs;
use crate::paths::{dirname, join, nfc};
use crate::plan::{demo_ai_plan, describe, is_blocked, op, op_name, transfer, user_plan};
use crate::state::preview::PlanPreview;

/// From this many items on, copy and move show the preview instead of the compact confirmation.
const PREVIEW_FROM: usize = 10;

/// How [`Commander::submit`] asks for approval.
#[derive(Default)]
pub struct Submit {
    /// Show the plan in a pane instead of a dialog.
    pub preview: bool,
    /// The pane for the preview. The one that is not active by default.
    pub side: Option<Side>,
    /// Runs when the preview is cancelled.
    pub on_cancel: Option<Continuation>,
    /// What whoever made the plan says about it.
    pub note: Option<String>,
}

impl Submit {
    pub fn preview() -> Self {
        Self { preview: true, ..Self::default() }
    }
}

type Report<'a> = &'a mut dyn FnMut(Progress);

impl Commander {
    /// Checks a plan in the background.
    pub fn validate(&self, plan: &Plan, cx: &mut Context<Self>) -> Task<Result<PlanReport, String>> {
        let Some(engine) = self.engine() else {
            return Task::ready(Err(t("issue.journal_unavailable")));
        };
        let plan = plan.clone();
        cx.background_spawn(async move { Ok(engine.validate(&plan)) })
    }

    /// Checks a new plan in the background, and notes in it what its files look like now.
    fn prepare(&self, mut plan: Plan, cx: &mut Context<Self>) -> Task<Result<(Plan, PlanReport), String>> {
        let Some(engine) = self.engine() else {
            return Task::ready(Err(t("issue.journal_unavailable")));
        };
        cx.background_spawn(async move {
            let report = engine.prepare(&mut plan);
            Ok((plan, report))
        })
    }

    /// The standard flow: checks, asks for approval, runs, reports and reloads the panes.
    pub fn submit(&mut self, plan: Plan, how: Submit, window: &mut Window, cx: &mut Context<Self>) {
        if plan.operations.is_empty() {
            return self.say(t("msg.nothing"), false, cx);
        }
        // So that a second key press does not submit twice.
        self.busy = true;
        let prepared = self.prepare(plan, cx);
        cx.spawn_in(window, async move |this, cx| {
            let prepared = prepared.await;
            let approved = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let (plan, report) = match prepared {
                    Ok(prepared) => prepared,
                    Err(e) => {
                        this.say(e, true, cx);
                        return None;
                    }
                };
                if how.preview {
                    let side = how.side.unwrap_or(this.other());
                    this.active = 1 - side;
                    let mut preview = PlanPreview::new(plan, report, side, how.on_cancel);
                    preview.note = how.note;
                    this.preview = Some(preview);
                    this.focus_main(window, cx);
                    cx.notify();
                    return None;
                }
                Some((this.confirm(&plan, report, false, window, cx), plan))
            });
            if let Ok(Some((approved, plan))) = approved
                && approved.await.is_ok()
            {
                this.update_in(cx, |this, window, cx| this.execute(plan, None, window, cx)).ok();
            }
        })
        .detach();
    }

    /// For a name the person has typed: Enter was the approval, so only problems interrupt. Returns
    /// the problem. `focus_name` gets the cursor afterwards.
    pub fn submit_typed(
        &mut self,
        plan: Plan,
        focus_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        let prepared = self.prepare(plan, cx);
        cx.spawn_in(window, async move |this, cx| {
            let (plan, report) = match prepared.await {
                Ok(prepared) => prepared,
                Err(e) => return Some(e),
            };
            if let Some(issue) = report.violations.first().or(report.conflicts.first()) {
                return Some(issue_text(issue));
            }
            if report.risk == cmdr_core::Risk::High {
                let approved =
                    this.update_in(cx, |this, window, cx| this.confirm(&plan, report, false, window, cx)).ok()?;
                approved.await.ok()?;
            }
            this.update_in(cx, |this, window, cx| this.execute(plan, Some(focus_name), window, cx)).ok();
            None
        })
    }

    /// The receiver fails when the person cancels.
    fn confirm(
        &mut self,
        plan: &Plan,
        report: PlanReport,
        second_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<()> {
        let (reply, answer) = oneshot::channel();
        self.open_modal(window, cx, |_, cx| ConfirmDialog::new(plan, report, second_only, reply, cx));
        answer
    }

    /// A question with OK and Cancel. The receiver fails when the person cancels.
    pub fn ask(
        &mut self,
        title: String,
        body: String,
        ok: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<()> {
        let (reply, answer) = oneshot::channel();
        self.open_modal(window, cx, |_, cx| AskDialog::new(title, body, ok, reply, cx));
        answer
    }

    // ---- preview ----

    pub fn cancel_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.take() else { return };
        self.focus_main(window, cx);
        cx.notify();
        if let Some(then) = preview.on_cancel {
            then(self, window, cx);
        }
    }

    /// Runs what is left of the previewed plan. Anything the person has not been shown yet goes back
    /// to the preview first.
    pub fn run_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.as_ref().filter(|p| p.can_run() && !self.busy) else { return };
        let plan = Plan { operations: preview.included(), ..preview.plan.clone() };
        self.busy = true;
        let report = self.validate(&plan, cx);
        cx.spawn_in(window, async move |this, cx| {
            let report = report.await;
            let high = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let report = match report {
                    Ok(report) => report,
                    Err(e) => {
                        this.say(e, true, cx);
                        return None;
                    }
                };
                let preview = this.preview.as_mut()?;
                if is_blocked(&report) || report.conflicts.iter().any(|c| !preview.knows(c)) {
                    preview.set_report(report);
                    cx.notify();
                    return None;
                }
                let high = report.risk == cmdr_core::Risk::High;
                Some(high.then(|| this.confirm(&plan, report, true, window, cx)))
            });
            let Ok(Some(high)) = high else { return };
            if let Some(approved) = high
                && approved.await.is_err()
            {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if this.busy || this.preview.take().is_none() {
                    return;
                }
                this.focus_main(window, cx);
                this.execute(plan, None, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Checks the rest of the plan again after items were excluded.
    pub fn recheck_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else { return };
        let plan = Plan { operations: preview.included(), ..preview.plan.clone() };
        let report = self.validate(&plan, cx);
        cx.spawn(async move |this, cx| {
            let Ok(report) = report.await else { return };
            this.update(cx, |this, cx| {
                if let Some(preview) = this.preview.as_mut().filter(|p| p.plan.id == plan.id) {
                    preview.set_report(report);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- running ----

    /// Runs an approved plan. Private to this file: everything else goes through a check.
    fn execute(&mut self, plan: Plan, focus_name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let names = plan.operations.iter().map(|o| (o.id.clone(), op_name(o).to_string())).collect();
        let total = plan.operations.len();
        let work = move |engine: &Engine, cancel: &Cancel, report: Report| engine.execute_until(&plan, cancel, report);
        self.work(t("progress.title"), total, work, names, focus_name, false, window, cx);
    }

    /// Asks, then takes back a batch from the history.
    pub fn undo(&mut self, batch: BatchSummary, window: &mut Window, cx: &mut Context<Self>) {
        let time = format_date(Some(batch.timestamp_ms));
        let mut body = tf("undo.body", &[("time", time.into()), ("n", batch.undoable_count.into())]);
        if let Some(command) = &batch.command {
            body = format!("{command}\n{body}");
        }
        let approved = self.ask(t("undo.title"), body, t("undo.ok"), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if approved.await.is_err() {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let work = move |engine: &Engine, cancel: &Cancel, report: Report| {
                    engine.undo_until(&batch.batch_id, cancel, report)
                };
                this.work(t("progress.undo"), 0, work, HashMap::new(), None, true, window, cx);
            })
            .ok();
        })
        .detach();
    }

    // ---- after the app ended in the middle of a batch ----

    /// Looks for a batch that was cut off. One question at a time: the newest first, the others at
    /// the next start.
    pub fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine() else { return };
        let found = cx.background_spawn(async move { engine.recover() });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| match found.map(|all| all.into_iter().next()) {
                Ok(Some(found)) => {
                    this.open_modal(window, cx, |_, cx| RecoverDialog::new(found, cx));
                }
                Ok(None) => {}
                Err(e) => this.say(result_error(&e), true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Shows what an interrupted batch has left to do. Cancelling the preview asks again.
    pub fn resume(&mut self, batch_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine().filter(|_| !self.busy && self.preview.is_none()) else { return };
        let plan = cx.background_spawn(async move { engine.resume_plan(&batch_id) });
        cx.spawn_in(window, async move |this, cx| {
            let plan = plan.await;
            this.update_in(cx, |this, window, cx| match plan {
                Ok(mut plan) => {
                    for o in plan.operations.iter_mut().filter(|o| o.id.ends_with("-incomplete")) {
                        o.reason = Some(t("recover.incomplete"));
                    }
                    let again: Continuation = Box::new(|app, window, cx| app.recover(window, cx));
                    this.submit(plan, Submit { on_cancel: Some(again), ..Submit::preview() }, window, cx);
                }
                Err(e) => this.say(result_error(&e), true, cx),
            })
            .ok();
        })
        .detach();
    }

    pub fn leave_interrupted(&mut self, batch_id: String, cx: &mut Context<Self>) {
        let Some(engine) = self.engine() else { return };
        let done = cx.background_spawn(async move { engine.dismiss(&batch_id) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = done.await {
                this.update(cx, |this, cx| this.say(result_error(&e), true, cx)).ok();
            }
        })
        .detach();
    }

    /// The latest batches, newest first.
    pub fn history(&self, limit: usize, cx: &mut Context<Self>) -> Task<Result<Vec<BatchSummary>, String>> {
        let Some(engine) = self.engine() else {
            return Task::ready(Err(t("issue.journal_unavailable")));
        };
        cx.background_spawn(async move { engine.history(limit).map_err(|e| e.to_string()) })
    }

    pub fn undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let history = self.history(100, cx);
        cx.spawn_in(window, async move |this, cx| {
            let history = history.await;
            this.update_in(cx, |this, window, cx| {
                match history.map(|all| all.into_iter().find(|b| !b.undone)) {
                    Err(e) => this.say(e, true, cx),
                    Ok(None) => this.say(t("undo.none"), false, cx),
                    Ok(Some(last)) if !last.undoable => this.say(t("undo.impossible"), true, cx),
                    // Pressed twice: the question is there already.
                    Ok(Some(_)) if !this.modals.is_empty() => {}
                    Ok(Some(last)) => this.undo(last, window, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn work(
        &mut self,
        label: String,
        total: usize,
        work: impl FnOnce(&Engine, &Cancel, Report) -> Result<BatchResult, CoreError> + Send + 'static,
        names: HashMap<String, String>,
        focus_name: Option<String>,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.engine() else {
            return self.say(t("issue.journal_unavailable"), true, cx);
        };
        self.busy = true;
        cx.notify();
        let progress = Arc::new(Mutex::new(Current { done: 0, total, current: None }));
        let shared = progress.clone();
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let job = cx.background_spawn(async move {
            work(&engine, &stop, &mut |p: Progress| {
                if let Ok(mut now) = shared.lock() {
                    *now = Current { done: p.done, total: p.total, current: p.current };
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            // Short jobs finish without a dialog flashing up.
            let wait = cx.background_executor().timer(Duration::from_millis(250));
            let result = match select(job, wait).await {
                Either::Left((result, _)) => result,
                Either::Right((_, job)) => {
                    let dialog = this.update_in(cx, |this, window, cx| {
                        this.open_modal(window, cx, |_, cx| ProgressDialog::new(label, progress, cancel, cx)).entity_id()
                    });
                    let result = job.await;
                    this.update_in(cx, |this, window, cx| {
                        if let Ok(dialog) = dialog {
                            this.close_modal(dialog, window, cx);
                        }
                    })
                    .ok();
                    result
                }
            };
            let reload = this.update(cx, |this, cx| {
                this.busy = false;
                match &result {
                    Ok(_) if !undo => this.tab_mut().clear_selection(),
                    Ok(_) => {}
                    Err(e) => this.say(result_error(e), true, cx),
                }
                this.refresh_all(focus_name, cx)
            });
            if let Ok(reload) = reload {
                reload.await;
            }
            if let Ok(result) = result {
                this.update_in(cx, |this, window, cx| this.report(result, names, undo, window, cx)).ok();
            }
        })
        .detach();
    }

    fn report(
        &mut self,
        result: BatchResult,
        names: HashMap<String, String>,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = |status| result.results.iter().filter(|r| r.status == status).count();
        let (skipped, failed) = (count(OpStatus::Skipped), count(OpStatus::Failed));
        let mut text = summary(&result);
        if undo {
            text = format!("{}: {text}", t("undo.done"));
        }
        if result.undoable {
            text += &format!(" ({})", t("result.undoHint"));
        } else if !undo {
            text += &format!(" ({})", t("msg.notUndoable"));
        }
        let cancelled = result.results.iter().filter(|r| OpResult::cancelled(r)).count();
        if cancelled > 0 {
            text = format!("{}. {text}", t("result.stopped"));
        }
        self.say(text, failed > 0, cx);
        // The person knows why the cancelled ones did not run.
        if skipped + failed > cancelled {
            self.open_modal(window, cx, |_, cx| ResultDialog::new(result, names, cx));
        }
    }

    // ---- file operations ----

    /// Copies or moves the targets to the folder shown in the other pane.
    pub fn transfer(&mut self, kind: OpKind, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.tab().targets();
        let inside = self.tab().archive().is_some();
        let into = self.has_target() && self.panes[self.other()].tab().archive().is_some();
        if into && !inside {
            let text = "압축 파일 안으로는 복사하거나 이동할 수 없습니다. 새 압축 파일은 Alt+F5로 만듭니다.";
            return self.say(pick(text, "Nothing can be copied or moved into an archive. Alt+F5 makes a new one."), false, cx);
        }
        if !items.is_empty() && (!self.has_target() || into) {
            return self.transfer_to(kind, items, window, cx);
        }
        // The other pane may show an error over its last good listing; that listing is the target.
        let Some(dir) = self.panes[self.other()].tab().listing.as_ref().map(|l| l.path.clone()) else {
            return self.say(t("msg.nothing"), false, cx);
        };
        self.transfer_into(kind, &items, &dir, window, cx);
    }

    pub fn transfer_into(
        &mut self,
        kind: OpKind,
        items: &[Entry],
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = match self.tab().archive() {
            Some(archive) => {
                let ops = crate::features::archive::extract(archive, items, dir);
                user_plan(ops, describe(OpKind::Extract, &names(items), Some(dir)))
            }
            None => user_plan(transfer(kind, items, dir), describe(kind, &names(items), Some(dir))),
        };
        self.submit(plan, Submit { preview: items.len() >= PREVIEW_FROM, ..Submit::default() }, window, cx);
    }

    pub fn trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.tab().targets();
        let ops = items.iter().map(|e| op(OpKind::Trash, Some(&e.path), None)).collect();
        let plan = user_plan(ops, describe(OpKind::Trash, &names(&items), None));
        self.submit(plan, Submit::default(), window, cx);
    }

    pub fn rename(&mut self, entry: &Entry, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if name.is_empty() || name == entry.name {
            return;
        }
        let Some(dir) = dirname(&entry.path) else { return };
        let ops = vec![op(OpKind::Rename, Some(&entry.path), Some(join(dir, &name)))];
        let plan = user_plan(ops, describe(OpKind::Rename, &[&entry.name], Some(&name)));
        let problem = self.submit_typed(plan, name.clone(), window, cx);
        cx.spawn(async move |this, cx| {
            if let Some(problem) = problem.await {
                this.update(cx, |this, cx| this.say(format!("{name}: {problem}"), true, cx)).ok();
            }
        })
        .detach();
    }

    pub fn mkdir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.tab().path.clone();
        self.open_modal(window, cx, |window, cx| {
            PromptDialog::new(t("mkdir.title"), "mkdir.label", t("mkdir.ok"), window, cx)
                .context(dir.clone())
                .on_submit(move |name, app, window, cx| {
                    let name = name.trim();
                    let ops = vec![op(OpKind::Mkdir, None, Some(join(&dir, name)))];
                    let plan = user_plan(ops, describe(OpKind::Mkdir, &[name], None));
                    app.submit_typed(plan, name.to_string(), window, cx)
                })
        });
    }

    pub fn select_pattern(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = t(if on { "select.title" } else { "unselect.title" });
        self.open_modal(window, cx, |window, cx| {
            PromptDialog::new(title, "select.label", t("btn.ok"), window, cx).value("*.*", cx).on_submit(
                move |pattern, app, _, cx| {
                    // "*.*" means everything in Total Commander, including names without a dot.
                    let pattern = globs(&pattern.replace("*.*", "*"));
                    let tab = app.tab_mut();
                    tab.select(on, |e| pattern.as_ref().is_some_and(|re| re.is_match(&nfc(&e.name))));
                    let n = tab.selection().0;
                    app.say(tf("msg.selected", &[("n", n.into())]), false, cx);
                    Task::ready(None)
                },
            )
        });
    }

    /// Shows how a plan from a model will go through the preview.
    pub fn demo_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listing) = &self.tab().listing else { return };
        let plan = demo_ai_plan(&listing.path, &listing.entries);
        if plan.operations.is_empty() {
            return self.say(t("msg.noFiles"), false, cx);
        }
        self.submit(plan, Submit::preview(), window, cx);
    }
}

pub fn names(items: &[Entry]) -> Vec<&str> {
    items.iter().map(|e| e.name.as_str()).collect()
}

fn result_error(e: &CoreError) -> String {
    match e {
        CoreError::Journal(detail) => journal_error(&detail.to_string()),
        other => crate::i18n::core_error(other),
    }
}

/// "3 done, 1 skipped, 0 failed"
pub fn summary(result: &BatchResult) -> String {
    let count = |status| result.results.iter().filter(|r| r.status == status).count().into();
    tf(
        "result.summary",
        &[
            ("done", count(OpStatus::Done)),
            ("skipped", count(OpStatus::Skipped)),
            ("failed", count(OpStatus::Failed)),
        ],
    )
}
