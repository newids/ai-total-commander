//! The list of saved rules.
use gpui::{
    AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Role, Window, div,
    prelude::*, px,
};

use crate::app::Commander;
use crate::features::rules::problem;
use crate::i18n::{Lang, lang, pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::state::rules::{self, Kind as RuleKind, Rule};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

const RUN: usize = 0;
const EDIT: usize = 1;
const REMOVE: usize = 2;
const NEW: usize = 3;
const CLOSE: usize = 4;

pub struct RulesDialog {
    rules: Vec<Rule>,
    index: usize,
    problem: Option<String>,
    list: FocusHandle,
    buttons: [FocusHandle; 5],
}

impl RulesDialog {
    pub fn new(rules: Vec<Rule>, cx: &mut Context<Self>) -> Self {
        Self {
            rules,
            index: 0,
            problem: None,
            list: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    fn selected(&self) -> Option<&Rule> {
        self.rules.get(self.index)
    }

    fn can_edit(&self) -> bool {
        self.selected().is_some_and(|rule| matches!(rule.kind, RuleKind::Sort { .. }))
    }

    /// Closes and goes on in the app.
    fn leave(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Commander, &mut Window, &mut Context<Commander>) + 'static,
    ) {
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| then(app, window, cx)));
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rule) = self.selected().cloned() {
            self.leave(window, cx, move |app, window, cx| app.run_rule(&rule, window, cx));
        }
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.selected().cloned() else { return };
        if let RuleKind::Sort { steps } = rule.kind.clone() {
            self.leave(window, cx, move |app, window, cx| app.edit_rule(Some((rule, steps)), window, cx));
        }
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.selected().cloned() else { return };
        self.list.focus(window, cx);
        let (app, this) = (Commander::handle(cx), cx.entity());
        window.defer(cx, move |window, cx| {
            let (title, ok) = (pick("규칙 삭제", "Delete the rule"), pick("삭제", "Delete"));
            let text = match lang() {
                Lang::Ko => format!("{}\n\n규칙만 지웁니다. 파일은 바뀌지 않습니다.", rule.name),
                Lang::En => format!("{}\n\nOnly the rule is deleted. No file changes.", rule.name),
            };
            let (answer, dir) = app.update(cx, |app, cx| {
                (app.ask(title.into(), text, ok.into(), window, cx), app.data_dir.clone())
            });
            cx.spawn(async move |cx| {
                if answer.await.is_err() {
                    return;
                }
                this.update(cx, |this, cx| {
                    let done = rules::load(&dir).and_then(|mut all| {
                        all.retain(|r| r.id != rule.id);
                        rules::store(&dir, &all)?;
                        Ok(all)
                    });
                    match done {
                        Ok(all) => this.rules = all,
                        Err(e) => this.problem = Some(problem(&e)),
                    }
                    this.index = this.index.min(this.rules.len().saturating_sub(1));
                    cx.notify();
                });
            })
            .detach();
        });
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        self.index = index.clamp(0, self.rules.len().saturating_sub(1) as isize) as usize;
        cx.notify();
    }
}

fn hint(rule: &Rule) -> String {
    match &rule.kind {
        RuleKind::Rename { .. } => pick("이름 변경 프리셋", "Rename preset").into(),
        RuleKind::Sort { steps } => {
            let steps: Vec<_> = steps.iter().map(|s| format!("{} → {}", s.describe(), s.to)).collect();
            format!("{}: {}", pick("정리 규칙", "Tidy-up rule"), steps.join(" | "))
        }
    }
}

impl EventEmitter<DismissEvent> for RulesDialog {}

