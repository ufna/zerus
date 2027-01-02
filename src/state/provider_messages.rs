//! Native public messages and Claude's recorded thinking from the exact
//! conversation. User bodies hydrate Activity previews without adding rows.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};

mod automation;
mod index;
pub(super) use index::backfill;

// Limit retained text independently from the native attachment envelope.
const LINE_BYTES: usize = 1024 * 1024;

/// The Codex or Claude transcript of the record's exact conversation; None for
/// other agents or a path that does not name the conversation.
fn transcript(record: &Value) -> Option<(&str, &str, PathBuf)> {
    let agent = string(record, "agent");
    let id = string(record, "conversation_id");
    if uuid::Uuid::parse_str(id).is_err() {
        return None;
    }
    if agent == "agy" {
        let path = agy_statusline::normalize_transcript_path(string(record, "transcript"), id)?;
        let matches_id = path
            .components()
            .any(|c| c.as_os_str().to_string_lossy() == id)
            || path
                .file_name()
                .is_some_and(|v| v.to_string_lossy().contains(id));
        return (path.is_absolute() && matches_id && path.is_file()).then_some((agent, id, path));
    }
    if !["codex", "claude", "qwen", "hermes"].contains(&agent) {
        return None;
    }
    let path = PathBuf::from(string(record, "transcript"));
    (path.is_absolute() && path.file_name().is_some_and(|v| v.to_string_lossy().contains(id))).then_some((agent, id, path))
}

/// A fork's own messages begin when it was created. Older ones in its
/// transcript are copies of the history it began from, which its Activity
/// shows from the source session instead (zerus-b4qk).
fn own_since(record: &Value) -> f64 {
    if string(record, "fork_parent_id").is_empty() {
        0.0
    } else {
        record["created"].as_f64().unwrap_or(0.0)
    }
}

/// Only a message with a known time before the fork's creation is a copy.
fn own(message: &Value, since: f64) -> bool {
    !message["at"]
        .as_f64()
        .is_some_and(|at| at > 0.0 && at < since)
}

/// The first line of a transcript, at most 256 KiB; a Codex transcript must
/// name the conversation in its `session_meta`.
pub(super) fn first_line(file: &mut File, agent: &str, id: &str) -> Result<Vec<u8>> {
    let mut first = Vec::new();
    BufReader::new(file.take(256 * 1024)).read_until(b'\n', &mut first).map_err(|e| e.to_string())?;
    if agent == "codex" {
        let meta: Value = serde_json::from_slice(&first).map_err(|e| e.to_string())?;
        if meta["type"] != "session_meta" || meta["payload"]["id"] != id {
            return Err("Conversation transcript identity mismatch".into());
        }
    }
    Ok(first)
}

/// The public messages one transcript line contributes: Claude's thinking and
/// assistant replies of the exact conversation, never private reasoning.
#[cfg(test)]
fn line_messages(agent: &str, id: &str, line: &[u8]) -> Vec<Value> {
    let Ok(event) = serde_json::from_slice::<Value>(line) else {
        return vec![];
    };
    event_messages(agent, id, &event)
}

// Codex also renders an async question as an AgentMessage. Let the inspection
// reconcile it with the question index before publishing it. Otherwise a late
// event frame can append a second copy even after the answer is visible.
fn tail_messages(agent: &str, id: &str, line: &[u8]) -> Vec<Value> {
    let Ok(event) = serde_json::from_slice::<Value>(line) else {
        return vec![];
    };
    let item = &event["payload"]["item"];
    if agent == "codex"
        && event["type"] == "event_msg"
        && event["payload"]["type"] == "item_completed"
        && item["type"] == "AgentMessage"
        && item["delivery"] == "async"
        && !string(item, "id").is_empty()
        && item["questions"].as_array().is_some_and(|q| !q.is_empty())
    {
        return vec![];
    }
    event_messages(agent, id, &event)
}

fn event_messages(agent: &str, id: &str, event: &Value) -> Vec<Value> {
    if matches!(agent, "claude" | "qwen" | "hermes") && !string(event, "sessionId").is_empty() && event["sessionId"] != id {
        return vec![];
    }
    let mut messages = Vec::new();
    if agent == "claude" {
        messages.extend(claude_thinking(event));
    } else if agent == "agy" {
        messages.extend(agy_thinking(event));
    }
    if let Some((message, role)) = search::provider_event(agent, event) {
        if role == "user" {
            let mut body = journal::activity_message_body(
                string(&message, "source"),
                string(&message, "detail"),
                message["at"].as_f64().unwrap_or(0.0),
                string(&message, "message_id"),
            );
            body["conversation_id"] = json!(id);
            if let Some(client) = completed_user_client(agent, id, event) {
                // This same completed UserMessage binds the queue client to
                // the turn reported by UserPromptSubmit in this thread.
                body["codex_activity_turn"] = event["payload"]["turn_id"].clone();
                body["codex_client_id"] = json!(client);
            } else if let Some(client) = message["codex_client_id"].as_str() {
                body["codex_client_id"] = json!(client);
                // Native user_message often has only client_id. Give the Watch
                // event a stable key before its legacy text/time fallback.
                if string(&body, "message_id").is_empty() {
                    body["message_id"] = json!(format!("codex-client:{client}"));
                }
            }
            if agent == "claude"
                && event["sessionId"] == id
                && event
                    .get("promptSource")
                    .is_none_or(|source| source == "typed")
                && receipt_index::claude_prompt_uuid(string(&body, "message_id"))
                && receipt_index::claude_prompt_uuid(string(event, "promptId"))
            {
                body["claude_prompt_id"] = event["promptId"].clone();
            }
            messages.push(body);
        } else {
            messages.push(message);
        }
    }
    messages
}

