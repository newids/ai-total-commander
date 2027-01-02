//! The whole way, with a server that makes vectors from the words it finds.
use std::cell::Cell;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cmdr_ai::embed::{self, Purpose};
use cmdr_ai::{Address, Client, Provider, Service};
use cmdr_core::Cancel;

use crate::{Error, Index, Left, Sent, Server, covers, document};

/// Answers with one number per topic. Returns the service and the bodies it got. `limit` is how many
/// requests it answers before it refuses.
fn server(limit: usize) -> (Service, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim().to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                if let Some(n) = line.strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let mut seen = seen.lock().unwrap();
            let (status, reply) = if seen.len() < limit {
                ("200 OK", answer(&body))
            } else {
                ("401 No", "{}".into())
            };
            seen.push(body);
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    let address = Address::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
    (
        Service {
            provider: Provider::Compatible,
            address,
            model: "m".into(),
        },
        bodies,
    )
}

const TOPICS: [&[&str]; 3] = [&["환불", "돌려"], &["휴가", "연차"], &["고양이"]];

fn answer(body: &str) -> String {
    let inputs = body.split_once(r#""input":["#).unwrap().1;
    let inputs = inputs
        .split_once(r#"],"#)
        .map_or(inputs, |(a, _)| a)
        .trim_end_matches("]}");
    let vectors: Vec<_> = inputs
        .split(r#"",""#)
        .enumerate()
        .map(|(i, text)| {
            let topic = |words: &[&str]| {
                if words.iter().any(|w| text.contains(w)) {
                    1.0
                } else {
                    0.1
                }
            };
            format!(
                r#"{{"index":{i},"embedding":[{},{},{}]}}"#,
                topic(TOPICS[0]),
                topic(TOPICS[1]),
                topic(TOPICS[2])
            )
        })
        .collect();
    format!(
        r#"{{"data":[{}],"usage":{{"prompt_tokens":5}}}}"#,
        vectors.join(",")
    )
}

fn read(path: &Path) -> std::io::Result<Option<String>> {
    document(path)
}

fn scan(index: &mut Index, folder: &str) -> crate::Scanned {
    index
        .scan(folder, &read, &Cancel::default(), &|_| {})
        .unwrap()
}

fn send(index: &mut Index, folder: &str, service: &Service) -> Result<Sent, Error> {
    let mut sent = Sent::default();
    index.send(
        folder,
        Server {
            client: Client::default(),
            service,
            key: None,
        },
        &Cancel::default(),
        &mut sent,
        &|_| {},
    )?;
    Ok(sent)
}

#[test]
fn documents_are_found_by_meaning() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = docs.path().to_str().unwrap();
    fs::create_dir(docs.path().join("인사")).unwrap();
    fs::write(
        docs.path().join("계약서.txt"),
        "받은 날부터 14일 안에 대금을 돌려받을 수 있다.",
    )
    .unwrap();
    fs::write(docs.path().join("인사/규정.md"), "연차는 15일이다.").unwrap();
    fs::write(docs.path().join("main.rs"), "고양이").unwrap();
    fs::write(docs.path().join(".숨김.txt"), "고양이").unwrap();
    fs::write(docs.path().join("깨짐.docx"), "고양이").unwrap();
    let mut index = Index::open(data.path()).unwrap();
    assert!(index.add(folder).unwrap());
    let scanned = scan(&mut index, folder);
    assert_eq!(
        (scanned.documents, scanned.left),
        (
            2,
            Left {
                unreadable: 1,
                ..Default::default()
            }
        )
    );
    let (service, bodies) = server(usize::MAX);
    let model = embed::space(&service);
    let waiting = index.waiting(folder, &model).unwrap();
    assert_eq!((waiting.documents, waiting.passages), (2, 2));
    assert!(bodies.lock().unwrap().is_empty(), "scanning sends nothing");

    let sent = send(&mut index, folder, &service).unwrap();
    assert_eq!((sent.documents, sent.tokens), (2, 5));
    let body = bodies.lock().unwrap().concat();
    assert!(body.contains("계약서.txt") && body.contains("14일"));
    assert!(!body.contains("고양이") && !body.contains(folder), "{body}");
    assert_eq!(index.waiting(folder, &model).unwrap(), Default::default());

    let (question, _) = Client::default()
        .embed(
            &service,
            None,
            &["환불 조건".into()],
            Purpose::Question,
            &Cancel::default(),
        )
        .unwrap();
    let hits = index.search(&model, &question[0], 10).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits[0].path.ends_with("계약서.txt") && hits[0].score > hits[1].score);
    assert!(hits[0].text.contains("돌려받을"));
    assert_eq!(index.search(&model, &question[0], 1).unwrap().len(), 1);
    assert!(index.search("other", &question[0], 10).unwrap().is_empty());
}

#[test]
fn only_changes_are_sent_again() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = docs.path().to_str().unwrap();
    let long = "연차 규정. ".repeat(200);
    fs::write(docs.path().join("a.txt"), &long).unwrap();
    fs::write(docs.path().join("b.txt"), "고양이").unwrap();
    let mut index = Index::open(data.path()).unwrap();
    index.add(folder).unwrap();
    scan(&mut index, folder);
    let (service, _) = server(usize::MAX);
    let model = embed::space(&service);
    send(&mut index, folder, &service).unwrap();
    scan(&mut index, folder);
    assert_eq!(index.waiting(folder, &model).unwrap().passages, 0);
    // The passages before the change stay as they are.
    fs::write(docs.path().join("a.txt"), format!("{long}\n환불도 된다.")).unwrap();
    fs::remove_file(docs.path().join("b.txt")).unwrap();
    assert_eq!(scan(&mut index, folder).documents, 1);
    let waiting = index.waiting(folder, &model).unwrap();
    assert_eq!((waiting.documents, waiting.passages), (1, 1));
    assert_eq!(
        index.folders(&model).unwrap()[0].documents,
        1,
        "b.txt is gone"
    );
    // Another model needs everything.
    assert!(index.waiting(folder, "other").unwrap().passages > 1);
}

