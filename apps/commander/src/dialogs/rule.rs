//! Editing a tidy-up rule.
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, KeyDownEvent, Role, Subscription, Window,
    div, prelude::*, px,
};

use crate::app::Commander;
use crate::features::rules::problem;
use crate::format::group;
use crate::i18n::{Lang, lang, pick, t};
use crate::icons::icon;
use crate::state::rules::{self, Bad, Draft, Kind as RuleKind, MOST_STEPS, Rule, Step, sort};
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, field};

/// The fields of a step, in Tab order: names, exclude, days, folder.
const LABELS: [&str; 4] = ["rule.names", "rule.exclude", "rule.days", "rule.to"];

struct Row {
    fields: [Entity<TextInput>; 4],
    copy: bool,
    /// Move or copy, remove.
    buttons: [FocusHandle; 2],
    _changed: Vec<Subscription>,
}

pub struct RuleDialog {
    /// The one that is edited.
    id: Option<String>,
    name: Entity<TextInput>,
    rows: Vec<Row>,
    /// What to know about a rule made from a plan.
    notes: Vec<String>,
    /// How many files of the current folder fit, of how many.
    fitting: Result<(usize, usize), (usize, Bad)>,
    problem: Option<String>,
    /// Add a step, save, cancel.
    buttons: [FocusHandle; 3],
    _changed: Subscription,
}

impl RuleDialog {
    pub fn new(rule: Option<(Rule, Vec<Step>)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (rule, steps) = rule.map_or((None, vec![Step::default()]), |(rule, steps)| (Some(rule), steps));
        let text = rule.as_ref().map_or("", |rule| &rule.name);
        let name = cx.new(|cx| {
            let mut input = TextInput::new("rule.name", "", window, cx);
            input.set_text(text, 0..text.len(), cx);
            input
        });
        let changed = cx.subscribe(&name, |this: &mut Self, _, _: &InputChanged, cx| {
            this.problem = None;
            cx.notify();
        });
        let mut this = Self {
            id: rule.map(|rule| rule.id),
            name,
            rows: Vec::new(),
            notes: Vec::new(),
            fitting: Ok((0, 0)),
            problem: None,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _changed: changed,
        };
        for step in &steps {
            this.add(step, window, cx);
        }
        // The app is in the middle of opening this dialog and cannot be read yet.
        cx.spawn(async move |this, cx| this.update(cx, |this, cx| this.update(cx))).detach();
        this
    }

    pub fn from_draft(draft: Draft, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(None, window, cx);
        this.rows.clear();
        for step in &draft.steps {
            this.add(step, window, cx);
        }
        let text = "계획의 이동과 복사에서 조건을 뽑았습니다. 저장하기 전에 확인하고 고치세요.";
        this.notes.push(pick(text, "The conditions come from the moves and copies of the plan. Check them before you save.").into());
        if draft.unsure {
            let text = "확장자가 같은 파일이 여러 폴더로 나뉘어 있어 조건만으로 구별할 수 없는 것이 있습니다. 위에 있는 조건이 먼저 적용됩니다.";
            this.notes.push(pick(text, "Files with the same extension go to several folders, and the conditions cannot tell them apart. The upper condition wins.").into());
        }
        if draft.not_covered > 0 {
            this.notes.push(match lang() {
                Lang::Ko => format!("이름 변경, 삭제 등 규칙에 담지 못한 작업이 {}개 있습니다.", draft.not_covered),
                Lang::En => format!("{} operations, such as renames and deletions, are not part of the rule.", draft.not_covered),
            });
        }
        this
    }

    fn add(&mut self, step: &Step, window: &mut Window, cx: &mut Context<Self>) {
        let texts = [&step.names, &step.exclude, &step.days, &step.to];
        let fields: [Entity<TextInput>; 4] = std::array::from_fn(|i| {
            cx.new(|cx| {
                let mut input = TextInput::new(LABELS[i], "", window, cx);
                input.set_text(texts[i], 0..texts[i].len(), cx);
                input
            })
        });
        let changed = fields.iter().map(|input| cx.subscribe(input, |this, _, _: &InputChanged, cx| this.update(cx)));
        self.rows.push(Row {
            _changed: changed.collect(),
            fields,
            copy: step.copy,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
        });
    }