/// Recent Codex rollouts put the queue client on the completed UserMessage
/// item. Its adjacent response_item has a different ID and cannot prove delivery.
pub(super) fn completed_user_client<'a>(agent: &str, thread: &str, event: &'a Value) -> Option<&'a str> {
    let payload = &event["payload"];
    let item = &payload["item"];
    if agent != "codex" || event["type"] != "event_msg" || payload["type"] != "item_completed"
        || payload["thread_id"] != thread || item["type"] != "UserMessage"
    {
        return None;
    }
    let client = string(item, "client_id");
    [thread, string(payload, "turn_id"), string(item, "id"), client]
        .into_iter()
        .all(|id| uuid::Uuid::parse_str(id).is_ok_and(|u| !u.is_nil() && u.to_string() == id))
        .then_some(client)
}

/// Codex can emit both response_item and event_msg for the same public
/// message. Genuinely repeated later messages stay in the conversation, and
/// Claude's thinking is never a repeat.
fn repeated(recent: &[Value], message: &Value) -> bool {
    if let Some(client) = message.get("codex_client_id") {
        return recent.iter().rev().take(4).any(|row| row.get("codex_client_id") == Some(client));
    }
    // A typed Claude row has its own UUID even when two prompts are equal.
    if message.get("claude_prompt_id").is_some() {
        return recent.iter().rev().take(4).any(|row| {
            row["claude_prompt_id"] == message["claude_prompt_id"]
                && row["message_id"] == message["message_id"]
                && row["detail"] == message["detail"]
        });
    }
    message["type"] != "AgentThinking" && recent.iter().rev().take(4).any(|m| {
        m["type"] == message["type"]
            && (string(m, "message_id").is_empty() || string(message, "message_id").is_empty()
                || m["message_id"] == message["message_id"])
            && m["detail"] == message["detail"]
            && (m["at"].as_f64().unwrap_or(0.0) - message["at"].as_f64().unwrap_or(0.0)).abs() < 3.0
    })
}

pub(super) fn read(record: &Value) -> Result<Vec<Value>> {
    // Subagent-history callers still receive only visible native rows.
    read_activity(record).map(|messages| {
        messages
            .into_iter()
            .filter(|message| message["type"] != "UserMessageBody")
            .collect()
    })
}

fn read_activity(record: &Value) -> Result<Vec<Value>> {
    recent(record, &mut Value::Null).map(|(rows, _, _)| rows)
}

pub(super) fn recent(record: &Value, output: &mut Value) -> Result<(Vec<Value>, bool, bool)> {
    if record["agent"] == "cursor" {
        let text = string(record, "cursor_reply");
        let rows = if record["cursor_busy"] == true && !text.is_empty() {
            vec![json!({"type":"AgentMessage","source":"cursor_acp",
                "message_id":format!("{}:{}", string(record,"run_id"),record["turn_started"]),
                "at":record["last_event_at"],"detail":text,"run_id":record["run_id"],
                "conversation_id":record["conversation_id"]})]
        } else { vec![] };
        return Ok((rows, false, false));
    }
    if string(record, "agent") == "kimi" {
        return kimi_messages::read(record).map(|rows| (rows, false, false));
    }
    let Some((agent, id, path)) = transcript(record) else {
        return Ok((vec![], false, false));
    };
    let mut file = File::open(&path).map_err(|e| e.to_string())?;
    let first = first_line(&mut file, agent, id)?;
    let chain = codex_fork_history::chain(record, &path, &first);
    let fork_history = chain.unavailable || !chain.sources.is_empty();
    let since = if chain.paginated { 0.0 } else { own_since(record) };
    let cache = output.is_object().then(index::directory).flatten();
    let page = index::page(record, &mut file, &first, since, cache.as_deref(), None)?;
    if output.is_object() {
        output["provider_window"] = page.window;
        if !page.automations.is_empty() {
            output["codex_automations"] = Value::Array(page.automations);
        }
    }
    let mut messages = page.messages;
    let mut unavailable = chain.unavailable;
    let mut budget = 8 * 1024 * 1024;
    let mut wire = budget + transcript_media::MAX_WIRE as u64;
    for mut source in chain.sources {
        match inherited_tail(&mut source, &mut budget, &mut wire) {
            Ok((rows, available)) => {
                unavailable |= !available;
                messages.extend(rows);
            }
            Err(_) => unavailable = true,
        }
    }
    messages.sort_by(|a,b|a["at"].as_f64().unwrap_or(0.).total_cmp(&b["at"].as_f64().unwrap_or(0.)));
    // Body candidates have their own bounded window; they do not evict the
    // existing newest hundred assistant messages.
    let (mut bodies, mut replies) = (0, 0);
    messages.reverse();
    messages.retain(|message| {
        let count = if message["type"] == "UserMessageBody" {
            &mut bodies
        } else {
            &mut replies
        };
        *count += 1;
        *count <= 100
    });
    messages.reverse();
    Ok((messages, unavailable, fork_history))
}

