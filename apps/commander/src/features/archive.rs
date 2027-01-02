//! ZIP files: opening them like folders, extracting and packing. What the list shows inside one
//! cannot be changed; the core reads it each time.
use std::path::MAIN_SEPARATOR;

use cmdr_core::{Entry, OpKind, Operation, single_item};
use gpui::{Context, Window, prelude::*};

use crate::app::Commander;
use crate::commands::{Command, with_keys};
use crate::dialogs::prompt::PromptDialog;
use crate::features::viewer;
use crate::flow::{Submit, names};
use crate::i18n::{core_error, pick, t};
use crate::paths::{basename, fold, join, resolve_path, split_ext};
use crate::plan::{describe, op, user_plan};
use crate::state::file_preview::is_zip;

pub const COMMANDS: &[Command] = &[
    Command::new("archive.extract", ("압축 풀기", "Extract archive"), &["Alt+F9"], |app, w, cx| app.extract_all(w, cx)),
    Command::new("archive.pack", ("ZIP으로 압축하기", "Pack to ZIP"), &["Alt+F5"], |app, w, cx| app.pack(w, cx)),
    Command::new("archive.open", ("압축 파일로 열기", "Open as archive"), &["Ctrl+PageDown"], open_as_archive).list(),
];

/// Commands that would change something inside an archive.
pub const REFUSED: [&str; 8] = [
    "file.move",
    "file.rename",
    "file.multiRename",
    "file.mkdir",
    "file.trash",
    "archive.pack",
    "ai.tidy",
    "dev.aiDemo",
];

const NESTED: (&str, &str) = (
    "압축 파일 안에 있는 압축 파일은 {file.copy}로 꺼낸 뒤 열 수 있습니다.",
    "Copy an archive inside an archive out with {file.copy} to open it.",
);

/// For files that are ZIP archives under another name, like .docx and .jar.
fn open_as_archive(app: &mut Commander, _: &mut Window, cx: &mut Context<Commander>) {
    let Some(e) = app.tab().current().cloned() else { return };
    if app.tab().archive().is_some() && !e.is_dir {
        return app.say(with_keys(pick(NESTED.0, NESTED.1)), false, cx);
    }
    app.load(app.active, e.path, None, cx).detach();
}

/// The path that the archive knows an item by.
fn inner(archive: &str, path: &str) -> String {
    let rest = path.strip_prefix(archive).unwrap_or_default();
    rest.trim_start_matches(MAIN_SEPARATOR).replace(MAIN_SEPARATOR, "/")
}

/// One operation per item, keeping the names.
pub fn extract(archive: &str, items: &[Entry], dir: &str) -> Vec<Operation> {
    let one = |e: &Entry| extract_one(archive, inner(archive, &e.path), join(dir, &e.name));
    items.iter().map(one).collect()
}

fn extract_one(archive: &str, inner: String, target: String) -> Operation {
    Operation { items: vec![inner], ..op(OpKind::Extract, Some(archive), Some(target)) }
}

/// Everything in an archive. A single item goes right into the folder, several ones into a new folder
/// with the name of the archive, so that they do not mix with what is there.
fn extract_whole(archive: &str, single: Option<String>, dir: &str) -> Operation {
    match single {
        Some(name) => {
            let target = join(dir, &name);
            extract_one(archive, name, target)
        }
        None => extract_one(archive, String::new(), join(dir, split_ext(basename(archive), false).0)),
    }
}

/// Which name a new archive gets: that of the only item, or of the folder.
fn pack_name(items: &[Entry], folder: &str, taken: &[Entry]) -> String {
    let base = match items {
        [only] => split_ext(&only.name, only.is_dir).0,
        _ => basename(folder),
    };
    // A root has no name.
    let base = base.trim_matches(['/', '\\', ':']);
    let base = if base.is_empty() { "archive" } else { base };
    let free = |name: &String| !taken.iter().any(|e| fold(&e.name) == fold(name));
    let numbered = (2..).map(|n| format!("{base} ({n}).zip"));
    std::iter::once(format!("{base}.zip")).chain(numbered).find(free).unwrap_or_default()
}

