//! Narrow, bounded Activity projection. A watch selection or an open WebView
//! is not required. Only explicitly public progress is eligible for updates.
use super::{Attachment, InputFailure, Result, Selection};
use crate::{
    actions::{self, Actions},
    pump::Pump,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use zerus_client_core::{ComputerId, Exit, Invocation, Outcome, Target, ViewRow};

mod proof;
#[cfg(test)]
mod regression;
mod updates;

const CHANGED: &str = "The session or conversation changed. Reconnect External Chat.";
pub(super) const OFFLINE: &str = "The session is unavailable.";
pub(super) const GAP: &str = "Activity history changed. Reconnect External Chat.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Identity {
    pub selection: Selection,
    pub(super) machine: String,
    pub(super) launch: Option<String>,
}

impl Identity {
    pub(super) fn link(
        &self,
        position: Option<(&str, i64)>,
    ) -> Option<crate::session_link::SessionLink> {
        crate::session_link::SessionLink::new(
            &self.machine,
            &self.selection.session,
            &self.selection.conversation,
            position,
        )
    }
}

#[derive(Clone)]
pub(super) struct Host {
    pub pump: Pump,
    pub actions: Actions,
}

impl Host {
    pub fn capture(&self, s: &Selection) -> Result<Identity> {
        let row = self
            .pump
            .row(&s.computer, &format!("run:{}", s.run))
            .ok_or(OFFLINE)?;
        if s.session.is_empty()
            || s.conversation.is_empty()
            || s.run.is_empty()
            || row.run_id.as_ref() != Some(&s.run)
        {
            return Err(CHANGED);
        }
        let id = Identity {
            selection: s.clone(),
            machine: self.machine(s)?,
            launch: row.launch_id.clone(),
        };
        self.current(&id)?;
        Ok(id)
    }

    pub(super) fn machine(&self, s: &Selection) -> Result<String> {
        self.pump
            .live_machine(&ComputerId(s.computer.clone()))
            .filter(|m| m.ok == Some(true))
            .and_then(|m| m.machine_id)
            .filter(|m| !m.is_empty())
            .ok_or(OFFLINE)
    }

    pub fn current(&self, id: &Identity) -> Result<ViewRow> {
        let s = &id.selection;
        if self.machine(s)? != id.machine {
            return Err(CHANGED);
        }
        let row = self
            .pump
            .row(&s.computer, &format!("run:{}", s.run))
            .or_else(|| match id.launch.as_deref().filter(|v| !v.is_empty()) {
                Some(launch) => self.pump.row_for_launch(&s.computer, launch),
                None => self.pump.row_for_session(&s.computer, &s.session),
            })
            .ok_or(OFFLINE)?;
        if !matches!(
            row.agent.as_str(),
            "codex" | "claude" | "kimi" | "opencode" | "deepseek" | "dsh" | "cursor"
        ) {
            return Err("External Chat is unavailable for this agent.");
        }
        if matches!(row.state.as_str(), "archived" | "stopped" | "paused") {
            return Err("Resume this session before connecting an external chat.");
        }
        if row.agent == "opencode"
            && (row.state == "unknown" || row.phase.as_deref() == Some("unknown"))
        {
            return Err(OFFLINE);
        }
        if row.session_id.as_ref() != Some(&s.session)
            || row.run_id.as_deref().is_none_or(str::is_empty)
            || row.conversation_id.as_ref() != Some(&s.conversation)
        {
            return Err(CHANGED);
        }
        Ok(row)
    }
    // Read a bounded summary when only input readiness is needed. Apply
    // the same remote machine and session checks as an Activity page.
    fn inspect(&self, id: &Identity, row: &ViewRow, after: Option<i64>) -> Result<Value> {
        let s = &id.selection;
        let mut args = Vec::new();
        if !s.computer.is_empty() {
            args.push(format!("@{}", s.computer));
        }
        args.extend([
            "inspect".into(),
            row.name.clone(),
            "--session-id".into(),
            s.session.clone(),
        ]);
        if let Some(after) = after {
            args.extend(["--after".into(), after.to_string()]);
        } else {
            args.push("--summary".into());
        }
        args.push("--skip-processes".into());
        zerus_client_core::worktrees::guard(&mut args, &id.machine);
        let inv = Invocation {
            args,
            stdin: None,
            timeout: Duration::from_secs(12),
            request_id: None,
        };
        let Ok(Exit::Code {
            code: 0, stdout, ..
        }) = zerus_client_core::run_limited(
            &zerus_client_core::default_hgs(),
            &inv,
            &[],
            if after.is_some() {
                16 * 1024 * 1024
            } else {
                128 * 1024
            },
        )
        else {
            return Err(OFFLINE);
        };
        let d: Value = serde_json::from_slice(&stdout).map_err(|_| OFFLINE)?;
        let run = row.run_id.as_deref().ok_or(CHANGED)?;
        if d["session_id"] != s.session
            || d["conversation_id"] != s.conversation
            || d["run_id"] != run
            || self.current(id)?.run_id != row.run_id
        {
            return Err(CHANGED);
        }
        Ok(d)
    }
}

