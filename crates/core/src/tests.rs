use crate::trashbin::{OsTrash, TrashBin, TrashCache};
use crate::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

mod archive;
mod compare;
mod queue;
mod search;

/// Keeps "trashed" items in a private folder.
struct FakeTrash {
    dir: PathBuf,
    items: Mutex<Vec<(PathBuf, PathBuf)>>,
    restorable: bool,
    broken: bool,
    /// How many there were at the last `note`.
    noted: Mutex<Option<usize>>,
}

impl TrashBin for FakeTrash {
    fn trash(&self, path: &Path) -> Result<(), String> {
        if self.broken {
            return Err("trash is unavailable".into());
        }
        let mut items = self.items.lock().unwrap();
        let stored = self.dir.join(items.len().to_string());
        fs::rename(path, &stored).map_err(|e| e.to_string())?;
        items.push((path.into(), stored));
        Ok(())
    }
    fn can_restore(&self) -> bool {
        self.restorable
    }
    fn note(&self, _: &mut TrashCache) {
        *self.noted.lock().unwrap() = Some(self.items.lock().unwrap().len());
    }
    fn restore(&self, path: &Path, _: i64, _: &mut TrashCache) -> Result<(), String> {
        let items = self.items.lock().unwrap();
        let noted = self.noted.lock().unwrap().unwrap_or(items.len());
        let (_, stored) = items[..noted]
            .iter()
            .rev()
            .find(|(p, _)| p == path)
            .ok_or("not in trash")?;
        fs::rename(stored, path).map_err(|e| e.to_string())
    }
}

struct Fixture {
    dir: TempDir,
    engine: Engine,
}

/// Next to the test binary, not in the OS temp folder: on macOS that is below /var, which the policy
/// blocks.
fn temp() -> TempDir {
    let exe = paths::canonicalize(&std::env::current_exe().unwrap()).unwrap();
    tempfile::tempdir_in(exe.parent().unwrap()).unwrap()
}

impl Fixture {
    fn new() -> Self {
        Self::with(true, false)
    }

    fn with(restorable: bool, broken: bool) -> Self {
        let dir = temp();
        for sub in ["work", "outside", "trash"] {
            fs::create_dir(dir.path().join(sub)).unwrap();
        }
        let trash = FakeTrash {
            dir: dir.path().join("trash"),
            items: Mutex::default(),
            restorable,
            broken,
            noted: Mutex::default(),
        };
        let engine = Engine::open_with(&dir.path().join("data"), Box::new(trash)).unwrap();
        Self { dir, engine }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn p(&self, rel: &str) -> String {
        let sep = std::path::MAIN_SEPARATOR_STR;
        let root = self.root().to_str().unwrap().to_string();
        if rel.is_empty() {
            root
        } else {
            format!("{root}{sep}{}", rel.replace('/', sep))
        }
    }

    fn outside(&self, rel: &str) -> String {
        self.dir
            .path()
            .join("outside")
            .join(rel)
            .to_str()
            .unwrap()
            .into()
    }

    fn write(&self, rel: &str, content: &str) {
        let path = PathBuf::from(self.p(rel));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.p(rel)).unwrap()
    }

    fn has(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.p(rel)).is_ok()
    }

    /// Operation with paths relative to the work folder.
    fn op(&self, kind: OpKind, source: &str, target: &str) -> Operation {
        let path = |rel: &str| (!rel.is_empty()).then(|| self.p(rel));
        raw(kind, path(source), path(target))
    }

    fn ai(&self, ops: Vec<Operation>) -> Plan {
        Plan {
            scope_roots: vec![self.root().to_str().unwrap().into()],
            ..plan(Origin::Ai, ops)
        }
    }

    fn run(&self, plan: &Plan) -> BatchResult {
        self.engine.execute(plan, &mut |_| {}).unwrap()
    }

    fn undo(&self, batch: &BatchResult) -> BatchResult {
        self.engine.undo(&batch.batch_id, &mut |_| {}).unwrap()
    }

    fn tree(&self) -> BTreeMap<String, Option<String>> {
        tree(&self.root())
    }
}

/// Relative path -> content (None for folders).
fn tree(root: &Path) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(dir).unwrap().map(Result::unwrap) {
            let name = item
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            if item.file_type().unwrap().is_dir() {
                stack.push(item.path());
                out.insert(name, None);
            } else {
                out.insert(
                    name,
                    Some(fs::read_to_string(item.path()).unwrap_or_default()),
                );
            }
        }
    }
    out
}

fn raw(kind: OpKind, source: Option<String>, target: Option<String>) -> Operation {
    Operation {
        id: format!("{kind:?}"),
        kind,
        source,
        target,
        reason: None,
        source_stat: None,
        items: Vec::new(),
    }
}

fn plan(origin: Origin, operations: Vec<Operation>) -> Plan {
    Plan {
        id: "plan".into(),
        origin,
        command: Some("test".into()),
        scope_roots: vec![],
        operations,
        resumes: None,
    }
}

fn user(operations: Vec<Operation>) -> Plan {
    plan(Origin::User, operations)
}

fn statuses(result: &BatchResult) -> Vec<OpStatus> {
    result.results.iter().map(|r| r.status).collect()
}

fn message(result: &BatchResult, i: usize) -> &str {
    result.results[i].message.as_deref().unwrap_or("")
}

fn codes(issues: &[Issue]) -> Vec<&str> {
    issues.iter().map(|i| i.code.as_str()).collect()
}

/// Directory link; a junction on Windows because symlinks need extra rights there.
fn link_dir(target: &str, link: &str) -> bool {
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J", link, target])
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link).is_ok();
    if !made {
        eprintln!("skipped: could not create a directory link");
    }
    made
}

use OpKind::*;
use OpStatus::*;

// ---- listing and preview