impl Commander {
    pub fn refuse_in_archive(&mut self, cx: &mut Context<Self>) {
        let text = "압축 파일 안에서는 내용을 바꿀 수 없습니다. {file.copy}로 꺼낸 뒤 작업하세요.";
        let en = "Nothing inside an archive can be changed. Copy it out with {file.copy} first.";
        self.say(with_keys(pick(text, en)), false, cx);
    }

    /// Opens a ZIP file, or a file inside one. False if `e` is neither.
    pub fn open_archived(&mut self, e: &Entry, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.tab().archive().is_none() {
            if is_zip(e) {
                self.load(self.active, e.path.clone(), None, cx).detach();
            }
            return is_zip(e);
        }
        if is_zip(e) {
            self.say(with_keys(pick(NESTED.0, NESTED.1)), false, cx);
        } else {
            viewer::show(self, e.clone(), window, cx);
        }
        true
    }

    /// Asks for a folder and extracts the chosen archives, or the one the list is in.
    fn extract_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let archives: Vec<String> = match self.tab().archive() {
            Some(archive) => vec![archive.to_string()],
            None => self.tab().targets().into_iter().filter(|e| !e.is_dir).map(|e| e.path).collect(),
        };
        if archives.is_empty() {
            return self.say(pick("압축 파일에 커서를 놓고 실행하세요.", "Put the cursor on an archive first."), false, cx);
        }
        let here = self.tree_folder();
        let other = self.panes[self.other()].tab();
        let start = if self.has_target() && other.archive().is_none() { other.path.clone() } else { here.clone() };
        let home = self.home.clone();
        let context = match &archives[..] {
            [only] => basename(only).to_string(),
            _ => pick(&format!("압축 파일 {}개", archives.len()), &format!("{} archives", archives.len())).to_string(),
        };
        let note = pick(
            "항목이 여러 개이면 압축 파일 이름으로 새 폴더를 만들어 그 안에 풉니다.",
            "Several items go into a new folder with the name of the archive.",
        );
        self.open_modal(window, cx, |window, cx| {
            let title = pick("압축 풀기", "Extract archive").to_string();
            PromptDialog::new(title, "extract.target", pick("압축 풀기", "Extract").into(), window, cx)
                .context(format!("{context}. {note}"))
                .value(&start, cx)
                .on_submit(move |typed, _, window, cx| {
                    let dir = resolve_path(&here, typed.trim(), &home);
                    let archives = archives.clone();
                    let (read, to) = (archives.clone(), dir.clone());
                    let ops = cx.background_spawn(async move {
                        let one = |archive: &String| {
                            let single = single_item(archive).map_err(|e| core_error(&e))?;
                            Ok(extract_whole(archive, single.map(|(name, _)| name), &to))
                        };
                        read.iter().map(one).collect::<Result<Vec<_>, String>>()
                    });
                    cx.spawn_in(window, async move |this, cx| {
                        let ops = match ops.await {
                            Ok(ops) => ops,
                            Err(e) => return Some(e),
                        };
                        let names: Vec<&str> = archives.iter().map(|a| basename(a)).collect();
                        let plan = user_plan(ops, describe(OpKind::Extract, &names, Some(&dir)));
                        let single = plan.operations.len() == 1;
                        let checked = this.update_in(cx, |this, window, cx| {
                            if single {
                                let focus = plan.operations[0].target.as_deref().map(basename).unwrap_or_default();
                                let focus = focus.to_string();
                                return Some(this.submit_typed(plan, focus, window, cx));
                            }
                            this.submit(plan, Submit::default(), window, cx);
                            None
                        });
                        checked.ok()??.await
                    })
                })
        });
    }

    /// Asks for a name and packs the chosen items.
    fn pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.tab().targets();
        if items.is_empty() {
            return self.say(t("msg.nothing"), false, cx);
        }
        if !self.one_folder(&items, cx) {
            return;
        }
        let dir = self.tab().path.clone();
        let value = pack_name(&items, &dir, self.tab().entries());
        let home = self.home.clone();
        let n = items.len();
        self.open_modal(window, cx, |window, cx| {
            let title = pick("ZIP으로 압축하기", "Pack to ZIP").to_string();
            PromptDialog::new(title, "pack.name", pick("압축하기", "Pack").into(), window, cx)
                .context(pick(&format!("항목 {n}개, {dir}"), &format!("{n} item(s), {dir}")).to_string())
                .value(&value, cx)
                .on_submit(move |typed, app, window, cx| {
                    let mut target = resolve_path(&dir, typed.trim(), &home);
                    if !split_ext(basename(&target), false).1.eq_ignore_ascii_case("zip") {
                        target.push_str(".zip");
                    }
                    let name = basename(&target).to_string();
                    let plan = pack_plan(&dir, &items, target);
                    app.submit_typed(plan, name, window, cx)
                })
        });
    }
}

