//! The folders whose documents can be found by meaning: adding, updating, removing.
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use cmdr_index::{Folder, Index, covers};
use gpui::{
    AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Role, Subscription, Window,
    div, prelude::*, px,
};

use crate::app::Commander;
use crate::features::meaning::index_error;
use crate::format::{format_date, group};
use crate::i18n::{Lang, lang, pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

const ADD: usize = 0;
const UPDATE: usize = 1;
const REMOVE: usize = 2;
const STOP: usize = 3;
const CLOSE: usize = 4;

pub struct IndexFoldersDialog {
    /// Of the file list, offered to be added.
    current: String,
    /// None while looking.
    folders: Option<Vec<Folder>>,
    index: usize,
    problem: Option<String>,
    /// What the job was doing at the last look: nothing, reading, sending. The folders are read again
    /// after each step.
    phase: Option<bool>,
    list: FocusHandle,
    buttons: [FocusHandle; 5],
    _app: Subscription,
}

impl IndexFoldersDialog {
    pub fn new(current: String, cx: &mut Context<Self>) -> Self {
        let app = cx.observe(&Commander::handle(cx), |this, app, cx| {
            let phase = app.read(cx).meaning.job.as_ref().map(|job| job.sending);
            if this.phase != phase && phase != Some(false) {
                this.reload(cx);
            }
            this.phase = phase;
            cx.notify();
        });
        // The app cannot be read while it opens this.
        cx.spawn(async move |this, cx| {
            let mut first = true;
            while this
                .update(cx, |this, cx| {
                    if first {
                        this.reload(cx);
                    } else if this.phase.is_some() {
                        // For the numbers of the job.
                        cx.notify();
                    }
                })
                .is_ok()
            {
                first = false;
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
        })
        .detach();
        Self {
            current,
            folders: None,
            index: 0,
            problem: None,
            phase: None,
            list: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            _app: app,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.change(cx, |_| Ok(()), None);
    }

    /// Changes the index in the background and reads the folders again. Then brings `update` up to
    /// date.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Index) -> Result<(), cmdr_index::Error> + Send + 'static,
        update: Option<String>,
    ) {
        let app = Commander::handle(cx);
        let (dir, model) = (app.read(cx).data_dir.clone(), app.read(cx).embedding_space());
        self.phase = app.read(cx).meaning.job.as_ref().map(|job| job.sending);
        let folders = cx.background_spawn(async move {
            let mut index = Index::open(&dir)?;
            work(&mut index)?;
            index.folders(&model)
        });
        cx.spawn(async move |this, cx| {
            let folders = folders.await;
            this.update(cx, |this, cx| {
                match folders {
                    Ok(folders) => {
                        if let Some(at) = update.as_ref().and_then(|path| folders.iter().position(|f| f.path == *path)) {
                            this.index = at;
                        }
                        this.index = this.index.min(folders.len().saturating_sub(1));
                        this.folders = Some(folders);
                        this.problem = None;
                    }
                    Err(e) => this.problem = Some(index_error(&e)),
                }
                cx.notify();
            })
            .ok();
            let Some(path) = update else { return };
            cx.update(|cx| {
                let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
                window.update(cx, |_, window, cx| app.update(cx, |app, cx| app.update_index(&path, window, cx))).ok();
            });
        })
        .detach();
    }

    fn selected(&self) -> Option<&Folder> {
        self.folders.as_ref()?.get(self.index)
    }

    fn running(&self, cx: &App) -> bool {
        Commander::handle(cx).read(cx).meaning.job.is_some()
    }

    /// Why the folder of the list cannot be added.
    fn refusal(&self, cx: &App) -> Option<&'static str> {
        let app = Commander::handle(cx);
        let app = app.read(cx);
        // Everything a person has is more than they would want to send.
        if Path::new(&self.current).parent().is_none() || covers(&self.current, &app.home) {
            return Some(pick("홈 폴더나 드라이브 전체는 추가할 수 없습니다.", "The home folder or a whole drive cannot be added."));
        }
        let there = self.folders.as_ref()?.iter().any(|f| covers(&f.path, &self.current));
        there.then(|| pick("현재 폴더는 이미 들어 있습니다.", "The current folder is already included."))
    }

    fn can_add(&self, cx: &App) -> bool {
        self.folders.is_some() && !self.running(cx) && self.refusal(cx).is_none()
    }

    // The buttons that are pressed here go away or are disabled, so the list gets the focus.

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_add(cx) {
            self.list.focus(window, cx);
            let folder = self.current.clone();
            self.change(cx, move |index| index.add(&folder).map(|_| ()), Some(self.current.clone()));
        }
    }

    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected().map(|f| f.path.clone()) else { return };
        self.list.focus(window, cx);
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| app.update(cx, |app, cx| app.update_index(&path, window, cx)));
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected().map(|f| f.path.clone()) else { return };
        if self.running(cx) {
            return;
        }
        self.list.focus(window, cx);
        let (app, this) = (Commander::handle(cx), cx.entity());
        window.defer(cx, move |window, cx| {
            let text = match lang() {
                Lang::Ko => format!("{path}\n\n이 폴더의 색인을 지웁니다. 문서는 그대로 남습니다. 다시 추가하면 문서를 다시 보내야 합니다."),
                Lang::En => format!("{path}\n\nDeletes the index of this folder. The documents stay. To add it again they have to be sent again."),
            };
            let (title, ok) = (pick("색인에서 제거", "Remove from the index"), pick("제거", "Remove"));
            let answer = app.update(cx, |app, cx| app.ask(title.into(), text, ok.into(), window, cx));
            cx.spawn(async move |cx| {
                if answer.await.is_ok() {
                    app.update(cx, |app, _| app.meaning.message = None);
                    this.update(cx, |this, cx| this.change(cx, move |index| index.remove(&path), None));
                }
            })
            .detach();
        });
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.focus(window, cx);
        let app = Commander::handle(cx);
        cx.defer(move |cx| app.update(cx, |app, cx| app.stop_index(cx)));
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        let n = self.folders.as_ref().map_or(0, Vec::len);
        self.index = index.clamp(0, n.saturating_sub(1) as isize) as usize;
        cx.notify();
    }

    fn status(&self, cx: &App) -> (String, bool) {
        if let Some(problem) = &self.problem {
            return (problem.clone(), true);
        }
        let app = Commander::handle(cx);
        let meaning = &app.read(cx).meaning;
        let Some(job) = &meaning.job else { return meaning.message.clone().unwrap_or_default() };
        let (done, all) = (group(job.done.load(Ordering::Relaxed) as u64), group(job.all as u64));
        let text = match (lang(), job.sending) {
            (Lang::Ko, false) => format!("문서를 읽는 중: {done}개"),
            (Lang::Ko, true) => format!("보내는 중: 조각 {all}개 중 {done}개"),
            (Lang::En, false) => format!("Reading documents: {done}"),
            (Lang::En, true) => format!("Sending: {done} of {all} passages"),
        };
        (format!("{text} ({})", job.folder), false)
    }
}