#[test]
fn lists_a_folder() {
    let f = Fixture::new();
    f.write("a.txt", "hello");
    f.write(".hidden", "");
    f.write("sub/inner.txt", "");
    let listing = list_dir(&f.p("")).unwrap();
    let get = |name: &str| listing.entries.iter().find(|e| e.name == name).unwrap();
    assert_eq!(listing.entries.len(), 3);
    assert_eq!(
        (get("a.txt").size, get("a.txt").is_dir, get("a.txt").hidden),
        (5, false, false)
    );
    assert!(get("a.txt").modified_ms.unwrap() > 1_600_000_000_000);
    assert!(get(".hidden").hidden);
    assert_eq!(
        (get("sub").is_dir, get("sub").size, get("sub").is_symlink),
        (true, 0, false)
    );
    assert_eq!(Path::new(listing.parent.as_ref().unwrap()), f.dir.path());
    assert!(list_dir("relative").is_err());
    assert!(list_dir(&f.p("nope")).is_err());
}

#[test]
fn lists_links_as_links() {
    let f = Fixture::new();
    fs::write(f.outside("x.txt"), "x").unwrap();
    if !link_dir(&f.outside(""), &f.p("link")) {
        return;
    }
    let entry = list_dir(&f.p("")).unwrap().entries.remove(0);
    assert!(entry.is_symlink && entry.is_dir);
    assert_eq!(entry.size, 0);
}

#[test]
fn filesystem_roots_and_home() {
    let roots = roots();
    assert!(!roots.is_empty());
    let root = Path::new(&roots[0].path).ancestors().last().unwrap();
    assert_eq!(root, Path::new(&roots[0].path));
    assert!(Path::new(&home_dir()).is_dir());
    let system = if cfg!(windows) { "C:" } else { "/" };
    assert!(list_dir(system).unwrap().parent.is_none());
}

#[test]
fn previews_text() {
    let f = Fixture::new();
    let show = |bytes: &[u8], max| {
        fs::write(f.p("t"), bytes).unwrap();
        read_text_preview(&f.p("t"), max).unwrap()
    };
    assert_eq!(show("한글".as_bytes(), 100).text, "한글");
    let cut = show("한글".as_bytes(), 4);
    assert_eq!(
        (cut.text.as_str(), cut.truncated, cut.size),
        ("한", true, 6)
    );
    let binary = show(b"MZ\0\0", 100);
    assert_eq!((binary.text.as_str(), binary.binary), ("", true));
    assert_eq!(show(&[0xFF, 0xFE, b'h', 0, b'i', 0], 100).text, "hi");
    assert_eq!(show(&[0xFE, 0xFF, 0, b'h', 0, b'i'], 100).text, "hi");
    assert_eq!(show(b"\xEF\xBB\xBFhi", 100).text, "hi");
    assert!(read_text_preview(&f.p(""), 10).is_err());
}

// ---- operations and undo

#[test]
fn every_operation_and_exact_undo() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    f.write("b.txt", "b");
    f.write("c.txt", "c");
    f.write("tree/one.txt", "1");
    f.write("tree/deep/er/two.txt", "2");
    f.write("gone/x.txt", "x");
    let before = f.tree();
    let batch = f.run(&f.ai(vec![
        f.op(Mkdir, "", "new"),
        f.op(Rename, "a.txt", "renamed.txt"),
        f.op(Move, "b.txt", "new/b.txt"),
        f.op(Copy, "c.txt", "new/c.txt"),
        f.op(Copy, "tree", "implicit/parents/tree"),
        f.op(Move, "tree", "new/tree"),
        f.op(Trash, "gone", ""),
    ]));
    assert_eq!(statuses(&batch), [Done; 7], "{batch:?}");
    assert!(batch.undoable);
    assert_eq!(f.read("renamed.txt"), "a");
    assert_eq!(f.read("new/b.txt"), "b");
    assert_eq!(
        (f.read("c.txt"), f.read("new/c.txt")),
        ("c".into(), "c".into())
    );
    assert_eq!(f.read("implicit/parents/tree/deep/er/two.txt"), "2");
    assert_eq!(f.read("new/tree/one.txt"), "1");
    assert!(!f.has("a.txt") && !f.has("b.txt") && !f.has("tree") && !f.has("gone"));

    let undone = f.undo(&batch);
    assert_eq!(statuses(&undone), [Done; 7], "{undone:?}");
    assert!(!undone.undoable);
    assert_eq!(f.tree(), before);
    assert!(matches!(
        f.engine.undo(&batch.batch_id, &mut |_| {}),
        Err(CoreError::AlreadyUndone(_))
    ));
}

#[test]
fn copy_keeps_mtime() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
    fs::File::options()
        .write(true)
        .open(f.p("a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    f.run(&user(vec![f.op(Copy, "a.txt", "b.txt")]));
    assert_eq!(fs::metadata(f.p("b.txt")).unwrap().modified().unwrap(), old);
}

#[test]
fn never_overwrites() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    f.write("b.txt", "b");
    f.write("dir/x", "x");
    let before = f.tree();
    let plan = user(vec![
        f.op(Copy, "a.txt", "b.txt"),
        f.op(Move, "a.txt", "b.txt"),
        f.op(Rename, "a.txt", "b.txt"),
        f.op(Copy, "a.txt", "a.txt"),
        f.op(Mkdir, "", "dir"),
        f.op(Copy, "missing", "new"),
    ]);
    let report = f.engine.validate(&plan);
    assert!(report.violations.is_empty());
    assert_eq!(
        codes(&report.conflicts),
        [
            "target_exists",
            "duplicate_target",
            "duplicate_target",
            "target_exists",
            "target_exists",
            "source_missing"
        ]
    );
    let batch = f.run(&plan);
    assert_eq!(statuses(&batch), [Skipped; 6]);
    assert!(message(&batch, 0).starts_with("target_exists"));
    assert!(!batch.undoable);
    assert_eq!(f.tree(), before);
    assert!(matches!(
        f.engine.undo(&batch.batch_id, &mut |_| {}),
        Err(CoreError::NotUndoable(_))
    ));
}

#[test]
fn primitives_refuse_an_existing_target() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("b", "b");
    let (a, b) = (PathBuf::from(f.p("a")), PathBuf::from(f.p("b")));
    assert!(fsops::rename_noreplace(&a, &b).is_err());
    assert!(fsops::copy_tree(&a, &b, &Cancel::default()).is_err());
    assert_eq!((f.read("a"), f.read("b")), ("a".into(), "b".into()));
}