fn inherited_tail(
    source: &mut codex_fork_history::Source,
    budget: &mut u64,
    wire: &mut u64,
) -> Result<(Vec<Value>, bool)> {
    use codex_fork_history::{End, NOTICE};
    if *budget == 0 || *wire == 0 {
        return Ok((Vec::new(), false));
    }
    let start = match source.end {
        End::Bytes(_) => source.len.saturating_sub(*budget),
        End::Rows(_) => 0,
    };
    let min = source.len.saturating_sub(*wire);
    let begin = transcript_media::line_start(&mut source.file, start, min, || Ok(()))
        .map_err(|_| NOTICE)?;
    let mut offset = begin.unwrap_or(start);
    let mut file = source.file.try_clone().map_err(|_| NOTICE)?;
    file.seek(SeekFrom::Start(offset)).map_err(|_| NOTICE)?;
    let mut reader = BufReader::new(file.take((*wire).min(source.len - offset)));
    if begin.is_none() {
        let n = reader.skip_until(b'\n').map_err(|_| NOTICE)? as u64;
        *wire -= n;
        *budget = budget.saturating_sub(n);
        offset += n;
    }
    let mut rows = Vec::new();
    let mut remaining = match source.end {
        End::Rows(end) => end,
        End::Bytes(_) => u64::MAX,
    };
    while remaining > 0 && *budget > 0 && *wire > 0 && offset < source.len {
        let record = transcript_media::read_row(&mut reader, LINE_BYTES, *wire as usize)
            .map_err(|_| NOTICE)?;
        *wire -= record.wire as u64;
        let size = record.body.as_ref().map_or(record.wire, Vec::len) as u64;
        if !record.complete || size > *budget {
            *budget = 0;
            break;
        }
        *budget -= size;
        let position = offset;
        offset += record.wire as u64;
        remaining -= 1;
        let Some(line) = record.body else { continue };
        let Ok(value) = serde_json::from_slice(&line) else {
            continue;
        };
        if let Some((mut row, _)) = search::provider_event("codex", &value) {
            if !repeated(&rows, &row) {
                source.mark(&mut row, position);
                rows.push(row);
            }
        }
    }
    Ok((
        rows,
        match source.end {
            End::Rows(_) => remaining == 0,
            End::Bytes(_) => offset == source.len,
        },
    ))
}

/// What a [`Tail`] read found.
#[derive(Debug, PartialEq)]
pub(crate) enum TailRead {
    /// Public messages written since the previous read, oldest first.
    Messages(Vec<Value>),
    /// The transcript was replaced, rewritten, shortened or fell too far
    /// behind; a reader re-reads the messages whole.
    Ended,
}

/// Follows one Codex or Claude transcript from where it ended when opened and
/// yields the public messages written since, as `read` projects them. The
/// file is identified by device, inode and a hash of its first line; reads
/// continue from an offset and finish a line split across reads.
pub(crate) struct Tail {
    agent: String,
    conversation: String,
    path: PathBuf,
    identity: (u64, u64),
    head: [u8; 32],
    offset: u64,
    partial: transcript_media::Row,
    // The bytes up to the next newline belong to a line read only in part.
    skipping: bool,
    recent: Vec<Value>,
    since: f64,
}

impl Tail {
    /// A transcript yields what each read finds after this many bytes at most.
    pub(crate) const READ_BYTES: usize = 2 * 1024 * 1024;
    /// Further behind than this, a tail ends rather than catch up.
    const BEHIND_BYTES: u64 = transcript_media::MAX_WIRE as u64;

    /// A tail at the transcript's current end; None for other agents, a path
    /// that does not name the conversation, or a transcript that is not there.
    pub(crate) fn open(record: &Value) -> Option<Tail> {
        let (agent, id, path) = transcript(record)?;
        let identity = crate::platform::file_identity(&path)?;
        let mut file = File::open(&path).ok()?;
        let first = first_line(&mut file, agent, id).ok()?;
        let head: [u8; 32] = Sha256::digest(&first).into();
        let paginated = agent == "codex" && serde_json::from_slice(&first)
            .is_ok_and(|header| codex_fork_history::paginated(&header));
        let offset = file.metadata().ok()?.len();
        // Opened during a write, the rest of that line is skipped.
        let mut last = [0u8; 1];
        let skipping = offset > 0
            && file.seek(SeekFrom::Start(offset - 1)).is_ok()
            && file.read_exact(&mut last).is_ok()
            && last[0] != b'\n';
        Some(Tail {
            agent: agent.to_owned(),
            conversation: id.to_owned(),
            path,
            identity: (identity.device, identity.inode),
            head,
            offset,
            partial: transcript_media::Row::default(),
            skipping,
            recent: Vec::new(),
            since: if paginated { 0.0 } else { own_since(record) },
        })
    }

