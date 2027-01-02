//! Taking over keys and favorites from wincmd.ini, the settings of Total Commander, and going back
//! to the built-in keys.
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    PathPromptOptions, Pixels, Role, Task, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::commands::{self, Command, by_chord, by_id};
use crate::i18n::{Lang, lang, pick, t};
use crate::icons::icon;
use crate::keymap::{chord_label, chord_of};
use crate::state::wincmd::{self, FolderItem, FolderProblem, Import, KeyItem, KeyProblem};
use crate::theme::theme;
use crate::ui::input::TextInput;
use crate::ui::list::{ListState, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, check_box, cut, field};

pub const COMMANDS: &[Command] = &[
    Command::new("app.importWincmd", ("Total Commander 설정 가져오기", "Import Total Commander settings"), &[], open),
    Command::new("app.resetKeys", ("단축키를 기본값으로 되돌리기", "Restore the default shortcuts"), &[], reset_keys),
];

const WIDTH: f32 = 820.;
const ROW_H: Pixels = px(28.);
/// Below this width of the window the names of Total Commander's commands are left out.
const WIDE: Pixels = px(860.);

const BROWSE: usize = 0;
const READ: usize = 1;
const APPLY: usize = 2;
const CLOSE: usize = 3;

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let chosen = app.tab().current().filter(|e| !e.is_dir && e.name.to_lowercase().ends_with(".ini")).map(|e| e.path.clone());
    let chosen = chosen.filter(|_| app.tab().archive().is_none());
    let known = app.layout.favorites.clone();
    app.open_modal(window, cx, |window, cx| WincmdDialog::new(chosen, known, window, cx));
}

fn reset_keys(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let n = commands::custom_keys().len();
    if n == 0 {
        return app.say(pick("단축키가 이미 기본값입니다.", "The shortcuts are the default ones already."), false, cx);
    }
    let text = match lang() {
        Lang::Ko => format!("바꾼 단축키 {n}개를 지우고 처음의 단축키를 사용합니다. 즐겨찾기는 그대로 둡니다."),
        Lang::En => format!("Removes the {n} changed shortcuts and uses the original ones. The favorites stay."),
    };
    let (title, ok) = (pick("단축키 기본값", "Default shortcuts"), pick("기본값으로", "Restore"));
    let answer = app.ask(title.into(), text, ok.into(), window, cx);
    cx.spawn(async move |this, cx| {
        if answer.await.is_ok() {
            this.update(cx, |app, cx| {
                commands::set_custom_keys(Default::default());
                app.say(pick("단축키를 기본값으로 되돌렸습니다.", "The default shortcuts are in use."), false, cx);
            })
            .ok();
        }
    })
    .detach();
}