#[test]
fn target_that_appears_during_the_batch_is_kept() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    let batch = f
        .engine
        .execute(&user(vec![f.op(Move, "a.txt", "b.txt")]), &mut |p| {
            if p.current.is_some() {
                f.write("b.txt", "someone else's");
            }
        })
        .unwrap();
    assert_eq!(statuses(&batch), [Skipped]);
    assert_eq!(
        (f.read("a.txt"), f.read("b.txt")),
        ("a".into(), "someone else's".into())
    );
}

#[test]
fn chains_within_one_plan() {
    let f = Fixture::new();
    f.write("a", "A");
    f.write("b", "B!");
    f.write("d/x", "x");
    let before = f.tree();
    let plan = user(vec![
        f.op(Rename, "a", "tmp"),
        f.op(Rename, "b", "a"),
        f.op(Rename, "tmp", "b"),
        f.op(Rename, "d", "e"),
        f.op(Rename, "e/x", "e/y"),
        f.op(Copy, "d/x", "never"),
    ]);
    assert_eq!(
        codes(&f.engine.validate(&plan).conflicts),
        ["source_missing"]
    );
    let batch = f.run(&plan);
    assert_eq!(
        statuses(&batch),
        [Done, Done, Done, Done, Done, Skipped],
        "{batch:?}"
    );
    assert_eq!(
        (f.read("a"), f.read("b"), f.read("e/y")),
        ("B!".into(), "A".into(), "x".into())
    );
    f.undo(&batch);
    assert_eq!(f.tree(), before);
}

#[test]
#[cfg(windows)]
fn case_only_rename() {
    let f = Fixture::new();
    f.write("photo.JPG", "p");
    let batch = f.run(&f.ai(vec![f.op(Rename, "photo.JPG", "Photo.jpg")]));
    assert_eq!(statuses(&batch), [Done]);
    assert!(f.tree().contains_key("Photo.jpg"));
    f.undo(&batch);
    assert!(f.tree().contains_key("photo.JPG"));
}

#[test]
fn batch_continues_after_a_failure() {
    let f = Fixture::with(true, true); // the trash always fails
    f.write("a", "a");
    f.write("b", "b");
    f.write("file", "");
    let batch = f.run(&user(vec![
        f.op(Trash, "a", ""),
        f.op(Copy, "b", "file/below-a-file/x"),
        f.op(Rename, "b", "c"),
    ]));
    assert_eq!(statuses(&batch), [Failed, Failed, Done], "{batch:?}");
    assert!(message(&batch, 0).contains("trash is unavailable"));
    assert!(f.has("a") && f.has("c"));
    let summary = &f.engine.history(10).unwrap()[0];
    assert_eq!(
        (summary.op_count, summary.done_count, summary.failed_count),
        (3, 1, 2)
    );
}

#[test]
fn changed_file_is_skipped() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("b", "b");
    let batch = f
        .engine
        .execute(
            &f.ai(vec![f.op(Rename, "a", "a2"), f.op(Rename, "b", "b2")]),
            &mut |p| {
                if p.done == 1 && p.current.is_some() {
                    f.write("b", "edited meanwhile");
                }
            },
        )
        .unwrap();
    assert_eq!(statuses(&batch), [Done, Skipped]);
    assert!(message(&batch, 1).starts_with("changed"));
    assert_eq!(f.read("b"), "edited meanwhile");
}

#[test]
fn undo_skips_what_no_longer_fits_and_can_be_retried() {
    let f = Fixture::new();
    f.write("a", "a");
    let moved = f.run(&user(vec![f.op(Rename, "a", "b")]));
    f.write("a", "new a");
    let first = f.undo(&moved);
    assert_eq!(statuses(&first), [Skipped]);
    assert!(first.undoable && message(&first, 0).starts_with("target_exists"));
    fs::remove_file(f.p("a")).unwrap();
    assert_eq!(statuses(&f.undo(&moved)), [Done]);
    assert_eq!(f.read("a"), "a");

    let made = f.run(&user(vec![f.op(Mkdir, "", "dir")]));
    f.write("dir/kept", "mine");
    let result = f.undo(&made);
    assert!(message(&result, 0).starts_with("not_empty"));
    assert_eq!(f.read("dir/kept"), "mine");
}

#[test]
fn trash_without_restore_support_is_not_undoable() {
    let f = Fixture::with(false, false);
    f.write("a", "a");
    f.write("b", "b");
    let batch = f.run(&user(vec![f.op(Trash, "a", "")]));
    assert_eq!((statuses(&batch), batch.undoable), (vec![Done], false));
    let mixed = f.run(&user(vec![f.op(Rename, "b", "c"), f.op(Trash, "c", "")]));
    assert!(mixed.undoable);
    let result = f.undo(&mixed);
    assert_eq!(statuses(&result), [Skipped, Skipped]);
    assert!(message(&result, 0).contains("not restorable on this platform"));
}

#[test]
fn move_across_volumes_copies_then_trashes() {
    // Exercises the cross-volume path directly; a second volume is not available everywhere.
    let f = Fixture::new();
    f.write("d/x", "x");
    f.write("d/e/y", "y");
    let bin = |broken, name: &str| {
        let dir = f.dir.path().join(name);
        fs::create_dir(&dir).unwrap();
        FakeTrash {
            dir,
            items: Mutex::default(),
            restorable: true,
            broken,
            noted: Mutex::default(),
        }
    };
    let (from, to) = (PathBuf::from(f.p("d")), PathBuf::from(f.p("moved")));
    let before = f.tree();
    let error = fsops::move_across(&bin(true, "t1"), &from, &to, &Cancel::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("trash"), "{error}");
    assert_eq!(f.tree(), before, "a failed move leaves no copy behind");
    let trash = bin(false, "t2");
    fsops::move_across(&trash, &from, &to, &Cancel::default()).unwrap();
    assert!(!f.has("d"));
    assert_eq!(f.read("moved/e/y"), "y");
    assert_eq!(trash.items.lock().unwrap().len(), 1);
}

