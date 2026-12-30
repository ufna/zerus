//! Recent Activity is a window of messages, independent of the size of tool results.
//! Only locations and fingerprints are cached. Even on a cache hit, read from
//! the original descriptor and apply the same visibility rules as the live tail.
use super::*;
use crate::platform::FileIdentity;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::time::Instant;

const PAGE: u64 = 8 * 1024 * 1024;
const CACHE_BYTES: u64 = 128 * 1024;
// A single native message can have several representations. Bound candidates
// before deduplication, independently for body hydration and visible replies.
const CANDIDATES: usize = 300;
const RAW_BYTES: u64 = 4 * 1024 * 1024;
// Recorded jobs have their own budget. They never evict a message or cause a
// longer history scan when both ordinary message windows are already full.
const JOBS: usize = 32;
const JOB_BYTES: u64 = 512 * 1024;
const MAX_GAPS: usize = 8;

#[derive(Serialize, Deserialize)]
struct Hit {
    end: u64,
    len: u32,
    // Relative offsets only. A cache hit re-reads the public slices on the
    // verified descriptor, and authenticates the same projected line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    spans: Vec<Range<u64>>,
    body: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    job: bool,
    digest: String,
}

impl Hit {
    fn size(&self) -> Option<u64> {
        let wire = u64::from(self.len);
        if wire == 0 || wire > transcript_media::MAX_WIRE as u64 {
            return None;
        }
        if self.spans.is_empty() {
            return (wire <= LINE_BYTES as u64).then_some(wire);
        }
        if self.spans.len() > 256
            || self.spans.first()?.start != 0
            || self.spans.last()?.end != wire
        {
            return None;
        }
        let mut size = self.spans.len() as u64 - 1;
        let mut prev = 0;
        for span in &self.spans {
            if span.start < prev || span.end <= span.start || span.end > wire {
                return None;
            }
            size += span.end - span.start;
            prev = span.end;
        }
        (size <= LINE_BYTES as u64).then_some(size)
    }

    fn line(&self, file: &mut File) -> Option<Vec<u8>> {
        let start = self.end.checked_sub(u64::from(self.len))?;
        let mut line = Vec::with_capacity(self.size()? as usize);
        let prefix = usize::from(start > 0);
        let whole = 0..u64::from(self.len);
        let parts = if self.spans.is_empty() {
            std::slice::from_ref(&whole)
        } else {
            &self.spans
        };
        for (i, span) in parts.iter().enumerate() {
            if i > 0 {
                line.push(b' ');
            }
            let extra = if i == 0 { prefix } else { 0 };
            let bytes = read_at(
                file,
                start + span.start - extra as u64,
                (span.end - span.start) as usize + extra,
            )
            .ok()?;
            if extra != 0 && bytes[0] != b'\n' {
                return None;
            }
            line.extend_from_slice(&bytes[extra..]);
        }
        (line.ends_with(b"\n") && hash(&line) == self.digest).then_some(line)
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    source: String,
    generation: uuid::Uuid,
    modified: (i64, i64),
    size: u64,
    edge: String,
    // Each gap owns line endings in (start, end], not arbitrary line fragments.
    gaps: Vec<Range<u64>>,
    hits: Vec<Hit>,
}

pub(super) struct Page {
    pub(super) messages: Vec<Value>,
    pub(super) automations: Vec<Value>,
    pub(super) window: Value,
}

#[derive(Default)]
struct Projection {
    messages: Vec<Value>,
    automations: Vec<Value>,
}

pub(super) fn directory() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(existing_absolute_root().ok()?.join("activity-offsets-v1"))
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_at(file: &mut File, start: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn edge(file: &mut File, end: u64) -> io::Result<String> {
    let len = end.min(4096);
    Ok(hash(&read_at(file, end - len, len as usize)?))
}

struct Source<'a> {
    agent: &'a str,
    id: &'a str,
    since: f64,
}

impl Source<'_> {
    fn decode(&self, bytes: &[u8]) -> (Vec<Value>, Option<Value>) {
        let Ok(event) = serde_json::from_slice::<Value>(bytes) else {
            return Default::default();
        };
        if self.agent == "codex" && bytes.len() <= 64 * 1024 {
            if let Some(task) = automation::snapshot(&event, self.id, self.since) {
                return (vec![], Some(task));
            }
        }
        let mut messages = event_messages(self.agent, self.id, &event);
        messages.retain(|m| own(m, self.since));
        (messages, None)
    }
}

