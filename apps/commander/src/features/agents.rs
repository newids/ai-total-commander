//! AI agents of other programs, connected over MCP. The server they talk to is this program started
//! with [`ARGUMENT`]; see `crates/mcp`. Here the person connects a folder, and sees and decides the
//! plans that agents submit. Those go through the preview like every other plan.
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::time::Duration;

use cmdr_core::{BatchResult, Cancel, Engine, OpStatus, Origin, Plan, is_protected};
use cmdr_index::covers;
use cmdr_mcp::{Access, Relay, Settings, State};
use gpui::{Context, IntoElement, Role, Task, Window, div, prelude::*, px};

use crate::app::Commander;
use crate::commands::Command;
use crate::dialogs::agents::AgentsDialog;
use crate::features::queue::small;
use crate::flow::Submit;
use crate::format::format_date;
use crate::i18n::{Lang, issue_text, lang, pick};
use crate::icons::icon;
use crate::matching::fuzzy;
use crate::plan::user_plan;
use crate::state::{reader, saved};
use crate::theme::theme;
use crate::ui::picker::{PickItem, Picker};
use crate::ui::widgets::cut;

pub const ARGUMENT: &str = "--mcp";

pub const COMMANDS: &[Command] = &[
    Command::new("agents.connect", ("AI 에이전트 연결 (MCP)", "Connect AI agents (MCP)"), &[], |app, w, cx| {
        let current = app.tab().path.clone();
        app.open_modal(w, cx, |_, cx| AgentsDialog::new(current, cx));
    }),
    Command::new("agents.review", ("에이전트가 제출한 계획 검토", "Review the plan of an agent"), &[], |app, w, cx| {
        app.review_agent_plan(w, cx);
    }),
    Command::new("agents.record", ("에이전트 요청 기록", "Requests of agents"), &[], show_record),
];

/// How often to look for new plans.
const LOOK: Duration = Duration::from_secs(1);
const PROBLEMS: usize = 20;

/// The server, for an agent. Ends when the agent closes its end.
pub fn serve() -> i32 {
    let read = |path: &Path| reader::read_any(path, &Cancel::default());
    let done = cmdr_mcp::serve(saved::data_dir(), Box::new(read), std::io::stdin().lock(), std::io::stdout());
    i32::from(done.is_err())
}

/// A plan that waits for the person.
struct Waiting {
    plan: Plan,
    client: String,
    summary: String,
}

pub struct Agents {
    relay: Relay,
    pub settings: Settings,
    /// Held while this window takes care of the plans.
    lock: Option<File>,
    waiting: Vec<Waiting>,
    /// Approved plans, and how many operations the agent had asked for.
    running: HashMap<String, usize>,
    _look: Task<()>,
}

/// What one look at the files has found.
struct Found {
    settings: Settings,
    lock: Option<File>,
    new: Vec<Waiting>,
}

impl Agents {
    pub fn new(data_dir: &Path, offline: bool, cx: &mut Context<Commander>) -> Self {
        let relay = Relay::new(data_dir);
        let mut settings = relay.settings();
        // Somebody may have edited one of the files.
        if settings.enabled && settings.offline != offline {
            settings.offline = offline;
            relay.set_settings(&settings).ok();
        }
        let look = cx.spawn(async move |this, cx| {
            loop {
                let Ok(next) = this.update(cx, |this, cx| this.look_for_plans(cx)) else { return };
                next.await;
                cx.background_executor().timer(LOOK).await;
            }
        });
        Self { relay, settings, lock: None, waiting: Vec::new(), running: HashMap::new(), _look: look }
    }

    fn known(&self) -> HashSet<String> {
        self.waiting.iter().map(|w| w.plan.id.clone()).chain(self.running.keys().cloned()).collect()
    }

    /// An agent that asks gets this. If it cannot be written, the agent sees an older state.
    fn tell(&self, id: &str, state: &State) {
        self.relay.set_state(id, state).ok();
    }
}