// ---- links

#[test]
fn links_are_not_followed() {
    let f = Fixture::new();
    fs::write(f.outside("precious.txt"), "precious").unwrap();
    f.write("d/a.txt", "a");
    if !link_dir(&f.outside(""), &f.p("d/link")) {
        return;
    }
    let batch = f.run(&f.ai(vec![
        f.op(Copy, "d", "copy"),
        f.op(Move, "d/link", "link2"),
        f.op(Trash, "link2", ""),
        f.op(Trash, "copy", ""),
    ]));
    assert_eq!(statuses(&batch), [Done; 4], "{batch:?}");
    let stored = f.dir.path().join("trash").join("1").join("link");
    assert!(
        paths::is_link(&stored),
        "the copy contains a link, not the linked files"
    );
    assert_eq!(
        fs::read_to_string(f.outside("precious.txt")).unwrap(),
        "precious"
    );
    assert_eq!(statuses(&f.undo(&batch)), [Done; 4]);
    assert!(paths::is_link(Path::new(&f.p("d/link"))));
    assert_eq!(
        fs::read_to_string(f.outside("precious.txt")).unwrap(),
        "precious"
    );
}

#[test]
fn link_created_by_the_plan_cannot_be_used_to_escape() {
    let f = Fixture::new();
    fs::write(f.outside("precious.txt"), "precious").unwrap();
    f.write("a.txt", "a");
    if !link_dir(&f.outside(""), &f.p("link")) {
        return;
    }
    let plan = f.ai(vec![
        f.op(Rename, "link", "innocent"),
        f.op(Copy, "a.txt", "innocent/planted.txt"),
        f.op(Trash, "innocent/precious.txt", ""),
    ]);
    assert!(
        f.engine.validate(&plan).violations.is_empty(),
        "only visible while running"
    );
    let batch = f.run(&plan);
    assert_eq!(statuses(&batch), [Done, Skipped, Skipped], "{batch:?}");
    assert_eq!(fs::read_dir(f.outside("")).unwrap().count(), 1);
}

// ---- policy

#[test]
fn scope_escapes_are_rejected() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    f.write("sub/b.txt", "b");
    fs::write(f.outside("x.txt"), "x").unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    let up = format!("{}{sep}..{sep}outside{sep}x.txt", f.p("sub/.."));
    let inside = f.p("a.txt");
    let mut cases = vec![
        raw(Trash, Some(f.outside("x.txt")), None),
        raw(Trash, Some(up.clone()), None),
        raw(Copy, Some(inside.clone()), Some(f.outside("new.txt"))),
        raw(Copy, Some(f.outside("x.txt")), Some(f.p("x.txt"))),
        raw(
            Copy,
            Some(inside.clone()),
            Some(format!(
                "{}{sep}..{sep}..{sep}outside{sep}n.txt",
                f.p("none")
            )),
        ),
        raw(Trash, Some(f.root().to_str().unwrap().into()), None),
        // Shares the scope's name as a string prefix only.
        raw(Mkdir, None, Some(format!("{}-evil", f.root().display()))),
    ];
    if link_dir(&f.outside(""), &f.p("link")) {
        cases.push(f.op(Trash, "link/x.txt", ""));
        cases.push(f.op(Copy, "a.txt", "link/new.txt"));
        cases.push(f.op(Mkdir, "", "link/deep/new"));
    }
    let before = tree(&f.dir.path().join("outside"));
    for op in cases {
        let plan = f.ai(vec![op.clone()]);
        let report = f.engine.validate(&plan);
        assert_eq!(codes(&report.violations), ["outside_scope"], "{op:?}");
        assert!(matches!(
            f.engine.execute(&plan, &mut |_| {}),
            Err(CoreError::PolicyViolation(_))
        ));
        let mcp = Plan {
            origin: Origin::Mcp,
            ..plan
        };
        assert!(!f.engine.validate(&mcp).violations.is_empty());
    }
    assert_eq!(tree(&f.dir.path().join("outside")), before);
    assert!(f.engine.history(10).unwrap().is_empty());

    // ".." that stays inside is fine, and people are not bound to a scope.
    let ok = raw(
        Copy,
        Some(format!("{}{sep}..{sep}a.txt", f.p("sub"))),
        Some(f.p("c.txt")),
    );
    assert!(f.engine.validate(&f.ai(vec![ok])).violations.is_empty());
    assert!(
        f.engine
            .validate(&user(vec![raw(Trash, Some(up), None)]))
            .violations
            .is_empty()
    );
}