impl super::Sessions for Host {
    fn recognizer(&self, id: &Identity, run: &str) -> super::voice::Recognize {
        super::voice::recognizer(self.clone(), id.clone(), run.to_owned())
    }

    fn stamp(&self, id: &Identity) -> Result<super::Stamp> {
        let row = self.current(id)?;
        Ok(super::Stamp {
            current_run: row.run_id.as_ref() == Some(&id.selection.run),
            needs_action: row.needs_action,
            updated_at: row.updated_at,
            working: row.status == "working",
            title: row.title,
        })
    }

    fn project(&self, id: &Identity) -> Option<(String, String)> {
        let run = self.current(id).ok()?.run_id?;
        let (project, label, _) = self.pump.topic_context(&id.selection.computer, &run)?;
        Some((project, label))
    }

    fn read(&self, id: &Identity, after: i64, updates: bool) -> Result<Page> {
        let row = self.current(id)?;
        let d = self.inspect(id, &row, Some(after))?;
        let run = row.run_id.as_deref().ok_or(CHANGED)?;
        Page::inspect(&d, run, &id.selection.conversation, updates)
    }

    fn previous_pending(&self, id: &Identity, run: &str, queued: bool) -> Result<bool> {
        let row = self.current(id)?;
        if row.run_id.as_deref() != Some(run) {
            return Err(CHANGED);
        }
        // Keep ordinary delivery unchanged for other providers. A positive
        // live refusal also enters this check if the gate raced our read.
        if !queued && row.agent != "codex" {
            return Ok(false);
        }
        if row.attention.is_some() || matches!(row.phase.as_deref(), Some("approval" | "input")) {
            return Ok(queued);
        }
        let d = self.inspect(id, &row, None)?;
        // Legacy snapshots with no readiness field can still use the
        // existing guarded first send, never establish readiness for a retry.
        Ok(d["previous_message_pending"].as_bool().unwrap_or(queued))
    }

    fn prepare(&self, id: &Identity) -> Result<String> {
        let row = self.current(id)?;
        if row.run_id.as_ref() == Some(&id.selection.run) {
            return Ok(id.selection.run.clone());
        }
        // Verify a resumed run by a fresh native inspection, even when
        // there are still Activity rows waiting for publication.
        Ok(self.read(id, 0, false)?.run)
    }

    fn attachment(
        &self,
        id: &Identity,
        run: &str,
        request: &str,
        index: usize,
    ) -> Result<Attachment> {
        use zerus_client_core::reads::{self, AttachmentRef};
        let row = self.current(id)?;
        if row.run_id.as_deref() != Some(run) {
            return Err(CHANGED);
        }
        let file = AttachmentRef {
            name: row.name,
            request_id: request.to_owned(),
            index: index as i64,
            conversation_id: id.selection.conversation.clone(),
            archive_id: None,
            agent_id: None,
        };
        let mut inv =
            reads::attachment_invocation(&ComputerId(id.selection.computer.clone()), &file)
                .map_err(|_| GAP)?;
        zerus_client_core::worktrees::guard(&mut inv.args, &id.machine);
        let exit = zerus_client_core::run_limited(
            &zerus_client_core::default_hgs(),
            &inv,
            &[],
            reads::ATTACHMENT_LIMIT,
        )
        .map_err(|_| OFFLINE)?;
        let data = reads::decode_attachment(&file, exit).map_err(|_| super::FILE_READ)?;
        if self.current(id)?.run_id.as_deref() != Some(run) {
            return Err(CHANGED);
        }
        Ok(Attachment {
            name: field(&data.metadata, "name").to_owned(),
            mime: zerus_client_core::attachments::sniff(&data.bytes),
            bytes: data.bytes.into(),
            reference: String::new(),
        })
    }

    fn reply_file(
        &self,
        id: &Identity,
        run: &str,
        file: &super::reply_files::Reference,
    ) -> Result<Attachment> {
        self.read_reply_file(id, run, file)
    }

