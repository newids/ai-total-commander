use super::*;
use std::time::{Duration, Instant};

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A failed assertion must not leave the batch waiting for ever.
struct Release<'a>(&'a Cancel);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.request();
    }
}

#[test]
fn a_pause_holds_the_batch_until_it_goes_on() {
    let f = Fixture::new();
    f.write("a.txt", "one");
    f.write("b.txt", "three");
    let plan = user(vec![
        f.op(Copy, "a.txt", "to/a.txt"),
        f.op(Copy, "b.txt", "to/b.txt"),
    ]);
    let cancel = Cancel::default();
    std::thread::scope(|s| {
        let _release = Release(&cancel);
        let job = s.spawn(|| {
            f.engine.execute_until(&plan, &cancel, &mut |p| {
                if p.done == 1 {
                    cancel.pause(true);
                }
            })
        });
        wait_for("the pause", || cancel.paused());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!job.is_finished());
        assert!(Path::new(&f.p("to/a.txt")).exists() && !Path::new(&f.p("to/b.txt")).exists());
        cancel.pause(false);
        let result = job.join().unwrap().unwrap();
        assert!(result.results.iter().all(|r| r.status == OpStatus::Done));
    });
    assert_eq!(cancel.bytes(), 8);
}

#[test]
fn a_paused_batch_can_be_stopped() {
    let f = Fixture::new();
    f.write("a.txt", "one");
    let plan = user(vec![f.op(Copy, "a.txt", "b.txt")]);
    let cancel = Cancel::default();
    cancel.pause(true);
    std::thread::scope(|s| {
        let _release = Release(&cancel);
        let job = s.spawn(|| f.engine.execute_until(&plan, &cancel, &mut |_| {}));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!job.is_finished());
        cancel.request();
        let result = job.join().unwrap().unwrap();
        assert!(OpResult::cancelled(&result.results[0]));
    });
    assert!(!Path::new(&f.p("b.txt")).exists());
}

#[test]
fn the_workload_is_what_gets_counted() {
    let f = Fixture::new();
    f.write("dir/a.txt", "12345");
    f.write("dir/sub/b.txt", "1234567");
    f.write("c.txt", "123");
    let run = |ops: Vec<Operation>| {
        let plan = user(ops);
        let (total, cancel) = (workload(&plan, &Cancel::default()), Cancel::default());
        let result = f.engine.execute_until(&plan, &cancel, &mut |_| {}).unwrap();
        assert!(result.results.iter().all(|r| r.status == OpStatus::Done));
        (is_heavy(&plan), total, cancel.bytes())
    };
    let copy = vec![f.op(Copy, "dir", "copy"), f.op(Copy, "c.txt", "d.txt")];
    assert_eq!(run(copy), (true, Some(15), 15));
    let pack = Operation {
        items: vec!["dir".into(), "c.txt".into()],
        ..raw(Pack, Some(f.p("")), Some(f.p("a.zip")))
    };
    assert_eq!(run(vec![pack]), (true, Some(15), 15));
    let extract = |inner: &str, to: &str| Operation {
        items: vec![inner.into()],
        ..f.op(Extract, "a.zip", to)
    };
    assert_eq!(run(vec![extract("", "all")]), (true, Some(15), 15));
    let parts = vec![extract("dir/sub", "sub"), extract("c.txt", "e.txt")];
    assert_eq!(run(parts), (true, Some(10), 10));
    // On one volume only the folder entry changes.
    let moved = vec![f.op(Move, "c.txt", "moved.txt")];
    assert_eq!(run(moved), (false, Some(0), 0));
}

#[test]
fn reads_any_part_of_a_file() {
    let f = Fixture::new();
    f.write("a.bin", "0123456789");
    let bytes = FileBytes::open(&f.p("a.bin")).unwrap();
    assert_eq!((bytes.size(), bytes.readable()), (10, 10));
    assert_eq!(bytes.read(3, 4).unwrap(), b"3456");
    assert_eq!(bytes.read(8, 100).unwrap(), b"89");
    assert_eq!(bytes.read(50, 4).unwrap(), b"");
    let pack = Operation {
        items: vec!["a.bin".into()],
        ..raw(Pack, Some(f.p("")), Some(f.p("a.zip")))
    };
    f.engine.execute(&user(vec![pack]), &mut |_| {}).unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    let inside = FileBytes::open(&format!("{}{sep}a.bin", f.p("a.zip"))).unwrap();
    assert_eq!((inside.size(), inside.readable()), (10, 10));
    assert_eq!(inside.read(3, 4).unwrap(), b"3456");
    assert_eq!(inside.read(8, 100).unwrap(), b"89");
    assert_eq!(inside.read(50, 4).unwrap(), b"");
    assert!(FileBytes::open(&f.p("")).is_err());
}

