//! Asking a model for a plan: what is sent, the consent, waiting, and the way into the preview. The
//! calls themselves are in `crates/ai`. Nothing here changes files.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cmdr_ai::tidy::{Job, MAX_ITEMS, Tidied};
use cmdr_ai::{Client, Error, Reach, Secret, Service, log};
use cmdr_core::{Cancel, Entry};
use futures::channel::oneshot;
use gpui::{Context, DismissEvent, Task, Window};

use crate::app::Commander;
use crate::commands::Command;
use crate::dialogs::ai_send::{ConsentDialog, WaitDialog};
use crate::dialogs::ai_settings::AiSettingsDialog;
use crate::dialogs::prompt::PromptDialog;
use crate::flow::Submit;
use crate::format::{format_date, format_size, group};
use crate::i18n::{Lang, lang, pick, t};
use crate::matching::fuzzy;
use crate::paths::dirname;
use crate::state::ai::error_text;
use crate::ui::picker::{PickItem, Picker};

pub const COMMANDS: &[Command] = &[
    Command::new("ai.tidy", ("AI에 정리 계획 요청", "Ask AI for a tidy-up plan"), &[], |app, w, cx| app.ask_ai("", w, cx)),
    Command::new("ai.settings", ("AI 연결 설정", "AI connection settings"), &[], |app, w, cx| {
        let settings = app.ai.clone();
        app.open_modal(w, cx, |window, cx| AiSettingsDialog::new(&settings, window, cx));
    }),
    Command::new("ai.log", ("AI 전송 기록", "AI request log"), &[], show_log),
];

/// What a request is about.
#[derive(Clone)]
struct Ask {
    service: Service,
    folder: String,
    other: Option<String>,
    items: Vec<Entry>,
}

impl Commander {
    /// `request` is empty to ask for it in a dialog. Works on the selected items, or on everything
    /// shown in the folder.
    pub fn ask_ai(&mut self, request: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ai.enabled {
            self.say(
                pick("AI 기능이 꺼져 있습니다. AI 연결 설정에서 켤 수 있습니다.", "AI is off. Turn it on in the AI connection settings."),
                false,
                cx,
            );
            return self.run("ai.settings", window, cx);
        }
        if self.tab().archive().is_some() {
            return self.refuse_in_archive(cx);
        }
        let service = match self.ai.service() {
            Ok(service) => service,
            Err(e) => {
                self.say(error_text(&e), true, cx);
                return self.run("ai.settings", window, cx);
            }
        };
        let tab = self.tab();
        let Some(folder) = tab.listing.as_ref().map(|l| l.path.clone()) else {
            return self.say(t("msg.nothing"), false, cx);
        };
        let mut items = if tab.selection().0 > 0 { tab.targets() } else { tab.visible().cloned().collect() };
        // Items of opened subfolders would be taken for items of this one.
        items.retain(|e| dirname(&e.path) == Some(folder.as_str()));
        let both = self.panels.shown.lists == [true; 2] && !self.layout.linked;
        let other = self.panes[self.other()].tab().listing.as_ref().filter(|l| both && l.archive.is_none()).map(|l| l.path.clone());
        let probe = Job::new("", &folder, other.as_deref(), items.clone());
        if probe.is_empty() {
            let text = "보낼 항목이 없습니다. 숨긴 항목과 보호 대상은 보내지 않습니다.";
            return self.say(pick(text, "Nothing to send. Hidden and protected items are never sent."), false, cx);
        }
        if probe.len() > MAX_ITEMS {
            let text = match lang() {
                Lang::Ko => format!("항목이 {}개입니다. {MAX_ITEMS}개 이하로 선택하세요.", probe.len()),
                Lang::En => format!("{} items. Select at most {MAX_ITEMS}.", probe.len()),
            };
            return self.say(text, true, cx);
        }
        let ask = Ask { service, folder, other, items };
        if !request.is_empty() {
            return self.offer(request, ask, window, cx);
        }
        self.open_modal(window, cx, |window, cx| {
            let context = pick(
                "이름, 크기, 수정한 날짜를 바탕으로 정리 계획을 만듭니다. 파일 내용은 보내지 않습니다. 예: 문서와 사진을 폴더로 나누기",
                "Makes a plan from names, sizes and dates. File contents are not sent. Example: sort documents and pictures into folders",
            );
            let title = pick("AI에 정리 계획 요청", "Ask AI for a tidy-up plan");
            PromptDialog::new(title.into(), "ai.request", pick("다음", "Next").into(), window, cx)
                .context(context.into())
                .on_submit(move |request, app, window, cx| {
                    app.offer(request, ask.clone(), window, cx);
                    Task::ready(None)
                })
        });
    }

    /// Shows what would be sent, unless it stays on this computer.
    fn offer(&mut self, request: &str, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let job = Job::new(request, &ask.folder, ask.other.as_deref(), ask.items);
        let service = ask.service;
        if service.address.reach == Reach::ThisComputer {
            return self.send_job(job, service, window, cx);
        }
        self.open_modal(window, cx, |_, cx| ConsentDialog::new(job, service, cx));
    }

