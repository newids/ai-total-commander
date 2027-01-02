//! The application state and what commands, views, dialogs and features can do with it
//! (app.svelte.ts). Running plans is in `flow.rs`, dialogs are in `ui/modal.rs`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cmdr_core::{Engine, Entry, home_dir, list_dir, roots};
use gpui::{
    App, Context, Entity, FocusHandle, Global, KeyDownEvent, Pixels, Subscription, Task, Window,
    WindowAppearance, prelude::*, px,
};

use crate::commands::{self, by_chord};
use crate::features::layout::Panels;
use crate::i18n::{self, Lang, core_error, pick, t, tf};
use crate::keymap::chord_of;
use crate::matching::fuzzy;
use crate::paths::{basename, dirname, resolve_path, split_ext};
use crate::sort::{SortKey, sort_entries};
use crate::state::ai::AiSettings;
use crate::state::layout::{Edge, Layout, active_list};
use crate::state::preview::PlanPreview;
use crate::state::saved::{Saved, SavedPane, SavedTab, Widths};
use crate::state::tab::{Load, Message, Pane, Tab};
use crate::theme::{self, Chosen, Theme};
use crate::ui::input::{InputChanged, TextInput};
use crate::ui::modal::OpenModal;
use crate::ui::picker::{PickItem, Picker};

/// 0 is left, 1 is right.
pub type Side = usize;

/// Something to do later with the app.
pub type Continuation = Box<dyn FnOnce(&mut Commander, &mut Window, &mut Context<Commander>)>;

/// A text field that is there only while it is used. Losing the focus ends it.
pub struct Editing {
    pub side: Side,
    pub input: Entity<TextInput>,
    _blur: Subscription,
}

pub struct Commander {
    pub panes: [Pane; 2],
    pub active: Side,
    /// Takes the place of one pane while it is open.
    pub preview: Option<PlanPreview>,
    /// A plan is being checked or run; commands are ignored.
    pub busy: bool,
    /// Bottom to top. See [`Commander::open_modal`].
    pub modals: Vec<OpenModal>,
    pub widths: Widths,
    pub theme: Theme,
    pub themes: Chosen,
    /// A theme being looked at in the theme dialog.
    pub theme_try: Option<String>,
    /// Light or dark, as the system asks for.
    appearance: WindowAppearance,
    pub ai: AiSettings,
    /// API keys. Read from the system only for a request or in the settings.
    pub keys: cmdr_ai::Keys,
    pub home: String,
    /// The keyboard focus of the file lists. Being text fields, they accept input-method text from
    /// the first letter on.
    pub list_inputs: [Entity<TextInput>; 2],
    pub cmdline: Entity<TextInput>,
    pub path_edit: Option<Editing>,
    pub renaming: Option<(Entry, Editing)>,
    /// What runs in the background and what waits for it.
    pub queue: crate::features::queue::Queue,
    /// The search dialog, which keeps its results until the next search.
    pub search: Option<Entity<crate::features::search::SearchDialog>>,
    /// The folder comparison, which keeps its results until they are used.
    pub compare: Option<Entity<crate::features::compare::CompareDialog>>,
    /// Finding documents by meaning.
    pub meaning: crate::features::meaning::Meaning,
    /// AI agents of other programs, and the plans they submit.
    pub agents: crate::features::agents::Agents,
    /// The last plan that was run from the preview, to make a rule of.
    pub last_plan: Option<cmdr_core::Plan>,
    /// The rows of the plan preview, then the buttons below them.
    pub plan_focus: [FocusHandle; 6],
    /// The column being resized, and its width plus the mouse position when that began.
    pub resizing: Option<(SortKey, Pixels)>,
    /// Where a Shift+click range starts.
    pub anchor: usize,
    /// Which panes there are besides the two lists, and how they are arranged.
    pub layout: Layout,
    pub panels: Panels,
    engine: Option<Arc<Engine>>,
    pub data_dir: PathBuf,
    saved: Saved,
    save_later: Task<()>,
    window_size: Option<(f32, f32)>,
    next_tab: u64,
    _subscriptions: Vec<Subscription>,
}

struct AppHandle(Entity<Commander>);

impl Global for AppHandle {}

