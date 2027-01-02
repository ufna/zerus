//! Observe the Codex rollout from the original Send boundary. A new turn has
//! its own identity. An append cannot prove a new turn. Only the original
//! held observer can also witness continuity of an already authorized turn.
use super::{codex_header, codex_turn, stamp, text, timestamp};
use crate::state::string;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const APPEND_LIMIT: u64 = 64 << 10;
const OBSERVE_FOR: Duration = Duration::from_millis(120);
const BUSY_TAIL: u64 = 2 << 20;
const BUSY_OBSERVE_FOR: Duration = Duration::from_secs(2);
const PREFIX_BYTES: u64 = 4096;
const DEFERRED_APPEND_BYTES: u64 = 256 << 10;

pub(in crate::state) const DEFERRED_WINDOW: f64 = 30.0;

/// Read-only presentation evidence from the original Enter boundary.
#[derive(Deserialize, Serialize)]
pub(in crate::state) struct BusyAppend {
    path: PathBuf,
    #[serde(flatten)]
    position: RolloutPosition,
    pub turn: Value,
    pub enter_at: f64,
}

#[derive(Deserialize, Serialize)]
struct RolloutPosition {
    device: u64,
    inode: u64,
    offset: u64,
    prefix: [u8; 32],
}

fn prefix(file: &mut File, offset: u64) -> Option<[u8; 32]> {
    let length = offset.min(PREFIX_BYTES);
    file.seek(SeekFrom::Start(offset.checked_sub(length)?)).ok()?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).ok()?;
    (bytes.last() == Some(&b'\n')).then(|| Sha256::digest(bytes).into())
}

impl BusyAppend {
    #[cfg(test)]
    pub(in crate::state) fn fixture(record: &Value, enter_at: f64) -> Option<Self> {
        BeforeEnter::capture(record)?.deferred(enter_at)
    }

    pub(in crate::state) fn read(
        &self, record: &Value, digest: &[u8], until: f64,
    ) -> Option<f64> {
        self.read_bounded(record, digest, until, DEFERRED_APPEND_BYTES)
    }

    pub(in crate::state) fn precedes(
        &self,
        later: &Self,
        record: &Value,
        digest: &[u8],
        until: f64,
    ) -> bool {
        let (a, b) = (&self.position, &later.position);
        if self.path != later.path || (a.device, a.inode) != (b.device, b.inode) {
            return false;
        }
        let Some(length) = b.offset.checked_sub(a.offset) else {
            return false;
        };
        // Only a complete user append within the later capture's prefix
        // separates two equal originals. More tool output alone does not.
        self.read_bounded(
            record,
            digest,
            until.min(later.enter_at),
            length.min(DEFERRED_APPEND_BYTES),
        )
        .is_some()
    }

    fn read_bounded(&self, record: &Value, digest: &[u8], until: f64, bytes: u64) -> Option<f64> {
        if self.path != Path::new(string(record, "transcript")) {
            return None;
        }
        let mut original = self.position.reopen(record)?;
        let until = until.min(self.enter_at + DEFERRED_WINDOW);
        original.read_append_with_limit(bytes, false, |row| {
            busy_prompt(row, &self.turn, self.enter_at, until, |body| {
                Sha256::digest(body.as_bytes()).as_slice() == digest
            })
        })?
    }
}

impl RolloutPosition {
    fn reopen(&self, record: &Value) -> Option<BeforeEnter> {
        let path = Path::new(string(record, "transcript"));
        if !path.is_absolute() || record["agent"] != "codex" {
            return None;
        }
        let mut file = open(path)?;
        let before = stamp(&file)?;
        if (before.0, before.1) != (self.device, self.inode) || before.2 < self.offset {
            return None;
        }
        codex_header(&mut file, string(record, "conversation_id"))?;
        if prefix(&mut file, self.offset)? != self.prefix || stamp(&file)? != before {
            return None;
        }
        Some(BeforeEnter {
            file,
            path: path.into(),
            device: self.device,
            inode: self.inode,
            offset: self.offset,
            active_turn: None,
            observed_start: false,
            prefix: None,
            awaiting_growth: None,
        })
    }
}

