//! Multi-rename (MultiRenameDialog.svelte, rename.ts). The dialog only builds a plan; the standard
//! flow previews, checks and runs it.
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use cmdr_ai::rename::{LetterCase, Rule};
use cmdr_core::{Entry, OpKind, Operation};
use gpui::{
    AnyElement, App, Context, Div, DismissEvent, Entity, EventEmitter, FocusHandle, Global,
    KeyDownEvent, MouseButton, Role, Subscription, Task, Window, deferred, div, prelude::*, px,
};
use regex::{Captures, NoExpand, Regex, RegexBuilder};

use serde::{Deserialize, Serialize};

use crate::app::{Commander, Side};
use crate::commands::Command;
use crate::dialogs::prompt::PromptDialog;
use crate::features::rules::problem;
use crate::flow::Submit;
use crate::format::local_day;
use crate::i18n::{pick, t, tf};
use crate::icons::icon;
use crate::paths::{dirname, fold, is_valid_name, join, split_ext};
use crate::plan::{describe, op, user_plan};
use crate::state::rules;
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::list::{ListState, ROW, SCROLLBAR_W, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, checkbox, cut, field};

pub const COMMANDS: &[Command] = &[Command::new("file.multiRename", ("여러 이름 바꾸기", "Multi-rename"), &["Ctrl+M"], open)];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    match Batch::new(app) {
        Ok(batch) => show(app, batch, window, cx),
        Err(problem) => app.say(problem, false, cx),
    }
}

fn show(app: &mut Commander, batch: Rc<Batch>, window: &mut Window, cx: &mut Context<Commander>) {
    let ai = app.ai.enabled;
    app.open_modal(window, cx, |window, cx| MultiRenameDialog::new(batch, ai, window, cx));
}

/// Shows the renames in the other pane. Cancelling there comes back to the dialog.
fn preview(
    app: &mut Commander,
    batch: Rc<Batch>,
    ops: Vec<Operation>,
    names: &[&str],
    window: &mut Window,
    cx: &mut Context<Commander>,
) {
    let plan = user_plan(ops, describe(OpKind::Rename, names, None));
    let side = Some(1 - batch.side);
    let reopen = move |app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>| {
        show(app, batch, window, cx);
    };
    app.submit(plan, Submit { side, on_cancel: Some(Box::new(reopen)), ..Submit::preview() }, window, cx);
}

// ---- the names ----

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum CaseMode {
    Keep,
    Lower,
    Upper,
    Title,
    ExtLower,
}

impl CaseMode {
    const ALL: [Self; 5] = [Self::Keep, Self::Lower, Self::Upper, Self::Title, Self::ExtLower];

    fn label(self) -> String {
        t(match self {
            Self::Keep => "mr.case.keep",
            Self::Lower => "mr.case.lower",
            Self::Upper => "mr.case.upper",
            Self::Title => "mr.case.title",
            Self::ExtLower => "mr.case.extLower",
        })
    }
}

/// Also kept as a preset; see `state/rules.rs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Spec {
    name_mask: String,
    ext_mask: String,
    search: String,
    replace: String,
    regex: bool,
    case_sensitive: bool,
    include_ext: bool,
    case_mode: CaseMode,
    start: i64,
    step: i64,
    digits: i64,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            name_mask: "[N]".into(),
            ext_mask: "[E]".into(),
            search: String::new(),
            replace: String::new(),
            regex: false,
            case_sensitive: false,
            include_ext: false,
            case_mode: CaseMode::Keep,
            start: 1,
            step: 1,
            digits: 1,
        }
    }
}

/// The settings of the last plan, so that backing out of the preview finds them again.
struct LastSpec(Spec);

impl Global for LastSpec {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Problem {
    InvalidName,
    DuplicateTarget,
    TargetExists,
    NoDate,
}

impl Problem {
    fn label(self) -> String {
        t(match self {
            Self::InvalidName => "issue.invalid_name",
            Self::DuplicateTarget => "issue.duplicate_target",
            Self::TargetExists => "issue.target_exists",
            Self::NoDate => "mr.noDate",
        })
    }
}

/// The new name of the item with the same index.
struct Row {
    to: String,
    problem: Option<Problem>,
}

/// JavaScript syntax for the regex crate: \d, \w and \b are ASCII, and a class has no set operators.
fn from_js(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut in_class = false;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('d') => out += "[0-9]",
                Some('D') => out += "[^0-9]",
                Some('w') => out += "[0-9A-Za-z_]",
                Some('W') => out += "[^0-9A-Za-z_]",
                Some('b') if !in_class => out += r"(?-u:\b)",
                next => {
                    out.push('\\');
                    out.extend(next);
                }
            },
            '[' | '&' | '~' if in_class => out.extend(['\\', c]),
            _ => {
                in_class = c == '[' || (in_class && c != ']');
                out.push(c);
            }
        }
    }
    out
}