fn look(relay: &Relay, engine: &Engine, have_lock: bool, known: &HashSet<String>) -> Found {
    let settings = relay.settings();
    let mut found = Found { settings, lock: None, new: Vec::new() };
    let Some(folder) = found.settings.folder.clone().filter(|_| found.settings.enabled) else { return found };
    if !have_lock {
        found.lock = relay.attend();
        if found.lock.is_none() {
            return found;
        }
        relay.clean();
    }
    for (submission, state) in relay.open() {
        if known.contains(&submission.id) {
            continue;
        }
        if state == Some(State::Running) {
            // Nothing runs when the app has just started. Later it is one of this window.
            if !have_lock {
                relay.set_state(&submission.id, &State::Interrupted).ok();
            }
            continue;
        }
        let checked = submission.plan(&folder).map(|mut plan| {
            let report = engine.prepare(&mut plan);
            (plan, report)
        });
        let Some((plan, report)) = checked else {
            let problems = vec!["The plan has operations that are not allowed.".into()];
            relay.set_state(&submission.id, &State::Refused { problems }).ok();
            continue;
        };
        let texts = |issues: &[cmdr_core::Issue]| -> Vec<String> {
            issues.iter().take(PROBLEMS).map(|i| format!("{}: {}", i.code, i.message)).collect()
        };
        let refused = !report.violations.is_empty();
        let state = if refused {
            State::Refused { problems: texts(&report.violations) }
        } else {
            State::WaitingForApproval { conflicts: texts(&report.conflicts) }
        };
        // Not shown if the agent cannot be told, or it would submit the plan again.
        if relay.set_state(&submission.id, &state).is_ok() && !refused {
            found.new.push(Waiting { plan, client: submission.client, summary: submission.summary });
        }
    }
    found
}