    pub(crate) fn conversation(&self) -> &str {
        &self.conversation
    }

    /// Messages written since the previous read, from at most `READ_BYTES`.
    pub(crate) fn read(&mut self) -> TailRead {
        let Some(identity) = crate::platform::file_identity(&self.path) else {
            return TailRead::Ended;
        };
        let Ok(mut file) = File::open(&self.path) else {
            return TailRead::Ended;
        };
        let Ok(len) = file.metadata().map(|meta| meta.len()) else {
            return TailRead::Ended;
        };
        if (identity.device, identity.inode) != self.identity || len < self.offset || len - self.offset > Self::BEHIND_BYTES {
            return TailRead::Ended;
        }
        if len == self.offset {
            return TailRead::Messages(vec![]);
        }
        let same = first_line(&mut file, &self.agent, &self.conversation)
            .is_ok_and(|first| <[u8; 32]>::from(Sha256::digest(first)) == self.head);
        if !same || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return TailRead::Ended;
        }
        let mut bytes = Vec::new();
        let wanted = (len - self.offset).min(Self::READ_BYTES as u64);
        if (&mut file).take(wanted).read_to_end(&mut bytes).is_err() {
            return TailRead::Ended;
        }
        self.offset += bytes.len() as u64;
        let mut messages = Vec::new();
        let mut rest = bytes.as_slice();
        while let Some(end) = rest.iter().position(|b| *b == b'\n') {
            let (piece, after) = rest.split_at(end + 1);
            rest = after;
            if std::mem::take(&mut self.skipping) {
                continue;
            }
            let mut row = std::mem::take(&mut self.partial);
            row.feed(piece, true, LINE_BYTES);
            if let Some((line, _)) = row.finish() {
                for mut message in tail_messages(&self.agent, &self.conversation, &line) {
                    message["transcript_end"] = json!(self.offset - rest.len() as u64);
                    if own(&message, self.since) && !repeated(&self.recent, &message) {
                        self.recent.push(message.clone());
                        messages.push(message);
                    }
                }
            }
        }
        if self.recent.len() > 4 {
            self.recent.drain(..self.recent.len() - 4);
        }
        if !self.skipping {
            self.partial.feed(rest, false, LINE_BYTES);
        }
        TailRead::Messages(messages)
    }
}

