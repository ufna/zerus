//! Explicit local Activity reads and saved reports. The renderer selects
//! an installed grant, never a manifest, route, job ID or command line.
mod job;

use super::{Manifest, Packages, MAX_ID_BYTES, MAX_REVISION};
use job::Job;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::State;
use tokio::sync::{Mutex, MutexGuard};
use zerus_client_core::{
    actions::{Exit, Invocation},
    creation::canonical_uuid,
    default_hgs,
    desktop::creation_launch::session_name,
    run::{run_cancellable, run_limited},
};

const LIMIT: usize = 4096;
const PAGES: u64 = 8;
const GROUPS: &str = "activity.groups/1";
const BREAKDOWN: &str = "activity.breakdown/1";
const UNAVAILABLE: &str = "unavailable";
const STALE: &str = "stale";
type Read<T> = Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    name: String,
    session_id: String,
    run_id: String,
    conversation_id: String,
    revision: u64,
    id: String,
    digest: String,
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// Keep sequence numbers as i64 across both native boundaries. Only the
// compact JSON string crosses the webview boundary.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    after: i64,
    next: i64,
    through: i64,
    stamp: String,
}

impl Cursor {
    fn parse(text: &str) -> Read<Self> {
        if text.len() > 512 || !text.trim_start().starts_with('{') {
            return Err(UNAVAILABLE);
        }
        let cursor: Self = serde_json::from_str(text).map_err(|_| UNAVAILABLE)?;
        if cursor.after <= 0
            || cursor.after >= cursor.next
            || cursor.next > cursor.through
            || !digest(&cursor.stamp)
        {
            return Err(UNAVAILABLE);
        }
        Ok(cursor)
    }
}