    fn steps(&self, cx: &App) -> Vec<Step> {
        let text = |input: &Entity<TextInput>| input.read(cx).text().trim().to_string();
        let step = |row: &Row| {
            let [names, exclude, days, to] = &row.fields;
            Step { names: text(names), exclude: text(exclude), days: text(days), copy: row.copy, to: text(to) }
        };
        self.rows.iter().map(step).collect()
    }

    fn update(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let app = Commander::handle(cx);
        let tab = app.read(cx).tab();
        let files = tab.entries().iter().filter(|e| !e.is_dir).count();
        let now = jiff::Timestamp::now().as_millisecond();
        self.fitting = sort(&self.steps(cx), &tab.path, tab.entries(), now).map(|sorted| (sorted.fitting, files));
        cx.notify();
    }

    fn can_save(&self, cx: &App) -> bool {
        self.fitting.is_ok() && !self.name.read(cx).text().trim().is_empty()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name.read(cx).text().trim().is_empty() {
            return self.name.read(cx).focus.clone().focus(window, cx);
        }
        if !self.can_save(cx) {
            return;
        }
        let mut rule = Rule::new(self.name.read(cx).text(), RuleKind::Sort { steps: self.steps(cx) });
        if let Some(id) = &self.id {
            rule.id = id.clone();
        }
        let app = Commander::handle(cx);
        let dir = app.read(cx).data_dir.clone();
        let name = rule.name.clone();
        if let Err(e) = rules::save(&dir, rule) {
            self.problem = Some(problem(&e));
            return cx.notify();
        }
        cx.emit(DismissEvent);
        let text = match lang() {
            Lang::Ko => format!("규칙을 저장했습니다: {name}"),
            Lang::En => format!("Saved the rule: {name}"),
        };
        cx.defer(move |cx| app.update(cx, |app, cx| app.say(text, false, cx)));
    }

    fn render_row(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = theme();
        let row = &self.rows[ix];
        let bad = self.fitting.as_ref().err().filter(|(at, _)| *at == ix).map(|(_, bad)| *bad);
        // Not before anything has been typed.
        let blank = row.fields.iter().all(|input| input.read(cx).text().trim().is_empty());
        let input = |i: usize| {
            let wrong = !blank && matches!((bad, i), (Some(Bad::Empty), 0) | (Some(Bad::Days), 2) | (Some(Bad::To), 3));
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(3.))
                .child(div().text_color(c.dim).whitespace_nowrap().child(t(LABELS[i])))
                .child(field(&row.fields[i], window, cx).when(wrong, |el| el.border_color(c.bad)))
        };
        let flip = cx.listener(move |this, _: &Press, _, cx| {
            this.rows[ix].copy ^= true;
            this.update(cx);
        });
        let remove = cx.listener(move |this, _: &Press, window, cx| {
            if this.rows.len() > 1 {
                this.rows.remove(ix);
                let near = ix.min(this.rows.len() - 1);
                this.rows[near].fields[0].read(cx).focus.clone().focus(window, cx);
                this.update(cx);
            }
        });
        let action = if row.copy { pick("복사", "Copy") } else { pick("이동", "Move") };
        let only = self.rows.len() == 1;
        div()
            .id(("step", ix))
            .role(Role::Group)
            .aria_label(format!("{} {}", pick("조건", "Condition"), ix + 1))
            .flex()
            .flex_none()
            .items_end()
            .gap(px(8.))
            .p(px(8.))
            .border_1()
            .border_color(c.line)
            .rounded(px(4.))
            .child(input(0).flex_basis(px(0.)).flex_grow(2.))
            .child(input(1).flex_basis(px(0.)).flex_grow(1.2))
            .child(input(2).flex_none().w(px(84.)))
            .child(button("action", action, Kind::Normal, false, &row.buttons[0], flip))
            .child(input(3).flex_basis(px(0.)).flex_grow(2.))
            .child(button("remove", pick("제거", "Remove"), Kind::Normal, only, &row.buttons[1], remove))
            .map(|el| div().child(el))
    }
}

