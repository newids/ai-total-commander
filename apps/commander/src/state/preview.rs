//! One plan awaiting approval (preview.svelte.ts). User, AI and MCP plans all go through here.
use std::collections::{HashMap, HashSet};

use cmdr_core::{Entry, Issue, OpKind, Operation, Plan, PlanReport};

use crate::app::{Continuation, Side};
use crate::paths::{basename, fold};
use crate::plan::{Tree, TreeNode, issues_by_op, kind_key};
use crate::ui::list::ListState;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Kind(OpKind),
    Conflict,
    Blocked,
    Excluded,
    /// Not part of the plan.
    Existing,
}

impl Mark {
    /// Icon name and part of the text key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Kind(kind) => kind_key(kind),
            Self::Conflict => "conflict",
            Self::Blocked => "blocked",
            Self::Excluded => "excluded",
            Self::Existing => "existing",
        }
    }
}

#[derive(Default)]
pub struct Stats {
    pub mkdir: usize,
    pub copy: usize,
    pub moved: usize,
    pub rename: usize,
    pub trash: usize,
    pub extract: usize,
    pub pack: usize,
    pub conflicts: usize,
    pub excluded: usize,
}

pub struct PlanPreview {
    pub plan: Plan,
    pub report: PlanReport,
    /// The pane it is shown in.
    pub side: Side,
    /// Runs when the person backs out, e.g. to return to the multi-rename dialog.
    pub on_cancel: Option<Continuation>,
    pub note: Option<String>,
    pub as_tree: bool,
    pub show_existing: bool,
    pub cursor: usize,
    pub list: ListState,
    existing: Vec<Entry>,
    excluded: HashSet<String>,
    collapsed: HashSet<String>,
    violations: HashMap<String, Issue>,
    conflicts: HashMap<String, Issue>,
    /// What makes room, and what takes its place. They are only included together.
    partners: HashMap<String, String>,
    pub tree: Tree,
    /// Indices into the tree.
    pub rows: Vec<usize>,
}

impl PlanPreview {
    pub fn new(plan: Plan, report: PlanReport, side: Side, on_cancel: Option<Continuation>) -> Self {
        let tree = Tree::new(&plan.operations, &[]);
        let mut this = Self {
            side,
            on_cancel,
            note: None,
            as_tree: true,
            show_existing: false,
            cursor: 0,
            list: ListState::new(),
            existing: Vec::new(),
            excluded: HashSet::new(),
            collapsed: HashSet::new(),
            violations: issues_by_op(&report.violations),
            conflicts: issues_by_op(&report.conflicts),
            partners: partners(&plan.operations),
            plan,
            report,
            tree,
            rows: Vec::new(),
        };
        this.update_rows();
        this
    }

    pub fn set_report(&mut self, report: PlanReport) {
        self.violations = issues_by_op(&report.violations);
        self.conflicts = issues_by_op(&report.conflicts);
        self.report = report;
    }

    fn update_rows(&mut self) {
        let mut rows = Vec::new();
        // Depth first, children in order.
        let mut open = vec![0];
        while let Some(at) = open.pop() {
            let node = &self.tree.nodes[at];
            if if self.as_tree { at != 0 } else { node.op.is_some() } {
                rows.push(at);
            }
            if !self.as_tree || !self.collapsed.contains(&node.path) {
                open.extend(node.children.iter().rev());
            }
        }
        self.rows = rows;
        self.move_to(self.cursor as isize);
    }

    pub fn node(&self, row: usize) -> Option<&TreeNode> {
        self.rows.get(row).map(|&at| &self.tree.nodes[at])
    }

    pub fn op(&self, node: &TreeNode) -> Option<&Operation> {
        node.op.map(|i| &self.plan.operations[i])
    }

    /// The operations that would run.
    pub fn included(&self) -> Vec<Operation> {
        let all = self.plan.operations.iter();
        all.filter(|o| !self.excluded.contains(&o.id)).cloned().collect()
    }

    pub fn stats(&self) -> Stats {
        let mut s = Stats { excluded: self.excluded.len(), ..Default::default() };
        for o in self.plan.operations.iter().filter(|o| !self.excluded.contains(&o.id)) {
            if self.conflicts.contains_key(&o.id) {
                s.conflicts += 1;
                continue;
            }
            match o.kind {
                OpKind::Mkdir => s.mkdir += 1,
                OpKind::Copy => s.copy += 1,
                OpKind::Move => s.moved += 1,
                OpKind::Rename => s.rename += 1,
                OpKind::Trash => s.trash += 1,
                OpKind::Extract => s.extract += 1,
                OpKind::Pack => s.pack += 1,
            }
        }
        s
    }

