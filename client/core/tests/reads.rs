//! `reads::read` against a fake `hgs` (tests/support/fake_hgs_reads.py),
//! never the real CLI.
#![cfg(unix)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use zerus_client_core::reads::{
    self, AttachmentRef, Read, ReadError, ANALYTICS_MARKER, ATTACHMENT_LIMIT, READ_LIMIT,
};
use zerus_client_core::ComputerId;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Fake {
    dir: PathBuf,
    hgs: PathBuf,
}

impl Fake {
    /// `replies` maps an argv joined by spaces to its reply.
    fn new(replies: Value) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "zerus-fake-hgs-reads-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let hgs = dir.join("hgs");
        // A symlink to the checked-in script, never a copy (see tests/actions.rs).
        std::os::unix::fs::symlink(manifest.join("tests/support/fake_hgs_reads.py"), &hgs).unwrap();
        let config = json!({"fixtures": manifest.join("tests/fixtures/reads"), "replies": replies});
        std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
        Self { dir, hgs }
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("log.ndjson"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/reads")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn reads_reach_the_named_computer_and_keep_every_field() {
    let fake = Fake::new(json!({
        "@studio account ls": {"file": "accounts.json"},
        "machine ls": {"file": "machines.json"},
        "swarm get": {"file": "swarm.json"},
        "--version": {"stdout": "hgs 1.56.0\n"},
    }));
    let studio = ComputerId::from("studio");
    let local = ComputerId::local();
    assert_eq!(
        reads::read(&fake.hgs, &studio, &Read::Accounts),
        Ok(fixture("accounts.json"))
    );
    assert_eq!(
        reads::read(&fake.hgs, &local, &Read::Machines),
        Ok(fixture("machines.json"))
    );
    assert_eq!(
        reads::read(&fake.hgs, &local, &Read::Swarm),
        Ok(fixture("swarm.json"))
    );
    assert_eq!(
        reads::read(&fake.hgs, &local, &Read::Version),
        Ok(json!("1.56.0"))
    );
    // A this-computer read never runs for a peer.
    assert!(matches!(
        reads::read(&fake.hgs, &studio, &Read::Machines),
        Err(ReadError::BadRequest { .. })
    ));
    let argv: Vec<Value> = fake
        .calls()
        .into_iter()
        .map(|call| call["argv"].clone())
        .collect();
    assert_eq!(
        argv,
        vec![
            json!(["@studio", "account", "ls"]),
            json!(["machine", "ls"]),
            json!(["swarm", "get"]),
            json!(["--version"])
        ]
    );
}

#[test]
fn analytics_reads_only_from_a_computer_whose_help_has_the_marker() {
    let summary = Read::Analytics {
        from: "2026-10-01".into(),
        through: "2026-10-28".into(),
    };
    let older = Fake::new(json!({"@studio --help": {"stdout": "Usage: hgs [@host] <command>\n"}}));
    assert_eq!(
        reads::read(&older.hgs, &ComputerId::from("studio"), &summary),
        Err(ReadError::Unsupported)
    );
    assert_eq!(
        older.calls().len(),
        1,
        "an older hgs never gets the unknown verb"
    );
    let current = Fake::new(json!({
        "@studio --help": {"stdout": format!("Usage: hgs [@host] <command>\n  {ANALYTICS_MARKER}\n")},
        "@studio analytics --json": {"file": "analytics.json"},
    }));
    assert_eq!(
        reads::read(&current.hgs, &ComputerId::from("studio"), &summary),
        Ok(fixture("analytics.json"))
    );
    let request: Value =
        serde_json::from_str(current.calls()[1]["stdin"].as_str().unwrap()).unwrap();
    assert_eq!(
        request,
        json!({"schema": 1, "action": "summary", "from": "2026-10-01", "through": "2026-10-28"})
    );
}

#[test]
fn failures_and_oversized_replies_become_errors() {
    let fake = Fake::new(json!({
        "recovery get": {"stderr": "recovery is unavailable\n", "exit": 1},
        "swarm get": {"stdout": "x", "repeat": READ_LIMIT + 1},
        "machine ls": {"stdout": "{\"machines\": {}}"},
    }));
    let local = ComputerId::local();
    assert_eq!(
        reads::read(&fake.hgs, &local, &Read::Recovery),
        Err(ReadError::Failed {
            code: Some(1),
            message: "recovery is unavailable".into()
        })
    );
    assert_eq!(
        reads::read(&fake.hgs, &local, &Read::Swarm),
        Err(ReadError::TooLarge { limit: READ_LIMIT })
    );
    assert!(matches!(
        reads::read(&fake.hgs, &local, &Read::Machines),
        Err(ReadError::Invalid { .. })
    ));
    assert!(matches!(
        reads::read(&fake.hgs, &local, &Read::Accounts),
        Err(ReadError::Failed { code: Some(2), .. })
    ));
}

/// Read-only against the installed `hgs` (or `ZERUS_CLIENT_HGS`):
/// `cargo test --test reads -- --ignored live_reads`. Prints outcome kinds
/// only, never values.
#[test]
#[ignore = "runs the installed hgs reads"]
fn live_reads() {
    let hgs = zerus_client_core::default_hgs();
    let local = ComputerId::local();
    let all = [
        Read::Projects,
        Read::Swarm,
        Read::Machines,
        Read::Accounts,
        Read::Recovery,
        Read::Version,
        Read::Analytics {
            from: "2026-10-01".into(),
            through: "2026-10-28".into(),
        },
    ];
    for read in all {
        let started = std::time::Instant::now();
        let outcome = match reads::read(&hgs, &local, &read) {
            Ok(Value::Array(items)) => format!("ok, {} items", items.len()),
            Ok(Value::Object(object)) => format!("ok, {} keys", object.len()),
            Ok(_) => "ok".to_owned(),
            Err(error) => format!("{}", serde_json::to_value(&error).unwrap()["error"]),
        };
        println!(
            "live_reads: {read:?} -> {outcome} in {:?}",
            started.elapsed()
        );
    }
}

fn attachment_ref() -> AttachmentRef {
    AttachmentRef {
        name: "claude/sample-project/review".into(),
        request_id: "req-1".into(),
        index: 1,
        conversation_id: "conv-1".into(),
        archive_id: None,
        agent_id: None,
    }
}

#[test]
fn an_attachment_is_read_and_cached_once_for_preview_and_open() {
    let fake = Fake::new(json!({
        "@studio attachment claude/sample-project/review --request req-1 --index 1 --conversation conv-1": {
            "stdout": r#"{"request_id":"req-1","index":1,"name":"notes: v1.txt","mime":"text/plain","bytes":5,"data_base64":"aGVsbG8="}"#
        },
    }));
    let cache = fake.dir.join("cache");
    let studio = ComputerId::from("studio");
    let cached = reads::fetch_attachment(&fake.hgs, &studio, &attachment_ref(), &cache).unwrap();
    assert_eq!(std::fs::read(&cached.local_path).unwrap(), b"hello");
    assert!(cached.local_path.starts_with(&cache));
    assert!(cached.local_path.ends_with("notes_ v1.txt"));
    assert!(cached.metadata.get("data_base64").is_none());
    assert_eq!(cached.metadata["mime"], "text/plain");
    // The same file again reuses the cached copy.
    let again = reads::fetch_attachment(&fake.hgs, &studio, &attachment_ref(), &cache).unwrap();
    assert_eq!(again.local_path, cached.local_path);
}

#[test]
fn an_oversized_attachment_reply_is_ended_with_qt_s_text() {
    let fake = Fake::new(json!({
        "attachment claude/sample-project/review --request req-1 --index 1 --conversation conv-1": {
            "stdout": "x", "repeat": ATTACHMENT_LIMIT + 1
        },
        "attachment claude/sample-project/review --request req-1 --index 1 --conversation conv-2": {
            "stderr": "no such message", "exit": 1
        },
    }));
    let local = ComputerId::local();
    let cache = fake.dir.join("cache");
    assert_eq!(
        reads::fetch_attachment(&fake.hgs, &local, &attachment_ref(), &cache),
        Err("Attachment response is too large.".into())
    );
    let mut other = attachment_ref();
    other.conversation_id = "conv-2".into();
    assert_eq!(
        reads::fetch_attachment(&fake.hgs, &local, &other, &cache),
        Err("no such message".into())
    );
}

fn activity_reads(reply: Value) -> Value {
    json!({"@studio inspect alpha --after 7 --skip-processes --archive a1": reply.clone(),
           "inspect alpha --after 7 --skip-processes --archive a1": reply})
}

#[test]
fn an_archived_activity_read_keeps_events_and_splits_the_rest() {
    let reply = json!({
        "events": [{"seq": 8, "type": "message", "future": {"x": 1}}, {"seq": 9}],
        "replace_events": true, "conversation_id": "c1", "run_id": "r1",
        "cleared_conversations": ["c0"], "cursor": 9,
        "prompt": "hi", "last_message": "done",
    });
    let fake = Fake::new(activity_reads(json!({"stdout": reply.to_string()})));
    for computer in [ComputerId::local(), ComputerId::from("studio")] {
        let got = reads::archived_activity(&fake.hgs, &computer, "alpha", "a1", 7).unwrap();
        assert_eq!(got.events, reply["events"].as_array().unwrap().clone());
        assert!(got.replace_events);
        assert_eq!(
            (
                got.conversation_id.as_str(),
                got.run_id.as_str(),
                got.cursor
            ),
            ("c1", "r1", 9)
        );
        assert_eq!(got.cleared_conversations, ["c0"]);
        assert_eq!(got.summary, json!({"prompt": "hi", "last_message": "done"}));
    }
}

#[test]
fn an_archived_activity_without_options_is_an_append_window() {
    let fake = Fake::new(activity_reads(json!({"stdout": "{}"})));
    let got = reads::archived_activity(&fake.hgs, &ComputerId::local(), "alpha", "a1", 7).unwrap();
    assert!(got.events.is_empty() && !got.replace_events);
    assert_eq!((got.cursor, got.conversation_id.as_str()), (0, ""));
}

#[test]
fn archived_activity_refusals_and_failures_use_qt_texts() {
    let fake = Fake::new(json!({
        "inspect alpha --after 7 --skip-processes --archive a1": {"stdout": "[1]"},
        "inspect alpha --after 1 --skip-processes --archive a1": {"stdout": "nope"},
        "inspect alpha --after 2 --skip-processes --archive a1": {"exit": 3, "stderr": "  boom \n"},
        "inspect alpha --after 3 --skip-processes --archive a1": {"exit": 4},
    }));
    let local = ComputerId::local();
    let message = |after| match reads::archived_activity(&fake.hgs, &local, "alpha", "a1", after) {
        Err(error) => error.to_string(),
        Ok(got) => panic!("{got:?}"),
    };
    assert_eq!(message(7), "Invalid activity response");
    assert_eq!(message(1), "Invalid activity response");
    assert_eq!(message(2), "boom");
    assert_eq!(message(3), "exit code 4");
    let before = fake.calls().len();
    for (name, id) in [("", "a1"), ("alpha", "")] {
        assert_eq!(
            reads::archived_activity(&fake.hgs, &local, name, id, 0)
                .unwrap_err()
                .to_string(),
            "Invalid archived session identity. Refresh the archive."
        );
    }
    assert_eq!(fake.calls().len(), before, "refused before any call");
}

fn search_reply() -> Value {
    json!({"query":"needle","results":[{"name":"codex/example/search","run_id":"run-one",
        "conversation_id":"conversation-one","message_id":"message-one","at":42,
        "role":"event","snippet":"needle","event":{"type":"tool","detail":"needle public event"}}]})
}

#[test]
fn content_search_publishes_verified_hits_before_supplement_and_honors_cancellation() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use zerus_client_core::content_search::read_progressive;
    let mut first = search_reply();
    first["abi"] = json!("content-search-query-v1");
    first["index_coverage"] = json!({"state":"partial"});
    first["supplement"] = json!(true);
    first["fallback"] = Value::Null;
    let mut fresh = search_reply();
    let mut latest = fresh["results"][0].clone();
    latest["message_id"] = json!("message-two");
    latest["at"] = json!(44);
    fresh["results"].as_array_mut().unwrap().push(latest);
    let fake = Fake::new(json!({
        "--help":{"stdout":"hgs [@host] search --query content-search-query-v1 content-search-scope-v1 content-search-progressive-v1 content-search-context-v1"},
        "search --indexed --query needle --limit 100 --context --index-preview":{"stdout":first.to_string()},
        "search --indexed --query needle --limit 100 --context --index-supplement":{"stdout":fresh.to_string()},
    }));
    let cancel = AtomicBool::new(false);
    let mut previews = 0;
    let reply = read_progressive(
        &fake.hgs,
        &ComputerId::local(),
        "needle",
        &cancel,
        None,
        Some(&mut |early| {
            previews += 1;
            assert_eq!(fake.calls().len(), 2);
            assert_eq!(early.results.len(), 1);
            assert_eq!(early.results[0].event["type"], "AgentMessage");
        }),
    )
    .unwrap();
    assert_eq!(previews, 1);
    assert_eq!(reply.results.len(), 2);
    assert_eq!(reply.results[0].message_id, "message-two");
    assert!(read_progressive(
        &fake.hgs,
        &ComputerId::local(),
        "needle",
        &cancel,
        None,
        Some(&mut |_| cancel.store(true, Ordering::Relaxed))
    )
    .is_err());
    assert_eq!(fake.calls().len(), 5);
}

