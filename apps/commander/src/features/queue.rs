//! The queue of approved plans. They run in the background, one copy at a time, while the person
//! goes on working. `flow.rs` puts jobs in; this file runs them and shows how far they are: in a bar
//! above the command line, and in a dialog with everything that is going on.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cmdr_core::{BatchResult, Cancel, CoreError, Engine, OpResult, OpStatus, Origin, Plan, Progress, workload};
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Role, Subscription, Task, Window, div, prelude::*, px, relative,
};

use crate::app::{Commander, Side};
use crate::commands::Command;
use crate::dialogs::result::ResultDialog;
use crate::flow::{result_error, summary};
use crate::format::{format_size, group};
use crate::i18n::{pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::state::queue::{Need, Speed, Touches, next_to_start, part, place_first};
use crate::theme::theme;
use crate::ui::list::{ListState, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

pub const COMMANDS: &[Command] = &[
    Command::new("queue.show", ("작업 대기열", "Operation queue"), &["Ctrl+J"], open).safe(),
    Command::new("queue.pause", ("실행 중인 작업 일시 정지 또는 계속", "Pause or resume the running operations"), &[], |app, _, cx| {
        app.pause_all(cx);
    })
    .safe(),
];

/// Jobs that are shorter do not show up in the bar.
const SHOW_AFTER: Duration = Duration::from_millis(250);
/// After such a short job the person is still waiting for its result, so problems show at once.
const STILL_WAITING: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(100);
const ROW_H: Pixels = px(48.);

type Report<'a> = &'a mut dyn FnMut(Progress);
type Work = Box<dyn FnOnce(&Engine, &Cancel, Report) -> Result<BatchResult, CoreError> + Send>;

/// Something to do in the background. Made in `flow.rs`, after the approval.
pub struct Job {
    id: u64,
    title: String,
    need: Need,
    /// Its bytes are counted while it runs.
    plan: Option<Arc<Plan>>,
    /// What the items are called, by operation id.
    names: HashMap<String, String>,
    /// The batch it takes back.
    undoes: Option<String>,
    /// The plan of an agent, which gets to know how it went.
    agent: Option<String>,
    focus: Option<Focus>,
    /// When the person asked for it.
    since: Instant,
    state: State,
}

/// Where the cursor goes afterwards, if the person is still where they were.
struct Focus {
    name: String,
    place: Place,
}

#[derive(PartialEq)]
struct Place(Side, u64, String, Option<String>);

enum State {
    Waiting(Option<Work>),
    Running(Running),
    /// Over, but something was not done. Stays until the person has seen it.
    Left(Result<BatchResult, String>),
}

struct Running {
    cancel: Cancel,
    now: Arc<Mutex<Option<Progress>>>,
    /// Bytes to copy. [`UNKNOWN`] until they have been counted.
    total: Arc<AtomicU64>,
    /// Ends the counting when the job is over.
    _counting: StopCounting,
    started: Instant,
    speed: Speed,
}

const UNKNOWN: u64 = u64::MAX;

struct StopCounting(Cancel);

impl Drop for StopCounting {
    fn drop(&mut self) {
        self.0.request();
    }
}

impl Job {
    /// Runs an approved plan. `heavy` as the core says.
    pub fn plan(plan: Plan, heavy: bool, names: HashMap<String, String>) -> Self {
        let plan = Arc::new(plan);
        let run = plan.clone();
        let work: Work = Box::new(move |engine, cancel, report| engine.execute_until(&run, cancel, report));
        let need = Need { heavy, touches: Touches::of(&plan) };
        let title = plan.command.clone().unwrap_or_else(|| t("progress.title"));
        let agent = (plan.origin == Origin::Mcp).then(|| plan.id.clone());
        let plan = heavy.then_some(plan);
        Self { id: 0, title, need, plan, names, undoes: None, agent, focus: None, since: Instant::now(), state: State::Waiting(Some(work)) }
    }

    /// Takes back a batch. Which files that touches is not known here, so it runs alone.
    pub fn undo(batch_id: String, command: Option<&str>) -> Self {
        let id = batch_id.clone();
        let work: Work = Box::new(move |engine, cancel, report| engine.undo_until(&id, cancel, report));
        let title = match command {
            Some(command) => format!("{}: {command}", t("undo.done")),
            None => t("undo.title"),
        };
        Self {
            id: 0,
            title,
            need: Need { heavy: true, touches: Touches::All },
            plan: None,
            names: HashMap::new(),
            undoes: Some(batch_id),
            agent: None,
            focus: None,
            since: Instant::now(),
            state: State::Waiting(Some(work)),
        }
    }

    fn is_over(&self) -> bool {
        matches!(self.state, State::Left(_))
    }

    fn running(&self) -> Option<&Running> {
        match &self.state {
            State::Running(running) => Some(running),
            _ => None,
        }
    }
}

impl Running {
    fn now(&self) -> Option<Progress> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn total(&self) -> Option<u64> {
        Some(self.total.load(Relaxed)).filter(|total| *total != UNKNOWN && *total > 0)
    }

    fn part(&self) -> f32 {
        let (done, total) = self.now().map_or((0, 0), |p| (p.done, p.total));
        part(self.cancel.bytes(), self.total(), done, total)
    }

    /// "3 / 10, 1.2 GB / 4.0 GB", and the speed and the time left unless `short`.
    fn text(&self, short: bool) -> String {
        if self.cancel.requested() {
            return t("progress.stopping");
        }
        let percent = format!("{:.0}%", (self.part() * 100.).floor());
        let paused = self.cancel.paused().then(|| pick("일시 정지됨", "Paused").to_string());
        if short {
            return paused.map_or(percent.clone(), |paused| format!("{paused}, {percent}"));
        }
        let mut parts: Vec<String> = paused.into_iter().collect();
        if let Some(p) = self.now().filter(|p| p.total > 1) {
            let (done, total) = (group(p.done as u64), group(p.total as u64));
            parts.push(pick(&format!("{total}개 중 {done}개"), &format!("{done} of {total}")).into());
        }
        let bytes = self.cancel.bytes();
        if let Some(total) = self.total() {
            parts.push(format!("{} / {}", format_size(bytes.min(total)), format_size(total)));
        }
        if let Some(speed) = self.speed.per_second().filter(|speed| *speed > 0 && !self.cancel.paused()) {
            parts.push(pick(&format!("초당 {}", format_size(speed)), &format!("{}/s", format_size(speed))).into());
            if let Some(left) = self.total().and_then(|total| total.checked_sub(bytes)).filter(|left| *left > 0) {
                parts.push(time_left(left.div_ceil(speed)));
            }
        }
        parts.join(", ")
    }
}

fn time_left(seconds: u64) -> String {
    let (n, ko, en) = match seconds {
        0..60 => (seconds.max(1), "초", "s"),
        60..3600 => (seconds.div_ceil(60), "분", "min"),
        _ => (seconds.div_ceil(3600), "시간", "h"),
    };
    pick(&format!("약 {n}{ko} 남음"), &format!("about {n} {en} left")).to_string()
}

/// How many operations were left undone for another reason than the person stopping them.
fn problems(result: &BatchResult) -> usize {
    result.results.iter().filter(|r| r.status != OpStatus::Done && !OpResult::cancelled(r)).count()
}

pub struct Queue {
    jobs: Vec<Job>,
    next_id: u64,
    /// Counts the jobs that are over, so that others can tell when there is something new.
    pub finished: u64,
    bar: Entity<Bar>,
    /// The person has chosen to end the app; it closes when nothing runs any more.
    closing: bool,
    asked: bool,
}

impl Queue {
    pub fn new(cx: &mut App) -> Self {
        let bar = cx.new(|_| Bar { _tick: Task::ready(()) });
        Self { jobs: Vec::new(), next_id: 0, finished: 0, bar, closing: false, asked: false }
    }

    /// Of the jobs that are not over: their places in `jobs`, whether they run, and what they need.
    fn open(&self) -> (Vec<usize>, Vec<(bool, &Need)>) {
        let open = self.jobs.iter().enumerate().filter(|(_, job)| !job.is_over());
        open.map(|(at, job)| (at, (job.running().is_some(), &job.need))).unzip()
    }

    fn has_running(&self) -> bool {
        self.jobs.iter().any(|job| job.running().is_some())
    }

    fn counts(&self) -> (usize, usize) {
        let running = self.jobs.iter().filter(|job| job.running().is_some()).count();
        let over = self.jobs.iter().filter(|job| job.is_over()).count();
        (running, self.jobs.len() - running - over)
    }

    /// Batches that run right now or are about to be undone. They cannot be undone once more.
    pub fn claimed(&self) -> HashSet<String> {
        let open = self.jobs.iter().filter(|job| !job.is_over());
        open.flat_map(|job| [job.undoes.clone(), job.running().and_then(Running::now).map(|p| p.batch_id)])
            .flatten()
            .collect()
    }

    fn find(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    fn is_shown(&self) -> bool {
        let (_, waiting) = self.counts();
        let long = |job: &Job| job.running().is_some_and(|r| r.started.elapsed() >= SHOW_AFTER);
        waiting > 0 || self.jobs.iter().any(|job| job.is_over() || long(job))
    }
}

impl Commander {
    /// Starts a job as soon as its turn comes. `focus_name` gets the cursor afterwards.
    pub fn enqueue(&mut self, mut job: Job, focus_name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.next_id += 1;
        job.id = self.queue.next_id;
        job.focus = focus_name.map(|name| Focus { name, place: self.place() });
        if job.undoes.is_none() {
            self.tab_mut().clear_selection();
        }
        self.queue.jobs.push(job);
        self.start_jobs(window, cx);
        // Not hidden behind a message of something before.
        if self.queue.counts().1 > 0 {
            let text = pick("대기열에 넣었습니다 ({queue.show}로 확인).", "Added to the queue ({queue.show} shows it).");
            self.say(crate::commands::with_keys(text), false, cx);
        }
        cx.notify();
    }

    fn place(&self) -> Place {
        let tab = self.tab();
        Place(self.active, tab.id, tab.path.clone(), tab.current().map(|e| e.path.clone()))
    }

    fn start_jobs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine() else {
            self.queue.jobs.clear();
            return self.say(t("issue.journal_unavailable"), true, cx);
        };
        loop {
            let (places, needs) = self.queue.open();
            let Some(at) = next_to_start(&needs).map(|at| places[at]) else { break };
            self.start(at, engine.clone(), window, cx);
        }
        let app = cx.entity().downgrade();
        if self.queue.has_running() {
            self.queue.bar.update(cx, |bar, cx| bar.tick(app, cx));
        }
    }

    fn start(&mut self, at: usize, engine: Arc<Engine>, window: &mut Window, cx: &mut Context<Self>) {
        let job = &mut self.queue.jobs[at];
        let State::Waiting(work) = &mut job.state else { return };
        let Some(work) = work.take() else { return };
        let (id, started) = (job.id, Instant::now());
        let (cancel, now, total) = (Cancel::default(), Arc::default(), Arc::new(AtomicU64::new(UNKNOWN)));
        let counting = Cancel::default();
        if let Some(plan) = job.plan.take() {
            let (total, counting) = (total.clone(), counting.clone());
            cx.background_spawn(async move {
                if let Some(bytes) = workload(&plan, &counting) {
                    total.store(bytes, Relaxed);
                }
            })
            .detach();
        }
        let (stop, shared): (_, Arc<Mutex<Option<Progress>>>) = (cancel.clone(), Arc::clone(&now));
        let _counting = StopCounting(counting);
        job.state = State::Running(Running { cancel, now, total, _counting, started, speed: Speed::default() });
        let run = cx.background_spawn(async move {
            work(&engine, &stop, &mut |p| *shared.lock().unwrap_or_else(PoisonError::into_inner) = Some(p))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = run.await.map_err(|e| result_error(&e));
            this.update_in(cx, |this, window, cx| this.finish(id, result, window, cx)).ok();
        })
        .detach();
    }

    fn finish(
        &mut self,
        id: u64,
        result: Result<BatchResult, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.queue.jobs.iter().position(|job| job.id == id) else { return };
        let mut job = self.queue.jobs.remove(at);
        self.queue.finished += 1;
        if let Some(agent) = job.agent.take() {
            self.agent_plan_over(&agent, Some(&result));
        }
        let focus = job.focus.take().filter(|focus| focus.place == self.place()).map(|focus| focus.name);
        self.reload_when_settled(focus, cx);
        match &result {
            Ok(result) => {
                let failed = result.results.iter().any(|r| r.status == OpStatus::Failed);
                self.say(outcome(result, job.undoes.is_some()), failed, cx);
            }
            Err(e) => self.say(e.clone(), true, cx),
        }
        let problem = result.as_ref().map_or(true, |result| problems(result) > 0);
        if problem && !self.queue.closing {
            let waiting = job.since.elapsed() < STILL_WAITING && !self.is_occupied() && self.queue.jobs.is_empty();
            match result {
                Ok(result) if waiting => {
                    let names = std::mem::take(&mut job.names);
                    self.open_modal(window, cx, |_, cx| ResultDialog::new(result, names, cx));
                }
                // The message in the status line says it all.
                Err(_) if waiting => {}
                result => {
                    job.state = State::Left(result);
                    self.queue.jobs.insert(at, job);
                }
            }
        }
        self.start_jobs(window, cx);
        if self.queue.closing && !self.queue.has_running() {
            window.remove_window();
        }
        cx.notify();
    }

    /// Whether the person is in the middle of something that a dialog would interrupt.
    fn is_occupied(&self) -> bool {
        !self.modals.is_empty() || self.preview.is_some() || self.renaming.is_some() || self.path_edit.is_some()
    }

    /// Reloads both lists, but not while one of them is on its way to another folder: that would
    /// bring it back to the old one.
    fn reload_when_settled(&mut self, focus_name: Option<String>, cx: &mut Context<Self>) {
        if !self.panes.iter().any(|pane| pane.tab().loading) {
            return self.refresh_all(focus_name, cx).detach();
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let done = this.update(cx, |this, cx| {
                    let settled = !this.panes.iter().any(|pane| pane.tab().loading);
                    if settled {
                        this.refresh_all(None, cx).detach();
                    }
                    settled
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    // ---- what the person can do with jobs ----

    fn pause_job(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(State::Running(running)) = self.queue.find(id).map(|job| &mut job.state) {
            running.cancel.pause(!running.cancel.paused());
            running.speed.restart();
        }
        cx.notify();
    }

    /// Holds everything that runs; if all of that is held already, lets it go on.
    fn pause_all(&mut self, cx: &mut Context<Self>) {
        let running: Vec<&Running> = self.queue.jobs.iter().filter_map(Job::running).collect();
        if running.is_empty() {
            return self.say(pick("실행 중인 작업이 없습니다.", "Nothing is running."), false, cx);
        }
        let pause = running.iter().any(|running| !running.cancel.paused());
        for job in &mut self.queue.jobs {
            if let State::Running(running) = &mut job.state {
                running.cancel.pause(pause);
                running.speed.restart();
            }
        }
        cx.notify();
    }

    /// Stops a job that runs, drops one that waits, and clears one that is over.
    fn end_job(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        match self.queue.find(id).map(|job| &job.state) {
            Some(State::Running(running)) => running.cancel.request(),
            Some(_) => {
                let agent = self.queue.find(id).and_then(|job| job.agent.take());
                self.queue.jobs.retain(|job| job.id != id);
                if let Some(agent) = agent {
                    self.agent_plan_over(&agent, None);
                }
                // Others may have waited for it.
                self.start_jobs(window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn can_go_first(&self, id: u64) -> Option<(usize, usize)> {
        let (places, needs) = self.queue.open();
        let at = places.iter().position(|&place| self.queue.jobs[place].id == id)?;
        place_first(&needs, at).map(|first| (places[at], places[first]))
    }

    fn put_first(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.can_go_first(id) {
            let job = self.queue.jobs.remove(from);
            self.queue.jobs.insert(to, job);
            self.start_jobs(window, cx);
        }
        cx.notify();
    }

    fn show_problems(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.queue.jobs.iter().position(|job| job.id == id && job.is_over()) else { return };
        let job = self.queue.jobs.remove(at);
        match job.state {
            State::Left(Ok(result)) => {
                self.open_modal(window, cx, |_, cx| ResultDialog::new(result, job.names, cx));
            }
            State::Left(Err(e)) => {
                let title = t("result.title");
                // Nothing to decide: the button only closes it.
                drop(self.ask(title, format!("{}\n{e}", job.title), t("btn.close"), window, cx));
            }
            _ => {}
        }
        cx.notify();
    }

    /// Asks before the window closes on unfinished work. Returns whether it may close now.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (running, waiting) = self.queue.counts();
        if running + waiting == 0 {
            return true;
        }
        if self.queue.asked || self.queue.closing {
            return false;
        }
        self.queue.asked = true;
        let title = pick("끝나지 않은 작업이 있습니다", "There is unfinished work").to_string();
        let body = pick(
            &format!("실행 중 {running}개, 대기 중 {waiting}개\n지금 끝내면 실행 중인 작업은 중단하고 대기 중인 작업은 실행하지 않습니다."),
            &format!("{running} running, {waiting} waiting\nClosing now stops what is running and drops what is waiting."),
        )
        .to_string();
        let answer = self.ask(title, body, pick("중단하고 끝내기", "Stop and close").into(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let close = answer.await.is_ok();
            this.update_in(cx, |this, window, cx| {
                this.queue.asked = false;
                if !close {
                    return;
                }
                this.queue.closing = true;
                this.queue.jobs.retain(|job| job.running().is_some());
                this.queue.jobs.iter().filter_map(Job::running).for_each(|running| running.cancel.request());
                if this.queue.jobs.is_empty() {
                    window.remove_window();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        false
    }

    /// The bar above the command line, while there is something to show.
    pub fn queue_bar(&self) -> Option<Entity<Bar>> {
        self.queue.is_shown().then(|| self.queue.bar.clone())
    }
}

/// What the status line says about a batch.
fn outcome(result: &BatchResult, undo: bool) -> String {
    let mut text = summary(result);
    if undo {
        text = format!("{}: {text}", t("undo.done"));
    }
    if result.undoable {
        text += &format!(" ({})", crate::commands::with_keys(&t("result.undoHint")));
    } else if !undo {
        text += &format!(" ({})", t("msg.notUndoable"));
    }
    if result.results.iter().any(OpResult::cancelled) {
        text = format!("{}. {text}", t("result.stopped"));
    }
    text
}

fn progress_bar(part: f32, paused: bool) -> Div {
    let c = theme();
    let color = if paused { c.dim } else { c.accent };
    div()
        .h(px(8.))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(c.line)
        .child(div().h_full().w(relative(part)).rounded(px(4.)).bg(color))
}

/// A view of its own, because it changes ten times a second and the rest of the window does not.
pub struct Bar {
    _tick: Task<()>,
}

impl Bar {
    fn tick(&mut self, app: gpui::WeakEntity<Commander>, cx: &mut Context<Self>) {
        self._tick = cx.spawn(async move |this, cx| {
            let mut shown = false;
            loop {
                cx.background_executor().timer(TICK).await;
                let state = app.update(cx, |app, cx| {
                    let now = Instant::now();
                    for job in &mut app.queue.jobs {
                        if let State::Running(running) = &mut job.state
                            && !running.cancel.paused()
                        {
                            running.speed.note(now, running.cancel.bytes());
                        }
                    }
                    // The window makes room for the bar only when it is drawn again.
                    if std::mem::replace(&mut shown, app.queue.is_shown()) != shown {
                        cx.notify();
                    }
                    app.queue.has_running()
                });
                if this.update(cx, |_, cx| cx.notify()).is_err() || !matches!(state, Ok(true)) {
                    return;
                }
            }
        });
    }
}

/// A small button for a bar. Like the other buttons of the main window it never takes the focus.
pub fn small(
    id: &'static str,
    label: &'static str,
    cx: &App,
    on: impl Fn(&mut Commander, &mut Window, &mut Context<Commander>) + 'static,
) -> gpui::Stateful<Div> {
    let c = theme();
    let app = Commander::handle(cx);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .h(px(22.))
        .px(px(8.))
        .border_1()
        .border_color(c.field_line)
        .rounded(px(4.))
        .bg(c.raised)
        .hover(|s| s.border_color(c.accent))
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| app.update(cx, |app, cx| on(app, window, cx)))
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        let app = Commander::handle(cx);
        let queue = &app.read(cx).queue;
        let wide = window.viewport_size().width >= px(960.);
        let (running, waiting) = queue.counts();
        // What runs is more interesting than what has gone wrong before.
        let first = queue.jobs.iter().find(|job| job.running().is_some()).or_else(|| queue.jobs.first());
        let Some(job) = first else { return div().id("queue") };
        let id = job.id;
        let others = (running + waiting).saturating_sub(1);
        let problems = queue.jobs.iter().filter(|job| job.is_over()).count();
        let others = (others > 0 && !job.is_over())
            .then(|| pick(&format!("대기 {others}개"), &format!("{others} more")).to_string());
        let problems = (problems > 0 && !job.is_over())
            .then(|| pick(&format!("문제 {problems}개"), &format!("{problems} with problems")).to_string());
        let row = div()
            .id("queue")
            .role(Role::Status)
            .aria_label(pick("작업 대기열", "Operation queue"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .border_1()
            .border_color(c.line)
            .rounded(px(3.))
            .bg(c.panel);
        let row = match &job.state {
            State::Running(run) => {
                let paused = run.cancel.paused();
                let label = if paused { pick("계속", "Resume") } else { pick("일시 정지", "Pause") };
                row.child(cut(job.title.clone()).flex_1())
                    .child(progress_bar(run.part(), paused).flex_none().w(px(if wide { 160. } else { 70. })))
                    .child(div().flex_none().text_color(c.dim).child(run.text(!wide)))
                    .children(others.map(|text| div().flex_none().child(text)))
                    .children(problems.map(|text| div().flex_none().text_color(c.warn).child(text)))
                    .when(!run.cancel.requested(), |row| {
                        row.child(small("pause", label, cx, move |app, _, cx| app.pause_job(id, cx)))
                            .child(small("stop", pick("중단", "Stop"), cx, move |app, window, cx| app.end_job(id, window, cx)))
                    })
            }
            State::Left(result) => row
                .child(icon("conflict", 14., c.warn))
                .child(cut(job.title.clone()).flex_1())
                .child(div().flex_none().text_color(c.warn).child(left_text(result)))
                .child(small("problems", pick("결과 보기", "Show result"), cx, move |app, window, cx| {
                    app.show_problems(id, window, cx);
                }))
                .child(small("clear", pick("지우기", "Clear"), cx, move |app, window, cx| app.end_job(id, window, cx))),
            State::Waiting(_) => row.child(cut(job.title.clone()).flex_1()).child(pick("대기 중", "Waiting")),
        };
        row.child(small("list", pick("대기열", "Queue"), cx, |app, window, cx| app.run("queue.show", window, cx)))
    }
}

fn left_text(result: &Result<BatchResult, String>) -> String {
    match result {
        Ok(result) => summary(result),
        Err(_) => pick("실행하지 못했습니다", "Could not run").to_string(),
    }
}

// ---- the dialog ----

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let commander = cx.entity();
    app.open_modal(window, cx, |_, cx| {
        let changes = cx.observe(&commander, |_: &mut QueueDialog, _, cx| cx.notify());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        QueueDialog {
            current: 0,
            list: ListState::new(),
            rows: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _changes: changes,
        }
    });
}

struct QueueDialog {
    /// The id of a job, 0 for the first one.
    current: u64,
    list: ListState,
    rows: FocusHandle,
    /// Pause, first, stop or clear, result, close.
    buttons: [FocusHandle; 5],
    _changes: Subscription,
}

/// What can be done with the job under the cursor.
#[derive(Clone, Copy, Default)]
struct Can {
    pause: bool,
    first: bool,
    end: bool,
    show: bool,
}

impl QueueDialog {
    fn at(&self, app: &Commander) -> usize {
        app.queue.jobs.iter().position(|job| job.id == self.current).unwrap_or(0)
    }

    fn can(&self, app: &Commander) -> (u64, Can) {
        let Some(job) = app.queue.jobs.get(self.at(app)) else { return (0, Can::default()) };
        let live = job.running().is_some_and(|run| !run.cancel.requested());
        let can = Can {
            pause: live,
            first: app.can_go_first(job.id).is_some(),
            end: live || job.running().is_none(),
            show: job.is_over(),
        };
        (job.id, can)
    }

    /// `act` gets the job under the cursor.
    fn act(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Commander, u64, &mut Window, &mut Context<Commander>) + 'static,
    ) {
        let app = Commander::handle(cx);
        let (id, _) = self.can(app.read(cx));
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| act(app, id, window, cx)));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let Some(last) = app.queue.jobs.len().checked_sub(1) else { return };
        let to = self.at(app).saturating_add_signed(by).min(last);
        self.current = app.queue.jobs[to].id;
        self.list.reveal(to);
        cx.notify();
    }
}

fn draw_job(job: &Job, ix: usize, current: bool, this: &Entity<QueueDialog>) -> AnyElement {
    let c = theme();
    let (name, color) = match &job.state {
        State::Running(run) if run.cancel.paused() => ("clock", c.dim),
        State::Running(_) => ("right", c.accent),
        State::Waiting(_) => ("clock", c.dim),
        State::Left(_) => ("conflict", c.warn),
    };
    let press = this.clone();
    let id = job.id;
    let detail = div().flex().items_center().gap(px(8.)).min_w_0().pl(px(20.)).text_color(c.dim);
    let detail = match &job.state {
        State::Running(run) => {
            let file = run.now().and_then(|p| p.current).unwrap_or_default();
            detail
                .child(progress_bar(run.part(), run.cancel.paused()).flex_none().w(px(110.)))
                .child(div().flex_none().text_color(c.text).child(run.text(false)))
                .child(cut(crate::paths::basename(&file).to_string()).flex_1())
        }
        State::Waiting(_) => detail.child(pick("대기 중", "Waiting")),
        State::Left(Ok(result)) => detail.child(summary(result)),
        State::Left(Err(e)) => detail.child(cut(e.clone())),
    };
    div()
        .id(("job", ix))
        .role(Role::ListItem)
        .aria_label(job.title.clone())
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(2.))
        .w_full()
        .h(ROW_H)
        .px(px(8.))
        .when(current, |el| el.bg(c.cursor))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            press.update(cx, |this, cx| {
                this.current = id;
                this.rows.focus(window, cx);
                cx.notify();
            });
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            div().flex().items_center().gap(px(6.)).min_w_0().child(icon(name, 14., color)).child(
                cut(job.title.clone()).when(job.running().is_some(), |el| el.font_weight(FontWeight::SEMIBOLD)),
            ),
        )
        .child(detail)
        .into_any_element()
}

impl EventEmitter<DismissEvent> for QueueDialog {}

impl Modal for QueueDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("작업 대기열", "Operation queue")).width(760.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let app = Commander::handle(cx);
        let (_, can) = self.can(app.read(cx));
        let shown = [can.pause, can.first, can.end, can.show, true];
        let buttons = self.buttons.iter().zip(shown).filter(|(_, shown)| *shown).map(|(focus, _)| focus.clone());
        [self.rows.clone()].into_iter().chain(buttons).collect()
    }

    /// Asked for while the app is opening the dialog and cannot be read.
    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.rows.clone())
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let app = Commander::handle(cx);
        let (count, at) = (app.read(cx).queue.jobs.len(), self.at(app.read(cx)));
        let note = pick(
            "복사, 압축, 되돌리기는 한 번에 하나씩 실행합니다. 이름 변경이나 삭제처럼 바로 끝나는 작업은 앞의 작업과 항목이 겹치지 않으면 기다리지 않습니다.",
            "Copying, packing and undoing run one at a time. Quick operations like renaming and deleting do not wait, unless they concern the same items.",
        );
        let this = cx.entity();
        let rows = virtual_list("jobs", count, &self.list, move |range, _, cx| {
            let jobs = &app.read(cx).queue.jobs;
            range.filter_map(|ix| Some(draw_job(jobs.get(ix)?, ix, ix == at, &this))).collect()
        });
        let focused = self.rows.is_focused(window);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_color(c.dim).child(note))
            .child(
                div()
                    .id("queue-rows")
                    .role(Role::List)
                    .aria_label(pick("작업", "Operations"))
                    .track_focus(&self.rows)
                    .flex()
                    .h(ROW_H * count.clamp(2, 5) as f32 + px(2.))
                    .border_1()
                    .border_color(if focused { c.accent } else { c.line })
                    .rounded(px(4.))
                    .overflow_hidden()
                    .map(|el| match count {
                        0 => el.p(px(10.)).text_color(c.dim).child(pick("실행 중이거나 대기 중인 작업이 없습니다.", "Nothing is running or waiting.")),
                        _ => el.child(rows),
                    }),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let (_, can) = self.can(app);
        let job = app.queue.jobs.get(self.at(app));
        let paused = job.and_then(Job::running).is_some_and(|run| run.cancel.paused());
        let pause_label = if paused { pick("계속", "Resume") } else { pick("일시 정지", "Pause") };
        let end_label = match job.map(|job| &job.state) {
            Some(State::Waiting(_)) => pick("대기 취소", "Remove"),
            Some(State::Left(_)) => pick("지우기", "Clear"),
            _ => pick("중단", "Stop"),
        };
        let pause = cx.listener(|this, _: &Press, window, cx| this.act(window, cx, |app, id, _, cx| app.pause_job(id, cx)));
        let first = cx.listener(|this, _: &Press, window, cx| this.act(window, cx, |app, id, window, cx| app.put_first(id, window, cx)));
        let end = cx.listener(|this, _: &Press, window, cx| this.act(window, cx, |app, id, window, cx| app.end_job(id, window, cx)));
        let show = cx.listener(|this, _: &Press, window, cx| this.act(window, cx, |app, id, window, cx| app.show_problems(id, window, cx)));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let [a, b, c, d, e] = &self.buttons;
        let row = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .child(button("pause", pause_label, Kind::Normal, !can.pause, a, pause))
            .child(button("first", pick("먼저 실행", "Run next"), Kind::Normal, !can.first, b, first))
            .child(button("end", end_label, Kind::Normal, !can.end, c, end))
            .child(button("show", pick("결과 보기", "Show result"), Kind::Normal, !can.show, d, show))
            .child(button("close", t("btn.close"), Kind::Normal, false, e, close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if chord == "Ctrl+J" {
            if !e.is_held {
                cx.emit(DismissEvent);
            }
            return true;
        }
        if !self.rows.is_focused(window) {
            return false;
        }
        let (_, can) = self.can(Commander::handle(cx).read(cx));
        match chord.as_str() {
            "Up" => self.step(-1, cx),
            "Down" => self.step(1, cx),
            "Home" => self.step(isize::MIN, cx),
            "End" => self.step(isize::MAX, cx),
            "Space" if can.pause && !e.is_held => self.act(window, cx, |app, id, _, cx| app.pause_job(id, cx)),
            "Delete" if can.end && !e.is_held => self.act(window, cx, |app, id, window, cx| app.end_job(id, window, cx)),
            "Enter" if can.show && !e.is_held => self.act(window, cx, |app, id, window, cx| app.show_problems(id, window, cx)),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_is_rounded_up() {
        assert_eq!(time_left(0), "약 1초 남음");
        assert_eq!(time_left(59), "약 59초 남음");
        assert_eq!(time_left(61), "약 2분 남음");
        assert_eq!(time_left(3601), "약 2시간 남음");
    }

    #[test]
    fn stopping_is_not_a_problem() {
        let result = |status, message: Option<&str>| OpResult { op_id: "x".into(), status, message: message.map(Into::into) };
        let batch = |results| BatchResult { batch_id: "b".into(), results, undoable: false };
        let done = result(OpStatus::Done, None);
        let stopped = result(OpStatus::Skipped, Some("cancelled: /a"));
        let taken = result(OpStatus::Skipped, Some("target_exists: /a"));
        assert_eq!(problems(&batch(vec![done.clone(), stopped.clone()])), 0);
        assert_eq!(problems(&batch(vec![done, stopped, taken])), 1);
    }
}