/// The replacement text of one match, by the rules of JavaScript: "$1", "$<name>", "$&", "$$".
fn expand(template: &str, re: &Regex, found: &Captures, text: &str) -> String {
    let whole = found.get(0).map_or(0..0, |m| m.range());
    let group = |n: usize| found.get(n).map_or("", |m| m.as_str());
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        // "$12" is group 12 if there is one, otherwise group 1 and a "2".
        let number = [2, 1].into_iter().find_map(|len| {
            let digits = rest.get(..len).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?;
            let n = digits.parse().ok().filter(|n| (1..re.captures_len()).contains(n))?;
            Some((n, len))
        });
        let named = rest.strip_prefix('<').and_then(|name| {
            re.capture_names().flatten().next()?;
            name.split_once('>')
        });
        if let Some((n, len)) = number {
            out += group(n);
            rest = &rest[len..];
        } else if let Some((name, after)) = named {
            out += found.name(name).map_or("", |m| m.as_str());
            rest = after;
        } else {
            out += match rest.as_bytes().first() {
                Some(b'&') => &text[whole.clone()],
                Some(b'`') => &text[..whole.start],
                Some(b'\'') => &text[whole.end..],
                Some(b'$') => "$",
                _ => {
                    out.push('$');
                    continue;
                }
            };
            rest = &rest[1..];
        }
    }
    out + rest
}

fn title_case(text: &str) -> String {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[\s_\-.(])(\p{L})").expect("valid"));
    let first = |c: &Captures| format!("{}{}", &c[1], c[2].to_uppercase());
    FIRST.replace_all(&text.to_lowercase(), first).into_owned()
}

/// `taken` has the folded names of everything in the folder. Fails for an invalid regular expression.
fn plan_renames(items: &[Entry], spec: &Spec, taken: &HashSet<String>) -> Result<Vec<Row>, regex::Error> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([NECYMD])\]").expect("valid"));
    let re = if spec.search.is_empty() {
        None
    } else {
        let pattern = if spec.regex { from_js(&spec.search) } else { regex::escape(&spec.search) };
        Some(RegexBuilder::new(&pattern).case_insensitive(!spec.case_sensitive).build()?)
    };
    let sub = |s: String| match &re {
        None => s,
        Some(re) if spec.regex => {
            re.replace_all(&s, |found: &Captures| expand(&spec.replace, re, found, &s)).into_owned()
        }
        Some(re) => re.replace_all(&s, NoExpand(&spec.replace)).into_owned(),
    };
    let width = spec.digits.clamp(1, 20) as usize;

    let mut rows: Vec<Row> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let (base, ext) = split_ext(&item.name, item.is_dir);
        let counter = format!("{:0>width$}", i128::from(spec.start) + i as i128 * i128::from(spec.step));
        let day = item.modified_ms.and_then(local_day);
        let mut dated = true;
        // In one pass, so that a name containing "[C]" stays as it is.
        let mut fill = |mask: &str| {
            let part = |c: &Captures| match (&c[1], day) {
                ("N", _) => base.to_string(),
                ("E", _) => ext.to_string(),
                ("C", _) => counter.clone(),
                ("Y", Some(day)) => format!("{:04}", day.year()),
                ("M", Some(day)) => format!("{:02}", day.month()),
                (_, Some(day)) => format!("{:02}", day.day()),
                (_, None) => {
                    dated = false;
                    String::new()
                }
            };
            PART.replace_all(mask, part).into_owned()
        };
        let mut n = fill(&spec.name_mask);
        let mut e = if item.is_dir { String::new() } else { fill(&spec.ext_mask) };
        if spec.include_ext && !e.is_empty() {
            let full = sub(format!("{n}.{e}"));
            let (base, ext) = split_ext(&full, false);
            (n, e) = (base.to_string(), ext.to_string());
        } else {
            n = sub(n);
        }
        match spec.case_mode {
            CaseMode::Keep => {}
            CaseMode::Lower => n = n.to_lowercase(),
            CaseMode::Upper => n = n.to_uppercase(),
            CaseMode::Title => n = title_case(&n),
            CaseMode::ExtLower => e = e.to_lowercase(),
        }
        rows.push(Row {
            to: if e.is_empty() { n } else { format!("{n}.{e}") },
            problem: (!dated).then_some(Problem::NoDate),
        });
    }

    let from: Vec<String> = items.iter().map(|item| fold(&item.name)).collect();
    let to: Vec<String> = rows.iter().map(|row| fold(&row.to)).collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for key in &to {
        *seen.entry(key).or_default() += 1;
    }
    let by_name: HashMap<&str, usize> = from.iter().enumerate().map(|(i, key)| (key.as_str(), i)).collect();
    for (i, row) in rows.iter_mut().enumerate() {
        let key = to[i].as_str();
        row.problem = if row.problem.is_some() {
            row.problem
        } else if !is_valid_name(&row.to) {
            Some(Problem::InvalidName)
        } else if seen[key] > 1 {
            Some(Problem::DuplicateTarget)
        } else if key != from[i] && taken.contains(key) && !by_name.contains_key(key) {
            // A name held by another item of the batch is fine: that one moves away first, see
            // in_order.
            Some(Problem::TargetExists)
        } else {
            None
        };
    }

    // Names that form a loop (a → b, b → a) would need a temporary name. Targets are unique among
    // rows without a problem, so a walk along them ends, meets an earlier walk or closes a loop.
    let mut walked = vec![false; rows.len()];
    for start in 0..rows.len() {
        let mut walk = Vec::new();
        let mut next = Some(start);
        while let Some(i) = next.filter(|&i| !walked[i] && rows[i].problem.is_none() && to[i] != from[i]) {
            walked[i] = true;
            walk.push(i);
            next = by_name.get(to[i].as_str()).copied();
        }
        if !walk.is_empty() && next == Some(start) {
            for i in walk {
                rows[i].problem = Some(Problem::TargetExists);
            }
        }
    }
    Ok(rows)
}

