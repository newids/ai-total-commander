//! Asking a model for a plan, conditions or a rename rule: what is sent, the consent, waiting, and
//! where the answer is shown. The calls themselves are in `crates/ai`. Nothing here changes files.
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cmdr_ai::documents::{self, Answered, MOST_DOCUMENTS};
use cmdr_ai::rename::Rule;
use cmdr_ai::select::Conditions;
use cmdr_ai::tidy::{Job, MAX_ITEMS, Tidied};
use cmdr_ai::{Client, Error, Reach, Request, Secret, Service, log, rename, select};
use cmdr_core::{Cancel, Entry, is_online_only, is_protected};
use futures::channel::oneshot;
use gpui::{AppContext, Context, DismissEvent, WeakEntity, Window};

use crate::app::Commander;
use crate::commands::Command;
use crate::dialogs::ai_answer::AnswerDialog;
use crate::dialogs::ai_ask::AskAiDialog;
use crate::dialogs::ai_send::{ConsentDialog, WaitDialog};
use crate::dialogs::ai_settings::AiSettingsDialog;
use crate::features::multi_rename::{Batch, MultiRenameDialog};
use crate::flow::Submit;
use crate::format::{format_date, format_size, group};
use crate::i18n::{Lang, lang, pick, t};
use crate::matching::fuzzy;
use crate::paths::dirname;
use crate::state::ai::{Purpose, error_text};
use crate::state::reader;
use crate::ui::modal::Modal;
use crate::ui::picker::{PickItem, Picker};

pub const COMMANDS: &[Command] = &[
    Command::new("ai.tidy", ("AI에 정리 계획 요청", "Ask AI for a tidy-up plan"), &[], |app, w, cx| {
        app.ask_dialog(Task::Tidy, w, cx);
    }),
    Command::new("ai.select", ("AI로 조건을 만들어 선택", "Select with conditions made by AI"), &[], |app, w, cx| {
        app.ask_dialog(Task::Select, w, cx);
    }),
    Command::new("ai.rename", ("AI로 이름 변경 규칙 만들기", "Make a rename rule with AI"), &[], |app, w, cx| {
        app.ask_dialog(Task::Rename, w, cx);
    }),
    Command::new("ai.documents", ("AI로 문서 요약·질문", "Summaries and questions about documents"), &[], |app, w, cx| {
        app.ask_dialog(Task::Documents, w, cx);
    }),
    Command::new("ai.settings", ("AI 연결 설정", "AI connection settings"), &[], |app, w, cx| {
        let settings = app.ai.clone();
        app.open_modal(w, cx, |window, cx| AiSettingsDialog::new(&settings, Purpose::Chat, window, cx));
    }),
    Command::new("ai.log", ("AI 전송 기록", "AI request log"), &[], show_log),
];

/// What can be asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Task {
    Tidy,
    Select,
    Rename,
    Documents,
}

impl Task {
    pub const ALL: [Self; 4] = [Self::Tidy, Self::Select, Self::Rename, Self::Documents];

    /// "선택: 이번 달 PDF" in the command line. Without such a word it is a plan.
    fn parse(typed: &str) -> (Self, &str) {
        let word = |words: &[&str]| {
            let (word, rest) = typed.split_once(':')?;
            words.iter().any(|w| word.trim().eq_ignore_ascii_case(w)).then(|| rest.trim())
        };
        if let Some(rest) = word(&["선택", "select"]) {
            (Self::Select, rest)
        } else if let Some(rest) = word(&["이름", "rename"]) {
            (Self::Rename, rest)
        } else if let Some(rest) = word(&["요약", "질문", "문서", "ask"]) {
            (Self::Documents, rest)
        } else {
            (Self::Tidy, typed.trim())
        }
    }
}

/// One request, ready to send.
pub enum Work {
    Tidy(Job),
    Select { request: String },
    Rename { request: String, examples: Vec<String>, all: usize },
    Documents(documents::Job),
}

enum Answer {
    Plan(Tidied),
    Conditions(Conditions),
    Rule(Rule),
    Documents(Answered),
}

