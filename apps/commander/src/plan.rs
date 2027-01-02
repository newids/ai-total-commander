//! Building plans and reading reports (plan.ts). Every file change goes through one of these.
use std::collections::{HashMap, HashSet};

use cmdr_core::{Entry, Issue, OpKind, Operation, Origin, Plan, PlanReport, RiskReason};

use crate::i18n::{pick, t, tf};
use crate::paths::{basename, common_parent, dirname, fold, join, split_ext};

pub fn op(kind: OpKind, source: Option<&str>, target: Option<String>) -> Operation {
    Operation {
        id: uuid::Uuid::new_v4().to_string(),
        kind,
        source: source.map(Into::into),
        target,
        reason: None,
        source_stat: None,
        items: Vec::new(),
    }
}

/// A plan the person asked for. `command` is what the history shows; see [`describe`].
pub fn user_plan(operations: Vec<Operation>, command: String) -> Plan {
    Plan {
        id: uuid::Uuid::new_v4().to_string(),
        origin: Origin::User,
        command: Some(command),
        scope_roots: Vec::new(),
        operations,
        resumes: None,
    }
}

/// One copy or move per item, keeping the names.
pub fn transfer(kind: OpKind, items: &[Entry], dir: &str) -> Vec<Operation> {
    items.iter().map(|e| op(kind, Some(&e.path), Some(join(dir, &e.name)))).collect()
}

/// The path the operation is about: where its result ends up, or what it removes.
pub fn op_path(o: &Operation) -> &str {
    o.target.as_deref().or(o.source.as_deref()).unwrap_or_default()
}

/// What the person knows the item as.
pub fn op_name(o: &Operation) -> &str {
    match o.kind {
        // The item, unless everything goes into a folder named after the archive.
        OpKind::Extract | OpKind::Pack => return basename(op_path(o)),
        _ => {}
    }
    basename(o.source.as_deref().or(o.target.as_deref()).unwrap_or_default())
}

/// The kinds in a plan, the one the person asked for first. Mkdir is left out unless it is the only
/// one, because it prepares the others; trash comes last for the same reason.
pub fn kinds(plan: &Plan) -> Vec<OpKind> {
    let order = [OpKind::Extract, OpKind::Pack, OpKind::Copy, OpKind::Move, OpKind::Rename, OpKind::Trash];
    let has = |kind: &OpKind| plan.operations.iter().any(|o| o.kind == *kind);
    let found: Vec<_> = order.into_iter().filter(has).collect();
    if found.is_empty() { vec![OpKind::Mkdir] } else { found }
}

/// Part of the text and icon keys: "kind.copy", "plan.copy".
pub fn kind_key(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Mkdir => "mkdir",
        OpKind::Copy => "copy",
        OpKind::Move => "move",
        OpKind::Rename => "rename",
        OpKind::Trash => "trash",
        OpKind::Extract => "extract",
        OpKind::Pack => "pack",
    }
}

pub fn kind_text(kind: OpKind) -> String {
    t(&format!("kind.{}", kind_key(kind)))
}

/// Stored as the plan's command, so the history can say what a keyboard operation did.
pub fn describe(kind: OpKind, names: &[&str], to: Option<&str>) -> String {
    let mut text = format!("{}: {}", kind_text(kind), names.first().unwrap_or(&""));
    if names.len() > 1 {
        text += &format!(" {}", tf("confirm.more", &[("n", (names.len() - 1).into())]));
    }
    if let Some(to) = to {
        text += &format!(" → {to}");
    }
    text
}

