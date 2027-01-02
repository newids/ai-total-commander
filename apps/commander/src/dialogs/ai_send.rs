//! Before and while a request goes to a model.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cmdr_ai::Service;
use cmdr_ai::tidy::Job;
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px};

use crate::app::Commander;
use crate::format::{format_size, group};
use crate::i18n::{Lang, lang, pick, t};
use crate::state::ai::{policy, provider_name, reach_text};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

/// Shows exactly what would be sent and to whom. Nothing is sent before the button is pressed.
pub struct ConsentDialog {
    job: Option<Job>,
    service: Service,
    /// Everything that is sent, line by line.
    lines: Vec<String>,
    facts: Vec<(&'static str, String)>,
    /// Send, cancel, policy.
    focus: [FocusHandle; 3],
}

impl ConsentDialog {
    pub fn new(job: Job, service: Service, cx: &mut Context<Self>) -> Self {
        let request = job.request();
        let size = format_size(service.body(&request).to_string().len() as u64);
        let heading = pick("[고정 안내문]", "[fixed instructions]");
        let text = format!("{}\n\n{heading}\n{}", request.content, request.system);
        let to = format!("{} ({}, {})", service.address.host(), provider_name(service.provider), reach_text(service.address.reach));
        let (what, left_out) = match lang() {
            Lang::Ko => (
                format!("요청 문장, 폴더 이름, 항목 {}개의 이름·종류·크기·수정한 날짜", job.len()),
                format!("{}개 (숨긴 항목, 링크, 보호 대상)", job.left_out),
            ),
            Lang::En => (
                format!("the request, folder names, and name, kind, size and date of {} items", job.len()),
                format!("{} (hidden, links, protected)", job.left_out),
            ),
        };
        let facts = vec![
            (pick("받는 곳", "To"), to),
            (pick("모델", "Model"), service.model.clone()),
            (pick("보내는 것", "What"), what),
            (pick("보내지 않는 항목", "Left out"), left_out),
            (pick("크기", "Size"), size),
        ];
        Self {
            lines: text.lines().map(Into::into).collect(),
            job: Some(job),
            service,
            facts,
            focus: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.job.take() else { return };
        cx.emit(DismissEvent);
        let (app, service) = (Commander::handle(cx), self.service.clone());
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| app.send_job(job, service, window, cx));
        });
    }
}

impl EventEmitter<DismissEvent> for ConsentDialog {}

impl Modal for ConsentDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("보낼 내용 확인", "Check what is sent")).width(640.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        let n = if policy(self.service.provider).is_some() { 3 } else { 2 };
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
        let note = if policy(self.service.provider).is_some() {
            pick(
                "파일 내용과 전체 경로는 보내지 않습니다. 보낸 내용의 보관 기간은 제공자의 정책을 따릅니다.",
                "File contents and full paths are not sent. How long it is kept depends on the provider's policy.",
            )
        } else {
            pick(
                "파일 내용과 전체 경로는 보내지 않습니다. 보낸 내용의 보관 기간은 이 서버를 운영하는 곳에 확인하세요.",
                "File contents and full paths are not sent. Ask whoever runs this server how long it is kept.",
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
                    .overflow_y_scroll()
                    .p(px(8.))
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(4.))
                    .bg(c.raised)
                    .text_size(px(12.))
                    .children(self.lines.iter().map(|line| div().min_h(px(16.)).child(line.clone()))),
            )
            .child(div().mt(px(6.)).text_color(c.dim).child(note))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let send = cx.listener(|this, _: &Press, window, cx| this.send(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let link = policy(self.service.provider).map(|url| {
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
    /// Characters received.
    received: Arc<AtomicUsize>,
    since: Instant,
    cancel: FocusHandle,
}

impl WaitDialog {
    pub fn new(service: &Service, received: Arc<AtomicUsize>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let to = format!("{} · {}", service.address.host(), service.model);
        Self { to, received, since: Instant::now(), cancel: cx.focus_handle() }
    }
}

impl EventEmitter<DismissEvent> for WaitDialog {}

impl Modal for WaitDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("AI 응답을 기다리는 중", "Waiting for the AI"))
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
            Lang::Ko => format!("{seconds}초 지남, 받은 글자 {n}자"),
            Lang::En => format!("{seconds} s, {n} characters received"),
        };
        let note = pick(
            "받은 계획은 미리보기로 보여 주며, 실행을 누르기 전에는 파일이 바뀌지 않습니다.",
            "The plan is shown for review. No file changes until you run it.",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(cut(self.to.clone()))
            .child(state)
            .child(div().text_color(theme().dim).child(note))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        Some(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.cancel, cancel).into_any_element())
    }
}