/// Some Codex rollouts put the client ID on a separate user_message
/// immediately after the user response_item. Only the exact queue-start
/// sequence binds this pair to a hook. Never search backwards for similar text.
fn queue_turn(file: &mut File, response_start: u64) -> Option<Value> {
    // Two small records before an already verified index hit. A partial
    // header leaves the client ID usable without asserting a turn.
    let start = response_start.saturating_sub(4096);
    let bytes = read_at(file, start, (response_start - start) as usize).ok()?;
    let mut lines = bytes.strip_suffix(b"\n")?.rsplit(|b| *b == b'\n');
    let context: Value = serde_json::from_slice(lines.next()?).ok()?;
    let started: Value = serde_json::from_slice(lines.next()?).ok()?;
    lines.next()?; // Both records start at a line boundary after session_meta.
    let payload = &started["payload"];
    let turn = string(payload, "turn_id");
    (started["type"] == "event_msg"
        && payload["type"] == "task_started"
        && payload["turn_attribution"]["turn_trigger"] == "queue"
        && session_id::canonical(turn)
        && turn != uuid::Uuid::nil().to_string()
        && context["type"] == "turn_context"
        && context["payload"]["turn_id"] == turn)
        .then(|| json!(turn))
}

impl Index {
    fn valid(&self, file: &mut File, source: &str, size: u64, modified: (i64, i64)) -> bool {
        self.source == source
            && self.size <= size
            && (self.size < size || self.modified == modified)
            && self.gaps.len() <= MAX_GAPS
            && self
                .gaps
                .iter()
                .all(|gap| gap.start < gap.end && gap.end <= self.size)
            && self.gaps.windows(2).all(|pair| pair[0].end < pair[1].start)
            && self.hits.len() <= 2 * CANDIDATES + JOBS
            && self
                .hits
                .iter()
                .all(|h| h.end <= self.size && h.end >= u64::from(h.len) && h.size().is_some())
            && self.hits.windows(2).all(|pair| pair[0].end < pair[1].end)
            && edge(file, self.size).is_ok_and(|digest| digest == self.edge)
    }

    fn extend(&mut self, size: u64) {
        if self.size == size {
            return;
        }
        if let Some(last) = self.gaps.last_mut().filter(|g| g.end == self.size) {
            last.end = size;
        } else {
            self.gaps.push(self.size..size);
        }
        if self.gaps.len() > MAX_GAPS {
            // Many bursts without a chance to backfill. Revisit the oldest
            // interval without discarding its already verified messages.
            self.gaps[1].start = self.gaps[0].start;
            self.gaps.remove(0);
        }
        self.size = size;
    }

    fn compact(&mut self) {
        self.hits.sort_unstable_by_key(|hit| hit.end);
        self.hits.dedup_by_key(|hit| hit.end);
        self.hits.reverse();
        let mut counts = [0; 3];
        let mut bytes = [0; 3];
        self.hits.retain(|hit| {
            let i = if hit.job { 2 } else { usize::from(hit.body) };
            counts[i] += 1;
            bytes[i] += hit.size().unwrap_or(RAW_BYTES + 1);
            counts[i] <= [CANDIDATES, CANDIDATES, JOBS][i]
                && bytes[i] <= [RAW_BYTES, RAW_BYTES, JOB_BYTES][i]
        });
        self.hits.reverse();
    }