/// Stand-in for a model answer: groups the files of one folder by extension.
pub fn demo_ai_plan(dir: &str, entries: &[Entry]) -> Plan {
    let existing: HashSet<String> = entries.iter().filter(|e| e.is_dir).map(|e| fold(&e.name)).collect();
    let mut groups: Vec<(String, Vec<&Entry>)> = Vec::new();
    for e in entries.iter().filter(|e| !e.is_dir && !e.is_symlink && !e.hidden) {
        let ext = split_ext(&e.name, false).1.to_uppercase();
        let name = if ext.is_empty() { t("demo.noExt") } else { ext };
        match groups.iter_mut().find(|(g, _)| *g == name) {
            Some((_, files)) => files.push(e),
            None => groups.push((name, vec![e])),
        }
    }
    let mut operations = Vec::new();
    for (name, files) in groups {
        let reason = if name == t("demo.noExt") {
            t("demo.reasonNone")
        } else {
            tf("demo.reason", &[("ext", name.as_str().into())])
        };
        let folder = join(dir, &name);
        if !existing.contains(&fold(&name)) {
            operations.push(op(OpKind::Mkdir, None, Some(folder.clone())));
        }
        for f in files {
            operations.push(op(OpKind::Move, Some(&f.path), Some(join(&folder, &f.name))));
        }
        for o in operations.iter_mut().filter(|o| o.reason.is_none()) {
            o.reason = Some(reason.clone());
        }
    }
    Plan {
        origin: Origin::Ai,
        scope_roots: vec![dir.to_string()],
        ..user_plan(operations, t("demo.command"))
    }
}

pub fn is_blocked(report: &PlanReport) -> bool {
    !report.violations.is_empty()
}

pub fn issues_by_op(issues: &[Issue]) -> HashMap<String, Issue> {
    issues.iter().filter_map(|i| Some((i.op_id.clone()?, i.clone()))).collect()
}

pub struct TreeNode {
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// Index into the plan's operations. None for folders and items the plan leaves alone.
    pub op: Option<usize>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

/// Folder structure as it would look after a plan, limited to what the plan touches.
pub struct Tree {
    /// The first one is the common folder.
    pub nodes: Vec<TreeNode>,
    by_path: HashMap<String, usize>,
}

impl Tree {
    pub fn new(ops: &[Operation], existing: &[Entry]) -> Self {
        let base = common_parent(ops.iter().map(op_path));
        let mut tree = Self { nodes: Vec::new(), by_path: HashMap::from([(fold(&base), 0)]) };
        tree.nodes.push(TreeNode {
            name: base.clone(),
            path: base,
            depth: 0,
            op: None,
            parent: None,
            children: Vec::new(),
        });
        for (i, o) in ops.iter().enumerate() {
            match tree.by_path.get(&fold(op_path(o))) {
                Some(&known) if known != 0 && tree.nodes[known].op.is_none() => {
                    tree.nodes[known].op = Some(i);
                }
                _ => {
                    tree.add(op_path(o), Some(i));
                }
            }
        }
        let leaving: HashSet<String> = ops
            .iter()
            .filter(|o| !matches!(o.kind, OpKind::Copy | OpKind::Extract | OpKind::Pack))
            .filter_map(|o| o.source.as_deref().map(fold))
            .collect();
        for e in existing {
            let key = fold(&e.path);
            if !leaving.contains(&key) && !tree.by_path.contains_key(&key) {
                tree.add(&e.path, None);
            }
        }
        tree
    }

    fn folder(&mut self, path: &str) -> usize {
        match self.by_path.get(&fold(path)) {
            Some(&known) => known,
            None => self.add(path, None),
        }
    }

