use std::fs;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cmdr_core::{Engine, Origin};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{Relay, Settings, State, serve};

struct Fixture {
    dir: TempDir,
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Fixture {
    fn new() -> Self {
        let this = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        for (path, text) in [
            ("open/a.txt", "첫 줄\n환불 규정"),
            ("open/sub/b.md", "b"),
            ("open/.env", "SECRET=1 환불"),
            ("open/.hidden/c.txt", "환불"),
            ("open/server.key", "환불"),
            ("outside/x.txt", "환불"),
        ] {
            let path = this.path(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        this.allow(|_| ());
        this
    }

    fn path(&self, path: &str) -> PathBuf {
        cmdr_core::canonicalize(self.dir.path()).unwrap().join(path)
    }

    fn relay(&self) -> Relay {
        Relay::new(&self.path("data"))
    }

    fn allow(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = Settings {
            enabled: true,
            folder: Some(self.path("open").to_string_lossy().into_owned()),
            offline: false,
        };
        change(&mut settings);
        self.relay().set_settings(&settings).unwrap();
    }

    /// Sends messages and returns the answers, by id.
    fn talk(&self, messages: &[Value]) -> Vec<Value> {
        let lines: String = messages.iter().map(|m| format!("{m}\n")).collect();
        let output = Output::default();
        let read = Box::new(|path: &Path| fs::read_to_string(path).map(Some));
        serve(
            self.path("data"),
            read,
            BufReader::new(lines.as_bytes()),
            output.clone(),
        )
        .unwrap();
        let bytes = output.0.lock().unwrap().clone();
        let mut answers: Vec<Value> = String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        answers.sort_by_key(|a| a["id"].as_i64());
        answers
    }

    fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments } });
        let result = self.talk(&[message]).remove(0)["result"].clone();
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        if result["isError"] == true {
            return Err(text);
        }
        Ok(serde_json::from_str(&text).unwrap())
    }

    fn paths(&self, tool: &str, arguments: Value) -> Vec<String> {
        let found = self.call(tool, arguments).unwrap();
        let items = found["items"].as_array().unwrap();
        items
            .iter()
            .map(|i| i["path"].as_str().unwrap().to_string())
            .collect()
    }

    /// Hands a plan over, and returns it as the app would check it.
    fn submit(&self, operations: Value) -> (cmdr_core::Plan, cmdr_core::PlanReport) {
        let relay = self.relay();
        let _here = relay.attend().unwrap();
        let app = relay.clone();
        // The app looks at it while the agent waits.
        let checked = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some((submission, None)) = app.open().pop() {
                    app.set_state(&submission.id, &State::Declined).unwrap();
                    return submission;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no plan");
        });
        // Not at the end of the input, or the server would not wait.
        self.call(
            "submit_plan",
            json!({ "summary": "정리", "operations": operations }),
        )
        .unwrap();
        let submission = checked.join().unwrap();
        let mut plan = submission
            .plan(&self.path("open").to_string_lossy())
            .unwrap();
        let engine = Engine::open(&self.path("engine")).unwrap();
        let report = engine.prepare(&mut plan);
        (plan, report)
    }
}