impl Work {
    pub fn request(&self) -> Request {
        match self {
            Self::Tidy(job) => job.request(),
            Self::Select { request } => select::request(request),
            Self::Rename { request, examples, .. } => rename::request(request, examples),
            Self::Documents(job) => job.request(),
        }
    }

    /// Items whose names are sent, and of documents the texts.
    fn items(&self) -> usize {
        match self {
            Self::Tidy(job) => job.len(),
            Self::Select { .. } => 0,
            Self::Rename { examples, .. } => examples.len(),
            Self::Documents(job) => job.len(),
        }
    }

    /// What is sent, and what is not.
    pub fn facts(&self) -> (String, String) {
        let n = self.items();
        match (self, lang()) {
            (Self::Tidy(job), Lang::Ko) => (
                format!("요청 문장, 폴더 이름, 항목 {n}개의 이름·종류·크기·수정한 날짜"),
                format!("{}개 (숨긴 항목, 링크, 보호 대상)", job.left_out),
            ),
            (Self::Tidy(job), Lang::En) => (
                format!("the request, folder names, and name, kind, size and date of {n} items"),
                format!("{} (hidden, links, protected)", job.left_out),
            ),
            (Self::Select { .. }, Lang::Ko) => ("요청 문장, 오늘 날짜".into(), "모든 항목 (파일 이름도 보내지 않음)".into()),
            (Self::Select { .. }, Lang::En) => ("the request and today's date".into(), "all items, including their names".into()),
            (Self::Rename { all, .. }, Lang::Ko) => (format!("요청 문장, 예로 쓸 항목 이름 {n}개"), format!("나머지 항목 {}개", all - n)),
            (Self::Rename { all, .. }, Lang::En) => (format!("the request and {n} names as examples"), format!("the other {} items", all - n)),
            (Self::Documents(job), lang) => {
                let (size, short) = (group(job.characters() as u64), job.shortened());
                let mut what = match lang {
                    Lang::Ko => format!("요청 문장, 문서 {n}개의 이름과 본문 {size}자"),
                    Lang::En => format!("the request, and names and text of {n} documents ({size} characters)"),
                };
                if short > 0 {
                    what += pick(&format!(" ({short}개는 앞부분만)"), &format!(" (only the beginning of {short})"));
                }
                let left = pick("글이 없거나 읽을 수 없는 파일, 폴더, 숨긴 항목, 보호 대상", "without readable text, folders, hidden, protected");
                (what, pick(&format!("{}개 ({left})", job.left_out), &format!("{} ({left})", job.left_out)).to_string())
            }
        }
    }

    /// What to know before agreeing.
    pub fn note(&self) -> &'static str {
        match self {
            Self::Documents(_) => pick("선택한 문서의 본문을 보냅니다. 전체 경로는 보내지 않습니다.", "The text of the selected documents is sent. Full paths are not."),
            _ => pick("파일 내용과 전체 경로는 보내지 않습니다.", "File contents and full paths are not sent."),
        }
    }

    /// For while the person waits.
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Tidy(_) => pick(
                "받은 계획은 미리보기로 보여 주며, 실행을 누르기 전에는 파일이 바뀌지 않습니다.",
                "The plan is shown for review. No file changes until you run it.",
            ),
            Self::Select { .. } => pick(
                "받은 조건을 먼저 보여 줍니다. 확인한 뒤 적용합니다.",
                "The conditions are shown first. They apply when you agree.",
            ),
            Self::Rename { .. } => pick(
                "받은 규칙을 \"여러 이름 바꾸기\" 창에 채웁니다. 이름은 바로 바뀌지 않습니다.",
                "The rule is filled in the multi-rename dialog. Nothing is renamed yet.",
            ),
            Self::Documents(_) => pick("받은 답변을 창에 보여 줍니다. 파일은 바뀌지 않습니다.", "The answer is shown in a dialog. No file changes."),
        }
    }

    fn read(&self, answer: &str) -> Result<Answer, Error> {
        match self {
            Self::Tidy(job) => job.plan(answer).map(Answer::Plan),
            Self::Select { .. } => select::conditions(answer).map(Answer::Conditions),
            Self::Rename { .. } => rename::rule(answer).map(Answer::Rule),
            Self::Documents(job) => job.answer(answer).map(Answer::Documents),
        }
    }
}

