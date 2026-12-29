//! A resident's read-only, local status projection and confirmed effects.
//! The background reader never selects a CLI session. Only a separate, one-shot
//! CLI writer holding a native Admission can pin a route and enter input.

mod interrupt;
mod reply;
mod start;
mod worktree;
pub(crate) use interrupt::{interrupt, interrupt_turn, interrupted, valid_turn};
pub(crate) use reply::{reply_launch, reply_origin};
pub(crate) use start::Start;

use super::{
    input, native_launch, process_index_writer,
    processes::WorkSample,
    repositories::directory::Directory,
    session_id,
    session_ops::{Input, Run},
    storage, telemetry, terminating,
};
use crate::extension_tools::resident::Admission;
use crate::platform::{self, FileIdentity, ProcessRow};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Target {
    pub name: String,
    pub session_id: String,
    pub run_id: String,
    pub conversation_id: String,
}

pub(crate) fn matches_root(state: &Path) -> bool {
    state.is_absolute() && state == storage::root()
}

impl Target {
    fn valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= 256
            && !self.name.chars().any(char::is_control)
            && [&self.session_id, &self.run_id, &self.conversation_id]
                .iter()
                .all(|id| Uuid::parse_str(id).is_ok_and(|u| !u.is_nil() && u.to_string() == **id))
    }

    fn run(&self) -> Run<'_> {
        Run {
            name: &self.name,
            run_id: &self.run_id,
            conversation_id: &self.conversation_id,
        }
    }

    fn exact(&self, record: &Value) -> bool {
        self.run().matches(record) && record["session_id"] == self.session_id
    }

    // Only absence of the ID slot permits checking the label holder. Never
    // search the catalog, repair an index, or honor ambient CLI selection.
    fn binding(&self) -> Option<Value> {
        let path = storage::id_record_path(&self.session_id)?;
        let path = match fs::symlink_metadata(&path) {
            Ok(_) => path,
            Err(e) if e.kind() == ErrorKind::NotFound => storage::label_record_path(&self.name),
            Err(_) => return None,
        };
        let data = private_bytes(&path, 1 << 20)?;
        let record = storage::verify_metadata_at(&path, &self.name, &data).ok()?;
        self.exact(&record).then_some(record)
    }

    // The writer selected an exact route before taking the state lock.
    // A vanished ID must not redirect it to a legacy copy, or vice versa.
    fn same_slot(&self, original: &Value) -> Option<Value> {
        self.binding()
            .filter(|current| storage::in_id_layout(current) == storage::in_id_layout(original))
    }

    fn request(&self, token: Uuid, text: &str) -> Option<Vec<u8>> {
        self.delivery_request(token, text, None)
    }

    fn delivery_request(
        &self,
        token: Uuid,
        text: &str,
        delivery_sha256: Option<&str>,
    ) -> Option<Vec<u8>> {
        // Only a native admission for the entire snapshot message can
        // exceed the ordinary 512-byte prompt limit.
        if let Some(expected) = delivery_sha256 {
            if text.len() > zerus_client_core::send::snapshot::MAX_MESSAGE_BYTES
                || format!("{:x}", Sha256::digest(text)) != expected
            {
                return None;
            }
        } else if text.len() > 512 {
            return None;
        }
        if !self.valid()
            || token.is_nil()
            || text.is_empty()
            || text.trim() != text
            || text.chars().any(char::is_control)
            || zerus_client_core::send::is_terminal_command(text)
        {
            return None;
        }
        serde_json::to_vec(&json!({
            "request_id":token.to_string(), "text":text, "only_when_idle":true,
            "expected_run_id":self.run_id, "expected_conversation_id":self.conversation_id
        }))
        .ok()
    }
}