// Send can finish before Codex records the turn. Keep only the position,
// never a guessed turn ID. The prompt hook can then identify the first
// native start without extending the wait under the input lock.
#[derive(Deserialize, Serialize)]
struct PendingStart {
    position: RolloutPosition,
    enter_at: f64,
}

pub(super) fn delayed_turn(record: &Value, receipt: &Value) -> Option<Value> {
    let start: PendingStart =
        serde_json::from_value(receipt.get("codex_pending_start")?.clone()).ok()?;
    let seen = record["input_seen_at"].as_f64()?;
    if start.enter_at < receipt["submitted_at"].as_f64()? || start.enter_at > seen {
        return None;
    }
    let mut original = start.position.reopen(record)?;
    original.read_append_with_limit(DEFERRED_APPEND_BYTES, false, |row| {
        let payload = &row["payload"];
        match (row["type"].as_str(), payload["type"].as_str()) {
            (Some("event_msg"), Some("task_started" | "turn_started")) => {
                let turn = codex_turn(payload)?;
                (start.enter_at..=seen)
                    .contains(&timestamp(row)?)
                    .then_some(Some(turn))
            }
            // Never scan past a different input to match a later manual repeat.
            (
                Some("event_msg"),
                Some("user_message" | "task_complete" | "turn_complete" | "turn_aborted"),
            )
            | (Some("wire.gap"), _) => None,
            (Some("response_item"), Some("message")) if payload["role"] == "user" => None,
            _ => Some(None),
        }
    })?
}

pub(in crate::state::input) struct BeforeEnter {
    file: File,
    path: PathBuf,
    device: u64,
    inode: u64,
    offset: u64,
    active_turn: Option<Value>,
    observed_start: bool,
    prefix: Option<[u8; 32]>,
    // At most APPEND_LIMIT bytes, only while validating a racing append.
    awaiting_growth: Option<Vec<u8>>,
}

fn open(path: &Path) -> Option<File> {
    crate::platform::no_follow(OpenOptions::new().read(true))
        .open(path)
        .ok()
}

impl BeforeEnter {
    pub(in crate::state::input) fn capture(record: &Value) -> Option<Self> {
        let path = Path::new(string(record, "transcript"));
        let conversation = string(record, "conversation_id");
        if record["agent"] != "codex" || conversation.is_empty() || !path.is_absolute() {
            return None;
        }
        let mut file = open(path)?;
        let before @ (device, inode, offset, _) = stamp(&file)?;
        codex_header(&mut file, conversation)?;
        // The append starts at a complete row of the same held rollout.
        let captured = prefix(&mut file, offset)?;
        if stamp(&file)? != before {
            return None;
        }
        let (active_turn, observed_start) = (record["activity"] == "busy")
            .then(|| active_turn(&mut file, offset))
            .flatten()
            .filter(|_| stamp(&file) == Some(before))
            .map_or((None, false), |(turn, started)| (Some(turn), started));
        Some(Self {
            file,
            path: path.into(),
            device,
            inode,
            offset,
            active_turn,
            observed_start,
            prefix: Some(captured),
            awaiting_growth: None,
        })
    }

    pub(in crate::state::input) fn active_turn(&self) -> Option<&Value> {
        self.active_turn.as_ref()
    }

    fn position(&self) -> Option<RolloutPosition> {
        Some(RolloutPosition {
            device: self.device,
            inode: self.inode,
            offset: self.offset,
            prefix: self.prefix?,
        })
    }

    pub(in crate::state::input) fn pending_start(&self, enter_at: f64) -> Option<Value> {
        if self.active_turn.is_some() {
            return None;
        }
        serde_json::to_value(PendingStart {
            position: self.position()?,
            enter_at,
        })
        .ok()
    }

    pub(in crate::state::input) fn deferred(&self, enter_at: f64) -> Option<BusyAppend> {
        Some(BusyAppend {
            path: self.path.clone(),
            position: self.position()?,
            turn: self.active_turn.clone()?,
            enter_at,
        })
    }

