use super::*;
use std::time::{Duration, SystemTime};

/// Sets the time of a file to so many seconds after a fixed one.
fn at(f: &Fixture, rel: &str, seconds: u64) {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + seconds);
    let file = fs::File::options().write(true).open(f.p(rel)).unwrap();
    file.set_modified(time).unwrap();
}

fn both(f: &Fixture) -> Comparison {
    Comparison {
        left: f.p("l"),
        right: f.p("r"),
        subfolders: true,
        contents: false,
    }
}

fn pairs(what: &Comparison) -> Vec<Pair> {
    let found = compare(what, &Cancel::default(), &Compared::default());
    let mut found = found.unwrap().unwrap();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn states(what: &Comparison) -> Vec<(String, Likeness)> {
    let pairs = pairs(what).into_iter();
    pairs
        .map(|p| (p.path.replace('\\', "/"), p.state))
        .collect()
}

fn state(what: &Comparison, path: &str) -> Likeness {
    let all = states(what);
    all.iter().find(|(p, _)| p == path).expect(path).1
}

#[test]
fn compares_by_size_and_time() {
    let f = Fixture::new();
    for (name, left, right) in [
        ("same", ("a", 0), ("b", 1)),
        ("left", ("a", 9), ("a", 0)),
        ("sub/right", ("a", 0), ("abc", 9)),
        ("size", ("a", 0), ("abc", 0)),
    ] {
        for (side, (text, time)) in [("l", left), ("r", right)] {
            f.write(&format!("{side}/{name}"), text);
            at(&f, &format!("{side}/{name}"), time);
        }
    }
    f.write("l/new/deep/x", "");
    f.write("r/only", "");
    f.write("l/clash", "");
    f.write("r/clash/x", "");
    let what = both(&f);
    let expected = [
        ("clash", Likeness::Clash),
        ("left", Likeness::LeftNewer),
        ("new", Likeness::OnlyLeft),
        ("only", Likeness::OnlyRight),
        ("same", Likeness::Same),
        ("size", Likeness::Different),
        ("sub/right", Likeness::RightNewer),
    ]
    .map(|(path, state)| (path.to_string(), state));
    assert_eq!(states(&what), expected);

    let only = pairs(&what).into_iter().find(|p| p.path == "only").unwrap();
    assert_eq!((only.left, only.right), (f.p("l/only"), f.p("r/only")));
    assert_eq!(only.on_left, None);
    assert_eq!(only.on_right.unwrap().kind, ItemKind::File);

    let flat = Comparison {
        subfolders: false,
        ..what.clone()
    };
    let names: Vec<_> = states(&flat).into_iter().map(|(path, _)| path).collect();
    assert_eq!(names, ["clash", "left", "only", "same", "size"]);

    // Read, the ones that looked the same are not, and the time alone is no difference.
    let contents = Comparison {
        contents: true,
        ..what
    };
    assert_eq!(state(&contents, "same"), Likeness::Different);
    assert_eq!(state(&contents, "left"), Likeness::Same);
}

#[test]
fn compares_long_contents_to_the_end() {
    let f = Fixture::new();
    let long = "x".repeat(3 * 1024 * 1024);
    f.write("l/a", &format!("{long}1"));
    f.write("r/a", &format!("{long}2"));
    f.write("l/b", &long);
    f.write("r/b", &long);
    let what = Comparison {
        contents: true,
        ..both(&f)
    };
    at(&f, "l/a", 0);
    at(&f, "r/a", 0);
    assert_eq!(state(&what, "a"), Likeness::Different);
    assert_eq!(state(&what, "b"), Likeness::Same);

    let cancel = Cancel::default();
    cancel.request();
    assert_eq!(compare(&what, &cancel, &Compared::default()).unwrap(), None);
}

#[test]
fn refuses_folders_that_overlap() {
    let f = Fixture::new();
    f.write("l/sub/x", "");
    f.write("file", "");
    let error = |left: &str, right: &str| {
        let what = Comparison {
            left: f.p(left),
            right: f.p(right),
            ..Comparison::default()
        };
        compare(&what, &Cancel::default(), &Compared::default()).unwrap_err()
    };
    for (left, right) in [("l", "l"), ("l", "l/sub"), ("l/sub", "l")] {
        assert!(matches!(error(left, right), CoreError::SameFolder(_)));
    }
    assert!(matches!(error("l", "gone"), CoreError::Io { .. }));
    assert!(matches!(error("l", "file"), CoreError::Io { .. }));
    if !link_dir(&f.p("l"), &f.p("again")) {
        return;
    }
    assert!(matches!(error("l", "again"), CoreError::SameFolder(_)));
}

#[test]
fn links_are_not_followed() {
    let f = Fixture::new();
    f.write("l/real/x", "");
    f.write("r/real/x", "");
    let to = f.dir.path().join("outside").to_str().unwrap().to_string();
    let links = ["l/link", "r/link", "l/other"];
    if !links.iter().all(|link| link_dir(&to, &f.p(link))) {
        return;
    }
    fs::create_dir(f.p("r/other")).unwrap();
    assert_eq!(state(&both(&f), "link"), Likeness::Same);
    assert_eq!(state(&both(&f), "other"), Likeness::Clash);
}

#[test]
#[cfg(target_os = "linux")]
fn names_written_in_two_ways_are_one_item() {
    let f = Fixture::new();
    f.write("l/\u{ac00}", "");
    f.write("r/\u{1100}\u{1161}", "");
    f.write("l/Case", "");
    f.write("r/case", "");
    let found = pairs(&both(&f));
    assert_eq!(found.len(), 3);
    let one = found.iter().find(|p| p.path == "\u{ac00}").unwrap();
    assert_eq!(one.right, f.p("r/\u{1100}\u{1161}"));
    assert!(one.on_left.is_some() && one.on_right.is_some());
}

#[test]
#[ignore = "slow: creates 200,000 files"]
fn compares_100k_files_quickly() {
    let f = Fixture::new();
    for side in ["l", "r"] {
        for dir in 0..100 {
            fs::create_dir_all(f.p(&format!("{side}/{dir}"))).unwrap();
            for file in 0..1000 {
                fs::write(f.p(&format!("{side}/{dir}/{file}.txt")), "x").unwrap();
            }
        }
    }
    let start = std::time::Instant::now();
    assert_eq!(pairs(&both(&f)).len(), 100_000);
    eprintln!("compared in {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// Like making one folder like the other: the old file goes to the trash, the new one takes its place.
fn replace(f: &Fixture) -> Plan {
    let mut ops = vec![f.op(Trash, "r/a", ""), f.op(Copy, "l/a", "r/a")];
    for (i, op) in ops.iter_mut().enumerate() {
        op.id = i.to_string();
    }
    user(ops)
}

#[test]
fn replacing_is_undone_as_a_whole() {
    let f = Fixture::new();
    f.write("l/a", "new");
    f.write("r/a", "old");
    let before = f.tree();
    let batch = f.run(&replace(&f));
    assert_eq!(statuses(&batch), [Done, Done]);
    assert_eq!(f.read("r/a"), "new");
    // The copy goes to the trash too, under the name of the old file.
    assert_eq!(statuses(&f.undo(&batch)), [Done, Done]);
    assert_eq!(f.tree(), before);
}

#[test]
fn what_is_not_replaced_comes_back() {
    // The source changes after the plan was shown.
    let f = Fixture::new();
    f.write("l/a", "new");
    f.write("r/a", "old");
    let mut plan = replace(&f);
    f.engine.prepare(&mut plan);
    f.write("l/a", "changed meanwhile");
    let batch = f.run(&plan);
    assert_eq!(statuses(&batch), [Skipped, Skipped]);
    assert!(message(&batch, 0).starts_with("not_replaced"));
    assert!(message(&batch, 1).starts_with("changed"));
    assert_eq!(f.read("r/a"), "old");
    assert!(!batch.undoable);

    // Known before anything runs.
    fs::remove_file(f.p("l/a")).unwrap();
    let plan = replace(&f);
    let report = f.engine.validate(&plan);
    assert_eq!(codes(&report.conflicts).len(), 2);
    assert!(codes(&report.conflicts).contains(&"not_replaced"));
    assert_eq!(statuses(&f.run(&plan)), [Skipped, Skipped]);
    assert_eq!(f.read("r/a"), "old");
}

#[test]
fn without_restoring_the_new_file_stays_too() {
    let f = Fixture::with(false, false);
    f.write("l/a", "new");
    f.write("r/a", "old");
    let batch = f.run(&replace(&f));
    assert_eq!(statuses(&batch), [Done, Done]);
    assert!(!batch.undoable, "undoing only the copy would leave nothing");
}
