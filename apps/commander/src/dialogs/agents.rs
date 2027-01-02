//! Connecting a folder for AI agents of other programs.
use gpui::{
    AnyElement, App, ClipboardItem, Context, DismissEvent, EventEmitter, FocusHandle, Role, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::features::agents::configuration;
use crate::i18n::{pick, t};
use crate::icons::icon;
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

const CONNECT: usize = 0;
const DISCONNECT: usize = 1;
const COPY: usize = 2;
const CLOSE: usize = 3;

pub struct AgentsDialog {
    /// Of the file list, offered to be connected.
    current: String,
    refusal: Option<String>,
    configuration: String,
    status: (String, bool),
    buttons: [FocusHandle; 4],
}

impl AgentsDialog {
    pub fn new(current: String, cx: &mut Context<Self>) -> Self {
        // The app cannot be read while it opens this.
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| {
                this.refusal = Commander::handle(cx).read(cx).agent_refusal(&this.current);
                cx.notify();
            })
        })
        .detach();
        Self {
            current,
            refusal: None,
            configuration: configuration(),
            status: Default::default(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    fn connected(&self, cx: &App) -> Option<String> {
        let settings = &Commander::handle(cx).read(cx).agents.settings;
        settings.folder.clone().filter(|_| settings.enabled)
    }

    fn can_connect(&self, cx: &App) -> bool {
        self.refusal.is_none() && self.connected(cx).as_ref() != Some(&self.current)
    }

    fn change(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let on = folder.is_some();
        let done = Commander::handle(cx).update(cx, |app, cx| app.connect_agents(folder, cx));
        self.status = match done {
            Err(e) => (e, true),
            Ok(()) if on => (pick("폴더를 연결했습니다.", "Connected.").into(), false),
            Ok(()) => (pick("연결을 해제했습니다. 에이전트는 더 이상 파일을 읽을 수 없습니다.", "Disconnected. Agents can read nothing any more.").into(), false),
        };
        // The button that was pressed may be disabled now.
        self.buttons[if on { COPY } else { CLOSE }].focus(window, cx);
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for AgentsDialog {}

impl Modal for AgentsDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("AI 에이전트 연결 (MCP)", "Connect AI agents (MCP)")).width(660.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let usable = [self.can_connect(cx), self.connected(cx).is_some(), true, true];
        self.buttons.iter().zip(usable).filter(|(_, usable)| *usable).map(|(focus, _)| focus.clone()).collect()
    }

    /// Connecting gives something away, so Enter pressed by habit must not do it.
    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.buttons[CLOSE].clone())
    }

    fn body(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let connected = self.connected(cx);
        let offline = connected.is_some() && Commander::handle(cx).read(cx).agents.settings.offline;
        let intro = pick(
            "다른 프로그램의 AI 에이전트가 폴더 하나에서 파일을 찾고 읽고, 정리 계획을 제출할 수 있게 합니다. \
             에이전트는 파일을 바꿀 수 없습니다. 제출한 계획은 이 앱에서 미리보기로 확인하고 실행을 눌러야 적용됩니다.",
            "Lets AI agents of other programs find and read files in one folder and submit plans to tidy it. \
             Agents cannot change files. A plan is shown here for review and runs only when you say so.",
        );
        let warning = pick(
            "에이전트는 연결한 폴더의 파일 이름과 본문을 읽습니다. 읽은 내용을 어디로 보내는지는 그 프로그램에 달려 있습니다. \
             숨긴 항목과 보호 대상은 주지 않습니다. 요청은 모두 기록합니다.",
            "An agent reads names and contents of the files in the connected folder. Where it sends them is up to that program. \
             Hidden and protected items are not given out. Every request is recorded.",
        );
        let fact = |name: &'static str, value: String| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_none().w(px(100.)).text_color(c.dim).child(name))
                .child(cut(value).flex_1())
        };
        let none = pick("없음", "none").to_string();
        let (status, bad) = self.status.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(intro)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(div().mt(px(3.)).child(icon("conflict", 14., c.warn)))
                    .child(div().flex_1().min_w_0().child(warning)),
            )
            .child(fact(pick("연결한 폴더", "Connected"), connected.unwrap_or(none)))
            .child(fact(pick("현재 폴더", "Current folder"), self.current.clone()))
            .children(self.refusal.clone().map(|text| div().text_color(c.dim).child(text)))
            .when(offline, |el| {
                let text = pick(
                    "오프라인 모드가 켜져 있어 에이전트의 요청을 모두 거부합니다. AI 연결 설정에서 끌 수 있습니다.",
                    "Offline mode is on, so every request of an agent is refused. Turn it off in the AI connection settings.",
                );
                el.child(div().text_color(c.warn).child(text))
            })
            .child(div().mt(px(4.)).text_color(c.dim).child(pick("에이전트의 MCP 설정에 넣을 내용", "For the MCP settings of the agent")))
            .child(
                div()
                    .id("configuration")
                    .p(px(8.))
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(4.))
                    .bg(c.raised)
                    .text_size(px(12.))
                    .children(self.configuration.lines().map(|line| {
                        // Spaces at the beginning would be lost.
                        let text = line.trim_start();
                        cut(text.to_string()).pl(px(7. * (line.len() - text.len()) as f32))
                    })),
            )
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .min_h(px(18.))
                    .text_color(if bad { c.bad } else { c.text })
                    .child(status),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (can, any) = (self.can_connect(cx), self.connected(cx).is_some());
        let connect = cx.listener(|this, _: &Press, window, cx| this.change(Some(this.current.clone()), window, cx));
        let disconnect = cx.listener(|this, _: &Press, window, cx| this.change(None, window, cx));
        let copy = cx.listener(|this, _: &Press, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(this.configuration.clone()));
            this.status = (pick("설정을 복사했습니다.", "Copied.").into(), false);
            cx.notify();
        });
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let b = &self.buttons;
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .child(button("connect", pick("현재 폴더 연결", "Connect current folder"), Kind::Primary, !can, &b[CONNECT], connect))
            .child(button("disconnect", pick("연결 해제", "Disconnect"), Kind::Normal, !any, &b[DISCONNECT], disconnect))
            .child(div().flex_1())
            .child(button("copy", pick("설정 복사", "Copy settings"), Kind::Normal, false, &b[COPY], copy))
            .child(button("close", t("btn.close"), Kind::Normal, false, &b[CLOSE], close));
        Some(row.into_any_element())
    }
}
