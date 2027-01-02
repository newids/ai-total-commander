//! What to ask the AI for, and the sentence.
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent, Role, Subscription, Window,
    div, prelude::*, px,
};

use crate::app::Commander;
use crate::features::ai::Task;
use crate::i18n::{pick, t};
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, field};

type Submit = dyn Fn(Task, &str, &mut Commander, &mut Window, &mut Context<Commander>) -> Result<(), String>;

pub struct AskAiDialog {
    task: Task,
    /// The person can ask for something else.
    free: bool,
    input: Entity<TextInput>,
    problem: Option<String>,
    submit: std::rc::Rc<Submit>,
    tasks: [FocusHandle; 4],
    /// Next, cancel.
    focus: [FocusHandle; 2],
    _changed: Subscription,
}

impl Task {
    fn label(self) -> &'static str {
        match self {
            Self::Tidy => pick("정리 계획", "Tidy-up plan"),
            Self::Select => pick("조건으로 선택", "Selection"),
            Self::Rename => pick("이름 변경 규칙", "Rename rule"),
            Self::Documents => pick("문서 요약·질문", "Documents"),
        }
    }

    fn explain(self) -> &'static str {
        match self {
            Self::Tidy => pick(
                "이름, 크기, 수정한 날짜를 바탕으로 옮기거나 이름을 바꿀 계획을 만듭니다. 파일 내용은 보내지 않습니다. 예: 문서와 사진을 폴더로 나누기",
                "Makes a plan from names, sizes and dates. File contents are not sent. Example: sort documents and pictures into folders",
            ),
            Self::Select => pick(
                "문장을 이름, 크기, 날짜 조건으로 바꿉니다. 요청 문장과 오늘 날짜만 보냅니다. 예: 이번 달에 수정한 10MB 넘는 PDF",
                "Turns a sentence into conditions on name, size and date. Only the sentence and today's date are sent. Example: PDFs over 10 MB changed this month",
            ),
            Self::Rename => pick(
                "선택한 항목에 쓸 이름 변경 규칙을 만듭니다. 항목 이름을 최대 20개까지 예로 보냅니다. 예: 수정한 날짜를 앞에 붙이고 공백은 밑줄로",
                "Makes a rename rule for the selected items. Up to 20 names are sent as examples. Example: put the date first and use _ for spaces",
            ),
            Self::Documents => pick(
                "선택한 문서(최대 10개)의 본문을 보내 요약하거나 질문에 답합니다. 이 컴퓨터 밖으로 보낼 때는 먼저 내용을 보여 줍니다. 예: 세 문서의 차이를 설명해 줘",
                "Sends the text of the selected documents (at most 10) for a summary or an answer. You see it first if it leaves this computer. Example: how do these three differ?",
            ),
        }
    }
}

impl AskAiDialog {
    pub fn new(task: Task, free: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("ai.request", "", window, cx));
        let changed = cx.subscribe(&input, |this, _, _: &InputChanged, cx| {
            this.problem = None;
            cx.notify();
        });
        Self {
            task,
            free,
            input,
            problem: None,
            submit: std::rc::Rc::new(|_, _, _, _, _| Ok(())),
            tasks: std::array::from_fn(|_| cx.focus_handle()),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            _changed: changed,
        }
    }

    /// Gets what is asked for and the sentence. Fails with a problem, which keeps the dialog open.
    pub fn on_submit(
        self,
        submit: impl Fn(Task, &str, &mut Commander, &mut Window, &mut Context<Commander>) -> Result<(), String> + 'static,
    ) -> Self {
        Self { submit: std::rc::Rc::new(submit), ..self }
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.input.read(cx).text().trim().is_empty()
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        let text = self.input.read(cx).text().trim().to_string();
        let (app, submit, task, this) = (Commander::handle(cx), self.submit.clone(), self.task, cx.entity());
        window.defer(cx, move |window, cx| {
            match app.update(cx, |app, cx| submit(task, &text, app, window, cx)) {
                Ok(()) => this.update(cx, |_, cx| cx.emit(DismissEvent)),
                Err(problem) => this.update(cx, |this, cx| {
                    this.problem = Some(problem);
                    cx.notify();
                }),
            }
        });
    }
}

impl EventEmitter<DismissEvent> for AskAiDialog {}

impl Modal for AskAiDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("AI에 요청", "Ask the AI")).width(560.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = vec![self.input.read(cx).focus.clone()];
        if !self.is_empty(cx) {
            stops.push(self.focus[0].clone());
        }
        stops.push(self.focus[1].clone());
        if self.free {
            stops.extend(self.tasks.iter().cloned());
        }
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.key != "enter" {
            return false;
        }
        if !e.is_held {
            self.next(window, cx);
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let tasks = Task::ALL.into_iter().enumerate().map(|(i, task)| {
            let on = self.task == task;
            let kind = if on { Kind::Primary } else { Kind::Normal };
            let choose = cx.listener(move |this, _: &Press, window, cx| {
                this.task = task;
                this.problem = None;
                this.input.read(cx).focus.clone().focus(window, cx);
                cx.notify();
            });
            button(["ask-tidy", "ask-select", "ask-rename", "ask-documents"][i], task.label(), kind, false, &self.tasks[i], choose)
                .role(Role::RadioButton)
                .aria_selected(on)
        });
        let tasks: Vec<_> = tasks.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(self.free, |el| {
                let group = div().id("tasks").role(Role::RadioGroup).aria_label(pick("요청 종류", "Kind of request"));
                el.child(group.flex().flex_wrap().gap(px(6.)).children(tasks))
            })
            .child(div().min_h(px(40.)).text_color(c.dim).child(self.task.explain()))
            .child(div().flex().flex_col().gap(px(4.)).child(t("ai.request")).child(field(&self.input, window, cx)))
            .child(div().min_h(px(18.)).text_color(c.bad).child(self.problem.clone().unwrap_or_default()))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let empty = self.is_empty(cx);
        let next = cx.listener(|this, _: &Press, window, cx| this.next(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("next", pick("다음", "Next"), Kind::Primary, empty, &self.focus[0], next))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.focus[1], cancel));
        Some(row.into_any_element())
    }
}