    fn deliver(
        &self,
        provider: &'static str,
        id: &Identity,
        run: &str,
        text: &str,
        attachments: Vec<Attachment>,
        request: String,
    ) -> std::result::Result<Option<String>, InputFailure> {
        let row = self.current(id).map_err(InputFailure::NotStarted)?;
        if row.run_id.as_deref() != Some(run) {
            return Err(InputFailure::NotStarted(CHANGED));
        }
        if row.attention.is_some() || matches!(row.phase.as_deref(), Some("approval" | "input")) {
            return Err(InputFailure::Refused(
                "Answer the pending request in Zerus first.",
            ));
        }
        let target = Target {
            computer: id.selection.computer.clone(),
            name: row.name,
            run_id: run.into(),
            conversation_id: id.selection.conversation.clone(),
        };
        match tauri::async_runtime::block_on(actions::dispatch_external_message(
            &self.actions,
            provider,
            target,
            text.to_owned(),
            attachments,
            request,
            id.machine.clone(),
        )) {
            Ok(actions::ExternalResult::PendingInput) => Err(InputFailure::Pending),
            Ok(actions::ExternalResult::Finished(Outcome::Done { receipt, .. })) => {
                let prompt = receipt["native_input"]["prompt_id"]
                    .as_str()
                    .filter(|p| !p.is_empty() && p.len() <= 160)
                    .map(|p| format!("claude:{p}"));
                Ok(prompt)
            }
            Ok(actions::ExternalResult::Finished(Outcome::Failed { .. })) => Err(
                InputFailure::Refused("Zerus could not send this message. Check the session."),
            ),
            _ => Err(InputFailure::Unknown(
                "Delivery is uncertain. Check Activity before resending.",
            )),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
pub(super) struct Cursor {
    pub seq: i64,
    // Snapshot-backed agents replace a bounded window instead of appending to the journal.
    pub(super) recent: Vec<String>,
    newest: f64,
    pub requests: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updates: Option<updates::Position>,
    // A Stop hook can precede publication of its final wire step.
    #[serde(default)]
    waiting_turns: Vec<u64>,
    // Queue entries can disappear independently of the delivered snapshot.
    #[serde(default)]
    queued: Vec<String>,
    // Delivered OpenCode rows precede the queue even when they are newer.
    #[serde(default)]
    queue_since: Option<f64>,
    #[serde(default, alias = "claude_visible")]
    visible_reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_timing: Option<proof::ReplyTiming>,
    #[serde(default)]
    paired_kimi: Option<PairedTurns>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct PairedTurns {
    run: String,
    conversation: String,
    completed: std::collections::BTreeSet<u64>,
}

impl Cursor {
    fn remember_queued(&mut self, id: String) {
        self.queued.push(id);
        if self.queued.len() > 256 {
            self.queued.remove(0);
        }
    }

    pub fn remember(&mut self, request: String) {
        self.requests.push(request);
        if self.requests.len() > 256 {
            self.requests.remove(0);
        }
    }
}

pub(super) struct Page {
    pub cursor: i64,
    pub run: String,
    pub more_journal: bool,
    rows: Vec<(Value, Option<Files>)>,
    snapshot: bool,
    truncated: bool,
    kimi: Option<PairedTurns>,
    replies: proof::ReplyWindow,
    updates: updates::Window,
    opencode: bool,
    finals: std::collections::BTreeMap<u64, Option<String>>,
}

#[derive(Clone, Serialize)]
#[serde(untagged)] // Preserve receipt publication digests across upgrades.
pub(super) enum Files {
    Receipt { request: String, count: usize },
    Reply(Vec<super::reply_files::Reference>),
}

impl Files {
    pub fn len(&self) -> usize {
        match self {
            Self::Receipt { count, .. } => *count,
            Self::Reply(files) => files.len(),
        }
    }
}

pub(super) struct Publication {
    pub seq: Option<i64>,
    pub files: Option<Files>,
    pub text: String,
    pub digest: String,
    pub heading: bool,
    pub update: bool,
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

const REQUEST_FIELDS: &[&str] = &[
    "request_id",
    "codex_terminal_request_id",
    "claude_outbox_request_id",
    "kimi_request_id",
    "delivery_request_id",
    "dsh_request_id",
    "cursor_request_id",
    "attachment_request_id",
];

fn snapshot_id(row: &Value) -> Option<String> {
    ["message_id", "dsh_message_id", "reply_id"]
        .iter()
        .map(|k| field(row, k))
        .find(|v| !v.is_empty() && v.len() <= 256)
        .map(str::to_owned)
}

fn list<'a>(d: &'a Value, key: &str) -> &'a [Value] {
    d[key].as_array().map_or(&[], Vec::as_slice)
}

// A wire file can be ahead of the hook journal. A final becomes eligible
// only after a corresponding new main Stop, never just because it exists.
fn kimi_finals(
    d: &Value,
    run: &str,
    conversation: &str,
) -> std::collections::BTreeMap<u64, Option<String>> {
    let mut finals = std::collections::BTreeMap::new();
    if d["agent"] != "kimi" {
        return finals;
    }
    for m in list(d, "provider_messages") {
        let Some(turn) = m["kimi_turn_id"].as_u64() else {
            continue;
        };
        if m["source"] == "kimi_wire"
            && m["type"] == "AgentMessage"
            && m["message_phase"] == "final"
            && m["streaming"] != true
            && m["detail_truncated"] != true
            && m["message_text_truncated"] != true
            && field(m, "agent_id").is_empty()
            && field(m, "origin").is_empty()
            && m["inherited_from"].is_null()
            && (field(m, "run_id").is_empty() || m["run_id"] == run)
            && (field(m, "conversation_id").is_empty() || m["conversation_id"] == conversation)
            && public_text(field(m, "detail"))
        {
            // Multiple finals are ambiguous. Do not select one by position.
            finals
                .entry(turn)
                .and_modify(|candidate| *candidate = None)
                .or_insert_with(|| Some(field(m, "detail").to_owned()));
        }
    }
    finals
}

fn public_text(text: &str) -> bool {
    let text = text.trim_start();
    !text.is_empty()
        && !text.contains("Inspect the attached image at")
        && !text.contains("Read the attached file at")
        && !text.starts_with("<zerus-message ")
        && !text.starts_with("[Zerus task ")
        && !question_data(text)
}

// Routed questions and native answers can arrive through an ordinary
// UserPromptSubmit hook, including on hosts with no question annotations.
fn question_data(text: &str) -> bool {
    let mut text = text.trim_start();
    if text.starts_with("# Context from my IDE setup:") {
        if let Some((_, request)) = text.rsplit_once("\n## My request for Codex:") {
            text = request.trim_start();
        }
    }
    if text.starts_with("<pasted_content ") || text.starts_with("<pasted_content>") {
        if let Some((_, body)) = text.split_once('>') {
            text = body.trim_start();
        }
    }
    text.starts_with("[Zerus child question]")
        || text.starts_with("<send_user_message_question_reply>")
}

// Only replace a body with an exact delivery receipt. Text equality,
// proximity and file paths grant no identity.
fn public_row(d: &Value, row: &Value, run: &str, conversation: &str) -> (Value, Option<Files>) {
    let mut r = row.clone();
    if !matches!(
        field(&r, "type"),
        "UserPromptSubmit" | "UserMessage" | "TurnStarted"
    ) {
        return (r, None);
    }
    if d["agent"] == "codex" && r["seq"].is_i64() && r["codex_terminal_request_id"].is_null() {
        let mut matches = list(d, "codex_busy_activity_matches")
            .iter()
            .filter(|m| m["native_seq"] == r["seq"] && !field(m, "request_id").is_empty());
        match (matches.next(), matches.next()) {
            (Some(m), None) => r["delivery_request_id"] = m["request_id"].clone(),
            (None, None) => {
                if let Some(request) = proof::codex_queue(d, row, run, conversation) {
                    // This association is for echo suppression only. It must
                    // never authorize substitution of an attachment caption.
                    r["delivery_request_id"] = Value::String(request.to_owned());
                    return (r, None);
                }
            }
            _ => {}
        }
    }
    let mut receipts = list(d, "attachment_messages").iter().filter(|m| {
        let request = field(m, "message_id");
        m["source"] == "hgs_delivery"
            && !request.is_empty()
            && field(m, "agent_id").is_empty()
            && field(m, "origin").is_empty()
            && (field(m, "run_id").is_empty() || m["run_id"] == run)
            && (field(m, "conversation_id").is_empty() || m["conversation_id"] == conversation)
            && (1..=zerus_client_core::attachments::MAX_ATTACHMENTS)
                .contains(&list(m, "attachments").len())
            && list(m, "attachments")
                .iter()
                .enumerate()
                .all(|(i, f)| f["request_id"] == request && f["index"] == i)
            && (REQUEST_FIELDS.iter().any(|k| field(&r, k) == request)
                || proof::claude_attachment(d, &r, m, run, conversation))
    });
    if let (Some(receipt), None) = (receipts.next(), receipts.next()) {
        let files = list(receipt, "attachments");
        let mut caption = field(receipt, "detail").to_owned();
        for file in files {
            let reference = field(file, "reference");
            if reference.starts_with("[Image #") || reference.starts_with("[File #") {
                caption = caption.replacen(reference, "", 1);
            }
        }
        r["message_text"] = Value::String(caption.trim().to_owned());
        r["message_text_truncated"] = Value::Bool(false);
        r["attachment_request_id"] = receipt["message_id"].clone();
        return (
            r,
            Some(Files::Receipt {
                request: field(receipt, "message_id").to_owned(),
                count: files.len(),
            }),
        );
    }
    (r, None)
}

impl Page {
    #[cfg(test)]
    pub(super) fn parse(d: &Value, run: &str, conversation: &str) -> Result<Self> {
        Self::inspect(d, run, conversation, true)
    }

    pub(super) fn inspect(d: &Value, run: &str, conversation: &str, updates: bool) -> Result<Self> {
        let snapshot = matches!(field(d, "agent"), "opencode" | "deepseek" | "dsh");
        let truncated = d["history_truncated"] == true;
        if truncated && !snapshot {
            return Err(GAP);
        }
        let cursor = if snapshot {
            0
        } else {
            d["cursor"].as_i64().ok_or(GAP)?
        };
        let public = |r: &&Value| {
            field(r, "agent_id").is_empty()
                && field(r, "origin").is_empty()
                && r["inherited_from"].is_null()
                && r["reported_turn_trigger"].is_null()
                && matches!(field(r, "turn_origin"), "" | "user")
                && (field(r, "run_id") == run || (snapshot && field(r, "run_id").is_empty()))
                && (field(r, "conversation_id").is_empty()
                    || field(r, "conversation_id") == conversation)
                && (d["agent"] != "kimi"
                    || r["kimi_conversation_id"].is_null()
                    || r["kimi_conversation_id"] == conversation)
                && (matches!(
                    field(r, "type"),
                    "UserPromptSubmit" | "UserMessage" | "Stop"
                ) || (d["agent"] == "kimi"
                    && r["type"] == "TurnStarted"
                    && r["turn_origin"] == "user")
                    || (snapshot
                        && r["type"] == "AgentMessage"
                        && r["streaming"] != true
                        && (r["source"] != "dsh_native" || r["reply_id"].is_string())))
                && !matches!(field(r, "message_phase"), "analysis" | "commentary")
        };
        let events = d["events"].as_array().ok_or(OFFLINE)?;
        let rows = events
            .iter()
            .filter(public)
            .map(|row| public_row(d, row, run, conversation))
            .collect();
        // Kimi may identify the input in a TurnStarted after its Stop.
        // Only turns already closed at pairing count as history.
        let kimi = (d["agent"] == "kimi").then(|| {
            let mut completed = std::collections::BTreeSet::new();
            for turn in events
                .iter()
                .rev()
                .chain(list(d, "message_events").iter().rev())
                .filter(public)
                .filter(|r| {
                    r["type"] == "Stop" && r["seq"].as_i64().is_some_and(|seq| seq <= cursor)
                })
                .filter_map(|r| r["kimi_turn_id"].as_u64())
            {
                completed.insert(turn);
                if completed.len() == 100 {
                    break;
                }
            }
            PairedTurns {
                run: run.into(),
                conversation: conversation.into(),
                completed,
            }
        });
        Ok(Self {
            cursor,
            run: run.into(),
            // inspect --after returns at most 200 events. The independent
            // recent-message window can already contain the next prompt.
            more_journal: updates
                && !snapshot
                && (events.len() >= 200
                    || list(d, "message_events")
                        .iter()
                        .any(|r| r["seq"].as_i64().is_some_and(|seq| seq > cursor))),
            rows,
            snapshot,
            truncated,
            kimi,
            replies: proof::ReplyWindow::read(d, run, conversation, cursor),
            updates: if updates {
                updates::Window::read(d, run, conversation)
            } else {
                Default::default()
            },
            opencode: d["agent"] == "opencode",
            finals: kimi_finals(d, run, conversation),
        })
    }

    pub fn baseline(&self) -> Cursor {
        let mut c = Cursor::default();
        for (r, _) in &self.rows {
            self.advance(&mut c, r);
        }
        c.seq = self.cursor;
        self.replies.pin(&mut c);
        c.paired_kimi = self
            .kimi
            .clone()
            .filter(|turns| !turns.completed.is_empty());
        c.queue_since = self.opencode.then_some(c.newest);
        c
    }

    fn advance(&self, c: &mut Cursor, row: &Value) -> bool {
        if !self.snapshot {
            let Some(seq) = row["seq"].as_i64() else {
                return false;
            };
            if seq <= c.seq || seq > self.cursor {
                return false;
            }
            c.seq = seq;
            return true;
        }
        let Some(at) = row["at"].as_f64() else {
            return false;
        };
        let Some(id) = snapshot_id(row) else {
            return false;
        };
        if c.recent.contains(&id) {
            return false;
        }
        if matches!(field(row, "delivery_state"), "queued" | "not_delivered") {
            if c.queued.contains(&id) {
                return false;
            }
            c.remember_queued(id);
            return at >= c.queue_since.unwrap_or(c.newest);
        }
        if at < c.newest {
            return false;
        }
        // A queue entry may be delivered later with a new timestamp. It
        // becomes a stable anchor, but was already seen (possibly at pairing).
        let was_queued = c.queued.contains(&id);
        if was_queued {
            c.queued.retain(|pending| pending != &id);
        }
        c.newest = at;
        c.recent.push(id);
        if c.recent.len() > 256 {
            c.recent.remove(0);
        }
        !was_queued
    }

    #[cfg(test)]
    pub fn next(&self, c: &mut Cursor) -> Result<Option<String>> {
        Ok(self.outgoing(c, None)?.map(|item| item.text))
    }

    // The publication identity can differ from the stable history anchor
    // for queued input and for a late reply to an earlier turn.
    fn publication(
        &self,
        seq: i64,
        source: Option<&str>,
        text: String,
        files: Option<Files>,
    ) -> Result<Publication> {
        use sha2::{Digest, Sha256};
        // Preserve the on-disk fingerprint of already started publications.
        let bytes = match &files {
            Some(files) => serde_json::to_vec(&(&self.run, seq, source, &text, files)),
            None => serde_json::to_vec(&(&self.run, seq, source, &text)),
        }
        .map_err(|_| super::STATE)?;
        Ok(Publication {
            seq: None,
            files,
            text,
            digest: format!("{:x}", Sha256::digest(bytes)),
            heading: false,
            update: false,
        })
    }

    fn owner_message(
        &self,
        seq: i64,
        source: Option<&str>,
        body: &str,
        files: Option<Files>,
        resume: Option<&str>,
    ) -> Result<Publication> {
        use crate::native_text;
        const LABEL: zerus_client_core::text::Text = zerus_client_core::text!("You via Zerus");
        let render = |label: String| -> Result<Publication> {
            let mut shown = format!("👤 {label}");
            if !body.is_empty() {
                shown.push('\n');
                shown.push_str(body);
            }
            let mut item = self.publication(seq, source, shown, files.clone())?;
            item.heading = true;
            Ok(item)
        };
        let current = render(native_text::render(&LABEL))?;
        if let Some(expected) = resume.filter(|digest| *digest != current.digest) {
            // Confirmed offsets include the heading. A restart can change the
            // interface language or upgrade from the original arrow prefix.
            for russian in [false, true] {
                let prior = render(native_text::render_in(&LABEL, russian))?;
                if prior.digest == expected {
                    return Ok(prior);
                }
            }
            let legacy = if body.is_empty() {
                String::new()
            } else {
                format!("Zerus →\n{body}")
            };
            let prior = self.publication(seq, source, legacy, files)?;
            if prior.digest == expected {
                return Ok(prior);
            }
        }
        Ok(current)
    }

    fn reply(
        &self,
        seq: i64,
        source: Option<&str>,
        text: String,
        resume: Option<&str>,
    ) -> Result<Publication> {
        match super::reply_files::extract(&text) {
            Some((caption, files)) => {
                // A pre-upgrade send counted bytes in the original Markdown.
                // Finish that exact stream instead of switching to a photo mid-reply.
                if let Some(expected) = resume {
                    let original = self.publication(seq, source, text, None)?;
                    if original.digest == expected {
                        return Ok(original);
                    }
                }
                self.publication(seq, source, caption, Some(Files::Reply(files)))
            }
            None => self.publication(seq, source, text, None),
        }
    }

    pub fn outgoing(
        &self,
        c: &mut Cursor,
        resume: Option<(&Cursor, &str)>,
    ) -> Result<Option<Publication>> {
        if !self.snapshot && self.cursor < c.seq {
            return Err(GAP);
        }
        // A rolling window can contain older pages even at pairing. A
        // subsequent window must still cover the event we last consumed.
        if self.snapshot
            && self.truncated
            && c.recent.last().is_some_and(|last| {
                !self
                    .rows
                    .iter()
                    .any(|(r, _)| snapshot_id(r).as_ref() == Some(last))
            })
        {
            return Err(GAP);
        }
        let resume_digest = resume.map(|(_, digest)| digest);
        if let Some((index, answer)) = c
            .waiting_turns
            .iter()
            .enumerate()
            .find_map(|(i, id)| self.finals.get(id)?.as_ref().map(|text| (i, text)))
        {
            let turn = c.waiting_turns.remove(index);
            return self
                .reply(
                    c.seq,
                    Some(&format!("kimi:{turn}")),
                    answer.clone(),
                    resume_digest,
                )
                .map(Some);
        }
        if self.opencode {
            // Migrate old cursors before advancing over any new stable rows.
            c.queue_since.get_or_insert(c.newest);
        }
        let old_stop = self.replies.paired_stop(c);
        if c.paired_kimi.as_ref().is_some_and(|old| {
            self.kimi
                .as_ref()
                .is_none_or(|now| old.run != now.run || old.conversation != now.conversation)
        }) {
            c.paired_kimi = None;
        }
        let resume = resume.filter(|_| self.opencode);
        let mut skipped = false;
        for (r, files) in &self.rows {
            if !self.advance(c, r) {
                continue;
            }
            let user = matches!(
                field(r, "type"),
                "UserPromptSubmit" | "UserMessage" | "TurnStarted"
            );
            if old_stop.is_some_and(|seq| r["seq"] == seq) {
                continue;
            }
            if matches!(field(r, "type"), "TurnStarted" | "Stop")
                && r["kimi_turn_id"].as_u64().is_some_and(|id| {
                    c.paired_kimi
                        .as_ref()
                        .is_some_and(|p| p.completed.contains(&id))
                })
            {
                continue;
            }
            if user && (proof::is_echo(c, r) || question_data(field(r, "detail"))) {
                continue;
            }
            let text = r["message_text"]
                .as_str()
                .unwrap_or_else(|| field(r, "detail"));
            if self.kimi.is_some() && r["type"] == "Stop" {
                if let Some(turn) = r["kimi_turn_id"].as_u64() {
                    let key = format!("kimi:{turn}");
                    if c.recent.contains(&key) {
                        continue;
                    }
                    c.recent.push(key);
                    if c.recent.len() > 256 {
                        c.recent.remove(0);
                    }
                    if text.trim().is_empty() {
                        if let Some(Some(answer)) = self.finals.get(&turn) {
                            return self
                                .reply(
                                    c.seq,
                                    c.recent.last().map(String::as_str),
                                    answer.clone(),
                                    resume_digest,
                                )
                                .map(Some);
                        }
                        c.waiting_turns.push(turn);
                        if c.waiting_turns.len() > 50 {
                            c.waiting_turns.remove(0);
                        }
                        continue;
                    }
                }
            }
            if !public_text(text) && !(files.is_some() && text.is_empty()) {
                continue;
            }
            let mut shown = text.to_owned();
            if r["message_text_truncated"] == true {
                shown.push_str("\n[Partial message. See Zerus.]");
            }
            let id = if self.snapshot {
                snapshot_id(r)
            } else {
                c.recent.last().cloned()
            };
            let mut item = if user {
                self.owner_message(c.seq, id.as_deref(), &shown, files.clone(), resume_digest)?
            } else if r["message_text_truncated"] == true
                || r["streaming"] == true
                || (!r["message_text"].is_string() && r["detail_truncated"] == true)
            {
                self.publication(c.seq, id.as_deref(), shown, files.clone())?
            } else {
                self.reply(c.seq, id.as_deref(), shown, resume_digest)?
            };
            // A snapshot, delayed answer or progress slice has no stable journal row.
            if !self.snapshot {
                item.seq = r["seq"].as_i64().filter(|n| *n == c.seq && *n > 0);
            }
            if let Some((prior, expected)) = resume {
                if item.digest != expected {
                    skipped = true;
                    continue;
                }
                if skipped {
                    // A final answer can appear ahead of a queued prompt while
                    // the chat is receiving its parts. Keep the answer unread.
                    if !user {
                        return Err(GAP);
                    }
                    c.clone_from(prior);
                    c.remember_queued(id.ok_or(GAP)?);
                }
            }
            return Ok(Some(item));
        }
        c.seq = self.cursor;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_new_public_rows_and_no_request_echo() {
        let old = Page::parse(&json!({"events":[],"cursor":10}), "r", "c").unwrap();
        let mut c = old.baseline();
        c.remember("mine".into());
        let next=Page::parse(&json!({"cursor":22,"events":[
            {"seq":10,"run_id":"r","type":"Stop","detail":"historical"},
            {"seq":11,"run_id":"r","type":"UserPromptSubmit","detail":"same","codex_terminal_request_id":"mine"},
            {"seq":12,"run_id":"r","type":"PreToolUse","detail":"private"},
            {"seq":13,"run_id":"r","type":"Stop","agent_id":"child","detail":"private"},
            {"seq":14,"run_id":"other","type":"Stop","detail":"private"},
            {"seq":15,"run_id":"r","type":"Stop","conversation_id":"old","detail":"private"},
            {"seq":16,"run_id":"r","type":"UserPromptSubmit","origin":"peer_message","detail":"private"},
            {"seq":17,"run_id":"r","type":"UserPromptSubmit","message_text":"same","codex_terminal_request_id":"another"},
            {"seq":18,"run_id":"r","type":"Stop","detail":"answer"}
        ]}),"r","c").unwrap();
        assert_eq!(
            next.next(&mut c).unwrap().as_deref(),
            Some("👤 You via Zerus\nsame")
        );
        assert_eq!(next.next(&mut c).unwrap().as_deref(), Some("answer"));
        assert_eq!(next.next(&mut c).unwrap(), None);
        assert_eq!(c.seq, 22);
        assert!(Page::parse(&json!({"history_truncated":true}), "r", "c").is_err());
    }

    #[test]
    fn rolling_windows_pair_without_publishing_old_rows_and_detect_real_gaps() {
        for agent in ["dsh", "opencode"] {
            let page = |ids: &[u64]| {
                let rows = ids
                    .iter()
                    .map(|n| {
                        json!({"type":"AgentMessage","message_id":format!("m{n}"),
                    "at":n,"detail":format!("reply {n}")})
                    })
                    .collect::<Vec<_>>();
                Page::parse(
                    &json!({"agent":agent,"history_truncated":true,"events":rows}),
                    "r",
                    "c",
                )
                .unwrap()
            };
            let mut cursor = page(&[1, 2]).baseline();
            assert_eq!(page(&[1, 2]).next(&mut cursor), Ok(None));
            assert_eq!(page(&[2, 3]).next(&mut cursor), Ok(Some("reply 3".into())));
            assert_eq!(page(&[5, 6]).next(&mut cursor), Err(GAP));
        }
    }

    #[test]
    fn native_echoes_are_suppressed_only_for_matching_delivery_ids() {
        let mut c = Cursor::default();
        c.remember("mine".into());
        c.remember("claude:prompt".into());
        let next=Page::parse(&json!({"agent":"codex","cursor":6,"events":[
            {"seq":1,"type":"UserPromptSubmit","run_id":"r","detail":"hello"},
            {"seq":2,"type":"UserPromptSubmit","run_id":"r","cursor_request_id":"mine","detail":"hello"},
            {"seq":3,"type":"UserPromptSubmit","run_id":"r","claude_prompt_id":"prompt","detail":"hello"},
            {"seq":4,"type":"UserPromptSubmit","run_id":"r","detail":"hello"}
        ],"codex_busy_activity_matches":[{"native_seq":1,"request_id":"mine"}]}),"r","c").unwrap();
        assert_eq!(
            next.next(&mut c),
            Ok(Some("👤 You via Zerus\nhello".into()))
        );
        assert_eq!(c.seq, 4);
        let dsh=Page::parse(&json!({"agent":"dsh","events":[{"source":"dsh_native","at":30,"type":"UserPromptSubmit",
            "dsh_message_id":"m","dsh_request_id":"mine","detail":"hello"}]}),"r","c").unwrap();
        assert_eq!(dsh.next(&mut c), Ok(None));
    }

    #[test]
    fn empty_kimi_stop_reads_only_its_public_wire_final() {
        let p=Page::parse(&json!({"agent":"kimi","cursor":5,"events":[
            {"seq":1,"run_id":"r","type":"TurnStarted","turn_origin":"user","kimi_request_id":"mine","detail":"prompt"},
            {"seq":2,"run_id":"r","type":"Stop","kimi_turn_id":0,"detail":""},
            {"seq":3,"run_id":"r","type":"Stop","kimi_turn_id":1,"detail":""}
        ],"provider_messages":[
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"commentary","kimi_turn_id":0,"detail":"thinking"},
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"final","kimi_turn_id":0,"detail":"answer"},
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"final","kimi_turn_id":1,"agent_id":"child","detail":"private"},
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"final","kimi_turn_id":2,"detail":"unrelated"}
        ]}),"r","c").unwrap();
        let mut c = Cursor::default();
        c.remember("mine".into());
        assert_eq!(p.next(&mut c), Ok(Some("answer".into())));
        assert_eq!(p.next(&mut c), Ok(None));
    }