#[test]
fn the_handshake() {
    let f = Fixture::new();
    let hello = |id, version| json!({ "jsonrpc": "2.0", "id": id, "method": "initialize", "params": { "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "test\u{202e}\n", "version": "1" } } });
    let answers = f.talk(&[
        hello(1, "2025-06-18"),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        hello(2, "1999-01-01"),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" }),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "delete_file" } }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/list" }),
    ]);
    assert_eq!(answers.len(), 6, "{answers:?}");
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[1]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(answers[2]["result"], json!({}));
    assert_eq!(answers[3]["error"]["code"], -32601);
    assert_eq!(answers[4]["error"]["code"], -32602);
    let tools = answers[5]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    // No tool changes a file.
    assert_eq!(
        names,
        [
            "list_folder",
            "search_files",
            "read_document",
            "submit_plan",
            "plan_status"
        ]
    );
}

#[test]
fn nothing_is_offered_before_the_person_allows_it() {
    let f = Fixture::new();
    let refused = |change: fn(&mut Settings)| {
        f.allow(change);
        f.call("list_folder", json!({})).unwrap_err()
    };
    assert!(refused(|s| s.enabled = false).contains("No folder is connected"));
    assert!(refused(|s| s.folder = None).contains("No folder is connected"));
    assert!(refused(|s| s.offline = true).contains("offline"));
    assert!(refused(|s| s.folder = Some("/".into())).contains("cannot be used") || cfg!(windows));
    fs::remove_dir_all(f.path("data")).unwrap();
    assert!(f.call("read_document", json!({ "path": "a.txt" })).is_err());
}

#[test]
fn hidden_and_protected_items_are_left_out() {
    let f = Fixture::new();
    assert_eq!(f.paths("list_folder", json!({})), ["sub", "a.txt"]);
    assert_eq!(
        f.paths("list_folder", json!({ "path": "sub" })),
        ["sub/b.md"]
    );
    assert_eq!(f.call("list_folder", json!({})).unwrap()["left_out"], 3);
    assert_eq!(
        f.paths("search_files", json!({ "text": "환불" })),
        ["a.txt"]
    );
    assert_eq!(
        f.paths("search_files", json!({ "name": "*.md" })),
        ["sub/b.md"]
    );
    let found = f.call("search_files", json!({ "text": "환불" })).unwrap();
    assert_eq!(found["items"][0]["line"], 2);
    let text = f.call("read_document", json!({ "path": "a.txt" })).unwrap();
    assert_eq!(text["text"], "첫 줄\n환불 규정");
    let rest = f
        .call("read_document", json!({ "path": "a.txt", "from": 4 }))
        .unwrap();
    assert_eq!(rest["text"], "환불 규정");
    assert_eq!(rest["next"], Value::Null);
}

#[test]
fn paths_do_not_lead_out() {
    let f = Fixture::new();
    let outside = f.path("outside/x.txt").to_string_lossy().into_owned();
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut asked = vec![
        "../outside/x.txt".to_string(),
        "sub/../../outside/x.txt".into(),
        outside,
        ".env".into(),
        "sub/../.env".into(),
        ".hidden/c.txt".into(),
        "server.key".into(),
        "missing.txt".into(),
        "a.txt\0".into(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.path("outside"), f.path("open/link")).unwrap();
        std::os::unix::fs::symlink(f.path("open/.env"), f.path("open/env.txt")).unwrap();
        asked.extend(["link/x.txt".into(), "link".into(), "env.txt".into()]);
    }
    for path in asked {
        for tool in ["read_document", "list_folder"] {
            let problem = f.call(tool, json!({ "path": path })).unwrap_err();
            // The same words whether it exists or not.
            assert!(problem.starts_with("Not found"), "{path}: {problem}");
        }
    }
    let problem = f
        .call("search_files", json!({ "name": "x", "path": ".." }))
        .unwrap_err();
    assert!(problem.starts_with("Not found"));
    let all = f.paths("search_files", json!({ "name": "*" }));
    assert!(
        all.iter()
            .all(|p| !p.contains("link") && !p.contains("env"))
    );
}

#[test]
fn a_plan_goes_to_the_app() {
    let f = Fixture::new();
    let (plan, report) = f.submit(json!([
        { "action": "create_folder", "target": "문서" },
        { "action": "move", "source": "a.txt", "target": "문서/2026/a.txt", "reason": "문서\n" },
        { "action": "rename", "source": "sub/b.md", "target": "sub/c.md" },
    ]));
    assert!(report.violations.is_empty(), "{report:?}");
    assert!(report.conflicts.is_empty(), "{report:?}");
    assert_eq!(plan.origin, Origin::Mcp);
    assert_eq!(plan.command.as_deref(), Some("mcp:unknown: 정리"));
    // The folder in between is created too, and none of them twice.
    assert_eq!(report.counts.mkdir, 2);
    assert_eq!(plan.operations[2].reason.as_deref(), Some("문서"));
    // Submitting has changed nothing.
    assert!(f.path("open/a.txt").exists() && !f.path("open/문서").exists());
}

#[test]
fn plans_cannot_leave_the_folder() {
    let f = Fixture::new();
    let outside = f.path("outside/x.txt").to_string_lossy().into_owned();
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut cases = vec![
        json!({ "action": "trash", "source": "../outside/x.txt" }),
        json!({ "action": "trash", "source": outside }),
        json!({ "action": "trash", "source": "sub/../../outside/x.txt" }),
        json!({ "action": "trash", "source": "." }),
        json!({ "action": "copy", "source": "a.txt", "target": "../outside/a.txt" }),
        json!({ "action": "create_folder", "target": "../outside/new" }),
        json!({ "action": "copy", "source": ".env", "target": "env.txt" }),
        json!({ "action": "trash", "source": "server.key" }),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.path("outside"), f.path("open/link")).unwrap();
        cases.push(json!({ "action": "trash", "source": "link/x.txt" }));
        cases.push(json!({ "action": "copy", "source": "a.txt", "target": "link/deep/a.txt" }));
    }
    for case in cases {
        let (_, report) = f.submit(json!([case]));
        assert!(!report.violations.is_empty(), "{case}");
    }
}