impl Commander {
    /// The app, for dialogs. `Commander::handle(cx).update(cx, |app, cx| ...)` works in every event
    /// handler and in `body`/`footer`, but not in the closure given to `open_modal`.
    pub fn handle(cx: &App) -> Entity<Self> {
        cx.global::<AppHandle>().0.clone()
    }

    pub fn new(
        data_dir: PathBuf,
        saved: Saved,
        start: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(AppHandle(cx.entity()));
        i18n::set_lang(saved.lang);
        crate::views::find_mono_font(cx);

        let home = home_dir();
        let active = if saved.layout.linked { 0 } else { saved.active.min(1) };
        let mut next_tab = 0;
        let mut pane = |side: Side| {
            let old = saved.panes.get(side).filter(|p| !p.tabs.is_empty()).cloned();
            let first = SavedTab { path: home.clone(), sort_key: SortKey::Name, sort_asc: true };
            let mut old = old.unwrap_or(SavedPane { index: 0, tabs: vec![first] });
            old.index = old.index.min(old.tabs.len() - 1);
            if let Some(start) = start.as_ref().filter(|_| side == active) {
                old.tabs[old.index].path = start.clone();
            }
            let tabs = old.tabs.into_iter().map(|tab| {
                next_tab += 1;
                Tab::new(next_tab, tab.path, tab.sort_key, tab.sort_asc)
            });
            Pane::new(tabs.collect(), old.index)
        };
        let mut panes = [pane(0), pane(1)];

        let engine = match Engine::open(&data_dir) {
            Ok(engine) => Some(Arc::new(engine)),
            Err(e) => {
                panes[active].message = Some(Message { text: journal_error(&e.to_string()), bad: true });
                None
            }
        };

        let list_inputs = [0, 1].map(|_| cx.new(|cx| TextInput::new("list.filter", "", window, cx)));
        let mut subscriptions: Vec<_> = [0, 1]
            .into_iter()
            .map(|side| {
                cx.subscribe_in(&list_inputs[side], window, move |this, _, _: &InputChanged, window, cx| {
                    this.filter_typed(side, window, cx);
                })
            })
            .collect();
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            this.appearance = window.appearance();
            this.apply_theme(cx);
        }));
        // A theme file may have been edited in another window.
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && theme::is_user(this.theme_id()) {
                this.apply_theme(cx);
            }
        }));
        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            let size = window.window_bounds().get_bounds().size;
            this.window_size = Some((size.width.into(), size.height.into()));
            this.save_soon(cx);
        }));
        subscriptions.push(cx.observe_self(|this, cx| {
            this.follow(cx);
            this.save_soon(cx);
        }));
        let app = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            app.update(cx, |app, cx| app.may_close(window, cx)).unwrap_or(true)
        });
        subscriptions.push(cx.on_app_quit(|this, _| {
            this.snapshot().store(&this.data_dir);
            async {}
        }));

        let mut this = Self {
            panes,
            active,
            preview: None,
            busy: false,
            modals: Vec::new(),
            widths: saved.widths,
            theme: saved.theme,
            themes: saved.themes.clone(),
            theme_try: None,
            appearance: window.appearance(),
            ai: saved.ai.clone(),
            keys: cmdr_ai::Keys::default(),
            home,
            list_inputs,
            cmdline: cx.new(|cx| TextInput::new("cmdline.label", "cmdline.placeholder", window, cx)),
            path_edit: None,
            renaming: None,
            queue: crate::features::queue::Queue::new(cx),
            search: None,
            compare: None,
            meaning: Default::default(),
            agents: crate::features::agents::Agents::new(&data_dir, saved.ai.offline, cx),
            last_plan: None,
            plan_focus: std::array::from_fn(|_| cx.focus_handle()),
            resizing: None,
            anchor: 0,
            panels: Panels::new(&saved.layout, cx),
            layout: saved.layout.clone(),
            engine,
            data_dir,
            window_size: saved.window,
            saved,
            save_later: Task::ready(()),
            next_tab,
            _subscriptions: subscriptions,
        };
        commands::set_custom_keys(this.saved.keys.clone());
        this.apply_theme(cx);
        if this.layout.linked {
            this.park();
        }
        this.measure_panes(window);
        this.active = active_list(this.active, this.panels.shown.lists);
        this.focus_main(window, cx);
        this.recover(window, cx);
        for side in [0, 1] {
            if this.is_linked(side) {
                continue;
            }
            let first = this.refresh(side, None, cx);
            cx.spawn(async move |this, cx| {
                first.await;
                this.update(cx, |this, cx| {
                    if this.panes[side].tab().listing.is_none() {
                        this.load(side, this.home.clone(), None, cx).detach();
                    }
                })
                .ok();
            })
            .detach();
        }
        this
    }

    // ---- settings ----

    fn snapshot(&self) -> Saved {
        let tab = |t: &Tab| SavedTab { path: t.path.clone(), sort_key: t.sort_key, sort_asc: t.sort_asc };
        let pane = |p: &Pane| SavedPane { index: p.index, tabs: p.tabs.iter().map(tab).collect() };
        Saved {
            lang: i18n::lang(),
            theme: self.theme,
            themes: self.themes.clone(),
            ai: self.ai.clone(),
            widths: self.widths,
            active: self.active,
            panes: vec![pane(&self.panes[0]), pane(self.panels.parked.as_ref().unwrap_or(&self.panes[1]))],
            window: self.window_size,
            layout: self.layout.clone(),
            keys: commands::custom_keys(),
        }
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        let now = self.snapshot();
        if now == self.saved {
            return;
        }
        self.saved = now;
        self.save_later = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            this.update(cx, |this, _| this.saved.store(&this.data_dir)).ok();
        });
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.apply_theme(cx);
    }

    /// Whether the dark one of the two chosen themes is due.
    pub fn is_dark(&self) -> bool {
        theme::is_dark(self.theme, self.appearance)
    }

    pub fn theme_id(&self) -> &str {
        let chosen = if self.is_dark() { &self.themes.dark } else { &self.themes.light };
        self.theme_try.as_ref().unwrap_or(chosen)
    }

    /// Puts the settings on the screen.
    pub fn apply_theme(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = theme::apply(self.theme_id(), self.is_dark(), &self.data_dir) {
            self.say(tf("theme.problem", &[("e", e.into())]), true, cx);
        }
        cx.refresh_windows();
        cx.notify();
    }

    pub fn switch_language(&mut self, cx: &mut Context<Self>) {
        i18n::set_lang(if i18n::lang() == Lang::Ko { Lang::En } else { Lang::Ko });
        cx.notify();
    }

    // ---- panes ----

    pub fn other(&self) -> Side {
        1 - self.active
    }

    /// The active pane.
    pub fn pane(&self) -> &Pane {
        &self.panes[self.active]
    }

    /// The shown tab of the active pane.
    pub fn tab(&self) -> &Tab {
        self.pane().tab()
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        self.panes[self.active].tab_mut()
    }

    /// The journal and everything that changes files. None when the journal could not be opened.
    pub fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.clone()
    }

    /// Shows a message in the status line of the active pane.
    pub fn say(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.panes[self.active].message = Some(Message { text: text.into(), bad });
        cx.notify();
    }

    /// Makes a pane active and focuses it.
    pub fn activate(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.as_ref().is_some_and(|p| p.side == side) {
            return;
        }
        if self.is_linked(side) && self.panes[side].tab().listing.is_none() {
            return self.focus_main(window, cx);
        }
        self.active = side;
        self.focus_main(window, cx);
        cx.notify();
    }

    /// Focuses the file list, or the plan while one is being previewed.
    pub fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modals.is_empty() {
            self.main_focus(cx).focus(window, cx);
        }
    }

    fn main_focus(&self, cx: &App) -> FocusHandle {
        match self.preview {
            Some(_) => self.plan_focus[0].clone(),
            None if self.panels.shown.lists == [false; 2] => self.panels.preview_focus.clone(),
            None => self.list_inputs[self.active].read(cx).focus.clone(),
        }
    }

    /// Lists a folder in the shown tab. `focus_name` gets the cursor. The task may be detached.
    pub fn load(
        &mut self,
        side: Side,
        path: String,
        focus_name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Load> {
        if self.is_linked(side) {
            return self.load_linked(&path, focus_name, cx);
        }
        self.load_tab(side, self.panes[side].tab().id, path, focus_name, cx)
    }

    pub fn load_tab(
        &mut self,
        side: Side,
        id: u64,
        path: String,
        focus_name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Load> {
        let Some(tab) = self.panes[side].tabs.iter_mut().find(|tab| tab.id == id) else {
            return Task::ready(Load::Stale);
        };
        let seq = tab.begin_load();
        let order = (tab.sort_key, tab.sort_asc);
        cx.notify();
        let listing = cx.background_spawn(async move {
            let mut listing = list_dir(&path).map_err(|e| core_error(&e))?;
            sort_entries(&mut listing.entries, order.0, order.1);
            Ok(listing)
        });
        cx.spawn(async move |this, cx| {
            let result = listing.await;
            this.update(cx, |this, cx| {
                let Some(tab) = this.panes[side].tabs.iter_mut().find(|tab| tab.id == id) else {
                    return Load::Stale;
                };
                let outcome = tab.finish_load(seq, result, order, focus_name.as_deref());
                this.sync_filter(side, cx);
                if outcome == Load::Done {
                    this.listed(side, cx);
                }
                cx.notify();
                outcome
            })
            .unwrap_or(Load::Stale)
        })
    }

    /// Reloads the shown tab. When the folder itself is gone, climbs to the nearest one that opens.
    pub fn refresh(&mut self, side: Side, focus_name: Option<String>, cx: &mut Context<Self>) -> Task<()> {
        let tab = self.panes[side].tab();
        if self.is_linked(side) && tab.listing.is_none() {
            return Task::ready(());
        }
        let (id, mut path) = (tab.id, tab.path.clone());
        let first = self.load_tab(side, id, path.clone(), focus_name, cx);
        cx.spawn(async move |this, cx| {
            let mut outcome = first.await;
            if outcome != Load::Failed {
                return;
            }
            let find = |this: &Self| this.panes[side].tabs.iter().position(|tab| tab.id == id);
            let error = this.update(cx, |this, _| find(this).and_then(|at| this.panes[side].tabs[at].error.clone()));
            while outcome == Load::Failed
                && let Some(up) = dirname(&path).map(Into::into)
            {
                path = up;
                let Ok(next) = this.update(cx, |this, cx| this.load_tab(side, id, path.clone(), None, cx)) else {
                    return;
                };
                outcome = next.await;
            }
            if outcome != Load::Stale {
                this.update(cx, |this, cx| {
                    if let (Some(at), Ok(error)) = (find(this), error) {
                        this.panes[side].tabs[at].error = error;
                        cx.notify();
                    }
                })
                .ok();
            }
        })
    }

    /// Reloads both panes. `focus_name` gets the cursor in the active one.
    pub fn refresh_all(&mut self, focus_name: Option<String>, cx: &mut Context<Self>) -> Task<()> {
        let active = self.active;
        let here = self.refresh(active, focus_name, cx);
        let there = self.refresh(1 - active, None, cx);
        cx.spawn(async move |_, _| {
            here.await;
            there.await;
        })
    }

    /// Puts the cursor of the active pane on an entry, if it is there.
    #[allow(dead_code, reason = "extension point for features")]
    pub fn cursor_to(&mut self, name: &str, cx: &mut Context<Self>) {
        let tab = self.tab_mut();
        tab.cursor_to(Some(name), tab.cursor);
        cx.notify();
    }

    pub fn up(&mut self, cx: &mut Context<Self>) {
        let Some(listing) = &self.tab().listing else { return };
        let Some(parent) = listing.parent.clone() else { return };
        let from = basename(&listing.path).to_string();
        self.load(self.active, parent, Some(from), cx).detach();
    }

    /// Goes into the folder or ZIP file under the cursor, or opens the file with the default app.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.tab().current().cloned() else {
            if self.tab().has_up() {
                self.up(cx);
            }
            return;
        };
        if e.is_dir {
            return self.load(self.active, e.path, None, cx).detach();
        }
        if self.open_archived(&e, window, cx) {
            return;
        }
        self.remember_file(&e.path);
        let open = cx.background_spawn(async move { open_with_default_app(&e.path).map(|()| e.name) });
        cx.spawn(async move |this, cx| {
            let result = open.await;
            this.update(cx, |this, cx| match result {
                Ok(name) => this.say(tf("msg.opened", &[("name", name.into())]), false, cx),
                Err(e) => this.say(e, true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Follows a typed path, relative to the active tab.
    pub fn cd(&mut self, input: &str, cx: &mut Context<Self>) {
        let input = if input.trim().is_empty() { "~" } else { input };
        let path = resolve_path(&self.tab().path, input, &self.home);
        self.load(self.active, path, None, cx).detach();
    }

    pub fn pick_root(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.active = side;
        let found = cx.background_spawn(async { roots() });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                let title = format!("{}: {}", side_name(side), t("pane.drives"));
                this.open_modal(window, cx, |window, cx| {
                    let search = move |query: &str| {
                        let hits = found.iter().filter(|r| {
                            query.is_empty() || fuzzy(query, &format!("{} {}", r.label, r.path)).is_some()
                        });
                        let item = |r: &cmdr_core::Root| PickItem {
                            id: r.path.clone(),
                            label: r.label.clone().into(),
                            hint: r.path.clone().into(),
                        };
                        hits.map(item).collect()
                    };
                    let pick = move |path: &str, app: &mut Commander, _: &mut Window, cx: &mut Context<Commander>| {
                        app.load(side, path.into(), None, cx).detach();
                    };
                    Picker::new(title, "", search, pick, window, cx).over(side, 360.)
                });
            })
            .ok();
        })
        .detach();
    }

    // ---- tabs ----

    pub fn show_tab(&mut self, side: Side, index: usize, cx: &mut Context<Self>) {
        self.panes[side].index = index;
        self.sync_filter(side, cx);
        self.refresh(side, None, cx).detach();
    }

    /// A number for a new tab.
    pub fn tab_id(&mut self) -> u64 {
        self.next_tab += 1;
        self.next_tab
    }

    pub fn new_tab(&mut self, side: Side, cx: &mut Context<Self>) {
        if self.is_linked(side) {
            return self.say(pick("연결 목록에는 탭이 없습니다.", "The linked list has no tabs."), false, cx);
        }
        self.next_tab += 1;
        let pane = &mut self.panes[side];
        let old = pane.tab();
        let tab = Tab::new(self.next_tab, old.path.clone(), old.sort_key, old.sort_asc);
        let index = pane.index + 1;
        pane.tabs.insert(index, tab);
        self.show_tab(side, index, cx);
    }

    pub fn close_tab(&mut self, side: Side, index: usize, cx: &mut Context<Self>) {
        if self.panes[side].close(index) {
            self.show_tab(side, self.panes[side].index, cx);
        }
        cx.notify();
    }

    // ---- quick filter ----

    fn filter_typed(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.list_inputs[side].read(cx).text().to_string();
        if typed == " " {
            // Some Korean input methods deliver Space as text instead of a key.
            self.sync_filter(side, cx);
            self.run("select.toggle", window, cx);
        } else if self.preview.is_some() || self.busy {
            self.sync_filter(side, cx);
        } else {
            self.panes[side].tab_mut().set_filter(&typed);
            cx.notify();
        }
    }

    pub fn sync_filter(&mut self, side: Side, cx: &mut Context<Self>) {
        let filter = self.panes[side].tab().filter();
        self.list_inputs[side].update(cx, |input, cx| {
            if input.text() != filter {
                input.set_text(filter, filter.len()..filter.len(), cx);
            }
        });
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab().filter().is_empty() {
            self.tab_mut().set_filter("");
            self.sync_filter(self.active, cx);
        } else if self.preview.is_none() && self.tab().only().is_some() {
            self.tab_mut().show_only(None);
        } else if self.preview.is_some() {
            self.cancel_preview(window, cx);
        }
    }

    // ---- fields in the panes ----

    pub fn edit_path(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            return;
        }
        if self.is_linked(side) {
            return self.activate(side, window, cx);
        }
        self.active = side;
        let path = self.panes[side].tab().path.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("pane.path", "", window, cx);
            input.set_text(&path, 0..path.len(), cx);
            input
        });
        let focus = input.read(cx).focus.clone();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.path_edit = None;
            cx.notify();
        });
        self.path_edit = Some(Editing { side, input, _blur: blur });
        focus.focus(window, cx);
        cx.notify();
    }

    pub fn path_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.path_edit else { return };
        let side = edit.side;
        match e.keystroke.key.as_str() {
            "enter" if !e.is_held => {
                let typed = edit.input.read(cx).text().trim().to_string();
                self.active = side;
                if typed.is_empty() {
                    self.refresh(side, None, cx).detach();
                } else {
                    self.cd(&typed, cx);
                }
            }
            "escape" => {}
            _ => return,
        }
        cx.stop_propagation();
        self.path_edit = None;
        self.activate(side, window, cx);
    }

    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.tab().current().cloned() else {
            return self.say(t("msg.nothing"), false, cx);
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("rename.label", "", window, cx);
            input.set_text(&entry.name, 0..split_ext(&entry.name, entry.is_dir).0.len(), cx);
            input
        });
        let focus = input.read(cx).focus.clone();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.renaming = None;
            cx.notify();
        });
        self.renaming = Some((entry, Editing { side: self.active, input, _blur: blur }));
        focus.focus(window, cx);
        cx.notify();
    }

    pub fn rename_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, edit)) = &self.renaming else { return };
        let name = match e.keystroke.key.as_str() {
            "enter" if !e.is_held => Some(edit.input.read(cx).text().trim().to_string()),
            "escape" | "tab" => None,
            _ => return,
        };
        cx.stop_propagation();
        let entry = self.renaming.take().map(|(entry, _)| entry);
        self.focus_main(window, cx);
        cx.notify();
        if let (Some(entry), Some(name)) = (entry, name) {
            self.rename(&entry, name, window, cx);
        }
    }

    pub fn cmdline_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.cmdline.read(cx).text().trim().to_string();
        let run = match e.keystroke.key.as_str() {
            "enter" if !e.is_held => true,
            "escape" => false,
            _ => return,
        };
        cx.stop_propagation();
        if run && typed.is_empty() {
            return;
        }
        let word = typed.split(char::is_whitespace).next().unwrap_or_default();
        let cd = word.eq_ignore_ascii_case("cd").then(|| typed[word.len()..].trim());
        let ask = word.eq_ignore_ascii_case("ai").then(|| typed[word.len()..].trim().to_string());
        // Nothing shows the match before it runs, so no loose matches.
        let found = commands::search(&typed, true);
        if run && cd.is_none() && ask.is_none() && found.is_empty() {
            return self.say(tf("cmdline.unknown", &[("q", typed.into())]), true, cx);
        }
        self.cmdline.update(cx, |input, cx| input.set_text("", 0..0, cx));
        self.focus_main(window, cx);
        match cd {
            _ if !run => {}
            Some(_) if self.preview.is_some() => self.say(t("plan.busy"), false, cx),
            Some(path) if !self.busy => self.cd(path, cx),
            Some(_) => {}
            None => match ask {
                Some(_) if self.preview.is_some() => self.say(t("plan.busy"), false, cx),
                Some(request) if !self.busy => self.ask_ai(&request, window, cx),
                Some(_) => {}
                None => self.run(found[0].id, window, cx),
            },
        }
    }

    // ---- commands ----

    /// Runs a command, unless something else is going on.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = commands::by_id(id) else { return };
        if self.busy {
            return;
        }
        if self.preview.is_some() && !command.safe {
            return self.say(t("plan.busy"), false, cx);
        }
        if self.tab().archive().is_some() && crate::features::archive::REFUSED.contains(&id) {
            return self.refuse_in_archive(cx);
        }
        if !id.starts_with("cursor.") {
            self.panes[self.active].message = None;
        }
        (command.run)(self, window, cx);
        cx.notify();
    }

    /// Sees every key before the focused element. Keys that are not used have to go on: they may
    /// type a character.
    pub fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(top) = self.modals.last() {
            if !top.has_focus(window, cx) {
                top.last_focus.clone().focus(window, cx);
            }
            return;
        }
        let list = self.list_inputs[self.active].clone();
        let in_list = list.read(cx).focus.is_focused(window);
        if in_list {
            if list.update(cx, |input, cx| input.end_composition(e, window, cx)) {
                return cx.stop_propagation();
            }
        } else if self.preview.is_some() && self.plan_key(e, window, cx) {
            return cx.stop_propagation();
        }
        let aside = self.in_side_pane(window);
        if aside && self.preview.is_none() && self.side_pane_key(e, window, cx) {
            return cx.stop_propagation();
        }
        let field = |input: &Entity<TextInput>| input.read(cx).focus.is_focused(window);
        let typing = field(&self.cmdline)
            || self.path_edit.as_ref().is_some_and(|edit| field(&edit.input))
            || self.renaming.as_ref().is_some_and(|(_, edit)| field(&edit.input));
        let chord = chord_of(e);
        if in_list && self.preview.is_none() && self.view_key(&chord, cx) {
            return cx.stop_propagation();
        }
        let Some(command) = by_chord(&chord) else {
            // Nothing that is still shown has the focus: the text belongs to the list.
            if !in_list && !typing && !aside && self.preview.is_none() {
                self.focus_main(window, cx);
            }
            return;
        };
        // The cursor of the list is not where the person is looking now.
        if aside && command.id.starts_with("file.") {
            cx.stop_propagation();
            let text = "파일 작업은 파일 목록에서 할 수 있습니다 (Esc로 이동).";
            return self.say(pick(text, "File operations work in the file list (Esc goes there)."), false, cx);
        }
        if aside && command.list {
            return;
        }
        // Other fields keep their own editing keys, Delete included.
        if !in_list && (typing || self.preview.is_some()) && (command.list || chord == "Delete") {
            return;
        }
        // A key the person has chosen must not take away copying and pasting in a text field.
        let edits = ["A", "C", "V", "X", "Left", "Right", "Home", "End", "Backspace", "Delete"];
        let edits = chord.strip_prefix("Ctrl+").is_some_and(|key| edits.contains(&key));
        if !in_list && typing && edits {
            return;
        }
        // While filtering, Space and Backspace edit the filter.
        if in_list && !self.tab().filter().is_empty() && matches!(chord.as_str(), "Space" | "Backspace") {
            return;
        }
        cx.stop_propagation();
        if !in_list && !typing && !aside {
            self.focus_main(window, cx);
        }
        if !e.is_held || command.id.starts_with("cursor.") || command.id.starts_with("select.") {
            self.run(command.id, window, cx);
        }
    }

    /// Drags the edge of a column.
    pub fn resize_column(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some((key, start)) = self.resizing else { return };
        let width = f32::from(start - x).clamp(40., 260.);
        match key {
            SortKey::Ext => self.widths.ext = width,
            SortKey::Size => self.widths.size = width,
            SortKey::Date => self.widths.date = width,
            SortKey::Name => {}
        }
        cx.notify();
    }

    /// Drags the edge of a pane.
    pub fn drag_edge(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let Some((edge, from, width)) = self.panels.drag else { return };
        let moved = f32::from(x - from);
        let width = if edge == Edge::Tree { width + moved } else { width - moved };
        self.layout.set_width(edge, width, window.viewport_size().width.into());
        cx.notify();
    }

    pub fn start_resize(&mut self, key: SortKey, x: Pixels) {
        let width = match key {
            SortKey::Ext => self.widths.ext,
            SortKey::Size => self.widths.size,
            _ => self.widths.date,
        };
        self.resizing = Some((key, x + px(width)));
    }
}

pub fn side_name(side: Side) -> String {
    t(if side == 0 { "side.left" } else { "side.right" })
}

pub fn journal_error(detail: &str) -> String {
    format!("{}: {detail}", t("issue.journal_unavailable"))
}

#[cfg(windows)]
fn open_with_default_app(path: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(path));
    let none = std::ptr::null();
    // SAFETY: both strings end in NUL and outlive the call.
    let code = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), none, none, SW_SHOWNORMAL)
    };
    // Anything above 32 means success.
    if code as usize > 32 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) }
}

#[cfg(not(windows))]
fn open_with_default_app(path: &str) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let status = std::process::Command::new(program).arg(path).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("{program}: {status}")) }
}