// Claude records some terminal-visible progress in thinking blocks. Keep it
// separate from replies; signatures and redacted blocks are never UI content.
fn claude_thinking(event: &Value) -> Option<Value> {
    if event["type"] != "assistant"
        || event["message"]["role"] != "assistant"
        || event["isMeta"] == true
        || event["isSidechain"] == true
        || event["isCompactSummary"] == true
        || matches!(string(&event["origin"], "kind"), "task-notification" | "peer")
    {
        return None;
    }
    let text = event["message"]["content"]
        .as_array()?
        .iter()
        .filter(|part| part["type"] == "thinking")
        .filter_map(|part| part["thinking"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let detail = journal::clipped(&Value::String(text), 32_000);
    if detail.trim().is_empty() {
        return None;
    }
    let mut message = json!({"type":"AgentThinking","source":"claude_transcript",
        "at":search::timestamp(&event["timestamp"]),
        "message_id":format!("{}:thinking",string(event,"uuid")),"agent_id":"",
        "detail":detail});
    // Expose only the native display hint. Progress never creates a reply.
    if event["thinkingDisplay"] == "updates" {
        message["display"] = json!("updates");
    }
    Some(message)
}

fn agy_thinking(event: &Value) -> Option<Value> {
    if string(event, "source") != "MODEL" || string(event, "type") != "PLANNER_RESPONSE" {
        return None;
    }
    let text = string(event, "thinking").trim();
    if text.is_empty() {
        return None;
    }
    let step = event["step_index"]
        .as_u64()
        .map(|n| format!("agy-step-{n}:thinking"))
        .unwrap_or_default();
    let at = search::timestamp(&event["created_at"]);
    Some(json!({
        "type": "AgentThinking",
        "source": "agy_transcript",
        "at": if at > 0.0 && at.fract() == 0.0 { at + 0.90 } else { at },
        "message_id": step,
        "agent_id": "",
        "detail": journal::clipped(&json!(text), 32_000),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    /// zerus-b4qk: a fork's transcript lines dated before the fork was
    /// created are copies of its source's history, which Activity shows from
    /// the source; the fork's own lines, and every line of a non-fork, stay.
    #[test]
    fn a_forks_copied_history_is_not_shown_again() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("{id}.jsonl"));
        let line = |uuid: &str, at: &str, text: &str| {
            json!({"type":"assistant","uuid":uuid,"timestamp":at,"sessionId":id,
                "message":{"role":"assistant","content":[{"type":"text","text":text}]}})
            .to_string()
                + "\n"
        };
        fs::write(
            &path,
            line("old", "2026-10-04T12:00:00Z", "Copied from the source.")
                + &line("new", "2026-10-04T12:10:00Z", "The fork's own reply."),
        )
        .unwrap();
        let created = search::timestamp(&json!("2026-10-04T12:05:00Z"));
        let shown = |record: &Value| {
            read(record)
                .unwrap()
                .iter()
                .map(|m| m["detail"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let fork = json!({"agent":"claude","conversation_id":id,"transcript":path,"fork_parent_id":"source","created":created});
        assert_eq!(shown(&fork), ["The fork's own reply."]);
        let mut plain = fork.clone();
        plain.as_object_mut().unwrap().remove("fork_parent_id");
        assert_eq!(
            shown(&plain),
            ["Copied from the source.", "The fork's own reply."]
        );
        // A followed fork skips a copy written after it opened, too.
        use std::io::Write;
        let mut tail = Tail::open(&fork).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(
                (line("late-copy", "2026-10-04T11:00:00Z", "A late copy.")
                    + &line("later", "2026-10-04T12:20:00Z", "Later own."))
                    .as_bytes(),
            )
            .unwrap();
        let TailRead::Messages(messages) = tail.read() else {
            panic!("tail ended")
        };
        assert_eq!(
            messages
                .iter()
                .map(|m| m["detail"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["Later own."]
        );
    }
    #[test]
    fn completed_codex_user_item_binds_a_queue_client_only_to_its_original_thread() {
        let id = uuid::Uuid::new_v4().to_string();
        let client = uuid::Uuid::new_v4().to_string();
        let item = uuid::Uuid::new_v4().to_string();
        let event = json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":id,
            "turn_id":uuid::Uuid::new_v4().to_string(),"completed_at_ms":1780000000000u64,
            "item":{"type":"UserMessage","id":item,"client_id":client,
                    "content":[{"type":"text","text":"queued once"}]}}});
        let body = |event: &Value| line_messages("codex", &id, event.to_string().as_bytes()).remove(0);
        let original = body(&event);
        assert_eq!(original["message_id"], item);
        assert_eq!(original["codex_client_id"], client);
        assert_eq!(original["codex_activity_turn"], event["payload"]["turn_id"]);
        for (field, value) in [
            ("/payload/thread_id", json!(uuid::Uuid::new_v4().to_string())),
            ("/payload/turn_id", Value::Null),
            ("/payload/item/client_id", json!(uuid::Uuid::nil().to_string())),
            ("/payload/item/client_id", json!("unknown")),
        ] {
            let mut wrong = event.clone();
            *wrong.pointer_mut(field).unwrap() = value;
            let unbound = body(&wrong);
            assert!(unbound.get("codex_client_id").is_none());
            assert!(unbound.get("codex_activity_turn").is_none());
        }
    }

    #[test]
    fn public_progress_and_claude_thinking_keep_separate_roles_without_private_payloads() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("rollout-{id}.jsonl"));
        let at = "2026-10-04T12:00:00Z";
        let rows = [
            json!({"type":"session_meta","payload":{"id":id}}),
            json!({"type":"response_item","timestamp":at,"payload":{"type":"message","role":"assistant","channel":"commentary","content":[{"type":"output_text","text":"Checking the deployment."}]}}),
            json!({"type":"event_msg","timestamp":at,"payload":{"type":"agent_message","message":"Checking the deployment."}}),
            json!({"type":"response_item","timestamp":at,"payload":{"type":"message","role":"assistant","channel":"analysis","content":[{"type":"output_text","text":"PRIVATE_REASONING"}]}}),
            json!({"type":"event_msg","timestamp":at,"payload":{"type":"agent_message","phase":"analysis","message":"PRIVATE_REASONING"}}),
        ];
        fs::write(
            &path,
            rows.iter()
                .map(|v| v.to_string() + "\n")
                .collect::<String>(),
        )
        .unwrap();
        let record = json!({"agent":"codex","conversation_id":id,"transcript":path});
        let messages = read(&record).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["detail"], "Checking the deployment.");
        assert_eq!(messages[0]["message_phase"], "commentary");
        let native = [
            json!({"type":"session_meta","payload":{"id":id}}),
            json!({"type":"event_msg","timestamp":at,"payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"progress","phase":"commentary","content":[{"type":"text","text":"Progress from current Codex."}]}}}),
            json!({"type":"response_item","timestamp":at,"payload":{"type":"message","id":"progress","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Progress from current Codex."}]}}),
            json!({"type":"response_item","timestamp":at,"payload":{"type":"message","role":"assistant","phase":"analysis","content":[{"type":"output_text","text":"PRIVATE_REASONING"}]}}),
            json!({"type":"response_item","timestamp":"2026-10-04T12:00:10Z","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Progress from current Codex."}]}}),
        ];
        fs::write(&path,native.iter().map(|v|v.to_string()+"\n").collect::<String>()).unwrap();
        let messages=read(&record).unwrap();
        assert_eq!(messages.len(),2);
        assert_eq!(messages[0]["message_id"],"progress");
        assert_eq!(messages[0]["message_phase"],"commentary");
        assert_eq!(messages[1]["message_phase"],"commentary");
        assert_eq!(messages[0]["detail"],messages[1]["detail"]);
        fs::write(
            &path,
            json!({"type":"session_meta","payload":{"id":"wrong"}}).to_string() + "\n",
        )
        .unwrap();
        assert!(read(&record).is_err());
        let claude = json!({"type":"assistant","uuid":"msg-one","timestamp":at,"sessionId":id,"message":{"role":"assistant","content":[{"type":"text","text":"Still working."},{"type":"thinking","thinking":"Read all 24 pages.","signature":"PRIVATE_SIGNATURE"},{"type":"redacted_thinking","data":"REDACTED"}]}});
        let mut other = claude.clone();
        other["sessionId"] = json!("another-conversation");
        fs::write(&path, claude.to_string() + "\n" + &other.to_string() + "\n").unwrap();
        let messages =
            read(&json!({"agent":"claude","conversation_id":id,"transcript":path})).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["type"], "AgentThinking");
        assert_eq!(messages[0]["detail"], "Read all 24 pages.");
        assert!(messages[0].get("display").is_none());
        assert_eq!(messages[1]["type"], "AgentMessage");
        assert_eq!(messages[1]["detail"], "Still working.");
        assert_ne!(messages[0]["message_id"], messages[1]["message_id"]);
        assert!(!serde_json::to_string(&messages)
            .unwrap()
            .contains("PRIVATE_SIGNATURE"));
        assert!(!serde_json::to_string(&messages)
            .unwrap()
            .contains("REDACTED"));
        // A block Claude Code shows in its terminal as an update.
        let mut shown = claude.clone();
        shown["thinkingDisplay"] = json!("updates");
        fs::write(&path, shown.to_string() + "\n").unwrap();
        let messages =
            read(&json!({"agent":"claude","conversation_id":id,"transcript":path})).unwrap();
        assert_eq!(messages[0]["type"], "AgentThinking");
        assert_eq!(messages[0]["display"], "updates");
        assert_eq!(messages[1]["type"], "AgentMessage");
        assert!(messages[1].get("display").is_none());
        assert_eq!(messages[0]["detail"], "Read all 24 pages.");
        assert_eq!(messages[0]["message_id"], "msg-one:thinking");
        for flag in ["isMeta", "isSidechain", "isCompactSummary"] {
            let mut hidden = shown.clone();
            hidden[flag] = json!(true);
            assert!(claude_thinking(&hidden).is_none());
        }
        for kind in ["task-notification", "peer"] {
            let mut hidden = shown.clone();
            hidden["origin"] = json!({"kind":kind});
            assert!(claude_thinking(&hidden).is_none());
        }
        shown["message"]["content"][1]["thinking"] = json!(" \n\x1b[0m");
        assert!(claude_thinking(&shown).is_none());
    }

    fn append(path: &Path, text: &str) {
        use std::io::Write;
        fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn codex(text: &str, phase: &str) -> String {
        json!({"type":"response_item","timestamp":"2026-10-04T12:00:00Z","payload":{"type":"message","role":"assistant","phase":phase,
            "content":[{"type":"output_text","text":text}]}}).to_string() + "\n"
    }

    fn details(read: TailRead) -> Vec<String> {
        match read {
            TailRead::Messages(messages) => messages.iter().map(|m| m["detail"].as_str().unwrap().to_owned()).collect(),
            TailRead::Ended => panic!("the tail ended"),
        }
    }

    #[test]
    fn live_tail_defers_only_structured_codex_questions_to_inspection() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("rollout-{id}.jsonl"));
        fs::write(
            &path,
            json!({"type":"session_meta","payload":{"id":id}}).to_string() + "\n",
        )
        .unwrap();
        let record = json!({"agent":"codex","conversation_id":id,"transcript":path});
        let mut tail = Tail::open(&record).unwrap();
        let completed = |key: &str, questions: Value| {
            json!({
            "type":"event_msg","payload":{"type":"item_completed","thread_id":id,
                "item":{"type":"AgentMessage","id":key,"phase":"final_answer","delivery":"async",
                    "questions":questions,"content":[{"type":"Text","text":"Which option?"}]}}
        }).to_string() + "\n"
        };
        append(
            &path,
            &completed("call_one", json!([{"title":"Which option?"}])),
        );
        assert!(details(tail.read()).is_empty());
        // Without a matching question index entry the snapshot still has the public text.
        assert_eq!(read(&record).unwrap()[0]["message_id"], "call_one");
        append(&path, &completed("msg_two", json!([])));
        assert_eq!(details(tail.read()), ["Which option?"]);
    }

    #[test]
    fn a_tail_yields_public_messages_written_after_it_opened_across_split_lines() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("rollout-{id}.jsonl"));
        fs::write(&path, json!({"type":"session_meta","payload":{"id":id}}).to_string() + "\n" + &codex("Before the tail.", "commentary")).unwrap();
        let record = json!({"agent":"codex","conversation_id":id,"transcript":path});
        let mut tail = Tail::open(&record).unwrap();
        assert_eq!(tail.conversation(), id);
        assert!(details(tail.read()).is_empty());
        // The same message as a response item and an event: one message.
        let event = json!({"type":"event_msg","timestamp":"2026-10-04T12:00:01Z","payload":{"type":"agent_message","message":"Checking the deployment."}});
        append(&path, &(codex("Checking the deployment.", "commentary") + &event.to_string() + "\n" + &codex("PRIVATE_REASONING", "analysis")));
        let messages = match tail.read() { TailRead::Messages(messages) => messages, TailRead::Ended => panic!() };
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["detail"], "Checking the deployment.");
        assert_eq!(messages[0]["message_phase"], "commentary");
        assert_eq!(messages, read(&record).unwrap()[1..].to_vec());
        // A line written in two parts is read once it ends.
        let line = codex("Split across writes.", "commentary");
        let (first, second) = line.split_at(20);
        append(&path, first);
        assert!(details(tail.read()).is_empty());
        append(&path, second);
        assert_eq!(details(tail.read()), ["Split across writes."]);
        // An oversized line is skipped whole, even read in parts.
        append(&path, &(codex(&"x".repeat(LINE_BYTES + 10), "commentary") + &codex("After the large line.", "commentary")));
        let mut found = Vec::new();
        for _ in 0..4 {
            found.extend(details(tail.read()));
        }
        assert_eq!(found, ["After the large line."]);
        assert!(!serde_json::to_string(&read(&record).unwrap()).unwrap().contains("PRIVATE_REASONING"));
    }

    #[test]
    fn a_tail_opened_during_a_write_skips_that_line_and_ends_when_the_file_changes() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("{id}.jsonl"));
        let message = |uuid: &str, text: &str, session: &str| json!({"type":"assistant","uuid":uuid,"timestamp":"2026-10-04T12:00:00Z","sessionId":session,
            "message":{"role":"assistant","content":[{"type":"thinking","thinking":format!("{text} (thinking)")},{"type":"text","text":text}]}}).to_string() + "\n";
        let partial = message("half", "Written in part.", &id);
        fs::write(&path, message("first", "First.", &id) + &partial[..30]).unwrap();
        let record = json!({"agent":"claude","conversation_id":id,"transcript":path});
        let mut tail = Tail::open(&record).unwrap();
        append(&path, &(partial[30..].to_owned() + &message("other", "Another conversation.", "elsewhere") + &message("next", "Next.", &id)));
        let messages = match tail.read() { TailRead::Messages(messages) => messages, TailRead::Ended => panic!() };
        assert_eq!(messages.iter().map(|m| (m["type"].as_str().unwrap(), m["detail"].as_str().unwrap())).collect::<Vec<_>>(),
                   [("AgentThinking", "Next. (thinking)"), ("AgentMessage", "Next.")]);
        assert_eq!(messages[1]["message_id"], "next");
        // A first line rewritten in place is another transcript.
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replacen("First.", "Fixed.", 1) + &message("later", "Later.", &id)).unwrap();
        assert_eq!(tail.read(), TailRead::Ended);
        // So is a shortened or replaced file.
        let mut tail = Tail::open(&record).unwrap();
        fs::write(&path, message("first", "First.", &id)).unwrap();
        assert_eq!(tail.read(), TailRead::Ended);
        let mut tail = Tail::open(&record).unwrap();
        let replacement = temp.path().join("replacement");
        fs::write(&replacement, fs::read(&path).unwrap()).unwrap();
        append(&replacement, &message("swapped", "Swapped.", &id));
        fs::rename(&replacement, &path).unwrap();
        assert_eq!(tail.read(), TailRead::Ended);
        // Only Codex and Claude transcripts of the exact conversation are followed.
        assert!(Tail::open(&json!({"agent":"kimi","conversation_id":id,"transcript":path})).is_none());
        assert!(Tail::open(&json!({"agent":"claude","conversation_id":uuid::Uuid::new_v4().to_string(),"transcript":path})).is_none());
        assert!(Tail::open(&json!({"agent":"claude","conversation_id":id,"transcript":temp.path().join(format!("{id}-missing.jsonl"))})).is_none());
    }
}