/// The indexes of the changed rows, ordered so that "1 → 2, 2 → 3" runs from the far end and never
/// meets an occupied name.
fn in_order(items: &[Entry], rows: &[Row]) -> Vec<usize> {
    let changed: Vec<usize> = (0..rows.len()).filter(|&i| changes(&items[i], &rows[i])).collect();
    let mut pending: HashMap<String, usize> = changed.iter().map(|&i| (fold(&items[i].name), i)).collect();
    let mut out = Vec::with_capacity(changed.len());
    for first in changed {
        let from = out.len();
        let mut next = pending.remove(&fold(&items[first].name));
        while let Some(i) = next {
            out.push(i);
            next = pending.remove(&fold(&rows[i].to));
        }
        out[from..].reverse();
    }
    out
}

fn changes(item: &Entry, row: &Row) -> bool {
    row.problem.is_none() && row.to != item.name
}

// ---- the dialog ----

/// What the dialog was opened for.
pub struct Batch {
    dir: String,
    items: Vec<Entry>,
    /// Folded names of everything in the folder.
    taken: HashSet<String>,
    side: Side,
}

impl Batch {
    /// The targets in the active pane. Fails with what is in the way.
    pub fn new(app: &Commander) -> Result<Rc<Self>, String> {
        let items = app.tab().targets();
        let listing = app.tab().listing.as_ref().filter(|_| !items.is_empty()).ok_or_else(|| t("msg.nothing"))?;
        if items.iter().any(|e| dirname(&e.path) != Some(listing.path.as_str())) {
            return Err(t("msg.oneFolder"));
        }
        let taken = listing.entries.iter().map(|e| fold(&e.name)).collect();
        Ok(Rc::new(Self { dir: listing.path.clone(), taken, items, side: app.active }))
    }

    pub fn items(&self) -> &[Entry] {
        &self.items
    }
}

#[derive(Default)]
struct Outcome {
    rows: Vec<Row>,
    changed: usize,
    bad: usize,
    bad_regex: bool,
}

impl Outcome {
    fn new(batch: &Batch, spec: &Spec) -> Self {
        let Ok(rows) = plan_renames(&batch.items, spec, &batch.taken) else {
            let same = |item: &Entry| Row { to: item.name.clone(), problem: None };
            return Self { rows: batch.items.iter().map(same).collect(), bad_regex: true, ..Self::default() };
        };
        let changed = batch.items.iter().zip(&rows).filter(|(item, row)| changes(item, row)).count();
        let bad = rows.iter().filter(|row| row.problem.is_some()).count();
        Self { rows, changed, bad, bad_regex: false }
    }

    fn can_go(&self) -> bool {
        self.changed > 0 && self.bad == 0
    }
}

/// The text fields, in Tab order.
const FIELDS: [&str; 7] =
    ["mr.nameMask", "mr.extMask", "mr.start", "mr.step", "mr.digits", "mr.search", "mr.replace"];
const NUMBERS: Range<usize> = 2..5;
const DIGITS: usize = 4;
const SEARCH: usize = 5;
const NUMBER_W: f32 = 72.;
const GAP: f32 = 12.;

pub struct MultiRenameDialog {
    batch: Rc<Batch>,
    spec: Spec,
    outcome: Rc<Outcome>,
    fields: [Entity<TextInput>; 7],
    case: FocusHandle,
    /// The list of letter cases is open; holds what Escape goes back to.
    case_menu: Option<CaseMode>,
    checks: [FocusHandle; 3],
    /// Preview, cancel, ask the AI, save as a preset.
    buttons: [FocusHandle; 4],
    /// AI is on, so there is a button for it.
    ai: bool,
    /// What the AI says its rule does, and what it cannot do.
    notes: Option<(String, Option<String>)>,
    list: ListState,
    _changed: Vec<Subscription>,
}

