//! Which panes are shown and how wide they are (UI_UX_설계계획.md, chapters 3, 7 and 9).
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::app::Side;
use crate::state::saved::Widths;
use crate::ui::list::SCROLLBAR_W;

/// The icon bar on the left.
pub const BAR: f32 = 48.;
/// Between panes, and around them.
pub const GAP: f32 = 4.;
pub const LIST_MIN: f32 = 180.;
/// Panes beside the lists fold before a list gets narrower than this.
const LIST_GOOD: f32 = 300.;
/// Columns are hidden before the names get narrower than this.
const NAME_MIN: f32 = 120.;
/// Below this width of the window the file preview folds, and below the other one the navigation.
const FOLD_PREVIEW: f32 = 1100.;
const FOLD_NAV: f32 = 900.;
/// The sidebar (bar and tree together) and the properties take at most this part of the window.
const SIDE_MAX: f32 = 0.3;
const KEEP: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    List,
    Icons,
    Tree,
}

/// An edge that can be dragged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Tree,
    Preview,
    Props,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Layout {
    /// Off: the two panes of before, which the person chose, and nothing else here applies.
    pub modular: bool,
    pub list1: bool,
    pub list2: bool,
    pub preview: bool,
    /// The icon bar, and the folder tree next to it.
    pub nav: bool,
    pub tree: bool,
    pub props: bool,
    /// The linked list is shown in place of the independent one: what is in the folder under the
    /// cursor of the first list.
    pub linked: bool,
    pub tree_width: f32,
    pub preview_width: f32,
    pub props_width: f32,
    pub views: [ViewMode; 2],
    pub favorites: Vec<String>,
    /// The names of those that have another one than their folder.
    pub favorite_names: BTreeMap<String, String>,
    pub recent: Vec<String>,
    pub recent_files: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            modular: true,
            list1: true,
            list2: false,
            preview: true,
            nav: true,
            tree: true,
            props: false,
            linked: false,
            tree_width: 200.,
            preview_width: 320.,
            props_width: 260.,
            views: [ViewMode::List; 2],
            favorites: Vec::new(),
            favorite_names: BTreeMap::new(),
            recent: Vec::new(),
            recent_files: Vec::new(),
        }
    }
}

/// Opened by hand although there is too little room. Ends when there is enough again.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Forced {
    pub preview: bool,
    pub nav: bool,
    pub tree: bool,
    pub props: bool,
}

/// What a window of some width really shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shown {
    pub lists: [bool; 2],
    pub preview: bool,
    pub nav: bool,
    pub tree: bool,
    pub props: bool,
    /// Of each list.
    pub list_width: f32,
    /// The saved widths as far as the window allows them.
    pub tree_width: f32,
    pub props_width: f32,
}

impl Layout {
    /// The main area of preset 1 to 4.
    pub fn set_preset(&mut self, preset: u8) {
        (self.list1, self.list2, self.preview) = match preset {
            1 => (true, false, false),
            2 => (true, true, false),
            3 => (true, false, true),
            _ => (false, false, true),
        };
    }

    /// Back to the two panes of before. Widths, favorites and recent folders stay.
    pub fn set_classic(&mut self) {
        self.set_preset(2);
        self.props = false;
        self.modular = false;
    }

    /// The preset in use, if the main area matches one.
    pub fn preset(&self) -> Option<u8> {
        match (self.list1, self.list2, self.preview) {
            _ if !self.modular => None,
            (true, false, false) => Some(1),
            (true, true, false) => Some(2),
            (true, false, true) => Some(3),
            (false, false, true) => Some(4),
            _ => None,
        }
    }

    /// `plan`: a plan is being previewed, which takes both lists. `selected`: something is selected,
    /// so the properties open if there is room. When a list gets too narrow, the properties fold first,
    /// then the preview, then the tree, except what was opened by hand.
    pub fn shown(&self, window: f32, plan: bool, selected: bool, forced: Forced) -> Shown {
        let with = |nav, props| self.fit(window, plan, nav, props, forced);
        let wide = window >= FOLD_NAV || forced.nav;
        if plan {
            let all = with(wide, false);
            return if all.list_width < LIST_GOOD { with(false, false) } else { all };
        }
        with(wide, self.props || selected)
    }

