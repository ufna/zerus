//! Optional, read-only conversation excerpts. Each window belongs to a single
//! verified source. A match never identifies a position by text or time alone.
use super::*;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

const SIDE: usize = 2;
const CHARS: usize = 1024;

pub(in crate::state) fn fit(hit: &mut Value, used: &mut usize, limit: usize) {
    let Some(context) = hit.get("context") else {
        return;
    };
    let size = r#","context":"#.len() + context.to_string().len();
    if *used + size <= limit {
        *used += size;
    } else if let Some(row) = hit.as_object_mut() {
        row.remove("context");
    }
}

#[derive(Clone, Serialize)]
pub(in crate::state) struct Row {
    #[serde(skip)]
    id: String,
    mine: bool,
    at: f64,
    text: String,
}

impl Row {
    pub(in crate::state) fn from_event(event: &Value, role: &str) -> Option<Self> {
        if !string(event, "agent_id").is_empty()
            || event["origin"].is_string()
            || !event["display"].is_null()
            || !matches!(string(event, "turn_origin"), "" | "user")
        {
            return None;
        }
        Self::new(
            string(event, "message_id"),
            number(event, "at"),
            role,
            string(event, "type"),
            string(event, "detail"),
        )
    }

    pub(in crate::state) fn from_message(message: &zerus_content_search::Message) -> Option<Self> {
        Self::new(
            &message.id,
            message.at,
            public_role(&message.role),
            &message.kind,
            &message.text,
        )
    }

    fn new(id: &str, at: f64, role: &str, kind: &str, text: &str) -> Option<Self> {
        let mine = match (role, kind) {
            ("user", "UserPromptSubmit" | "UserPromptQueued" | "TurnStarted") => true,
            ("assistant", "AgentMessage" | "Stop") => false,
            _ => return None,
        };
        // Apply prompt exclusions to both sides, including echoed envelopes.
        if text.trim().is_empty()
            || !public_user(text)
            || scope::category("user", kind, text) != Filter::Mine
            || text.trim_start().starts_with("<task-notification")
            || text.trim_start().starts_with("<subagent_notification")
        {
            return None;
        }
        let text = media::text(text);
        if text.trim().is_empty() { return None; }
        let mut chars = text.chars();
        let mut text: String = chars.by_ref().take(CHARS).collect();
        if chars.next().is_some() {
            text.push('…');
        }
        let id = if id.len() <= 512 { id } else { "" };
        Some(Self {
            id: id.to_owned(),
            mine,
            at,
            text,
        })
    }

    fn echo(&self, other: &Self) -> bool {
        (!self.id.is_empty() && self.id == other.id)
            || (self.mine == other.mine
                && self.text == other.text
                && (self.at - other.at).abs() <= 3.)
    }
}

#[derive(Default, Serialize)]
pub(in crate::state) struct Window {
    before: Vec<Row>,
    after: Vec<Row>,
}

impl Window {
    /// Index lookups walk outwards from the exact anchor in both directions.
    pub(in crate::state) fn add(&mut self, before: bool, row: Row, hit: &Value) -> bool {
        let side = if before {
            &mut self.before
        } else {
            &mut self.after
        };
        if row.id != string(hit, "message_id")
            && !(row.mine == (hit["role"] == "user")
                && row.text == string(hit, "content")
                && (row.at - number(hit, "at")).abs() <= 3.)
            && !side.iter().any(|other| other.echo(&row))
        {
            if before {
                side.insert(0, row);
            } else {
                side.push(row);
            }
        }
        side.len() >= SIDE
    }

    pub(in crate::state) fn attach(&self, hit: &mut Value) {
        if !self.before.is_empty() || !self.after.is_empty() {
            hit["context"] = json!(self);
        }
    }
}

/// A fresh transcript scan already decodes every public row. Remember only
/// the last two messages and windows for hits still competing for this page.
#[derive(Default)]
pub(super) struct Stream {
    recent: VecDeque<Row>,
    windows: BTreeMap<String, Window>,
    pending: Vec<String>,
    used: BTreeSet<String>,
}

impl Stream {
    pub(super) fn revise(&mut self, id: &str) {
        self.windows.remove(id);
        self.pending.retain(|key| key != id);
        self.recent.retain(|row| row.id != id);
        if self.used.remove(id) {
            for window in self.windows.values_mut() {
                window.before.retain(|row| row.id != id);
                window.after.retain(|row| row.id != id);
            }
        }
    }