impl Commander {
    fn take_over(&mut self, keys: Vec<(String, &'static str)>, folders: Vec<FolderItem>, cx: &mut Context<Self>) {
        let (n, m) = (keys.len(), folders.len());
        let mut custom = commands::custom_keys();
        for (chord, id) in keys {
            if commands::built_in(&chord).is_some_and(|c| c.id == id) {
                custom.remove(&chord);
            } else {
                custom.insert(chord, id.into());
            }
        }
        commands::set_custom_keys(custom);
        for FolderItem { name, path, .. } in folders {
            if !self.layout.favorites.contains(&path) {
                self.layout.favorites.push(path.clone());
                self.layout.favorite_names.insert(path, name);
            }
        }
        let text = match lang() {
            Lang::Ko => format!("단축키 {n}개와 즐겨찾기 {m}개를 가져왔습니다."),
            Lang::En => format!("Imported {n} shortcuts and {m} favorites."),
        };
        self.say(text, false, cx);
        // The keys are on the bar at the bottom too.
        cx.refresh_windows();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Head(bool),
    Key(usize),
    Folder(usize),
}

enum State {
    Looking,
    /// No file was found; the person has to name one.
    Nowhere,
    Reading,
    Read(String),
    Failed(String),
}

pub struct WincmdDialog {
    path: Entity<TextInput>,
    /// The favorites there are.
    known: Vec<String>,
    state: State,
    found: Import,
    /// Of `found`: keys, folders.
    chosen: [Vec<bool>; 2],
    rows: Vec<Row>,
    index: usize,
    list: ListState,
    list_focus: FocusHandle,
    buttons: [FocusHandle; 4],
    task: Task<()>,
}

impl WincmdDialog {
    fn new(chosen: Option<String>, known: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let label = pick("wincmd.ini 파일", "wincmd.ini file");
        let mut this = Self {
            path: cx.new(|cx| TextInput::new(label, "", window, cx)),
            known,
            state: State::Looking,
            found: Import::default(),
            chosen: [Vec::new(), Vec::new()],
            rows: Vec::new(),
            index: 0,
            list: ListState::new(),
            list_focus: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            task: Task::ready(()),
        };
        if let Some(path) = chosen {
            this.set_path(&path, cx);
            this.read(window, cx);
            return this;
        }
        let places = cx.background_spawn(async { wincmd::locations(&wincmd::variable) });
        this.task = cx.spawn_in(window, async move |this, cx| {
            let place = places.await.into_iter().next();
            this.update_in(cx, |this, window, cx| {
                // The person may have typed one meanwhile.
                if !this.text(cx).is_empty() {
                    this.state = State::Nowhere;
                } else if let Some(path) = place {
                    this.set_path(&path.to_string_lossy(), cx);
                    this.read(window, cx);
                } else {
                    this.state = State::Nowhere;
                }
                cx.notify();
            })
            .ok();
        });
        this
    }

    fn text(&self, cx: &App) -> String {
        self.path.read(cx).text().trim().trim_matches('"').to_string()
    }

    fn set_path(&mut self, path: &str, cx: &mut Context<Self>) {
        self.path.update(cx, |input, cx| input.set_text(path, path.len()..path.len(), cx));
    }

    fn can_read(&self, cx: &App) -> bool {
        !matches!(self.state, State::Reading) && !self.text(cx).is_empty()
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_read(cx) {
            return;
        }
        (self.state, self.found, self.rows) = (State::Reading, Import::default(), Vec::new());
        let (path, known) = (self.text(cx), self.known.clone());
        let job = cx.background_spawn({
            let path = path.clone();
            async move {
                // The working folder of the app means nothing to the person.
                if !Path::new(&path).is_absolute() {
                    return Err(std::io::ErrorKind::NotFound.into());
                }
                wincmd::read(Path::new(&path), &wincmd::variable, &known)
            }
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            let found = job.await;
            this.update_in(cx, |this, window, cx| {
                match found {
                    Ok(found) => this.show(path, found, window, cx),
                    Err(e) => this.state = State::Failed(problem(&e)),
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn show(&mut self, path: String, mut found: Import, window: &mut Window, cx: &mut Context<Self>) {
        for item in found.keys.iter_mut().filter(|item| item.problem.is_none()) {
            let now = item.chord.as_deref().and_then(by_chord);
            if now.map(|c| c.id) == item.command {
                item.problem = Some(KeyProblem::Same);
            }
        }
        self.chosen = [
            found.keys.iter().map(|item| item.problem.is_none()).collect(),
            found.folders.iter().map(|item| item.problem.is_none()).collect(),
        ];
        let (keys, folders) = (found.keys.len(), found.folders.len());
        self.rows.clear();
        if keys > 0 {
            self.rows.push(Row::Head(false));
            self.rows.extend((0..keys).map(Row::Key));
        }
        if folders > 0 {
            self.rows.push(Row::Head(true));
            self.rows.extend((0..folders).map(Row::Folder));
        }
        (self.index, self.list, self.found, self.state) = (0, ListState::new(), found, State::Read(path));
        if !self.rows.is_empty() {
            self.list_focus.focus(window, cx);
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = Some(pick("열기", "Open").into());
        let answer = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(paths) => {
                        let Some(path) = paths.and_then(|paths: Vec<PathBuf>| paths.into_iter().next()) else { return };
                        this.set_path(&path.to_string_lossy(), cx);
                        this.read(window, cx);
                    }
                    Err(_) => {
                        let text = "파일 선택 창을 열 수 없습니다. 경로를 직접 입력하세요.";
                        this.state = State::Failed(pick(text, "The file chooser cannot be opened. Type the path instead.").into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the rows of a part can be chosen, and whether they are.
    fn part(&self, folders: bool) -> impl Iterator<Item = (bool, bool)> {
        let keys = self.found.keys.iter().map(|item| item.problem.is_none());
        let rest = self.found.folders.iter().map(|item| item.problem.is_none());
        let able: Vec<bool> = if folders { rest.collect() } else { keys.collect() };
        able.into_iter().zip(self.chosen[usize::from(folders)].iter().copied())
    }

    /// How many are chosen: keys, folders.
    fn counts(&self) -> [usize; 2] {
        [false, true].map(|folders| self.part(folders).filter(|(_, on)| *on).count())
    }

    fn all_chosen(&self, folders: bool) -> Option<bool> {
        let mut able = self.part(folders).filter(|(able, _)| *able).peekable();
        able.peek()?;
        Some(able.all(|(_, on)| on))
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.rows.get(ix) {
            Some(Row::Head(folders)) => {
                let Some(all) = self.all_chosen(*folders) else { return };
                let able: Vec<bool> = self.part(*folders).map(|(able, _)| able && !all).collect();
                self.chosen[usize::from(*folders)] = able;
            }
            Some(Row::Key(at)) if self.found.keys[*at].problem.is_none() => self.chosen[0][*at] ^= true,
            Some(Row::Folder(at)) if self.found.folders[*at].problem.is_none() => self.chosen[1][*at] ^= true,
            _ => return,
        }
        cx.notify();
    }

    fn move_to(&mut self, index: isize, cx: &mut Context<Self>) {
        self.index = index.clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.index);
        cx.notify();
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.counts() == [0, 0] {
            return;
        }
        let keys = self.found.keys.iter().zip(&self.chosen[0]).filter(|(_, on)| **on);
        let keys: Vec<_> = keys.filter_map(|(item, _)| Some((item.chord.clone()?, item.command?))).collect();
        let folders = self.found.folders.iter().zip(&self.chosen[1]).filter(|(_, on)| **on);
        let folders: Vec<_> = folders.map(|(item, _)| item.clone()).collect();
        let app = Commander::handle(cx);
        window.defer(cx, move |_, cx| app.update(cx, |app, cx| app.take_over(keys, folders, cx)));
        cx.emit(DismissEvent);
    }

    fn status(&self) -> (String, bool) {
        let text = match &self.state {
            State::Looking => pick("wincmd.ini를 찾는 중입니다.", "Looking for wincmd.ini."),
            State::Nowhere => pick(
                "wincmd.ini를 찾지 못했습니다. 파일을 선택하거나 경로를 입력하세요. Total Commander의 정보 창에 위치가 나옵니다.",
                "wincmd.ini was not found. Choose the file or type its path. Total Commander shows it in its About window.",
            ),
            State::Reading => pick("읽는 중입니다.", "Reading."),
            State::Failed(text) => return (text.clone(), true),
            State::Read(path) if self.rows.is_empty() => {
                let none = pick("이 파일에는 단축키와 즐겨찾기가 없습니다.", "There are no shortcuts or favorites in this file.");
                return (format!("{none} ({path})"), false);
            }
            State::Read(path) => {
                let files = [path].into_iter().chain(&self.found.others).cloned().collect::<Vec<_>>().join(", ");
                return (format!("{}: {files}", pick("읽은 파일", "Read")), false);
            }
        };
        (text.into(), false)
    }

    fn summary(&self) -> String {
        let [keys, folders] = self.counts();
        match lang() {
            Lang::Ko => format!("가져올 항목: 단축키 {keys}개, 즐겨찾기 {folders}개"),
            Lang::En => format!("To import: {keys} shortcuts, {folders} favorites"),
        }
    }

    fn render_rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let focused = self.list_focus.is_focused(window);
        let wide = window.viewport_size().width >= WIDE;
        let this = cx.entity();
        let rows = virtual_list("wincmd-rows", self.rows.len(), &self.list, move |range: Range<usize>, _, cx| {
            range.map(|ix| draw_row(ix, this.read(cx), wide, &this)).collect()
        });
        div()
            .id("wincmd-items")
            .role(Role::List)
            .aria_label(pick("가져올 항목", "What to import"))
            .track_focus(&self.list_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(110.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .rounded(px(4.))
            .overflow_hidden()
            .when(!self.rows.is_empty(), |el| el.child(rows))
            .into_any_element()
    }
}

fn problem(e: &std::io::Error) -> String {
    use std::io::ErrorKind::{InvalidInput, NotFound, PermissionDenied};
    let text = match e.kind() {
        NotFound => pick(
            "파일을 찾을 수 없습니다. 이 파일이나, 이 파일이 가리키는 다른 설정 파일의 전체 경로를 확인하세요.",
            "The file was not found. Check the full path of it, or of another settings file that it refers to.",
        ),
        PermissionDenied => pick("파일을 읽을 권한이 없습니다.", "There is no permission to read the file."),
        InvalidInput => pick("설정 파일이 아니거나 너무 큽니다.", "This is not a settings file, or it is too large."),
        _ => return format!("{}: {e}", pick("파일을 읽지 못했습니다", "The file could not be read")),
    };
    text.into()
}

fn key_problem(problem: KeyProblem) -> &'static str {
    match problem {
        KeyProblem::Command => pick("대응하는 명령 없음", "No such command here"),
        KeyProblem::Parameters => pick("매개 변수는 지원 안 함", "Parameters not supported"),
        KeyProblem::Key => pick("쓸 수 없는 키", "Key not supported"),
        KeyProblem::Types => pick("글자 입력에 쓰는 키", "Key types a character"),
        KeyProblem::Fixed => pick("바꿀 수 없는 키", "Key cannot be changed"),
        KeyProblem::WindowsKey => pick("Windows 키는 지원 안 함", "Windows key not supported"),
        KeyProblem::Twice => pick("같은 키가 위에 있음", "Key is listed above"),
        KeyProblem::Same => pick("이미 같음", "Same already"),
    }
}

fn folder_problem(problem: FolderProblem) -> &'static str {
    match problem {
        FolderProblem::Other => pick("폴더 이동이 아님", "Not a folder"),
        FolderProblem::Variable => pick("알 수 없는 변수", "Unknown variable"),
        FolderProblem::Path => pick("쓸 수 없는 경로", "Path not supported"),
        FolderProblem::Known => pick("이미 있음", "There already"),
    }
}

/// What a row of a key says about it, and whether that is a warning.
fn key_note(item: &KeyItem) -> (String, bool) {
    if let Some(problem) = item.problem {
        return (key_problem(problem).into(), false);
    }
    match item.chord.as_deref().and_then(by_chord) {
        Some(now) => (format!("{}: {}", pick("지금은", "Now"), now.label()), true),
        None => (String::new(), false),
    }
}

fn draw_row(ix: usize, dialog: &WincmdDialog, wide: bool, this: &Entity<WincmdDialog>) -> AnyElement {
    let c = theme();
    let fixed = |el: Div, width: f32| el.flex_none().w(px(width)).truncate();
    let note = |text: String, warn: bool| fixed(div(), 180.).text_color(if warn { c.warn } else { c.dim }).child(text);
    let (on, able, label, cells) = match dialog.rows[ix] {
        Row::Head(folders) => {
            let on = dialog.all_chosen(folders);
            let n = dialog.chosen[usize::from(folders)].len();
            let name = if folders { pick("즐겨찾기", "Favorites") } else { pick("단축키", "Shortcuts") };
            let label = format!("{name} {n}");
            let cells = vec![cut(label.clone()).flex_1().font_weight(FontWeight::SEMIBOLD)];
            (on == Some(true), on.is_some(), label, cells)
        }
        Row::Key(at) => {
            let item = &dialog.found.keys[at];
            let key = item.chord.as_deref().map_or_else(|| item.key.clone(), chord_label);
            let command = item.command.and_then(by_id).map_or_else(|| item.source.clone(), |c| c.label().into());
            let (text, warn) = key_note(item);
            let label = format!("{key}, {command}, {text}");
            // Without a counterpart the name from the file is enough once.
            let command = if wide && item.command.is_none() { String::new() } else { command };
            let mut cells = vec![fixed(div(), 140.).child(key), cut(command).flex_1()];
            if wide {
                cells.push(fixed(div(), 170.).text_color(c.dim).child(item.source.clone()));
            }
            cells.push(note(text, warn));
            (dialog.chosen[0][at], item.problem.is_none(), label, cells)
        }
        Row::Folder(at) => {
            let item = &dialog.found.folders[at];
            let text = item.problem.map(folder_problem).unwrap_or_default();
            let label = format!("{}, {}, {text}", item.name, item.path);
            let name = fixed(div(), if wide { 220. } else { 160. }).child(item.name.clone());
            let cells = vec![name, cut(item.path.clone()).flex_1().text_color(c.dim), note(text.into(), false)];
            (dialog.chosen[1][at], item.problem.is_none(), label, cells)
        }
    };
    let head = matches!(dialog.rows[ix], Row::Head(_));
    let this = this.clone();
    let press = move |_: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
        this.update(cx, |this, cx| {
            this.move_to(ix as isize, cx);
            this.list_focus.focus(window, cx);
            this.toggle(ix, cx);
        });
        window.prevent_default();
        cx.stop_propagation();
    };
    let mark = div().flex().flex_none().w(px(16.)).when(able, |el| el.child(check_box(on)));
    div()
        .id(("wincmd", ix))
        .role(if able { Role::CheckBox } else { Role::ListItem })
        .aria_label(label)
        .when(able, |el| el.aria_selected(on))
        .flex()
        .items_center()
        .gap(px(10.))
        .w_full()
        .h(ROW_H)
        .px(px(8.))
        .when(head, |el| el.bg(c.raised))
        .when(ix == dialog.index, |el| el.bg(c.cursor))
        .when(!able && !head, |el| el.text_color(c.dim))
        .child(mark)
        .children(cells)
        .on_mouse_down(MouseButton::Left, press)
        .into_any_element()
}

impl EventEmitter<DismissEvent> for WincmdDialog {}

impl Modal for WincmdDialog {
    fn frame(&self, _: &App) -> Frame {
        let title = pick("Total Commander 설정 가져오기", "Import Total Commander settings");
        Frame { height: Some(0.8), ..Frame::new(title).width(WIDTH) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = vec![self.path.read(cx).focus.clone(), self.buttons[BROWSE].clone()];
        if self.can_read(cx) {
            stops.push(self.buttons[READ].clone());
        }
        if !self.rows.is_empty() {
            stops.push(self.list_focus.clone());
        }
        if self.counts() != [0, 0] {
            stops.push(self.buttons[APPLY].clone());
        }
        stops.push(self.buttons[CLOSE].clone());
        stops
    }

    fn initial_focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.path.read(cx).focus.clone())
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if self.path.read(cx).focus.is_focused(window) {
            if chord == "Enter" && !e.is_held {
                self.read(window, cx);
            }
            return chord == "Enter";
        }
        if !self.list_focus.is_focused(window) {
            return false;
        }
        let (here, page) = (self.index as isize, self.list.page_rows_of(ROW_H) as isize);
        match chord.as_str() {
            "Up" => self.move_to(here - 1, cx),
            "Down" => self.move_to(here + 1, cx),
            "PageUp" => self.move_to(here - page, cx),
            "PageDown" => self.move_to(here + page, cx),
            "Home" => self.move_to(0, cx),
            "End" => self.move_to(isize::MAX, cx),
            "Space" if !e.is_held => self.toggle(self.index, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let browse = cx.listener(|this, _: &Press, window, cx| this.browse(window, cx));
        let read = cx.listener(|this, _: &Press, window, cx| this.read(window, cx));
        let (b, rows) = (&self.buttons, !self.rows.is_empty());
        let (status, bad) = self.status();
        let intro = pick(
            "wincmd.ini의 단축키와 디렉터리 즐겨찾기를 가져옵니다. 이 파일은 읽기만 하며, 고른 항목만 적용합니다.",
            "Imports the shortcuts and the directory hotlist of wincmd.ini. The file is only read, and only what you choose is applied.",
        );
        let kind = if rows { Kind::Normal } else { Kind::Primary };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(div().text_color(c.dim).child(intro))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(field(&self.path, window, cx).flex_1().min_w_0())
                    .child(button("browse", pick("파일 선택", "Choose file"), Kind::Normal, false, &b[BROWSE], browse))
                    .child(button("read", pick("읽기", "Read"), kind, !self.can_read(cx), &b[READ], read)),
            )
            .child(
                div()
                    .id("wincmd-status")
                    .role(Role::Status)
                    .text_color(if bad { c.bad } else { c.dim })
                    .child(status),
            )
            .child(self.render_rows(window, cx))
            .when(rows, |el| {
                let taken = self.found.keys.iter().zip(&self.chosen[0]).any(|(item, on)| *on && key_note(item).1);
                let text = pick(
                    "\"지금은\"이 표시된 키는 가져온 뒤 새 명령을 실행합니다. 설정에서 기본값으로 되돌릴 수 있습니다.",
                    "Keys marked \"Now\" will run the new command. The settings can restore the default keys.",
                );
                let line = div().flex().items_center().gap(px(5.)).text_color(c.warn);
                el.child(div().id("wincmd-summary").role(Role::Status).child(self.summary()))
                    .when(taken, |el| el.child(line.child(icon("conflict", 14., c.warn)).child(div().min_w_0().child(text))))
            })
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let none = self.counts() == [0, 0];
        let apply = cx.listener(|this, _: &Press, window, cx| this.apply(window, cx));
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let b = &self.buttons;
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("import", pick("가져오기", "Import"), Kind::Primary, none, &b[APPLY], apply))
            .child(button("close", t("btn.close"), Kind::Normal, false, &b[CLOSE], close));
        Some(row.into_any_element())
    }
}