/// Elsewhere such a file would really take up the space.
#[cfg(target_os = "linux")]
#[test]
fn reads_far_into_a_large_file() {
    use std::os::unix::fs::FileExt;
    let f = Fixture::new();
    let file = fs::File::create(f.p("big")).unwrap();
    file.write_all_at(b"end", 50 << 30).unwrap();
    let bytes = FileBytes::open(&f.p("big")).unwrap();
    assert_eq!(bytes.size(), (50 << 30) + 3);
    assert_eq!(bytes.read((50 << 30) - 1, 9).unwrap(), b"\0end");
}

fn all_parts(bytes: &FileBytes, max: usize) -> (Vec<TextPart>, Vec<TextPart>) {
    let (mut down, mut at) = (Vec::new(), 0);
    while at < bytes.size() {
        let part = bytes.text_from(at, max).unwrap();
        assert!(part.start == at && part.end > at && part.end - at <= max as u64);
        at = part.end;
        down.push(part);
    }
    let (mut up, mut at) = (Vec::new(), bytes.size());
    while at > 0 {
        let part = bytes.text_before(at, max).unwrap();
        assert!(part.end == at && part.start < at);
        at = part.start;
        up.insert(0, part);
    }
    (down, up)
}

#[test]
fn text_is_read_in_parts_without_breaking_characters() {
    let f = Fixture::new();
    let lines: String = (0..60)
        .map(|i| format!("{i} 줄 가나다\u{1F600}a\n"))
        .collect();
    let long: String = "a가나b다\u{1F600}".repeat(40);
    let utf16 = |text: &str, big: bool| {
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        let bytes = units.flat_map(|u| {
            if big {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        });
        bytes.collect::<Vec<u8>>()
    };
    for text in [&lines, &long] {
        let korean = text.replace('\u{1F600}', "힣");
        let euc = encoding_rs::EUC_KR.encode(&korean).0.into_owned();
        let files = [
            (text.clone(), text.clone().into_bytes()),
            (text.clone(), utf16(text, false)),
            (text.clone(), utf16(text, true)),
            (korean, euc),
        ];
        for (expected, content) in files {
            fs::write(f.p("t.txt"), &content).unwrap();
            let bytes = FileBytes::open(&f.p("t.txt")).unwrap();
            assert!(bytes.is_text());
            for max in [64, 77, 100, 100_000] {
                let (down, up) = all_parts(&bytes, max);
                for parts in [down, up] {
                    let whole: String = parts.iter().map(|p| p.text.as_str()).collect();
                    assert_eq!(whole, expected, "{max}");
                    if expected.contains('\n') {
                        assert!(parts.iter().all(|p| p.text.ends_with('\n')));
                    }
                }
            }
        }
    }
}

#[test]
fn a_jump_lands_at_the_start_of_the_line() {
    let f = Fixture::new();
    f.write("t.txt", "one\ntwo 둘\nthree\n");
    let bytes = FileBytes::open(&f.p("t.txt")).unwrap();
    let at = |offset| bytes.text_at(offset, 1000).unwrap();
    assert_eq!((at(0).start, at(2).start, at(4).start), (0, 0, 4));
    assert_eq!((at(9).start, at(12).start, at(15).start), (4, 12, 12));
    assert_eq!(at(9).text, "two 둘\nthree\n");
    assert_eq!((at(999).start, at(999).text.as_str()), (18, ""));
    // A line longer than what is looked at.
    f.write("long.txt", &"가".repeat(500));
    let bytes = FileBytes::open(&f.p("long.txt")).unwrap();
    let part = bytes.text_at(1000, 90).unwrap();
    assert!(part.start.is_multiple_of(3) && part.start.abs_diff(1000) < 5);
    assert_eq!(part.text, "가".repeat(30));
    f.write("x.bin", "a\0b");
    let bytes = FileBytes::open(&f.p("x.bin")).unwrap();
    assert!(!bytes.is_text() && bytes.text_at(0, 100).unwrap().text.is_empty());
}