impl Modal for RulesDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("저장한 규칙", "Saved rules")).width(640.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        let any = self.selected().is_some();
        let mut stops = Vec::new();
        if any {
            stops.extend([self.list.clone(), self.buttons[RUN].clone()]);
        }
        if self.can_edit() {
            stops.push(self.buttons[EDIT].clone());
        }
        if any {
            stops.push(self.buttons[REMOVE].clone());
        }
        stops.extend([self.buttons[NEW].clone(), self.buttons[CLOSE].clone()]);
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.list.is_focused(window) {
            return false;
        }
        let here = self.index as isize;
        match chord_of(e).as_str() {
            "Up" => self.move_to(here - 1, cx),
            "Down" => self.move_to(here + 1, cx),
            "Home" => self.move_to(0, cx),
            "End" => self.move_to(isize::MAX, cx),
            "Delete" if !e.is_held => self.remove(window, cx),
            "Enter" if !e.is_held => self.run(window, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.list.is_focused(window);
        let rows = self.rules.iter().enumerate().map(|(ix, rule)| {
            let press = cx.listener(move |this, _, window, cx| {
                this.move_to(ix as isize, cx);
                this.list.focus(window, cx);
                window.prevent_default();
            });
            let name = if matches!(rule.kind, RuleKind::Rename { .. }) { "rename" } else { "move" };
            div()
                .id(("rule", ix))
                .role(Role::ListItem)
                .aria_label(rule.name.clone())
                .flex()
                .flex_col()
                .flex_none()
                .px(px(8.))
                .py(px(4.))
                .when(ix == self.index, |el| el.bg(c.cursor))
                .on_mouse_down(MouseButton::Left, press)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(icon(name, 14., c.accent))
                        .child(cut(rule.name.clone())),
                )
                .child(cut(hint(rule)).pl(px(20.)).text_color(c.dim))
        });
        let rows: Vec<_> = rows.collect();
        let intro = pick(
            "규칙은 AI 없이 실행하며, 실행하기 전에 항상 변경될 내용을 미리 보여 줍니다. 선택한 항목에 적용하고, 선택이 없으면 현재 폴더의 파일 전체에 적용합니다.",
            "Rules run without AI and always show first what would change. They apply to the selected items, or to all files of the current folder.",
        );
        let none = pick(
            "저장한 규칙이 없습니다. 새 규칙을 만들거나, 계획 미리보기에서 \"규칙으로 저장\"을 누르세요.",
            "No rules yet. Make a new one, or press \"Save as rule\" in the preview of a plan.",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_color(c.dim).child(intro))
            .child(
                div()
                    .id("rules")
                    .role(Role::List)
                    .aria_label(pick("규칙", "Rules"))
                    .track_focus(&self.list)
                    .flex()
                    .flex_col()
                    .h(px(240.).min(window.viewport_size().height * 0.4))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(if focused { c.accent } else { c.line })
                    .rounded(px(4.))
                    .when(self.rules.is_empty(), |el| el.child(div().p(px(10.)).text_color(c.dim).child(none)))
                    .children(rows),
            )
            .children(self.problem.clone().map(|text| div().text_color(c.bad).child(text)))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let none = self.selected().is_none();
        let run = cx.listener(|this, _: &Press, window, cx| this.run(window, cx));
        let edit = cx.listener(|this, _: &Press, window, cx| this.edit(window, cx));
        let remove = cx.listener(|this, _: &Press, window, cx| this.remove(window, cx));
        let new = cx.listener(|this, _: &Press, window, cx| this.leave(window, cx, |app, window, cx| app.edit_rule(None, window, cx)));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let b = &self.buttons;
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .child(button("run", pick("실행 미리보기", "Preview"), Kind::Primary, none, &b[RUN], run))
            .child(button("edit", pick("편집", "Edit"), Kind::Normal, !self.can_edit(), &b[EDIT], edit))
            .child(button("remove", pick("삭제", "Delete"), Kind::Normal, none, &b[REMOVE], remove))
            .child(div().flex_1())
            .child(button("new", pick("새 규칙", "New rule"), Kind::Normal, false, &b[NEW], new))
            .child(button("close", t("btn.close"), Kind::Normal, false, &b[CLOSE], close));
        Some(row.into_any_element())
    }
}