    pub(in crate::state::input) fn append_after(
        mut self,
        expected: &str,
        enter_at: f64,
        started: Instant,
    ) -> Option<(f64, bool)> {
        let turn = self.active_turn.clone()?;
        let until = started + BUSY_OBSERVE_FOR;
        let observed_start = std::cell::Cell::new(self.observed_start);
        let at = self.observe(until, until, |row| {
            if row["type"] == "wire.gap" {
                observed_start.set(false);
            }
            busy_prompt(row, &turn, enter_at, f64::INFINITY, |body| body == expected)
        })?;
        Some((at, observed_start.get()))
    }

    pub(in crate::state::input) fn turn_after(
        &mut self,
        enter_at: f64,
        started: Instant,
    ) -> Option<Value> {
        // tmux can deliver Enter promptly but return after the observation
        // window. Allow one final snapshot on that same file, without another
        // wait or Enter. Only a native start in the original window qualifies.
        let until = started + OBSERVE_FOR;
        let event_end = enter_at + OBSERVE_FOR.as_secs_f64();
        self.observe(until, until + OBSERVE_FOR, |row| {
            let payload = &row["payload"];
            if row["type"] == "event_msg"
                && matches!(string(payload, "type"), "task_started" | "turn_started")
            {
                return (enter_at..event_end)
                    .contains(&timestamp(row)?)
                    .then(|| codex_turn(payload))
                    .flatten()
                    .map(Some);
            }
            Some(None)
        })
    }