impl MultiRenameDialog {
    pub fn new(batch: Rc<Batch>, ai: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spec = cx.try_global::<LastSpec>().map_or_else(Spec::default, |last| last.0.clone());
        let texts = [
            spec.name_mask.clone(),
            spec.ext_mask.clone(),
            spec.start.to_string(),
            spec.step.to_string(),
            spec.digits.to_string(),
            spec.search.clone(),
            spec.replace.clone(),
        ];
        let fields = std::array::from_fn(|i| {
            cx.new(|cx| {
                let mut input = TextInput::new(FIELDS[i], "", window, cx);
                input.set_text(&texts[i], 0..texts[i].len(), cx);
                input
            })
        });
        let changed = fields.iter().map(|input| cx.subscribe(input, |this, _, _: &InputChanged, cx| this.update(cx)));
        Self {
            outcome: Rc::new(Outcome::new(&batch, &spec)),
            batch,
            spec,
            _changed: changed.collect(),
            fields,
            case: cx.focus_handle(),
            case_menu: None,
            checks: std::array::from_fn(|_| cx.focus_handle()),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            ai,
            notes: None,
            list: ListState::new(),
        }
    }

    /// Fills in a preset.
    pub fn with_spec(mut self, spec: Spec, cx: &mut Context<Self>) -> Self {
        self.fill([&spec.name_mask, &spec.ext_mask, &spec.search, &spec.replace], [spec.start, spec.step, spec.digits], cx);
        self.outcome = Rc::new(Outcome::new(&self.batch, &spec));
        self.spec = spec;
        self
    }

    fn fill(&self, [name, ext, search, replace]: [&str; 4], numbers: [i64; 3], cx: &mut Context<Self>) {
        let [start, step, digits] = &numbers.map(|n| n.to_string());
        for (input, text) in self.fields.iter().zip([name, ext, start, step, digits, search, replace]) {
            input.update(cx, |input, cx| input.set_text(text, 0..text.len(), cx));
        }
    }