fn state(folder: &Folder) -> String {
    let (n, waiting) = (group(folder.documents as u64), group(folder.waiting as u64));
    let when = match folder.scanned_ms {
        Some(ms) => format_date(Some(ms)),
        None => pick("아직 읽지 않음", "not read yet").into(),
    };
    let rest = match lang() {
        _ if folder.waiting == 0 => String::new(),
        Lang::Ko => format!(", 보내지 않은 조각 {waiting}개"),
        Lang::En => format!(", {waiting} passages not sent"),
    };
    match lang() {
        Lang::Ko => format!("문서 {n}개{rest}, 마지막 확인: {when}"),
        Lang::En => format!("{n} documents{rest}, last checked: {when}"),
    }
}

impl EventEmitter<DismissEvent> for IndexFoldersDialog {}

impl Modal for IndexFoldersDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("뜻으로 찾을 폴더", "Folders to find by meaning")).width(660.)
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = Vec::new();
        let (any, running) = (self.selected().is_some(), self.running(cx));
        if any {
            stops.push(self.list.clone());
        }
        if self.can_add(cx) {
            stops.push(self.buttons[ADD].clone());
        }
        if any && !running {
            stops.extend([self.buttons[UPDATE].clone(), self.buttons[REMOVE].clone()]);
        }
        if running {
            stops.push(self.buttons[STOP].clone());
        }
        stops.push(self.buttons[CLOSE].clone());
        stops
    }

    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.list.clone())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.list.is_focused(window) {
            return false;
        }
        let here = self.index as isize;
        match chord_of(e).as_str() {
            "Up" => self.move_to(here - 1, cx),
            "Down" => self.move_to(here + 1, cx),
            "Delete" if !e.is_held => self.remove(window, cx),
            "Enter" if !e.is_held => self.update(window, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.list.is_focused(window);
        let rows = self.folders.iter().flatten().enumerate().map(|(ix, folder)| {
            let press = cx.listener(move |this, _, window, cx| {
                this.move_to(ix as isize, cx);
                this.list.focus(window, cx);
                window.prevent_default();
            });
            div()
                .id(("folder", ix))
                .role(Role::ListItem)
                .aria_label(folder.path.clone())
                .flex()
                .flex_col()
                .flex_none()
                .px(px(8.))
                .py(px(4.))
                .when(ix == self.index, |el| el.bg(c.cursor))
                .on_mouse_down(MouseButton::Left, press)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(icon("folder", 14., c.accent))
                        .child(cut(folder.path.clone())),
                )
                .child(cut(state(folder)).pl(px(20.)).text_color(c.dim))
        });
        let rows: Vec<_> = rows.collect();
        let empty = self.folders.as_ref().is_some_and(Vec::is_empty);
        let none = pick("추가한 폴더가 없습니다.", "No folders yet.");
        let intro = pick(
            "추가한 폴더에 있는 문서(txt, md, csv, html, docx, pptx, xlsx, odt, hwp, hwpx, pdf)의 본문을 임베딩 모델로 보내 색인을 만듭니다. \
             이 컴퓨터 밖으로 보낼 때는 먼저 확인을 받습니다. 색인은 이 컴퓨터에만 저장합니다. 숨긴 항목과 보호 대상은 읽지 않습니다.",
            "The text of the documents in these folders (txt, md, csv, html, docx, pptx, xlsx, odt, hwp, hwpx, pdf) goes to the embedding model to make an index. \
             You are asked before anything leaves this computer. The index stays on this computer. Hidden and protected items are not read.",
        );
        let (status, bad) = self.status(cx);
        let current = format!("{}: {}", pick("현재 폴더", "Current folder"), self.current);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_color(c.dim).child(intro))
            .child(
                div()
                    .id("folders")
                    .role(Role::List)
                    .aria_label(pick("폴더", "Folders"))
                    .track_focus(&self.list)
                    .flex()
                    .flex_col()
                    .h(px(190.).min(window.viewport_size().height * 0.3))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(if focused { c.accent } else { c.line })
                    .rounded(px(4.))
                    .when(empty, |el| el.child(div().p(px(10.)).text_color(c.dim).child(none)))
                    .children(rows),
            )
            .child(cut(current).text_color(c.dim))
            .children(self.refusal(cx).map(|text| div().text_color(c.dim).child(text)))
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .min_h(px(36.))
                    .text_color(if bad { c.bad } else { c.text })
                    .child(status),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (any, running) = (self.selected().is_some(), self.running(cx));
        let add = cx.listener(|this, _: &Press, window, cx| this.add(window, cx));
        let update = cx.listener(|this, _: &Press, window, cx| this.update(window, cx));
        let remove = cx.listener(|this, _: &Press, window, cx| this.remove(window, cx));
        let stop = cx.listener(|this, _: &Press, window, cx| this.stop(window, cx));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let b = &self.buttons;
        let kind = if any { Kind::Normal } else { Kind::Primary };
        let main = if any { Kind::Primary } else { Kind::Normal };
        let row = div()
            .flex()
            .flex_1()
            .gap(px(8.))
            .child(button("add", pick("현재 폴더 추가", "Add current folder"), kind, !self.can_add(cx), &b[ADD], add))
            .child(div().flex_1())
            .child(match running {
                true => button("stop", pick("중지", "Stop"), Kind::Normal, false, &b[STOP], stop),
                false => button("update", pick("갱신", "Update"), main, !any, &b[UPDATE], update),
            })
            .child(button("remove", pick("제거", "Remove"), Kind::Normal, !any || running, &b[REMOVE], remove))
            .child(button("close", t("btn.close"), Kind::Normal, false, &b[CLOSE], close));
        Some(row.into_any_element())
    }
}