impl EventEmitter<DismissEvent> for RuleDialog {}

impl Modal for RuleDialog {
    fn frame(&self, _: &App) -> Frame {
        let title = if self.id.is_some() { pick("정리 규칙 편집", "Edit the rule") } else { pick("새 정리 규칙", "New tidy-up rule") };
        Frame::new(title).width(900.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = vec![self.name.read(cx).focus.clone()];
        for row in &self.rows {
            let [names, exclude, days, to] = row.fields.each_ref().map(|input| input.read(cx).focus.clone());
            stops.extend([names, exclude, days, row.buttons[0].clone(), to]);
            if self.rows.len() > 1 {
                stops.push(row.buttons[1].clone());
            }
        }
        if self.rows.len() < MOST_STEPS {
            stops.push(self.buttons[0].clone());
        }
        if self.can_save(cx) {
            stops.push(self.buttons[1].clone());
        }
        stops.push(self.buttons[2].clone());
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.key != "enter" {
            return false;
        }
        if !e.is_held {
            self.save(window, cx);
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let rows: Vec<_> = (0..self.rows.len()).map(|ix| self.render_row(ix, window, cx)).collect();
        let (text, bad) = match (&self.problem, self.fitting) {
            (Some(problem), _) => (problem.clone(), true),
            (_, Err((i, bad))) => {
                let n = i + 1;
                let (ko, en) = match bad {
                    Bad::Empty => ("이름이나 지난 날짜 중 하나는 입력해야 합니다", "enter a name or an age"),
                    Bad::Days => ("지난 날짜는 0 이상의 숫자로 입력하세요", "the age has to be a number of days"),
                    Bad::To => ("대상 폴더를 확인하세요. 예: 문서, 사진/[Y]-[M]", "check the folder, for example Documents or Pictures/[Y]-[M]"),
                };
                (pick(&format!("조건 {n}: {ko}"), &format!("Condition {n}: {en}")).to_string(), false)
            }
            (_, Ok((n, all))) => {
                let (n, all) = (group(n as u64), group(all as u64));
                let text = match lang() {
                    Lang::Ko => format!("현재 폴더의 파일 {all}개 중 {n}개가 조건에 맞습니다."),
                    Lang::En => format!("{n} of {all} files in the current folder fit."),
                };
                (text, false)
            }
        };
        let notes = self.notes.iter().map(|note| {
            div()
                .flex()
                .gap(px(6.))
                .child(div().mt(px(3.)).child(icon("eye", 14., c.accent)))
                .child(div().flex_1().min_w_0().child(note.clone()))
        });
        let hint = pick(
            "파일마다 맨 먼저 맞는 조건 하나만 적용합니다. 대상 폴더는 현재 폴더를 기준으로 하며 전체 경로도 쓸 수 있습니다. \
             [Y] [M] [D]는 수정한 연·월·일, [E]는 확장자로 바뀝니다.",
            "For each file the first condition that fits counts. The folder is below the current one, or a full path. \
             [Y] [M] [D] become the date modified, [E] the extension.",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(notes)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_color(c.dim).child(t("rule.name")))
                    .child(field(&self.name, window, cx)),
            )
            .children(rows)
            .child(div().text_color(c.dim).child(hint))
            .child(div().id("status").role(Role::Status).min_h(px(18.)).when(bad, |el| el.text_color(c.bad)).child(text))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let add = cx.listener(|this, _: &Press, window, cx| {
            if this.rows.len() < MOST_STEPS {
                this.add(&Step::default(), window, cx);
                if let Some(last) = this.rows.last() {
                    last.fields[0].read(cx).focus.clone().focus(window, cx);
                }
                this.update(cx);
            }
        });
        let save = cx.listener(|this, _: &Press, window, cx| this.save(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let [a, b, c] = &self.buttons;
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .child(button("add", pick("조건 추가", "Add a condition"), Kind::Normal, self.rows.len() >= MOST_STEPS, a, add))
            .child(div().flex_1())
            .child(button("save", pick("저장", "Save"), Kind::Primary, !self.can_save(cx), b, save))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, c, cancel));
        Some(row.into_any_element())
    }
}