    /// Violations that still apply after exclusions. Any of them blocks the plan.
    pub fn open_violations(&self) -> Vec<&Issue> {
        let excluded = |id: &String| self.excluded.contains(id);
        self.report.violations.iter().filter(|v| !v.op_id.as_ref().is_some_and(excluded)).collect()
    }

    pub fn can_run(&self) -> bool {
        let s = self.stats();
        self.open_violations().is_empty() && s.mkdir + s.copy + s.moved + s.rename + s.trash + s.extract + s.pack > 0
    }

    pub fn mark(&self, node: &TreeNode) -> Mark {
        let Some(o) = self.op(node) else { return Mark::Existing };
        if self.excluded.contains(&o.id) {
            Mark::Excluded
        } else if self.violations.contains_key(&o.id) {
            Mark::Blocked
        } else if self.conflicts.contains_key(&o.id) {
            Mark::Conflict
        } else {
            Mark::Kind(o.kind)
        }
    }

    /// Whether the person has been shown this conflict.
    pub fn knows(&self, conflict: &Issue) -> bool {
        conflict.op_id.as_ref().is_some_and(|id| self.conflicts.contains_key(id))
    }

    pub fn issue(&self, node: &TreeNode) -> Option<&Issue> {
        let id = &self.op(node)?.id;
        self.violations.get(id).or_else(|| self.conflicts.get(id))
    }

    /// The old name, when that differs from what the row already shows.
    pub fn origin(&self, node: &TreeNode) -> Option<&str> {
        let o = self.op(node).filter(|o| !matches!(o.kind, OpKind::Extract | OpKind::Pack))?;
        o.target.as_ref()?;
        let from = basename(o.source.as_deref()?);
        (o.kind == OpKind::Rename || fold(from) != fold(&node.name)).then_some(from)
    }

    pub fn is_collapsed(&self, node: &TreeNode) -> bool {
        self.collapsed.contains(&node.path)
    }

    pub fn move_to(&mut self, row: isize) {
        self.cursor = row.clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
        self.list.reveal(self.cursor);
    }

    /// Collapsing what cannot be collapsed goes to the folder above instead.
    pub fn collapse(&mut self, on: bool) {
        let Some(node) = self.node(self.cursor).filter(|_| self.as_tree) else { return };
        if on && (node.children.is_empty() || self.is_collapsed(node)) {
            if let Some(up) = self.rows.iter().position(|&at| Some(at) == node.parent) {
                self.move_to(up as isize);
            }
            return;
        }
        let path = node.path.clone();
        if on {
            self.collapsed.insert(path);
        } else {
            self.collapsed.remove(&path);
        }
        self.update_rows();
    }

    /// Excludes or includes the row under the cursor. A folder takes everything below it along;
    /// including an item brings its new folders back. Returns whether the plan has to be validated
    /// again: conflicts are only reported for plans without violations.
    pub fn toggle(&mut self) -> bool {
        let Some(&start) = self.rows.get(self.cursor) else { return false };
        let nodes = &self.tree.nodes;
        let id = |at: usize| nodes[at].op.map(|i| &self.plan.operations[i]);
        let mut ids = Vec::new();
        let mut open = vec![start];
        while let Some(at) = open.pop() {
            ids.extend(id(at).map(|o| o.id.clone()));
            if self.as_tree || id(at).is_some_and(|o| o.kind == OpKind::Mkdir) {
                open.extend(&nodes[at].children);
            }
        }
        let partners = |ids: &[String]| ids.iter().filter_map(|id| self.partners.get(id).cloned()).collect::<Vec<_>>();
        if ids.iter().any(|id| !self.excluded.contains(id)) {
            ids.extend(partners(&ids));
            self.excluded.extend(ids);
        } else {
            let mut up = nodes[start].parent;
            while let Some(at) = up {
                ids.extend(id(at).map(|o| o.id.clone()));
                up = nodes[at].parent;
            }
            ids.extend(partners(&ids));
            for id in &ids {
                self.excluded.remove(id);
            }
        }
        !self.report.violations.is_empty() && self.open_violations().is_empty()
    }

    pub fn set_tree(&mut self, on: bool) {
        self.as_tree = on;
        self.cursor = 0;
        self.update_rows();
    }