#[test]
fn plans_that_make_no_sense_are_returned() {
    let f = Fixture::new();
    let submit = |operations: Value| {
        f.call(
            "submit_plan",
            json!({ "summary": "s", "operations": operations }),
        )
        .unwrap_err()
    };
    let good = json!([{ "action": "trash", "source": "a.txt" }]);
    assert!(submit(good.clone()).contains("not running"));
    let relay = f.relay();
    let _here = relay.attend().unwrap();
    assert!(
        relay.attend().is_none(),
        "only one window takes care of plans"
    );
    assert!(submit(json!([])).contains("needs"));
    assert!(submit(json!([{ "action": "delete", "source": "a.txt" }])).contains("Wrong arguments"));
    assert!(submit(json!([{ "action": "move", "source": "a.txt" }])).contains("target is missing"));
    assert!(
        submit(json!([{ "action": "trash", "source": "a.txt", "target": "b" }]))
            .contains("takes no target")
    );
    let many =
        vec![json!({ "action": "trash", "source": "a.txt" }); crate::relay::MOST_OPERATIONS + 1];
    assert!(submit(json!(many)).contains("At most"));
    assert!(
        f.call("plan_status", json!({ "plan_id": "../settings" }))
            .is_err()
    );
    assert!(relay.open().is_empty());

    // Nobody decides, so the next one is not accepted at some point.
    for _ in 0..crate::relay::MOST_WAITING {
        let answer = f
            .call(
                "submit_plan",
                json!({ "summary": "s", "operations": good.clone() }),
            )
            .unwrap();
        let id = answer["plan_id"].as_str().unwrap();
        let waiting = State::WaitingForApproval { conflicts: vec![] };
        relay.set_state(id, &waiting).unwrap();
        let status = f.call("plan_status", json!({ "plan_id": id })).unwrap();
        assert_eq!(status["state"], "waiting_for_approval");
    }
    assert!(submit(good).contains("Too many"));
}

#[test]
fn results_and_the_record() {
    let f = Fixture::new();
    f.call("read_document", json!({ "path": "a.txt" })).unwrap();
    f.call("read_document", json!({ "path": ".env" }))
        .unwrap_err();
    let record = f.relay().record();
    let told: Vec<_> = record
        .iter()
        .map(|a| (a.about.as_str(), a.refused))
        .collect();
    assert_eq!(told, [(".env", true), ("a.txt", false)]);
    let finished = State::Finished {
        done: 1,
        skipped: 0,
        failed: 0,
        left_out: 2,
    };
    let text = serde_json::to_value(&finished).unwrap();
    assert_eq!(text["state"], "finished");
    assert_eq!(text["leftOut"], 2);
    assert!(finished.is_final() && !State::Running.is_final());
    assert_eq!(serde_json::from_value::<State>(text).unwrap(), finished);
}
