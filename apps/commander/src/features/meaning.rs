//! Finding documents by what they mean. An embedding model turns the texts of documents and the
//! question into vectors; the index is in `crates/index`. The folders are chosen in
//! `dialogs/index_folders.rs`.
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cmdr_ai::{Client, Error as AiError, Reach, Service, embed, log};
use cmdr_core::{Cancel, Entry};
use cmdr_index::{Error, Folder, Hit, Index, Scanned, Sent, Server, Waiting};
use futures::channel::oneshot;
use gpui::{
    AnyElement, App, ClickEvent, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Role, Subscription, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::Command;
use crate::dialogs::ai_send::{Consent, ConsentDialog};
use crate::dialogs::ai_settings::AiSettingsDialog;
use crate::dialogs::index_folders::IndexFoldersDialog;
use crate::features::viewer;
use crate::format::group;
use crate::i18n::{Lang, lang, pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::paths::{basename, dirname, nfc};
use crate::state::ai::{Purpose, error_text};
use crate::state::reader;
use crate::theme::theme;
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::list::{ListState, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut, field};

pub const COMMANDS: &[Command] = &[
    Command::new("search.meaning", ("뜻으로 문서 찾기", "Find documents by meaning"), &[], open),
    Command::new("ai.folders", ("뜻으로 찾을 폴더", "Folders to find by meaning"), &[], open_folders),
    Command::new("ai.embedding", ("뜻으로 찾기 연결 설정", "Connection for finding by meaning"), &[], |app, w, cx| {
        let settings = app.ai.clone();
        app.open_modal(w, cx, |window, cx| AiSettingsDialog::new(&settings, Purpose::Embedding, window, cx));
    }),
];

const ROW_H: Pixels = px(44.);
const MOST: usize = 30;
/// Shown before the text of documents is sent.
const SAMPLE: usize = 40;
const NAMES: usize = 1000;

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    if app.embedding_service(window, cx).is_none() {
        return;
    }
    let dialog = match app.meaning.dialog.clone() {
        Some(dialog) => dialog,
        None => cx.new(|cx| MeaningDialog::new(window, cx)),
    };
    app.meaning.dialog = Some(dialog.clone());
    app.show_modal(&dialog, window, cx);
    cx.defer(move |cx| dialog.update(cx, |this, cx| this.count(cx)));
}

fn open_folders(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    if app.embedding_service(window, cx).is_none() {
        return;
    }
    let current = app.tree_folder();
    let dialog = app.open_modal(window, cx, |_, cx| IndexFoldersDialog::new(current, cx));
    app.meaning.folders = Some(dialog.entity_id());
}

#[derive(Default)]
pub struct Meaning {
    /// Keeps its results until the next search.
    dialog: Option<Entity<MeaningDialog>>,
    folders: Option<EntityId>,
    pub job: Option<Job>,
    /// How the last job ended.
    pub message: Option<(String, bool)>,
}

/// Bringing a folder up to date. Goes on when the dialog is closed.
pub struct Job {
    pub folder: String,
    pub sending: bool,
    /// Documents read or passages sent.
    pub done: Arc<AtomicUsize>,
    /// Passages to send.
    pub all: usize,
    cancel: Cancel,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.request();
    }
}

/// What the person agrees to before the text of documents is sent.
struct Offer {
    waiting: Waiting,
    names: Vec<String>,
    sample: Vec<(String, String)>,
}

pub fn index_error(e: &Error) -> String {
    match e {
        Error::Ai(e) => error_text(e),
        Error::Cancelled => pick("중지했습니다. 갱신하면 이어서 진행합니다.", "Stopped. Updating again goes on from here.").into(),
        Error::Folder(e) => format!("{}: {e}", pick("폴더를 읽을 수 없습니다", "The folder cannot be read")),
        Error::Store(e) => format!("{}: {e}", pick("색인 파일에 문제가 있습니다", "A problem with the index file")),
    }
}