    /// `existing` is what the common folder holds now. None hides it.
    pub fn set_existing(&mut self, existing: Option<Vec<Entry>>) {
        self.show_existing = existing.is_some();
        self.existing = existing.unwrap_or_default();
        self.tree = Tree::new(&self.plan.operations, &self.existing);
        self.update_rows();
    }
}

/// Both ways: an item that goes to the trash, and the one that is put in its place.
fn partners(ops: &[Operation]) -> HashMap<String, String> {
    let trashed: HashMap<String, &String> = (ops.iter())
        .filter(|o| o.kind == OpKind::Trash)
        .filter_map(|o| Some((fold(o.source.as_deref()?), &o.id)))
        .collect();
    let placed = ops.iter().filter_map(|o| Some((*trashed.get(&fold(o.target.as_deref()?))?, &o.id)));
    placed.flat_map(|(a, b)| [(a.clone(), b.clone()), (b.clone(), a.clone())]).collect()
}

#[cfg(test)]
mod tests {
    use cmdr_core::{Counts, Risk};

    use super::*;
    use crate::plan::tests::entry;
    use crate::plan::{demo_ai_plan, op, op_name, user_plan};

    fn preview(conflict_on: Option<&str>) -> PlanPreview {
        let items = [entry(r"C:\d\a.txt", false), entry(r"C:\d\b.txt", false), entry(r"C:\d\c.pdf", false)];
        let plan = demo_ai_plan(r"C:\d", &items);
        let conflicts = plan.operations.iter().filter(|o| Some(op_name(o)) == conflict_on);
        let conflicts = conflicts
            .map(|o| Issue { op_id: Some(o.id.clone()), code: "target_exists".into(), message: String::new() })
            .collect();
        let report =
            PlanReport { risk: Risk::Medium, reasons: vec![], violations: vec![], conflicts, counts: Counts::default() };
        PlanPreview::new(plan, report, 1, None)
    }

    fn names(p: &PlanPreview) -> Vec<String> {
        (0..p.rows.len()).map(|r| p.node(r).unwrap().name.clone()).collect()
    }

    #[test]
    fn rows_follow_view_and_collapse() {
        let mut p = preview(None);
        assert_eq!(names(&p), ["TXT", "a.txt", "b.txt", "PDF", "c.pdf"]);
        p.collapse(true);
        assert_eq!(names(&p), ["TXT", "PDF", "c.pdf"]);
        p.move_to(2);
        p.collapse(true);
        assert_eq!(p.cursor, 1, "goes to the folder");
        p.set_tree(false);
        assert_eq!(p.rows.len(), 5);
    }

    #[test]
    fn excluding_a_folder_takes_its_items_and_back() {
        let mut p = preview(Some("b.txt"));
        let s = p.stats();
        assert_eq!((s.mkdir, s.moved, s.conflicts), (2, 2, 1));
        p.toggle();
        assert_eq!((p.included().len(), p.stats().excluded), (2, 3));
        p.move_to(1);
        p.toggle();
        // The new folder is needed again.
        assert_eq!(p.included().iter().map(op_name).collect::<Vec<_>>(), ["TXT", "a.txt", "PDF", "c.pdf"]);
        assert!(p.can_run());
    }

    #[test]
    fn a_replacement_is_excluded_as_a_whole() {
        let ops = vec![
            op(OpKind::Trash, Some("/r/a"), None),
            op(OpKind::Copy, Some("/l/a"), Some("/r/a".into())),
            op(OpKind::Copy, Some("/l/b"), Some("/r/b".into())),
        ];
        let report = PlanReport {
            risk: Risk::High,
            reasons: vec![],
            violations: vec![],
            conflicts: vec![],
            counts: Counts::default(),
        };
        let mut p = PlanPreview::new(user_plan(ops, String::new()), report, 1, None);
        assert_eq!(names(&p), ["a", "a", "b"]);
        for row in [0, 1] {
            p.move_to(row);
            p.toggle();
            assert_eq!(p.included().iter().map(op_name).collect::<Vec<_>>(), ["b"]);
            p.toggle();
            assert_eq!(p.included().len(), 3);
        }
    }

    #[test]
    fn violations_block_until_excluded() {
        let mut p = preview(None);
        let bad = p.plan.operations[1].id.clone();
        let mut report = p.report.clone();
        report.violations = vec![Issue { op_id: Some(bad), code: "x".into(), message: String::new() }];
        p.set_report(report);
        assert!(!p.can_run());
        p.move_to(1);
        assert_eq!(p.mark(p.node(1).unwrap()), Mark::Blocked);
        assert!(p.toggle(), "asks for another validation");
        assert!(p.can_run());
    }
}
