//! Owner-local worker identity, evidence and guarded turn interruption.
//! A launch ID can survive a resume. Keep the entire origin with the request
//! and compare it again at admission. A session name is only a lookup hint.
use super::{
    codex_tasks, input, labels, lifecycle, native_launch, process_index_writer,
    repositories::directory::Directory, session_graph, session_id, storage, terminating,
};
use crate::{config::Config, platform::FileIdentity};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use uuid::Uuid;

mod events;
mod interrupt;
mod turn;

pub(crate) use interrupt::interrupt_submitted;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Origin {
    pub name: String,
    pub machine_id: String,
    pub session_id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub launch_id: String,
    pub fingerprint: String,
}

impl Origin {
    /// A rename moves the route but does not transfer a pending result.
    pub(crate) fn same_worker(&self, other: &Self) -> bool {
        self.machine_id == other.machine_id
            && self.session_id == other.session_id
            && self.run_id == other.run_id
            && self.conversation_id == other.conversation_id
            && self.launch_id == other.launch_id
            && self.fingerprint == other.fingerprint
    }
}

pub(crate) fn root() -> Option<PathBuf> {
    storage::existing_absolute_root().ok()
}

/// Read a single original, owner-local delivery. The operator cannot supply
/// a verdict, a different worker, or a replacement for the admitted bytes.
pub(crate) fn delivery(
    state: &Path,
    origin: &Origin,
    request: &str,
    native_digest: &str,
) -> Option<bool> {
    let query: super::receipt_index::DeliveryQuery = serde_json::from_value(serde_json::json!({
        "schema":2, "request_id":Uuid::new_v4().to_string(), "message_request_id":request,
        "expected_machine_id":origin.machine_id, "expected_session_id":origin.session_id,
        "expected_run_id":origin.run_id, "expected_conversation_id":origin.conversation_id,
        "provider":origin.name.split_once('/')?.0, "native_digest":native_digest
    }))
    .ok()?;
    query.validate(&origin.name).ok()?;
    let evidence = super::receipt_index::delivery_receipt(state, &origin.name, &query);
    match (evidence["status"].as_str()?, evidence["proof"].as_str()?) {
        ("not_offered", "native_input_lock") => Some(false),
        ("submitted", "original_receipt") => Some(true),
        _ => None,
    }
}

fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|value| !value.is_nil() && value.to_string() == id)
}

fn native_name(name: &str) -> bool {
    name.len() <= 512
        && matches!(name.split('/').next(), Some("claude" | "codex" | "kimi"))
        && zerus_client_core::desktop::creation_launch::session_name(name)
}

fn machine() -> Option<String> {
    // Admission must never allocate a new identity for a missing catalog.
    session_graph::caller_machine(&Config::load().ok()?).ok()
}

fn origin(record: &Value, machine: &str) -> Option<Origin> {
    let conversation = record["conversation_id"].as_str()?;
    // Keep Kimi Code's full native ID in every pin and receipt. Legacy
    // kimi-cli conversations do not have this identity or ordered wire.
    let id = match record["agent"].as_str()? {
        "kimi" => conversation.strip_prefix("session_")?,
        _ => conversation,
    };
    if !uuid(id) {
        return None;
    }
    pinned(record, machine, conversation)
}

fn first_origin(record: &Value, machine: &str) -> Option<Origin> {
    if record["agent"] != "codex"
        || !input::first_message_ready(record)
        || !lifecycle::unconfirmed_fresh(record)
        || input::previous_message_pending(record)
        || !record["input_pending_request"].is_null()
        || record.get("first_input_binding").is_some()
        || !(record["turn_started"].is_null() || record["turn_started"].as_f64() == Some(0.0))
    {
        return None;
    }
    pinned(record, machine, "")
}