    fn save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (app, spec) = (Commander::handle(cx), self.spec.clone());
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                let title = pick("이름 변경 프리셋 저장", "Save as a rename preset");
                app.open_modal(window, cx, |window, cx| {
                    PromptDialog::new(title.into(), "rule.name", pick("저장", "Save").into(), window, cx).on_submit(
                        move |name, app, _, cx| {
                            let preset = rules::Rule::new(name, rules::Kind::Rename { spec: spec.clone() });
                            let saved = rules::save(&app.data_dir, preset);
                            if saved.is_ok() {
                                let text = "프리셋을 저장했습니다. \"저장한 규칙\"에서 쓸 수 있습니다.";
                                app.say(pick(text, "Saved. It is among the saved rules."), false, cx);
                            }
                            Task::ready(saved.err().map(|e| problem(&e)))
                        },
                    )
                });
            });
        });
    }

    /// Fills in a rule that a model wrote.
    pub fn apply(&mut self, rule: &Rule, cx: &mut Context<Self>) {
        self.fill([&rule.name_mask, &rule.ext_mask, &rule.search, &rule.replace], [rule.start, rule.step, rule.digits], cx);
        self.spec.regex = rule.regex;
        self.spec.case_sensitive = rule.case_sensitive;
        self.spec.include_ext = rule.include_ext;
        self.spec.case_mode = match rule.letter_case {
            LetterCase::Keep => CaseMode::Keep,
            LetterCase::Lower => CaseMode::Lower,
            LetterCase::Upper => CaseMode::Upper,
            LetterCase::Title => CaseMode::Title,
            LetterCase::ExtLower => CaseMode::ExtLower,
        };
        self.notes = Some((rule.summary.clone(), rule.problem.clone()));
        self.update(cx);
    }

    fn ask_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (app, batch, this) = (Commander::handle(cx), self.batch.clone(), cx.weak_entity());
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| app.ask_rename_rule(batch, this, window, cx));
        });
    }

    fn render_notes(&self) -> Option<Div> {
        let c = theme();
        let (summary, problem) = self.notes.as_ref()?;
        let line = |label: &str, text: &str| div().flex_1().min_w_0().child(format!("{label}: {text}"));
        let notes = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .mb(px(10.))
            .child(line(pick("AI 설명", "AI says"), summary))
            .when_some(problem.as_ref(), |el, text| {
                el.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().mt(px(3.)).child(icon("conflict", 14., c.warn)))
                        .child(line(pick("이 규칙으로 할 수 없는 부분", "Not covered by the rule"), text)),
                )
            });
        Some(notes)
    }

    /// None for a field that is empty or not a whole number.
    fn number(&self, field: usize, cx: &App) -> Option<i64> {
        self.fields[field].read(cx).text().trim().parse().ok()
    }

    /// Reads the fields and works out the new names.
    fn update(&mut self, cx: &mut Context<Self>) {
        let text = |i: usize| self.fields[i].read(cx).text().to_string();
        let number = |i: usize| self.number(i, cx).unwrap_or(0);
        self.spec = Spec {
            name_mask: text(0),
            ext_mask: text(1),
            start: number(2),
            step: number(3),
            digits: number(DIGITS),
            search: text(SEARCH),
            replace: text(6),
            ..self.spec
        };
        self.outcome = Rc::new(Outcome::new(&self.batch, &self.spec));
        cx.notify();
    }

    fn step_number(&mut self, field: usize, by: i64, cx: &mut Context<Self>) {
        let mut n = self.number(field, cx).unwrap_or(0).saturating_add(by);
        if field == DIGITS {
            n = n.clamp(1, 20);
        }
        let text = n.to_string();
        self.fields[field].update(cx, |input, cx| input.set_text(&text, 0..text.len(), cx));
        self.update(cx);
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.outcome.can_go() {
            return;
        }
        let batch = self.batch.clone();
        let order = in_order(&batch.items, &self.outcome.rows);
        let to_op = |&i: &usize| {
            let target = join(&batch.dir, &self.outcome.rows[i].to);
            op(OpKind::Rename, Some(&batch.items[i].path), Some(target))
        };
        let ops: Vec<_> = order.iter().map(to_op).collect();
        cx.set_global(LastSpec(self.spec.clone()));
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                let names: Vec<_> = order.iter().map(|&i| batch.items[i].name.as_str()).collect();
                preview(app, batch.clone(), ops, &names, window, cx);
            });
        });
    }

    fn set_case(&mut self, mode: CaseMode, cx: &mut Context<Self>) {
        self.spec.case_mode = mode;
        self.update(cx);
    }

    /// Keys of the focused letter-case field, like those of a native drop-down list.
    fn case_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let all = CaseMode::ALL;
        let at = all.iter().position(|&mode| mode == self.spec.case_mode).unwrap_or(0);
        let alt = e.keystroke.modifiers.alt;
        match (e.keystroke.key.as_str(), self.case_menu) {
            ("up" | "down", None) if alt => self.case_menu = Some(self.spec.case_mode),
            ("up" | "down", Some(_)) if alt => self.case_menu = None,
            ("up" | "left", _) => self.set_case(all[at.saturating_sub(1)], cx),
            ("down" | "right", _) => self.set_case(all[(at + 1).min(all.len() - 1)], cx),
            ("home", _) => self.set_case(all[0], cx),
            ("end", _) => self.set_case(all[all.len() - 1], cx),
            ("space" | "f4", None) if !e.is_held => self.case_menu = Some(self.spec.case_mode),
            ("space" | "f4" | "enter", Some(_)) if !e.is_held => self.case_menu = None,
            ("escape", Some(before)) => {
                self.case_menu = None;
                self.set_case(before, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn input(&self, i: usize, window: &Window, cx: &App) -> Div {
        let input = &self.fields[i];
        let bad = if i == SEARCH {
            self.outcome.bad_regex
        } else {
            NUMBERS.contains(&i) && !input.read(cx).text().trim().is_empty() && self.number(i, cx).is_none()
        };
        labelled(FIELDS[i], field(input, window, cx).when(bad, |el| el.border_color(theme().bad)))
    }

    fn case_field(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = theme();
        let focused = self.case.is_focused(window);
        if !focused {
            self.case_menu = None;
        }
        let shown = div()
            .id("case")
            .role(Role::ComboBox)
            .aria_label(t("mr.case"))
            .aria_value(self.spec.case_mode.label())
            .track_focus(&self.case)
            .flex()
            .items_center()
            .justify_between()
            .h(px(28.))
            .rounded(px(4.))
            .map(|el| {
                if focused {
                    el.border_2().px(px(8.)).border_color(c.accent)
                } else {
                    el.border_1().px(px(9.)).border_color(c.field_line)
                }
            })
            .child(cut(self.spec.case_mode.label()))
            .child(icon("down", 12., c.dim))
            .on_click(cx.listener(|this, _, _, cx| {
                this.case_menu = Some(this.spec.case_mode);
                cx.notify();
            }));
        let menu = self.case_menu.map(|_| {
            let rows = CaseMode::ALL.into_iter().enumerate().map(|(i, mode)| {
                div()
                    .id(i)
                    .role(Role::ListBoxOption)
                    .aria_label(mode.label())
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .map(|el| if mode == self.spec.case_mode { el.bg(c.cursor) } else { el.hover(|s| s.bg(c.raised)) })
                    .child(cut(mode.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.case_menu = None;
                        this.set_case(mode, cx);
                    }))
            });
            // Covers the field, so a click there is a click on the list.
            let list = div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .bg(c.panel)
                .border_1()
                .border_color(c.accent)
                .rounded(px(4.))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.case_menu = None;
                    cx.notify();
                }))
                .children(rows.collect::<Vec<_>>());
            deferred(list)
        });
        labelled("mr.case", div().relative().child(shown).children(menu))
    }

    fn check_row(&self, cx: &mut Context<Self>) -> Div {
        let [regex, sensitive, ext] = &self.checks;
        let on_regex = cx.listener(|this, _: &Press, _, cx| {
            this.spec.regex ^= true;
            this.update(cx);
        });
        let on_sensitive = cx.listener(|this, _: &Press, _, cx| {
            this.spec.case_sensitive ^= true;
            this.update(cx);
        });
        let on_ext = cx.listener(|this, _: &Press, _, cx| {
            this.spec.include_ext ^= true;
            this.update(cx);
        });
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x(px(18.))
            .gap_y(px(6.))
            .my(px(10.))
            // Enter goes on from here too; only Space ticks a box.
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !e.is_held {
                        this.next(window, cx);
                    }
                }
            }))
            .child(checkbox("regex", t("mr.regex"), self.spec.regex, regex, on_regex))
            .child(checkbox("sensitive", t("mr.caseSensitive"), self.spec.case_sensitive, sensitive, on_sensitive))
            .child(checkbox("ext", t("mr.includeExt"), self.spec.include_ext, ext, on_ext))
            .child(div().ml_auto().text_color(theme().dim).child(t("mr.hint")))
    }

    fn table(&self) -> Div {
        let c = theme();
        let (batch, outcome) = (self.batch.clone(), self.outcome.clone());
        let head = table_row(cut(t("mr.before")), cut(t("mr.after")), cut(t("mr.state")));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(160.))
            .border_1()
            .border_color(c.line)
            .rounded(px(4.))
            .child(
                head.flex_none()
                    .pr(px(10.) + SCROLLBAR_W)
                    .border_b_1()
                    .border_color(c.line)
                    .bg(c.raised)
                    .text_color(c.dim),
            )
            .child(virtual_list("renames", self.outcome.rows.len(), &self.list, move |range, _, _| {
                range.map(|i| name_row(&batch.items[i], &outcome.rows[i])).collect()
            }))
    }
}