    /// Sends it, waits, and shows the plan for review.
    pub fn send_job(&mut self, job: Job, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        let cancel = Cancel::default();
        let received = Arc::new(AtomicUsize::new(0));
        let dialog = self.open_modal(window, cx, |_, cx| WaitDialog::new(&service, received.clone(), cx));
        let asked = cancel.clone();
        cx.subscribe(&dialog, move |this, _, _: &DismissEvent, cx| {
            asked.request();
            this.say(error_text(&Error::Cancelled), false, cx);
        })
        .detach();
        let client = Client { offline: self.ai.offline };
        let (keys, dir, stop) = (self.keys.clone(), self.data_dir.clone(), cancel.clone());
        let (reply, answer) = oneshot::channel();
        // A thread of its own, because it mostly waits, for minutes at worst.
        std::thread::spawn(move || {
            let key = keys.get(service.address.origin()).map(|(key, _)| key);
            let answer = call(&job, &service, client, key.as_ref(), &stop, &received, &dir);
            reply.send(answer).ok();
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                // Cancelling has closed the dialog and told the person already.
                if cancel.requested() {
                    return;
                }
                this.close_modal(dialog.entity_id(), window, cx);
                match answer {
                    Ok(tidied) => this.show_answer(tidied, window, cx),
                    Err(e) => this.say(error_text(&e), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_answer(&mut self, tidied: Tidied, window: &mut Window, cx: &mut Context<Self>) {
        let mut note = format!("{}: {}", pick("AI 설명", "AI says"), tidied.summary);
        if tidied.dropped > 0 {
            note += &match lang() {
                Lang::Ko => format!(" (사용할 수 없는 작업 {}개 제외)", tidied.dropped),
                Lang::En => format!(" ({} unusable operations left out)", tidied.dropped),
            };
        }
        if tidied.plan.operations.is_empty() {
            let title = pick("AI가 제안한 작업이 없습니다", "The AI proposes no operations");
            // Nothing depends on the reply.
            drop(self.ask(title.into(), note, pick("확인", "OK").into(), window, cx));
        } else {
            self.submit(tidied.plan, Submit { note: Some(note), ..Submit::preview() }, window, cx);
        }
    }
}

fn call(
    job: &Job,
    service: &Service,
    client: Client,
    key: Option<&Secret>,
    cancel: &Cancel,
    received: &AtomicUsize,
    dir: &Path,
) -> Result<Tidied, Error> {
    let request = job.request();
    let mut progress = |n| received.store(n, Ordering::Relaxed);
    let reply = client.send(service, key, &request, cancel, &mut progress);
    let usage = reply.as_ref().map(|reply| reply.usage).unwrap_or_default();
    let result = reply.and_then(|reply| job.plan(&reply.text));
    if !matches!(
        result,
        Err(Error::Address | Error::NotEncrypted | Error::KeyInTheClear | Error::Offline | Error::NoModel | Error::NoKey)
    ) {
        let entry = log::Entry {
            time_ms: jiff::Timestamp::now().as_millisecond(),
            host: service.address.host().into(),
            model: service.model.clone(),
            items: job.len(),
            bytes: service.body(&request).to_string().len(),
            input: usage.input,
            output: usage.output,
            // Only the kind: a message could repeat what was sent.
            error: result.as_ref().err().map(|e| format!("{e:?}").split('(').next().unwrap_or_default().into()),
        };
        // The answer matters more than its record.
        log::append(dir, &entry).ok();
    }
    result
}

fn show_log(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let items: Vec<_> = log::read(&app.data_dir).iter().enumerate().map(|(i, e)| log_item(i, e)).collect();
    if items.is_empty() {
        return app.say(pick("AI 전송 기록이 없습니다.", "Nothing has been sent to an AI yet."), false, cx);
    }
    app.open_modal(window, cx, |window, cx| {
        let search = move |query: &str| {
            let hit = |item: &&PickItem| query.is_empty() || fuzzy(query, &item.label).is_some();
            items.iter().filter(hit).cloned().collect()
        };
        Picker::new(pick("AI 전송 기록", "AI request log"), "ai.logSearch", search, |_, _, _, _| (), window, cx)
            .wide(760.)
    });
}

fn log_item(i: usize, e: &log::Entry) -> PickItem {
    let size = format_size(e.bytes as u64);
    let tokens = group(e.input + e.output);
    let result = e.error.as_deref().unwrap_or(pick("완료", "done"));
    let hint = match lang() {
        Lang::Ko => format!("항목 {}개, {size}, 토큰 {tokens}, {result}", e.items),
        Lang::En => format!("{} items, {size}, {tokens} tokens, {result}", e.items),
    };
    let label = format!("{}  {}  {}", format_date(Some(e.time_ms)), e.host, e.model);
    PickItem { id: i.to_string(), label: label.into(), hint: hint.into() }
}
