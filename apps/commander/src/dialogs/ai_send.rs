//! Before and while a request goes to a model.
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cmdr_ai::Service;
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px};

use crate::app::Commander;
use crate::features::ai::Ask;
use crate::format::{format_size, group};
use crate::i18n::{Lang, lang, pick, t};
use crate::state::ai::{policy, provider_name, reach_text};
use crate::theme::theme;
use crate::ui::list::{ListState, ROW, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

/// What a person agrees to.
pub struct Consent<'a> {
    pub service: &'a Service,
    pub what: String,
    pub left_out: String,
    pub size: String,
    /// What is sent, line by line.
    pub text: String,
    /// What to know about it, in a sentence.
    pub note: &'static str,
}

type Send = Box<dyn FnOnce(&mut Commander, &mut Window, &mut Context<Commander>)>;

/// Breaks long lines. There may be 200,000 characters, of which only those in sight are laid out.
fn rows(text: &str) -> Rc<Vec<String>> {
    const WIDEST: usize = 84;
    let mut rows = Vec::new();
    for line in text.lines() {
        let (mut row, mut width) = (String::new(), 0);
        for c in line.chars() {
            let wide = if c.is_ascii() { 1 } else { 2 };
            if width + wide > WIDEST {
                rows.push(std::mem::take(&mut row));
                width = 0;
            }
            row.push(if c == '\t' { ' ' } else { c });
            width += wide;
        }
        rows.push(row);
    }
    Rc::new(rows)
}

/// Shows exactly what would be sent and to whom. Nothing is sent before the button is pressed.
pub struct ConsentDialog {
    send: Option<Send>,
    policy: Option<&'static str>,
    note: &'static str,
    /// Short enough for one row each.
    lines: Rc<Vec<String>>,
    list: ListState,
    facts: Vec<(&'static str, String)>,
    /// Send, cancel, policy.
    focus: [FocusHandle; 3],
}

impl ConsentDialog {
    pub fn new(
        consent: Consent,
        send: impl FnOnce(&mut Commander, &mut Window, &mut Context<Commander>) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let service = consent.service;
        let to = format!("{} ({}, {})", service.address.host(), provider_name(service.provider), reach_text(service.address.reach));
        let facts = vec![
            (pick("받는 곳", "To"), to),
            (pick("모델", "Model"), service.model.clone()),
            (pick("보내는 것", "What"), consent.what),
            (pick("보내지 않는 항목", "Left out"), consent.left_out),
            (pick("크기", "Size"), consent.size),
        ];
        Self {
            lines: rows(&consent.text),
            list: ListState::new(),
            policy: policy(service.provider),
            note: consent.note,
            send: Some(Box::new(send)),
            facts,
            focus: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    /// For a request to answer.
    pub fn for_request(ask: Ask, cx: &mut Context<Self>) -> Self {
        let request = ask.work.request();
        let (what, left_out) = ask.work.facts();
        let heading = pick("[고정 안내문]", "[fixed instructions]");
        let service = ask.service.clone();
        let consent = Consent {
            service: &service,
            what,
            left_out,
            size: format_size(service.body(&request).to_string().len() as u64),
            text: format!("{}\n\n{heading}\n{}", request.content, request.system),
            note: ask.work.note(),
        };
        Self::new(consent, move |app, window, cx| app.send(ask, window, cx), cx)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(send) = self.send.take() else { return };
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| send(app, window, cx));
        });
    }
}

impl EventEmitter<DismissEvent> for ConsentDialog {}