    pub(super) fn observe(
        &mut self,
        row: Option<Row>,
        accepted: Option<&str>,
        results: &[Value],
        same_target: impl Fn(&Value) -> bool,
    ) {
        if accepted.is_none()
            && row
                .as_ref()
                .is_some_and(|item| self.recent.back().is_some_and(|last| last.echo(item)))
        {
            return;
        }
        if let Some(row) = &row {
            self.pending.retain(|key| {
                let Some(window) = self.windows.get_mut(key) else {
                    return false;
                };
                if !row.id.is_empty() {
                    self.used.insert(row.id.clone());
                }
                window.after.push(row.clone());
                window.after.len() < SIDE
            });
        }
        if let Some(id) = accepted.filter(|id| id.len() <= 512) {
            let before: Vec<_> = self
                .recent
                .iter()
                .filter(|item| row.as_ref().is_none_or(|current| !current.echo(item)))
                .cloned()
                .collect();
            self.used.extend(before.iter().map(|item| item.id.clone()));
            self.windows.insert(
                id.to_owned(),
                Window {
                    before,
                    after: Vec::new(),
                },
            );
            self.pending.push(id.to_owned());
            if self.windows.len() > results.len() * 2 {
                let kept: BTreeSet<_> = results
                    .iter()
                    .filter(|hit| same_target(hit))
                    .map(|hit| string(hit, "message_id"))
                    .collect();
                self.windows.retain(|key, _| kept.contains(key.as_str()));
                self.pending.retain(|key| kept.contains(key.as_str()));
                self.used = self
                    .windows
                    .values()
                    .flat_map(|w| w.before.iter().chain(&w.after))
                    .map(|row| row.id.clone())
                    .collect();
            }
        }
        if let Some(row) = row {
            self.recent.push_back(row);
            if self.recent.len() > SIDE {
                self.recent.pop_front();
            }
        }
    }

    pub(super) fn finish(self, results: &mut [Value], same_target: impl Fn(&Value) -> bool) {
        if self.windows.is_empty() {
            return;
        }
        for hit in results.iter_mut().filter(|hit| same_target(hit)) {
            if let Some(window) = self.windows.get(string(hit, "message_id")) {
                window.attach(hit);
            }
        }
    }
}

/// Extra lookups share a single allowance across a page. An exhausted
/// allowance must never suppress a match or advance the search cursor.
pub(in crate::state) struct Reads {
    pub records: usize,
    pub bytes: usize,
    pub deadline: std::time::Instant,
}

impl Reads {
    pub(in crate::state) fn available(&self) -> bool {
        self.records > 0 && self.bytes > 0 && std::time::Instant::now() < self.deadline
    }

    /// The anchor and both ranges are in the same journal snapshot. The
    /// events_session index keeps unrelated timelines out of the scan.
    pub(in crate::state) fn journal(
        &mut self,
        db: &rusqlite::Connection,
        record: &Value,
        hit: &Value,
    ) -> rusqlite::Result<Window> {
        let mut window = Window::default();
        let Ok(prior) = activity_pages::earlier(record) else {
            return Ok(window);
        };
        for (before, op, order) in [(true, "<", "DESC"), (false, ">", "ASC")] {
            if !self.available() {
                break;
            }
            let mut query = db.prepare_cached(&format!(
                "SELECT octet_length(e.payload),CASE WHEN octet_length(e.payload)<=?4 THEN CAST(e.payload AS BLOB) END
                 FROM events a CROSS JOIN events e INDEXED BY events_session
                 WHERE a.seq=?1 AND a.name=?2
                 AND (a.conversation IS ?3 OR a.conversation IN (SELECT value FROM json_each(?6)))
                 AND e.name=a.name AND e.conversation IS a.conversation AND e.seq {op} a.seq
                 ORDER BY e.seq {order} LIMIT ?5"))?;
            let mut rows = query.query(rusqlite::params![
                hit["seq"].as_i64(),
                journal::journal_name(record),
                record["conversation_id"].as_str(),
                self.bytes.min(MAX_LINE_BYTES),
                self.records.min(64),
                prior.to_string()
            ])?;
            while self.available() {
                let Some(row) = rows.next()? else {
                    break;
                };
                self.records -= 1;
                let size: usize = row.get(0)?;
                if size > self.bytes {
                    self.bytes = 0;
                    break;
                }
                self.bytes -= size;
                let Some(bytes) = row.get_ref(1)?.as_blob().ok() else {
                    continue;
                };
                let Ok(mut event @ Value::Object(_)) = serde_json::from_slice(bytes) else {
                    continue;
                };
                journal::mark_system_prompt(record, &mut event, "");
                if let Some(item) = Row::from_event(&event, journal_role(&event)) {
                    if window.add(before, item, hit) {
                        break;
                    }
                }
            }
        }
        Ok(window)
    }
}

pub(super) fn journal_windows(
    reader: &activity_pages::Journal,
    bindings: &[Value],
    search: &mut Search,
) {
    let Ok(tx) = reader.snapshot() else {
        return;
    };
    let mut reads = Reads {
        records: search.rows_left.min(512),
        bytes: activity_pages::PAGE_BYTES,
        deadline: std::time::Instant::now() + Duration::from_millis(100),
    };
    for hit in search
        .results
        .iter_mut()
        .filter(|hit| hit["source"] == "journal")
    {
        if !reads.available() {
            break;
        }
        let Some(record) = bindings.iter().find(|r| {
            r["name"] == hit["name"]
                && r["run_id"] == hit["run_id"]
                && r["conversation_id"] == hit["conversation_id"]
                && string(r, "archive_id") == string(hit, "archive_id")
        }) else {
            continue;
        };
        if let Ok(window) = reads.journal(&tx, record, hit) {
            window.attach(hit);
        }
    }
}
