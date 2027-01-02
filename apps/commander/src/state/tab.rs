//! One tab of a pane: a folder listing with sort order, filter, cursor and selection
//! (tab.svelte.ts).
use crate::state::conditions::Filter;
use std::collections::HashMap;

use cmdr_core::{Entry, Listing};

use crate::matching::quick_filter;
use crate::paths::{dirname, nfc};
use crate::sort::{SortKey, sort_entries};
use crate::ui::list::ListState;

pub struct Message {
    pub text: String,
    pub bad: bool,
}

pub struct Tab {
    pub id: u64,
    pub path: String,
    /// The entries are always in display order.
    pub listing: Option<Listing>,
    pub loading: bool,
    pub error: Option<String>,
    pub sort_key: SortKey,
    pub sort_asc: bool,
    filter: String,
    /// Only items that fit are shown.
    only: Option<Filter>,
    /// Indices of the entries that pass the filter. None without a filter.
    passing: Option<Vec<usize>>,
    /// Index into the visible rows, ".." included.
    pub cursor: usize,
    pub list: ListState,
    pub dirs: usize,
    pub files: usize,
    /// Path to size.
    selected: HashMap<String, u64>,
    seq: u64,
    /// Cells per row of the list, more than 1 in the icon view.
    pub cells: usize,
    /// Folders opened inside the list (tree view), with their entries.
    opened: HashMap<String, Vec<Entry>>,
}

