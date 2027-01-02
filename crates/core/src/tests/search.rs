use super::*;
use std::time::Instant;

fn find(f: &Fixture, query: Query) -> (Vec<Found>, Tally) {
    let (found, tally) = (Mutex::new(Vec::new()), Tally::default());
    let query = Query {
        folder: f.p(""),
        ..query
    };
    search(&query, &Cancel::default(), &tally, &|hit| {
        found.lock().unwrap().push(hit)
    })
    .unwrap();
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    (found, tally)
}

fn named(name: &str) -> Query {
    Query {
        name: name.into(),
        ..Query::default()
    }
}

fn with_text(text: &str) -> Query {
    Query {
        text: text.into(),
        ..Query::default()
    }
}

fn hits(found: &[Found]) -> Vec<&str> {
    found.iter().map(|f| f.entry.name.as_str()).collect()
}

#[test]
fn finds_names() {
    let f = Fixture::new();
    f.write("a/Report.TXT", "");
    f.write("a/b/report-2.md", "");
    f.write("a/reports/x.txt", "");
    f.write(".hidden/report.txt", "");
    let names = |query| {
        let (found, _) = find(&f, query);
        assert!(found.iter().all(|hit| hit.line.is_none()));
        hits(&found).join(" ")
    };
    assert_eq!(names(named("report")), "Report.TXT report-2.md reports");
    assert_eq!(names(named("*.txt")), "Report.TXT x.txt");
    assert_eq!(names(named("*.md; x.*")), "report-2.md x.txt");
    assert_eq!(names(named("report-?.md")), "report-2.md");
    assert_eq!(names(named("report.")), "Report.TXT");
    let case = Query {
        case: true,
        ..named("Report")
    };
    assert_eq!(names(case), "Report.TXT");
    let hidden = Query {
        hidden: true,
        ..named("report.txt")
    };
    assert_eq!(names(hidden), "report.txt Report.TXT");
    assert_eq!(find(&f, named("")).0.len(), 6);
}

/// macOS stores names letter by letter.
#[test]
fn composed_and_decomposed_letters_are_the_same() {
    let f = Fixture::new();
    let split = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}";
    f.write(&format!("{split}.txt"), "x");
    f.write("b.txt", &format!("앞 {split} 뒤"));
    assert_eq!(find(&f, named("한글")).0.len(), 1);
    assert_eq!(find(&f, named(split)).0.len(), 1);
    assert_eq!(hits(&find(&f, with_text("한글")).0), ["b.txt"]);
    assert_eq!(hits(&find(&f, with_text(split)).0), ["b.txt"]);
}

#[test]
fn finds_text_in_common_encodings() {
    let f = Fixture::new();
    let text = "첫 줄\r\n둘째 줄에 계약서가 있다\r\n계약서";
    f.write("utf8.txt", text);
    f.write("bom.txt", &format!("\u{FEFF}{text}"));
    let (cp949, _, bad) = encoding_rs::EUC_KR.encode(text);
    assert!(!bad);
    fs::write(f.p("cp949.txt"), &cp949).unwrap();
    for (name, mark, unit) in [
        (
            "le.txt",
            [0xFF, 0xFE],
            u16::to_le_bytes as fn(u16) -> [u8; 2],
        ),
        ("be.txt", [0xFE, 0xFF], u16::to_be_bytes),
    ] {
        let mut bytes = mark.to_vec();
        bytes.extend(text.encode_utf16().flat_map(unit));
        fs::write(f.p(name), bytes).unwrap();
    }
    let mut binary = text.as_bytes().to_vec();
    binary.push(0);
    fs::write(f.p("binary.bin"), binary).unwrap();
    let (found, tally) = find(&f, with_text("계약서"));
    assert_eq!(
        hits(&found),
        ["be.txt", "bom.txt", "cp949.txt", "le.txt", "utf8.txt"]
    );
    for hit in &found {
        let line = hit.line.as_ref().unwrap();
        assert_eq!(line.number, 2, "{hit:?}");
        assert_eq!(line.text, "둘째 줄에 계약서가 있다");
        assert_eq!(&line.text[line.at.clone()], "계약서");
    }
    assert_eq!(tally.files.load(std::sync::atomic::Ordering::Relaxed), 6);
    // The preview reads them the same way.
    for name in ["cp949.txt", "le.txt", "bom.txt"] {
        assert_eq!(read_text_preview(&f.p(name), 1000).unwrap().text, text);
    }
    // Cut in the middle of a letter.
    let cut = read_text_preview(&f.p("cp949.txt"), 1).unwrap();
    assert_eq!((cut.text.as_str(), cut.binary), ("", false));
    assert_eq!(
        read_text_preview(&f.p("cp949.txt"), 8).unwrap().text,
        "첫 줄\r\n"
    );
    assert_eq!(read_text_preview(&f.p("utf8.txt"), 5).unwrap().text, "첫 ");
}