#[test]
fn bad_scope_roots() {
    let f = Fixture::new();
    f.write("a", "a");
    let home = PathBuf::from(home_dir());
    let system = if cfg!(windows) {
        std::env::var("SystemRoot").unwrap()
    } else {
        "/etc".into()
    };
    let mut roots: Vec<String> = vec![
        home.ancestors().last().unwrap().to_str().unwrap().into(),
        home.to_str().unwrap().into(),
        home.parent().unwrap().to_str().unwrap().into(),
        system,
        f.p("missing"),
        "relative".into(),
        String::new(),
    ];
    if cfg!(windows) {
        roots.push(r"C:\Program Files".into());
        roots.push(r"\\?\C:\".into());
        roots.push(home.to_str().unwrap().to_uppercase());
    }
    for root in roots {
        let plan = Plan {
            scope_roots: vec![root.clone()],
            ..f.ai(vec![f.op(Trash, "a", "")])
        };
        assert!(
            codes(&f.engine.validate(&plan).violations).contains(&"bad_scope"),
            "{root}"
        );
    }
    let none = Plan {
        scope_roots: vec![],
        ..f.ai(vec![])
    };
    assert_eq!(codes(&f.engine.validate(&none).violations), ["bad_scope"]);
}

#[test]
fn blocklist() {
    let f = Fixture::new();
    f.write("a", "a");
    for name in [
        ".ssh/config",
        ".aws/credentials",
        ".gnupg/x",
        ".git",
        ".git/config",
        ".GIT/config",
        ".env",
        ".env.local",
        "id_rsa",
        "id_rsa.pub",
        "id_ed25519",
        "x.pem",
        "x.KEY",
        "x.pfx",
        "x.p12",
        "x.kdbx",
        "Login Data",
        "Cookies",
    ] {
        for op in [f.op(Trash, name, ""), f.op(Copy, "a", name)] {
            let report = f.engine.validate(&f.ai(vec![op]));
            assert_eq!(codes(&report.violations), ["blocked_path"], "{name}");
        }
        assert!(
            f.engine
                .validate(&user(vec![f.op(Copy, "a", name)]))
                .violations
                .is_empty(),
            "{name}"
        );
    }
    for name in [
        ".gitignore",
        ".github/x",
        ".environment",
        "monkey",
        "Cookies/recipe.txt",
    ] {
        assert!(
            f.engine
                .validate(&f.ai(vec![f.op(Copy, "a", name)]))
                .violations
                .is_empty(),
            "{name}"
        );
    }
}

#[test]
fn rules_for_every_origin() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("d/x", "x");
    let fs_root = f
        .root()
        .ancestors()
        .last()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let sep = std::path::MAIN_SEPARATOR;
    let mut cases = vec![
        (raw(Trash, Some(fs_root.clone()), None), "root_target"),
        (raw(Copy, Some(f.p("a")), Some(fs_root)), "root_target"),
        (raw(Trash, Some(home_dir()), None), "root_target"),
        (raw(Trash, Some("a.txt".into()), None), "not_absolute"),
        (raw(Trash, None, None), "invalid_name"),
        (
            raw(Mkdir, None, Some(format!("{}{sep}", f.p("new")))),
            "invalid_name",
        ),
        (raw(Trash, Some(f.p("d/..")), None), "invalid_name"),
        (f.op(Rename, "a", "d/a"), "rename_parent"),
        (f.op(Move, "d", "d/inner"), "into_self"),
        (f.op(Copy, "d", "d/x/y/z"), "into_self"),
    ];
    if cfg!(windows) {
        for name in [
            "a:b",
            "a?",
            "CON",
            "com1.txt",
            "dot.",
            "space ",
            ".git::$DATA",
        ] {
            cases.push((f.op(Copy, "a", name), "invalid_name"));
        }
        cases.push((f.op(Move, "d", "D/inner"), "into_self"));
        cases.push((
            raw(Trash, Some(format!(r"\\?\{}", f.p("a"))), None),
            "invalid_name",
        ));
    }
    for (op, code) in cases {
        let report = f.engine.validate(&user(vec![op.clone()]));
        assert_eq!(codes(&report.violations), [code], "{op:?}");
    }
}

#[test]
fn one_violation_blocks_the_whole_plan() {
    let f = Fixture::new();
    f.write("a", "a");
    let before = f.tree();
    let plan = f.ai(vec![
        f.op(Rename, "a", "b"),
        raw(Trash, Some(f.outside("")), None),
    ]);
    assert!(
        f.engine
            .execute(&plan, &mut |_| panic!("must not start"))
            .is_err()
    );
    assert_eq!(f.tree(), before);
}

#[test]
fn risk_and_counts() {
    let f = Fixture::new();
    f.write("a", "a");
    let risk = |ops| f.engine.validate(&f.ai(ops)).risk;
    let dirs = |n: usize| {
        (0..n)
            .map(|i| f.op(Mkdir, "", &format!("d{i}")))
            .collect::<Vec<_>>()
    };
    assert_eq!(risk(vec![]), Risk::Low);
    assert_eq!(risk(dirs(99)), Risk::Medium);
    assert_eq!(risk(dirs(100)), Risk::High);
    assert_eq!(risk(vec![f.op(Trash, "a", "")]), Risk::High);
    // Only a plan that no person made is high because of its folders.
    f.write("sub/x", "x");
    for ops in [
        vec![f.op(Mkdir, "", "n"), f.op(Mkdir, "", "n/m")],
        vec![f.op(Move, "sub", "n/sub")],
    ] {
        let report = f.engine.validate(&f.ai(ops.clone()));
        assert_eq!(
            (report.risk, report.reasons),
            (Risk::High, vec![RiskReason::Structure])
        );
        assert_eq!(f.engine.validate(&user(ops)).risk, Risk::Medium);
    }
    let counts = f
        .engine
        .validate(&f.ai(vec![f.op(Move, "a", "b"), f.op(Mkdir, "", "c")]))
        .counts;
    assert_eq!((counts.move_, counts.mkdir, counts.copy), (1, 1, 0));
    if cfg!(windows) {
        let across = raw(Move, Some(f.p("a")), Some(r"Q:\a".into()));
        assert_eq!(f.engine.validate(&user(vec![across])).risk, Risk::High);
    }
}

// ---- journal

#[test]
fn journal_survives_reopening() {
    let f = Fixture::new();
    f.write("a", "a");
    let first = f.run(&f.ai(vec![f.op(Rename, "a", "b")]));
    let second = f.run(&user(vec![f.op(Mkdir, "", "dir")]));
    let Fixture { dir, engine } = f;
    drop(engine);
    let engine = Engine::open(&dir.path().join("data")).unwrap();
    let history = engine.history(10).unwrap();
    let ids: Vec<_> = history.iter().map(|b| b.batch_id.as_str()).collect();
    assert_eq!(ids, [second.batch_id.as_str(), first.batch_id.as_str()]);
    assert_eq!(
        (history[1].origin, history[1].command.as_deref()),
        (Origin::Ai, Some("test"))
    );
    assert!(history[1].undoable && !history[1].undone);
    assert_eq!(engine.history(1).unwrap().len(), 1);
    engine.undo(&first.batch_id, &mut |_| {}).unwrap();
    assert!(dir.path().join("work").join("a").exists());
    let after = &engine.history(10).unwrap()[1];
    assert!(after.undone && !after.undoable);
    assert!(matches!(
        engine.undo("nope", &mut |_| {}),
        Err(CoreError::BatchNotFound(_))
    ));
}

