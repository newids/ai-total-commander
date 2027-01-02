//! The folder tree (UI_UX_설계계획.md, 5.2): which folders are open and what is in them.
use std::collections::{HashMap, HashSet};

use cmdr_core::Entry;

use crate::paths::{basename, dirname};
use crate::ui::list::ListState;

#[derive(Clone, PartialEq, Debug)]
pub struct Folder {
    pub path: String,
    pub name: String,
    pub hidden: bool,
}

pub struct Node {
    pub folder: Folder,
    pub depth: usize,
    pub open: bool,
}

#[derive(Default)]
pub struct FolderTree {
    roots: Vec<Folder>,
    open: HashSet<String>,
    children: HashMap<String, Vec<Folder>>,
    pub rows: Vec<Node>,
    pub cursor: usize,
    pub list: ListState,
    /// Gets the cursor as soon as it is there. None once the person has moved in the tree.
    pub target: Option<String>,
}

/// The folders among entries in display order.
pub fn folders(entries: &[Entry]) -> Vec<Folder> {
    let folder = |e: &Entry| Folder { path: e.path.clone(), name: e.name.clone(), hidden: e.hidden };
    entries.iter().filter(|e| e.is_dir).map(folder).collect()
}

/// The folder itself, then everything above it.
fn lineage(path: &str) -> Vec<String> {
    let mut all = vec![path.to_string()];
    while let Some(up) = dirname(all.last().map_or("", |p| p)).map(str::to_string) {
        all.push(up);
    }
    all
}

impl FolderTree {
    pub fn add_root(&mut self, path: &str, name: &str) {
        if !self.roots.iter().any(|r| r.path == path) {
            self.roots.push(Folder { path: path.into(), name: name.into(), hidden: false });
            self.rebuild();
        }
    }

    pub fn current(&self) -> Option<&Node> {
        self.rows.get(self.cursor)
    }

    pub fn move_to(&mut self, ix: isize) {
        self.cursor = ix.clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.cursor);
    }

    pub fn is_known(&self, path: &str) -> bool {
        self.children.contains_key(path)
    }

    /// Opens everything above the folder and puts the cursor on it. Returns what has to be read.
    pub fn reveal(&mut self, path: &str) -> Vec<String> {
        let line = lineage(path);
        // A network path or a mounted folder that is not under any known drive.
        if let Some(top) = line.last() {
            self.add_root(&top.clone(), basename(top));
        }
        let above = line.into_iter().skip(1).collect::<Vec<_>>();
        self.open.extend(above.iter().cloned());
        self.target = Some(path.into());
        self.rebuild();
        self.list.reveal(self.cursor);
        above.into_iter().filter(|p| !self.is_known(p)).collect()
    }

    /// Returns whether its content has to be read.
    pub fn set_open(&mut self, path: &str, open: bool) -> bool {
        if open {
            self.open.insert(path.into());
        } else {
            self.open.remove(path);
        }
        self.rebuild();
        open && !self.is_known(path)
    }

    pub fn set_children(&mut self, path: &str, folders: Vec<Folder>) {
        if self.children.get(path) != Some(&folders) {
            self.children.insert(path.into(), folders);
            self.rebuild();
        }
    }

    /// To the folder above the cursor.
    pub fn go_up(&mut self) {
        let Some(depth) = self.current().map(|n| n.depth) else { return };
        if let Some(ix) = self.rows[..self.cursor].iter().rposition(|n| n.depth < depth) {
            self.move_to(ix as isize);
        }
    }

    fn rebuild(&mut self) {
        let at = self.target.clone().or_else(|| self.current().map(|n| n.folder.path.clone()));
        let mut rows = Vec::new();
        let mut rest: Vec<(&Folder, usize)> = self.roots.iter().rev().map(|f| (f, 0)).collect();
        while let Some((folder, depth)) = rest.pop() {
            let open = self.open.contains(&folder.path);
            rows.push(Node { folder: folder.clone(), depth, open });
            if open && let Some(inside) = self.children.get(&folder.path) {
                rest.extend(inside.iter().rev().map(|f| (f, depth + 1)));
            }
        }
        self.cursor = at
            .and_then(|at| rows.iter().position(|n| n.folder.path == at))
            .unwrap_or(self.cursor.min(rows.len().saturating_sub(1)));
        self.rows = rows;
        if self.target.is_some() {
            self.list.reveal(self.cursor);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn folder(path: &str) -> Folder {
        Folder { path: path.into(), name: basename(path).into(), hidden: false }
    }

    fn names(t: &FolderTree) -> Vec<String> {
        t.rows.iter().map(|n| format!("{}{}", " ".repeat(n.depth), n.folder.path)).collect()
    }

    #[test]
    fn opens_down_to_a_folder() {
        let mut t = FolderTree::default();
        t.add_root("/", "/");
        assert_eq!(t.reveal("/a/b"), ["/a", "/"]);
        t.set_children("/", vec![folder("/a"), folder("/z")]);
        t.set_children("/a", vec![folder("/a/b")]);
        assert_eq!(names(&t), ["/", " /a", "  /a/b", " /z"]);
        assert!(t.reveal("/a/b").is_empty());
        assert_eq!(t.current().unwrap().folder.path, "/a/b");
        t.target = None;
        t.go_up();
        assert_eq!(t.current().unwrap().folder.path, "/a");
        assert!(!t.set_open("/a", false));
        assert_eq!(names(&t), ["/", " /a", " /z"]);
        assert!(t.set_open("/z", true), "not read yet");
    }
}