#[test]
fn text_options() {
    let f = Fixture::new();
    f.write("a.txt", "Total: 120\nnext");
    f.write("b.md", "total 7");
    let names = |query| hits(&find(&f, query).0).join(" ");
    assert_eq!(names(with_text("total")), "a.txt b.md");
    assert_eq!(
        names(Query {
            case: true,
            ..with_text("total")
        }),
        "b.md"
    );
    assert_eq!(names(with_text(r"\d+$")), "");
    let regex = Query {
        regex: true,
        ..with_text(r"\d{3}$")
    };
    assert_eq!(names(regex), "a.txt");
    assert_eq!(
        names(Query {
            name: "*.md".into(),
            ..with_text("total")
        }),
        "b.md"
    );
    let bad = Query {
        folder: f.p(""),
        regex: true,
        ..with_text("(")
    };
    let run = |query: &Query| search(query, &Cancel::default(), &Tally::default(), &|_| {});
    assert!(matches!(run(&bad), Err(CoreError::BadPattern(_))));
    let gone = Query {
        folder: f.p("gone"),
        ..named("a")
    };
    assert!(matches!(run(&gone), Err(CoreError::Io { .. })));
}

/// Files are read in pieces, and the encoding may show late.
#[test]
fn finds_text_far_into_a_file() {
    let f = Fixture::new();
    let filler = "plain text without anything special\n".repeat(40_000);
    f.write("utf8.txt", &format!("{filler}여기 있는 계약서\n{filler}"));
    let late = format!("{filler}여기 있는 계약서\n{filler}");
    fs::write(f.p("cp949.txt"), &encoding_rs::EUC_KR.encode(&late).0).unwrap();
    let long = format!("{} needle {}", "x".repeat(3_000_000), "y".repeat(1000));
    f.write("one-line.txt", &long);
    let (found, _) = find(&f, with_text("계약서"));
    assert_eq!(hits(&found), ["cp949.txt", "utf8.txt"]);
    assert!(
        found
            .iter()
            .all(|h| h.line.as_ref().unwrap().number == 40_001)
    );
    let (found, _) = find(&f, with_text("needle"));
    let line = found[0].line.as_ref().unwrap();
    assert!(line.text.len() < 300 && line.text.starts_with('…') && line.text.ends_with('…'));
    assert_eq!(&line.text[line.at.clone()], "needle");
}

#[test]
fn links_are_not_followed_and_a_search_can_be_stopped() {
    let f = Fixture::new();
    for i in 0..300 {
        f.write(&format!("{}/{i}.txt", i % 20), "x");
    }
    link_dir(&f.p(""), &f.p("0/again"));
    let (found, _) = find(&f, named("*.txt"));
    assert_eq!(found.len(), 300);
    let (cancel, count) = (Cancel::default(), Mutex::new(0));
    let query = Query {
        folder: f.p(""),
        ..named("*.txt")
    };
    search(&query, &cancel, &Tally::default(), &|_| {
        *count.lock().unwrap() += 1;
        cancel.request();
    })
    .unwrap();
    assert!(*count.lock().unwrap() < 300);
}

/// Takes a while: `cargo test --release -- --ignored`.
#[test]
#[ignore = "slow"]
fn searches_100k_files_quickly() {
    let f = Fixture::new();
    for dir in 0..1000 {
        fs::create_dir(f.p(&dir.to_string())).unwrap();
        for i in 0..100 {
            let text = if (dir, i) == (700, 70) {
                "the needle"
            } else {
                "some hay\n"
            };
            fs::write(f.p(&format!("{dir}/file {i}.txt")), text).unwrap();
        }
    }
    for query in [named("file 70."), with_text("needle")] {
        let started = Instant::now();
        let (found, _) = find(&f, query);
        eprintln!("{} found in {:?}", found.len(), started.elapsed());
        assert!(!found.is_empty());
    }
}