fn private_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let dir = Directory::open(path.parent()?).ok()?;
    if !dir.owner_controls_entries().ok()? {
        return None;
    }
    let leaf = path.file_name()?.to_str()?;
    let file = dir.read_private(leaf).ok()?;
    let version = FileIdentity::of(&file).ok()?;
    let mut bytes = vec![];
    (&file).take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit
        || version != FileIdentity::of(&file).ok()?
        || version != FileIdentity::of(&dir.read_private(leaf).ok()?).ok()?
    {
        return None;
    }
    dir.verify().ok()?;
    Some(bytes)
}

// Linux reports children per thread. Limit the whole traversal, including
// helpers. Missing threads, inaccessible children and truncation prevent idle.
// No system process table, terminal, session inventory or transcript read.
type Scope = BTreeMap<u32, (ProcessRow, String)>;
fn descendants(root: u32, until: Instant) -> Option<Scope> {
    let mut scope = BTreeMap::new();
    let mut pending = vec![(root, None)];
    let mut threads = 0;
    while let Some((pid, parent)) = pending.pop() {
        if pid == std::process::id() || Instant::now() >= until {
            return None;
        }
        let current = platform::process_identity(pid)?;
        let row = ProcessRow {
            pid,
            parent: current.parent,
            group: current.group,
        };
        if parent.is_some_and(|p| p != row.parent)
            || scope.insert(pid, (row, current.birth)).is_some()
        {
            return None;
        }
        let mut seen = false;
        for task in fs::read_dir(format!("/proc/{pid}/task")).ok()? {
            seen = true;
            threads += 1;
            if threads > 256 || Instant::now() >= until {
                return None;
            }
            let mut ids = String::new();
            fs::File::open(task.ok()?.path().join("children"))
                .ok()?
                .take(1025)
                .read_to_string(&mut ids)
                .ok()?;
            if ids.len() > 1024 {
                return None;
            }
            for child in ids.split_ascii_whitespace() {
                if scope.len() + pending.len() >= 64 {
                    return None;
                }
                pending.push((child.parse::<u32>().ok()?, Some(pid)));
            }
        }
        if !seen {
            return None;
        }
    }
    Some(scope)
}

fn live(record: &Value) -> Option<u32> {
    if record["agent"] != "codex"
        || record["run_identity_version"] != 1
        || record["rename_shadow"] == true
        || record["state"] == "archived"
        || record["archive_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        || terminating::pending(record)
    {
        return None;
    }
    let pin = process_index_writer::original_pin(record)?;
    let child = native_launch::live_birth(&pin.child)?;
    native_launch::live_birth(&pin.supervisor)?;
    (child.parent == pin.supervisor.pid).then_some(pin.child.pid)
}

fn status(record: &Value) -> Option<u32> {
    let pid = live(record)?;
    if record["phase"] != "idle"
        || record["activity"] != "idle"
        || !input::native_readiness::established(record)
        || input::input_unconfirmed(record)
        || input::settings_unconfirmed_metadata(record)
        || telemetry::work_remains(record)
        || record["attention_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    {
        return Some(2);
    }
    let until = Instant::now() + Duration::from_millis(50);
    let scope = descendants(pid, until)?;
    let busy = WorkSample::scoped_work(record, &scope)?;
    if scope != descendants(pid, until)? || live(record)? != pid || Instant::now() >= until {
        return None;
    }
    Some(if busy { 2 } else { 1 })
}

pub(crate) fn observe(target: &Target) -> Result<u32, &'static str> {
    observe_pinned(target, None)
}

pub(crate) fn observe_pinned(target: &Target, pin: Option<&str>) -> Result<u32, &'static str> {
    if !target.valid() {
        return Err("target");
    }
    Ok(target
        .binding()
        .as_ref()
        .filter(|record| pin.is_none_or(|launch| reply::reply_launch_matches(record, launch)))
        .and_then(status)
        .unwrap_or(3))
}

/// Opaque to every other state module. The host already reserved this exact
/// request under the installation lease and holds that lease through input.
pub(super) struct Approved<'a> {
    permit: &'a Admission,
    target: &'a Target,
    request: Vec<u8>,
}

