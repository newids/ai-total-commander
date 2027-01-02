//! The modular panes (UI_UX_설계계획.md): presets, showing and hiding panes, the folder tree, the
//! file preview and what follows the cursor.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cmdr_core::{Entry, OpKind, list_dir, roots};
use gpui::{Context, FocusHandle, KeyDownEvent, Pixels, ScrollHandle, Task, Window, point, prelude::*, px};

use crate::app::{Commander, Side};
use crate::commands::{Command, by_id, with_keys};
use crate::features::viewer;
use crate::i18n::{pick, t};
use crate::keymap::chord_of;
use crate::paths::{basename, dirname, resolve_path};
use crate::sort::{SortKey, sort_entries};
use crate::state::file_preview::{Content, PreviewTab, StopOnDrop, Subject, load, measure};
use crate::state::layout::{Edge, Forced, Layout, Shown, ViewMode, active_list, remember};
use crate::state::tab::{Load, Pane, Tab};
use crate::state::tree::{FolderTree, folders};
use crate::ui::picker::{PickItem, Picker};

/// How long the cursor has to rest before its file is read.
const REST: Duration = Duration::from_millis(80);
/// How far one key press moves the edge of a pane.
const EDGE_STEP: f32 = 16.;
/// How far an arrow key scrolls the properties.
const SCROLL_STEP: f32 = 23.;

pub const COMMANDS: &[Command] = &[
    Command::new("layout.preset1", ("프리셋 1: 파일 목록", "Preset 1: file list"), &[], |app, w, cx| app.preset(1, w, cx)),
    Command::new("layout.preset2", ("프리셋 2: 듀얼페인", "Preset 2: two lists"), &[], |app, w, cx| app.preset(2, w, cx)),
    Command::new("layout.preset3", ("프리셋 3: 파일 목록과 프리뷰", "Preset 3: list and preview"), &[], |app, w, cx| {
        app.preset(3, w, cx);
    }),
    Command::new("layout.preset4", ("프리셋 4: 프리뷰", "Preset 4: preview"), &[], |app, w, cx| app.preset(4, w, cx)),
    Command::new("layout.nav", ("사이드바와 폴더 트리 표시", "Toggle sidebar and folder tree"), &["Ctrl+B"], |app, w, cx| {
        app.toggle_nav(w, cx);
    }),
    Command::new("layout.preview", ("프리뷰 표시", "Toggle preview"), &["F9"], |app, w, cx| app.toggle_preview(w, cx)),
    Command::new("layout.props", ("속성 표시", "Toggle properties"), &["Ctrl+Shift+I"], |app, w, cx| {
        app.toggle_props(w, cx);
    }),
    Command::new("layout.list2", ("파일목록2 표시", "Toggle second list"), &["Ctrl+Shift+D"], |app, w, cx| {
        app.toggle_list2(w, cx);
    }),
    Command::new("layout.focusTree", ("폴더 트리로 이동", "Go to folder tree"), &["Ctrl+Shift+T"], |app, w, cx| {
        app.focus_tree(w, cx);
    }),
    Command::new("layout.focusPreview", ("프리뷰로 이동", "Go to preview"), &["Ctrl+Shift+Y"], |app, w, cx| {
        app.focus_preview(w, cx);
    }),
    Command::new("layout.nextPane", ("다음 페인으로", "Next pane"), &["Ctrl+F6"], |app, w, cx| app.cycle(1, w, cx)),
    Command::new("layout.previousPane", ("이전 페인으로", "Previous pane"), &["Ctrl+Shift+F6"], |app, w, cx| {
        app.cycle(-1, w, cx);
    }),
    Command::new("layout.clearRecent", ("최근 파일과 최근 폴더 기록 지우기", "Clear recent files and folders"), &[], |app, _, cx| {
        app.clear_recent(cx);
    }),
    Command::new("layout.favorites", ("즐겨찾기 열기", "Open favorites"), &["Ctrl+D"], |app, w, cx| app.pick_folder(true, w, cx)),
    Command::new("layout.favorite", ("현재 폴더를 즐겨찾기에 추가/제거", "Add or remove favorite"), &["Ctrl+Shift+F"], |app, _, cx| {
        app.toggle_favorite(cx);
    }),
    Command::new("layout.icons", ("보기: 아이콘", "View: icons"), &["Ctrl+1"], |app, _, cx| app.view_as(ViewMode::Icons, cx)),
    Command::new("layout.list", ("보기: 목록", "View: list"), &["Ctrl+2"], |app, _, cx| app.view_as(ViewMode::List, cx)),
    Command::new("layout.tree", ("보기: 계층", "View: tree"), &["Ctrl+3"], |app, _, cx| app.view_as(ViewMode::Tree, cx)),
    Command::new("layout.gallery", ("보기: 갤러리", "View: gallery"), &["Ctrl+4"], |app, _, cx| {
        app.say(pick("갤러리 보기는 아직 지원하지 않습니다.", "There is no gallery view yet."), false, cx);
    }),
    Command::new("layout.linked", ("파일목록2: 독립 목록/연결 목록 전환", "Second list: independent or linked"), &[], |app, w, cx| {
        app.set_linked(!app.layout.linked, w, cx);
    }),
    Command::new("layout.classic", ("기존 2패널 화면으로 돌아가기", "Back to the two-pane screen"), &[], |app, w, cx| {
        app.set_linked(false, w, cx);
        app.layout.set_classic();
        app.arrange(w, cx);
    }),
];

