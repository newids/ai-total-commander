use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    Subscription, Task, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::i18n::t;
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, field};

type Submit = Box<dyn Fn(&str, &mut Commander, &mut Window, &mut Context<Commander>) -> Task<Option<String>>>;

/// Asks for one line of text. It stays open while the answer has a problem.
pub struct PromptDialog {
    title: String,
    label: &'static str,
    context: Option<String>,
    ok: String,
    input: Entity<TextInput>,
    problem: Option<String>,
    checking: bool,
    submit: Submit,
    focus: [FocusHandle; 2],
    _changed: Subscription,
}

impl PromptDialog {
    /// `label` is a text key.
    pub fn new(title: String, label: &'static str, ok: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(label, "", window, cx));
        let changed = cx.subscribe(&input, |this, _, _: &InputChanged, cx| {
            this.problem = None;
            cx.notify();
        });
        Self {
            title,
            label,
            context: None,
            ok,
            input,
            problem: None,
            checking: false,
            submit: Box::new(|_, _, _, _| Task::ready(None)),
            focus: [cx.focus_handle(), cx.focus_handle()],
            _changed: changed,
        }
    }

    /// The text to start with, selected.
    pub fn value(self, value: &str, cx: &mut Context<Self>) -> Self {
        self.input.update(cx, |input, cx| input.set_text(value, 0..value.len(), cx));
        self
    }

    /// A line above the field.
    pub fn context(self, context: String) -> Self {
        Self { context: Some(context), ..self }
    }

    /// Gets the text; returns the problem with it, or None to close the dialog.
    pub fn on_submit(
        self,
        submit: impl Fn(&str, &mut Commander, &mut Window, &mut Context<Commander>) -> Task<Option<String>> + 'static,
    ) -> Self {
        Self { submit: Box::new(submit), ..self }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        if text.trim().is_empty() || self.checking {
            return;
        }
        self.checking = true;
        let answer = Commander::handle(cx).update(cx, |app, cx| (self.submit)(&text, app, window, cx));
        cx.spawn_in(window, async move |this, cx| {
            let problem = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.checking = false;
                if problem.is_none() {
                    return cx.emit(DismissEvent);
                }
                this.problem = problem;
                this.input.read(cx).focus.clone().focus(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.input.read(cx).text().trim().is_empty()
    }
}

impl EventEmitter<DismissEvent> for PromptDialog {}

impl Modal for PromptDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(self.title.clone())
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = vec![self.input.read(cx).focus.clone()];
        if !self.is_empty(cx) {
            stops.push(self.focus[0].clone());
        }
        stops.push(self.focus[1].clone());
        stops
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.key != "enter" {
            return false;
        }
        if !e.is_held {
            self.send(window, cx);
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        div()
            .flex()
            .flex_col()
            .when_some(self.context.clone(), |el, context| {
                el.child(div().mb(px(10.)).text_color(c.dim).child(context))
            })
            .child(div().mb(px(4.)).child(t(self.label)))
            .child(field(&self.input, window, cx))
            .child(
                div().mt(px(6.)).min_h(px(18.)).text_color(c.bad).child(self.problem.clone().unwrap_or_default()),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let empty = self.is_empty(cx);
        let ok = cx.listener(|this, _: &Press, window, cx| this.send(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("ok", self.ok.clone(), Kind::Primary, empty, &self.focus[0], ok))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.focus[1], cancel));
        Some(row.into_any_element())
    }
}