#[test]
fn journal_is_written_before_files_are_touched() {
    let f = Fixture::new();
    f.write("a", "a");
    let mut seen = None;
    f.engine
        .execute(&user(vec![f.op(Rename, "a", "b")]), &mut |p| {
            // Also shows that history and undo are usable from a callback without a deadlock.
            seen.get_or_insert((f.engine.history(1).unwrap().remove(0), f.has("a")));
            assert!(matches!(
                f.engine.undo(&p.batch_id, &mut |_| {}),
                Err(CoreError::BatchRunning(_))
            ));
        })
        .unwrap();
    let (summary, untouched) = seen.unwrap();
    assert!(untouched);
    assert_eq!(
        (summary.op_count, summary.done_count, summary.undoable),
        (1, 0, false)
    );
}

#[test]
fn engine_is_shareable_and_errors_serialize() {
    fn check<T: Send + Sync>(_: Arc<T>) {}
    let f = Fixture::new();
    let error = f.engine.undo("nope", &mut |_| {}).unwrap_err();
    assert_eq!(
        serde_json::to_string(&error).unwrap(),
        format!("{:?}", error.to_string())
    );
    check(Arc::new(f.engine));
}

// ---- run by hand: cargo test -p cmdr-core -- --ignored

#[test]
#[ignore = "sends temporary items to the real OS trash and restores them"]
fn real_trash_round_trip() {
    if !OsTrash.can_restore() {
        return;
    }
    let f = Fixture::new();
    let engine = Engine::open(&f.dir.path().join("data2")).unwrap();
    fs::write(f.outside("precious.txt"), "precious").unwrap();
    f.write("file.txt", "content");
    f.write("dir/inner.txt", "inner");
    let linked = link_dir(&f.outside(""), &f.p("link"));
    let before = f.tree();
    let mut ops = vec![f.op(Trash, "file.txt", ""), f.op(Trash, "dir", "")];
    if linked {
        ops.push(f.op(Trash, "link", ""));
    }
    let batch = engine.execute(&f.ai(ops), &mut |_| {}).unwrap();
    assert!(statuses(&batch).iter().all(|s| *s == Done), "{batch:?}");
    assert!(f.tree().is_empty());
    let undone = engine.undo(&batch.batch_id, &mut |_| {}).unwrap();
    assert!(statuses(&undone).iter().all(|s| *s == Done), "{undone:?}");
    assert_eq!(f.tree(), before);
    assert_eq!(
        fs::read_to_string(f.outside("precious.txt")).unwrap(),
        "precious"
    );
}

#[test]
#[ignore = "slow: creates 100,000 files"]
fn lists_100k_entries_quickly() {
    let f = Fixture::new();
    for i in 0..100_000 {
        fs::File::create(f.root().join(format!("file-{i}.txt"))).unwrap();
    }
    let start = std::time::Instant::now();
    let count = list_dir(&f.p("")).unwrap().entries.len();
    eprintln!("listed {count} entries in {:?}", start.elapsed());
    assert_eq!(count, 100_000);
}

#[test]
fn undo_keeps_a_copy_that_was_edited_afterwards() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    fx.write("b.txt", "two");
    let done = fx.run(&fx.ai(vec![
        fx.op(OpKind::Copy, "a.txt", "a-copy.txt"),
        fx.op(OpKind::Copy, "b.txt", "b-copy.txt"),
    ]));
    assert_eq!(statuses(&done), [OpStatus::Done, OpStatus::Done]);
    fx.write("a-copy.txt", "edited after the copy");

    let undone = fx.undo(&done);
    // Undo runs last operation first.
    assert_eq!(statuses(&undone), [OpStatus::Done, OpStatus::Skipped]);
    assert!(message(&undone, 1).starts_with("changed"));
    assert!(!fx.has("b-copy.txt"));
    assert_eq!(fx.read("a-copy.txt"), "edited after the copy");
}

// ---- cancelling

#[test]
fn cancelling_keeps_what_is_done_and_skips_the_rest() {
    let f = Fixture::new();
    for name in ["a", "b", "c"] {
        f.write(name, name);
    }
    let before = f.tree();
    let cancel = Cancel::default();
    let ops = ["a", "b", "c"].map(|n| f.op(Rename, n, &format!("{n}2")));
    let batch = f
        .engine
        .execute_until(&user(ops.to_vec()), &cancel, &mut |p| {
            if p.done == 1 {
                cancel.request();
            }
        })
        .unwrap();
    // The request came after the check for the second operation's turn, before it started.
    assert_eq!(statuses(&batch), [Done, Skipped, Skipped]);
    assert!(batch.undoable && batch.results[1..].iter().all(OpResult::cancelled));
    assert!(f.has("a2") && f.has("b") && f.has("c"));
    assert!(f.engine.recover().unwrap().is_empty());
    f.undo(&batch);
    assert_eq!(f.tree(), before);
}

#[test]
fn cancelling_inside_a_copy_removes_the_incomplete_part() {
    let f = Fixture::new();
    f.write("d/x", "x");
    f.write("d/e/y", "y");
    let before = f.tree();
    let cancel = Cancel::default();
    cancel.request();
    let (from, to) = (PathBuf::from(f.p("d")), PathBuf::from(f.p("copy")));
    let stopped = fsops::copy_tree(&from, &to, &cancel);
    assert!(matches!(stopped, Err(fsops::Fail::Cancelled)));
    assert_eq!(f.tree(), before);

    // In the middle of one big file. Sparse, so that it costs no space.
    let big = fs::File::create(f.p("big")).unwrap();
    big.set_len(8 << 30).unwrap();
    let cancel = Cancel::default();
    let (started, copy) = (std::time::Instant::now(), PathBuf::from(f.p("big2")));
    let (stopped, seen) = std::thread::scope(|s| {
        let job = s.spawn(|| fsops::copy_tree(Path::new(&f.p("big")), &copy, &cancel));
        while !copy.exists() && !job.is_finished() {
            std::thread::yield_now();
        }
        let seen = !job.is_finished();
        cancel.request();
        (job.join().unwrap(), seen)
    });
    // A filesystem that clones may be faster than the request.
    if seen && stopped.is_err() {
        assert!(matches!(stopped, Err(fsops::Fail::Cancelled)));
        assert!(!copy.exists() && f.has("big"));
        assert!(started.elapsed().as_secs() < 10);
    }
}

