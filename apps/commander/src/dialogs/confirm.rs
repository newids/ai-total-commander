use std::collections::HashMap;

use cmdr_core::{OpKind, Plan, PlanReport, Risk};
use futures::channel::oneshot::Sender;
use gpui::{
    AnyElement, App, Context, DismissEvent, Div, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    Window, div, prelude::*, px,
};

use crate::i18n::{pick, issue_text, t, tf};
use crate::icons::icon;
use crate::paths::{common_parent, dirname};
use crate::plan::{reasons, is_blocked, issues_by_op, kind_text, kinds, op_name};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

/// Items listed before "and n more".
const SHOWN: usize = 6;

/// Approval of a plan, in two steps when the risk is high.
pub struct ConfirmDialog {
    kinds: Vec<OpKind>,
    report: PlanReport,
    second: bool,
    names: HashMap<String, String>,
    /// Names of what will really run, and what happens to them if the plan is not all of one kind.
    live: Vec<(String, String)>,
    place: String,
    reply: Option<Sender<()>>,
    /// Go on, cancel.
    focus: [FocusHandle; 2],
}

impl ConfirmDialog {
    pub fn new(
        plan: &Plan,
        report: PlanReport,
        second_only: bool,
        reply: Sender<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        let kinds = kinds(plan);
        let conflicts = issues_by_op(&report.conflicts);
        let live = plan.operations.iter().filter(|o| !conflicts.contains_key(&o.id));
        let targets: Vec<_> = plan.operations.iter().filter_map(|o| o.target.as_deref()).collect();
        let place = match targets[..] {
            [only] if kinds == [OpKind::Mkdir] => dirname(only).unwrap_or(only).to_string(),
            [] => common_parent(plan.operations.iter().filter_map(|o| o.source.as_deref())),
            _ => common_parent(targets),
        };
        Self {
            live: live
                .map(|o| (op_name(o).to_string(), if kinds.len() > 1 { kind_text(o.kind) } else { String::new() }))
                .collect(),
            kinds,
            names: plan.operations.iter().map(|o| (o.id.clone(), op_name(o).to_string())).collect(),
            place,
            report,
            second: second_only,
            reply: Some(reply),
            focus: [cx.focus_handle(), cx.focus_handle()],
        }
    }

    fn action(&self) -> String {
        self.kinds.iter().map(|kind| kind_text(*kind)).collect::<Vec<_>>().join(", ")
    }

    fn can_run(&self) -> bool {
        !is_blocked(&self.report) && !self.live.is_empty()
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.report.risk == Risk::High && !self.second {
            self.second = true;
            // Cancel gets the focus, so a second Enter by habit does not approve.
            self.focus[1].focus(window, cx);
            return cx.notify();
        }
        if let Some(reply) = self.reply.take() {
            reply.send(()).ok();
        }
        cx.emit(DismissEvent);
    }

    fn name(&self, id: &Option<String>) -> String {
        id.as_ref().and_then(|id| self.names.get(id)).cloned().unwrap_or_default()
    }
}

impl EventEmitter<DismissEvent> for ConfirmDialog {}

impl Modal for ConfirmDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(if self.second { t("confirm.highTitle") } else { self.action() })
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        if self.can_run() { self.focus.to_vec() } else { vec![self.focus[1].clone()] }
    }

    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.focus[usize::from(self.second || !self.can_run())].clone())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(e.keystroke.key.as_str(), "left" | "right") {
            return false;
        }
        if self.can_run() {
            let on_first = self.focus[0].is_focused(window);
            self.focus[usize::from(on_first)].focus(window, cx);
        }
        true
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let action = self.action();
        let column = div().flex().flex_col().gap(px(8.));
        let notice = |name, color, text: String| {
            div().flex().items_center().gap(px(6.)).text_color(color).child(icon(name, 14., color)).child(text)
        };
        if is_blocked(&self.report) {
            let items = self.report.violations.iter().map(|v| (issue_text(v), self.name(&v.op_id)));
            return column
                .child(notice("blocked", c.bad, t("confirm.blocked")))
                .child(list(items, self.report.violations.len()))
                .into_any_element();
        }
        let n = || [("n", self.live.len().into())];
        let row = |label: String, value: String| {
            div()
                .flex()
                .gap(px(16.))
                .child(div().w(px(100.)).flex_none().text_color(c.dim).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let place = t(if self.kinds == [OpKind::Trash] { "confirm.from" } else { "confirm.to" });
        let conflicts = &self.report.conflicts;
        column
            .when(self.second, |el| {
                let text = tf("confirm.high", &[("action", action.clone().into()), ("n", self.live.len().into())]);
                el.child(
                    notice("conflict", c.text, text)
                        .gap(px(8.))
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(div().text_color(c.dim).child(t("confirm.highNote")))
                .child(row(pick("이유", "Why").into(), reasons(&self.report)))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(row(action, tf("confirm.count", &n())))
                    .child(row(place, self.place.clone())),
            )
            .map(|el| {
                if self.live.is_empty() {
                    el.child(t("confirm.nothing"))
                } else {
                    el.child(list(self.live.iter().cloned(), self.live.len()))
                }
            })
            .when(!conflicts.is_empty(), |el| {
                let text = tf("confirm.conflicts", &[("n", conflicts.len().into())]);
                let items = conflicts.iter().map(|c| (self.name(&c.op_id), issue_text(c)));
                el.child(notice("conflict", c.warn, text)).child(list(items, conflicts.len()))
            })
            .when(self.kinds.contains(&OpKind::Trash), |el| {
                el.child(div().text_color(c.dim).child(t("confirm.trashNote")))
            })
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let can_run = self.can_run();
        let action = self.action();
        let label = if self.second {
            tf("confirm.run", &[("action", action.into()), ("n", self.live.len().into())])
        } else if self.report.risk == Risk::High {
            t("confirm.next")
        } else {
            action
        };
        let next = cx.listener(|this, _: &Press, window, cx| this.next(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let close = t(if can_run { "btn.cancel" } else { "btn.close" });
        let row = div()
            .flex()
            .gap(px(8.))
            .when(can_run, |el| el.child(button("next", label, Kind::Primary, false, &self.focus[0], next)))
            .child(button("cancel", close, Kind::Normal, false, &self.focus[1], cancel));
        Some(row.into_any_element())
    }
}

/// Names with a note on the right.
fn list(items: impl Iterator<Item = (String, String)>, total: usize) -> Div {
    let c = theme();
    div()
        .flex()
        .flex_col()
        .px(px(10.))
        .py(px(6.))
        .border_1()
        .border_color(c.line)
        .rounded(px(4.))
        .line_height(px(21.))
        .children(items.take(SHOWN).map(|(name, note)| {
            div()
                .flex()
                .justify_between()
                .gap(px(12.))
                .child(cut(name))
                .when(!note.is_empty(), |el| {
                    el.child(div().flex_none().max_w(gpui::relative(0.6)).text_color(c.dim).child(note))
                })
        }))
        .when(total > SHOWN, |el| {
            let more = tf("confirm.more", &[("n", (total - SHOWN).into())]);
            el.child(div().text_color(c.dim).child(more))
        })
}