#[test]
fn content_search_scopes_are_help_gated_and_exact_even_on_a_misbehaving_peer() {
    use std::sync::atomic::AtomicBool;
    use zerus_client_core::content_search::{index_status, read_scoped, Scope};
    let scope: Scope = serde_json::from_value(json!({"filter":"tool","target":{
        "name":"codex/example/search","run_id":"run-one","conversation_id":"conversation-one","archive_id":""
    }})).unwrap();
    let host = ComputerId::from("studio");
    let cancel = AtomicBool::new(false);
    let old = Fake::new(json!({"@studio --help":{"stdout":"hgs [@host] search --query"}}));
    assert!(read_scoped(&old.hgs, &host, "needle", &cancel, Some(&scope)).is_err());
    assert!(index_status(&old.hgs, &host, true).is_err());
    assert!(old
        .calls()
        .iter()
        .all(|call| call["argv"] == json!(["@studio", "--help"])));

    let mut reply = search_reply();
    reply["results"][0]["category"] = json!("tool");
    let mut other = reply["results"][0].clone();
    other["run_id"] = json!("other");
    reply["results"].as_array_mut().unwrap().push(other);
    let request = format!(
        "@studio search --query needle --limit 100 --scope {}",
        serde_json::to_string(&scope).unwrap()
    );
    let new = Fake::new(json!({
        "@studio --help":{"stdout":"hgs [@host] search --query content-search-scope-v1"},
        (request):{"stdout":reply.to_string()},
        "@studio search --index-status":{"stdout":json!({"abi":"content-search-index-v1","progress":{"state":"paused","error":"private path"},"catalog":{"queued_paths":3,"pending_paths":1}}).to_string()},
    }));
    let result = read_scoped(&new.hgs, &host, "needle", &cancel, Some(&scope)).unwrap();
    assert_eq!(result.results.len(), 1);
    assert_eq!(result.results[0].run_id, "run-one");
    let status = index_status(&new.hgs, &host, false).unwrap();
    assert_eq!(status.progress.state, "paused");
    assert!(!serde_json::to_string(&status)
        .unwrap()
        .contains("private path"));
}