    fn observe<T>(
        &mut self,
        until: Instant,
        finish_by: Instant,
        take: impl Fn(&Value) -> Option<Option<T>>,
    ) -> Option<T> {
        loop {
            let sampled = Instant::now();
            if sampled >= finish_by {
                return None;
            }
            if let Some(found) = self.read_append(&take)? {
                return (Instant::now() < finish_by).then_some(found);
            }
            if sampled >= until {
                return None;
            }
            let remaining = until.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
    }

    // Some(None) means there is no complete new turn yet. An invalid or
    // replaced source abandons the witness immediately.
    fn read_append<T>(&mut self, take: impl Fn(&Value) -> Option<Option<T>>) -> Option<Option<T>> {
        self.read_append_with_limit(APPEND_LIMIT, true, take)
    }

    fn read_append_with_limit<T>(
        &mut self, limit: u64, require_entire_append: bool,
        take: impl Fn(&Value) -> Option<Option<T>>,
    ) -> Option<Option<T>> {
        let current @ (device, inode, end, _) = stamp(&self.file)?;
        let len = end.checked_sub(self.offset)?;
        if (device, inode) != (self.device, self.inode) || (require_entire_append && len > limit) {
            return None;
        }
        if len == 0 {
            return self.awaiting_growth.is_none().then_some(None);
        }
        self.file.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut append = vec![0; len.min(limit) as usize];
        self.file.read_exact(&mut append).ok()?;
        if stamp(&self.file)? != current {
            return Some(None);
        }
        if let Some(previous) = &self.awaiting_growth {
            if !append.starts_with(previous) {
                return None;
            }
            if append.len() == previous.len() {
                return Some(None);
            }
            self.awaiting_growth = None;
        }
        for line in append.split_inclusive(|byte| *byte == b'\n') {
            if !line.ends_with(b"\n") {
                return Some(None);
            }
            let row: Value = serde_json::from_slice(line).ok()?;
            if row["type"] == "gap" {
                return None;
            }
            if let Some(found) = take(&row)? {
                let live = stamp(&open(&self.path)?)?;
                if live == current {
                    return Some(Some(found));
                }
                // A prompt often follows task_started while we decode it.
                // Discard this result. Only a growing, unchanged prefix on
                // the held file may be re-read from the original offset by
                // observe(), within the original time and byte limits.
                // An in-flight write may publish mtime before the increased
                // size. A newer timestamp alone never proves growth. Keep
                // the observed bytes until a larger stable read matches them.
                if !require_entire_append
                    || (live.0, live.1) != (device, inode)
                    || live.2 < end
                    || (live.2 == end && live.3 <= current.3)
                    || live.2.checked_sub(self.offset)? > limit
                {
                    return None;
                }
                self.file.seek(SeekFrom::Start(self.offset)).ok()?;
                let mut prefix = vec![0; append.len()];
                self.file.read_exact(&mut prefix).ok()?;
                if prefix != append {
                    return None;
                }
                self.awaiting_growth = Some(append);
                return Some(None);
            }
        }
        Some(None)
    }
}

fn busy_prompt(
    row: &Value, turn: &Value, enter_at: f64, until: f64, expected: impl Fn(&str) -> bool,
) -> Option<Option<f64>> {
    let p = &row["payload"];
    let body = match (row["type"].as_str(), p["type"].as_str()) {
        (Some("event_msg"), Some("task_started" | "turn_started" | "task_complete" | "turn_complete" | "turn_aborted")) => return None,
        (Some("event_msg"), Some("user_message")) => p["message"].as_str(),
        (Some("response_item"), Some("message")) if p["role"] == "user" => text(&p["content"], "input_text"),
        _ => return Some(None),
    };
    let at = timestamp(row)?;
    if p.get("turn_id").is_some() && codex_turn(p).as_ref() != Some(turn) {
        return None;
    }
    (at >= enter_at && at < until && body.is_some_and(expected)).then_some(Some(at))
}

fn active_turn(file: &mut File, end: u64) -> Option<(Value, bool)> {
    let start = end.saturating_sub(BUSY_TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.take(end - start).read_to_end(&mut tail).ok()?;
    let mut turn = None;
    let mut boundary = false;
    let mut observed_start = false;
    for (index, line) in tail.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if start != 0 && index == 0 {
            continue;
        }
        let row: Value = serde_json::from_slice(line).ok()?;
        if row["type"] == "gap" {
            return None;
        }
        if row["type"] == "wire.gap" {
            observed_start = false;
        }
        let payload = &row["payload"];
        match (row["type"].as_str(), payload["type"].as_str()) {
            (Some("event_msg"), Some("task_started" | "turn_started")) => {
                turn = codex_turn(payload);
                boundary = true;
                observed_start = true;
            }
            (Some("event_msg"), Some("task_complete" | "turn_complete" | "turn_aborted")) => {
                turn = None;
                boundary = true;
            }
            // A long active turn's start can precede the bounded tail.
            (Some("turn_context" | "token_usage_record"), _)
            | (Some("event_msg"), Some("item_completed"))
                if !boundary =>
            {
                turn = codex_turn(payload).or(turn);
            }
            _ => {}
        }
    }
    // The fallback turn from a context or usage row remains display-only.
    turn.map(|turn| (turn, observed_start))
}

/// Read the same account's bounded rollout tail and native queue. Both
/// checks must finish while the original rollout is still current.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(in crate::state) fn active_input(
    record: &Value,
    turn: &Value,
    submitted: &str,
) -> Option<bool> {
    use super::super::codex_queue::verified_history;
    if record["active_tools"]
        .as_object()?
        .values()
        .any(|tool| tool["permission_requested"] == true || question(string(tool, "name")))
    {
        return Some(false);
    }
    let account = verified_history(record).ok()?;
    let recorded = Path::new(string(record, "transcript"));
    let path = account.resolve_transcript(recorded).ok()?;
    let conversation = string(record, "conversation_id");
    let source = super::source_checked(
        &path,
        Some(conversation),
        super::BYTES as usize,
        crate::state::launch_observation::unique_json,
    )?;
    if !source.header.as_ref()?["payload"]["source"]["subagent"].is_null()
        || !only_input(&source.rows, conversation, turn, submitted, || {
            super::advisor_codex::codex_history_input(&account, conversation, turn.as_str()?)
        })
    {
        return Some(false);
    }
    let queued = crate::state::codex_sqlite::has_queued_input(
        account.path(),
        conversation,
        Instant::now() + Duration::from_millis(350),
    )
    .ok()?;
    Some(
        !queued
            && verified_history(record)
                .ok()?
                .resolve_transcript(recorded)
                .ok()?
                == path
            && account.verify().is_ok()
            && source.current(),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn question(name: &str) -> bool {
    matches!(
        name,
        "request_user_input"
            | "functions.request_user_input"
            | "request_user_input_async"
            | "functions.request_user_input_async"
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn only_input(
    rows: &[Value],
    conversation: &str,
    turn: &Value,
    submitted: &str,
    history: impl Fn() -> Option<(String, String)>,
) -> bool {
    let Some(start) = super::codex_active_boundary(rows, turn) else {
        return false;
    };
    let attribution = &rows[start]["payload"]["turn_attribution"];
    if !(attribution.is_null() || attribution.is_object())
        || attribution
            .get("turn_trigger")
            .is_some_and(|trigger| trigger != "user")
        || timestamp(&rows[start]).is_none()
    {
        return false;
    }
    let mut typed = false;
    let mut prompt = false;
    for row in &rows[start + 1..] {
        let payload = &row["payload"];
        if timestamp(row).is_none()
            || !payload.is_object()
            || (!payload["turn_id"].is_null() && payload["turn_id"] != *turn)
        {
            return false;
        }
        let kind = string(payload, "type");
        let envelope = string(row, "type");
        match envelope {
            "event_msg" | "response_item"
                if !kind.is_empty()
                    && kind
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') => {}
            "turn_context" | "token_usage_record" | "compacted" => {}
            _ => return false,
        }
        match (envelope, kind) {
            ("event_msg", "user_message") => {
                if prompt || !payload["client_id"].is_null() || payload["message"] != submitted {
                    return false;
                }
                prompt = true;
            }
            ("event_msg", "item_completed") => {
                let item = &payload["item"];
                if string(item, "type").is_empty() {
                    return false;
                }
                // Newer Codex reports a completed UserMessage with a client
                // ID even on Enter. Its own item ID joins to thread history.
                if item["type"] == "UserMessage" {
                    let Some(client) = crate::state::provider_messages::completed_user_client(
                        "codex",
                        conversation,
                        row,
                    ) else {
                        return false;
                    };
                    if prompt
                        || !typed
                        || attribution["turn_trigger"] != "user"
                        || text(&item["content"], "text") != Some(submitted)
                        || !history()
                            .is_some_and(|(first, stored)| item["id"] == first && client == stored)
                    {
                        return false;
                    }
                    prompt = true;
                }
            }
            (
                _,
                "user_message" | "task_started" | "turn_started" | "task_complete"
                | "turn_complete" | "turn_aborted",
            ) => return false,
            ("response_item", "message") if payload["role"] == "user" => {
                if typed || text(&payload["content"], "input_text") != Some(submitted) {
                    return false;
                }
                typed = true;
            }
            ("response_item", "message") if string(payload, "role").is_empty() => return false,
            // A question can precede its hook. Do not infer settlement from
            // a tool completion or the absence of a visible question card.
            ("response_item", "function_call")
                if string(payload, "name").is_empty() || question(string(payload, "name")) =>
            {
                return false;
            }
            (
                "event_msg",
                "request_user_input"
                | "request_user_input_async"
                | "exec_approval_request"
                | "apply_patch_approval_request",
            ) => return false,
            _ => {}
        }
    }
    typed && prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn completed_user_message_requires_the_exact_history_item_and_client() {
        let id = || uuid::Uuid::new_v4().to_string();
        let thread = id();
        let turn = json!(id());
        let item = id();
        let client = id();
        let at = "2025-01-01T00:00:00Z";
        let rows = [
            json!({"timestamp":at,"type":"event_msg","payload":{"type":"task_started",
                "turn_id":turn,"turn_attribution":{"turn_trigger":"user"}}}),
            json!({"timestamp":at,"type":"turn_context","payload":{"turn_id":turn}}),
            json!({"timestamp":at,"type":"response_item","payload":{"type":"message","role":"user",
                "id":format!("msg_{}",id()),"content":[{"type":"input_text","text":"job"}]}}),
            json!({"timestamp":at,"type":"event_msg","payload":{"type":"item_completed",
                "thread_id":thread,"turn_id":turn,"item":{"id":item,"type":"UserMessage",
                    "client_id":client,"content":[{"type":"text","text":"job"}]}}}),
        ];
        let accepted = |rows: &[Value]| {
            only_input(rows, &thread, &turn, "job", || {
                Some((item.clone(), client.clone()))
            })
        };
        assert!(accepted(&rows));
        assert!(!only_input(&rows, &thread, &turn, "job", || None));
        for (index, field) in [
            (0, "/payload/turn_attribution/turn_trigger"),
            (2, "/payload/content/0/text"),
            (3, "/payload/thread_id"),
            (3, "/payload/turn_id"),
            (3, "/payload/item/id"),
            (3, "/payload/item/client_id"),
            (3, "/payload/item/content/0/text"),
        ] {
            let mut changed = rows.clone();
            *changed[index].pointer_mut(field).unwrap() = json!(id());
            assert!(!accepted(&changed), "{field}");
        }
        let mut duplicate = rows.to_vec();
        duplicate.push(rows[3].clone());
        assert!(!accepted(&duplicate));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn terminal_turn_refuses_steering_queue_questions_and_native_completion() {
        let mut rows = [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user",
                "content":[{"type":"input_text","text":"job"}]}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"job"}}),
        ];
        let at = json!("2025-01-01T00:00:00.000Z");
        for row in &mut rows {
            row["timestamp"] = at.clone();
        }
        let accepted = |rows: &[Value]| only_input(rows, "thread", &json!("turn"), "job", || None);
        assert!(accepted(&rows));
        let account = tempfile::tempdir().unwrap();
        let sessions = account.path().join("sessions");
        std::fs::create_dir(&sessions).unwrap();
        let conversation = uuid::Uuid::new_v4().to_string();
        let mut file = tempfile::NamedTempFile::new_in(sessions).unwrap();
        let pid = std::process::id();
        let mut record = json!({"agent":"codex","agent_home":account.path(),"active_tools":{},
            "pid":pid,"process_start":crate::state::storage::process_start(pid),
            "conversation_id":conversation,"transcript":file.path()});
        let check = |record: &Value| active_input(record, &json!("turn"), "job");
        let header = json!({"type":"session_meta","payload":{"id":conversation}});
        for row in std::iter::once(&header).chain(&rows) {
            writeln!(file, "{row}").unwrap();
        }
        assert_eq!(check(&record), Some(true));
        record["active_tools"] = json!({"other":{"name":"Bash","permission_requested":true}});
        assert_eq!(check(&record), Some(false));
        record["active_tools"] = json!({});
        let length = file.as_file().metadata().unwrap().len();
        writeln!(file, r#"{{"type":"event_msg","timestamp":{at},"payload":{{"type":"task_complete","type":"token_count"}}}}"#).unwrap();
        assert_eq!(check(&record), None);
        file.as_file().set_len(length).unwrap();
        let _closed = file.into_temp_path();
        assert_eq!(check(&record), None);
        assert!(!accepted(&rows[1..]));
        assert!(!accepted(&rows[..2]));
        assert!(!only_input(
            &rows,
            "thread",
            &json!("different"),
            "job",
            || None
        ));
        assert!(!only_input(
            &rows,
            "thread",
            &json!("turn"),
            "other",
            || None
        ));
        let mut queued = rows.clone();
        queued[0]["payload"]["turn_attribution"] = json!({"turn_trigger":"queue"});
        assert!(!accepted(&queued));
        let mut queued = rows.clone();
        queued[2]["payload"]["client_id"] = json!("queued");
        assert!(!accepted(&queued));
        for mut later in [
            rows[1].clone(),
            rows[2].clone(),
            json!({"type":"event_msg","payload":{}}),
            json!({"type":"event_msg","payload":{"type":"task_complete "}}),
            json!({"type":"event_msg","payload":"task_complete"}),
            json!({"type":"response_item","payload":{"type":"task_complete"}}),
            json!({"payload":{"type":"task_complete"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"turn"}}),
            json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"turn"}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"next"}}),
            json!({"type":"turn_context","payload":{"turn_id":"other"}}),
            json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async"}}),
            json!({"type":"event_msg","payload":{"type":"exec_approval_request"}}),
        ] {
            let mut changed = rows.to_vec();
            later["timestamp"] = at.clone();
            changed.push(later);
            assert!(!accepted(&changed));
        }
    }

    #[test]
    fn delayed_start_requires_the_original_rollout_and_its_first_input() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":"conversation"}})
        )
        .unwrap();
        let mut record = json!({"agent":"codex","conversation_id":"conversation",
            "transcript":file.path(),"input_seen_at":1_735_689_610.0});
        let witness = BeforeEnter::capture(&record).unwrap();
        let receipt = json!({"submitted_at":1_735_689_599.0,
            "codex_pending_start":witness.pending_start(1_735_689_600.0).unwrap()});
        let event = |payload: Value| {
            json!({"type":"event_msg",
            "timestamp":"2025-01-01T00:00:02Z","payload":payload})
        };
        let start = |id: &str| event(json!({"type":"task_started","turn_id":id}));
        for first in [
            event(json!({"type":"user_message","message":"same"})),
            start(""),
            json!({"type":"gap"}),
        ] {
            file.as_file().set_len(witness.offset).unwrap();
            file.seek(SeekFrom::Start(witness.offset)).unwrap();
            writeln!(file, "{first}\n{}", start("manual")).unwrap();
            assert_eq!(delayed_turn(&record, &receipt), None);
        }
        file.as_file().set_len(witness.offset).unwrap();
        file.seek(SeekFrom::Start(witness.offset)).unwrap();
        writeln!(file, "{}\n{}", start("original"), start("manual")).unwrap();
        assert_eq!(delayed_turn(&record, &receipt), Some(json!("original")));
        let copy = tempfile::NamedTempFile::new().unwrap();
        std::fs::copy(file.path(), copy.path()).unwrap();
        record["transcript"] = json!(copy.path());
        assert_eq!(delayed_turn(&record, &receipt), None);
    }

    #[test]
    fn late_enter_return_preserves_only_the_first_on_time_native_start() {
        let observed = |first: &str, age: Duration| {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":"conversation"}})
            )
            .unwrap();
            let record =
                json!({"agent":"codex","conversation_id":"conversation","transcript":file.path()});
            let mut witness = BeforeEnter::capture(&record).unwrap();
            for (at, turn) in [(first, "first"), ("2025-01-01T00:00:00.105Z", "second")] {
                writeln!(
                    file,
                    "{}",
                    json!({
                        "type":"event_msg","timestamp":at,
                        "payload":{"type":"task_started","turn_id":turn}
                    })
                )
                .unwrap();
            }
            witness.turn_after(1_735_689_600.0, Instant::now() - age)
        };
        let delayed = Duration::from_millis(155);
        let on_time = "2025-01-01T00:00:00.004Z";
        assert_eq!(observed(on_time, delayed), Some(json!("first")));
        assert_eq!(observed("2024-12-31T23:59:59.999Z", delayed), None);
        assert_eq!(observed("2025-01-01T00:00:00.120Z", delayed), None);
        assert_eq!(observed("2025-01-01T00:00:00.159Z", delayed), None);
        assert_eq!(observed("invalid", delayed), None);
        assert_eq!(observed(on_time, OBSERVE_FOR * 2), None);
    }

    #[test]
    fn timestamp_before_size_requires_growth_and_the_same_observed_bytes() {
        for rewrite in [false, true] {
            let mut rollout = tempfile::NamedTempFile::new().unwrap();
            writeln!(
                rollout,
                "{}",
                json!({"type":"session_meta","payload":{"id":"conversation"}})
            )
            .unwrap();
            let record =
                json!({"agent":"codex","conversation_id":"conversation","transcript":rollout.path()});
            let mut witness = BeforeEnter::capture(&record).unwrap();
            writeln!(rollout, "{}", json!({"turn":"first"})).unwrap();
            let first = |row: &Value| Some(Some(row["turn"].clone()));
            let raced = witness.read_append(|row: &Value| {
                // A writer can make mtime visible before publishing the larger size.
                let file = rollout.as_file();
                let changed = file.metadata().unwrap().modified().unwrap() + Duration::from_secs(2);
                file.set_modified(changed).unwrap();
                first(row)
            });
            assert_eq!(raced, Some(None));
            assert_eq!(witness.read_append(first), Some(None));
            if rewrite {
                rollout.as_file().set_len(witness.offset).unwrap();
                rollout.seek(SeekFrom::End(0)).unwrap();
                writeln!(rollout, "{}", json!({"turn":"other"})).unwrap();
            }
            writeln!(rollout, "{}", json!({"turn":"second"})).unwrap();
            let expected = if rewrite { None } else { Some(Some(json!("first"))) };
            assert_eq!(witness.read_append(first), expected);
        }
    }

    #[test]
    fn growth_during_the_final_path_check_rechecks_the_same_first_turn() {
        let mut rollout = tempfile::NamedTempFile::new().unwrap();
        writeln!(rollout, "{}", json!({"type":"session_meta","payload":{"id":"conversation"}})).unwrap();
        let record = json!({"agent":"codex","conversation_id":"conversation","transcript":rollout.path()});
        let mut witness = BeforeEnter::capture(&record).unwrap();
        writeln!(rollout, "{}", json!({"turn":"first"})).unwrap();
        let first = |row: &Value| Some(Some(row["turn"].clone()));
        let raced = witness.read_append(|row: &Value| {
            writeln!(rollout.as_file(), "{}", json!({"turn":"second"})).unwrap();
            first(row)
        });
        assert_eq!(raced, Some(None));
        assert_eq!(witness.read_append(first), Some(Some(json!("first"))));

        let offset = witness.offset;
        let changed = witness.read_append(|row: &Value| {
            rollout.as_file().set_len(offset).unwrap();
            let mut other = OpenOptions::new().append(true).open(rollout.path()).unwrap();
            writeln!(other, "{}", json!({"turn":"replacement with a longer body than both previous rows"})).unwrap();
            first(row)
        });
        assert_eq!(changed, None);
    }

    #[test]
    fn setup_continuity_needs_a_witnessed_start_and_no_intervening_gap() {
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn"}});
        let context = json!({"type":"turn_context","payload":{"turn_id":"turn"}});
        let gap = json!({"type":"wire.gap"});
        let prompt = json!({"type":"event_msg","timestamp":"2025-01-01T00:00:00Z",
            "payload":{"type":"user_message","message":"more"}});
        for (opening, before, after, trusted) in [
            (&start, None, None, true),
            (&context, None, None, false),
            (&start, Some(&gap), None, false),
            (&start, None, Some(&gap), false),
        ] {
            let mut rollout = tempfile::NamedTempFile::new().unwrap();
            let header = json!({"type":"session_meta","payload":{"id":"conversation"}});
            writeln!(rollout, "{header}\n{opening}").unwrap();
            if let Some(row) = before {
                writeln!(rollout, "{row}").unwrap();
            }
            let record = json!({"agent":"codex","activity":"busy",
                "conversation_id":"conversation","transcript":rollout.path()});
            let witness = BeforeEnter::capture(&record).unwrap();
            if let Some(row) = after {
                writeln!(rollout, "{row}").unwrap();
            }
            writeln!(rollout, "{prompt}").unwrap();
            assert_eq!(
                witness.append_after("more", 1_735_689_599.0, Instant::now()),
                Some((1_735_689_600.0, trusted))
            );
        }
    }

    #[test]
    fn a_different_first_append_cannot_be_skipped_to_bind_equal_text() {
        let mut rollout = tempfile::NamedTempFile::new().unwrap();
        let row = |kind: &str, payload| {
            json!({
                "type": kind, "timestamp": "2025-01-01T00:00:00Z", "payload": payload,
            })
        };
        writeln!(
            rollout,
            "{}",
            row("session_meta", json!({"id":"conversation"}))
        )
        .unwrap();
        writeln!(
            rollout,
            "{}",
            row("event_msg", json!({"type":"task_started","turn_id":"turn"}))
        )
        .unwrap();
        let record = json!({
            "agent": "codex", "activity": "busy", "conversation_id": "conversation",
            "transcript": rollout.path(),
        });
        let witness = BeforeEnter::capture(&record).unwrap();
        assert_eq!(witness.active_turn(), Some(&json!("turn")));
        for body in ["different manual input", "the original"] {
            let input = row(
                "response_item",
                json!({"type":"message","role":"user",
                "content":[{"type":"input_text","text":body}]}),
            );
            writeln!(rollout, "{input}").unwrap();
        }
        assert_eq!(
            witness.append_after("the original", 1.0, Instant::now()),
            None
        );
    }
}
