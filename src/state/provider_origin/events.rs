//! A private cursor into the owner's Activity journal. Only the verified
//! launch supplies the journal key, run and conversation. Never follow
//! inherited history or return a raw event, including on decode errors.
use super::{Origin, VerifiedLaunch};
use crate::state::{activity_pages::Journal, watch_source::journal_bounds};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const ROW_LIMIT: usize = 64;
const ROW_BYTES: usize = 256 << 10;

impl VerifiedLaunch<'_> {
    pub(crate) fn events(&self, state: &Path, after: Option<i64>) -> Result<Value, &'static str> {
        // A provisional Codex origin can take a baseline only. Its first
        // verified result must bind the native conversation before replay.
        if after.is_some_and(|seq| seq < 0 || self.origin.conversation_id.is_empty()) {
            return Err("origin");
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        let Some(journal) = Journal::indexed(state, deadline, &mut 0).map_err(|_| "journal")?
        else {
            return Ok(json!({"cursor":0,"gap":after.is_some_and(|seq| seq > 0),"events":[]}));
        };
        let tx = journal.snapshot().map_err(|_| "journal")?;
        let page = self.page(&tx, after).map_err(|_| "journal")?;
        tx.commit().map_err(|_| "journal")?;
        journal.check().map_err(|_| "journal")?;
        Ok(page)
    }

    fn page(&self, db: &Connection, after: Option<i64>) -> rusqlite::Result<Value> {
        let (oldest, head) = journal_bounds(db)?;
        let gap = after.is_some_and(|seq| seq > head || seq.saturating_add(1) < oldest);
        let Some(mut cursor) = after.filter(|seq| !gap && *seq < head) else {
            return Ok(json!({"cursor":head,"gap":gap,"events":[]}));
        };
        // Bound the indexed input, including rows that won't be published.
        // Reaching the end of this exact range also covers unrelated writes
        // up to the head from this same read snapshot.
        let mut query = db.prepare(
            "SELECT seq,CASE WHEN octet_length(payload)<=?4 THEN CAST(payload AS BLOB) END
               FROM events INDEXED BY events_session
              WHERE name=?1 AND conversation=?2 AND seq>?3 ORDER BY seq LIMIT ?5",
        )?;
        let mut rows = query.query(params![
            self.journal(),
            self.origin.conversation_id,
            cursor,
            ROW_BYTES,
            ROW_LIMIT
        ])?;
        let mut events = Vec::new();
        for _ in 0..ROW_LIMIT {
            let Some(row) = rows.next()? else {
                cursor = head;
                break;
            };
            cursor = row.get(0)?;
            if let Some(kind) = row
                .get_ref(1)?
                .as_blob()
                .ok()
                .and_then(|b| classify(b, self.origin))
            {
                events.push(json!({"seq":cursor,"kind":kind}));
            }
        }
        Ok(json!({"cursor":cursor,"gap":false,"events":events}))
    }
}

