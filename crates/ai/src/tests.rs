//! Against a small HTTP server on this computer.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use cmdr_core::{Cancel, Engine, Entry, OpKind, list_dir};
use serde_json::{Value, json};

use crate::tidy::Job;
use crate::*;

/// Serves the given answers, one per connection, and passes on what it was asked.
fn serve(answers: Vec<String>) -> (String, Receiver<String>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for answer in answers {
            let (mut stream, _) = server.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head += &line;
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            tx.send(head + "\n" + &String::from_utf8(body).unwrap())
                .unwrap();
            stream.write_all(answer.as_bytes()).ok();
        }
    });
    (address, rx)
}

fn answer(status: &str, extra: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{extra}connection: close\r\n\r\n{body}")
}

fn service(provider: Provider, address: &str) -> Service {
    Service {
        provider,
        address: Address::parse(address).unwrap(),
        model: "some-model".into(),
    }
}

fn request() -> Request {
    Request {
        system: "s".into(),
        content: "c".into(),
        schema: Some(("x", json!({ "type": "object" }))),
        max_tokens: 100,
    }
}

fn send(provider: Provider, answers: Vec<String>) -> (Result<Reply, Error>, Vec<String>) {
    let (address, asked) = serve(answers);
    let key = Secret::new("sk-test-123");
    let sent = Client { offline: true }.send(
        &service(provider, &address),
        key.as_ref(),
        &request(),
        &Cancel::default(),
        &mut |_| {},
    );
    (sent, asked.try_iter().collect())
}

const ANTHROPIC: &str = r#"event: message_start
data: {"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":5}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

event: ping
data: {"type":"ping"}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"{\"a\":"}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"\"가\"}"}}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"STOP"},"usage":{"output_tokens":7}}

event: message_stop
data: {"type":"message_stop"}

"#;

#[test]
fn anthropic_stream() {
    let body = ANTHROPIC.replace("STOP", "end_turn");
    let (reply, asked) = send(Provider::Anthropic, vec![answer("200 OK", "", &body)]);
    let reply = reply.unwrap();
    assert_eq!(
        reply,
        Reply {
            text: r#"{"a":"가"}"#.into(),
            usage: Usage {
                input: 15,
                output: 7
            }
        }
    );
    let (head, body) = asked[0]
        .split_once("\n\n")
        .or(asked[0].split_once("\r\n\n"))
        .unwrap();
    assert!(head.starts_with("POST /v1/messages "));
    assert!(head.contains("x-api-key: sk-test-123"));
    assert!(head.contains("anthropic-version: "));
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(body["messages"][0]["content"], "c");
}