/// What the answer is for: the multi-rename dialog with these items, and the open one if there is one.
#[derive(Clone)]
struct Renaming {
    batch: Rc<Batch>,
    dialog: Option<WeakEntity<MultiRenameDialog>>,
}

/// A request and everything around it.
pub struct Ask {
    pub work: Work,
    pub service: Service,
    renaming: Option<Renaming>,
}

impl Commander {
    /// From the command line: `typed` may begin with what is asked for.
    pub fn ask_ai(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (task, request) = Task::parse(typed);
        if self.ai_service(window, cx).is_none() {
            return;
        }
        if request.is_empty() {
            self.ask_dialog(task, window, cx);
        } else if let Err(problem) = self.ask_for(task, request, None, window, cx) {
            self.say(problem, true, cx);
        }
    }

    fn ask_dialog(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_service(window, cx).is_none() {
            return;
        }
        self.open_modal(window, cx, |window, cx| {
            AskAiDialog::new(task, true, window, cx)
                .on_submit(|task, request, app, window, cx| app.ask_for(task, request, None, window, cx))
        });
    }

    /// From the multi-rename dialog, which gets the answer.
    pub fn ask_rename_rule(
        &mut self,
        batch: Rc<Batch>,
        dialog: WeakEntity<MultiRenameDialog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ai_service(window, cx).is_none() {
            return;
        }
        let renaming = Renaming { batch, dialog: Some(dialog) };
        self.open_modal(window, cx, |window, cx| {
            AskAiDialog::new(Task::Rename, false, window, cx).on_submit(move |_, request, app, window, cx| {
                app.ask_for(Task::Rename, request, Some(renaming.clone()), window, cx)
            })
        });
    }