#[test]
fn a_cancelled_undo_can_be_finished_later() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("b", "b");
    let before = f.tree();
    let batch = f.run(&user(vec![
        f.op(Rename, "a", "a2"),
        f.op(Rename, "b", "b2"),
    ]));
    let cancel = Cancel::default();
    let half = f
        .engine
        .undo_until(&batch.batch_id, &cancel, &mut |p| {
            if p.done == 1 {
                cancel.request();
            }
        })
        .unwrap();
    assert_eq!(statuses(&half), [Done, Skipped]);
    assert!(half.undoable && f.has("a2") && f.has("b"));
    let summary = f.engine.history(1).unwrap().remove(0);
    assert_eq!((summary.undoable, summary.undoable_count), (true, 1));
    assert_eq!(statuses(&f.undo(&batch)), [Done]);
    assert_eq!(f.tree(), before);
}

// ---- changes after the plan was made

#[test]
fn a_file_that_changed_since_the_plan_was_made_is_skipped() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("b", "b");
    let mut plan = f.ai(vec![
        f.op(Rename, "a", "tmp"),
        f.op(Rename, "tmp", "a2"),
        f.op(Trash, "b", ""),
    ]);
    assert!(f.engine.prepare(&mut plan).conflicts.is_empty());
    // The second one gets its file from the first.
    assert_eq!(plan.operations[1].source_stat.unwrap().size, 1);
    f.write("b", "edited while the preview was open");
    let report = f.engine.validate(&plan);
    assert_eq!(codes(&report.conflicts), ["changed"]);
    // Preparing again does not accept the change.
    assert_eq!(codes(&f.engine.prepare(&mut plan).conflicts), ["changed"]);
    let batch = f.run(&plan);
    assert_eq!(statuses(&batch), [Done, Done, Skipped]);
    assert!(f.has("a2") && f.has("b"));
}

// ---- recovery

/// Runs the plan until `stop` says that the app dies, and opens the journal again.
fn crash(f: Fixture, plan: &Plan, stop: impl Fn(&Progress) -> bool) -> Fixture {
    let run = std::panic::AssertUnwindSafe(|| {
        f.engine.execute(plan, &mut |p| {
            // Not a panic message that looks like a failed test.
            if stop(&p) {
                std::panic::resume_unwind(Box::new("crash"));
            }
        })
    });
    assert!(std::panic::catch_unwind(run).is_err());
    reopen(f)
}

fn reopen(f: Fixture) -> Fixture {
    let Fixture { dir, engine } = f;
    drop(engine);
    let trash = FakeTrash {
        dir: dir.path().join("trash"),
        items: Mutex::default(),
        restorable: true,
        broken: false,
        noted: Mutex::default(),
    };
    let engine = Engine::open_with(&dir.path().join("data"), Box::new(trash)).unwrap();
    Fixture { dir, engine }
}

/// Makes operation `seq` of the only batch look as if the app had died while it ran.
fn cut_off(f: &Fixture, seq: usize, action: &str) {
    let db = rusqlite::Connection::open(f.dir.path().join("data/journal.db")).unwrap();
    db.execute_batch("UPDATE batches SET finished = 0").unwrap();
    let inverse = format!(r#"{{"action":"{action}","createdDirs":[],"trashedAt":null}}"#);
    db.execute(
        "UPDATE ops SET status = CASE seq WHEN ?1 THEN 'running' ELSE 'pending' END,
            inverse = CASE seq WHEN ?1 THEN ?2 END WHERE seq >= ?1",
        rusqlite::params![seq as i64, inverse],
    )
    .unwrap();
}

#[test]
fn an_interrupted_batch_can_be_continued() {
    let f = Fixture::new();
    for name in ["a", "b", "c"] {
        f.write(name, name);
    }
    let before = f.tree();
    let plan = f.ai(["a", "b", "c"]
        .map(|n| f.op(Move, n, &format!("dir/{n}")))
        .to_vec());
    let f = crash(f, &plan, |p| p.done == 1);

    let found = f.engine.recover().unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].batch.done_count,
            found[0].remaining,
            found[0].undoing
        ),
        (1, 2, false)
    );
    assert!(found[0].incomplete.is_none() && found[0].batch.undoable);
    // Until something is decided, it is found again.
    assert_eq!(f.engine.recover().unwrap().len(), 1);

    f.write("c", "changed after the crash");
    let rest = f.engine.resume_plan(&found[0].batch.batch_id).unwrap();
    assert_eq!(
        (rest.origin, &rest.scope_roots),
        (Origin::Ai, &plan.scope_roots)
    );
    assert_eq!(codes(&f.engine.validate(&rest).conflicts), ["changed"]);
    let second = f.run(&rest);
    assert_eq!(statuses(&second), [Done, Skipped]);
    assert!(f.engine.recover().unwrap().is_empty());

    f.write("c", "c");
    f.undo(&second);
    f.engine
        .undo(&found[0].batch.batch_id, &mut |_| {})
        .unwrap();
    assert_eq!(f.tree(), before);
}

#[test]
fn an_interrupted_batch_can_be_undone_or_left() {
    for undo in [true, false] {
        let f = Fixture::new();
        f.write("a", "a");
        f.write("b", "b");
        let before = f.tree();
        let plan = user(vec![f.op(Rename, "a", "a2"), f.op(Rename, "b", "b2")]);
        let f = crash(f, &plan, |p| p.done == 1);
        let id = f.engine.recover().unwrap().remove(0).batch.batch_id;
        if undo {
            f.engine.undo(&id, &mut |_| {}).unwrap();
            assert_eq!(f.tree(), before);
        } else {
            f.engine.dismiss(&id).unwrap();
            assert!(f.engine.history(1).unwrap()[0].undoable);
        }
        assert!(f.engine.recover().unwrap().is_empty());
    }
}