fn classify(bytes: &[u8], origin: &Origin) -> Option<&'static str> {
    #[derive(Deserialize)]
    struct Header<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
        run_id: &'a str,
        session_id: Option<&'a str>,
        conversation_id: Option<&'a str>,
        inherited_from: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        agent_id: &'a str,
        #[serde(default)]
        tool: &'a str,
        #[serde(default)]
        stale_turn: bool,
        #[serde(default)]
        permission_completed: bool,
    }
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let h: Header<'_> = serde_json::from_slice(bytes).ok()?;
    if h.run_id != origin.run_id
        || h.session_id.is_some_and(|id| id != origin.session_id)
        || h.conversation_id
            .is_some_and(|id| id != origin.conversation_id)
        || h.inherited_from.is_some()
        || h.stale_turn
        || !h.agent_id.is_empty()
    {
        return None;
    }
    let question = matches!(h.tool, "AskUserQuestion" | "request_user_input" | "AskUser");
    match h.kind {
        // Kimi submits the prompt separately and can start non-prompt turns.
        "UserPromptSubmit" if !origin.name.starts_with("kimi/") => Some("turn_started"),
        "TurnStarted" => Some("turn_started"),
        "Stop" | "StopFailure" | "Interrupt" => Some("turn_ended"),
        "PermissionRequest" => Some("attention"),
        "PreToolUse" if question => Some("attention"),
        "PermissionResult" | "QuestionAnswered" => Some("attention_cleared"),
        "PostToolUse" | "PostToolUseFailure" if question || h.permission_completed => {
            Some("attention_cleared")
        }
        // SessionEnd closes a conversation, which can happen in a live process.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{journal as activity, questions, with_test_state_root};

    fn origin() -> Origin {
        Origin {
            name: "codex/example/current".into(),
            machine_id: "owner".into(),
            session_id: "session".into(),
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            launch_id: "launch".into(),
            fingerprint: "fingerprint".into(),
        }
    }

    fn journal(state: &Path) -> Connection {
        let db = Connection::open(state.join("events.sqlite3")).unwrap();
        db.execute_batch(
            "CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
             CREATE INDEX events_session ON events(name,conversation,seq);",
        )
        .unwrap();
        db
    }

    fn observe(record: &mut Value, event: Value) {
        let effect = activity::update_activity(record, &event);
        questions::observe(record, &event);
        activity::log_event_with_send(record, &event, effect, None, None, None, None).unwrap();
    }

    #[test]
    fn kimi_projects_only_native_starts_and_ignores_a_late_start_across_pages() {
        let temp = tempfile::tempdir().unwrap();
        with_test_state_root(temp.path(), || {
            let worker = VerifiedLaunch {
                origin: &Origin {
                    name: "kimi/example/current".into(),
                    ..origin()
                },
                record: json!({"name":"original"}),
            };
            let mut record = json!({"agent":"kimi","name":"original","run_id":"run",
                "conversation_id":"conversation","active_tools":{},"subagents":{}});
            let read = |after| worker.events(temp.path(), Some(after)).unwrap();
            observe(&mut record, json!({"hook_event_name":"UserPromptSubmit"}));
            assert_eq!(read(0), json!({"cursor":1,"gap":false,"events":[]}));
            for (kind, id) in [
                ("TurnStarted", 0),
                ("Stop", 0),
                ("TaskStarted", 1),
                ("Stop", 1),
            ] {
                observe(
                    &mut record,
                    json!({"hook_event_name":kind,"turn_id":id,"agent_id":"main"}),
                );
            }
            assert_eq!(
                read(1)["events"],
                json!([
                {"seq":2,"kind":"turn_started"},{"seq":3,"kind":"turn_ended"},
                {"seq":5,"kind":"turn_ended"}])
            );
            for id in [1, 2] {
                observe(
                    &mut record,
                    json!({"hook_event_name":"TurnStarted","turn_id":id,"agent_id":"main"}),
                );
            }
            assert_eq!(read(5)["events"], json!([{"seq":7,"kind":"turn_started"}]));
        });
    }

    #[test]
    fn only_a_matching_native_tool_completion_clears_a_permission() {
        for agent in ["claude", "codex"] {
            let temp = tempfile::tempdir().unwrap();
            with_test_state_root(temp.path(), || {
                let worker = VerifiedLaunch {
                    origin: &Origin {
                        name: format!("{agent}/example/current"),
                        ..origin()
                    },
                    record: json!({"name":"original"}),
                };
                let mut record = json!({"agent":agent,"name":"original","run_id":"run",
                    "conversation_id":"conversation","active_tools":{},"subagents":{}});
                let bash = |kind, id| {
                    json!({"hook_event_name":kind,"tool_name":"Bash",
                    "tool_use_id":id,"tool_input":{"command":id}})
                };
                observe(&mut record, bash("PreToolUse", "one"));
                observe(&mut record, bash("PreToolUse", "two"));
                let mut request = bash("PermissionRequest", "one");
                if agent == "claude" {
                    request.as_object_mut().unwrap().remove("tool_use_id");
                }
                observe(&mut record, request);
                observe(&mut record, bash("PostToolUse", "two"));
                let read = |after| worker.events(temp.path(), Some(after)).unwrap();
                assert_eq!(read(0)["events"], json!([{"seq":3,"kind":"attention"}]));
                observe(&mut record, bash("PostToolUse", "one"));
                observe(&mut record, bash("PostToolUse", "one"));
                assert_eq!(
                    read(4)["events"],
                    json!([{"seq":5,"kind":"attention_cleared"}])
                );
                let mut same_input = bash("PreToolUse", "one");
                same_input["tool_use_id"] = json!("three");
                observe(&mut record, same_input.clone());
                same_input["tool_use_id"] = json!("four");
                observe(&mut record, same_input);
                let mut ambiguous = bash("PermissionRequest", "one");
                ambiguous.as_object_mut().unwrap().remove("tool_use_id");
                observe(&mut record, ambiguous);
                observe(&mut record, bash("PostToolUse", "three"));
                assert_eq!(read(6)["events"], json!([{"seq":9,"kind":"attention"}]));
            });
        }
    }

    #[test]
    fn only_root_events_from_the_original_journal_run_and_conversation_are_projected() {
        let temp = tempfile::tempdir().unwrap();
        let worker = VerifiedLaunch {
            origin: &origin(),
            record: json!({"name":"original"}),
        };
        let read = |after| worker.events(temp.path(), after).unwrap();
        let empty = |cursor| json!({"cursor":cursor,"gap":false,"events":[]});
        assert_eq!(read(None), empty(0));
        assert!(!temp.path().join("events.sqlite3").exists());
        let db = journal(temp.path());
        let add = |name: &str, conversation: &str, event: Value| {
            db.execute(
                "INSERT INTO events(name,conversation,payload) VALUES(?,?,?)",
                params![name, conversation, event.to_string()],
            )
            .unwrap();
        };
        let own = |event| add("original", "conversation", event);
        let stop = json!({"type":"Stop","run_id":"run","detail":"private reply"});
        own(stop.clone());
        assert_eq!(read(None), empty(1));
        add(&worker.origin.name, "conversation", stop.clone());
        add("original", "earlier", stop.clone());
        for field in [
            "agent_id",
            "run_id",
            "conversation_id",
            "session_id",
            "inherited_from",
        ] {
            let mut other = stop.clone();
            other[field] = json!("foreign");
            own(other);
        }
        own(json!({"type":"Stop"}));
        own(json!({"type":"SessionEnd","run_id":"run"}));
        own(json!({"type":"private event","run_id":"run"}));
        own(json!({"type":"PostToolUse","run_id":"run","tool":"Bash"}));
        own(json!({"type":"UserPromptSubmit","run_id":"run","message_text":"private prompt"}));
        own(json!({"type":"PermissionRequest","run_id":"run","tool":"private tool"}));
        own(json!({"type":"QuestionAnswered","run_id":"run","answer":"private answer"}));
        own(stop.clone());
        add("other", "other", stop);
        let page = json!({"cursor":17,"gap":false,"events":[
            {"seq":13,"kind":"turn_started"},{"seq":14,"kind":"attention"},
            {"seq":15,"kind":"attention_cleared"},{"seq":16,"kind":"turn_ended"}]});
        assert_eq!(read(Some(1)), page);
        assert_eq!(read(Some(1)), page);
        assert_eq!(read(Some(17)), empty(17));
    }

    #[test]
    fn ignored_rows_advance_a_bounded_page_and_retention_or_reset_rebases() {
        let temp = tempfile::tempdir().unwrap();
        let worker = VerifiedLaunch {
            origin: &origin(),
            record: json!({"name":"original"}),
        };
        let db = journal(temp.path());
        db.execute(
            r#"WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?)
            INSERT INTO events(name,conversation,payload)
            SELECT 'original','conversation','{"type":"Stop","run_id":"old"}' FROM n"#,
            [ROW_LIMIT],
        )
        .unwrap();
        let add = |payload: &str| {
            db.execute(
                "INSERT INTO events(name,conversation,payload) VALUES('original','conversation',?)",
                [payload],
            )
            .unwrap();
        };
        add("invalid");
        add(&json!({"type":"Stop","run_id":"run","detail":"x".repeat(ROW_BYTES)}).to_string());
        add(r#"{"type":"Stop","run_id":"run"}"#);
        let read = |after| worker.events(temp.path(), Some(after));
        let limit = ROW_LIMIT as i64;
        let head = limit + 3;
        assert_eq!(
            read(0).unwrap(),
            json!({"cursor":limit,"gap":false,"events":[]})
        );
        assert_eq!(
            read(limit).unwrap(),
            json!({"cursor":head,"gap":false,"events":[{"seq":head,"kind":"turn_ended"}]})
        );
        db.execute("DELETE FROM events WHERE seq<=?", [limit])
            .unwrap();
        assert_eq!(
            read(0).unwrap(),
            json!({"cursor":head,"gap":true,"events":[]})
        );
        assert_eq!(read(limit).unwrap()["gap"], false);
        db.execute_batch("DROP INDEX events_session").unwrap();
        assert_eq!(read(limit), Err("journal"));
        db.execute_batch("DELETE FROM events").unwrap();
        assert_eq!(
            read(head).unwrap(),
            json!({"cursor":0,"gap":true,"events":[]})
        );
    }
}