impl Request {
    fn parse(value: Value) -> Read<Self> {
        if !value.is_object() {
            return Err(UNAVAILABLE);
        }
        let request: Self = serde_json::from_value(value).map_err(|_| UNAVAILABLE)?;
        let identity = |id: &str| {
            !id.trim().is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control)
        };
        if request.name.len() > 512
            || request.name.starts_with('@')
            || !session_name(&request.name)
            || !canonical_uuid(&request.session_id)
            || !identity(&request.run_id)
            || !identity(&request.conversation_id)
            || !(1..=MAX_REVISION).contains(&request.revision)
            || request.id.is_empty()
            || request.id.len() > MAX_ID_BYTES
            || !digest(&request.digest)
        {
            return Err(UNAVAILABLE);
        }
        Ok(request)
    }

    fn granted(&self, store: &Packages) -> Read<Manifest> {
        let snapshot = store.read().map_err(|_| UNAVAILABLE)?;
        if snapshot.revision != self.revision {
            return Err(STALE);
        }
        snapshot
            .packages
            .into_iter()
            .find(|item| {
                item.enabled
                    && item.manifest.id() == self.id
                    && item.digest == self.digest
                    && item.manifest.validate().is_ok()
                    && item
                        .manifest
                        .contributions()
                        .iter()
                        .any(|c| matches!(c.query.as_str(), GROUPS | BREAKDOWN))
            })
            .map(|item| item.manifest)
            .ok_or(STALE)
    }

    fn input(&self, manifest: &Manifest, operation: &Operation) -> Read<Vec<u8>> {
        let mut input = json!({
            "schema":2, "name":self.name, "session_id":self.session_id
        });
        match operation {
            Operation::Page(cursor) => {
                input["run_id"] = json!(self.run_id);
                input["conversation_id"] = json!(self.conversation_id);
                input["max_pages"] = json!(PAGES);
                if let Some(cursor) = cursor {
                    input["checkpoint"] = json!(cursor);
                }
            }
            Operation::Job(job) => input["view"] = job.view(self),
        }
        // Preserve the renderer-controlled envelope limit separately from
        // the pinned manifest read by the native package store.
        if serde_json::to_vec(&input).map_err(|_| UNAVAILABLE)?.len() > LIMIT {
            return Err(UNAVAILABLE);
        }
        input["package_json"] = json!(serde_json::to_string(manifest).map_err(|_| UNAVAILABLE)?);
        let bytes = serde_json::to_vec(&input).map_err(|_| UNAVAILABLE)?;
        if bytes.len() > zerus_extension_contract::ACTIVITY_REQUEST_BYTES {
            return Err(UNAVAILABLE);
        }
        Ok(bytes)
    }

    fn counters(&self, manifest: &Manifest, source: &Value, limit: u64) -> Read<Value> {
        let count = |v: &Value| v.as_u64().filter(|n| *n <= limit).ok_or(UNAVAILABLE);
        let rows = count(&source["rows"])?;
        let malformed = count(&source["malformed"])?;
        let oversized = count(&source["oversized"])?;
        let excluded = count(&source["excluded"])?;
        let valid = rows
            .checked_sub(malformed + oversized + excluded)
            .ok_or(UNAVAILABLE)?;
        let mut reply = json!({
            "schema":2, "scope":"retained_activity", "package_digest":self.digest, "rows":rows,
            "partial":malformed + oversized > 0, "malformed":malformed, "oversized":oversized,
            "excluded":excluded
        });
        for item in manifest.contributions() {
            match (item.query.as_str(), &item.rules) {
                (GROUPS, Some(rules)) => {
                    let mut groups = serde_json::Map::new();
                    let mut matched = 0;
                    for group in &rules.groups {
                        let n = count(&source["groups"][&group.id])?;
                        groups.insert(group.id.clone(), Value::from(n));
                        matched += n;
                    }
                    reply["groups"] = Value::Object(groups);
                    reply["ungrouped"] =
                        Value::from(valid.checked_sub(matched).ok_or(UNAVAILABLE)?);
                }
                (BREAKDOWN, None) => {
                    let breakdown = &source["breakdown"];
                    let prompts = count(&breakdown["prompts"])?;
                    let replies = count(&breakdown["replies"])?;
                    let tools = count(&breakdown["tools"])?;
                    let other = valid
                        .checked_sub(prompts + replies + tools)
                        .ok_or(UNAVAILABLE)?;
                    reply["breakdown"] =
                        json!({"prompts":prompts,"replies":replies,"tools":tools,"other":other});
                }
                _ => {}
            }
        }
        Ok(reply)
    }

    fn project(&self, manifest: &Manifest, previous: Option<&Cursor>, bytes: &[u8]) -> Read<Value> {
        let source: Value = serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?;
        let mut reply = self.counters(manifest, &source, PAGES * 128)?;
        let rows = source["rows"].as_u64().ok_or(UNAVAILABLE)?;
        reply["checkpoint"] = Value::Null;
        if let Some(previous) = previous {
            if rows == 0 || previous.through - previous.after < rows as i64 {
                return Err(UNAVAILABLE);
            }
        }
        if !source["checkpoint"].is_null() {
            let next = Cursor::parse(&source["checkpoint"].to_string())?;
            if rows == 0
                || next.after < rows as i64
                || previous.is_some_and(|p| {
                    p.through != next.through
                        || next.after < p.next
                        || next.after - p.after < rows as i64
                })
            {
                return Err(UNAVAILABLE);
            }
            reply["checkpoint"] = json!(next);
        }
        // This rejects unrequested counters, unknown keys, a different
        // projection, inconsistent totals and any extra diagnostic text.
        if source != reply {
            return Err(UNAVAILABLE);
        }
        if !reply["checkpoint"].is_null() {
            reply["checkpoint"] = Value::String(reply["checkpoint"].to_string());
        }
        Ok(reply)
    }
}

enum Operation {
    Page(Option<Cursor>),
    Job(Job),
}

impl Operation {
    fn page(mut value: Value) -> Read<(Request, Self)> {
        let cursor = match value
            .as_object_mut()
            .ok_or(UNAVAILABLE)?
            .remove("checkpoint")
        {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(Cursor::parse(&text)?),
            _ => return Err(UNAVAILABLE),
        };
        Ok((Request::parse(value)?, Self::Page(cursor)))
    }