impl Commander {
    fn look_for_plans(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(engine) = self.engine().filter(|_| self.agents.settings.enabled) else { return Task::ready(()) };
        let (relay, known, have_lock) = (self.agents.relay.clone(), self.agents.known(), self.agents.lock.is_some());
        let found = cx.background_spawn(async move { look(&relay, &engine, have_lock, &known) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                // The person has changed the connection meanwhile.
                if !this.agents.settings.enabled || this.agents.settings.folder != found.settings.folder {
                    return;
                }
                if found.lock.is_some() {
                    this.agents.lock = found.lock;
                }
                if !found.new.is_empty() {
                    this.agents.waiting.extend(found.new);
                    cx.notify();
                }
            })
            .ok();
        })
    }

    /// Why agents cannot get a folder.
    pub fn agent_refusal(&self, folder: &str) -> Option<String> {
        if Path::new(folder).parent().is_none() || covers(folder, &self.home) {
            let text = "홈 폴더나 드라이브 전체는 연결할 수 없습니다. 그 안의 폴더를 여세요.";
            return Some(pick(text, "The home folder or a whole drive cannot be connected. Open a folder in it.").into());
        }
        if is_protected(Path::new(folder)) {
            return Some(pick("보호 대상 폴더는 연결할 수 없습니다.", "A protected folder cannot be connected.").into());
        }
        // The rules for the folder of a plan, without any operations.
        let plan = Plan { origin: Origin::Mcp, scope_roots: vec![folder.into()], ..user_plan(Vec::new(), String::new()) };
        let report = self.engine()?.validate(&plan);
        report.violations.first().map(issue_text)
    }

    /// Connects a folder, or nothing any more. Plans for the folder before are declined.
    pub fn connect_agents(&mut self, folder: Option<String>, cx: &mut Context<Self>) -> Result<(), String> {
        let settings = Settings { enabled: folder.is_some(), folder, offline: self.ai.offline };
        self.agents.relay.set_settings(&settings).map_err(|e| {
            format!("{}: {e}", pick("설정을 저장하지 못했습니다", "The setting could not be saved"))
        })?;
        for waiting in std::mem::take(&mut self.agents.waiting) {
            self.agents.tell(&waiting.plan.id, &State::Declined);
        }
        self.agents.settings = settings;
        if !self.agents.settings.enabled {
            self.agents.lock = None;
        }
        cx.notify();
        Ok(())
    }

    /// Offline mode was turned on or off.
    pub fn tell_agents_offline(&mut self, cx: &mut Context<Self>) {
        if self.agents.settings.enabled && self.agents.settings.offline != self.ai.offline {
            self.agents.settings.offline = self.ai.offline;
            if let Err(e) = self.agents.relay.set_settings(&self.agents.settings) {
                self.say(e.to_string(), true, cx);
            }
        }
    }

    fn review_agent_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.agents.waiting.first() {
            Some(first) => {
                let plan = first.plan.clone();
                self.submit(plan, Submit::preview(), window, cx);
            }
            None => self.say(pick("에이전트가 제출한 계획이 없습니다.", "No agent has submitted a plan."), false, cx),
        }
    }

    fn decline_agent_plan(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.agents.waiting.iter().position(|w| w.plan.id == id) else { return };
        let waiting = self.agents.waiting.remove(at);
        self.agents.tell(&waiting.plan.id, &State::Declined);
        self.focus_main(window, cx);
        let text = pick("계획을 거절했습니다. 파일은 바뀌지 않았습니다.", "Declined. No file has changed.");
        self.say(text, false, cx);
    }

    /// The person has approved a plan, maybe without some of its operations.
    pub fn agent_plan_started(&mut self, id: &str) {
        if let Some(at) = self.agents.waiting.iter().position(|w| w.plan.id == id) {
            let waiting = self.agents.waiting.remove(at);
            self.agents.tell(id, &State::Running);
            self.agents.running.insert(id.into(), waiting.plan.operations.len());
        }
    }

    /// None if it was taken from the queue before it began.
    pub fn agent_plan_over(&mut self, id: &str, result: Option<&Result<BatchResult, String>>) {
        let Some(asked) = self.agents.running.remove(id) else { return };
        let state = match result {
            None => State::Declined,
            Some(Err(problem)) => State::Refused { problems: vec![problem.clone()] },
            Some(Ok(result)) => {
                let count = |status| result.results.iter().filter(|r| r.status == status).count();
                State::Finished {
                    done: count(OpStatus::Done),
                    skipped: count(OpStatus::Skipped),
                    failed: count(OpStatus::Failed),
                    left_out: asked.saturating_sub(result.results.len()),
                }
            }
        };
        self.agents.tell(id, &state);
    }

    /// Says that a plan waits. It never opens by itself: a key meant for the list could approve it.
    pub fn agents_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let c = theme();
        let first = self.agents.waiting.first()?;
        // The preview shows it already.
        if self.preview.is_some() {
            return None;
        }
        let n = self.agents.waiting.len();
        let wide = window.viewport_size().width >= px(960.);
        let text = match lang() {
            Lang::Ko => format!("에이전트 {}의 계획(작업 {}개): {}", first.client, first.plan.operations.len(), first.summary),
            Lang::En => format!("Plan of {} ({} operations): {}", first.client, first.plan.operations.len(), first.summary),
        };
        let more = (n > 1 && wide).then(|| pick(&format!("외 {}개", n - 1), &format!("{} more", n - 1)).to_string());
        let id = first.plan.id.clone();
        let bar = div()
            .id("agents")
            .role(Role::Status)
            .aria_label(text.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .border_1()
            .border_color(c.line)
            .rounded(px(3.))
            .bg(c.panel)
            .child(icon("eye", 14., c.accent))
            .child(cut(text).flex_1())
            .children(more.map(|text| div().flex_none().text_color(c.dim).child(text)))
            .child(small("review", pick("계획 검토", "Review"), cx, |app, window, cx| {
                app.run("agents.review", window, cx);
            }))
            .child(small("decline", pick("거절", "Decline"), cx, move |app, window, cx| {
                app.decline_agent_plan(&id, window, cx);
            }));
        Some(bar)
    }
}