    /// The newest gap first. Include up to one line of left context only
    /// when the boundary splits a line. EOF without LF remains uncommitted.
    fn advance(&mut self, file: &mut File, source: &Source) -> io::Result<()> {
        let Some(gap) = self.gaps.last() else {
            return Ok(());
        };
        let hi = gap.end;
        let lo = gap.start.max(hi.saturating_sub(PAGE));
        let min = lo.saturating_sub(transcript_media::MAX_WIRE as u64);
        let begin = transcript_media::line_start(file, lo, min, || Ok(()))?;
        let mut pos = begin.unwrap_or(lo);
        // No other line can end between the recovered boundary and lo.
        let next = gap.start.max(pos);
        file.seek(SeekFrom::Start(pos))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file.take(hi - pos));
        if begin.is_none() {
            pos += reader.skip_until(b'\n')? as u64;
        }
        while pos < hi {
            let record =
                transcript_media::read_row(&mut reader, LINE_BYTES, transcript_media::MAX_WIRE)?;
            let n = record.wire;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            pos += n as u64;
            if !record.complete {
                if pos < hi {
                    pos += reader.skip_until(b'\n')? as u64;
                }
                continue;
            }
            if pos <= lo {
                continue;
            }
            let Some(line) = record.body else {
                continue;
            };
            let (messages, job) = source.decode(&line);
            if !messages.is_empty() || job.is_some() {
                self.hits.push(Hit {
                    end: pos,
                    len: n as u32,
                    spans: record.spans,
                    body: messages
                        .first()
                        .is_some_and(|m| m["type"] == "UserMessageBody"),
                    job: job.is_some(),
                    digest: hash(&line),
                });
                if self.hits.len() > 4 * CANDIDATES {
                    self.compact();
                }
            }
        }
        self.compact();
        if self.gaps.last().unwrap().start == next {
            self.gaps.pop();
        } else {
            self.gaps.last_mut().unwrap().end = next;
        }
        // Older gaps cannot improve a full, contiguous suffix.
        let mut counts = [0; 2];
        for hit in self.hits.iter().rev().filter(|h| !h.job) {
            counts[usize::from(hit.body)] += 1;
            if counts.iter().all(|n| *n >= CANDIDATES) {
                self.gaps.retain(|g| g.end >= hit.end);
                break;
            }
        }
        Ok(())
    }

    fn project(&self, file: &mut File, source: &Source) -> Option<Projection> {
        let mut rows: Vec<Value> = Vec::new();
        let mut automations = Vec::new();
        let mut replies = std::collections::HashMap::<String, usize>::new();
        let mut budget = 2 * RAW_BYTES;
        let mut job_budget = JOB_BYTES;
        for (i, hit) in self.hits.iter().enumerate() {
            let len = hit.size()?;
            if hit.job {
                job_budget = job_budget.checked_sub(len)?;
            } else {
                budget = budget.checked_sub(len)?;
            }
            let start = hit.end - u64::from(hit.len);
            let line = hit.line(file)?;
            let (messages, job) = source.decode(&line);
            if job.is_some() != hit.job {
                return None;
            }
            if let Some(task) = job {
                automations.push(task);
            }
            for mut message in messages {
                message["transcript_end"] = json!(hit.end);
                if source.agent == "codex"
                    && i > 0
                    && message["codex_client_id"].is_string()
                    && string(&message, "message_id").starts_with("codex-client:")
                    && self.hits[i - 1].end == start
                    && rows.last().is_some_and(|previous| {
                        previous["type"] == "UserMessageBody"
                            && previous["transcript_end"] == start
                            && string(previous, "message_id").starts_with("msg_")
                            && previous["message_text_truncated"] == false
                            && previous["detail"] == message["detail"]
                    })
                {
                    if let Some(turn) = queue_turn(file, start - u64::from(self.hits[i - 1].len)) {
                        message["codex_activity_turn"] = turn;
                    }
                }
                // Match Watch revisions even when another event separates
                // two versions. Prompt bodies have separate client identities.
                let id = string(&message, "message_id");
                let identified = message["type"] == "AgentMessage" && !id.is_empty();
                if identified {
                    if let Some(&slot) = replies.get(id) {
                        if rows[slot]["detail"] != message["detail"] {
                            rows[slot] = message;
                        }
                        continue;
                    }
                }
                if repeated(&rows, &message) {
                    continue;
                }
                if identified {
                    replies.insert(id.to_owned(), rows.len());
                }
                rows.push(message);
            }
        }
        // Most recent observation per ID, in transcript order, newest first.
        let mut seen = std::collections::HashSet::new();
        automations.reverse();
        automations.retain(|row| seen.insert(string(row, "id").to_owned()));
        Some(Projection {
            messages: rows,
            automations,
        })
    }
}