impl Modal for ConsentDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("보낼 내용 확인", "Check what is sent")).width(640.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        let n = if self.policy.is_some() { 3 } else { 2 };
        self.focus[..n].to_vec()
    }

    /// Cancel, so that Enter pressed by habit sends nothing.
    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.focus[1].clone())
    }

    fn body(&mut self, window: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let facts = self.facts.iter().map(|(name, value)| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_none().w(px(120.)).text_color(c.dim).child(*name))
                .child(div().flex_1().min_w_0().child(value.clone()))
        });
        let note = if self.policy.is_some() {
            pick(
                "보낸 내용의 보관 기간은 제공자의 정책을 따릅니다.",
                "How long it is kept depends on the provider's policy.",
            )
        } else {
            pick(
                "보낸 내용의 보관 기간은 이 서버를 운영하는 곳에 확인하세요.",
                "Ask whoever runs this server how long it is kept.",
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(facts)
            .child(
                div()
                    .id("ai-content")
                    .mt(px(8.))
                    .h(px(220.).min(window.viewport_size().height * 0.3))
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(4.))
                    .bg(c.raised)
                    .text_size(px(12.))
                    .child(virtual_list("ai-lines", self.lines.len(), &self.list, {
                        let lines = self.lines.clone();
                        move |range, _, _| range.map(|i| cut(lines[i].clone()).h(ROW).into_any_element()).collect()
                    })),
            )
            .child(div().mt(px(6.)).text_color(c.dim).child(format!("{} {note}", self.note)))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let send = cx.listener(|this, _: &Press, window, cx| this.send(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let link = self.policy.map(|url| {
            let label = pick("제공자의 개인정보 정책", "Provider's privacy policy");
            button("policy", label, Kind::Normal, false, &self.focus[2], move |_, _, cx| cx.open_url(url))
        });
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .children(link)
            .child(div().flex_1())
            .child(button("send", pick("보내기", "Send"), Kind::Primary, false, &self.focus[0], send))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.focus[1], cancel));
        Some(row.into_any_element())
    }
}

/// Shown until the answer is there. Closing it cancels the request.
pub struct WaitDialog {
    to: String,
    /// What happens with the answer.
    outcome: &'static str,
    /// Characters received.
    received: Arc<AtomicUsize>,
    /// Not a request but the documents for one are on the way: that many.
    reading: Option<usize>,
    since: Instant,
    cancel: FocusHandle,
}

impl WaitDialog {
    pub fn new(service: &Service, outcome: &'static str, received: Arc<AtomicUsize>, cx: &mut Context<Self>) -> Self {
        Self::tick(cx);
        let to = format!("{} · {}", service.address.host(), service.model);
        Self { to, outcome, received, reading: None, since: Instant::now(), cancel: cx.focus_handle() }
    }

    /// While documents are read, before anything is sent.
    pub fn reading(documents: usize, done: Arc<AtomicUsize>, cx: &mut Context<Self>) -> Self {
        Self::tick(cx);
        Self {
            to: pick("문서의 글을 읽고 있습니다. 아직 아무것도 보내지 않았습니다.", "Reading the documents. Nothing has been sent yet.").into(),
            outcome: pick("PDF는 시간이 걸릴 수 있습니다.", "A PDF may take a while."),
            received: done,
            reading: Some(documents),
            since: Instant::now(),
            cancel: cx.focus_handle(),
        }
    }

    fn tick(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl EventEmitter<DismissEvent> for WaitDialog {}

impl Modal for WaitDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(match self.reading {
            Some(_) => pick("문서를 읽는 중", "Reading documents"),
            None => pick("AI 응답을 기다리는 중", "Waiting for the AI"),
        })
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        vec![self.cancel.clone()]
    }

    /// The dialog may appear on its own, so a key meant for something else must not cancel.
    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        None
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let (seconds, n) = (self.since.elapsed().as_secs(), group(self.received.load(Ordering::Relaxed) as u64));
        let state = match lang() {
            Lang::Ko if self.reading.is_some() => format!("{seconds}초 지남, 문서 {}개 중 {n}개 읽음", self.reading.unwrap_or(0)),
            Lang::En if self.reading.is_some() => format!("{seconds} s, {n} of {} documents read", self.reading.unwrap_or(0)),
            Lang::Ko => format!("{seconds}초 지남, 받은 글자 {n}자"),
            Lang::En => format!("{seconds} s, {n} characters received"),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(cut(self.to.clone()))
            .child(state)
            .child(div().text_color(theme().dim).child(self.outcome))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        Some(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.cancel, cancel).into_any_element())
    }
}
