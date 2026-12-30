//! Read-only origin for a result published on its worker's own machine.
//! A launch ID can survive a resume. Keep the entire origin with the request
//! and compare it again at admission. A session name is only a lookup hint.
use super::{
    labels, native_launch, process_index_writer, repositories::directory::Directory, session_graph,
    session_id, storage, terminating,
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

fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|value| !value.is_nil() && value.to_string() == id)
}

fn native_name(name: &str) -> bool {
    name.len() <= 512
        && (name.starts_with("claude/") || name.starts_with("codex/"))
        && zerus_client_core::desktop::creation_launch::session_name(name)
}

fn machine() -> Option<String> {
    // Admission must never allocate a new identity for a missing catalog.
    session_graph::caller_machine(&Config::load().ok()?).ok()
}

fn origin(record: &Value, machine: &str) -> Option<Origin> {
    let name = record["name"].as_str()?;
    let session = record["session_id"].as_str()?;
    let run = record["run_id"].as_str()?;
    let conversation = record["conversation_id"].as_str()?;
    let launch = record["launch_id"].as_str()?;
    if !native_name(name)
        || record["agent"] != name.split_once('/')?.0
        || ![machine, session, run, conversation, launch]
            .into_iter()
            .all(uuid)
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

/// Recheck the approved launch and live settings from the same private
/// record as the process proof. A change of directory reported by a hook
/// cannot silently move an approved session into another project.
pub(crate) fn matches_launch(
    wanted: &Origin,
    agent: &str,
    folder: &str,
    account: Option<&str>,
    model: Option<&str>,
) -> bool {
    let Some(record) = exact_record(&wanted.name, &wanted.session_id) else {
        return false;
    };
    record["agent"] == agent
        && record["launch_dir"] == folder
        && (record["cwd"].is_null() || record["cwd"] == folder)
        && account.is_none_or(|id| super::account_binding(&record)["id"] == id)
        && model.is_none_or(|id| record["model"] == id)
        && machine().and_then(|owner| origin(&record, &owner)).as_ref() == Some(wanted)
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
            matches_launch(&current, agent, folder, account, model)
        };
        assert!(matches("/fixture", None, None));
        assert!(matches("/fixture", Some(&account), Some("example")));
        assert!(!matches("/other", None, None));
        assert!(!matches("/fixture", Some("other"), None));
        assert!(!matches("/fixture", None, Some("other")));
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
                let mut record = json!({
                    "version":1,"agent":provider,"name":name,"session_id":id,"run_id":run,
                    "launch_dir":"/fixture","cwd":"/fixture","model":"example",
                    "launch_id":Uuid::new_v4().to_string(),"conversation_id":Uuid::new_v4().to_string(),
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
                    ("agent", json!("kimi")),
                    ("startup_kind", json!("resume")),
                    ("rename_shadow", json!(true)),
                    ("terminating", json!({})),
                    ("paused", json!(true)),
                    ("launch_id", json!(Uuid::nil().to_string())),
                    ("conversation_id", Value::Null),
                    ("process_index_pin", Value::Null),
                    ("archive_id", json!("saved")),
                ] {
                    let mut invalid = record.clone();
                    invalid[field] = value;
                    assert!(origin(&invalid, MACHINE).is_none(), "{field}");
                }
                for field in ["launch_id", "conversation_id", "account_id"] {
                    let mut invalid = record.clone();
                    invalid[field] = json!(Uuid::new_v4().to_string());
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