fn cached(path: &Path) -> Option<Vec<u8>> {
    labels::read_file(path, CACHE_BYTES).ok().flatten()
}

// Do not hold a lock across transcript I/O or let a slow reader roll back a
// newer frontier. A missing or unwritable cache must not break inspection.
fn publish(path: &Path, previous: Option<&[u8]>, index: &Index) -> bool {
    let Ok(Some(_guard)) = storage::lock_until(&path.with_extension("lock"), Instant::now()) else {
        return false;
    };
    if cached(path).as_deref() != previous {
        return false;
    }
    let Ok(data) = serde_json::to_string(index) else {
        return false;
    };
    data.len() as u64 <= CACHE_BYTES && storage::atomic(path, &data).is_ok()
}

pub(super) fn page(
    record: &Value,
    file: &mut File,
    first: &[u8],
    since: f64,
    directory: Option<&Path>,
    backfill: Option<&str>,
) -> Result<Page> {
    let (agent, id, path) = transcript(record).ok_or("Missing transcript")?;
    let source = Source { agent, id, since };
    let (identity, meta) = FileIdentity::with_metadata(file).map_err(|e| e.to_string())?;
    let size = meta.len();
    let modified = (identity.modified, identity.modified_nanos);
    let key = hash(
        json!([
            agent,
            id,
            record["run_id"],
            record["agent_home"],
            path,
            record["fork_parent_id"],
            since
        ])
        .to_string()
        .as_bytes(),
    );
    let fingerprint = hash(
        format!(
            "media-v1:{key}:{}:{}:{}{}",
            identity.device,
            identity.inode,
            hash(first),
            if agent == "codex" { ":jobs-1" } else { "" }
        )
        .as_bytes(),
    );
    let cache = directory.map(|dir| dir.join(format!("{key}.json")));
    let previous = cache.as_deref().and_then(cached);
    let mut existing = previous
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Index>(bytes).ok())
        .filter(|index| index.valid(file, &fingerprint, size, modified));
    if let Some(expected) = backfill {
        if existing
            .as_ref()
            .is_none_or(|i| i.generation.to_string() != expected || i.gaps.is_empty())
        {
            return Err("Activity index changed".into());
        }
    }
    let (index, projection, changed) = loop {
        let warm = existing.is_some();
        let mut index = existing.take().unwrap_or_else(|| Index {
            source: fingerprint.clone(),
            generation: uuid::Uuid::new_v4(),
            modified,
            size: 0,
            edge: String::new(),
            gaps: vec![],
            hits: vec![],
        });
        let changed = !warm || size != index.size || !index.gaps.is_empty();
        if changed {
            index.extend(size);
            index.advance(file, &source).map_err(|e| e.to_string())?;
            index.edge = edge(file, size).map_err(|e| e.to_string())?;
            index.modified = modified;
        }
        if backfill.is_some() {
            break (index, Projection::default(), changed);
        }
        if let Some(rows) = index.project(file, &source) {
            break (index, rows, changed);
        }
        if !warm {
            return Err("Transcript changed during inspection".into());
        }
        // An indexed line was rewritten despite an unchanged header and edge.
        // Discard the whole generation and read one fresh page.
    };
    let current = crate::platform::file_identity(&path).ok_or("Transcript disappeared")?;
    if (current.device, current.inode) != (identity.device, identity.inode)
        || (current != identity && file.metadata().map_err(|e| e.to_string())?.len() <= size)
    {
        return Err("Transcript replaced during inspection".into());
    }
    let saved = !changed
        || cache
            .as_deref()
            .is_some_and(|p| publish(p, previous.as_deref(), &index));
    if backfill.is_some() && !saved {
        return Err("Activity index unavailable".into());
    }
    let before = index.gaps.last().map(|g| g.end);
    let window = json!({
        "generation":index.generation,
        "partial":before.is_some(),
        "unscanned_through":before,
        "pending":saved && before.is_some()
    });
    Ok(Page {
        messages: projection.messages,
        automations: projection.automations,
        window,
    })
}

