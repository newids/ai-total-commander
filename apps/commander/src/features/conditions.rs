//! Selecting by conditions, or showing only what fits them. Works without AI; a request to a model
//! only fills in the fields.
use cmdr_ai::select::Conditions;
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription, Window, div,
    prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::format::group;
use crate::i18n::{Lang, lang, pick, t, tf};
use crate::icons::icon;
use crate::state::conditions::{EXCLUDE, FROM, Filter, MAX, MIN, NAMES, TO, Typed};
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, checkbox, cut, field};

pub const COMMANDS: &[Command] =
    &[Command::new("select.conditions", ("조건으로 선택", "Select by conditions"), &[], |app, w, cx| {
        let typed = app.tab().only().map(|f| f.typed().clone()).unwrap_or_default();
        app.open_modal(w, cx, |window, cx| ConditionsDialog::new(typed, None, window, cx));
    })];

const FIELDS: [&str; 6] = ["cond.names", "cond.exclude", "cond.min", "cond.max", "cond.from", "cond.to"];
/// Names listed as a sample.
const SHOWN: usize = 6;

const SELECT: usize = 0;
const ONLY: usize = 1;
const CANCEL: usize = 2;

struct ConditionsDialog {
    typed: Typed,
    filter: Result<Filter, usize>,
    /// The first names that fit, and how many of how many do.
    hits: (Vec<String>, usize, usize),
    /// What the model could not turn into conditions.
    unsupported: Option<String>,
    from_ai: bool,
    fields: [Entity<TextInput>; 6],
    checks: [FocusHandle; 2],
    buttons: [FocusHandle; 3],
    _changed: Vec<Subscription>,
}

impl Commander {
    /// Shows the conditions a model made of a request.
    pub fn show_conditions(&mut self, conditions: &Conditions, window: &mut Window, cx: &mut Context<Self>) {
        let typed = Typed::from(conditions);
        let unsupported = conditions.unsupported.clone();
        self.open_modal(window, cx, |window, cx| ConditionsDialog::new(typed, Some(unsupported), window, cx));
    }

    fn use_conditions(&mut self, filter: Filter, only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let tab = self.tab_mut();
        // What was selected before may be hidden now, and would still be copied or deleted.
        tab.clear_selection();
        tab.set_filter("");
        if only {
            tab.show_only(Some(filter));
        } else {
            tab.show_only(None);
            tab.select(true, |e| filter.fits(e));
            let first = tab.visible().position(|e| filter.fits(e));
            if let Some(at) = first {
                tab.move_to((at + usize::from(tab.has_up())) as isize);
            }
            let n = tab.selection().0;
            self.say(tf("msg.selected", &[("n", n.into())]), false, cx);
        }
        self.sync_filter(side, cx);
        self.focus_main(window, cx);
        cx.notify();
    }
}

impl ConditionsDialog {
    /// `ai` is there if a model filled it in, with what it could not express.
    fn new(typed: Typed, ai: Option<Option<String>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields: [Entity<TextInput>; 6] = std::array::from_fn(|i| {
            cx.new(|cx| {
                let mut input = TextInput::new(FIELDS[i], "", window, cx);
                input.set_text(&typed.texts[i], 0..typed.texts[i].len(), cx);
                input
            })
        });
        let changed = fields.iter().map(|input| cx.subscribe(input, |this, _, _: &InputChanged, cx| this.update(cx)));
        let this = Self {
            filter: typed.read(),
            hits: Default::default(),
            typed,
            from_ai: ai.is_some(),
            unsupported: ai.flatten(),
            _changed: changed.collect(),
            fields,
            checks: std::array::from_fn(|_| cx.focus_handle()),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
        };
        // The app is in the middle of opening this dialog and cannot be read yet.
        cx.spawn(async move |this, cx| this.update(cx, |this, cx| this.update(cx))).detach();
        this
    }

    fn update(&mut self, cx: &mut Context<Self>) {
        for (text, input) in self.typed.texts.iter_mut().zip(&self.fields) {
            *text = input.read(cx).text().to_string();
        }
        self.filter = self.typed.read();
        let app = Commander::handle(cx);
        let tab = app.read(cx).tab();
        let hits: Vec<_> = match &self.filter {
            Ok(filter) => tab.entries().iter().filter(|e| filter.fits(e)).collect(),
            Err(_) => Vec::new(),
        };
        self.hits = (hits.iter().take(SHOWN).map(|e| e.name.clone()).collect(), hits.len(), tab.entries().len());
        cx.notify();
    }