fn pack_plan(dir: &str, items: &[Entry], target: String) -> cmdr_core::Plan {
    let command = describe(OpKind::Pack, &names(items), Some(&target));
    let items = names(items).into_iter().map(Into::into).collect();
    user_plan(vec![Operation { items, ..op(OpKind::Pack, Some(dir), Some(target)) }], command)
}

#[cfg(test)]
mod tests {
    use cmdr_core::{Cancel, Engine, OpStatus, list_dir};

    use super::*;

    fn entry(path: &str, is_dir: bool) -> Entry {
        Entry {
            name: basename(path).into(),
            path: path.into(),
            is_dir,
            is_symlink: false,
            hidden: false,
            size: 0,
            modified_ms: None,
        }
    }

    #[test]
    fn refused_commands_exist() {
        assert_eq!(REFUSED.iter().find(|id| crate::commands::by_id(id).is_none()), None);
    }

    #[test]
    fn names_of_new_archives() {
        let (a, b) = (entry("/d/보고서.docx", false), entry("/d/v1.2", true));
        assert_eq!(pack_name(std::slice::from_ref(&a), "/d", &[]), "보고서.zip");
        assert_eq!(pack_name(std::slice::from_ref(&b), "/d", &[]), "v1.2.zip");
        let both = [a, b];
        assert_eq!(pack_name(&both, "/work/문서", &[]), "문서.zip");
        assert_eq!(pack_name(&both, "/", &[]), "archive.zip");
        let taken = [entry("/work/문서.ZIP", false), entry("/work/문서 (2).zip", false)];
        assert_eq!(pack_name(&both, "/work/문서", &taken), "문서 (3).zip");
    }

    #[test]
    fn whole_archives_do_not_scatter() {
        let one = extract_whole("/d/a.zip", Some("docs".into()), "/out");
        assert_eq!((one.target.as_deref(), &*one.items), (Some("/out/docs"), &["docs".to_string()][..]));
        let many = extract_whole("/d/a.zip", None, "/out");
        assert_eq!((many.target.as_deref(), &*many.items), (Some("/out/a"), &[String::new()][..]));
    }

    /// From the list of an archive to files on the disk.
    #[test]
    fn packs_lists_and_extracts() {
        let dir = tempfile::tempdir_in(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        std::fs::create_dir_all(at("src/sub")).unwrap();
        std::fs::write(at("src/sub/b.txt"), "b").unwrap();
        let engine = Engine::open(&dir.path().join("data")).unwrap();
        let run = |plan: &cmdr_core::Plan| {
            let result = engine.execute_until(plan, &Cancel::default(), &mut |_| {}).unwrap();
            assert!(result.results.iter().all(|r| r.status == OpStatus::Done), "{result:?}");
        };
        run(&pack_plan(dir.path().to_str().unwrap(), &[entry(&at("src"), true)], at("p.zip")));
        let top = list_dir(&at("p.zip")).unwrap();
        let src = list_dir(&top.entries[0].path).unwrap();
        let ops = extract(&at("p.zip"), &src.entries, &at("out"));
        assert_eq!(ops[0].items, ["src/sub"]);
        run(&user_plan(ops, String::new()));
        assert_eq!(std::fs::read_to_string(at("out/sub/b.txt")).unwrap(), "b");
    }
}
