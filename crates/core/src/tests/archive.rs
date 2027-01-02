use super::*;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Name -> content; a name that ends with `/` is a folder.
fn zip_bytes(items: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in items {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if name.ends_with('/') {
            zip.add_directory(*name, options).unwrap();
        } else {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

/// Replaces a name in the archive by other bytes of the same length.
fn renamed(mut zip: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut at = 0;
    while let Some(i) = zip[at..].windows(from.len()).position(|w| w == from) {
        zip[at + i..at + i + to.len()].copy_from_slice(to);
        at += i + to.len();
    }
    zip
}

fn sample(f: &Fixture) -> String {
    let bytes = zip_bytes(&[
        ("a.txt", "one"),
        ("docs/", ""),
        ("docs/계획.txt", "two"),
        ("docs/deep/x.txt", "three"),
    ]);
    fs::write(f.p("a.zip"), bytes).unwrap();
    f.p("a.zip")
}

fn names(listing: &Listing) -> Vec<&str> {
    let mut names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    names
}

fn extract(f: &Fixture, zip: &str, inner: &str, target: &str) -> Operation {
    Operation {
        items: vec![inner.into()],
        ..f.op(Extract, zip, target)
    }
}

fn pack(f: &Fixture, folder: &str, items: &[&str], target: &str) -> Operation {
    Operation {
        items: items.iter().map(|s| s.to_string()).collect(),
        ..raw(Pack, Some(f.p(folder)), Some(f.p(target)))
    }
}

#[test]
fn an_archive_is_listed_like_a_folder() {
    let f = Fixture::new();
    let zip = sample(&f);
    let sep = std::path::MAIN_SEPARATOR;
    let top = list_dir(&zip).unwrap();
    assert_eq!(names(&top), ["a.txt", "docs"]);
    assert_eq!(top.path, zip);
    assert_eq!(top.parent, Some(f.p("")));
    assert_eq!(top.archive.as_ref(), Some(&zip));
    let docs = top.entries.iter().find(|e| e.is_dir).unwrap();
    assert_eq!(docs.path, format!("{zip}{sep}docs"));
    let inside = list_dir(&docs.path).unwrap();
    // "deep" has no entry of its own.
    assert_eq!(names(&inside), ["deep", "계획.txt"]);
    assert_eq!(inside.parent.as_ref(), Some(&zip));
    let file = inside.entries.iter().find(|e| !e.is_dir).unwrap();
    assert_eq!(file.size, 3);
    assert_eq!(read_text_preview(&file.path, 100).unwrap().text, "two");
    let cut = read_text_preview(&file.path, 2).unwrap();
    assert_eq!(
        (cut.text.as_str(), cut.truncated, cut.size),
        ("tw", true, 3)
    );
    let deep = list_dir(&format!("{zip}{sep}docs{sep}deep")).unwrap();
    assert_eq!(deep.parent, Some(docs.path.clone()));

    assert_eq!(archived_size(&zip), Some(11));
    assert_eq!(archived_size(&docs.path), Some(8));
    assert_eq!(archived_size(&f.p("")), None);
    assert_eq!(read_archived(&file.path, 3), Some(b"two".to_vec()));
    assert_eq!(read_archived(&file.path, 2), None);
    assert_eq!(single_item(&zip).unwrap(), None);

    assert!(list_dir(&format!("{zip}{sep}nothing")).is_err());
    assert!(list_dir(&format!("{zip}{sep}a.txt")).is_err());
    assert!(read_text_preview(&docs.path, 10).is_err());
    f.write("note.txt", "text");
    let error = list_dir(&f.p("note.txt")).unwrap_err();
    assert!(matches!(error, CoreError::NotAnArchive(_)), "{error}");
    assert!(matches!(
        list_dir(&f.p("missing")).unwrap_err(),
        CoreError::Io { .. }
    ));
    assert!(list_dir(&f.p("")).unwrap().archive.is_none());
}

#[test]
fn old_korean_names_are_readable() {
    let f = Fixture::new();
    let bytes = zip_bytes(&[("12345678.txt", "a"), ("1234/b.txt", "b")]);
    // CP949 for 한글문서 and 한글.
    let bytes = renamed(
        bytes,
        b"12345678.txt",
        b"\xC7\xD1\xB1\xDB\xB9\xAE\xBC\xAD.txt",
    );
    let bytes = renamed(bytes, b"1234/b.txt", b"\xC7\xD1\xB1\xDB/b.txt");
    fs::write(f.p("old.zip"), bytes).unwrap();
    let listing = list_dir(&f.p("old.zip")).unwrap();
    assert_eq!(names(&listing), ["한글", "한글문서.txt"]);
    let result = f.run(&user(vec![extract(
        &f,
        "old.zip",
        "한글문서.txt",
        "한글문서.txt",
    )]));
    assert_eq!(statuses(&result), [Done]);
    assert_eq!(f.read("한글문서.txt"), "a");

    // Not Korean: the code page of the format.
    let bytes = renamed(zip_bytes(&[("x.txt", "a")]), b"x.txt", b"\x82.txt");
    fs::write(f.p("old2.zip"), bytes).unwrap();
    assert_eq!(names(&list_dir(&f.p("old2.zip")).unwrap()), ["é.txt"]);
}

#[test]
fn extracts_items_and_takes_them_back() {
    let f = Fixture::new();
    sample(&f);
    let before = f.tree();
    let plan = user(vec![
        extract(&f, "a.zip", "a.txt", "out/a.txt"),
        extract(&f, "a.zip", "docs", "out/docs"),
        extract(&f, "a.zip", "", "all"),
    ]);
    let report = f.engine.validate(&plan);
    assert!(
        report.violations.is_empty() && report.conflicts.is_empty(),
        "{report:?}"
    );
    assert_eq!(report.counts.extract, 3);
    let result = f.run(&plan);
    assert_eq!(statuses(&result), [Done; 3], "{result:?}");
    assert_eq!(f.read("out/a.txt"), "one");
    assert_eq!(f.read("out/docs/계획.txt"), "two");
    assert_eq!(f.read("out/docs/deep/x.txt"), "three");
    assert_eq!(f.read("all/docs/deep/x.txt"), "three");
    let listed = list_dir(&f.p("a.zip")).unwrap();
    let inside = listed.entries.iter().find(|e| e.name == "a.txt").unwrap();
    let outside = list_dir(&f.p("out")).unwrap();
    let outside = outside.entries.iter().find(|e| e.name == "a.txt").unwrap();
    assert_eq!(inside.modified_ms, outside.modified_ms);

    let undone = f.undo(&result);
    assert_eq!(statuses(&undone), [Done; 3], "{undone:?}");
    assert_eq!(f.tree(), before);
}

#[test]
fn undo_keeps_what_was_worked_on_after_extracting() {
    let f = Fixture::new();
    sample(&f);
    let result = f.run(&user(vec![
        extract(&f, "a.zip", "docs", "docs"),
        extract(&f, "a.zip", "a.txt", "a.txt"),
    ]));
    f.write("docs/new.txt", "mine");
    f.write("a.txt", "edited");
    let undone = f.undo(&result);
    assert_eq!(statuses(&undone), [Skipped; 2]);
    assert!(message(&undone, 0).starts_with("changed"));
    assert_eq!(f.read("docs/new.txt"), "mine");
}

#[test]
fn extracting_never_overwrites_or_leaves_the_target() {
    let f = Fixture::new();
    sample(&f);
    f.write("taken/keep.txt", "keep");
    let plan = user(vec![extract(&f, "a.zip", "docs", "taken")]);
    assert_eq!(
        codes(&f.engine.validate(&plan).conflicts),
        ["target_exists"]
    );
    assert_eq!(statuses(&f.run(&plan)), [Skipped]);
    assert_eq!(f.tree()["taken/keep.txt"], Some("keep".into()));

    let bytes = zip_bytes(&[
        ("../up.txt", "bad"),
        ("x/../../up2.txt", "bad"),
        ("..\\up3.txt", "bad"),
        ("/etc/abs.txt", "rooted"),
        ("ok.txt", "fine"),
    ]);
    fs::write(f.p("evil.zip"), bytes).unwrap();
    assert_eq!(
        names(&list_dir(&f.p("evil.zip")).unwrap()),
        ["etc", "ok.txt"]
    );
    let result = f.run(&user(vec![extract(&f, "evil.zip", "", "evil")]));
    assert_eq!(statuses(&result), [Done]);
    assert_eq!(f.read("evil/etc/abs.txt"), "rooted");
    for name in ["up.txt", "up2.txt", "up3.txt", "evil/up.txt"] {
        assert!(!f.has(name), "{name}");
    }
}

#[test]
fn links_in_an_archive_are_left_out() {
    let f = Fixture::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    zip.add_symlink("d/link", "../../outside", options).unwrap();
    zip.start_file("d/link/planted.txt", options).unwrap();
    zip.write_all(b"bad").unwrap();
    zip.start_file("d/ok.txt", options).unwrap();
    zip.add_symlink("only", "/etc", options).unwrap();
    fs::write(f.p("l.zip"), zip.finish().unwrap().into_inner()).unwrap();
    let result = f.run(&user(vec![
        extract(&f, "l.zip", "d", "d"),
        extract(&f, "l.zip", "only", "only"),
    ]));
    assert_eq!(statuses(&result), [Done, Skipped], "{result:?}");
    assert!(message(&result, 1).starts_with("left_out: 1"), "{result:?}");
    assert!(f.has("d/ok.txt") && !f.has("only"));
    assert!(!fs::symlink_metadata(f.p("d/link")).is_ok_and(|m| m.is_symlink()));
    assert!(tree(&f.dir.path().join("outside")).is_empty());
}

#[test]
fn a_damaged_archive_leaves_nothing_behind() {
    let f = Fixture::new();
    // Stored, so that the content can be changed without breaking the compression.
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for name in ["d/1.txt", "d/2.txt"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"CONTENT").unwrap();
    }
    let mut bytes = zip.finish().unwrap().into_inner();
    let second = bytes.windows(7).rposition(|w| w == b"CONTENT").unwrap();
    bytes[second] = b'X';
    fs::write(f.p("bad.zip"), &bytes).unwrap();
    let before = f.tree();
    let result = f.run(&user(vec![extract(&f, "bad.zip", "", "new/out")]));
    assert_eq!(statuses(&result), [Failed]);
    assert!(!result.undoable);
    assert_eq!(f.tree(), before);

    fs::write(f.p("cut.zip"), &bytes[..40]).unwrap();
    assert!(matches!(
        list_dir(&f.p("cut.zip")),
        Err(CoreError::NotAnArchive(_))
    ));
    let result = f.run(&user(vec![extract(&f, "cut.zip", "", "cut")]));
    assert_eq!(statuses(&result), [Failed]);
    assert!(!f.has("cut"));
}

/// The compressed data holds more than the archive says.
#[test]
fn an_entry_cannot_be_larger_than_announced() {
    let f = Fixture::new();
    let content = "0".repeat(1_000_000);
    let mut bytes = zip_bytes(&[("big.txt", &content)]);
    let real = 1_000_000u32.to_le_bytes();
    let mut changed = 0;
    while let Some(at) = bytes.windows(4).position(|w| w == real) {
        bytes[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
        changed += 1;
    }
    assert!(changed >= 1);
    fs::write(f.p("bomb.zip"), bytes).unwrap();
    let result = f.run(&user(vec![extract(&f, "bomb.zip", "big.txt", "big.txt")]));
    assert_eq!(statuses(&result), [Failed], "{result:?}");
    assert!(!f.has("big.txt"));
}

#[test]
fn packs_items_and_takes_the_archive_back() {
    let f = Fixture::new();
    f.write("src/보고서.txt", "one");
    f.write("src/dir/b.txt", &"b".repeat(300_000));
    f.write("src/other.txt", "no");
    fs::create_dir(f.p("src/dir/empty")).unwrap();
    let before = f.tree();
    let plan = user(vec![pack(&f, "src", &["보고서.txt", "dir"], "new/p.zip")]);
    assert_eq!(f.engine.validate(&plan).counts.pack, 1);
    let result = f.run(&plan);
    assert_eq!(statuses(&result), [Done], "{result:?}");
    let listing = list_dir(&f.p("new/p.zip")).unwrap();
    assert_eq!(names(&listing), ["dir", "보고서.txt"]);
    assert!(fs::metadata(f.p("new/p.zip")).unwrap().len() < 10_000);

    let back = f.run(&user(vec![extract(&f, "new/p.zip", "", "back")]));
    assert_eq!(statuses(&back), [Done]);
    let mut source = tree(Path::new(&f.p("src")));
    source.remove("other.txt");
    assert_eq!(tree(Path::new(&f.p("back"))), source);

    assert_eq!(statuses(&f.undo(&back)), [Done]);
    assert_eq!(statuses(&f.undo(&result)), [Done]);
    assert_eq!(f.tree(), before);
}

#[test]
fn packing_rules() {
    let f = Fixture::new();
    f.write("src/a/x.txt", "x");
    let check = |op: Operation| {
        let report = f.engine.validate(&user(vec![op]));
        [
            codes(&report.violations).join(","),
            codes(&report.conflicts).join(","),
        ]
        .concat()
    };
    assert_eq!(check(pack(&f, "src", &["a"], "src/a/in.zip")), "into_self");
    assert_eq!(check(pack(&f, "src", &["a"], "src/a.zip")), "");
    assert_eq!(
        check(pack(&f, "src", &["../src"], "p.zip")),
        "invalid_archive_op"
    );
    assert_eq!(
        check(pack(&f, "src", &[".."], "p.zip")),
        "invalid_archive_op"
    );
    assert_eq!(check(pack(&f, "src", &[], "p.zip")), "invalid_archive_op");
    f.write("p.zip", "here");
    assert_eq!(check(pack(&f, "src", &["a"], "p.zip")), "target_exists");
    let ai = f.ai(vec![pack(&f, "src", &["a"], "q.zip")]);
    assert_eq!(
        codes(&f.engine.validate(&ai).violations),
        ["invalid_archive_op"]
    );
    // Packing only reads, so the folder may hold the home folder or be a root.
    let home = PathBuf::from(home_dir());
    if let (Some(parent), Some(name)) = (home.parent(), home.file_name()) {
        let op = Operation {
            items: vec![name.to_str().unwrap().into()],
            ..raw(
                Pack,
                Some(parent.to_str().unwrap().into()),
                Some(f.outside("h.zip")),
            )
        };
        let report = f.engine.validate(&user(vec![op]));
        assert!(
            !codes(&report.violations).contains(&"root_target"),
            "{report:?}"
        );
    }
    let gone = f.run(&user(vec![pack(&f, "src", &["a", "gone"], "r.zip")]));
    assert_eq!(statuses(&gone), [Skipped]);
    assert!(message(&gone, 0).starts_with("source_missing"));
}

#[test]
fn links_are_not_packed() {
    let f = Fixture::new();
    f.write("src/a.txt", "a");
    fs::write(f.outside("secret.txt"), "secret").unwrap();
    if !link_dir(&f.outside(""), &f.p("src/link")) {
        return;
    }
    let result = f.run(&user(vec![pack(&f, "", &["src"], "p.zip")]));
    assert_eq!(statuses(&result), [Done]);
    assert!(message(&result, 0).starts_with("left_out: 1"), "{result:?}");
    let inside = format!("{}{}src", f.p("p.zip"), std::path::MAIN_SEPARATOR);
    assert_eq!(names(&list_dir(&inside).unwrap()), ["a.txt"]);
}

#[cfg(unix)]
#[test]
fn decomposed_names_are_packed_composed() {
    let f = Fixture::new();
    f.write("src/\u{1112}\u{1161}\u{11AB}.txt", "a");
    f.run(&user(vec![pack(&f, "", &["src"], "p.zip")]));
    let listing = list_dir(&format!("{}/src", f.p("p.zip"))).unwrap();
    assert_eq!(names(&listing), ["한.txt"]);
}

#[test]
fn a_cancelled_archive_operation_leaves_nothing_behind() {
    let f = Fixture::new();
    f.write("src/big.bin", &"0123456789".repeat(3_000_000));
    f.run(&user(vec![pack(&f, "", &["src"], "a.zip")]));
    let before = f.tree();
    for op in [
        extract(&f, "a.zip", "", "out"),
        pack(&f, "", &["src"], "b.zip"),
    ] {
        let target = op.target.clone().unwrap();
        let cancel = Cancel::default();
        let result = std::thread::scope(|s| {
            s.spawn(|| {
                while !Path::new(&target).exists() {
                    std::hint::spin_loop();
                }
                cancel.request();
            });
            f.engine
                .execute_until(&user(vec![op]), &cancel, &mut |_| {})
        });
        let result = result.unwrap();
        // It may have been faster than the request.
        if result.results[0].cancelled() {
            assert_eq!(f.tree(), before);
        } else {
            f.undo(&result);
        }
    }
}

#[test]
fn an_interrupted_archive_operation_is_done_again() {
    for packing in [false, true] {
        let f = Fixture::new();
        sample(&f);
        f.write("src/x.txt", "x");
        let op = if packing {
            pack(&f, "", &["src"], "out")
        } else {
            extract(&f, "a.zip", "", "out")
        };
        let plan = user(vec![f.op(Mkdir, "", "first"), op]);
        let f = crash(f, &plan, |p| p.done == 1);
        cut_off(&f, 1, "trashCopy");
        f.write("out", "half");
        let f = reopen(f);
        let found = f.engine.recover().unwrap();
        assert_eq!(found[0].incomplete, Some(f.p("out")));
        let rest = f.engine.resume_plan(&found[0].batch.batch_id).unwrap();
        assert_eq!(rest.operations.len(), 2);
        assert!(!rest.operations[1].items.is_empty());
        let result = f.run(&rest);
        assert_eq!(statuses(&result), [Done; 2], "{result:?}");
        assert!(packing || f.has("out/docs/deep/x.txt"));
        assert!(!packing || list_dir(&f.p("out")).unwrap().archive.is_some());
    }
}

#[test]
fn many_items_of_one_archive_are_extracted_quickly() {
    let f = Fixture::new();
    let names: Vec<String> = (0..5000).map(|i| format!("{i:05}.txt")).collect();
    let items: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x")).collect();
    fs::write(f.p("many.zip"), zip_bytes(&items)).unwrap();
    let ops = names
        .iter()
        .map(|n| extract(&f, "many.zip", n, &format!("o/{n}")));
    let started = std::time::Instant::now();
    let result = f.run(&user(ops.collect()));
    assert!(statuses(&result).iter().all(|s| *s == Done));
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[cfg(windows)]
#[test]
fn extracted_files_keep_the_note_about_the_download() {
    let f = Fixture::new();
    let zip = sample(&f);
    let note = "[ZoneTransfer]\r\nZoneId=3\r\n";
    fs::write(format!("{zip}:Zone.Identifier"), note).unwrap();
    f.run(&user(vec![extract(&f, "a.zip", "", "out")]));
    let stream = format!("{}:Zone.Identifier", f.p("out/a.txt"));
    assert_eq!(fs::read_to_string(stream).unwrap(), note);
}