    fn job(mut value: Value) -> Read<(Request, Self)> {
        let job = Job::take(&mut value)?;
        Ok((Request::parse(value)?, Self::Job(job)))
    }

    fn slot(&self) -> &'static Mutex<()> {
        // A running read must not starve a request to pause or inspect it.
        static DATA: Mutex<()> = Mutex::const_new(());
        static CONTROL: Mutex<()> = Mutex::const_new(());
        match self {
            Self::Job(job) if job.control() => &CONTROL,
            _ => &DATA,
        }
    }
}

fn execute(
    store: &Packages,
    request: Request,
    operation: Operation,
    mut invoke: impl FnMut(&Invocation, usize) -> Read<Exit>,
) -> Read<Value> {
    let manifest = request.granted(store)?;
    let input = request.input(&manifest, &operation)?;
    let marker: &[u8] = match operation {
        Operation::Page(_) => b"activity-package-v2",
        Operation::Job(_) => b"activity-package-jobs-v2",
    };
    let mut call = Invocation {
        args: vec!["--help".into()],
        stdin: None,
        timeout: Duration::from_secs(8),
        request_id: None,
    };
    let Exit::Code {
        code: 0,
        stdout: help,
        ..
    } = invoke(&call, 256 << 10)?
    else {
        return Err(UNAVAILABLE);
    };
    if !help
        .split(|c| !c.is_ascii_alphanumeric() && !matches!(*c, b'_' | b'-'))
        .any(|token| token == marker)
    {
        return Err("unsupported");
    }
    request.granted(store)?;
    call.args = vec![
        "analytics".into(),
        "--json".into(),
        "--activity-summary".into(),
    ];
    if let Operation::Job(job) = &operation {
        call.args.extend(["--job".into(), job.verb().into()]);
    }
    call.stdin = Some(input);
    let result = invoke(&call, LIMIT);
    request.granted(store)?;
    match result? {
        Exit::Code {
            code: 0, stdout, ..
        } => match operation {
            Operation::Page(cursor) => request.project(&manifest, cursor.as_ref(), &stdout),
            Operation::Job(job) => job.project(&request, &manifest, &stdout),
        },
        // A paused first page has no acknowledged prefix. Keep the last
        // reviewed position only for this explicit retry signal.
        Exit::Code {
            code: 75, stdout, ..
        } if stdout.is_empty() => Err("busy"),
        Exit::Code { code: 76, .. } if matches!(operation, Operation::Job(_)) => Err(STALE),
        _ => Err(UNAVAILABLE),
    }
}

fn reserve(slot: &Mutex<()>, blocked: bool, replay: bool) -> Read<MutexGuard<'_, ()>> {
    if blocked || replay {
        return Err(UNAVAILABLE);
    }
    slot.try_lock().map_err(|_| "busy")
}

// A batch can outlive its originating window. Only the one admitted data
// reader watches the small local checkpoint. Never poll an idle report.
fn while_granted<T>(
    store: &Packages,
    revision: u64,
    read: impl FnOnce(&AtomicBool) -> Read<T>,
) -> Read<T> {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::thread;
    if !store.watch_revision(revision) {
        return Err(STALE);
    }
    let cancel = AtomicBool::new(false);
    thread::scope(|scope| {
        let (done, wait) = channel::<()>();
        let flag = &cancel;
        let watch = thread::Builder::new()
            .name("activity-grant".into())
            .spawn_scoped(scope, move || {
                while let Err(RecvTimeoutError::Timeout) =
                    wait.recv_timeout(Duration::from_millis(100))
                {
                    if !store.watch_revision(revision) {
                        flag.store(true, Ordering::Release);
                        return;
                    }
                }
            })
            .map_err(|_| UNAVAILABLE)?;
        let result = read(&cancel);
        drop(done);
        watch.join().map_err(|_| UNAVAILABLE)?;
        if cancel.load(Ordering::Acquire) {
            return Err(STALE);
        }
        result
    })
}