#[test]
fn the_operation_in_flight_is_judged_by_the_files() {
    // Finished, but not written down.
    let f = Fixture::new();
    for name in ["a", "b", "c"] {
        f.write(name, name);
    }
    let before = f.tree();
    let all = [
        (f.op(Rename, "a", "a2"), "moveBack"),
        (f.op(Move, "a", "a2"), "moveBack"),
        (f.op(Copy, "a", "a2"), "trashCopy"),
        (f.op(Mkdir, "", "new"), "removeDir"),
    ];
    for (op, action) in all {
        let f = Fixture::new();
        for name in ["a", "b", "c"] {
            f.write(name, name);
        }
        f.run(&user(
            vec![op.clone()].into_iter().map(|o| f_op(&f, &o)).collect(),
        ));
        cut_off(&f, 0, action);
        assert!(
            f.engine.recover().unwrap().is_empty(),
            "nothing is left to do"
        );
        let batch = f.engine.history(1).unwrap().remove(0);
        assert_eq!((batch.done_count, batch.undoable), (1, true), "{op:?}");
        f.engine.undo(&batch.batch_id, &mut |_| {}).unwrap();
        assert_eq!(f.tree(), before, "{op:?}");
    }

    // Written down, but nothing had happened yet.
    let batch = f.run(&user(vec![f.op(Rename, "a", "a2")]));
    fs::rename(f.p("a2"), f.p("a")).unwrap();
    cut_off(&f, 0, "moveBack");
    // Somebody else's file, which a rename cannot have left there.
    f.write("a2", "not ours");
    let found = f.engine.recover().unwrap();
    assert_eq!((found[0].remaining, found[0].batch.undoable), (1, false));
    let rest = f.engine.resume_plan(&batch.batch_id).unwrap();
    assert_eq!(
        codes(&f.engine.validate(&rest).conflicts),
        ["target_exists"]
    );
    assert_eq!(f.read("a2"), "not ours");
}

/// The same operation in the folder of another fixture.
fn f_op(f: &Fixture, op: &Operation) -> Operation {
    let name = |path: &Option<String>| {
        let name = Path::new(path.as_deref()?).file_name()?.to_str()?;
        Some(f.p(name))
    };
    raw(op.kind, name(&op.source), name(&op.target))
}

#[test]
fn an_incomplete_copy_is_replaced_or_removed() {
    for resume in [true, false] {
        let f = Fixture::new();
        f.write("src/one", "1");
        f.write("src/two", "22");
        let before = f.tree();
        let batch = f.run(&user(vec![f.op(Copy, "src", "dst")]));
        fs::write(f.p("dst/two"), "2").unwrap();
        cut_off(&f, 0, "trashCopy");
        let found = f.engine.recover().unwrap();
        assert_eq!(found[0].incomplete.as_deref(), Some(f.p("dst").as_str()));
        assert_eq!((found[0].remaining, found[0].batch.failed_count), (1, 1));
        if resume {
            let rest = f.engine.resume_plan(&batch.batch_id).unwrap();
            let kinds: Vec<_> = rest.operations.iter().map(|o| o.kind).collect();
            assert_eq!(kinds, [Trash, Copy]);
            assert_eq!(statuses(&f.run(&rest)), [Done, Done]);
            assert_eq!(f.read("dst/two"), "22");
            // The first batch must not take the complete copy away.
            let result = f.undo(&batch);
            assert!(message(&result, 0).starts_with("changed"), "{result:?}");
            assert_eq!(f.read("dst/two"), "22");
        } else {
            assert_eq!(statuses(&f.undo(&batch)), [Done]);
            assert_eq!(f.tree(), before);
        }
    }
}

#[test]
fn an_interrupted_undo_can_be_finished() {
    let f = Fixture::new();
    f.write("a", "a");
    f.write("b", "b");
    let before = f.tree();
    let batch = f.run(&user(vec![
        f.op(Rename, "a", "a2"),
        f.op(Rename, "b", "b2"),
    ]));
    let run = std::panic::AssertUnwindSafe(|| {
        f.engine.undo(&batch.batch_id, &mut |p| {
            if p.done == 1 {
                std::panic::resume_unwind(Box::new("crash"));
            }
        })
    });
    assert!(std::panic::catch_unwind(run).is_err());
    let f = reopen(f);
    let found = f.engine.recover().unwrap();
    assert_eq!((found[0].undoing, found[0].remaining), (true, 1));
    assert_eq!(statuses(&f.undo(&batch)), [Done]);
    assert_eq!(f.tree(), before);
    assert!(f.engine.recover().unwrap().is_empty());
}

#[test]
fn a_batch_running_in_another_window_is_not_interrupted() {
    let f = Fixture::new();
    f.write("a", "a");
    let other = Engine::open(&f.dir.path().join("data")).unwrap();
    f.engine
        .execute(&user(vec![f.op(Rename, "a", "b")]), &mut |p| {
            if p.current.is_none() {
                return;
            }
            assert!(other.recover().unwrap().is_empty());
            assert!(matches!(
                other.undo(&p.batch_id, &mut |_| {}),
                Err(CoreError::BatchRunning(_))
            ));
        })
        .unwrap();
    assert!(other.history(1).unwrap()[0].undoable);
}

#[test]
fn a_journal_of_the_first_version_is_upgraded() {
    let dir = temp();
    let db = rusqlite::Connection::open(dir.path().join("journal.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE batches (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
            plan_id TEXT NOT NULL, created_ms INTEGER NOT NULL, origin TEXT NOT NULL, command TEXT,
            risk TEXT NOT NULL, finished INTEGER NOT NULL DEFAULT 0, undone INTEGER NOT NULL DEFAULT 0);
         INSERT INTO batches (id, plan_id, created_ms, origin, risk, finished) VALUES ('x', 'p', 1, 'user', 'low', 1);
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(db);
    for _ in 0..2 {
        let engine = Engine::open(dir.path()).unwrap();
        assert_eq!(engine.history(5).unwrap()[0].batch_id, "x");
        assert!(engine.recover().unwrap().is_empty());
        // An older version of the app that opens the file afterwards does this.
        let db = rusqlite::Connection::open(dir.path().join("journal.db")).unwrap();
        db.execute_batch("PRAGMA user_version = 1").unwrap();
    }
}