/// What the panes around the lists need besides the saved [`Layout`].
pub struct Panels {
    /// As drawn last.
    pub shown: Shown,
    pub tree: FolderTree,
    pub tree_focus: FocusHandle,
    pub preview_focus: FocusHandle,
    pub props_focus: FocusHandle,
    pub props_scroll: ScrollHandle,
    /// The first one follows the cursor; the others stay.
    pub tabs: Vec<PreviewTab>,
    pub tab: usize,
    /// Row of the quick start.
    pub start_row: usize,
    pub read_only: bool,
    /// Where the link under the cursor goes.
    pub link_target: Option<String>,
    /// The edge being dragged, the pointer and the width when that began.
    pub drag: Option<(Edge, Pixels, f32)>,
    pub forced: Forced,
    /// Shown because something was selected, and closed by hand since then.
    props_auto: bool,
    props_closed: bool,
    /// The layout before preset 4, for Escape.
    before: Option<(bool, bool, bool)>,
    subject: Subject,
    seen_path: String,
    linked_to: String,
    /// Gets the cursor in the linked list when it shows the next folder.
    linked_focus: Option<String>,
    /// The independent list while the linked one is shown.
    pub parked: Option<Pane>,
    load: Task<()>,
    size: Option<StopOnDrop>,
}

impl Panels {
    pub fn new(layout: &Layout, cx: &mut Context<Commander>) -> Self {
        let mut tree = FolderTree::default();
        for root in roots() {
            // The home folder is inside another root on Unix.
            if dirname(&root.path).is_none() {
                tree.add_root(&root.path, &root.label);
            }
        }
        Self {
            shown: layout.shown(1280., false, false, Forced::default()),
            tree,
            tree_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            props_focus: cx.focus_handle(),
            props_scroll: ScrollHandle::new(),
            tabs: vec![PreviewTab::new(None, Content::Loading)],
            tab: 0,
            start_row: 0,
            read_only: false,
            link_target: None,
            drag: None,
            forced: Forced::default(),
            props_auto: false,
            props_closed: false,
            before: None,
            subject: Subject::Nothing,
            seen_path: String::new(),
            linked_to: String::new(),
            linked_focus: None,
            parked: None,
            load: Task::ready(()),
            size: None,
        }
    }
}

impl Commander {
    /// Works out what to show. Called before drawing and after every change of the layout.
    pub fn measure_panes(&mut self, window: &Window) {
        let width = f32::from(window.viewport_size().width);
        let (plan, auto) = (self.preview.is_some(), self.panels.props_auto);
        let shown = |forced| self.layout.shown(width, plan, auto, forced);
        let mut forced = self.panels.forced;
        // What would be there anyway follows the window again.
        if !plan {
            forced.nav &= !shown(Forced { nav: false, ..forced }).nav;
            forced.preview &= !shown(Forced { preview: false, ..forced }).preview;
            forced.tree &= !shown(Forced { tree: false, ..forced }).tree;
            forced.props &= !shown(Forced { props: false, ..forced }).props;
        }
        let shown = shown(forced);
        self.panels.forced = forced;
        self.panels.shown = shown;
        let list = self.panels.shown.list_width;
        for side in [0, 1] {
            let cells = match self.layout.views[side] {
                ViewMode::Icons => ((list - 17.) / crate::views::CELL_W).floor().max(1.) as usize,
                _ => 1,
            };
            self.panes[side].tab_mut().cells = cells;
        }
    }