    #[test]
    fn delayed_kimi_final_survives_restart_without_replaying_an_older_turn() {
        let stop = Page::parse(
            &json!({"agent":"kimi","cursor":12,"events":[
                {"seq":12,"type":"Stop","run_id":"r","kimi_turn_id":8,"detail":""}
            ]}),
            "r",
            "c",
        )
        .unwrap();
        let mut c = Cursor::default();
        assert_eq!(stop.next(&mut c), Ok(None));
        let mut resumed: Cursor = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        let page=Page::parse(&json!({"agent":"kimi","cursor":12,"events":[], "provider_messages":[
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"final","kimi_turn_id":7,"detail":"history"},
            {"type":"AgentMessage","source":"kimi_wire","message_phase":"final","kimi_turn_id":8,"detail":"late answer"}
        ]}),"r","c").unwrap();
        assert_eq!(page.next(&mut resumed), Ok(Some("late answer".to_owned())));
        assert_eq!(page.next(&mut resumed), Ok(None));
        assert_eq!(page.next(&mut stop.baseline()), Ok(None));
    }

    #[test]
    fn attachment_instructions_never_escape_with_or_without_a_receipt() {
        let mut d = json!({"agent":"codex","cursor":1,"events":[{"type":"UserPromptSubmit","seq":1,"run_id":"r",
            "codex_terminal_request_id":"input","message_text":"[Image #1] (Inspect the attached image at \"/home/example/a.png\")"}]});
        let render = |d: &Value| {
            Page::parse(d, "r", "c")
                .unwrap()
                .next(&mut Cursor::default())
                .unwrap()
        };
        assert_eq!(render(&d), None);
        d["attachment_messages"] = json!([{"source":"hgs_delivery","run_id":"r","conversation_id":"c","message_id":"input",
            "detail":"caption","attachments":[{"request_id":"input","index":0}]}]);
        assert_eq!(render(&d), Some("👤 You via Zerus\ncaption".into()));
        d["attachment_messages"][0]["detail"] = json!("");
        let page = Page::parse(&d, "r", "c").unwrap();
        let item = page
            .outgoing(&mut Cursor::default(), None)
            .unwrap()
            .unwrap();
        assert_eq!(item.text, "👤 You via Zerus");
        assert!(matches!(item.files, Some(Files::Receipt { request, .. }) if request == "input"));
        d["attachment_messages"][0]["detail"] = json!("wrong");
        d["attachment_messages"][0]["conversation_id"] = json!("other");
        d["events"][0]["message_text"] = json!("Read the attached file at \"/private/test\"");
        assert_eq!(render(&d), None);
    }
}