impl Commander {
    /// None if it cannot be used; the settings are open then.
    fn embedding_service(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Service> {
        let (problem, settings) = if self.ai.enabled {
            match self.ai.service(Purpose::Embedding) {
                Ok(service) => return Some(service),
                Err(e) => (error_text(&e), "ai.embedding"),
            }
        } else {
            let text = "AI 기능이 꺼져 있습니다. AI 연결 설정에서 켤 수 있습니다.";
            (pick(text, "AI is off. Turn it on in the AI connection settings.").into(), "ai.settings")
        };
        self.say(problem, self.ai.enabled, cx);
        self.run(settings, window, cx);
        None
    }

    /// The name of the model that vectors must be from, empty without one.
    pub fn embedding_space(&self) -> String {
        self.ai.service(Purpose::Embedding).map(|service| embed::space(&service)).unwrap_or_default()
    }

    pub fn stop_index(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.meaning.job {
            job.cancel.request();
        }
        cx.notify();
    }

    /// First reads the documents that have changed, then sends their text, after asking.
    pub fn update_index(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.meaning.job.is_some() {
            return;
        }
        let Some(service) = self.embedding_service(window, cx) else { return };
        let (cancel, done) = (Cancel::default(), Arc::new(AtomicUsize::new(0)));
        self.meaning.message = None;
        self.meaning.job =
            Some(Job { folder: folder.into(), sending: false, done: done.clone(), all: 0, cancel: cancel.clone() });
        cx.notify();
        let (dir, path, model) = (self.data_dir.clone(), folder.to_string(), embed::space(&service));
        let (reply, answer) = oneshot::channel();
        std::thread::spawn(move || {
            let work = || {
                let mut index = Index::open(&dir)?;
                let read = |path: &Path| reader::read(path, &cancel);
                let scanned = index.scan(&path, &read, &cancel, &|n| done.store(n, Ordering::Relaxed))?;
                let waiting = index.waiting(&path, &model)?;
                let names = index.documents_waiting(&path, &model)?;
                let sample = index.sample(&path, &model, SAMPLE)?;
                Ok::<_, Error>((scanned, Offer { waiting, names, sample }))
            };
            reply.send(work()).ok();
        });
        let folder = folder.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                this.meaning.job = None;
                match answer {
                    Err(e) => this.index_ended(index_error(&e), !matches!(e, Error::Cancelled), cx),
                    Ok((scanned, offer)) => this.offer_index(folder, service, scanned, offer, window, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn index_ended(&mut self, text: String, bad: bool, cx: &mut Context<Self>) {
        self.say(format!("{}: {text}", pick("뜻으로 찾을 폴더", "Folders to find by meaning")), bad, cx);
        self.meaning.message = Some((text, bad));
        if let Some(dialog) = self.meaning.dialog.clone() {
            cx.defer(move |cx| dialog.update(cx, |this, cx| this.count(cx)));
        }
    }

    fn offer_index(
        &mut self,
        folder: String,
        service: Service,
        scanned: Scanned,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left = left_out(&scanned);
        if offer.waiting.passages == 0 {
            let n = group(scanned.documents as u64);
            let text = match lang() {
                Lang::Ko => format!("문서 {n}개가 모두 최신입니다."),
                Lang::En => format!("All {n} documents are up to date."),
            };
            let text = if left.is_empty() { text } else { format!("{text} {}: {left}", pick("제외", "Left out")) };
            return self.index_ended(text, false, cx);
        }
        let all = offer.waiting;
        if service.address.reach == Reach::ThisComputer {
            return self.send_index(folder, service, all, window, cx);
        }
        // Not out of nowhere, while the person does something else.
        if self.modals.last().map(|m| m.id) != self.meaning.folders {
            let text = "문서를 읽었습니다. 보낼 내용을 확인하려면 이 폴더를 다시 갱신하세요.";
            return self.index_ended(pick(text, "The documents are read. Update this folder again to check what is sent.").into(), false, cx);
        }
        let (n, pieces, chars) = (group(all.documents as u64), group(all.passages as u64), group(all.characters as u64));
        let (what, size, rest) = match lang() {
            Lang::Ko => (
                format!("문서 {n}개의 본문과 파일 이름"),
                format!("{chars}자 (조각 {pieces}개)"),
                format!("[본문: 앞의 조각 {}개]", offer.sample.len()),
            ),
            Lang::En => (
                format!("the text and the names of {n} documents"),
                format!("{chars} characters in {pieces} passages"),
                format!("[text: the first {} passages]", offer.sample.len()),
            ),
        };
        let mut text = vec![pick("[문서]", "[documents]").to_string()];
        let inside = |path: &str| path.strip_prefix(&folder).unwrap_or(path).trim_start_matches(['/', '\\']).to_string();
        text.extend(offer.names.iter().take(NAMES).map(|path| inside(path)));
        if offer.names.len() > NAMES {
            text.push("…".into());
        }
        text.push(String::new());
        text.push(rest);
        for (path, passage) in &offer.sample {
            text.push(format!("· {}", basename(path)));
            text.push(passage.clone());
            text.push(String::new());
        }
        let nothing = pick("없음", "nothing").to_string();
        let consent_service = service.clone();
        self.open_modal(window, cx, |_, cx| {
            let consent = Consent {
                service: &consent_service,
                what,
                left_out: if left.is_empty() { nothing } else { left },
                size,
                text: text.join("\n"),
                note: pick(
                    "문서의 본문이 이 컴퓨터 밖으로 나갑니다. 보내면 안 되는 문서가 있으면 취소하세요.",
                    "The text of the documents leaves this computer. Cancel if there is one that must not.",
                ),
            };
            ConsentDialog::new(consent, move |app, window, cx| app.send_index(folder, service, all, window, cx), cx)
        });
        cx.notify();
    }

    fn send_index(&mut self, folder: String, service: Service, all: Waiting, window: &mut Window, cx: &mut Context<Self>) {
        if self.meaning.job.is_some() {
            return;
        }
        let (cancel, done) = (Cancel::default(), Arc::new(AtomicUsize::new(0)));
        self.meaning.job =
            Some(Job { folder: folder.clone(), sending: true, done: done.clone(), all: all.passages, cancel: cancel.clone() });
        cx.notify();
        let client = Client { offline: self.ai.offline };
        let (keys, dir) = (self.keys.clone(), self.data_dir.clone());
        let (reply, answer) = oneshot::channel();
        std::thread::spawn(move || {
            let key = keys.get(service.address.origin()).map(|(key, _)| key);
            let server = Server { client, service: &service, key: key.as_ref() };
            let mut sent = Sent::default();
            let result = Index::open(&dir).and_then(|mut index| {
                index.send(&folder, server, &cancel, &mut sent, &|n| done.store(n, Ordering::Relaxed))
            });
            record(&dir, &service, sent, result.as_ref().err());
            reply.send(result).ok();
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = answer.await else { return };
            this.update(cx, |this, cx| {
                this.meaning.job = None;
                let n = group(all.documents as u64);
                match result {
                    Ok(()) => {
                        let text = match lang() {
                            Lang::Ko => format!("문서 {n}개를 색인했습니다."),
                            Lang::En => format!("{n} documents were added to the index."),
                        };
                        this.index_ended(text, false, cx);
                    }
                    Err(e) => this.index_ended(index_error(&e), !matches!(e, Error::Cancelled), cx),
                }
            })
            .ok();
        })
        .detach();
    }
}

/// In the record of requests. Nothing that never left is in there.
fn record(dir: &Path, service: &Service, sent: Sent, error: Option<&Error>) {
    if sent.bytes == 0 && error.is_some() {
        return;
    }
    let entry = log::Entry {
        time_ms: jiff::Timestamp::now().as_millisecond(),
        host: service.address.host().into(),
        model: service.model.clone(),
        items: sent.documents,
        bytes: sent.bytes,
        input: sent.tokens,
        output: 0,
        // Only the kind: a message could repeat what was sent.
        error: error.map(|e| format!("{e:?}").split('(').next().unwrap_or_default().into()),
    };
    // The result matters more than its record.
    log::append(dir, &entry).ok();
}

fn left_out(scanned: &Scanned) -> String {
    let left = &scanned.left;
    let parts = [
        (left.unreadable, pick("읽을 수 없거나 글이 없는 문서", "unreadable or without text")),
        (left.cloud, pick("클라우드에만 있는 파일", "only in the cloud")),
        (left.large, pick("100MB가 넘는 파일", "larger than 100 MB")),
        (left.cut, pick("긴 문서의 뒷부분", "the end of long documents")),
    ];
    let parts = parts.into_iter().filter(|(n, _)| *n > 0);
    parts.map(|(n, text)| format!("{text} {}", group(n as u64))).collect::<Vec<_>>().join(", ")
}

#[derive(PartialEq)]
enum State {
    New,
    Running,
    Done,
    Failed(String),
}

pub struct MeaningDialog {
    input: Entity<TextInput>,
    /// What the results are for.
    question: String,
    state: State,
    cancel: Cancel,
    hits: Vec<Hit>,
    index: usize,
    /// All folders together. None while counting.
    total: Option<Folder>,
    list: ListState,
    results_focus: FocusHandle,
    /// Find, folders, go to, view, close.
    buttons: [FocusHandle; 5],
    _subscriptions: [Subscription; 2],
}

impl MeaningDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("meaning.question", "meaning.hint", window, cx));
        let changed = cx.subscribe(&input, |_, _, _: &InputChanged, cx| cx.notify());
        let closed = cx.subscribe_self(|this, _: &DismissEvent, _| {
            if this.state == State::Running {
                this.cancel.request();
                this.state = State::New;
            }
        });
        Self {
            input,
            question: String::new(),
            state: State::New,
            cancel: Cancel::default(),
            hits: Vec::new(),
            index: 0,
            total: None,
            list: ListState::new(),
            results_focus: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _subscriptions: [changed, closed],
        }
    }

    /// Counts what is in the index.
    fn count(&mut self, cx: &mut Context<Self>) {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let (dir, model) = (app.data_dir.clone(), app.embedding_space());
        let folders = cx.background_spawn(async move { Index::open(&dir)?.folders(&model) });
        cx.spawn(async move |this, cx| {
            let folders = folders.await;
            this.update(cx, |this, cx| {
                match folders {
                    Ok(folders) => {
                        this.total = Some(Folder {
                            path: folders.len().to_string(),
                            scanned_ms: None,
                            documents: folders.iter().map(|f| f.documents).sum(),
                            passages: folders.iter().map(|f| f.passages).sum(),
                            waiting: folders.iter().map(|f| f.waiting).sum(),
                        });
                    }
                    Err(e) => this.state = State::Failed(index_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn can_start(&self, cx: &App) -> bool {
        let indexed = self.total.as_ref().is_some_and(|t| t.passages > t.waiting);
        indexed && self.state != State::Running && !self.input.read(cx).text().trim().is_empty()
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        let app = Commander::handle(cx);
        let app = app.read(cx);
        let service = match app.ai.service(Purpose::Embedding) {
            Ok(service) => service,
            Err(e) => {
                self.state = State::Failed(error_text(&e));
                return cx.notify();
            }
        };
        let client = Client { offline: app.ai.offline };
        let (keys, dir) = (app.keys.clone(), app.data_dir.clone());
        self.question = self.input.read(cx).text().trim().to_string();
        (self.state, self.cancel) = (State::Running, Cancel::default());
        self.hits.clear();
        self.index = 0;
        self.list = ListState::new();
        cx.notify();
        let (question, cancel) = (self.question.clone(), self.cancel.clone());
        let stopped = cancel.clone();
        let (reply, answer) = oneshot::channel();
        std::thread::spawn(move || {
            let key = keys.get(service.address.origin()).map(|(key, _)| key);
            let bytes = question.len();
            let vector = client.embed(&service, key.as_ref(), &[question], embed::Purpose::Question, &cancel);
            let (vector, error) = match vector {
                Ok(vector) => (Some(vector), None),
                Err(e) => (None, Some(Error::from(e))),
            };
            let local = matches!(
                error,
                Some(Error::Ai(AiError::NoKey | AiError::Offline | AiError::KeyInTheClear) | Error::Cancelled)
            );
            let tokens = vector.as_ref().map_or(0, |(_, usage)| usage.input);
            record(&dir, &service, Sent { documents: 0, tokens, bytes: if local { 0 } else { bytes } }, error.as_ref());
            let hits = match (vector, error) {
                (Some((vector, _)), _) => Index::open(&dir)
                    .and_then(|index| index.search(&embed::space(&service), &vector[0], MOST))
                    .map(|hits| hits.into_iter().filter(|hit| Path::new(&hit.path).exists()).collect::<Vec<_>>()),
                (None, error) => Err(error.unwrap_or(Error::Cancelled)),
            };
            reply.send(hits).ok();
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(hits) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                if stopped.requested() {
                    return;
                }
                match hits {
                    Ok(hits) => {
                        (this.hits, this.state) = (hits, State::Done);
                        if !this.hits.is_empty() && this.input.read(cx).focus.is_focused(window) {
                            this.results_focus.focus(window, cx);
                        }
                    }
                    Err(e) => this.state = State::Failed(index_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        self.index = index.clamp(0, self.hits.len().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.index);
        cx.notify();
    }

    /// Shows the document in the file list.
    fn go(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.hits.get(self.index) else { return };
        let path = hit.path.clone();
        cx.emit(DismissEvent);
        let app = Commander::handle(cx);
        cx.defer(move |cx| app.update(cx, |app, cx| app.go_to_file(&path, cx)));
    }

    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.hits.get(self.index).map(|hit| hit.path.clone()) else { return };
        let entry = Entry {
            name: basename(&path).into(),
            size: std::fs::metadata(&path).map_or(0, |meta| meta.len()),
            path,
            is_dir: false,
            is_symlink: false,
            hidden: false,
            modified_ms: None,
        };
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| viewer::show(app, entry, window, cx)));
    }

    fn folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| open_folders(app, window, cx)));
    }

    fn status(&self) -> (String, bool) {
        let text = match &self.state {
            State::Failed(e) => return (e.clone(), true),
            State::Running => pick("찾는 중", "Searching").into(),
            State::Done if self.hits.is_empty() => pick("찾은 문서가 없습니다.", "Nothing was found.").into(),
            State::Done => pick("뜻이 가까운 순서입니다. 관련이 적은 문서도 뒤에 나올 수 있습니다.", "Closest in meaning first. Later ones may have little to do with it.").into(),
            State::New => match &self.total {
                None => pick("색인을 확인하는 중", "Looking at the index").into(),
                Some(total) if total.passages == 0 => pick(
                    "색인한 문서가 없습니다. \"폴더 관리\"에서 찾을 폴더를 추가하세요.",
                    "No documents in the index. Add a folder with \"Folders\".",
                )
                .into(),
                Some(total) if total.passages == total.waiting => pick(
                    "문서를 아직 임베딩 모델로 보내지 않았습니다. \"폴더 관리\"에서 갱신하세요.",
                    "The documents have not been sent to the embedding model yet. Update them with \"Folders\".",
                )
                .into(),
                Some(total) => {
                    let (folders, n) = (&total.path, group(total.documents as u64));
                    let text = match lang() {
                        Lang::Ko => format!("폴더 {folders}개의 문서 {n}개에서 찾습니다."),
                        Lang::En => format!("Searches {n} documents in {folders} folder(s)."),
                    };
                    if total.waiting > 0 {
                        let more = pick("아직 색인하지 않은 부분이 있습니다. \"폴더 관리\"에서 갱신하세요.", "Some are not in the index yet. Update them with \"Folders\".");
                        format!("{text} {more}")
                    } else {
                        text
                    }
                }
            },
        };
        (text, false)
    }

    fn render_results(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.results_focus.is_focused(window);
        let this = cx.entity();
        let rows = virtual_list("meant", self.hits.len(), &self.list, move |range: Range<usize>, _, cx| {
            range.map(|ix| draw_row(ix, this.read(cx), focused, &this)).collect()
        });
        div()
            .id("results")
            .role(Role::List)
            .aria_label(pick("찾은 문서", "Documents found"))
            .track_focus(&self.results_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(90.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .rounded(px(4.))
            .overflow_hidden()
            .when(!self.hits.is_empty(), |el| el.child(rows))
            .into_any_element()
    }
}

/// The line of a passage that has most words of the question, or else the first.
fn best_line<'a>(text: &'a str, question: &str) -> &'a str {
    let question = nfc(question).to_lowercase();
    // Korean words end differently in every sentence, so their beginnings are compared.
    let words: Vec<String> =
        question.split_whitespace().filter(|w| w.chars().count() > 1).map(|w| w.chars().take(2).collect()).collect();
    let count = |line: &str| {
        let line = nfc(line).to_lowercase();
        words.iter().filter(|w| line.contains(w.as_str())).count()
    };
    let mut best = (0, text.lines().next().unwrap_or_default());
    for line in text.lines() {
        let n = count(line);
        if n > best.0 {
            best = (n, line);
        }
    }
    best.1
}

fn draw_row(ix: usize, dialog: &MeaningDialog, focused: bool, this: &Entity<MeaningDialog>) -> AnyElement {
    let c = theme();
    let hit = &dialog.hits[ix];
    let current = ix == dialog.index;
    let (press, click) = (this.clone(), this.clone());
    div()
        .id(("meant", ix))
        .role(Role::ListItem)
        .aria_label(hit.path.clone())
        .flex()
        .flex_col()
        .justify_center()
        .w_full()
        .h(ROW_H)
        .px(px(8.))
        .when(current, |el| el.bg(c.cursor))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            press.update(cx, |this, cx| {
                this.move_to(ix as isize, cx);
                this.results_focus.focus(window, cx);
            });
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |e: &ClickEvent, _, cx| {
            if e.click_count() == 2 {
                click.update(cx, |this, cx| this.go(cx));
            }
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .child(icon("file", 14., c.dim))
                .child(
                    cut(basename(&hit.path).to_string())
                        .flex_none()
                        .max_w(gpui::relative(0.6))
                        .when(current && focused, |el| el.font_weight(FontWeight::SEMIBOLD)),
                )
                .child(cut(dirname(&hit.path).unwrap_or_default().to_string()).flex_1().text_right().text_color(c.dim)),
        )
        .child(cut(best_line(&hit.text, &dialog.question).to_string()).pl(px(20.)).text_color(c.dim))
        .into_any_element()
}

impl EventEmitter<DismissEvent> for MeaningDialog {}

impl Modal for MeaningDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { height: Some(0.85), ..Frame::new(pick("뜻으로 문서 찾기", "Find documents by meaning")).width(860.) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = vec![self.input.read(cx).focus.clone()];
        if self.can_start(cx) {
            stops.push(self.buttons[0].clone());
        }
        if !self.hits.is_empty() {
            stops.extend([self.results_focus.clone(), self.buttons[2].clone(), self.buttons[3].clone()]);
        }
        stops.extend([self.buttons[1].clone(), self.buttons[4].clone()]);
        stops
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let find = cx.listener(|this, _: &Press, window, cx| this.start(window, cx));
        let off = !self.can_start(cx);
        let (status, bad) = self.status();
        let service = Commander::handle(cx).read(cx).ai.service(Purpose::Embedding);
        let note = match service {
            Ok(service) if service.address.reach == Reach::ThisComputer => {
                pick("질문은 이 컴퓨터의 서버로만 보냅니다.", "The question goes only to a server on this computer.").to_string()
            }
            Ok(service) => match lang() {
                Lang::Ko => format!("\"찾기\"를 누르면 입력한 문장을 {}에 보냅니다.", service.address.host()),
                Lang::En => format!("\"Find\" sends what you typed to {}.", service.address.host()),
            },
            Err(e) => error_text(&e),
        };
        let passage = self.hits.get(self.index).map(|hit| {
            div()
                .id(("passage", self.index))
                .flex_none()
                .h(px(130.).min(window.viewport_size().height * 0.2))
                .overflow_y_scroll()
                .p(px(8.))
                .border_1()
                .border_color(c.line)
                .rounded(px(4.))
                .bg(c.raised)
                .children(hit.text.lines().map(|line| div().child(line.to_string())))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(field(&self.input, window, cx).flex_1().min_w_0())
                    .child(button("find", pick("찾기", "Find"), Kind::Primary, off, &self.buttons[0], find)),
            )
            .child(div().text_size(px(12.)).text_color(c.dim).child(note))
            .child(div().id("status").role(Role::Status).text_color(if bad { c.bad } else { c.dim }).child(status))
            .child(self.render_results(window, cx))
            .children(passage)
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let none = self.hits.is_empty();
        let folders = cx.listener(|this, _: &Press, window, cx| this.folders(window, cx));
        let go = cx.listener(|this, _: &Press, _, cx| this.go(cx));
        let view = cx.listener(|this, _: &Press, window, cx| this.view(window, cx));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .child(button("folders", pick("폴더 관리", "Folders"), Kind::Normal, false, &self.buttons[1], folders))
            .child(div().flex_1())
            .child(button("go", pick("목록에서 보기", "Show in list"), Kind::Normal, none, &self.buttons[2], go))
            .child(button("view", pick("내용 보기 (F3)", "View (F3)"), Kind::Normal, none, &self.buttons[3], view))
            .child(button("close", t("btn.close"), Kind::Normal, false, &self.buttons[4], close));
        Some(row.into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if chord == "F3" {
            if !e.is_held {
                self.view(window, cx);
            }
            return true;
        }
        if self.input.read(cx).focus.is_focused(window) {
            match chord.as_str() {
                "Enter" if !e.is_held => self.start(window, cx),
                "Enter" => {}
                "Down" if !self.hits.is_empty() => self.results_focus.focus(window, cx),
                _ => return false,
            }
            cx.notify();
            return true;
        }
        if !self.results_focus.is_focused(window) {
            return false;
        }
        let here = self.index as isize;
        let page = self.list.page_rows_of(ROW_H) as isize;
        let to = match chord.as_str() {
            "Up" => here - 1,
            "Down" => here + 1,
            "PageUp" => here - page,
            "PageDown" => here + page,
            "Home" => 0,
            "End" => isize::MAX,
            "Enter" => {
                if !e.is_held {
                    self.go(cx);
                }
                return true;
            }
            _ => return false,
        };
        self.move_to(to, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_with_the_words_of_the_question() {
        let text = "제1조 목적\n환불은 14일 안에 할 수 있다.\n끝";
        assert_eq!(best_line(text, "환불이 되는 계약서"), "환불은 14일 안에 할 수 있다.");
        assert_eq!(best_line(text, "고양이"), "제1조 목적");
        assert_eq!(best_line("", "환불"), "");
    }
}
