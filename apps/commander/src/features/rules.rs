//! Rules and rename presets: see `state/rules.rs`. Running one only makes a plan, which goes through
//! the preview.
use cmdr_core::{OpKind, Plan};
use gpui::{Context, Window};

use crate::app::Commander;
use crate::commands::Command;
use crate::dialogs::rule::RuleDialog;
use crate::dialogs::rules::RulesDialog;
use crate::features::multi_rename::{Batch, MultiRenameDialog};
use crate::flow::Submit;
use crate::i18n::{Lang, lang, pick, t};
use crate::paths::dirname;
use crate::plan::user_plan;
use crate::state::rules::{self, Kind, Rule, Step, sort};

pub const COMMANDS: &[Command] = &[
    Command::new("rules.show", ("저장한 규칙", "Saved rules"), &[], |app, w, cx| {
        match rules::load(&app.data_dir) {
            Ok(rules) => drop(app.open_modal(w, cx, |_, cx| RulesDialog::new(rules, cx))),
            Err(e) => app.say(problem(&e), true, cx),
        }
    }),
    Command::new("rules.new", ("새 정리 규칙", "New tidy-up rule"), &[], |app, w, cx| {
        app.edit_rule(None, w, cx);
    }),
    Command::new("rules.fromPlan", ("계획을 규칙으로 저장", "Save the plan as a rule"), &[], |app, w, cx| {
        app.rule_from_plan(w, cx);
    })
    .safe(),
];

/// A message for a file that cannot be read or written.
pub fn problem(e: &std::io::Error) -> String {
    format!("{} (rules.json): {e}", pick("규칙 파일을 사용할 수 없습니다", "The file with the rules cannot be used"))
}

pub fn has_steps(plan: &Plan) -> bool {
    plan.operations.iter().any(|o| matches!(o.kind, OpKind::Move | OpKind::Copy))
}

impl Commander {
    /// So that a rule can be made after the plan has run too.
    pub fn keep_for_rule(&mut self, plan: &Plan) {
        if has_steps(plan) {
            self.last_plan = Some(plan.clone());
        }
    }

    fn rule_from_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.preview.as_ref().map(|p| Plan { operations: p.included(), ..p.plan.clone() });
        let Some(plan) = shown.as_ref().or(self.last_plan.as_ref()).filter(|plan| has_steps(plan)) else {
            let text = "규칙으로 저장할 이동·복사 계획이 없습니다.";
            return self.say(pick(text, "There is no plan with moves or copies to make a rule of."), false, cx);
        };
        let draft = rules::from_plan(plan);
        if draft.steps.is_empty() {
            let text = "이 계획은 규칙으로 나타낼 수 없습니다.";
            return self.say(pick(text, "This plan cannot be expressed as a rule."), false, cx);
        }
        self.open_modal(window, cx, |window, cx| RuleDialog::from_draft(draft, window, cx));
    }

    /// None for a new one.
    pub fn edit_rule(&mut self, rule: Option<(Rule, Vec<Step>)>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(window, cx, |window, cx| RuleDialog::new(rule, window, cx));
    }

    /// Shows what a rule would do with the selected items, or with everything shown in the folder.
    pub fn run_rule(&mut self, rule: &Rule, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab().archive().is_some() {
            return self.refuse_in_archive(cx);
        }
        match &rule.kind {
            Kind::Rename { spec } => match Batch::new(self) {
                Ok(batch) => {
                    let (ai, spec) = (self.ai.enabled, spec.clone());
                    self.open_modal(window, cx, |window, cx| {
                        MultiRenameDialog::new(batch, ai, window, cx).with_spec(spec, cx)
                    });
                }
                Err(problem) => self.say(problem, false, cx),
            },
            Kind::Sort { steps } => {
                let tab = self.tab();
                let Some(folder) = tab.listing.as_ref().map(|l| l.path.clone()) else {
                    return self.say(t("msg.nothing"), false, cx);
                };
                let mut items = if tab.selection().0 > 0 { tab.targets() } else { tab.visible().cloned().collect() };
                // Items of opened subfolders are not items of this one.
                items.retain(|e| dirname(&e.path) == Some(folder.as_str()));
                let now = jiff::Timestamp::now().as_millisecond();
                let sorted = match sort(steps, &folder, &items, now) {
                    Ok(sorted) => sorted,
                    Err((i, _)) => {
                        let text = pick(
                            &format!("규칙의 {}번째 조건을 사용할 수 없습니다. 규칙을 편집하세요.", i + 1),
                            &format!("Condition {} of the rule cannot be used. Edit the rule.", i + 1),
                        )
                        .to_string();
                        return self.say(text, true, cx);
                    }
                };
                if sorted.operations.is_empty() {
                    let text = "규칙의 조건에 맞는 파일이 없습니다.";
                    return self.say(pick(text, "No file fits the conditions of the rule."), false, cx);
                }
                let note = (sorted.placeless > 0).then(|| match lang() {
                    Lang::Ko => format!("날짜를 알 수 없어 제외한 파일: {}개", sorted.placeless),
                    Lang::En => format!("Files left out because they have no date: {}", sorted.placeless),
                });
                let plan = user_plan(sorted.operations, format!("{}: {}", pick("규칙", "Rule"), rule.name));
                self.submit(plan, Submit { note, ..Submit::preview() }, window, cx);
            }
        }
    }
}