    fn add(&mut self, path: &str, op: Option<usize>) -> usize {
        let parent = dirname(path).map_or(0, |dir| self.folder(dir));
        let index = self.nodes.len();
        self.nodes.push(TreeNode {
            path: path.to_string(),
            name: basename(path).to_string(),
            depth: self.nodes[parent].depth + 1,
            op,
            parent: Some(parent),
            children: Vec::new(),
        });
        self.nodes[parent].children.push(index);
        self.by_path.entry(fold(path)).or_insert(index);
        index
    }
}

/// Why the risk is high, in a few words. Empty if it is not.
pub fn reasons(report: &PlanReport) -> String {
    let text = |reason: &RiskReason| match reason {
        RiskReason::ManyItems => pick("작업 100개 이상", "100 operations or more"),
        RiskReason::Trash => pick("휴지통으로 이동", "moves items to the trash"),
        RiskReason::OtherVolume => pick("다른 드라이브로 이동", "moves to another drive"),
        RiskReason::Structure => pick("폴더 구조 변경", "changes the folder structure"),
        RiskReason::Synced => pick(
            "클라우드 동기화 폴더(다른 기기에도 반영됨)",
            "folder synced with a cloud service (other devices change too)",
        ),
    };
    report.reasons.iter().map(text).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn entry(path: &str, is_dir: bool) -> Entry {
        Entry {
            name: basename(path).into(),
            path: path.into(),
            is_dir,
            is_symlink: false,
            hidden: false,
            size: 1,
            modified_ms: None,
        }
    }

    #[test]
    fn transfers_keep_names() {
        let items = [entry(r"C:\a\보고서.txt", false), entry(r"C:\a\x", true)];
        let ops = transfer(OpKind::Copy, &items, r"D:\");
        assert_eq!(ops[0].source.as_deref(), Some(r"C:\a\보고서.txt"));
        assert_eq!(ops[0].target.as_deref(), Some(r"D:\보고서.txt"));
        assert_eq!(ops[1].target.as_deref(), Some(r"D:\x"));
        assert_ne!(ops[0].id, ops[1].id);
        let plan = user_plan(ops, describe(OpKind::Copy, &["보고서.txt", "x"], Some(r"D:\")));
        assert_eq!(plan.command.as_deref(), Some(r"복사: 보고서.txt 외 1개 → D:\"));
        assert_eq!(kinds(&plan), [OpKind::Copy]);
        let mixed = [
            op(OpKind::Mkdir, None, Some("/d".into())),
            op(OpKind::Trash, Some("/a"), None),
            op(OpKind::Copy, Some("/b"), Some("/a".into())),
        ];
        assert_eq!(kinds(&user_plan(mixed.to_vec(), String::new())), [OpKind::Copy, OpKind::Trash]);
        assert_eq!(kinds(&user_plan(mixed[..1].to_vec(), String::new())), [OpKind::Mkdir]);
    }

    #[test]
    fn demo_stays_in_scope() {
        let mut hidden = entry(r"C:\d\.secret", false);
        hidden.hidden = true;
        let items = [
            entry(r"C:\d\a.txt", false),
            entry(r"C:\d\b.TXT", false),
            entry(r"C:\d\c.pdf", false),
            entry(r"C:\d\README", false),
            entry(r"C:\d\pdf", true),
            hidden,
        ];
        let plan = demo_ai_plan(r"C:\d", &items);
        assert_eq!(plan.origin, Origin::Ai);
        assert_eq!(plan.scope_roots, [r"C:\d"]);
        // "pdf" exists already, so only TXT and the group without extension are created.
        assert_eq!(plan.operations.iter().filter(|o| o.kind == OpKind::Mkdir).count(), 2);
        assert_eq!(plan.operations.iter().filter(|o| o.kind == OpKind::Move).count(), 4);
        assert!(plan.operations.iter().all(|o| o.reason.is_some() && op_path(o).starts_with(r"C:\d\")));
    }

    #[test]
    fn builds_the_tree() {
        let items = [entry(r"C:\d\a.txt", false), entry(r"C:\d\b.txt", false), entry(r"C:\d\keep", true)];
        let plan = demo_ai_plan(r"C:\d", &items);
        let tree = Tree::new(&plan.operations, &items);
        assert_eq!(tree.nodes[0].path, r"C:\d");
        let top: Vec<_> = tree.nodes[0].children.iter().map(|&i| tree.nodes[i].name.as_str()).collect();
        // The moved files left; the untouched folder is still there.
        assert_eq!(top, ["TXT", "keep"]);
        let folder = &tree.nodes[tree.nodes[0].children[0]];
        assert!(folder.op.is_some());
        assert_eq!((folder.children.len(), tree.nodes[folder.children[0]].depth), (2, 2));
    }
}
