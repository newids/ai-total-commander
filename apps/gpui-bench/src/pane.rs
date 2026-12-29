//! State of one pane, mirroring Tab in apps/desktop/src/lib/state/tab.svelte.ts.
use std::collections::HashMap;

use cmdr_core::{Entry, Listing};
use gpui::{SharedString, UniformListScrollHandle};

pub struct Pane {
    pub path: SharedString,
    /// Entries are already in display order.
    pub listing: Option<Listing>,
    pub loading: bool,
    pub error: Option<SharedString>,
    /// Index into the rows, ".." included.
    pub cursor: usize,
    pub dirs: usize,
    pub files: usize,
    pub scroll: UniformListScrollHandle,
    /// Path to size.
    selected: HashMap<String, u64>,
    seq: u64,
}

impl Pane {
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string().into(),
            listing: None,
            loading: false,
            error: None,
            cursor: 0,
            dirs: 0,
            files: 0,
            scroll: UniformListScrollHandle::new(),
            selected: HashMap::new(),
            seq: 0,
        }
    }

    fn entries(&self) -> &[Entry] {
        self.listing.as_ref().map_or(&[], |l| &l.entries)
    }

    fn has_up(&self) -> bool {
        self.listing.as_ref().is_some_and(|l| l.parent.is_some())
    }

    pub fn count(&self) -> usize {
        self.entries().len() + usize::from(self.has_up())
    }

    /// None for the ".." row.
    pub fn row_at(&self, ix: usize) -> Option<&Entry> {
        self.entries().get(ix.checked_sub(usize::from(self.has_up()))?)
    }

    pub fn current(&self) -> Option<&Entry> {
        self.row_at(self.cursor)
    }

    pub fn move_to(&mut self, ix: isize) {
        self.cursor = ix.clamp(0, self.count().saturating_sub(1) as isize) as usize;
        crate::reveal(&self.scroll, self.cursor);
    }

    pub fn is_selected(&self, e: &Entry) -> bool {
        self.selected.contains_key(&e.path)
    }

    pub fn toggle(&mut self, ix: usize) {
        let Some((path, size)) = self.row_at(ix).map(|e| (e.path.clone(), e.size)) else { return };
        if self.selected.remove(&path).is_none() {
            self.selected.insert(path, size);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// Count and total size.
    pub fn selection(&self) -> (usize, u64) {
        (self.selected.len(), self.selected.values().sum())
    }

    pub fn begin_load(&mut self) -> u64 {
        self.seq += 1;
        self.loading = true;
        self.seq
    }

    /// On failure the current listing stays. Returns false when a newer load took over.
    pub fn finish_load(
        &mut self,
        seq: u64,
        result: Result<Listing, String>,
        focus_name: Option<String>,
    ) -> bool {
        if seq != self.seq {
            return false;
        }
        self.loading = false;
        let next = match result {
            Ok(next) => next,
            Err(e) => {
                self.error = Some(e.into());
                return true;
            }
        };
        let same = self.listing.as_ref().is_some_and(|l| l.path == next.path);
        let name = focus_name.or_else(|| self.current().filter(|_| same).map(|e| e.name.clone()));
        if same {
            let old = std::mem::take(&mut self.selected);
            if !old.is_empty() {
                let kept = next.entries.iter().filter(|e| old.contains_key(&e.path));
                self.selected = kept.map(|e| (e.path.clone(), e.size)).collect();
            }
        } else {
            self.selected.clear();
        }
        self.error = None;
        self.path = next.path.clone().into();
        self.dirs = next.entries.iter().filter(|e| e.is_dir).count();
        self.files = next.entries.len() - self.dirs;
        self.listing = Some(next);

        let found = name.and_then(|n| self.entries().iter().position(|e| e.name == n));
        let fallback = if same { self.cursor } else { 0 };
        self.move_to(found.map_or(fallback, |i| i + usize::from(self.has_up())) as isize);
        true
    }
}