async fn run(store: Packages, request: Request, operation: Operation) -> Read<Value> {
    // Refuse contention before queueing work. The worker keeps the slot
    // until the child settles, even if the initiating view disappears.
    let replay = std::env::var_os("ZERUS_CLIENT_REPLAY").is_some_and(|s| !s.is_empty());
    let permit = reserve(operation.slot(), crate::actions::blocked(), replay)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        let hgs = default_hgs();
        let revision = request.revision;
        let reads_events = !matches!(&operation, Operation::Job(job) if job.control());
        execute(&store, request, operation, |call, cap| {
            if reads_events && call.stdin.is_some() {
                while_granted(&store, revision, |cancel| {
                    run_cancellable(&hgs, call, &[], cap, cancel).map_err(|_| UNAVAILABLE)
                })
            } else {
                run_limited(&hgs, call, &[], cap).map_err(|_| UNAVAILABLE)
            }
        })
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[tauri::command(async)]
pub async fn extension_activity_page(packages: State<'_, Packages>, request: Value) -> Read<Value> {
    let (request, operation) = Operation::page(request)?;
    run(packages.inner().clone(), request, operation).await
}

#[tauri::command(async)]
pub async fn extension_activity_job(packages: State<'_, Packages>, request: Value) -> Read<Value> {
    let (request, operation) = Operation::job(request)?;
    run(packages.inner().clone(), request, operation).await
}

#[cfg(test)]
mod tests {
    mod jobs;

    use super::*;
    use crate::settings::extension_packages::{Action, Change};
    use tempfile::TempDir;
    use zerus_extension_contract::Preview;

    const GROUPED: &str = include_str!("../../../../src/extensions/examples/activity-groups.json");
    const SIMPLE: &str = include_str!("../../../../src/extensions/examples/activity.json");
    const OTHER: &str = include_str!("../../../../src/extensions/examples/inspector.json");
    const HELP: &[u8] = b"hgs analytics --json --activity-summary (activity-package-v2)";
    const SEQ: i64 = 9_007_199_254_740_993;

    fn page(
        store: &Packages,
        value: Value,
        invoke: impl FnMut(&Invocation, usize) -> Read<Exit>,
    ) -> Read<Value> {
        let (request, operation) = Operation::page(value)?;
        execute(store, request, operation, invoke)
    }

    fn child(code: i32, stdout: &[u8]) -> Exit {
        Exit::Code {
            code,
            stdout: stdout.to_vec(),
            stderr: "private diagnostic".into(),
        }
    }

    #[test]
    fn refuses_concurrent_reads_and_even_replays_with_an_explicit_cli() {
        let slot = Mutex::new(());
        assert_eq!(reserve(&slot, true, false).unwrap_err(), UNAVAILABLE);
        assert_eq!(reserve(&slot, false, true).unwrap_err(), UNAVAILABLE);
        let active = reserve(&slot, false, false).unwrap();
        assert_eq!(reserve(&slot, false, false).unwrap_err(), "busy");
        drop(active);
        assert!(reserve(&slot, false, false).is_ok());
    }

    fn control(store: &Packages, request: &Value, action: Action) {
        store
            .change(Change {
                proof: None,
                accept_next_key: None,
                revision: request["revision"].as_u64().unwrap(),
                id: request["id"].as_str().unwrap().into(),
                action,
                current: Some(request["digest"].as_str().unwrap().into()),
                digest: None,
                text: None,
            })
            .unwrap();
    }

    fn fixture(text: &str) -> (TempDir, Packages, Value) {
        let dir = TempDir::new().unwrap();
        let store = Packages::new(dir.path(), false);
        let package = Preview::parse(text).unwrap();
        store
            .change(Change {
                proof: None,
                accept_next_key: None,
                revision: 0,
                id: package.manifest.id().into(),
                action: Action::Install,
                current: None,
                digest: Some(package.digest.clone()),
                text: Some(text.into()),
            })
            .unwrap();
        let mut request = json!({
            "name":"codex/example/local", "session_id":"62824b55-1032-4840-9c4a-751fff520bac",
            "run_id":"run", "conversation_id":"active", "revision":1,
            "id":package.manifest.id(), "digest":package.digest
        });
        control(&store, &request, Action::Enable);
        request["revision"] = json!(2);
        (dir, store, request)
    }

    #[test]
    fn large_mixed_manifest_keeps_the_complete_digest_binding() {
        let widget: Value = serde_json::from_str(include_str!(
            "../../../../src/extensions/examples/message-mix-widget.json"
        ))
        .unwrap();
        let mut package: Value = serde_json::from_str(GROUPED).unwrap();
        package["requires"]["features"] = json!([
            "session.inspector/1",
            "session.widget/1",
            "activity.groups/1",
            "activity.counts/1"
        ]);
        package["permissions"] = json!(["activity.groups.render/1", "activity.counts.render/1"]);
        package["contributes"]
            .as_array_mut()
            .unwrap()
            .push(widget["contributes"][0].clone());
        let views: Vec<_> = (0..4)
            .map(|i| {
                let rows: Vec<_> = (0..4)
                    .map(|j| {
                        json!({
                            "label":format!("{j}{}", "🌙".repeat(63)), "count":["AgentMessage"]
                        })
                    })
                    .collect();
                json!({"name":format!("View {i}"), "rows":rows})
            })
            .collect();
        package["contributes"][1]["widget"]["views"] = json!(views);
        let (_dir, store, input) = fixture(&package.to_string());
        let request = Request::parse(input).unwrap();
        let manifest = request.granted(&store).unwrap();
        let bytes = request.input(&manifest, &Operation::Page(None)).unwrap();
        assert!(bytes.len() > LIMIT);
        let envelope: Value = serde_json::from_slice(&bytes).unwrap();
        let text = envelope["package_json"].as_str().unwrap();
        assert_eq!(Preview::parse(text).unwrap().digest, request.digest);
    }

    #[test]
    fn revocation_stops_the_admitted_reader_and_refuses_new_work() {
        let (_dir, store, request) = fixture(GROUPED);
        let step = while_granted(&store, 2, |cancel| {
            assert!(!cancel.load(Ordering::Acquire));
            control(&store, &request, Action::Disable);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !cancel.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(())
        });
        assert_eq!(step, Err(STALE));
        assert_eq!(
            while_granted::<()>(&store, 2, |_| panic!("no second read")),
            Err(STALE)
        );
    }

    #[test]
    fn a_saved_grant_above_the_local_minor_cannot_start_an_activity_read() {
        use crate::settings::extension_packages::{Installed, Snapshot};
        use zerus_client_core::fsx;

        let dir = TempDir::new().unwrap();
        let mut manifest: Value = serde_json::from_str(GROUPED).unwrap();
        manifest["requires"]["minimum"] = json!([{"slot":"session.inspector/1","minor":4}]);
        let mut package = Installed::from(Preview::for_catalog(&manifest.to_string()).unwrap());
        package.enabled = true;
        let request = json!({
            "name":"codex/example/local", "session_id":"62824b55-1032-4840-9c4a-751fff520bac",
            "run_id":"run", "conversation_id":"active", "revision":1,
            "id":package.manifest.id(), "digest":package.digest
        });
        let saved = Snapshot {
            revision: 1,
            packages: vec![package],
            ..Snapshot::default()
        }
        .encode()
        .unwrap();
        let path = dir.path().join("extension-packages-v1.json");
        fsx::write_private_durable(&path, &saved).unwrap();
        fsx::write_private_durable(&path.with_extension("lock"), &[]).unwrap();
        let store = Packages::new(dir.path(), false);
        assert!(store.read().unwrap().packages[0].enabled);
        assert_eq!(
            page(&store, request, |_, _| panic!("no CLI call")),
            Err(STALE)
        );
    }

    fn response(request: &Value) -> Value {
        json!({
            "schema":2, "scope":"retained_activity", "package_digest":request["digest"],
            "rows":11, "partial":true, "malformed":1, "oversized":1, "excluded":2,
            "groups":{"messages":2, "tools":1, "errors":3}, "ungrouped":1,
            "checkpoint":{"after":SEQ,"next":SEQ+3,"through":SEQ+101,"stamp":"a".repeat(64)}
        })
    }

    #[test]
    fn invokes_only_local_summary_with_installed_manifest_and_lossless_cursor() {
        let (_dir, store, mut request) = fixture(GROUPED);
        request["checkpoint"] = Value::Null;
        let mut response = response(&request);
        let checkpoint = response["checkpoint"].clone();
        let mut calls = 0;
        for resumed in [false, true] {
            let reply = page(&store, request.clone(), |call, cap| {
                calls += 1;
                assert_eq!(call.timeout, Duration::from_secs(8));
                assert!(call.request_id.is_none());
                if calls % 2 == 1 {
                    assert_eq!(call.args, ["--help"]);
                    assert!(call.stdin.is_none());
                    assert_eq!(cap, 256 << 10);
                    return Ok(child(0, HELP));
                }
                assert_eq!(call.args, ["analytics", "--json", "--activity-summary"]);
                assert_eq!(cap, LIMIT);
                let bytes = call.stdin.as_ref().unwrap();
                assert!(bytes.len() <= LIMIT);
                let input: Value = serde_json::from_slice(bytes).unwrap();
                let mut expected = json!({
                    "schema":2, "name":request["name"], "session_id":request["session_id"],
                    "run_id":"run", "conversation_id":"active", "max_pages":8,
                    "package_json":serde_json::to_string(&Preview::parse(GROUPED).unwrap().manifest).unwrap()
                });
                if resumed { expected["checkpoint"] = checkpoint.clone(); }
                assert_eq!(input, expected);
                Ok(child(0, response.to_string().as_bytes()))
            }).unwrap();
            if resumed {
                assert_eq!(reply, response);
            } else {
                assert_eq!(reply["checkpoint"], checkpoint.to_string());
                request["checkpoint"] = reply["checkpoint"].clone();
                response["checkpoint"] = Value::Null;
            }
        }
        assert_eq!(calls, 4);
        assert_eq!(store.read().unwrap().revision, 2);
    }

    #[test]
    fn refuses_untrusted_inputs_and_wrong_or_revoked_grants_before_the_probe() {
        let (_dir, store, request) = fixture(GROUPED);
        let refuse = |input| page(&store, input, |_, _| panic!("unexpected local command"));
        for (key, bad) in [
            ("host", json!("outside")),
            ("package_json", json!(GROUPED)),
            ("max_pages", json!(32)),
            ("name", json!("@outside/codex/tag")),
            ("session_id", json!("invalid")),
            ("run_id", json!("")),
            ("conversation_id", json!("a\nb")),
            ("checkpoint", json!("{\"private\":1}")),
            ("checkpoint", json!({})),
            ("revision", json!(MAX_REVISION + 1)),
            ("digest", json!("A".repeat(64))),
        ] {
            let mut input = request.clone();
            input[key] = bad;
            assert_eq!(refuse(input), Err(UNAVAILABLE), "{key}");
        }
        let mut oversized = request.clone();
        oversized["conversation_id"] = json!("\\".repeat(1024));
        oversized["run_id"] = json!("\\".repeat(1024));
        assert_eq!(refuse(oversized), Err(UNAVAILABLE));
        for (key, bad) in [
            ("revision", json!(1)),
            ("id", json!("studio.other")),
            ("digest", json!("a".repeat(64))),
        ] {
            let mut input = request.clone();
            input[key] = bad;
            assert_eq!(refuse(input), Err(STALE));
        }
        control(&store, &request, Action::Disable);
        let mut disabled = request;
        disabled["revision"] = json!(3);
        assert_eq!(refuse(disabled), Err(STALE));
        let (_dir, store, request) = fixture(OTHER);
        assert_eq!(
            page(&store, request, |_, _| panic!("no Activity query")),
            Err(STALE)
        );
    }

    #[test]
    fn older_cli_and_revocations_during_probe_or_read_cannot_release_results() {
        for revoke in [0, 1, 2] {
            let (_dir, store, request) = fixture(GROUPED);
            let mut calls = 0;
            let result = page(&store, request.clone(), |_, _| {
                calls += 1;
                if revoke == 0 {
                    return Ok(child(0, b"activity-package-v20"));
                }
                if calls == revoke {
                    control(&store, &request, Action::Disable);
                }
                if calls == 1 {
                    Ok(child(0, HELP))
                } else {
                    Ok(child(0, response(&request).to_string().as_bytes()))
                }
            });
            assert_eq!(result, Err(if revoke == 0 { "unsupported" } else { STALE }));
            assert_eq!(calls, revoke.max(1));
        }
    }

    #[test]
    fn only_a_paused_report_with_empty_stdout_and_a_current_grant_can_retry() {
        let (_dir, store, request) = fixture(GROUPED);
        let read = |result: Exit| {
            page(&store, request.clone(), |call, _| {
                if call.stdin.is_none() {
                    Ok(child(0, HELP))
                } else {
                    Ok(result.clone())
                }
            })
        };
        assert_eq!(read(child(75, b"")), Err("busy"));
        assert_eq!(read(child(75, b"private")), Err(UNAVAILABLE));
        assert_eq!(read(child(1, b"")), Err(UNAVAILABLE));
        assert_eq!(read(Exit::TimedOut), Err(UNAVAILABLE));
        assert_eq!(
            page(&store, request.clone(), |_, _| Ok(child(75, b""))),
            Err(UNAVAILABLE)
        );
        let revoked = page(&store, request.clone(), |call, _| {
            if call.stdin.is_none() {
                return Ok(child(0, HELP));
            }
            control(&store, &request, Action::Disable);
            Ok(child(75, b""))
        });
        assert_eq!(revoked, Err(STALE));
    }

    #[test]
    fn only_exact_contribution_counters_and_consistent_totals_cross_the_boundary() {
        let (_dir, store, input) = fixture(GROUPED);
        let request = Request::parse(input.clone()).unwrap();
        let manifest = request.granted(&store).unwrap();
        let valid = response(&input);
        let check = |value: &Value| request.project(&manifest, None, value.to_string().as_bytes());
        for (path, bad) in [
            ("/schema", json!(1)),
            ("/scope", json!("private")),
            ("/package_digest", json!("b".repeat(64))),
            ("/rows", json!(1025)),
            ("/excluded", json!(13)),
            ("/partial", json!(false)),
            ("/checkpoint/stamp", json!("private")),
            ("/checkpoint/next", json!(1)),
            ("/groups/messages", json!("private")),
            ("/groups/errors", json!(8)),
            ("/groups", json!({"tools":1,"private":2,"errors":3})),
            ("/ungrouped", json!(0)),
        ] {
            let mut invalid = valid.clone();
            *invalid.pointer_mut(path).unwrap() = bad;
            assert_eq!(check(&invalid), Err(UNAVAILABLE), "{path}");
        }
        for key in ["breakdown", "content", "counts"] {
            let mut invalid = valid.clone();
            invalid[key] = json!({"private":1});
            assert_eq!(check(&invalid), Err(UNAVAILABLE));
        }
        let prior = Cursor::parse(&valid["checkpoint"].to_string()).unwrap();
        assert_eq!(
            request.project(&manifest, Some(&prior), valid.to_string().as_bytes()),
            Err(UNAVAILABLE)
        );

        let (_dir, store, input) = fixture(SIMPLE);
        let mut simple = response(&input);
        simple.as_object_mut().unwrap().remove("groups");
        simple.as_object_mut().unwrap().remove("ungrouped");
        simple["breakdown"] = json!({"prompts":2,"replies":1,"tools":3,"other":1});
        simple["checkpoint"] = Value::Null;
        let request = Request::parse(input).unwrap();
        let manifest = request.granted(&store).unwrap();
        assert_eq!(
            request.project(&manifest, None, simple.to_string().as_bytes()),
            Ok(simple)
        );
    }
}