    fn can_go(&self) -> bool {
        self.filter.as_ref().is_ok_and(|f| !f.is_empty()) && self.hits.1 > 0
    }

    fn go(&mut self, only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(filter) = self.filter.clone() else { return };
        if !self.can_go() {
            return;
        }
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| app.use_conditions(filter, only, window, cx));
        });
    }

    fn input(&self, at: usize, window: &Window, cx: &App) -> Div {
        let bad = self.filter.as_ref().err() == Some(&at);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(div().text_color(theme().dim).child(t(FIELDS[at])))
            .child(field(&self.fields[at], window, cx).when(bad, |el| el.border_color(theme().bad)))
    }
}

impl EventEmitter<DismissEvent> for ConditionsDialog {}

impl Modal for ConditionsDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("조건으로 선택", "Select by conditions")).width(600.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops: Vec<_> = self.fields.iter().map(|input| input.read(cx).focus.clone()).collect();
        stops.extend(self.checks.iter().cloned());
        if self.can_go() {
            stops.extend([self.buttons[SELECT].clone(), self.buttons[ONLY].clone()]);
        }
        stops.push(self.buttons[CANCEL].clone());
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.key != "enter" {
            return false;
        }
        if !e.is_held {
            self.go(false, window, cx);
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let row = |a: Div, b: Div| div().flex().gap(px(12.)).child(a).child(b);
        let files = cx.listener(|this, _: &Press, _, cx| {
            this.typed.files ^= true;
            this.update(cx);
        });
        let folders = cx.listener(|this, _: &Press, _, cx| {
            this.typed.folders ^= true;
            this.update(cx);
        });
        let (names, n, total) = &self.hits;
        let result = match &self.filter {
            Err(MIN | MAX) => pick("크기를 읽을 수 없습니다. 예: 500 KB, 10 MB, 1.5 GB", "Not a size. Examples: 500 KB, 10 MB, 1.5 GB").to_string(),
            Err(_) => pick("날짜를 읽을 수 없습니다. 예: 2026-12-31", "Not a date. Example: 2026-12-31").to_string(),
            Ok(f) if f.is_empty() => pick("조건을 하나 이상 입력하세요.", "Enter at least one condition.").to_string(),
            Ok(_) => match lang() {
                Lang::Ko => format!("항목 {}개 중 {}개가 조건에 맞습니다.", group(*total as u64), group(*n as u64)),
                Lang::En => format!("{} of {} items fit.", group(*n as u64), group(*total as u64)),
            },
        };
        let usable = self.filter.as_ref().is_ok_and(|f| !f.is_empty());
        let names = if usable { names.join(", ") } else { String::new() };
        let more = usable && *n > SHOWN;
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(self.from_ai, |el| {
                let text = pick(
                    "AI가 요청을 아래 조건으로 바꿨습니다. 고친 뒤 적용할 수 있습니다.",
                    "The AI turned the request into these conditions. You can change them before you use them.",
                );
                el.child(div().text_color(c.dim).child(text))
            })
            .when_some(self.unsupported.clone(), |el, text| {
                let label = pick("조건으로 나타낼 수 없는 부분", "Not covered by conditions");
                el.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().mt(px(3.)).child(icon("conflict", 14., c.warn)))
                        .child(div().flex_1().min_w_0().child(format!("{label}: {text}"))),
                )
            })
            .child(row(self.input(NAMES, window, cx), self.input(EXCLUDE, window, cx)))
            .child(row(self.input(MIN, window, cx), self.input(MAX, window, cx)))
            .child(row(self.input(FROM, window, cx), self.input(TO, window, cx)))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(checkbox("files", pick("파일", "Files"), self.typed.files, &self.checks[0], files))
                    .child(checkbox("folders", pick("폴더", "Folders"), self.typed.folders, &self.checks[1], folders)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_h(px(44.))
                    .child(div().when(self.filter.is_err(), |el| el.text_color(c.bad)).child(result))
                    .child(cut(if more { format!("{names}, …") } else { names }).text_color(c.dim)),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let off = !self.can_go();
        let select = cx.listener(|this, _: &Press, window, cx| this.go(false, window, cx));
        let only = cx.listener(|this, _: &Press, window, cx| this.go(true, window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let [a, b, c] = &self.buttons;
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("select", pick("선택", "Select"), Kind::Primary, off, a, select))
            .child(button("only", pick("맞는 항목만 표시", "Show only these"), Kind::Normal, off, b, only))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, c, cancel));
        Some(row.into_any_element())
    }
}