    /// After a change of the layout: the focus must not stay in something that is hidden.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.measure_panes(window);
        let shown = self.panels.shown;
        self.active = active_list(self.active, shown.lists);
        if self.focus_is_hidden(window) || !self.in_side_pane(window) {
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    /// Whether the focus is in a pane that is not shown.
    pub fn focus_is_hidden(&self, window: &Window) -> bool {
        let (p, shown) = (&self.panels, self.panels.shown);
        (p.tree_focus.is_focused(window) && !shown.tree)
            || (p.preview_focus.is_focused(window) && !shown.preview)
            || (p.props_focus.is_focused(window) && !shown.props)
    }

    /// Goes to the next pane that is shown: tree, lists, preview, properties.
    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (p, shown) = (&self.panels, self.panels.shown);
        let list = |side: Side| self.list_inputs[side].read(cx).focus.clone();
        // A linked list without a folder cannot be used.
        let second = shown.lists[1] && !(self.is_linked(1) && self.panes[1].tab().listing.is_none());
        let panes = [
            (shown.tree, p.tree_focus.clone(), None),
            (shown.lists[0], list(0), Some(0)),
            (second, list(1), Some(1)),
            (shown.preview, p.preview_focus.clone(), None),
            (shown.props, p.props_focus.clone(), None),
        ];
        let panes: Vec<_> = panes.into_iter().filter(|(shown, ..)| *shown).collect();
        let aside = self.in_side_pane(window);
        let at = panes.iter().position(|(_, focus, side)| match side {
            Some(side) => !aside && *side == self.active,
            None => focus.is_focused(window),
        });
        let next = (at.unwrap_or(0) as isize + step).rem_euclid(panes.len().max(1) as isize) as usize;
        if let Some((_, focus, side)) = panes.get(next) {
            if let Some(side) = side {
                self.active = *side;
            }
            focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Leaves the two-pane screen. Returns whether that was still the one in use.
    fn enter(&mut self) -> bool {
        !std::mem::replace(&mut self.layout.modular, true)
    }

    fn preset(&mut self, n: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        let now = (self.layout.list1, self.layout.list2, self.layout.preview);
        if n == 4 && now.0 | now.1 {
            self.panels.before = Some(now);
        }
        self.layout.set_preset(n);
        // Asked for by name, so it opens in a narrow window too.
        self.panels.forced.preview = n == 3;
        self.arrange(window, cx);
    }

    fn toggle_nav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.enter() || !self.panels.shown.nav;
        self.layout.nav = on;
        self.panels.forced.nav = on;
        self.panels.forced.tree = on;
        self.arrange(window, cx);
    }

    pub fn toggle_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.panels.shown.tree;
        self.layout.tree = on;
        self.panels.forced.tree = on;
        self.arrange(window, cx);
    }

    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        let on = !self.panels.shown.preview;
        self.layout.preview = on;
        self.panels.forced.preview = on;
        if !on && !self.layout.list1 && !self.layout.list2 {
            self.layout.list1 = true;
        }
        self.arrange(window, cx);
    }

    pub fn toggle_props(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        let on = !self.panels.shown.props;
        self.layout.props = on;
        self.panels.forced.props = on;
        self.panels.props_auto = false;
        self.panels.props_closed = !on;
        self.arrange(window, cx);
    }

    fn toggle_list2(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        self.layout.list2 = !self.layout.list2;
        self.layout.list1 = true;
        self.arrange(window, cx);
    }

    /// Shows the linked or the independent list in the second place. They are two lists: the
    /// independent one keeps its tabs and folders meanwhile.
    pub fn set_linked(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout.linked == on || self.preview.is_some() || self.busy {
            return;
        }
        self.enter();
        self.layout.linked = on;
        self.layout.list1 = true;
        self.layout.list2 = true;
        if on {
            self.park();
            self.active = 0;
        } else if let Some(pane) = self.panels.parked.take() {
            self.panes[1] = pane;
            self.refresh(1, None, cx).detach();
        }
        self.sync_filter(1, cx);
        self.arrange(window, cx);
    }

    /// Puts an empty linked list in place of the independent one.
    pub fn park(&mut self) {
        let blank = self.blank_pane();
        self.panels.parked = Some(std::mem::replace(&mut self.panes[1], blank));
        self.panels.linked_to.clear();
    }

    fn blank_pane(&mut self) -> Pane {
        Pane::new(vec![Tab::new(self.tab_id(), String::new(), SortKey::Name, true)], 0)
    }

    pub fn is_linked(&self, side: Side) -> bool {
        side == 1 && self.layout.linked
    }

    /// The linked list does not go anywhere by itself. The first list goes to the folder above, with
    /// the cursor on the wanted one, and the linked list shows that.
    pub fn load_linked(&mut self, path: &str, focus_name: Option<String>, cx: &mut Context<Self>) -> Task<Load> {
        self.panels.linked_focus = focus_name;
        match dirname(path) {
            Some(up) => self.load(0, up.into(), Some(basename(path).into()), cx),
            None => self.load(0, path.into(), None, cx),
        }
    }

    fn follow_link(&mut self, cx: &mut Context<Self>) {
        let first = self.panes[0].tab();
        if !self.layout.linked || !self.panels.shown.lists[1] || first.loading || first.listing.is_none() {
            return;
        }
        match first.current().filter(|e| e.is_dir).map(|e| e.path.clone()) {
            Some(path) if path != self.panels.linked_to => {
                self.panels.linked_to.clone_from(&path);
                let focus = self.panels.linked_focus.take();
                self.load_tab(1, self.panes[1].tab().id, path, focus, cx).detach();
            }
            // On a file there is no folder to show, and an old one would mislead.
            None if self.active == 0 && !self.panels.linked_to.is_empty() => {
                self.panels.linked_to.clear();
                self.panes[1] = self.blank_pane();
                self.sync_filter(1, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Shows a list that was hidden.
    pub fn show_list(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if side == 1 {
            self.set_linked(false, window, cx);
        }
        if self.layout.modular && !self.panels.shown.lists[side] {
            if side == 0 { self.layout.list1 = true } else { self.layout.list2 = true }
            self.arrange(window, cx);
        }
    }

    pub fn switch_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.shown.lists[self.other()] {
            return self.activate(self.other(), window, cx);
        }
        let text = pick("파일목록2가 숨겨져 있습니다 ({layout.list2}로 표시).", "The second list is hidden ({layout.list2} shows it).");
        self.say(with_keys(text), false, cx);
    }

    fn view_as(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.layout.views[self.active] = mode;
        if mode != ViewMode::Tree {
            self.tab_mut().close_all();
        }
        cx.notify();
    }

    /// The view modes in a list to choose from.
    pub fn pick_view(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(side, window, cx);
        // An empty linked list does not get active.
        if self.active != side {
            return;
        }
        let now = match self.layout.views[side] {
            ViewMode::Icons => "layout.icons",
            ViewMode::List => "layout.list",
            ViewMode::Tree => "layout.tree",
        };
        let item = |c: &'static Command| PickItem { id: c.id.into(), label: c.label().into(), hint: c.shortcut().into() };
        let items: Vec<_> = ["layout.icons", "layout.list", "layout.tree"].iter().filter_map(|id| by_id(id)).map(item).collect();
        self.open_modal(window, cx, |window, cx| {
            let search = move |query: &str| {
                let hit = |i: &&PickItem| query.is_empty() || crate::matching::fuzzy(query, &i.label).is_some();
                items.iter().filter(hit).cloned().collect()
            };
            let run = |id: &str, app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>| app.run(id, window, cx);
            Picker::new(pick("보기", "View"), "", search, run, window, cx).over(side, 360.).at(now)
        });
    }

    // ---- favorites and recent folders ----

    pub fn clear_recent(&mut self, cx: &mut Context<Self>) {
        self.layout.recent.clear();
        self.layout.recent_files.clear();
        self.panels.start_row = 0;
        self.say(pick("최근 파일과 최근 폴더 기록을 지웠습니다.", "Cleared the recent files and folders."), false, cx);
    }

    fn toggle_favorite(&mut self, cx: &mut Context<Self>) {
        let path = self.tab().path.clone();
        let list = &mut self.layout.favorites;
        let text = if let Some(at) = list.iter().position(|p| *p == path) {
            list.remove(at);
            self.layout.favorite_names.remove(&path);
            pick("즐겨찾기에서 제거했습니다.", "Removed from favorites.")
        } else {
            list.push(path);
            pick("즐겨찾기에 추가했습니다.", "Added to favorites.")
        };
        self.say(text, false, cx);
    }

    pub fn pick_folder(&mut self, favorites: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (title, paths) = if favorites {
            (pick("즐겨찾기", "Favorites"), self.layout.favorites.clone())
        } else {
            (pick("최근 위치", "Recent folders"), self.layout.recent.clone())
        };
        if paths.is_empty() {
            let none = if favorites {
                pick("즐겨찾기가 없습니다. {layout.favorite}로 현재 폴더를 추가합니다.", "No favorites. {layout.favorite} adds this folder.")
            } else {
                pick("최근 위치가 없습니다.", "No recent folders.")
            };
            return self.say(with_keys(none), false, cx);
        }
        let names = self.layout.favorite_names.clone();
        self.open_modal(window, cx, |window, cx| {
            let search = move |query: &str| {
                let name = |p: &String| names.get(p).filter(|_| favorites).cloned().unwrap_or_else(|| basename(p).into());
                let item = |p: &String| PickItem { id: p.clone(), label: name(p).into(), hint: p.clone().into() };
                let hit = |p: &&String| {
                    query.is_empty() || [&name(p), *p].iter().any(|text| crate::matching::fuzzy(query, text).is_some())
                };
                paths.iter().filter(hit).map(item).collect()
            };
            let go = |path: &str, app: &mut Commander, _: &mut Window, cx: &mut Context<Commander>| {
                app.load(app.active, path.into(), None, cx).detach();
            };
            Picker::new(title, "", search, go, window, cx)
        });
    }

    pub fn remember_file(&mut self, path: &str) {
        if self.layout.modular {
            remember(&mut self.layout.recent_files, path);
        }
    }

    /// Goes to the folder of a file, with the cursor on the file.
    pub fn go_to_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(dir) = dirname(path) {
            self.load(self.active, dir.into(), Some(basename(path).into()), cx).detach();
        }
    }

    /// The folder the active list is in; for an archive, the one that holds the file.
    pub fn tree_folder(&self) -> String {
        let tab = self.tab();
        tab.archive().and_then(dirname).unwrap_or(&tab.path).to_string()
    }

    // ---- following the cursor ----

    /// Runs after every change of the app: brings the other panes in line with the active list.
    pub fn follow(&mut self, cx: &mut Context<Self>) {
        if !self.layout.modular {
            return;
        }
        let tab = self.pane().tab();
        let Some(path) = tab.listing.as_ref().map(|l| l.path.clone()) else { return };
        if path != self.panels.seen_path {
            let first = self.panels.seen_path.is_empty();
            self.panels.seen_path.clone_from(&path);
            remember(&mut self.layout.recent, &path);
            // The tree has real folders only.
            let folder = self.tree_folder();
            for folder in self.panels.tree.reveal(&folder) {
                self.read_tree(folder, cx);
            }
            if first && path == self.home && self.panels.tree.set_open(&path, true) {
                self.read_tree(path, cx);
            }
            cx.notify();
        }
        let (count, bytes) = self.tab().selection();
        let auto = count > 0 && !self.panels.props_closed && !self.layout.props;
        if auto != self.panels.props_auto {
            self.panels.props_auto = auto;
            cx.notify();
        }
        let current = self.tab().current().cloned();
        let subject = match &current {
            _ if count > 1 => Subject::Many(count, bytes),
            Some(e) => Subject::One(e.path.clone(), e.size, e.modified_ms),
            None => Subject::Nothing,
        };
        if subject != self.panels.subject {
            self.panels.subject = subject.clone();
            self.load_subject(current.clone().filter(|_| matches!(subject, Subject::One(..))), cx);
        }
        if self.preview.is_none() && !self.busy {
            self.follow_link(cx);
        }
    }

    /// Reads what the preview and the properties show.
    fn load_subject(&mut self, entry: Option<Entry>, cx: &mut Context<Self>) {
        self.panels.size = None;
        let Some(entry) = entry else {
            self.panels.load = Task::ready(());
            self.panels.tabs[0] = PreviewTab::new(None, Content::Loading);
            return cx.notify();
        };
        self.panels.load = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let e = entry.clone();
            let loaded = cx.background_spawn(async move { load(&e, false) }).await;
            let is_dir = entry.is_dir && !entry.is_symlink;
            let path = entry.path.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let shown = this.update(cx, |this, cx| {
                this.panels.tabs[0] = PreviewTab::new(Some(entry), loaded.content);
                this.panels.read_only = loaded.read_only;
                this.panels.link_target = loaded.target;
                this.panels.tabs[0].size = loaded.size;
                this.panels.size = Some(StopOnDrop(stop.clone()));
                cx.notify();
            });
            if shown.is_err() || !is_dir || loaded.size.is_some() {
                return;
            }
            let size = cx.background_spawn(async move { measure(Path::new(&path), &stop) }).await;
            this.update(cx, |this, cx| {
                this.panels.tabs[0].size = size;
                cx.notify();
            })
            .ok();
        });
    }

    // ---- folder tree ----

    fn read_tree(&mut self, path: String, cx: &mut Context<Self>) {
        let read = path.clone();
        let list = cx.background_spawn(async move {
            let mut entries = list_dir(&read).map(|l| l.entries).unwrap_or_default();
            sort_entries(&mut entries, SortKey::Name, true);
            folders(&entries)
        });
        cx.spawn(async move |this, cx| {
            let found = list.await;
            this.update(cx, |this, cx| {
                this.panels.tree.set_children(&path, found);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Keeps the tree up to date with a folder that was listed anyway.
    pub fn listed(&mut self, side: Side, cx: &mut Context<Self>) {
        let tab = self.panes[side].tab();
        if let Some(l) = tab.listing.as_ref().filter(|l| self.panels.tree.is_known(&l.path)) {
            let mut dirs: Vec<Entry> = l.entries.iter().filter(|e| e.is_dir && tab.depth(e) == 0).cloned().collect();
            sort_entries(&mut dirs, SortKey::Name, true);
            let path = l.path.clone();
            self.panels.tree.set_children(&path, folders(&dirs));
        }
        for folder in self.panes[side].tab().opened() {
            self.open_inside(side, folder, cx);
        }
    }

    pub fn open_tree_row(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        self.panels.tree.target = None;
        self.panels.tree.move_to(ix as isize);
        let Some(path) = self.panels.tree.current().map(|n| n.folder.path.clone()) else { return };
        if self.panels.tree.set_open(&path, open) {
            self.read_tree(path, cx);
        }
        cx.notify();
    }

    pub fn go_to_tree_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.panels.tree.move_to(ix as isize);
        if let Some(path) = self.panels.tree.current().map(|n| n.folder.path.clone()) {
            self.load(self.active, path, None, cx).detach();
        }
    }

    fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        self.layout.nav = true;
        self.layout.tree = true;
        self.panels.forced.nav = true;
        self.panels.forced.tree = true;
        self.panels.tree_focus.clone().focus(window, cx);
        self.arrange(window, cx);
    }

    pub fn focus_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter();
        self.layout.preview = true;
        self.panels.forced.preview = true;
        self.panels.preview_focus.clone().focus(window, cx);
        self.arrange(window, cx);
    }

    // ---- folders inside the list ----

    fn open_inside(&mut self, side: Side, folder: String, cx: &mut Context<Self>) {
        let id = self.panes[side].tab().id;
        let read = folder.clone();
        let list = cx.background_spawn(async move { list_dir(&read).map(|l| l.entries) });
        cx.spawn(async move |this, cx| {
            let found = list.await;
            this.update(cx, |this, cx| {
                if let Some(tab) = this.panes[side].tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.set_open(&folder, found.ok());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- keys ----

    /// Whether the tree, the preview or the properties have the focus.
    pub fn in_side_pane(&self, window: &Window) -> bool {
        let p = &self.panels;
        [&p.tree_focus, &p.preview_focus, &p.props_focus].iter().any(|focus| focus.is_focused(window))
    }

    /// Arrow keys in the list, for views other than the plain list. Returns whether it was used.
    pub fn view_key(&mut self, chord: &str, cx: &mut Context<Self>) -> bool {
        let side = self.active;
        if !self.tab().filter().is_empty() {
            return false;
        }
        match (self.layout.views[side], chord) {
            (ViewMode::Icons, "Left") => self.tab_mut().move_by(-1),
            (ViewMode::Icons, "Right") => self.tab_mut().move_by(1),
            (ViewMode::Tree, "Left" | "Right") => {
                let tab = self.tab();
                let Some(e) = tab.current().cloned() else { return true };
                let open = tab.is_open(&e);
                match chord {
                    "Right" if e.is_dir && !open => self.open_inside(side, e.path, cx),
                    "Left" if open => self.tab_mut().set_open(&e.path, None),
                    "Left" if tab.depth(&e) > 0 => {
                        let up = tab.visible().position(|p| Some(p.path.as_str()) == dirname(&e.path));
                        if let Some(up) = up.map(|i| i + usize::from(tab.has_up())) {
                            self.tab_mut().move_to(up as isize);
                        }
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Opens or closes a folder inside the list.
    pub fn toggle_inside(&mut self, side: Side, e: &Entry, cx: &mut Context<Self>) {
        if self.panes[side].tab().is_open(e) {
            self.panes[side].tab_mut().set_open(&e.path, None);
        } else {
            self.open_inside(side, e.path.clone(), cx);
        }
        cx.notify();
    }

    /// Keys of the tree, the preview and the properties. Returns whether the key was used.
    pub fn side_pane_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let chord = chord_of(e);
        if matches!(chord.as_str(), "Escape" | "Tab") {
            if self.panels.shown.lists == [false; 2] {
                let (list1, list2, preview) = self.panels.before.take().unwrap_or((true, false, true));
                (self.layout.list1, self.layout.list2, self.layout.preview) = (list1, list2, preview);
                self.measure_panes(window);
            }
            self.active = active_list(self.active, self.panels.shown.lists);
            self.focus_main(window, cx);
            cx.notify();
            return true;
        }
        let used = if matches!(chord.as_str(), "Ctrl+Shift+Left" | "Ctrl+Shift+Right") {
            self.move_edge(if chord.ends_with("Left") { -EDGE_STEP } else { EDGE_STEP }, window);
            true
        } else if self.panels.tree_focus.is_focused(window) {
            self.tree_key(&chord, window, cx)
        } else if self.panels.props_focus.is_focused(window) {
            self.props_key(&chord)
        } else {
            self.preview_key(&chord, window, cx)
        };
        if used {
            cx.notify();
        }
        used
    }

    /// Moves the edge between the focused pane and the lists.
    fn move_edge(&mut self, by: f32, window: &Window) {
        let (p, shown) = (&self.panels, self.panels.shown);
        let (edge, width) = if p.tree_focus.is_focused(window) {
            (Edge::Tree, shown.tree_width + by)
        } else if p.props_focus.is_focused(window) {
            (Edge::Props, shown.props_width - by)
        } else if shown.lists == [false; 2] {
            return;
        } else {
            (Edge::Preview, self.layout.preview_width - by)
        };
        self.layout.set_width(edge, width, window.viewport_size().width.into());
    }

    fn props_key(&mut self, chord: &str) -> bool {
        let scroll = &self.panels.props_scroll;
        let page = f32::from(scroll.bounds().size.height) - SCROLL_STEP;
        let down = match chord {
            "Up" => -SCROLL_STEP,
            "Down" => SCROLL_STEP,
            "PageUp" => -page,
            "PageDown" => page,
            "Home" => -1e6,
            "End" => 1e6,
            _ => return false,
        };
        let y = (scroll.offset().y - px(down)).clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(point(px(0.), y));
        true
    }

    fn tree_key(&mut self, chord: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tree = &mut self.panels.tree;
        tree.target = None;
        let (at, page) = (tree.cursor as isize, tree.list.page_rows() as isize);
        let open = tree.current().is_some_and(|n| n.open);
        match chord {
            "Up" => tree.move_to(at - 1),
            "Down" => tree.move_to(at + 1),
            "PageUp" => tree.move_to(at - page),
            "PageDown" => tree.move_to(at + page),
            "Home" => tree.move_to(0),
            "End" => tree.move_to(isize::MAX),
            "Right" if open => tree.move_to(at + 1),
            "Right" => self.open_tree_row(at as usize, true, cx),
            "Left" if open => self.open_tree_row(at as usize, false, cx),
            "Left" => tree.go_up(),
            "Enter" => {
                self.go_to_tree_row(at as usize, cx);
                self.focus_main(window, cx);
            }
            _ => return false,
        }
        true
    }

    fn preview_key(&mut self, chord: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let at = self.panels.tab;
        match chord {
            "Ctrl+T" => self.pin_preview(cx),
            "Ctrl+W" => self.close_preview_tab(at),
            "Ctrl+Tab" => self.panels.tab = (at + 1) % self.panels.tabs.len(),
            "F3" => self.view_preview(window, cx),
            "Enter" if matches!(self.panels.tabs[at].content, Content::CloudOnly) => self.download_preview(cx),
            _ if at == 0 && self.panels.subject == Subject::Nothing => {
                let n = self.start_items().len();
                match chord {
                    "Up" => self.panels.start_row = self.panels.start_row.saturating_sub(1),
                    "Down" => self.panels.start_row = (self.panels.start_row + 1).min(n.saturating_sub(1)),
                    "Enter" => self.open_start_row(self.panels.start_row, window, cx),
                    _ => return false,
                }
            }
            _ => {
                let list = &self.panels.tabs[at].list;
                let page = list.page_rows() as isize;
                let rows = match chord {
                    "Up" => -1,
                    "Down" => 1,
                    "PageUp" => -page,
                    "PageDown" => page,
                    "Home" => -1_000_000,
                    "End" => 1_000_000,
                    _ => return false,
                };
                list.scroll_by(rows);
            }
        }
        true
    }

    // ---- preview ----

    pub fn has_quick_start(&self) -> bool {
        self.panels.tab == 0 && self.panels.subject == Subject::Nothing
    }

    pub fn subject(&self) -> &Subject {
        &self.panels.subject
    }

    /// The name a favorite has, or the one of the file or folder.
    pub fn favorite_name<'a>(&'a self, path: &'a str) -> &'a str {
        self.layout.favorite_names.get(path).map_or_else(|| basename(path), String::as_str)
    }

    /// Whether it is a folder, and the path.
    pub fn start_items(&self) -> Vec<(bool, String)> {
        let files = self.layout.recent_files.iter().take(5).map(|p| (false, p.clone()));
        let mut dirs: Vec<&String> = self.layout.favorites.iter().collect();
        dirs.extend(self.layout.recent.iter().filter(|p| !self.layout.favorites.contains(p) && **p != self.tab().path));
        files.chain(dirs.into_iter().take(8).map(|p| (true, p.clone()))).collect()
    }

    pub fn open_start_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.start_items().get(ix) {
            Some((true, path)) => self.load(self.active, path.clone(), None, cx).detach(),
            Some((false, path)) => self.go_to_file(&path.clone(), cx),
            None => return,
        }
        self.panels.start_row = 0;
        if self.panels.shown.lists != [false; 2] {
            self.focus_main(window, cx);
        }
    }

    /// Keeps what is shown in a tab of its own.
    pub fn pin_preview(&mut self, cx: &mut Context<Self>) {
        let tab = &self.panels.tabs[self.panels.tab];
        let Some(entry) = tab.entry.clone() else { return };
        let mut copy = PreviewTab::new(Some(entry), tab.content.clone());
        copy.size = tab.size;
        self.panels.tabs.push(copy);
        self.panels.tab = self.panels.tabs.len() - 1;
        cx.notify();
    }

    pub fn close_preview_tab(&mut self, at: usize) {
        if at > 0 && at < self.panels.tabs.len() {
            self.panels.tabs.remove(at);
            if self.panels.tab >= at {
                self.panels.tab -= 1;
            }
        }
    }

    /// Shows a file that is only in the cloud, which downloads it.
    pub fn download_preview(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.panels.tabs[self.panels.tab];
        let Some(entry) = tab.entry.clone() else { return };
        tab.content = Content::Loading;
        cx.notify();
        let path = entry.path.clone();
        let read = cx.background_spawn(async move { load(&entry, true).content });
        cx.spawn(async move |this, cx| {
            let content = read.await;
            this.update(cx, |this, cx| {
                // Wherever it is by now: pinned, or still under the cursor.
                for tab in &mut this.panels.tabs {
                    let same = tab.entry.as_ref().is_some_and(|e| e.path == path);
                    if same && matches!(tab.content, Content::Loading | Content::CloudOnly) {
                        tab.content = content.clone();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The whole viewer for what the preview shows.
    pub fn view_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.panels.tabs[self.panels.tab].entry.clone().filter(|e| !e.is_dir) {
            viewer::show(self, e, window, cx);
        }
    }

    // ---- copying with one list ----

    /// Whether the other list shows a folder that files can go to. The linked list shows what is
    /// under the cursor, often the very folder to be copied.
    pub fn has_target(&self) -> bool {
        self.panels.shown.lists[self.other()] && !self.is_linked(self.other())
    }

    /// Without a folder to go to in the other list, the person is asked for one.
    pub fn transfer_to(&mut self, kind: OpKind, items: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let linked = self.is_linked(self.other());
        let other = self.panels.parked.as_ref().filter(|_| linked).unwrap_or(&self.panes[self.other()]);
        let inside = self.tab().archive().is_some();
        let start = match other.tab().archive() {
            Some(archive) => dirname(archive).unwrap_or_default().to_string(),
            None => other.tab().path.clone(),
        };
        let (base, home) = (self.tree_folder(), self.home.clone());
        let n = items.len();
        let (title, ok) = if inside {
            (pick("압축을 풀 폴더", "Extract to"), pick("압축 풀기", "Extract"))
        } else if kind == OpKind::Copy {
            (pick("복사할 폴더", "Copy to"), pick("복사", "Copy"))
        } else {
            (pick("이동할 폴더", "Move to"), pick("이동", "Move"))
        };
        self.open_modal(window, cx, |window, cx| {
            crate::dialogs::prompt::PromptDialog::new(title.into(), "transfer.target", ok.into(), window, cx)
                .context(match linked {
                    true => pick(
                        &format!("항목 {n}개. 연결 목록은 대상이 되지 않으므로 폴더를 확인해 주세요."),
                        &format!("{n} items. The linked list is not a target, so please check the folder."),
                    )
                    .to_string(),
                    false => pick(&format!("항목 {n}개"), &format!("{n} items")).to_string(),
                })
                .value(&start, cx)
                .on_submit(move |typed, _, window, cx| {
                    let dir = resolve_path(&base, typed.trim(), &home);
                    let items = items.clone();
                    let check = cx.background_spawn(async move { (Path::new(&dir).is_dir(), dir) });
                    cx.spawn_in(window, async move |this, cx| {
                        let (found, dir) = check.await;
                        if !found {
                            return Some(pick("폴더를 찾을 수 없습니다.", "There is no such folder.").to_string());
                        }
                        this.update_in(cx, |this, window, cx| this.transfer_into(kind, &items, &dir, window, cx)).ok();
                        None
                    })
                })
        });
    }

    /// Says so and returns false when entries of several folders are chosen (tree view).
    pub fn one_folder(&mut self, items: &[Entry], cx: &mut Context<Self>) -> bool {
        let path = self.tab().path.clone();
        let one = items.iter().all(|e| dirname(&e.path) == Some(&path));
        if !one {
            self.say(t("msg.oneFolder"), true, cx);
        }
        one
    }
}