    fn fit(&self, window: f32, plan: bool, nav: bool, props: bool, forced: Forced) -> Shown {
        let inner = window - 2. * GAP;
        let tree_width = limit(Edge::Tree, self.tree_width, window);
        let props_width = limit(Edge::Props, self.props_width, window);
        if !self.modular {
            let list_width = (inner - GAP) / 2.;
            return Shown {
                lists: [true; 2],
                preview: false,
                nav: false,
                tree: false,
                props: false,
                list_width,
                tree_width,
                props_width,
            };
        }
        let mut lists = if plan { [true; 2] } else { [self.list1, self.list2] };
        let only_preview = lists == [false; 2] && self.preview;
        if !only_preview && lists == [false; 2] {
            lists[0] = true;
        }
        let mut props = props;
        let mut preview = self.preview && !plan && (only_preview || forced.preview || window >= FOLD_PREVIEW);
        let nav = self.nav && nav;
        let mut tree = nav && self.tree;
        let n = lists.iter().filter(|&&on| on).count() as f32;
        let room = |tree, preview, props| {
            let panes = [(nav, BAR), (tree, tree_width), (preview, self.preview_width), (props, props_width)];
            let taken: f32 = panes.iter().filter(|(shown, _)| *shown).map(|(_, width)| width + GAP).sum();
            if n == 0. { 0. } else { (inner - taken - GAP * (n - 1.)) / n }
        };
        if n > 0. {
            let good = |tree, preview, props| room(tree, preview, props) >= LIST_GOOD;
            props &= forced.props || good(tree, preview, props);
            preview &= forced.preview || good(tree, preview, props);
            tree &= forced.tree || good(tree, preview, props);
        }
        let list_width = if n == 0. { 0. } else { room(tree, preview, props).max(LIST_MIN) };
        Shown { lists, preview, nav, tree, props, list_width, tree_width, props_width }
    }

    pub fn width_mut(&mut self, edge: Edge) -> &mut f32 {
        match edge {
            Edge::Tree => &mut self.tree_width,
            Edge::Preview => &mut self.preview_width,
            Edge::Props => &mut self.props_width,
        }
    }

    pub fn set_width(&mut self, edge: Edge, width: f32, window: f32) {
        *self.width_mut(edge) = limit(edge, width, window);
    }

    pub fn reset_width(&mut self, edge: Edge) {
        *self.width_mut(edge) = *Self::default().width_mut(edge);
    }
}

/// The width a pane may have in a window.
fn limit(edge: Edge, width: f32, window: f32) -> f32 {
    let (min, max) = match edge {
        Edge::Tree => (140., window * SIDE_MAX - BAR - GAP),
        Edge::Preview => (160., 900.),
        Edge::Props => (180., window * SIDE_MAX),
    };
    width.clamp(min, max.max(min))
}

/// Puts a path at the front of a list of recent ones.
pub fn remember(list: &mut Vec<String>, path: &str) {
    if list.first().is_some_and(|first| first == path) {
        return;
    }
    list.retain(|old| old != path);
    list.insert(0, path.into());
    list.truncate(KEEP);
}

/// The widths of the extension, size and date columns in a list of that width, 0 for hidden ones.
/// The date goes first, then the extension, then the size.
pub fn columns(list: f32, full: Widths) -> Widths {
    let mut w = full;
    let room = list - f32::from(SCROLLBAR_W) - NAME_MIN;
    for step in 0..3 {
        if w.ext + w.size + w.date <= room {
            break;
        }
        match step {
            0 => w.date = 0.,
            1 => w.ext = 0.,
            _ => w.size = 0.,
        }
    }
    w
}