/// What to put in the settings of an agent.
pub fn configuration() -> String {
    let program = std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned();
    let mut server = serde_json::json!({ "command": program, "args": [ARGUMENT] });
    // Otherwise the server would look elsewhere.
    if let Some(dir) = std::env::var_os("COMMANDER_DATA_DIR") {
        server["env"] = serde_json::json!({ "COMMANDER_DATA_DIR": dir.to_string_lossy() });
    }
    let all = serde_json::json!({ "mcpServers": { "commander-ai": server } });
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

fn show_record(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let items: Vec<_> = app.agents.relay.record().iter().enumerate().map(|(i, a)| record_item(i, a)).collect();
    if items.is_empty() {
        return app.say(pick("에이전트가 요청한 기록이 없습니다.", "No agent has asked for anything yet."), false, cx);
    }
    app.open_modal(window, cx, |window, cx| {
        let search = move |query: &str| {
            let hit = |item: &&PickItem| query.is_empty() || fuzzy(query, &item.label).is_some();
            items.iter().filter(hit).cloned().collect()
        };
        Picker::new(pick("에이전트 요청 기록", "Requests of agents"), "ai.logSearch", search, |_, _, _, _| (), window, cx)
            .wide(760.)
    });
}

fn record_item(i: usize, a: &Access) -> PickItem {
    let tool = match a.tool.as_str() {
        "list_folder" => pick("폴더 보기", "listed"),
        "search_files" => pick("검색", "searched"),
        "read_document" => pick("본문 읽기", "read"),
        "submit_plan" => pick("계획 제출", "submitted a plan"),
        other => other,
    };
    let hint = if a.refused { format!("{tool}, {}", pick("거부됨", "refused")) } else { tool.to_string() };
    let about = if a.about.is_empty() { pick("연결한 폴더", "the connected folder") } else { &a.about };
    let label = format!("{}  {}  {about}", format_date(Some(a.time_ms)), a.client);
    PickItem { id: i.to_string(), label: label.into(), hint: hint.into() }
}

#[cfg(test)]
mod tests {
    use cmdr_mcp::Submission;
    use cmdr_core::OpKind;

    use super::*;
    use crate::plan::op;

    #[test]
    fn only_plans_that_keep_the_rules_reach_the_person() {
        let dir = tempfile::tempdir().unwrap();
        let root = cmdr_core::canonicalize(dir.path()).unwrap();
        let (folder, data) = (root.join("open"), root.join("data"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a").unwrap();
        std::fs::write(root.join("x.txt"), "x").unwrap();
        let engine = Engine::open(&data).unwrap();
        let relay = Relay::new(&data);
        let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
        let settings = Settings { enabled: true, folder: Some(text(folder.clone())), offline: false };
        relay.set_settings(&settings).unwrap();
        let submit = |operation| {
            let id = uuid::Uuid::new_v4().to_string();
            let submission =
                Submission { id: id.clone(), client: "t".into(), summary: "s".into(), time_ms: 0, operations: vec![operation] };
            relay.submit(&submission).unwrap();
            id
        };
        let good = submit(op(OpKind::Trash, Some(&text(folder.join("a.txt"))), None));
        let outside = submit(op(OpKind::Trash, Some(&text(root.join("x.txt"))), None));
        let pack = submit(op(OpKind::Pack, Some(&text(folder.clone())), Some(text(folder.join("a.zip")))));
        let old = submit(op(OpKind::Trash, Some(&text(folder.join("a.txt"))), None));
        relay.set_state(&old, &State::Running).unwrap();

        let found = look(&relay, &engine, false, &HashSet::new());
        assert!(found.lock.is_some());
        assert_eq!(found.new.iter().map(|w| &w.plan.id).collect::<Vec<_>>(), [&good]);
        assert_eq!(found.new[0].plan.origin, Origin::Mcp);
        assert_eq!(relay.state(&good), Some(State::WaitingForApproval { conflicts: vec![] }));
        assert!(matches!(relay.state(&outside), Some(State::Refused { problems }) if problems[0].starts_with("outside_scope")));
        assert!(matches!(relay.state(&pack), Some(State::Refused { .. })));
        assert_eq!(relay.state(&old), Some(State::Interrupted));
        // Not reported twice, and nothing at all once it is turned off.
        assert!(look(&relay, &engine, true, &HashSet::from([good])).new.is_empty());
        relay.set_settings(&Settings::default()).unwrap();
        assert!(look(&relay, &engine, true, &HashSet::new()).new.is_empty());
    }
}