#[test]
fn openai_stream() {
    let body = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n\
        data: {\"choices\":[{\"delta\":{\"content\":\"{}\"},\"finish_reason\":null}]}\n\n\
        data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
        data: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n\
        data: [DONE]\n\n";
    let (reply, asked) = send(Provider::Compatible, vec![answer("200 OK", "", body)]);
    assert_eq!(
        reply.unwrap(),
        Reply {
            text: "{}".into(),
            usage: Usage {
                input: 3,
                output: 2
            }
        }
    );
    assert!(asked[0].starts_with("POST /chat/completions "));
    assert!(asked[0].contains("authorization: Bearer sk-test-123"));
    assert!(asked[0].contains("\"strict\":true"));
}

#[test]
fn incomplete_answers_are_errors() {
    for (stop, error) in [
        ("max_tokens", Error::Cut),
        ("refusal", Error::Declined),
        (
            "schema_enforcement_failed",
            Error::BadReply("schema_enforcement_failed".into()),
        ),
    ] {
        let body = ANTHROPIC.replace("STOP", stop);
        assert_eq!(
            send(Provider::Anthropic, vec![answer("200 OK", "", &body)]).0,
            Err(error)
        );
    }
    let half = &ANTHROPIC[..ANTHROPIC.find("event: message_delta").unwrap()];
    assert!(matches!(
        send(Provider::Anthropic, vec![answer("200 OK", "", half)]).0,
        Err(Error::Network(_))
    ));
    let late = "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"x\"}}\n\n";
    assert_eq!(
        send(Provider::Anthropic, vec![answer("200 OK", "", late)]).0,
        Err(Error::Unavailable(529))
    );
}

#[test]
fn http_errors() {
    let (sent, asked) = send(
        Provider::Anthropic,
        vec![answer("401 Unauthorized", "", "{}")],
    );
    assert_eq!((sent, asked.len()), (Err(Error::Key), 1));
    let echo = r#"{"error":{"message":"bad\nkey sk-test-123"}}"#;
    let (sent, _) = send(Provider::OpenAi, vec![answer("400 Bad Request", "", echo)]);
    assert_eq!(sent, Err(Error::Rejected(400, "bad key ***".into())));
    let quota = r#"{"error":{"message":"no credit","code":"insufficient_quota"}}"#;
    let (sent, asked) = send(Provider::OpenAi, vec![answer("429 Too Many", "", quota)]);
    assert_eq!(
        (sent, asked.len()),
        (Err(Error::Billing("no credit".into())), 1)
    );
    let (sent, _) = send(
        Provider::Compatible,
        vec![answer("404 Not Found", "", r#"{"error":"no model"}"#)],
    );
    assert_eq!(sent, Err(Error::NotFound("no model".into())));
}

#[test]
fn asks_again_when_the_server_is_busy() {
    let ok = ANTHROPIC.replace("STOP", "end_turn");
    let busy = answer("529 Overloaded", "retry-after: 0\r\n", "{}");
    let (sent, asked) = send(
        Provider::Anthropic,
        vec![busy.clone(), answer("200 OK", "", &ok)],
    );
    assert!(sent.is_ok());
    assert_eq!(asked.len(), 2);
    let (sent, asked) = send(Provider::Anthropic, vec![busy.clone(), busy.clone(), busy]);
    assert_eq!((sent, asked.len()), (Err(Error::Unavailable(529)), 3));
    let long = answer("429 Too Many", "retry-after: 3600\r\n", "{}");
    let (sent, asked) = send(Provider::Anthropic, vec![long]);
    assert_eq!((sent, asked.len()), (Err(Error::RateLimited), 1));
}

#[test]
fn a_redirect_is_not_followed() {
    let (other, asked) = serve(vec![answer("200 OK", "", "")]);
    let away = answer(
        "307 Temporary Redirect",
        &format!("location: {other}/v1/messages\r\n"),
        "",
    );
    assert!(matches!(
        send(Provider::Anthropic, vec![away]).0,
        Err(Error::Rejected(307, _))
    ));
    assert!(asked.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn cancelling_ends_it() {
    let (address, _asked) = serve(vec![answer("529 Overloaded", "retry-after: 15\r\n", "{}")]);
    let cancel = Cancel::default();
    let later = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        later.request();
    });
    let start = std::time::Instant::now();
    let service = service(Provider::Compatible, &address);
    let sent = Client::default().send(&service, None, &request(), &cancel, &mut |_| {});
    assert_eq!(sent, Err(Error::Cancelled));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn lists_models() {
    let (address, asked) = serve(vec![answer(
        "200 OK",
        "",
        r#"{"data":[{"id":"b"},{"id":"a"}]}"#,
    )]);
    let models = Client::default().models(&service(Provider::Compatible, &address), None);
    assert_eq!(models.unwrap(), ["b", "a"]);
    assert!(asked.recv().unwrap().starts_with("GET /models "));
}

#[test]
fn rules_for_addresses() {
    let at = |text: &str| Address::parse(text);
    for bad in [
        "",
        "localhost",
        "ftp://x",
        "https://good.example@evil.example",
        "https://x/?q=1",
    ] {
        assert_eq!(at(bad), Err(Error::Address), "{bad}");
    }
    assert_eq!(at("http://api.example.com/v1"), Err(Error::NotEncrypted));
    // Looks local, is not.
    assert_eq!(at("http://127.0.0.1.example.com"), Err(Error::NotEncrypted));
    assert_eq!(at("http://localhost.example.com"), Err(Error::NotEncrypted));
    let local = at("http://LOCALHOST:11434/v1/").unwrap();
    assert_eq!(
        (local.origin(), local.reach),
        ("http://localhost:11434", Reach::ThisComputer)
    );
    assert_eq!(local.join("/models"), "http://localhost:11434/v1/models");
    assert_eq!(at("http://[::1]:1234").unwrap().reach, Reach::ThisComputer);
    assert_eq!(
        at("https://x.example:443").unwrap().origin(),
        "https://x.example"
    );
    let lan = at("http://192.168.0.5:11434/v1").unwrap();
    assert_eq!(lan.reach, Reach::LocalNetwork);
    assert_eq!(lan.check(false, true), Err(Error::KeyInTheClear));
    assert_eq!(lan.check(false, false), Ok(()));
    assert_eq!(lan.check(true, false), Err(Error::Offline));
    let cloud = service(Provider::Anthropic, "https://api.example.com");
    let sent = |offline| {
        let cancel = Cancel::default();
        Client { offline }.send(&cloud, None, &request(), &cancel, &mut |_| {})
    };
    assert_eq!(sent(true), Err(Error::Offline));
    assert_eq!(sent(false), Err(Error::NoKey));
}

#[test]
fn secrets_do_not_show() {
    let key = Secret::new("  sk-1\n").unwrap();
    assert_eq!(format!("{key:?}"), "Secret(..)");
    assert!(
        Secret::new("").is_none() && Secret::new("a b").is_none() && Secret::new("키").is_none()
    );
}

#[test]
fn log_keeps_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let entry = |n| log::Entry {
        time_ms: n,
        host: "h".into(),
        model: "m".into(),
        items: 1,
        bytes: 2,
        input: 3,
        output: 4,
        error: None,
    };
    for n in 0..1001 {
        log::append(dir.path(), &entry(n)).unwrap();
    }
    let all = log::read(dir.path());
    assert_eq!(
        (all.len(), all[0].time_ms, all[499].time_ms),
        (500, 1000, 501)
    );
}

// ---- tidying ----

/// Next to the test binary: on macOS the temp folder of the system is below /var, which the policy
/// refuses.
fn folder(names: &[&str]) -> (tempfile::TempDir, Vec<Entry>) {
    let exe = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    for name in names {
        match name.strip_suffix('/') {
            Some(name) => std::fs::create_dir(dir.path().join(name)).unwrap(),
            None => std::fs::write(dir.path().join(name), name).unwrap(),
        }
    }
    let entries = list_dir(dir.path().to_str().unwrap()).unwrap().entries;
    (dir, entries)
}

fn step(item: usize, action: &str, place: &str, to: &str, name: Option<&str>) -> Value {
    json!({ "item": item, "action": action, "place": place, "to": to, "name": name, "reason": "r" })
}

#[test]
fn sends_names_only_and_leaves_out_secrets() {
    let (dir, entries) = folder(&["보고서.pdf", ".env", "server.pem", ".hidden"]);
    let job = Job::new("정리", dir.path().to_str().unwrap(), None, entries);
    assert_eq!((job.len(), job.left_out), (1, 3));
    let content: Value = serde_json::from_str(&job.content()).unwrap();
    assert_eq!(content["items"][0]["name"], "보고서.pdf");
    assert_eq!(content["request"], "정리");
    let parent = dir.path().parent().unwrap().to_str().unwrap();
    assert!(!job.content().contains(&format!("{parent}/")));
}

#[test]
fn answers_become_plans() {
    let (dir, mut entries) = folder(&["a.txt", "b.txt", "c.txt", "d.txt", "문서/"]);
    let (other, _) = folder(&[]);
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let root = dir.path().to_str().unwrap();
    let job = Job::new("정리", root, other.path().to_str(), entries);
    let answer = json!({ "summary": "옮깁니다.", "operations": [
        step(1, "move", "here", "문서/2026", None),
        step(2, "copy", "other", "x", Some("새.txt")),
        step(3, "move", "here", "", Some("c2.txt")),
        step(4, "trash", "here", "", None),
        // Not usable: used twice, unknown, out of the folder, a path as a name, nothing to do.
        step(1, "move", "here", "문서", None),
        step(99, "move", "here", "문서", None),
        step(5, "move", "here", "../..", None),
        step(5, "rename", "here", "", Some("../x")),
        step(5, "rename", "here", "", None),
    ] });
    let fenced = format!("<think>{{</think>```json\n{answer}\n```");
    let tidied = job.plan(&fenced).unwrap();
    assert_eq!(tidied.dropped, 5);
    let kinds: Vec<_> = tidied.plan.operations.iter().map(|o| o.kind).collect();
    use OpKind::*;
    assert_eq!(kinds, [Mkdir, Move, Mkdir, Copy, Rename, Trash]);
    let data = tempfile::tempdir().unwrap();
    let report = Engine::open(data.path()).unwrap().validate(&tidied.plan);
    assert!(
        report.violations.is_empty() && report.conflicts.is_empty(),
        "{report:?}"
    );
    assert!(job.plan("sorry").is_err());
}

#[test]
fn the_engine_still_refuses_protected_targets() {
    let (dir, entries) = folder(&["a.txt"]);
    let job = Job::new("정리", dir.path().to_str().unwrap(), None, entries);
    let answer = json!({ "summary": "", "operations": [step(1, "move", "here", ".ssh", None)] });
    let plan = job.plan(&answer.to_string()).unwrap().plan;
    let data = tempfile::tempdir().unwrap();
    assert!(
        !Engine::open(data.path())
            .unwrap()
            .validate(&plan)
            .violations
            .is_empty()
    );
}

// ---- conditions ----

fn conditions(change: impl Fn(&mut Value)) -> Result<select::Conditions, Error> {
    let mut answer = json!({ "names": [], "exclude": [], "kind": "any", "min_bytes": null,
        "max_bytes": null, "from": null, "to": null, "unsupported": null });
    change(&mut answer);
    select::conditions(&answer.to_string())
}

#[test]
fn a_selection_request_says_nothing_about_files() {
    let request = select::request(" 이번 달 \"PDF\" ");
    let content: Value = serde_json::from_str(&request.content).unwrap();
    assert_eq!(content["request"], "이번 달 \"PDF\"");
    assert_eq!(content.as_object().unwrap().len(), 2);
    let (_, schema) = request.schema.unwrap();
    let properties = schema["properties"].as_object().unwrap();
    assert_eq!(
        properties.len(),
        schema["required"].as_array().unwrap().len()
    );
}

#[test]
fn answers_become_conditions() {
    let all = conditions(|a| {
        a["names"] = json!([" *.pdf ", "", "a;b,c*"]);
        a["kind"] = json!("file");
        a["min_bytes"] = json!(10485760);
        a["from"] = json!("2026-12-01");
        a["unsupported"] = json!(" 내용은 볼 수 없습니다. ");
    })
    .unwrap();
    assert_eq!(all.names, ["*.pdf", "a?b?c*"]);
    assert_eq!(all.from, Some(jiff::civil::date(2026, 12, 1)));
    assert_eq!(all.unsupported.as_deref(), Some("내용은 볼 수 없습니다."));
    assert!(!all.is_empty());
    let none = conditions(|a| {
        a["names"] = json!(["*.txt", "*"]);
        a["min_bytes"] = json!(0);
        a["to"] = json!("");
        a["unsupported"] = json!("x");
    });
    assert!(none.unwrap().is_empty());
    for (key, bad) in [
        ("from", json!("soon")),
        ("kind", json!("x")),
        ("max_bytes", json!(-1)),
    ] {
        assert!(
            matches!(
                conditions(|a| a[key] = bad.clone()),
                Err(Error::BadReply(_))
            ),
            "{key}"
        );
    }
}

// ---- rename rules ----

#[test]
fn a_rename_request_has_a_few_names() {
    let (_dir, entries) = folder(&["a b.txt", ".env", "server.pem", ".hidden"]);
    assert_eq!(rename::examples(&entries), ["a b.txt"]);
    let many: Vec<_> = (0..90)
        .map(|i| Entry {
            name: i.to_string(),
            ..entries[0].clone()
        })
        .collect();
    let many: Vec<_> = many
        .into_iter()
        .map(|e| Entry {
            path: "/x/y".into(),
            hidden: false,
            ..e
        })
        .collect();
    let some = rename::examples(&many);
    assert_eq!(
        (some.len(), some[0].as_str(), some[19].as_str()),
        (20, "0", "85")
    );
    assert!(rename::examples(&[]).is_empty());
    let content: Value = serde_json::from_str(&rename::request("x", &some).content).unwrap();
    assert_eq!(content["examples"][1], "4");
}

#[test]
fn answers_become_rename_rules() {
    let good = json!({ "name_mask": "[Y]-[N]", "ext_mask": "[E]", "search": " ", "replace": "_",
        "regex": false, "case_sensitive": false, "include_ext": false, "letter_case": "ext_lower",
        "start": 1, "step": 1, "digits": 99, "summary": "날짜를 붙입니다.", "problem": "" });
    let rule = rename::rule(&good.to_string()).unwrap();
    assert_eq!((rule.digits, rule.problem.as_deref()), (20, None));
    assert_eq!(rule.letter_case, rename::LetterCase::ExtLower);
    for (key, bad) in [
        ("search", json!("a\nb")),
        ("replace", json!("x".repeat(501))),
        ("regex", json!("no")),
    ] {
        let mut answer = good.clone();
        answer[key] = bad;
        assert!(rename::rule(&answer.to_string()).is_err(), "{key}");
    }
}