fn pinned(record: &Value, machine: &str, conversation: &str) -> Option<Origin> {
    let name = record["name"].as_str()?;
    let session = record["session_id"].as_str()?;
    let run = record["run_id"].as_str()?;
    let launch = record["launch_id"].as_str()?;
    if !native_name(name)
        || record["agent"] != name.split_once('/')?.0
        || ![machine, session, run, launch].into_iter().all(uuid)
        || record["version"] != 1
        || record["run_identity_version"] != 1
        || record["startup_kind"] != "new"
        || record["rename_shadow"] == true
        || record["state"] == "archived"
        || record["paused"] == true
        || !record["exited_at"].is_null()
        || !(record["archive_id"].is_null() || record["archive_id"] == "")
        || terminating::pending(record)
    {
        return None;
    }
    let pin = process_index_writer::original_pin(record)?;
    let child = native_launch::live_birth(&pin.child)?;
    native_launch::live_birth(&pin.supervisor)?;
    if child.parent != pin.supervisor.pid {
        return None;
    }
    // The original pin includes both kernel births, boot, agent, session and run.
    // A worker keeps this identity when its display name changes.
    let bytes = serde_json::to_vec(&(
        "zerus-provider-origin-v1",
        machine,
        launch,
        conversation,
        pin,
        &record["account_id"],
        &record["launch_dir"],
        storage::in_id_layout(record),
    ))
    .ok()?;
    Some(Origin {
        name: name.into(),
        machine_id: machine.into(),
        session_id: session.into(),
        run_id: run.into(),
        conversation_id: conversation.into(),
        launch_id: launch.into(),
        fingerprint: format!("{:x}", Sha256::digest(bytes)),
    })
}

fn present(path: &Path) -> Option<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

// Read one private, bounded state file. Refuse tears, substitutions and
// directory changes. No index repair or telemetry refresh.
fn snapshot(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let relative = path.parent()?.strip_prefix(storage::root()).ok()?;
    let dir = Directory::open(&root()?.join(relative)).ok()?;
    if !dir.owner_controls_entries().ok()? {
        return None;
    }
    let leaf = path.file_name()?.to_str()?;
    let file = dir.read_private(leaf).ok()?;
    let before = FileIdentity::of(&file).ok()?;
    let mut bytes = vec![];
    (&file).take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit
        || before != FileIdentity::of(&file).ok()?
        || before != FileIdentity::of(&dir.read_private(leaf).ok()?).ok()?
    {
        return None;
    }
    dir.verify().ok()?;
    Some(bytes)
}

/// Read the detached launch's original allocation. A live session may
/// already have resumed and cannot substitute for a missing receipt.
pub(crate) fn initial_launch(request: &str, name: &str) -> Option<(String, String)> {
    #[derive(Deserialize)]
    struct Started {
        launch_id: String,
        name: String,
        session_id: String,
        initial_run_id: String,
        started_at: f64,
    }
    if !uuid(request) || !native_name(name) {
        return None;
    }
    let path = super::launches::folder_in(&storage::root()).join(format!("{request}.json"));
    let start: Started = serde_json::from_slice(&snapshot(&path, 8192)?).ok()?;
    if start.launch_id != request
        || start.name != name
        || !uuid(&start.session_id)
        || !uuid(&start.initial_run_id)
        || start.session_id == start.initial_run_id
        || !start.started_at.is_finite()
        || start.started_at <= 0.0
    {
        return None;
    }
    Some((start.session_id, start.initial_run_id))
}

fn binding(path: &Path, name: &str) -> Option<Value> {
    let bytes = snapshot(path, storage::ID_RECORD_BYTES)?;
    if !super::launch_observation::unique_json(&bytes) {
        return None;
    }
    let record = storage::verify_metadata_at(path, name, &bytes).ok()?;
    session_id::verify(&record).ok()?;
    Some(record)
}

/// Operator discovery only. Require a unique route, without a fallback scan.
pub(crate) fn resolve(name: &str) -> Option<Origin> {
    if !native_name(name) {
        return None;
    }
    let state = root()?;
    let first = storage::label_record_path(name);
    let ids = if present(&state.join("sessions"))? {
        labels::listed_in(&state, name)?
    } else {
        Vec::new()
    };
    match (present(&first)?, ids.as_slice()) {
        (true, []) => origin(&binding(&first, name)?, &machine()?),
        (false, [id]) => resolve_exact(name, id),
        _ => None,
    }
}

/// Resolve one enrolled session even when another session shares its label.
pub(crate) fn resolve_exact(name: &str, session_id: &str) -> Option<Origin> {
    origin(&exact_record(name, session_id)?, &machine()?)
}