impl Tab {
    pub fn new(id: u64, path: String, sort_key: SortKey, sort_asc: bool) -> Self {
        Self {
            id,
            path,
            listing: None,
            loading: false,
            error: None,
            sort_key,
            sort_asc,
            filter: String::new(),
            only: None,
            passing: None,
            cursor: 0,
            list: ListState::new(),
            dirs: 0,
            files: 0,
            selected: HashMap::new(),
            seq: 0,
            cells: 1,
            opened: HashMap::new(),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        self.listing.as_ref().map_or(&[], |l| &l.entries)
    }

    /// The archive file, while the list shows what is in one.
    pub fn archive(&self) -> Option<&str> {
        self.listing.as_ref()?.archive.as_deref()
    }

    /// Whether the first row is "..".
    pub fn has_up(&self) -> bool {
        self.filter.is_empty() && self.listing.as_ref().is_some_and(|l| l.parent.is_some())
    }

    /// Rows without "..".
    pub fn visible_len(&self) -> usize {
        self.passing.as_ref().map_or(self.entries().len(), Vec::len)
    }

    fn visible_at(&self, ix: usize) -> Option<&Entry> {
        match &self.passing {
            Some(passing) => self.entries().get(*passing.get(ix)?),
            None => self.entries().get(ix),
        }
    }

    pub fn visible(&self) -> impl Iterator<Item = &Entry> {
        (0..self.visible_len()).filter_map(|ix| self.visible_at(ix))
    }

    /// Rows, ".." included.
    pub fn count(&self) -> usize {
        self.visible_len() + usize::from(self.has_up())
    }

    /// None for the ".." row.
    pub fn row_at(&self, ix: usize) -> Option<&Entry> {
        self.visible_at(ix.checked_sub(usize::from(self.has_up()))?)
    }

    /// The entry under the cursor. None on "..".
    pub fn current(&self) -> Option<&Entry> {
        self.row_at(self.cursor)
    }

    /// Selected entries in display order, or the entry under the cursor. Never "..".
    pub fn targets(&self) -> Vec<Entry> {
        if self.selected.is_empty() {
            return self.current().cloned().into_iter().collect();
        }
        // What is inside a selected folder goes with the folder.
        let inside = |e: &Entry| {
            std::iter::successors(dirname(&e.path), |up| dirname(up)).any(|up| self.selected.contains_key(up))
        };
        let nested = !self.opened.is_empty();
        self.entries().iter().filter(|e| self.is_selected(e) && !(nested && inside(e))).cloned().collect()
    }

    // ---- folders opened inside the list ----

    pub fn is_open(&self, e: &Entry) -> bool {
        self.opened.contains_key(&e.path)
    }

    pub fn opened(&self) -> Vec<String> {
        self.opened.keys().cloned().collect()
    }

    /// How many folders lie between the listed folder and the entry.
    pub fn depth(&self, e: &Entry) -> usize {
        if self.opened.is_empty() {
            return 0;
        }
        std::iter::successors(dirname(&e.path), |up| dirname(up)).take_while(|up| *up != self.path).count()
    }

    /// Shows the entries of a folder below it, or takes them away.
    pub fn set_open(&mut self, folder: &str, entries: Option<Vec<Entry>>) {
        let at = self.current().map(|e| e.path.clone());
        let base = self.base();
        match entries {
            Some(entries) => {
                self.opened.insert(folder.into(), entries);
            }
            None => {
                self.opened.remove(folder);
            }
        }
        self.nest(base);
        let ix = at.and_then(|at| self.visible().position(|e| e.path == at));
        self.move_to(ix.map_or(self.cursor, |i| i + usize::from(self.has_up())) as isize);
    }

    pub fn close_all(&mut self) {
        for folder in self.opened() {
            self.set_open(&folder, None);
        }
    }

    /// The entries of the listed folder itself.
    fn base(&mut self) -> Vec<Entry> {
        let all = self.listing.as_mut().map(|l| std::mem::take(&mut l.entries)).unwrap_or_default();
        if self.opened.is_empty() {
            return all;
        }
        all.into_iter().filter(|e| dirname(&e.path) == Some(&self.path)).collect()
    }

    /// Sorts, and puts the entries of open folders below them.
    fn nest(&mut self, mut base: Vec<Entry>) {
        sort_entries(&mut base, self.sort_key, self.sort_asc);
        for entries in self.opened.values_mut() {
            sort_entries(entries, self.sort_key, self.sort_asc);
        }
        let mut all = Vec::with_capacity(base.len());
        let mut rest = base;
        rest.reverse();
        while let Some(e) = rest.pop() {
            if let Some(inside) = self.opened.get(&e.path) {
                rest.extend(inside.iter().rev().cloned());
            }
            all.push(e);
        }
        if let Some(listing) = &mut self.listing {
            listing.entries = all;
        }
        self.apply_filter();
    }

    pub fn move_to(&mut self, ix: isize) {
        self.cursor = ix.clamp(0, self.count().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.cursor / self.cells.max(1));
    }

    pub fn move_by(&mut self, rows: isize) {
        self.move_to(self.cursor as isize + rows);
    }

    /// Puts the cursor on the entry with that name, or on row `fallback`.
    pub fn cursor_to(&mut self, name: Option<&str>, fallback: usize) {
        let found = name.and_then(|name| self.visible().position(|e| e.name == name));
        self.move_to(found.map_or(fallback, |i| i + usize::from(self.has_up())) as isize);
    }

    fn current_name(&self) -> Option<String> {
        self.current().map(|e| e.name.clone())
    }

    // ---- selection ----

    pub fn is_selected(&self, e: &Entry) -> bool {
        self.selected.contains_key(&e.path)
    }

    pub fn toggle(&mut self, ix: usize) {
        let Some((path, size)) = self.row_at(ix).map(|e| (e.path.clone(), e.size)) else { return };
        if self.selected.remove(&path).is_none() {
            self.selected.insert(path, size);
        }
    }

    /// Selects or unselects every visible entry for which `pick` is true.
    pub fn select(&mut self, on: bool, pick: impl Fn(&Entry) -> bool) {
        let hits: Vec<_> = self.visible().filter(|e| pick(e)).map(|e| (e.path.clone(), e.size)).collect();
        for (path, size) in hits {
            if on {
                self.selected.insert(path, size);
            } else {
                self.selected.remove(&path);
            }
        }
    }

    pub fn select_range(&mut self, from: usize, to: usize) {
        let rows: Vec<_> = (from.min(to)..=from.max(to))
            .filter_map(|ix| self.row_at(ix).map(|e| (e.path.clone(), e.size)))
            .collect();
        self.selected.extend(rows);
    }

    pub fn invert(&mut self) {
        let up = usize::from(self.has_up());
        for ix in up..self.count() {
            self.toggle(ix);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// Count and total size.
    pub fn selection(&self) -> (usize, u64) {
        (self.selected.len(), self.selected.values().sum())
    }

    // ---- filter and order ----

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: &str) {
        let name = self.current_name();
        self.filter = filter.to_string();
        self.apply_filter();
        if filter.is_empty() {
            self.cursor_to(name.as_deref(), 0);
        } else {
            self.move_to(0);
        }
    }

    /// The conditions that items have to fit to be shown.
    pub fn only(&self) -> Option<&Filter> {
        self.only.as_ref()
    }

    pub fn show_only(&mut self, only: Option<Filter>) {
        let name = self.current_name();
        self.only = only;
        self.apply_filter();
        self.cursor_to(name.as_deref(), 0);
    }

    /// Some items may not be shown.
    pub fn is_filtered(&self) -> bool {
        self.passing.is_some()
    }

    fn apply_filter(&mut self) {
        let typed = quick_filter(&self.filter);
        if typed.is_none() && self.only.is_none() {
            self.passing = None;
            return;
        }
        let passes = |e: &Entry| {
            typed.as_ref().is_none_or(|re| re.is_match(&nfc(&e.name))) && self.only.as_ref().is_none_or(|f| f.fits(e))
        };
        let hits = self.entries().iter().enumerate().filter(|(_, e)| passes(e));
        self.passing = Some(hits.map(|(i, _)| i).collect());
    }

    /// Sorts by the column, or reverses the order when it is the current one.
    pub fn sort_by(&mut self, key: SortKey) {
        let name = self.current_name();
        if self.sort_key == key {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_key = key;
            self.sort_asc = matches!(key, SortKey::Name | SortKey::Ext);
        }
        self.sort();
        self.apply_filter();
        self.cursor_to(name.as_deref(), self.cursor);
    }

    fn sort(&mut self) {
        if !self.opened.is_empty() {
            let base = self.base();
            return self.nest(base);
        }
        if let Some(listing) = &mut self.listing {
            sort_entries(&mut listing.entries, self.sort_key, self.sort_asc);
        }
    }

    // ---- loading ----

    /// Returns a number for `finish_load`.
    pub fn begin_load(&mut self) -> u64 {
        self.seq += 1;
        self.loading = true;
        self.seq
    }

    /// `next` is already sorted by `sorted_by`. On failure the current listing stays and `error` is
    /// set.
    pub fn finish_load(
        &mut self,
        seq: u64,
        result: Result<Listing, String>,
        sorted_by: (SortKey, bool),
        focus_name: Option<&str>,
    ) -> Load {
        if seq != self.seq {
            return Load::Stale;
        }
        self.loading = false;
        let next = match result {
            Ok(next) => next,
            Err(e) => {
                self.error = Some(e);
                return Load::Failed;
            }
        };
        let same = self.listing.as_ref().is_some_and(|l| l.path == next.path);
        let name = focus_name.map(Into::into).or_else(|| self.current_name().filter(|_| same));
        if same {
            let old = std::mem::take(&mut self.selected);
            if !old.is_empty() {
                let nested = self.opened.values().flatten();
                let kept = next.entries.iter().chain(nested).filter(|e| old.contains_key(&e.path));
                self.selected = kept.map(|e| (e.path.clone(), e.size)).collect();
            }
        } else {
            self.selected.clear();
            self.filter.clear();
            self.only = None;
            self.opened.clear();
        }
        self.error = None;
        self.path = next.path.clone();
        self.dirs = next.entries.iter().filter(|e| e.is_dir).count();
        self.files = next.entries.len() - self.dirs;
        self.listing = Some(next);
        if sorted_by != (self.sort_key, self.sort_asc) || !self.opened.is_empty() {
            self.sort();
        }
        self.apply_filter();
        self.cursor_to(name.as_deref(), if same { self.cursor } else { 0 });
        Load::Done
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Load {
    Done,
    Failed,
    /// A newer load took over and this one changed nothing.
    Stale,
}

pub struct Pane {
    /// Never empty.
    pub tabs: Vec<Tab>,
    pub index: usize,
    pub message: Option<Message>,
}

impl Pane {
    pub fn new(tabs: Vec<Tab>, index: usize) -> Self {
        let index = index.min(tabs.len() - 1);
        Self { tabs, index, message: None }
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.index]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.index]
    }

    /// Returns whether another tab is shown now. The last tab stays.
    pub fn close(&mut self, at: usize) -> bool {
        if self.tabs.len() == 1 || at >= self.tabs.len() {
            return false;
        }
        let was_shown = at == self.index;
        self.tabs.remove(at);
        if at < self.index || self.index == self.tabs.len() {
            self.index -= 1;
        }
        was_shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::entry;

    fn listing(dir: &str, names: &[&str]) -> Listing {
        Listing {
            path: dir.into(),
            parent: Some(r"C:\".into()),
            entries: names.iter().map(|n| entry(&format!(r"{dir}\{n}"), false)).collect(),
            archive: None,
        }
    }

    fn load(tab: &mut Tab, listing: Listing, focus: Option<&str>) -> Load {
        let seq = tab.begin_load();
        tab.finish_load(seq, Ok(listing), (SortKey::Name, true), focus)
    }

    fn tab(names: &[&str]) -> Tab {
        let mut tab = Tab::new(1, r"C:\d".into(), SortKey::Name, true);
        load(&mut tab, listing(r"C:\d", names), None);
        tab
    }

    #[test]
    fn targets_are_the_selection_or_the_cursor() {
        let mut t = tab(&["a", "b", "c"]);
        assert!(t.targets().is_empty(), "never the parent row");
        t.move_to(2);
        assert_eq!(t.targets()[0].name, "b");
        t.toggle(3);
        t.toggle(1);
        assert_eq!(t.targets().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        t.invert();
        assert_eq!(t.targets()[0].name, "b");
        assert_eq!(t.selection(), (1, 1));
    }

    #[test]
    fn filter_hides_the_parent_row_and_keeps_the_cursor() {
        let mut t = tab(&["보고서", "사진", "회의록"]);
        t.set_filter("ㅅ");
        assert_eq!((t.count(), t.current().unwrap().name.as_str()), (2, "보고서"));
        t.move_to(1);
        t.set_filter("");
        assert_eq!((t.count(), t.current().unwrap().name.as_str()), (4, "사진"));
    }

    #[test]
    fn conditions_stay_until_another_folder() {
        let mut t = tab(&["a.txt", "b.pdf", "ba.txt"]);
        let mut typed = crate::state::conditions::Typed::default();
        typed.texts[0] = "*.txt".into();
        t.show_only(typed.read().ok());
        assert_eq!(t.visible_len(), 2);
        t.set_filter("b");
        assert_eq!(t.visible_len(), 1);
        t.set_filter("");
        load(&mut t, listing(r"C:\d", &["a.txt", "b.pdf"]), None);
        assert!(t.is_filtered());
        assert_eq!(t.visible_len(), 1);
        load(&mut t, listing(r"C:\other", &["x"]), None);
        assert!(!t.is_filtered());
    }

    #[test]
    fn reload_keeps_cursor_filter_and_selection() {
        let mut t = tab(&["a", "b", "c"]);
        t.move_to(2);
        t.toggle(2);
        t.toggle(3);
        load(&mut t, listing(r"C:\d", &["a", "aa", "b"]), None);
        assert_eq!(t.current().unwrap().name, "b");
        assert_eq!(t.selection().0, 1, "the entry that is gone is no longer selected");
        t.set_filter("a");
        load(&mut t, listing(r"C:\other", &["x"]), None);
        assert_eq!((t.filter(), t.selection().0, t.cursor), ("", 0, 0));
        let old = t.begin_load();
        t.begin_load();
        assert_eq!(t.finish_load(old, Err("x".into()), (SortKey::Name, true), None), Load::Stale);
        assert!(t.error.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn folders_open_inside_the_list() {
        let of = |path: &str, dir| {
            let mut e = entry(path, dir);
            e.path = path.into();
            e.name = path.rsplit('/').next().unwrap().into();
            e
        };
        let mut t = Tab::new(1, "/d".into(), SortKey::Name, true);
        let all = vec![of("/d/a", true), of("/d/b", false)];
        let l = Listing { path: "/d".into(), parent: Some("/".into()), entries: all, archive: None };
        load(&mut t, l.clone(), None);
        t.move_to(2);
        t.set_open("/d/a", Some(vec![of("/d/a/x", false)]));
        let names = |t: &Tab| t.visible().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&t), ["a", "x", "b"]);
        assert_eq!(t.current().unwrap().name, "b", "the cursor stays on its entry");
        assert_eq!(t.visible().map(|e| t.depth(e)).collect::<Vec<_>>(), [0, 1, 0]);
        t.select(true, |_| true);
        assert_eq!(t.targets().len(), 2, "x goes with its folder");
        load(&mut t, l, None);
        assert_eq!(names(&t), ["a", "x", "b"], "stays open after a reload");
        t.sort_by(SortKey::Name);
        assert_eq!(names(&t), ["a", "x", "b"]);
        t.set_open("/d/a", None);
        assert_eq!(names(&t), ["a", "b"]);
    }

    #[test]
    fn closing_tabs() {
        let make = |id| Tab::new(id, String::new(), SortKey::Name, true);
        let mut p = Pane::new(vec![make(1), make(2), make(3)], 1);
        assert!(!p.close(0));
        assert_eq!(p.tab().id, 2);
        assert!(p.close(0));
        assert_eq!(p.tab().id, 3);
        assert!(!p.close(0), "the last tab stays");
    }
}