    /// None if AI cannot be used; the settings are open then.
    fn ai_service(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Service> {
        let problem = if self.ai.enabled {
            match self.ai.service(Purpose::Chat) {
                Ok(service) => return Some(service),
                Err(e) => error_text(&e),
            }
        } else {
            pick("AI 기능이 꺼져 있습니다. AI 연결 설정에서 켤 수 있습니다.", "AI is off. Turn it on in the AI connection settings.").into()
        };
        self.say(problem, self.ai.enabled, cx);
        self.run("ai.settings", window, cx);
        None
    }

    /// Puts the request together and offers it. Fails with what is in the way.
    fn ask_for(
        &mut self,
        task: Task,
        request: &str,
        renaming: Option<Renaming>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let service = self.ai.service(Purpose::Chat).map_err(|e| error_text(&e))?;
        if task != Task::Select && self.tab().archive().is_some() {
            let text = "압축 파일 안에서는 사용할 수 없습니다.";
            return Err(pick(text, "This does not work inside an archive.").into());
        }
        let mut renaming = renaming;
        let work = match task {
            Task::Tidy => Work::Tidy(self.tidy_job(request)?),
            Task::Select if self.tab().entries().is_empty() => return Err(t("msg.nothing")),
            Task::Select => Work::Select { request: request.into() },
            Task::Rename => {
                let batch = match &renaming {
                    Some(renaming) => renaming.batch.clone(),
                    None => Batch::new(self)?,
                };
                let examples = rename::examples(batch.items());
                if examples.is_empty() {
                    return Err(nothing_to_send());
                }
                let all = batch.items().len();
                renaming.get_or_insert(Renaming { batch, dialog: None });
                Work::Rename { request: request.into(), examples, all }
            }
            Task::Documents => return self.read_documents(request.into(), service, window, cx),
        };
        self.offer(Ask { work, service, renaming }, window, cx);
        Ok(())
    }

    /// Sends a request, after asking if it leaves this computer.
    fn offer(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        if ask.service.address.reach == Reach::ThisComputer {
            self.send(ask, window, cx);
        } else {
            // Shows what would be sent.
            self.open_modal(window, cx, |_, cx| ConsentDialog::for_request(ask, cx));
        }
    }

    /// Reads the selected documents and offers a request with their texts.
    fn read_documents(
        &mut self,
        request: String,
        service: Service,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let items = self.tab().targets();
        let all = items.len();
        let usable = |e: &Entry| !e.is_dir && !e.is_symlink && !e.hidden && !is_protected(Path::new(&e.path));
        let items: Vec<_> = items.into_iter().filter(usable).collect();
        if items.is_empty() {
            return Err(no_text());
        }
        if items.len() > MOST_DOCUMENTS {
            return Err(match lang() {
                Lang::Ko => format!("문서가 {}개입니다. {MOST_DOCUMENTS}개 이하로 선택하세요.", items.len()),
                Lang::En => format!("{} documents. Select at most {MOST_DOCUMENTS}.", items.len()),
            });
        }
        let (cancel, done) = (Cancel::default(), Arc::new(AtomicUsize::new(0)));
        let dialog = self.open_modal(window, cx, |_, cx| WaitDialog::reading(items.len(), done.clone(), cx));
        let asked = cancel.clone();
        cx.subscribe(&dialog, move |this, _, _: &DismissEvent, cx| {
            asked.request();
            this.say(error_text(&Error::Cancelled), false, cx);
        })
        .detach();
        let stop = cancel.clone();
        let texts = cx.background_spawn(async move {
            let mut texts = Vec::new();
            for e in items {
                let path = Path::new(&e.path);
                // Reading a file that is only in the cloud would download it.
                let here = std::fs::metadata(path).is_ok_and(|meta| !is_online_only(&meta));
                if here && !stop.requested() && let Ok(Some(text)) = reader::read_any(path, &stop) {
                    texts.push((e.name, text));
                }
                done.fetch_add(1, Ordering::Relaxed);
            }
            texts
        });
        cx.spawn_in(window, async move |this, cx| {
            let texts = texts.await;
            this.update_in(cx, |this, window, cx| {
                if cancel.requested() {
                    return;
                }
                this.close_modal(dialog.entity_id(), window, cx);
                if texts.is_empty() {
                    return this.say(no_text(), true, cx);
                }
                let left_out = all - texts.len();
                let work = Work::Documents(documents::Job::new(&request, texts, left_out));
                this.offer(Ask { work, service, renaming: None }, window, cx);
            })
            .ok();
        })
        .detach();
        Ok(())
    }

    /// Works on the selected items, or on everything shown in the folder.
    fn tidy_job(&self, request: &str) -> Result<Job, String> {
        let tab = self.tab();
        let folder = tab.listing.as_ref().map(|l| l.path.clone()).ok_or_else(|| t("msg.nothing"))?;
        let mut items = if tab.selection().0 > 0 { tab.targets() } else { tab.visible().cloned().collect() };
        // Items of opened subfolders would be taken for items of this one.
        items.retain(|e| dirname(&e.path) == Some(folder.as_str()));
        let both = self.panels.shown.lists == [true; 2] && !self.layout.linked;
        let other = self.panes[self.other()].tab().listing.as_ref().filter(|l| both && l.archive.is_none());
        let job = Job::new(request, &folder, other.map(|l| l.path.as_str()), items);
        if job.is_empty() {
            return Err(nothing_to_send());
        }
        if job.len() > MAX_ITEMS {
            return Err(match lang() {
                Lang::Ko => format!("항목이 {}개입니다. {MAX_ITEMS}개 이하로 선택하세요.", job.len()),
                Lang::En => format!("{} items. Select at most {MAX_ITEMS}.", job.len()),
            });
        }
        Ok(job)
    }

    /// Sends it, waits, and shows the answer for review.
    pub fn send(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let Ask { work, service, renaming } = ask;
        let cancel = Cancel::default();
        let received = Arc::new(AtomicUsize::new(0));
        let dialog = self.open_modal(window, cx, |_, cx| WaitDialog::new(&service, work.outcome(), received.clone(), cx));
        let asked = cancel.clone();
        cx.subscribe(&dialog, move |this, _, _: &DismissEvent, cx| {
            asked.request();
            this.say(error_text(&Error::Cancelled), false, cx);
        })
        .detach();
        let from = format!("{}, {}", service.address.host(), service.model);
        let client = Client { offline: self.ai.offline };
        let (keys, dir, stop) = (self.keys.clone(), self.data_dir.clone(), cancel.clone());
        let (reply, answer) = oneshot::channel();
        // A thread of its own, because it mostly waits, for minutes at worst.
        std::thread::spawn(move || {
            let key = keys.get(service.address.origin()).map(|(key, _)| key);
            let answer = call(&work, &service, client, key.as_ref(), &stop, &received, &dir);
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
                    Ok(Answer::Plan(tidied)) => this.show_plan(tidied, window, cx),
                    Ok(Answer::Conditions(found)) => this.show_conditions(&found, window, cx),
                    Ok(Answer::Rule(rule)) => this.show_rule(rule, renaming, window, cx),
                    Ok(Answer::Documents(answer)) => {
                        this.open_modal(window, cx, |_, cx| AnswerDialog::new(answer, from, cx));
                    }
                    // The status line is behind the dialog that asked.
                    Err(e) if !this.modals.is_empty() => {
                        let title = pick("AI 요청을 처리하지 못했습니다", "The AI request failed");
                        // Nothing depends on the reply.
                        drop(this.ask(title.into(), error_text(&e), pick("확인", "OK").into(), window, cx));
                    }
                    Err(e) => this.say(error_text(&e), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_plan(&mut self, tidied: Tidied, window: &mut Window, cx: &mut Context<Self>) {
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

    fn show_rule(&mut self, rule: Rule, renaming: Option<Renaming>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = renaming else { return };
        match renaming.dialog {
            // Without effect if it was closed meanwhile.
            Some(dialog) => drop(dialog.update(cx, |dialog, cx| {
                dialog.apply(&rule, cx);
                // Enter should go on to the preview now, not ask again.
                if let Some(first) = dialog.initial_focus(cx) {
                    first.focus(window, cx);
                }
            })),
            None => {
                self.open_modal(window, cx, |window, cx| {
                    let mut dialog = MultiRenameDialog::new(renaming.batch, true, window, cx);
                    dialog.apply(&rule, cx);
                    dialog
                });
            }
        }
    }
}

fn no_text() -> String {
    let text = "글을 읽을 수 있는 문서를 선택하세요. 숨긴 항목, 보호 대상, 온라인 전용 파일은 읽지 않습니다.";
    pick(text, "Select documents with text. Hidden, protected and online-only files are not read.").into()
}

fn nothing_to_send() -> String {
    let text = "보낼 항목이 없습니다. 숨긴 항목과 보호 대상은 보내지 않습니다.";
    pick(text, "Nothing to send. Hidden and protected items are never sent.").into()
}

fn call(
    work: &Work,
    service: &Service,
    client: Client,
    key: Option<&Secret>,
    cancel: &Cancel,
    received: &AtomicUsize,
    dir: &Path,
) -> Result<Answer, Error> {
    let request = work.request();
    let mut progress = |n| received.store(n, Ordering::Relaxed);
    let reply = client.send(service, key, &request, cancel, &mut progress);
    let usage = reply.as_ref().map(|reply| reply.usage).unwrap_or_default();
    let result = reply.and_then(|reply| work.read(&reply.text));
    if !matches!(
        result,
        Err(Error::Address | Error::NotEncrypted | Error::KeyInTheClear | Error::Offline | Error::NoModel | Error::NoKey)
    ) {
        let entry = log::Entry {
            time_ms: jiff::Timestamp::now().as_millisecond(),
            host: service.address.host().into(),
            model: service.model.clone(),
            items: work.items(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_word_says_what_is_asked_for() {
        assert_eq!(Task::parse("선택: 이번 달 PDF"), (Task::Select, "이번 달 PDF"));
        assert_eq!(Task::parse("Rename : date: first"), (Task::Rename, "date: first"));
        assert_eq!(Task::parse("요약: 세 문서의 차이"), (Task::Documents, "세 문서의 차이"));
        assert_eq!(Task::parse("이름 순서대로 폴더로 나눠 줘"), (Task::Tidy, "이름 순서대로 폴더로 나눠 줘"));
        assert_eq!(Task::parse("선택한 파일 정리: 월별로"), (Task::Tidy, "선택한 파일 정리: 월별로"));
        assert_eq!(Task::parse(" "), (Task::Tidy, ""));
    }
}