impl Approved<'_> {
    pub(super) fn target(&self) -> &Target {
        self.target
    }
    pub(super) fn request(&self) -> &[u8] {
        &self.request
    }
    pub(super) fn idle(&self, record: &Value) -> bool {
        if !self.target.exact(record) || status(record) != Some(1) {
            return false;
        }
        if self
            .permit
            .reply_launch()
            .is_some_and(|launch| !reply::reply_launch_matches(record, launch))
        {
            return false;
        }
        observations_match(self.permit.observers())
    }
}

fn observations_match(observers: &[(Target, u8, Option<String>)]) -> bool {
    // This runs again under the writer lock. Bound the total extra
    // sampling work and refuse on lost context, even for a busy peer.
    let deadline = Instant::now() + Duration::from_millis(50);
    observers.iter().all(|(target, expected, launch)| {
        matches!(expected, 1 | 2)
            && observe_pinned(target, launch.as_deref()) == Ok(u32::from(*expected))
            && Instant::now() < deadline
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SendFailure {
    NotOffered,
    Unknown,
}

pub(crate) fn submit(
    permit: &Admission,
    target: &Target,
    token: Uuid,
    text: &str,
) -> Result<(), SendFailure> {
    let request = target
        .delivery_request(token, text, permit.delivery_sha256())
        .ok_or(SendFailure::NotOffered)?;
    let approved = Approved {
        permit,
        target,
        request,
    };
    let record = target
        .binding()
        .filter(|r| approved.idle(r))
        .ok_or(SendFailure::NotOffered)?;
    session_id::select_guarded_route(
        &target.name,
        &target.session_id,
        &target.run_id,
        &target.conversation_id,
        storage::in_id_layout(&record),
    );
    input::submit_resident(&approved, &record)?;
    confirmed(target, token, Some(text), permit.delivery_sha256())
        .then_some(())
        .ok_or(SendFailure::Unknown)
}

/// A positive match is a terminal submission, not a model response. Missing,
/// malformed, pending or foreign receipts can never authorize another send.
pub(crate) fn submitted(target: &Target, token: Uuid, text: &str) -> bool {
    confirmed(target, token, Some(text), None)
}

pub(crate) fn submitted_snapshot(target: &Target, token: Uuid, digest: &str) -> bool {
    confirmed(target, token, None, Some(digest))
}

fn confirmed(target: &Target, token: Uuid, expected: Option<&str>, digest: Option<&str>) -> bool {
    verified_text(target, token, digest).is_some_and(|text| expected.is_none_or(|s| s == text))
}

pub(crate) fn snapshot_receipt(target: &Target, token: Uuid, digest: &str) -> Option<String> {
    verified_text(target, token, Some(digest))
}

fn verified_text(target: &Target, token: Uuid, digest: Option<&str>) -> Option<String> {
    let path = storage::root()
        .join("input_receipts")
        .join(format!("{token}.json"));
    let receipt = private_bytes(&path, 256 << 10)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())?;
    // On recovery, reconstruct the original request from receipt bytes
    // only after checking the exact delivery hash in the reservation.
    let text = receipt["text"].as_str()?;
    let request = match digest {
        Some(_) => target.delivery_request(token, text, digest),
        None => target.request(token, text),
    }?;
    let input = Input {
        target: target.run(),
        request_id: &token.to_string(),
        digest: &format!("{:x}", Sha256::digest(request)),
    };
    (input.confirmed(&receipt)
        && receipt["origin"] == "extension"
        && receipt["sender"].is_null()
        && receipt["extension_session_id"] == target.session_id
        && receipt["delivery"].is_null()
        && receipt["transport"] == "terminal"
        && receipt["submitted_text"] == text
        && receipt["attachments"].as_array().is_some_and(Vec::is_empty))
    .then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{capture_test_spawn_pin, with_test_state_root};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    fn target() -> Target {
        Target {
            name: "codex/p/example".into(),
            session_id: Uuid::new_v4().to_string(),
            run_id: Uuid::new_v4().to_string(),
            conversation_id: Uuid::new_v4().to_string(),
        }
    }

    fn write(path: &Path, record: &Value) {
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn pinned(target: &Target, pid: u32) -> Value {
        let mut record = json!({
            "version":1,"name":target.name,"agent":"codex","run_identity_version":1,
            "session_id":target.session_id,"run_id":target.run_id,
            "conversation_id":target.conversation_id,"pid":pid,"process_start":"fixture",
            "supervisor":{"pid":std::process::id(),"start":"fixture"},
            "phase":"idle","activity":"idle","last_event_at":1.0,
            "transcript":"/not/a/fixture/transcript"
        });
        capture_test_spawn_pin(&mut record, pid);
        record
    }

    #[test]
    fn reply_pin_excludes_a_new_child_in_the_same_run() {
        let root = tempfile::tempdir().unwrap();
        with_test_state_root(root.path(), || {
            let target = target();
            let path = storage::label_record_path(&target.name);
            let mut first = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
            let mut record = pinned(&target, first.id());
            write(&path, &record);
            let pin = reply_launch(&target).unwrap();
            assert_eq!(pin.len(), 64);
            assert!(reply::reply_launch_matches(&record, &pin));
            assert!(!reply_origin(&target, &pin)); // The supervisor cannot answer.
            record["conversation_id"] = json!(Uuid::new_v4().to_string());
            assert!(!reply::reply_launch_matches(&record, &pin));
            assert!(first.wait().unwrap().success());
            assert!(reply_launch(&target).is_none());
            let mut next = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
            let replacement = pinned(&target, next.id());
            write(&path, &replacement);
            assert_ne!(reply_launch(&target).unwrap(), pin);
            assert!(!reply::reply_launch_matches(&replacement, &pin));
            assert!(next.wait().unwrap().success());
        });
    }

    #[test]
    fn bounded_slots_fail_closed_on_stale_pins_busy_work_and_invalid_routes() {
        let root = tempfile::tempdir().unwrap();
        with_test_state_root(root.path(), || {
            assert!(matches_root(root.path()));
            assert!(!matches_root(&root.path().join("elsewhere")));
            let target = target();
            let label = storage::label_record_path(&target.name);
            let id = storage::id_record_path(&target.session_id).unwrap();
            assert_eq!(observe(&target), Ok(3));
            let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
            let record = pinned(&target, child.id());
            write(&label, &record);
            assert_eq!(observe(&target), Ok(1));
            let expected = [(target.clone(), 1, None)];
            assert!(observations_match(&expected));
            let original = reply_launch(&target).unwrap();
            assert!(observations_match(&[(target.clone(), 1, Some(original))]));
            assert!(!observations_match(&[(
                target.clone(),
                1,
                Some("ff".repeat(32))
            )]));
            assert!(!observations_match(&[(target.clone(), 2, None)]));
            for (key, value) in [
                ("active_tools", json!({"a":{}})),
                ("phase", json!("approval")),
                ("activity", json!("busy")),
                ("attention_id", json!("question")),
                ("pending_settings", json!({"effort":"high"})),
                ("input_pending_at", json!(5)),
            ] {
                let mut busy = record.clone();
                busy[key] = value;
                write(&label, &busy);
                assert_eq!(observe(&target), Ok(2), "{key}");
                assert!(!observations_match(&expected), "{key}");
                assert!(observations_match(&[(target.clone(), 2, None)]));
            }
            write(&label, &record);
            let mut other = target.clone();
            other.run_id = Uuid::new_v4().to_string();
            assert_eq!(observe(&other), Ok(3));
            assert!(!observations_match(&[(other.clone(), 3, None)]));
            assert!(!observations_match(&[
                (target.clone(), 1, None),
                (other.clone(), 1, None)
            ]));
            other.run_id = Uuid::nil().to_string();
            assert_eq!(observe(&other), Err("target"));
            fs::create_dir(id.parent().unwrap()).unwrap();
            // The label holder is still valid. A damaged ID slot takes
            // precedence and must never redirect observation to the label.
            write(&id, &record);
            assert_eq!(observe(&target), Ok(3));
            let mut own = record.clone();
            own["layout"] = json!("id");
            write(&id, &own);
            assert!(target.same_slot(&record).is_none());
            assert_eq!(target.same_slot(&own), Some(own.clone()));
            fs::remove_file(&id).unwrap();
            assert!(target.same_slot(&own).is_none());
            write(&id, &own);
            fs::remove_file(&label).unwrap();
            assert_eq!(observe(&target), Ok(1));
            own["process_index_pin"]["child"]["birth"]["Linux"] = json!(0);
            write(&id, &own);
            assert_eq!(observe(&target), Ok(3));
            assert!(child.wait().unwrap().success());
            fs::remove_file(id).unwrap();
            write(&label, &record);
            assert_eq!(observe(&target), Ok(3));
        });
    }

    #[test]
    fn interrupt_observes_only_a_live_original_codex_working_turn() {
        let root = tempfile::tempdir().unwrap();
        with_test_state_root(root.path(), || {
            let target = target();
            let path = storage::label_record_path(&target.name);
            let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
            let mut record = pinned(&target, child.id());
            record["activity"] = json!("busy");
            record["main_done"] = json!(false);
            record["turn_started"] = json!(1793000000.1234567);
            for phase in ["compacting", "tool", "working"] {
                record["phase"] = json!(phase);
                write(&path, &record);
                assert_eq!(
                    interrupt_turn(&target).as_deref(),
                    Some("1793000000.1234567")
                );
            }
            for (key, value) in [
                ("agent", json!("claude")),
                ("phase", json!("approval")),
                ("phase", json!("question")),
                ("activity", json!("idle")),
                ("main_done", json!(true)),
                ("turn_started", json!(0.0)),
                ("turn_started", Value::Null),
                ("attention_id", json!("permission")),
                ("pending_questions", json!({"ask":{}})),
                ("pending_settings", json!({"effort":"high"})),
                ("input_pending_at", json!(5)),
                (
                    "input_typing",
                    json!({"request_id":"other","until":crate::state::now() + input::TYPING_SECONDS}),
                ),
                ("session_id", json!(Uuid::new_v4().to_string())),
                ("conversation_id", json!(Uuid::new_v4().to_string())),
                ("run_id", json!(Uuid::new_v4().to_string())),
            ] {
                let mut changed = record.clone();
                changed[key] = value;
                write(&path, &changed);
                assert!(interrupt_turn(&target).is_none(), "{key}");
            }
            write(&path, &record);
            assert!(child.wait().unwrap().success());
            assert!(interrupt_turn(&target).is_none());
        });
    }

    #[test]
    fn interrupt_receipt_binds_the_original_turn_independently_of_live_state() {
        let root = tempfile::tempdir().unwrap();
        with_test_state_root(root.path(), || {
            let target = target();
            let token = Uuid::new_v4();
            let turn = "1793000000.5";
            let path = root
                .path()
                .join("interrupt_receipts")
                .join(format!("{token}.json"));
            fs::create_dir(path.parent().unwrap()).unwrap();
            let receipt = json!({
                "request_id":token.to_string(), "name":target.name, "run_id":target.run_id,
                "conversation_id":target.conversation_id, "extension_session_id":target.session_id,
                "origin":"extension", "turn_started":turn, "status":"submitted"
            });
            write(&path, &receipt);
            assert!(interrupted(&target, token, turn));
            assert!(!interrupted(&target, token, "1793000000.6"));
            assert!(!interrupted(&target, Uuid::new_v4(), turn));
            for key in [
                "name",
                "run_id",
                "conversation_id",
                "request_id",
                "extension_session_id",
                "origin",
                "turn_started",
                "status",
            ] {
                let mut changed = receipt.clone();
                changed[key] = json!("other");
                write(&path, &changed);
                assert!(!interrupted(&target, token, turn), "{key}");
            }
            write(&path, &json!({"status":"in_progress"}));
            assert!(!interrupted(&target, token, turn));
        });
    }

    #[test]
    fn a_running_child_shell_is_not_idle() {
        use std::io::BufRead;
        let mut child = Command::new("sh")
            .args(["-c", "sh -c 'echo ready; read -r line'; exit 0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready, "ready\n");
        let record = pinned(&target(), child.id());
        assert_eq!(status(&record), Some(2));
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn request_and_recovery_need_exact_origin_identity_content_and_outcome() {
        let root = tempfile::tempdir().unwrap();
        with_test_state_root(root.path(), || {
            let target = target();
            let token = Uuid::new_v4();
            for text in [
                "",
                "/quit",
                "!echo",
                " leading",
                "a\tb",
                "a\nb",
                &"x".repeat(513),
            ] {
                assert!(target.request(token, text).is_none());
            }
            let text = "One reviewed message";
            let request = target.request(token, text).unwrap();
            let message: Value = serde_json::from_slice(&request).unwrap();
            assert_eq!(message["only_when_idle"], true);
            assert_eq!(message["request_id"], token.to_string());
            let receipt = json!({
                "origin":"extension","extension_session_id":target.session_id,
                "request_id":token.to_string(),"name":target.name,"run_id":target.run_id,
                "conversation_id":target.conversation_id,"digest":format!("{:x}", Sha256::digest(request)),
                "first_message":false,"status":"submitted","transport":"terminal","text":text,"submitted_text":text,"attachments":[]
            });
            let path = root
                .path()
                .join("input_receipts")
                .join(format!("{token}.json"));
            fs::create_dir(path.parent().unwrap()).unwrap();
            write(&path, &receipt);
            assert!(submitted(&target, token, text));
            assert!(!submitted(&target, token, "Changed"));
            // An internally consistent terminal receipt for a different
            // file and the very same UUID cannot settle the reservation.
            let wire = |c: &str| {
                zerus_client_core::send::snapshot::Document::new(c.repeat(900))
                    .unwrap()
                    .message(text)
                    .unwrap()
            };
            let original = format!("{:x}", Sha256::digest(wire("x")));
            for content in ["x", "y"] {
                let message = wire(content);
                let digest = format!("{:x}", Sha256::digest(&message));
                assert!(target.request(token, &message).is_none());
                let bytes = target
                    .delivery_request(token, &message, Some(&digest))
                    .unwrap();
                let mut other = receipt.clone();
                other["text"] = json!(message);
                other["submitted_text"] = json!(message);
                other["digest"] = json!(format!("{:x}", Sha256::digest(bytes)));
                write(&path, &other);
                assert!(submitted_snapshot(&target, token, &digest));
                assert_eq!(
                    submitted_snapshot(&target, token, &original),
                    content == "x"
                );
                other["attachments"] = json!([{"name":"unreviewed"}]);
                write(&path, &other);
                assert!(!submitted_snapshot(&target, token, &digest));
            }
            for (key, value) in [
                ("origin", Value::Null),
                ("sender", json!({"session_id":"other"})),
                ("extension_session_id", json!(Uuid::new_v4().to_string())),
                ("request_id", json!(Uuid::new_v4().to_string())),
                ("status", json!("in_progress")),
                ("first_message", json!(true)),
                ("conversation_id", Value::Null),
                ("run_id", json!(Uuid::new_v4().to_string())),
                ("transport", json!("codex_queue")),
                ("delivery", json!("uncertain")),
                ("digest", json!("wrong")),
            ] {
                let mut changed = receipt.clone();
                changed[key] = value;
                write(&path, &changed);
                assert!(!submitted(&target, token, text), "{key}");
            }
        });
    }
}
