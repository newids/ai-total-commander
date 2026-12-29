//! Renaming one entry: the dialog's state and look, and the plan it hands to the core.
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use cmdr_core::{Engine, Entry, Issue, OpKind, OpStatus, Operation, Origin, Plan};
use gpui::{
    BoxShadow, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Role,
    SharedString, Stateful, Window, div, point, prelude::*, px, rgb, rgba,
};

use crate::input::TextInput;
use crate::text::{is_valid_name, split_ext};
use crate::theme::*;
use crate::{Commander, icon_button};

pub struct RenameDialog {
    pub side: usize,
    pub entry: Entry,
    pub input: Entity<TextInput>,
    pub ok: FocusHandle,
    pub cancel: FocusHandle,
    /// A refused name and why. Shown until the name is edited.
    pub problem: Option<(String, SharedString)>,
    pub busy: bool,
}

impl RenameDialog {
    pub fn new(side: usize, entry: Entry, window: &mut Window, cx: &mut Context<Commander>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("새 이름", "", window, cx);
            let stem = split_ext(&entry.name, entry.is_dir).0.len();
            input.set_text(&entry.name, 0..stem, cx);
            input
        });
        input.read(cx).focus.clone().focus(window, cx);
        let (ok, cancel) = (cx.focus_handle(), cx.focus_handle());
        Self { side, entry, input, ok, cancel, problem: None, busy: false }
    }

    pub fn render(&self, cx: &mut Context<Commander>) -> impl IntoElement + use<> {
        let text = self.input.read(cx).text();
        let problem = self.problem.as_ref().filter(|(name, _)| name == text).map(|(_, why)| why.clone());
        let blank = text.trim().is_empty();
        div()
            .id("rename-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000066))
            .occlude()
            .on_key_down(cx.listener(Commander::dialog_key))
            .child(
                div()
                    .id("rename")
                    .role(Role::Dialog)
                    .aria_label("이름 바꾸기")
                    .w(px(460.))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(FIELD_LINE))
                    .rounded(px(6.))
                    .shadow(vec![BoxShadow {
                        color: rgba(0x00000047).into(),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(28.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .py(px(8.))
                            .pl(px(16.))
                            .pr(px(8.))
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("이름 바꾸기"))
                            .child(
                                icon_button("close", 14.)
                                    .id("close")
                                    .on_click(cx.listener(|this, _, window, cx| this.close_rename(window, cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(px(16.))
                            .py(px(14.))
                            .child(div().mb(px(4.)).child("새 이름"))
                            .child(
                                div()
                                    .flex()
                                    .h(px(28.))
                                    .bg(rgb(PANEL))
                                    .border(px(2.))
                                    .border_color(rgb(ACCENT))
                                    .rounded(px(4.))
                                    .child(self.input.clone()),
                            )
                            .child(
                                div()
                                    .min_h(px(18.))
                                    .mt(px(6.))
                                    .text_color(rgb(BAD))
                                    .children(problem),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(10.))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .bg(rgb(RAISED))
                            .child(
                                button("ok", "확인", &self.ok)
                                    .bg(rgb(ACCENT))
                                    .border_color(rgb(ACCENT))
                                    .text_color(rgb(ACCENT_TEXT))
                                    .when(blank || self.busy, |el| el.opacity(0.5))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit_rename(window, cx))),
                            )
                            .child(
                                button("cancel", "취소", &self.cancel)
                                    .on_click(cx.listener(|this, _, window, cx| this.close_rename(window, cx))),
                            ),
                    ),
            )
    }
}

fn button(id: &'static str, label: &'static str, focus: &FocusHandle) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .track_focus(focus)
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(14.))
        .border_1()
        .border_color(rgb(FIELD_LINE))
        .rounded(px(4.))
        .bg(rgb(RAISED))
        .hover(|s| s.border_color(rgb(ACCENT)))
        .focus(|s| s.border_color(rgb(TEXT)))
        .child(label)
}

impl Commander {
    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.panes[self.active].current().cloned() {
            self.rename = Some(RenameDialog::new(self.active, entry, window, cx));
            cx.notify();
        }
    }

    pub fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Once the rename runs, its result decides.
        if self.rename.take_if(|dialog| !dialog.busy).is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Keys the field leaves over. Those without a meaning here must keep propagating: GPUI drops the
    /// typed character of a key whose propagation was stopped.
    fn dialog_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.rename else { return };
        let stops = [dialog.input.read(cx).focus.clone(), dialog.ok.clone(), dialog.cancel.clone()];
        let at = stops.iter().position(|stop| stop.is_focused(window)).unwrap_or(0);
        match e.keystroke.key.as_str() {
            "escape" => self.close_rename(window, cx),
            "tab" => {
                let step = if e.keystroke.modifiers.shift { 2 } else { 1 };
                stops[(at + step) % 3].focus(window, cx);
                cx.notify();
            }
            // A focused button turns Enter into a click by itself.
            "enter" if at == 0 && !e.is_held => self.submit_rename(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.rename else { return };
        let typed = dialog.input.read(cx).text().to_string();
        let name = typed.trim().to_string();
        if dialog.busy || name.is_empty() {
            return;
        }
        let side = dialog.side;
        if !is_valid_name(&name) {
            dialog.problem = Some((typed, issue_text("invalid_name", "")));
            return cx.notify();
        }
        let Some(engine) = self.engine.clone() else {
            dialog.problem = Some((typed, issue_text("journal_unavailable", "")));
            return cx.notify();
        };
        dialog.busy = true;
        cx.notify();
        let entry = dialog.entry.clone();
        let new_name = name.clone();
        let work = cx.background_executor().spawn(async move { rename(&engine, &entry, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                let Some(dialog) = &mut this.rename else { return };
                dialog.busy = false;
                match result {
                    Ok(()) => {
                        let changed = new_name != dialog.entry.name;
                        this.close_rename(window, cx);
                        if changed {
                            this.reload_after_rename(side, new_name, cx);
                        }
                    }
                    Err(why) => dialog.problem = Some((typed, why)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Runs a one-step plan, as `commitRename` does in app.svelte.ts. An unchanged name does nothing.
fn rename(engine: &Engine, entry: &Entry, name: &str) -> Result<(), SharedString> {
    if name == entry.name {
        return Ok(());
    }
    let target = Path::new(&entry.path).with_file_name(name);
    let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let plan = Plan {
        id: format!("plan-{id}"),
        origin: Origin::User,
        command: Some(format!("이름 변경: {} → {name}", entry.name)),
        scope_roots: Vec::new(),
        operations: vec![Operation {
            id: format!("op-{id}"),
            kind: OpKind::Rename,
            source: Some(entry.path.clone()),
            target: Some(target.to_string_lossy().into_owned()),
            reason: None,
        }],
    };
    let report = engine.validate(&plan);
    if let Some(Issue { code, message, .. }) = report.violations.iter().chain(&report.conflicts).next() {
        return Err(issue_text(code, message));
    }
    let batch = engine.execute(&plan, &mut |_| {}).map_err(|e| SharedString::from(e.to_string()))?;
    match batch.results.into_iter().find(|r| r.status != OpStatus::Done) {
        Some(failed) => Err(failed.message.unwrap_or_default().into()),
        None => Ok(()),
    }
}

/// The issue texts a rename can meet, from i18n.svelte.ts.
fn issue_text(code: &str, message: &str) -> SharedString {
    match code {
        "target_exists" => "같은 이름이 이미 있습니다".into(),
        "source_missing" => "원본이 없습니다".into(),
        "invalid_name" => "사용할 수 없는 이름입니다".into(),
        "root_target" => "드라이브 최상위와 홈 폴더 자체는 바꿀 수 없습니다".into(),
        "rename_parent" => "이름 변경은 같은 폴더 안에서만 됩니다".into(),
        "journal_unavailable" => "작업 기록을 쓸 수 없습니다".into(),
        _ => message.to_string().into(),
    }
}