/// A provisional pin is usable for the opening send only. It never
/// identifies a result caller or an already established conversation.
pub(crate) fn resolve_first(name: &str, session_id: &str) -> Option<Origin> {
    first_origin(&exact_record(name, session_id)?, &machine()?)
}

/// Join the two pins only for the native first input of this original run.
/// A later SessionStart can keep pending fields but cannot rebind the input.
pub(crate) fn first_delivery(
    prior: &Origin,
    current: &Origin,
    request: &str,
    digest: &str,
) -> bool {
    let Some(mut record) = exact_record(&current.name, &current.session_id) else {
        return false;
    };
    let first = &record["first_input_binding"];
    if record["agent"] != "codex"
        || !uuid(request)
        || !prior.name.starts_with("codex/")
        || machine().and_then(|owner| origin(&record, &owner)).as_ref() != Some(current)
        || !pinned(&record, &current.machine_id, "").is_some_and(|p| p.same_worker(prior))
        || first["run_id"] != current.run_id
        || first["conversation_id"] != current.conversation_id
        || first["request_id"] != request
        || first["digest"] != digest
        || !first["prompt_sha256"].is_string()
        || first["prompt_sha256"] != record["input_pending_text_sha256"]
        || record["input_pending_request"] != request
        || record["input_pending_digest"] != digest
        || !record["input_pending_at"].as_f64().is_some_and(|at| {
            at > 0.0
                && record["input_seen_at"]
                    .as_f64()
                    .is_some_and(|seen| seen > at)
        })
        || !codex_tasks::bootstrap_start(&record)
    {
        return false;
    }
    // The receipt keeps the label at submission, even after a rename.
    record["name"] = Value::String(prior.name.clone());
    input::acceptance::pending_receipt_of(&record).is_some_and(|receipt| {
        receipt["status"] == "submitted"
            && receipt["first_message"] == true
            && receipt["transport"] == "terminal"
            && receipt["conversation_id"] == ""
            && receipt["digest"] == digest
            && receipt["delivery"].is_null()
            && receipt
                .get("resolved_conversation_id")
                .is_none_or(|id| id == &record["conversation_id"])
    })
}

fn exact_record(name: &str, session_id: &str) -> Option<Value> {
    if !native_name(name) || !uuid(session_id) {
        return None;
    }
    let id = storage::id_record_path(session_id)?;
    let path = if present(&id)? {
        id
    } else {
        storage::label_record_path(name)
    };
    let record = binding(&path, name)?;
    if record["session_id"] != session_id {
        return None;
    }
    Some(record)
}

pub(crate) struct VerifiedLaunch<'a> {
    origin: &'a Origin,
    record: Value,
}

impl VerifiedLaunch<'_> {
    fn journal(&self) -> &str {
        super::journal::journal_name(&self.record)
    }
}

/// Recheck the approved launch and live settings from the same private
/// record as the process proof. A change of directory reported by a hook
/// cannot silently move an approved session into another project.
pub(crate) fn verified_launch<'a>(
    wanted: &'a Origin,
    agent: &str,
    folder: &str,
    account: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    server: Option<&zerus_client_core::model_servers::DirectServer>,
) -> Option<VerifiedLaunch<'a>> {
    let record = exact_record(&wanted.name, &wanted.session_id)?;
    let matches = record["agent"] == agent
        && record["launch_dir"] == folder
        && (record["cwd"].is_null() || record["cwd"] == folder)
        && account.is_none_or(|id| super::account_binding(&record)["id"] == id)
        && server.is_none_or(|pin| {
            let binding = &record["model_server"];
            binding["server"] == pin.name
                && binding["root"] == pin.root
                && model.is_some_and(|id| binding["model"] == id)
                && ["service", "api_model", "variant"]
                    .iter()
                    .all(|k| binding.get(k).is_none())
        })
        && machine()
            .and_then(|owner| {
                if wanted.conversation_id.is_empty() {
                    first_origin(&record, &owner)
                } else {
                    origin(&record, &owner)
                }
            })
            .as_ref()
            == Some(wanted)
        && model.map_or_else(
            || effort.is_none(),
            |id| {
                // A Codex prompt can precede SessionStart. Later, a change in
                // Terminal can also precede the next hook. Require the exact
                // effective model inspect reports and reject conflicting pins.
                // Neither the launch argv nor an account default is evidence.
                let (observed, level) = super::effort::observed_settings(&record);
                (record["model"] == id
                    || (agent == "codex" && (record["model"].is_null() || record["model"] == "")))
                    && observed == id
                    && effort.is_none_or(|expected| expected == level)
            },
        );
    matches.then_some(VerifiedLaunch { origin: wanted, record })
}