#[test]
fn content_search_probes_before_selecting_the_additive_indexed_argv() {
    use std::sync::atomic::AtomicBool;
    use zerus_client_core::content_search;
    let reply = search_reply();
    let old = Fake::new(json!({
        "@studio --help":{"stdout":"hgs [@host] search --query"},
        "@studio search --query needle --limit 100":{"stdout":reply.to_string()},
    }));
    let result = content_search::read(
        &old.hgs,
        &ComputerId::from("studio"),
        "needle",
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.results[0].role, "event");
    assert_eq!(old.calls().len(), 2);
    assert_eq!(
        old.calls()[1]["argv"],
        json!(["@studio", "search", "--query", "needle", "--limit", "100"])
    );
    let mut indexed = reply.clone();
    indexed["abi"] = json!("content-search-query-v1");
    indexed["index_coverage"] = json!({"state":"indexing"});
    indexed["next_cursor"] = Value::Null;
    indexed["fallback"] = reply;
    let new = Fake::new(json!({
        "@studio --help":{"stdout":"hgs [@host] search --query\ncontent-search-query-v1"},
        "@studio search --indexed --query needle --limit 100":{"stdout":indexed.to_string()},
    }));
    let result = content_search::read(
        &new.hgs,
        &ComputerId::from("studio"),
        "needle",
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        result.results.len(),
        1,
        "one exact public message across both channels"
    );
    assert!(result.truncated);
    assert_eq!(
        new.calls()[1]["argv"],
        json!([
            "@studio",
            "search",
            "--indexed",
            "--query",
            "needle",
            "--limit",
            "100"
        ])
    );
}

#[test]
fn content_search_never_sends_an_unknown_verb_to_an_older_peer() {
    use std::sync::atomic::AtomicBool;
    use zerus_client_core::content_search;
    let old = Fake::new(json!({"--help":{"stdout":"older CLI without search"}}));
    assert!(matches!(
        content_search::read(
            &old.hgs,
            &ComputerId::local(),
            "needle",
            &AtomicBool::new(false)
        ),
        Err(ReadError::Unsupported)
    ));
    assert_eq!(old.calls().len(), 1);
}