#[cfg(test)]
mod full_own_message {
    use super::*;
    #[test]
    fn a_large_image_preserves_distinct_bodies_with_the_same_preview() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("rollout-{id}.jsonl"));
        let prefix = "Common instructions. "
            .repeat(70)
            .chars()
            .take(1200)
            .collect::<String>();
        let a = prefix.clone() + " KEEP the file";
        let b = prefix + " DELETE the file";
        let old = json!({"type":"response_item","timestamp":100.0,"payload":{"type":"message","role":"user",
            "content":[{"type":"input_text","text":a},{"type":"input_image","image_url":"x".repeat(LINE_BYTES)}]}});
        let new = json!({"type":"response_item","timestamp":105.0,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":b}]}});
        std::fs::write(
            &path,
            json!({"type":"session_meta","payload":{"id":id}}).to_string()
                + "\n"
                + &old.to_string()
                + "\n"
                + &new.to_string()
                + "\n",
        )
        .unwrap();
        let shown = read_activity(&json!({"agent":"codex","conversation_id":id,"transcript":path}))
            .unwrap();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0]["detail"], a);
        assert_eq!(shown[1]["detail"], b);
    }

    #[test]
    fn native_codex_and_claude_user_text_is_available_for_activity_hydration() {
        let text = "before ".repeat(170)
            + "[Image #1] (Inspect the attached image at \"/example/image.png\") AFTER IMAGE";
        let codex = json!({"type":"response_item","timestamp":100.0,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}});
        let claude = json!({"type":"user","sessionId":"cid","timestamp":100.0,"uuid":"user-1","message":{"role":"user","content":[{"type":"text","text":text}]}});
        for (agent, row) in [("codex", codex), ("claude", claude)] {
            let messages = line_messages(agent, "cid", row.to_string().as_bytes());
            assert_eq!(messages.len(), 1, "{agent}");
            assert_eq!(messages[0]["detail"], text);
            assert_eq!(messages[0]["type"], "UserMessageBody");
        }
    }

    #[test]
    fn typed_claude_bodies_keep_distinct_prompt_ids_for_equal_sends() {
        let id = uuid::Uuid::new_v4().to_string();
        let first_prompt = uuid::Uuid::new_v4().to_string();
        let other_prompt = uuid::Uuid::new_v4().to_string();
        let first = json!({"type":"user","sessionId":id,"timestamp":100.0,"promptSource":"typed",
            "uuid":uuid::Uuid::new_v4(), "promptId": first_prompt,
            "message":{"role":"user","content":[{"type":"text","text":"same"}]}});
        let mut other = first.clone();
        other["uuid"] = json!(uuid::Uuid::new_v4());
        other["promptId"] = json!(other_prompt);
        let body = |row: &Value| line_messages("claude", &id, row.to_string().as_bytes()).remove(0);
        let first_body = body(&first);
        let other_body = body(&other);
        assert_eq!(first_body["claude_prompt_id"], first_prompt);
        assert_eq!(first_body["message_id"], first["uuid"]);
        assert_eq!(other_body["claude_prompt_id"], other_prompt);
        assert!(!repeated(std::slice::from_ref(&first_body), &other_body));
        assert!(repeated(std::slice::from_ref(&first_body), &first_body));
        other["promptSource"] = json!("queued");
        assert!(body(&other)["claude_prompt_id"].is_null());
    }

    #[test]
    fn handwritten_native_user_rows_keep_scope_and_explicit_body_limits() {
        let text = "x".repeat(40000);
        let claude = json!({"type":"user","sessionId":"cid","timestamp":100.0,"uuid":"user-1","message":{"role":"user","content":[{"type":"text","text":text}]}});
        let shown = line_messages("claude", "cid", claude.to_string().as_bytes());
        assert_eq!(shown[0]["detail"].as_str().unwrap().chars().count(), 32001);
        assert_eq!(shown[0]["message_text_truncated"], true);
        assert!(line_messages("claude", "foreign", claude.to_string().as_bytes()).is_empty());
        for hidden in [
            json!({"isMeta":true}),
            json!({"isSidechain":true}),
            json!({"isCompactSummary":true}),
        ] {
            let mut row = claude.clone();
            row.as_object_mut()
                .unwrap()
                .extend(hidden.as_object().unwrap().clone());
            assert!(line_messages("claude", "cid", row.to_string().as_bytes()).is_empty());
        }
    }

    #[test]
    fn handwritten_native_body_rows_do_not_replace_subagent_rows_or_evict_replies() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("rollout-{id}.jsonl"));
        let mut lines = json!({"type":"session_meta","payload":{"id":id}}).to_string() + "\n";
        for index in 0..120 {
            for role in ["user", "assistant"] {
                lines.push_str(&(json!({"type":"response_item","timestamp":100.0+index as f64*10.0,"payload":{"type":"message","role":role,
                    "content":[{"type":if role=="user" {"input_text"} else {"output_text"},"text":format!("{role} {index}")}]}}).to_string()+"\n"));
            }
        }
        std::fs::write(&path, lines).unwrap();
        let record = json!({"agent":"codex","conversation_id":id,"transcript":path});
        let visible = read(&record).unwrap();
        assert_eq!(visible.len(), 100);
        assert!(visible
            .iter()
            .all(|message| message["type"] == "AgentMessage"));
        let activity = read_activity(&record).unwrap();
        assert_eq!(activity.len(), 200);
        assert_eq!(
            activity
                .iter()
                .filter(|message| message["type"] == "UserMessageBody")
                .count(),
            100
        );
    }
}