/// Use this process's markers only to locate the claimed record. The strict
/// graph lookup proves that the original child is an ancestor on this machine.
/// It has no claimed, background, hosted or unmarked caller fallback.
pub(crate) fn caller() -> Option<Origin> {
    let name = std::env::var("HGS_SESSION").ok()?;
    let session = std::env::var("HGS_SESSION_ID").ok()?;
    let run = std::env::var("HGS_RUN_ID").ok()?;
    if !native_name(&name) || !uuid(&session) || !uuid(&run) {
        return None;
    }
    // The tool inherits its launch label. Only the graph can authenticate
    // that stale label and route it to this worker's current private record.
    let caller = session_graph::caller_record_for(&name, &run, Some(&session)).ok()??;
    let expected = resolve_exact(caller["name"].as_str()?, &session)?;
    if expected.run_id != run {
        return None;
    }
    (origin(&caller, &expected.machine_id)? == expected).then_some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        platform,
        state::{capture_test_spawn_pin, with_test_state_root},
    };
    use serde_json::json;
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };

    const MODE: &str = "ZERUS_ORIGIN_TEST";
    const MACHINE: &str = "00000000-0000-4000-8000-000000000001";

    fn write_private(path: &Path, record: &Value) {
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn original_launch_requires_the_private_allocation_for_this_label_and_request() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().canonicalize().unwrap();
        with_test_state_root(&state, || {
            let request = Uuid::new_v4().to_string();
            let name = "codex/example/ext-01010101-123";
            let read = || initial_launch(&request, name);
            assert!(read().is_none());
            let allocated = super::super::launch_identity::Allocation::fresh();
            super::super::launches::started_with_allocation(&request, name, &allocated).unwrap();
            assert_eq!(
                read(),
                Some((allocated.session().into(), allocated.run().into()))
            );
            let path = state.join("launches").join(format!("{request}.json"));
            let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            for (field, invalid) in [
                ("name", json!("codex/example/other")),
                ("launch_id", json!(Uuid::new_v4().to_string())),
                ("initial_run_id", Value::Null),
                ("initial_run_id", json!("bad")),
                ("session_id", json!(Uuid::nil().to_string())),
                ("started_at", json!(0)),
                ("padding", json!("x".repeat(8192))),
            ] {
                let mut bad = original.clone();
                bad[field] = invalid;
                write_private(&path, &bad);
                assert!(read().is_none(), "{field}");
            }
            write_private(&path, &original);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read().is_none());
            let other = state.join("copy");
            write_private(&other, &original);
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(other, &path).unwrap();
            assert!(read().is_none());
        });
    }

    fn probe(mode: &str) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "state::provider_origin::tests::origin_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env(MODE, mode);
        cmd
    }

    // The supervisor fixture holds its synthetic worker open while this
    // sibling verifies both sides of the first SessionStart in private state.
    fn opening_send(current: &Origin) {
        use crate::state::{
            hooks::{acknowledge_first_input, bind_first_input},
            journal::update_activity_at,
        };
        let name = &current.name;
        let id = &current.session_id;
        let original = exact_record(name, id).unwrap();
        let path = storage::label_record_path(name);
        let mut row = original.clone();
        row["base"] = json!(["codex", "--no-alt-screen"]);
        row["conversation_id"] = Value::Null;
        row["activity"] = json!("unknown");
        row["phase"] = json!("unknown");
        write_private(&path, &row);
        let first = resolve_first(name, id).unwrap();
        assert!(first.conversation_id.is_empty());
        assert_ne!(first.fingerprint, current.fingerprint);
        let worker = verified_launch(&first, "codex", "/fixture", None, None, None, None).unwrap();
        assert_eq!(
            worker.events(&root().unwrap(), None).unwrap(),
            json!({"cursor":0,"events":[],"gap":false})
        );
        assert!(worker.events(&root().unwrap(), Some(0)).is_err());
        assert!(resolve(name).is_none() && resolve_exact(name, id).is_none());
        assert!(caller().is_none());
        for (field, invalid) in [
            ("turn_started", json!(1)),
            ("input_pending_request", json!("earlier")),
            ("base", json!(["codex", "existing prompt"])),
            ("process_index_pin", Value::Null),
            ("conversation_id", json!(false)),
        ] {
            let mut bad = row.clone();
            bad[field] = invalid;
            assert!(first_origin(&bad, MACHINE).is_none(), "{field}");
        }

        let request = Uuid::new_v4().to_string();
        let digest = "a".repeat(64);
        let proof = |prior: &Origin, now: &Origin| first_delivery(prior, now, &request, &digest);
        row["input_pending_request"] = json!(request);
        row["input_pending_digest"] = json!(digest);
        row["input_pending_text_sha256"] = json!(format!("{:x}", Sha256::digest("job")));
        row["input_pending_at"] = json!(1.0);
        bind_first_input(&mut row, &current.conversation_id);
        row["conversation_id"] = json!(current.conversation_id);
        write_private(&path, &row);
        assert!(resolve_first(name, id).is_none());
        assert!(verified_launch(&first, "codex", "/fixture", None, None, None, None).is_none());
        let state = root().unwrap();
        let dir = state.join("input_receipts");
        fs::create_dir(&dir).unwrap();
        let file = dir.join(format!("{request}.json"));
        let receipt = json!({"request_id":request,"digest":digest,"name":name,"run_id":current.run_id,
            "status":"submitted","submitted_at":1.0,"submitted_text":"job","first_message":true,
            "transport":"terminal","conversation_id":""});
        write_private(&file, &receipt);
        let db = rusqlite::Connection::open(state.join("events.sqlite3")).unwrap();
        db.execute_batch(
            "CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
            CREATE INDEX events_session ON events(name,conversation,seq);",
        )
        .unwrap();
        let start = |conversation: &str| {
            db.execute(
                "INSERT INTO events(name,conversation,payload) VALUES(?,?,?)",
                rusqlite::params![
                    name,
                    conversation,
                    json!({"type":"SessionStart","run_id":current.run_id}).to_string()
                ],
            )
            .unwrap();
        };
        start(&current.conversation_id);
        assert!(!proof(&first, current));
        let prompt = json!({"hook_event_name":"UserPromptSubmit","prompt":"job",
            "session_id":current.conversation_id});
        let mut unrelated = row.clone();
        unrelated["journal_name"] = json!(name);
        unrelated["name"] = json!("codex/example/moved");
        let renamed = storage::label_record_path(unrelated["name"].as_str().unwrap());
        let mut other = prompt.clone();
        other["prompt"] = json!("unrelated");
        assert!(input::acceptance::allows_hook(&unrelated, &other));
        update_activity_at(&mut unrelated, &other, 2.0);
        acknowledge_first_input(&mut unrelated, &other, &Value::Null);
        write_private(&renamed, &unrelated);
        let moved = origin(&unrelated, MACHINE).unwrap();
        assert!(!proof(&first, &moved));
        update_activity_at(&mut unrelated, &prompt, 3.0);
        acknowledge_first_input(&mut unrelated, &prompt, &json!(2.0));
        write_private(&renamed, &unrelated);
        assert!(!proof(&first, &moved));
        fs::remove_file(renamed).unwrap();
        assert!(input::acceptance::allows_hook(&row, &prompt));
        update_activity_at(&mut row, &prompt, 2.0);
        write_private(&path, &row);
        assert!(!proof(&first, current));
        acknowledge_first_input(&mut row, &prompt, &Value::Null);
        update_activity_at(&mut row, &json!({"hook_event_name":"Stop"}), 3.0);
        write_private(&path, &row);
        assert!(proof(&first, current));
        let mut wrong = first.clone();
        wrong.fingerprint = "b".repeat(64);
        assert!(!proof(&wrong, current));
        for (field, value) in [
            ("digest", json!("c".repeat(64))),
            (
                "resolved_conversation_id",
                json!(Uuid::new_v4().to_string()),
            ),
            ("conversation_id", json!(current.conversation_id)),
            ("status", json!("in_progress")),
            ("first_message", json!(false)),
        ] {
            let mut bad = receipt.clone();
            bad[field] = value;
            write_private(&file, &bad);
            assert!(!proof(&first, current), "{field}");
        }
        write_private(&file, &receipt);
        row["journal_name"] = json!(name);
        row["name"] = json!("codex/example/moved");
        let moved = origin(&row, MACHINE).unwrap();
        let renamed = storage::label_record_path(&moved.name);
        write_private(&renamed, &row);
        assert!(proof(&first, &moved));
        let next = Uuid::new_v4().to_string();
        start(&next);
        bind_first_input(&mut row, &next);
        row["conversation_id"] = json!(next);
        write_private(&renamed, &row);
        assert!(codex_tasks::bootstrap_start(&row));
        assert!(!proof(&first, &origin(&row, MACHINE).unwrap()));
        fs::remove_file(renamed).unwrap();
        write_private(&path, &original);
    }

    #[test]
    #[ignore = "private subprocess using fixture-only state and native process ancestry"]
    fn origin_fixture() {
        let Ok(mode) = std::env::var(MODE) else {
            return;
        };
        if mode == "agent" {
            std::io::stdin().read_exact(&mut [0]).unwrap();
            let result = probe("tool").output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(String::from_utf8_lossy(&result.stdout).contains("origin verified"));
            return;
        }
        let launch_label = std::env::var("HGS_SESSION").unwrap();
        let name = std::env::var("ZERUS_ORIGIN_CURRENT").unwrap_or_else(|_| launch_label.clone());
        if name != launch_label {
            assert!(resolve(&launch_label).is_none());
        }
        let current = resolve(&name).unwrap();
        assert_eq!(current.machine_id, MACHINE);
        assert_eq!(current.fingerprint.len(), 64);
        assert_eq!(
            resolve_exact(&name, &current.session_id),
            Some(current.clone())
        );
        assert!(resolve_exact(&name, &Uuid::new_v4().to_string()).is_none());
        let agent = name.split('/').next().unwrap();
        let account = format!("native-{agent}");
        let matches = |folder: &str, account: Option<&str>, model: Option<&str>| {
            verified_launch(&current, agent, folder, account, model, None, None).is_some()
        };
        assert!(matches("/fixture", None, None));
        assert!(matches("/fixture", Some(&account), Some("example")));
        assert!(!matches("/other", None, None));
        assert!(!matches("/fixture", Some("other"), None));
        assert!(!matches("/fixture", None, Some("other")));
        let mut stale = current.clone();
        stale.conversation_id = Uuid::new_v4().to_string();
        assert!(verified_launch(&stale, agent, "/fixture", None, None, None, None).is_none());
        if mode == "sibling" && agent == "codex" {
            opening_send(&current);
        }
        assert_eq!(caller(), (mode == "tool").then_some(current));
        println!("origin verified");
    }

    #[test]
    fn only_a_tool_below_its_original_agent_can_publish() {
        for (provider, indexed, rename) in [
            ("codex", false, false),
            ("claude", true, false),
            ("codex", false, true),
            ("claude", true, true),
            ("kimi", false, false),
            ("kimi", true, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let temp = dir.path().canonicalize().unwrap();
            with_test_state_root(&temp, || {
                fs::create_dir_all(temp.join("config/swarm")).unwrap();
                write_private(
                    &temp.join("config/swarm/catalog.json"),
                    &json!({
                        "node_id":MACHINE, "catalog":{"schema":1,"swarm_id":Uuid::new_v4().to_string(),"operations":{}}
                    }),
                );
                let name = format!("{provider}/example/worker");
                let current = if rename {
                    format!("{provider}/example/renamed")
                } else {
                    name.clone()
                };
                let id = Uuid::new_v4().to_string();
                let run = Uuid::new_v4().to_string();
                let launch = || {
                    let mut cmd = probe("agent");
                    cmd.env_clear()
                        .env("HOME", &temp)
                        .env("HGS_STATE_DIR", &temp)
                        .env("HGS_CONFIG_DIR", temp.join("config"))
                        .env("HGS_SELF", "example")
                        .env("HGS_SESSION_ID", &id)
                        .env("HGS_SESSION", &name)
                        .env("HGS_RUN_ID", &run);
                    cmd
                };
                let mut agent = launch()
                    .env(MODE, "agent")
                    .env("ZERUS_ORIGIN_CURRENT", &current)
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap();
                let conversation = || {
                    let prefix = if provider == "kimi" { "session_" } else { "" };
                    format!("{prefix}{}", Uuid::new_v4())
                };
                let mut record = json!({
                    "version":1,"agent":provider,"name":name,"session_id":id,"run_id":run,
                    "launch_dir":"/fixture","cwd":"/fixture","model":"example",
                    "launch_id":Uuid::new_v4().to_string(),"conversation_id":conversation(),
                    "run_identity_version":1,"startup_kind":"new","pid":agent.id(),
                    "process_start":platform::process_start_time(agent.id()).unwrap(),
                    "supervisor":{"pid":std::process::id(),"start":"fixture"}
                });
                capture_test_spawn_pin(&mut record, agent.id());
                let path = if indexed {
                    fs::create_dir(temp.join("sessions")).unwrap();
                    labels::add(&name, &id).unwrap();
                    record["layout"] = json!("id");
                    storage::id_record_path(&id).unwrap()
                } else {
                    storage::label_record_path(&name)
                };
                write_private(&path, &record);
                let bound = origin(&record, MACHINE).unwrap();
                for (field, value) in [
                    ("agent", json!("cursor")),
                    ("startup_kind", json!("resume")),
                    ("rename_shadow", json!(true)),
                    ("terminating", json!({})),
                    ("paused", json!(true)),
                    ("launch_id", json!(Uuid::nil().to_string())),
                    ("conversation_id", Value::Null),
                    ("conversation_id", json!(format!("session_{}", Uuid::nil()))),
                    (
                        "conversation_id",
                        json!(if provider == "kimi" {
                            id.clone()
                        } else {
                            format!("session_{id}")
                        }),
                    ),
                    ("process_index_pin", Value::Null),
                    ("archive_id", json!("saved")),
                ] {
                    let mut invalid = record.clone();
                    invalid[field] = value;
                    assert!(origin(&invalid, MACHINE).is_none(), "{field}");
                }
                for field in ["launch_id", "conversation_id", "account_id"] {
                    let mut invalid = record.clone();
                    invalid[field] = if field == "conversation_id" {
                        json!(conversation())
                    } else {
                        json!(Uuid::new_v4().to_string())
                    };
                    assert_ne!(
                        bound.fingerprint,
                        origin(&invalid, MACHINE).unwrap().fingerprint
                    );
                }
                // A sibling process with all three markers can identify the
                // enrolled worker but cannot answer on its behalf.
                let sibling = launch().env(MODE, "sibling").output().unwrap();
                assert!(
                    sibling.status.success(),
                    "{}",
                    String::from_utf8_lossy(&sibling.stderr)
                );
                assert!(String::from_utf8_lossy(&sibling.stdout).contains("origin verified"));
                if rename {
                    record["launch_label"] = json!(name);
                    record["name"] = json!(current);
                    if indexed {
                        labels::add(&current, &id).unwrap();
                        write_private(&path, &record);
                        labels::remove(&name, &id).unwrap();
                    } else {
                        write_private(&storage::label_record_path(&current), &record);
                        fs::remove_file(&path).unwrap();
                        fs::create_dir(temp.join("ids")).unwrap();
                        write_private(
                            &temp.join("ids").join(format!("{id}.json")),
                            &json!({"version":1,"kind":"record","name":current}),
                        );
                    }
                    let renamed = origin(&record, MACHINE).unwrap();
                    assert_ne!(bound.name, renamed.name);
                    assert!(bound.same_worker(&renamed));
                    for field in [
                        "machine_id",
                        "session_id",
                        "run_id",
                        "conversation_id",
                        "launch_id",
                        "fingerprint",
                    ] {
                        let mut changed = serde_json::to_value(&renamed).unwrap();
                        changed[field] = json!(Uuid::new_v4().to_string());
                        assert!(
                            !bound.same_worker(&serde_json::from_value(changed).unwrap()),
                            "{field}"
                        );
                    }
                }
                agent.stdin.take().unwrap().write_all(b"x").unwrap();
                assert!(agent.wait().unwrap().success());
                assert!(origin(&record, MACHINE).is_none());
            });
        }
    }
}