/// Advance only the selected generation, without inspecting the session or
/// opening ancestors. The watch worker checks cancellation between pages.
pub(in crate::state) fn backfill(record: &Value, generation: &str) -> Result<bool> {
    let (agent, id, path) = transcript(record).ok_or("Missing transcript")?;
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let first = first_line(&mut file, agent, id)?;
    let paginated = agent == "codex"
        && serde_json::from_slice(&first)
            .is_ok_and(|header| codex_fork_history::paginated(&header));
    let since = if paginated { 0.0 } else { own_since(record) };
    let result = page(
        record,
        &mut file,
        &first,
        since,
        directory().as_deref(),
        Some(generation),
    )?;
    Ok(result.window["pending"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::Write;

    struct Fixture {
        root: tempfile::TempDir,
        record: Value,
        path: PathBuf,
        header: String,
    }

    fn reply(id: &str, text: &str) -> String {
        json!({"type":"response_item","timestamp":1,"payload":{"id":id,"type":"message",
            "role":"assistant","phase":"commentary","content":[{"type":"output_text","text":text}]}})
            .to_string() + "\n"
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            let path = root.path().join(format!("rollout-{id}.jsonl"));
            let header = json!({"type":"session_meta","payload":{"id":id}}).to_string() + "\n";
            let record =
                json!({"agent":"codex","run_id":"run","conversation_id":id,"transcript":path});
            fs::write(&path, &header).unwrap();
            Self {
                root,
                record,
                path,
                header,
            }
        }

        fn append(&self, data: &str) {
            OpenOptions::new()
                .append(true)
                .open(&self.path)
                .unwrap()
                .write_all(data.as_bytes())
                .unwrap();
        }

        fn read(&self) -> Page {
            let mut file = File::open(&self.path).unwrap();
            let first =
                first_line(&mut file, "codex", string(&self.record, "conversation_id")).unwrap();
            page(
                &self.record,
                &mut file,
                &first,
                own_since(&self.record),
                Some(&self.root.path().join("offsets")),
                None,
            )
            .unwrap()
        }
    }

    #[test]
    fn queue_turn_requires_an_intact_matching_native_start_and_user_pair() {
        let turn = uuid::Uuid::new_v4().to_string();
        let client = uuid::Uuid::new_v4().to_string();
        for (trigger, context, prompt, gap, bound) in [
            ("queue", turn.as_str(), "same", "", true),
            ("user", turn.as_str(), "same", "", false),
            ("queue", "another", "same", "", false),
            ("queue", turn.as_str(), "different", "", false),
            ("queue", turn.as_str(), "same", "{}\n", false),
        ] {
            let fixture = Fixture::new();
            let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn,
                "turn_attribution":{"turn_trigger":trigger}}});
            let context = json!({"type":"turn_context","payload":{"turn_id":context}});
            let response = json!({"type":"response_item","timestamp":1,"payload":{"type":"message",
                "role":"user","id":"msg_fixture","content":[{"type":"input_text","text":prompt}]}});
            let user = json!({"type":"event_msg","timestamp":1,"payload":{"type":"user_message",
                "client_id":client,"message":"same"}});
            fixture.append(&format!("{start}\n{context}\n{response}\n{gap}{user}\n"));
            for page in [fixture.read(), fixture.read()] {
                let row = page.messages.last().unwrap();
                assert_eq!(row["codex_client_id"], client);
                assert_eq!(
                    row["codex_activity_turn"].as_str(),
                    bound.then_some(turn.as_str())
                );
            }
        }
    }

    #[test]
    fn a_revised_reply_keeps_one_identity_across_pages_and_versions() {
        let f = Fixture::new();
        f.append(&reply("a", "Draft"));
        assert_eq!(f.read().messages[0]["detail"], "Draft");
        f.append(&reply("a", "Revised"));
        f.append(&reply("b", "Revised"));
        let rows = f.read().messages;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["detail"], "Revised");
        assert_eq!(rows[1]["message_id"], "b");
    }

    #[test]
    fn large_bursts_leave_existing_hits_intact_and_cold_pages_recover_them() {
        let f = Fixture::new();
        f.append(&reply("first", "Public progress"));
        let initial = f.read();
        let hidden = json!({"type":"response_item","payload":{"type":"custom_tool_call_output",
            "output":"PRIVATE_IMAGE".repeat(1_500_000)}})
        .to_string();
        f.append(&hidden);
        assert_eq!(f.read().messages, initial.messages);
        f.append("\n");
        let later = reply("second", "Public progress");
        f.append(later.trim_end());
        assert_eq!(f.read().messages, initial.messages);
        f.append("\n");
        let warm = f.read();
        assert_eq!(warm.messages.len(), 2);
        assert_eq!(warm.window["generation"], initial.window["generation"]);
        for entry in fs::read_dir(f.root.path().join("offsets")).unwrap() {
            let data = fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(data.len() < 2048);
            for secret in [
                "PRIVATE_IMAGE",
                "Public progress",
                "rollout-",
                "first",
                "second",
            ] {
                assert!(!data.contains(secret));
            }
        }
        let mut cold = f;
        cold.record["run_id"] = json!("other");
        let last = cold.read();
        assert_eq!(last.window["pending"], true);
        assert_ne!(last.window["generation"], warm.window["generation"]);
        assert_eq!(last.messages, warm.messages[1..]);
        assert_eq!(last.window["partial"], true);
        // The split record was already inspected. The next page starts at
        // its true boundary, without walking its middle a second time.
        let done = cold.read();
        assert_eq!(done.window["partial"], false);
        assert_eq!(done.messages, warm.messages);
        assert_eq!(cold.read().messages, warm.messages);
    }

    #[test]
    fn codex_automation_snapshots_are_bounded_private_and_do_not_displace_messages() {
        let f = Fixture::new();
        let thread = &f.record["conversation_id"];
        let job = |id: &str| {
            json!({"type":"event_msg","payload":{
            "type":"item_completed","thread_id":thread,"completed_at_ms":1750000000000_i64,
            "item":{"type":"McpToolCall","server":"codex_apps","tool":"automations.create",
            "status":"completed","arguments":{"prompt":"PRIVATE_ARGS"},
            "result":{"isError":false,"structuredContent":{"isError":false,"structuredContent":{
                "success":true,"automation_id":id,"automation":{"id":id,"title":"Review notes",
                "prompt":"PRIVATE_PROMPT","is_enabled":true,"schedule_status":"active",
                "schedule":"BEGIN:VEVENT\nDTSTART:20261230T100000\nEND:VEVENT",
                "next_run_time":"2026-12-30T10:00:00+03:00"}}}}}}})
        };
        let one = job("Automation_one");
        let append = |value: &Value| f.append(&(value.to_string() + "\n"));
        for (pointer, value) in [
            ("/payload/thread_id", json!("foreign")),
            ("/payload/type", json!("item_started")),
            ("/payload/item/server", json!("other")),
            ("/payload/item/tool", json!("automations.peek")),
            ("/payload/item/status", json!("failed")),
            ("/payload/item/result/isError", json!(true)),
            (
                "/payload/item/result/structuredContent/isError",
                json!(true),
            ),
            (
                "/payload/item/result/structuredContent/structuredContent/automation_id",
                json!("Automation_two"),
            ),
            (
                "/payload/item/result/structuredContent/structuredContent/success",
                json!(false),
            ),
        ] {
            let mut bad = one.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            append(&bad);
        }
        assert!(f.read().automations.is_empty());
        f.append(&reply("first", "Public reply"));
        append(&one);
        let page = f.read();
        assert_eq!(page.messages.len(), 1);
        assert_eq!(page.automations.len(), 1);
        assert_eq!(page.automations[0]["status"], "scheduled");
        assert_eq!(page.automations[0]["repeating"], false);
        assert_eq!(page.automations[0]["next_ms"], 1798614000000_i64);
        assert!(!page.automations[0].to_string().contains("PRIVATE"));
        for n in 0..JOBS + 10 {
            append(&job(&format!("Automation_{n}")));
        }
        let mut update = job("Automation_40");
        let item = &mut update["payload"]["item"];
        item["tool"] = json!("automations.update");
        let task = &mut item["result"]["structuredContent"]["structuredContent"]["automation"];
        task["schedule_status"] = json!("paused");
        task["schedule"] = json!("BEGIN:VEVENT\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT");
        task["is_enabled"] = json!(false);
        append(&update);
        let latest = f.read();
        assert_eq!(latest.automations.len(), JOBS - 1);
        assert_eq!(latest.automations[0]["status"], "paused");
        assert_eq!(latest.automations[0]["repeating"], true);
        assert_eq!(latest.messages, page.messages);
        assert_eq!(latest.automations, f.read().automations);
        for file in fs::read_dir(f.root.path().join("offsets")).unwrap() {
            let data = fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!data.contains("Review notes") && !data.contains("Automation_"));
        }
        let mut inspection = json!({});
        recent(&f.record, &mut inspection).unwrap();
        assert_eq!(inspection["codex_automations"], json!(latest.automations));
    }

    #[test]
    fn exact_boundary_and_split_line_belong_to_one_page_each() {
        let f = Fixture::new();
        let row = reply("a", "At boundary");
        f.append(&row);
        f.append(&"x".repeat(PAGE as usize - row.len() - 1));
        f.append("\n");
        assert_eq!(f.read().messages[0]["detail"], "At boundary");
        let mut split = f;
        split.record["run_id"] = json!("split");
        split.append("half");
        assert_eq!(split.read().messages.len(), 1);
        assert_eq!(split.read().messages.len(), 1);
    }

    #[test]
    fn rewrite_outside_the_edge_with_growth_replacement_and_truncation_invalidate_hits() {
        let f = Fixture::new();
        let pad = "x".repeat(5000) + "\n";
        f.append(&reply("a", "Old"));
        f.append(&pad);
        let old = f.read();
        fs::write(
            &f.path,
            f.header.clone() + &reply("b", "New") + &pad + "{}\n",
        )
        .unwrap();
        let rewritten = f.read();
        assert_ne!(old.window["generation"], rewritten.window["generation"]);
        assert_eq!(rewritten.messages[0]["detail"], "New");
        fs::rename(&f.path, f.root.path().join("previous")).unwrap();
        fs::write(
            &f.path,
            f.header.clone() + &reply("b", "New") + &pad + "{}\n",
        )
        .unwrap();
        let replaced = f.read();
        assert_ne!(
            rewritten.window["generation"],
            replaced.window["generation"]
        );
        fs::write(&f.path, &f.header).unwrap();
        let reset = f.read();
        assert_ne!(replaced.window["generation"], reset.window["generation"]);
        assert!(reset.messages.is_empty());
    }
}