/// The pane that has to be active, given the one that was.
pub fn active_list(active: Side, lists: [bool; 2]) -> Side {
    if !lists[active] && lists[1 - active] { 1 - active } else { active }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(n: u8) -> Layout {
        let mut l = Layout { modular: true, ..Layout::default() };
        l.set_preset(n);
        l
    }

    fn at(l: &Layout, width: f32) -> Shown {
        l.shown(width, false, false, Forced::default())
    }

    #[test]
    fn starts_with_a_list_and_the_preview() {
        let l = Layout::default();
        assert_eq!(l.preset(), Some(3));
        let s = at(&l, 1280.);
        assert_eq!((s.lists, s.nav, s.tree, s.preview, s.props), ([true, false], true, true, true, false));
        assert!(s.list_width > 600.);
    }

    #[test]
    fn the_old_screen_keeps_what_was_collected() {
        let mut l = Layout { favorites: vec!["a".into()], props: true, tree_width: 250., ..Layout::default() };
        l.set_classic();
        assert_eq!((l.preset(), l.favorites.len(), l.tree_width), (None, 1, 250.));
        let s = l.shown(1280., false, true, Forced::default());
        assert_eq!((s.lists, s.nav, s.preview, s.props), ([true; 2], false, false, false));
    }

    #[test]
    fn folding_follows_the_window() {
        let l = preset(3);
        assert!(at(&l, 1100.).preview && at(&l, 1100.).nav);
        assert!(!at(&l, 1099.).preview && at(&l, 1099.).nav);
        assert!(!at(&l, 899.).nav);
        let forced = Forced { preview: true, ..Forced::default() };
        assert!(l.shown(1000., false, false, forced).preview, "opened by hand");
        assert!(at(&preset(4), 640.).preview, "never an empty window");
    }

    #[test]
    fn panes_fold_before_the_lists_get_too_narrow() {
        let l = Layout { preview: true, props: true, ..preset(2) };
        let folds = |window, forced| {
            let s = l.shown(window, false, false, forced);
            (s.props, s.preview, s.tree)
        };
        assert_eq!(folds(1600., Forced::default()), (true, true, true));
        assert_eq!(folds(1280., Forced::default()), (false, true, true));
        assert_eq!(folds(1100., Forced::default()), (false, false, true));
        // The icon bar opened by hand in a narrow window, without room for the tree.
        let s = preset(2).shown(800., false, false, Forced { nav: true, ..Forced::default() });
        assert_eq!((s.nav, s.tree), (true, false));
        // What was opened by hand stays, and something else makes room.
        let props = Forced { props: true, ..Forced::default() };
        assert_eq!(folds(1280., props), (true, false, true));
        assert_eq!(folds(1280., Forced { preview: true, ..props }), (true, true, false));
        assert_eq!(folds(1280., Forced { preview: true, tree: true, ..props }), (true, true, true));
    }

    #[test]
    fn a_plan_takes_both_lists() {
        for n in 1..=4 {
            let s = preset(n).shown(1280., true, false, Forced::default());
            assert_eq!((s.lists, s.preview), ([true; 2], false));
            let l = Layout { props: true, ..preset(n) };
            let forced = Forced { preview: true, nav: true, tree: true, props: true };
            for window in [640., 900., 1100., 1280.] {
                let s = l.shown(window, true, true, forced);
                assert!(s.list_width >= LIST_GOOD, "the names fit at {window}");
            }
        }
    }

    #[test]
    fn properties_open_only_where_there_is_room() {
        let selected = |l: &Layout, width| l.shown(width, false, true, Forced::default()).props;
        assert!(selected(&preset(3), 1280.));
        assert!(!selected(&preset(3), 1100.));
        assert!(!selected(&preset(2), 1000.));
        let forced = Forced { props: true, ..Forced::default() };
        let l = Layout { props: true, ..preset(2) };
        assert!(l.shown(1000., false, false, forced).props, "opened by hand");
    }

    #[test]
    fn narrow_lists_drop_columns() {
        let hidden = |list| {
            let w = columns(list, Widths::default());
            (w.date == 0., w.ext == 0., w.size == 0.)
        };
        assert_eq!(hidden(600.), (false, false, false));
        assert_eq!(hidden(300.), (true, false, false));
        assert_eq!(hidden(220.), (true, true, false));
        assert_eq!(hidden(LIST_MIN), (true, true, true));
    }

    #[test]
    fn side_panes_take_at_most_30_percent() {
        for window in [640., 900., 1280., 2560.] {
            let mut l = preset(1);
            l.set_width(Edge::Tree, 5000., window);
            l.set_width(Edge::Props, 5000., window);
            let s = l.shown(window, false, false, Forced::default());
            assert!(BAR + GAP + s.tree_width <= window * 0.3 + 0.01, "sidebar at {window}");
            assert!(s.props_width <= window * 0.3 + 0.01, "properties at {window}");
        }
        // Set in a large window, then shown in a small one and again in the large one.
        let mut l = preset(1);
        l.set_width(Edge::Props, 700., 2560.);
        assert_eq!(at(&l, 1000.).props_width, 300.);
        assert_eq!(at(&l, 2560.).props_width, 700.);
    }

    #[test]
    fn recent_paths_are_unique() {
        let mut list = vec!["a".to_string(), "b".into()];
        remember(&mut list, "b");
        assert_eq!(list, ["b", "a"]);
        (0..20).for_each(|n| remember(&mut list, &n.to_string()));
        assert_eq!(list.len(), KEEP);
    }

    #[test]
    fn a_hidden_list_is_never_active() {
        assert_eq!(active_list(1, [true, false]), 0);
        assert_eq!(active_list(1, [true, true]), 1);
        assert_eq!(active_list(0, [false, false]), 0);
    }
}