/// A caption above a field.
fn labelled(key: &str, el: impl IntoElement) -> Div {
    let label = div().text_color(theme().dim).whitespace_nowrap().child(t(key));
    div().flex().flex_col().min_w_0().gap(px(3.)).child(label).child(el)
}

/// Takes `part` of the width that is left in its row.
fn share(el: Div, part: f32) -> Div {
    el.flex_basis(px(0.)).flex_grow(part)
}

fn table_row(before: Div, after: Div, state: Div) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(GAP))
        .w_full()
        .h(ROW)
        .px(px(10.))
        .child(before.flex_1())
        .child(after.flex_1())
        .child(state.w(px(210.)).flex_none())
}

fn name_row(item: &Entry, row: &Row) -> AnyElement {
    let c = theme();
    let same = row.to == item.name;
    let state = div().flex().items_center().gap(px(5.)).whitespace_nowrap();
    let state = match row.problem {
        Some(problem) => state.child(icon("conflict", 14., c.bad)).child(cut(problem.label())),
        None if same => state.text_color(c.dim).child(t("mr.same")),
        None => state.child(icon("rename", 14., c.text)).child(t("mr.changed")),
    };
    table_row(cut(item.name.clone()), cut(row.to.clone()).when(same, |el| el.text_color(c.dim)), state)
        .when(row.problem.is_some(), |el| el.text_color(c.bad))
        .into_any_element()
}

impl EventEmitter<DismissEvent> for MultiRenameDialog {}