#[test]
fn an_interrupted_transfer_goes_on() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = docs.path().to_str().unwrap();
    for i in 0..40 {
        fs::write(docs.path().join(format!("{i}.txt")), format!("연차 {i}")).unwrap();
    }
    let mut index = Index::open(data.path()).unwrap();
    index.add(folder).unwrap();
    scan(&mut index, folder);
    let (service, _) = server(1);
    assert!(matches!(
        send(&mut index, folder, &service),
        Err(Error::Ai(cmdr_ai::Error::Key))
    ));
    assert_eq!(
        index
            .waiting(folder, &embed::space(&service))
            .unwrap()
            .passages,
        8
    );
}

#[test]
fn a_document_that_is_in_use_is_tried_again() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = docs.path().to_str().unwrap();
    fs::write(docs.path().join("a.txt"), "글").unwrap();
    let mut index = Index::open(data.path()).unwrap();
    index.add(folder).unwrap();
    let cancel = Cancel::default();
    let locked = |_: &Path| Err(std::io::ErrorKind::PermissionDenied.into());
    let scanned = index.scan(folder, &locked, &cancel, &|_| {}).unwrap();
    assert_eq!((scanned.documents, scanned.left.unreadable), (0, 1));
    // Stopped while it is read: nothing is known about it.
    let stopped = Cancel::default();
    let stop = |_: &Path| {
        stopped.request();
        Ok(None)
    };
    assert!(matches!(
        index.scan(folder, &stop, &stopped, &|_| {}),
        Err(Error::Cancelled)
    ));
    assert_eq!(scan(&mut index, folder).documents, 1);
    // Without text it is not read again until it changes.
    fs::write(docs.path().join("a.txt"), "고친 글").unwrap();
    let times = Cell::new(0);
    let empty = |_: &Path| {
        times.set(times.get() + 1);
        Ok(None)
    };
    for _ in 0..2 {
        let scanned = index.scan(folder, &empty, &cancel, &|_| {}).unwrap();
        assert_eq!((scanned.documents, scanned.left.unreadable), (0, 1));
    }
    assert_eq!(times.get(), 1);
}

#[test]
fn folders_do_not_overlap() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let outer = docs.path().to_str().unwrap().to_string();
    let inner = docs.path().join("안").to_str().unwrap().to_string();
    fs::create_dir(&inner).unwrap();
    fs::write(docs.path().join("안/a.txt"), "비밀 문장").unwrap();
    let mut index = Index::open(data.path()).unwrap();
    assert!(index.add(&inner).unwrap());
    scan(&mut index, &inner);
    assert!(index.add(&outer).unwrap());
    let folders = index.folders("").unwrap();
    assert_eq!(
        (
            folders.len(),
            folders[0].path.as_str(),
            folders[0].documents
        ),
        (1, outer.as_str(), 1)
    );
    assert!(!index.add(&inner).unwrap());
    index.remove(&outer).unwrap();
    assert!(index.folders("").unwrap().is_empty());
    drop(index);
    for file in fs::read_dir(data.path()).unwrap() {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        let secret = "비밀 문장".as_bytes();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret),
            "deleted text is really gone"
        );
    }
    assert!(covers(&outer, &inner) && !covers(&inner, &outer));
    assert!(!covers(&outer, &format!("{outer}2")));
}

#[test]
fn stopping() {
    let (data, docs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = docs.path().to_str().unwrap();
    fs::write(docs.path().join("a.txt"), "글").unwrap();
    let mut index = Index::open(data.path()).unwrap();
    index.add(folder).unwrap();
    let cancel = Cancel::default();
    cancel.request();
    assert!(matches!(
        index.scan(folder, &read, &cancel, &|_| {}),
        Err(Error::Cancelled)
    ));
    assert_eq!(index.folders("").unwrap()[0].scanned_ms, None);
    let gone = docs.path().join("없음");
    index.add(gone.to_str().unwrap()).ok();
    assert!(matches!(
        index.scan(gone.to_str().unwrap(), &read, &Cancel::default(), &|_| {}),
        Err(Error::Folder(_))
    ));
}