impl Modal for MultiRenameDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.82), ..Frame::new(t("mr.title")).width(900.) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops: Vec<_> = self.fields.iter().map(|input| input.read(cx).focus.clone()).collect();
        stops.push(self.case.clone());
        stops.extend(self.checks.iter().cloned());
        if self.outcome.can_go() {
            stops.push(self.buttons[0].clone());
        }
        stops.push(self.buttons[1].clone());
        if self.ai {
            stops.push(self.buttons[2].clone());
        }
        stops.push(self.buttons[3].clone());
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.case.is_focused(window) {
            return self.case_key(e, cx);
        }
        let Some(at) = self.fields.iter().position(|input| input.read(cx).focus.is_focused(window)) else {
            return false;
        };
        match e.keystroke.key.as_str() {
            "enter" => {
                if !e.is_held {
                    self.next(window, cx);
                }
            }
            "up" if NUMBERS.contains(&at) => self.step_number(at, 1, cx),
            "down" if NUMBERS.contains(&at) => self.step_number(at, -1, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = || div().flex().flex_none().gap(px(GAP));
        let numbers = NUMBERS.map(|i| self.input(i, window, cx).w(px(NUMBER_W)).flex_none());
        let first = row()
            .child(share(self.input(0, window, cx), 2.))
            .child(share(self.input(1, window, cx), 1.4))
            .children(numbers.collect::<Vec<_>>());
        let second = row()
            .child(share(self.input(SEARCH, window, cx), 2.))
            .child(share(self.input(6, window, cx), 1.4))
            .child(self.case_field(window, cx).w(px(3. * NUMBER_W + 2. * GAP)).flex_none());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .children(self.render_notes())
            .child(first)
            .child(second.mt(px(10.)))
            .child(self.check_row(cx))
            .child(self.table())
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let out = &self.outcome;
        let info = if out.bad_regex {
            t("mr.badRegex")
        } else {
            let (n, changed, bad) = (out.rows.len(), out.changed, out.bad);
            tf("mr.summary", &[("n", n.into()), ("changed", changed.into()), ("bad", bad.into())])
        };
        let warn = out.bad > 0 || out.bad_regex;
        let next = cx.listener(|this, _: &Press, window, cx| this.next(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let ask = cx.listener(|this, _: &Press, window, cx| this.ask_ai(window, cx));
        let preset = cx.listener(|this, _: &Press, window, cx| this.save_preset(window, cx));
        let row = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(8.))
            .when(self.ai, |el| {
                let label = pick("AI로 규칙 만들기", "Make a rule with AI");
                el.child(button("ask", label, Kind::Normal, false, &self.buttons[2], ask))
            })
            .child(button("preset", pick("프리셋 저장", "Save preset"), Kind::Normal, out.bad_regex, &self.buttons[3], preset))
            .child(cut(info).flex_1().when(warn, |el| el.text_color(theme().bad)))
            .child(button("next", t("mr.next"), Kind::Primary, !out.can_go(), &self.buttons[0], next))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.buttons[1], cancel));
        Some(row.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::entry;
    use Problem::*;

    fn items(names: &[&str]) -> Vec<Entry> {
        names.iter().map(|name| entry(&format!(r"C:\d\{name}"), false)).collect()
    }

    fn rows(names: &[&str], spec: Spec, siblings: &[&str]) -> Vec<Row> {
        plan_renames(&items(names), &spec, &siblings.iter().map(|s| fold(s)).collect()).unwrap()
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.to.as_str()).collect()
    }

    fn problems(rows: &[Row]) -> Vec<Option<Problem>> {
        rows.iter().map(|r| r.problem).collect()
    }

    fn search(search: &str, replace: &str, regex: bool) -> Spec {
        Spec { search: search.into(), replace: replace.into(), regex, ..Spec::default() }
    }

    fn mask(name_mask: &str) -> Spec {
        Spec { name_mask: name_mask.into(), ..Spec::default() }
    }

    const AB: [&str; 2] = ["a.JPG", "b.JPG"];

    #[test]
    fn masks_and_search() {
        let r = rows(&AB, Spec { digits: 3, case_mode: CaseMode::ExtLower, ..mask("여행_[C]") }, &[]);
        assert_eq!(names(&r), ["여행_001.jpg", "여행_002.jpg"]);
        assert_eq!(problems(&r), [None, None]);
        assert_eq!(names(&rows(&AB, search("^(.)", "$1$1", true), &[])), ["aa.JPG", "bb.JPG"]);
        assert_eq!(names(&rows(&AB, search("a", "$1", false), &[])), ["$1.JPG", "b.JPG"]);
        assert_eq!(names(&rows(&["[C] A.txt"], mask("[N]-[C]"), &[])), ["[C] A-1.txt"]);
        assert!(plan_renames(&items(&AB), &search("(", "", true), &HashSet::new()).is_err());
    }

    #[test]
    fn dates_in_masks() {
        let day = crate::format::day_start(jiff::civil::date(2026, 7, 5)).unwrap();
        let mut all = items(&["a b.txt", "c.txt"]);
        all[0].modified_ms = Some(day);
        all[1].modified_ms = None;
        let spec = Spec { search: " ".into(), replace: "_".into(), ..mask("[Y]-[M]-[D] [N]") };
        let r = plan_renames(&all, &spec, &HashSet::new()).unwrap();
        assert_eq!(r[0].to, "2026-07-05_a_b.txt");
        assert_eq!(problems(&r), [None, Some(NoDate)]);
    }

    #[test]
    fn conflicts() {
        assert_eq!(problems(&rows(&AB, mask("x"), &[])), [Some(DuplicateTarget); 2]);
        let r = rows(&AB, search("a", "c", false), &["a.JPG", "b.JPG", "C.jpg"]);
        assert_eq!(problems(&r), [Some(TargetExists), None]);
        assert_eq!(problems(&rows(&AB, search("a", "?", false), &AB)), [Some(InvalidName), None]);
        // Only the letter case changes: its own name is not in the way.
        let r = rows(&AB, Spec { case_mode: CaseMode::Upper, ..Spec::default() }, &AB);
        assert_eq!((names(&r), problems(&r)), (vec!["A.JPG", "B.JPG"], vec![None, None]));
    }

    #[test]
    fn shifts_run_from_the_far_end_and_swaps_are_refused() {
        let all = ["1", "2", "3"];
        let r = rows(&all, Spec { start: 2, ..mask("[C]") }, &all);
        assert_eq!(problems(&r), [None; 3]);
        let order = in_order(&items(&all), &r);
        assert_eq!(order.iter().map(|&i| r[i].to.as_str()).collect::<Vec<_>>(), ["4", "3", "2"]);
        let r = rows(&all, Spec { start: 3, step: -1, ..mask("[C]") }, &all);
        assert_eq!(problems(&r), [Some(TargetExists), None, Some(TargetExists)]);
    }

    #[test]
    fn letter_case_and_extension() {
        let with = |case_mode| Spec { case_mode, ..Spec::default() };
        let title = rows(&["my_FILE (new) été.TXT"], with(CaseMode::Title), &[]);
        assert_eq!(names(&title), ["My_File (New) Été.TXT"]);
        assert_eq!(names(&rows(&["Ab.TXT"], with(CaseMode::Lower), &[])), ["ab.TXT"]);
        let all = Spec { include_ext: true, ..search("txt", "md", false) };
        assert_eq!(names(&rows(&["txt.TXT"], all.clone(), &[])), ["md.md"]);
        assert_eq!(names(&rows(&["txt.TXT"], Spec { case_sensitive: true, ..all }, &[])), ["md.TXT"]);
        // A folder has no extension.
        let folder = [entry(r"C:\d\v1.2", true)];
        let r = plan_renames(&folder, &mask("[N]_[C]"), &HashSet::new()).unwrap();
        assert_eq!(names(&r), ["v1.2_1"]);
    }

    #[test]
    fn javascript_expressions() {
        let one = |name, from, to| rows(&[name], search(from, to, true), &[])[0].to.clone();
        assert_eq!(one("IMG_12", r"(\d)(\d)", "$2$1a$3$$"), "IMG_21a$3$");
        assert_eq!(one("ab", "(a)", "$10[$&$'$`]"), "a0[ab]b");
        assert_eq!(one("2024-05", r"(?<y>\d+)-(?<m>\d+)", "$<m>.$<y>"), "05.2024");
        assert_eq!(one("ab", "a", "$<x>"), "$<x>b");
        // \w and \d are ASCII there.
        assert_eq!(one("보고서 v2", r"\w+", "x"), "보고서 x");
        assert_eq!(one("a[b", r"[[]", "-"), "a-b");
    }

    /// The order of the operations is right for the engine, which never overwrites.
    #[test]
    fn a_shifted_series_runs_and_is_undone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("files");
        std::fs::create_dir(&dir).unwrap();
        for n in ["1", "2", "3"] {
            std::fs::write(dir.join(n), n).unwrap();
        }
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        let engine = cmdr_core::Engine::open(&tmp.path().join("data")).unwrap();
        // The core lists in directory order, which is not by name on every filesystem.
        let mut items = cmdr_core::list_dir(dir.to_str().unwrap()).unwrap().entries;
        items.sort_by(|a, b| a.name.cmp(&b.name));
        let taken = items.iter().map(|e| fold(&e.name)).collect();
        let rows = plan_renames(&items, &Spec { start: 2, ..mask("[C]") }, &taken).unwrap();
        let to = |i: usize| join(dir.to_str().unwrap(), &rows[i].to);
        let ops = in_order(&items, &rows).into_iter().map(|i| op(OpKind::Rename, Some(&items[i].path), Some(to(i))));
        let plan = user_plan(ops.collect(), String::new());
        let result = engine.execute(&plan, &mut |_| {}).unwrap();
        assert!(result.results.iter().all(|r| r.status == cmdr_core::OpStatus::Done));
        assert_eq!(["1", "2", "3", "4"].map(read), [None, Some("1".into()), Some("2".into()), Some("3".into())]);
        engine.undo(&result.batch_id, &mut |_| {}).unwrap();
        assert_eq!(["1", "2", "3", "4"].map(read), [Some("1".into()), Some("2".into()), Some("3".into()), None]);
    }
}
