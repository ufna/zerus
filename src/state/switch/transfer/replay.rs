//! Codex constructs the Responses input itself. Review its active window,
//! leaving the immutable journal and older, compacted activity alone.
use super::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Seek, SeekFrom};

const WINDOW: usize = 8 << 20;
const TEXT_LIMIT: usize = 128 << 10;
const MESSAGES: usize = 128;
const INVALID: &str = "Cannot safely read the active Codex history. The original was kept.";
pub(super) use zerus_client_core::actions::CODEX_RECOVERY_NOTICE as WARNING;

// Use the launch recipe's explicit overrides before the account defaults.
// No authorization helpers, model catalogs or credentials are needed here.
fn provider(record: &Value, home: &Path) -> Option<String> {
    let args = record["base"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut args = args.peekable();
    let mut profile = None;
    let mut explicit = None;
    while let Some(arg) = args.next() {
        let config = match arg {
            "-p" | "--profile" => {
                profile = args.next();
                continue;
            }
            "-c" | "--config" => args.next()?,
            "--oss" => return None,
            _ if arg.starts_with("--profile=") => {
                profile = arg.strip_prefix("--profile=");
                continue;
            }
            _ => arg
                .strip_prefix("--config=")
                .or_else(|| arg.strip_prefix("-c"))
                .unwrap_or(""),
        };
        if let Some((key, value)) = config.split_once('=') {
            if key.trim() == "model_provider" {
                explicit = Some(value.trim().trim_matches(['"', '\'']).to_owned());
            }
        }
    }
    if explicit.is_some() {
        return explicit;
    }
    let bytes = hook_health::read_bounded(&home.join("config.toml"), 1 << 20)
        .ok()?
        .unwrap_or_default();
    let doc = std::str::from_utf8(&bytes)
        .ok()?
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    let profile = profile.or_else(|| doc.get("profile")?.as_str());
    let name = profile
        .and_then(|p| doc.get("profiles")?.get(p)?.get("model_provider"))
        .or_else(|| doc.get("model_provider"));
    Some(name.map_or(Some("openai"), |s| s.as_str())?.to_owned())
}

#[derive(Default)]
struct Window {
    turns: HashSet<String>,
    calls: HashMap<String, &'static str>,
    scoped_calls: HashSet<String>,
    orphan_calls: HashSet<String>,
    messages: VecDeque<(usize, Value)>,
    bytes: usize,
    partial: bool,
    repair: bool,
}

impl Window {
    fn item(&mut self, item: &Value, foreign: bool) {
        // The beginning of a bounded read may bisect a turn. In that case
        // absence is not evidence that an earlier turn/call never existed.
        let call = string(item, "call_id");
        if !call.is_empty() {
            self.scoped_calls.insert(call.to_owned());
        }
        if self.unknown_turn(item) {
            self.repair |= !self.partial;
            if item["type"] == "message" {
                return;
            }
        }
        let kind = string(item, "type");
        match kind {
            "reasoning" | "compaction" => {
                self.repair |= foreign && !string(item, "encrypted_content").is_empty();
            }
            "function_call" | "custom_tool_call" => {
                let output = if kind == "function_call" {
                    "function_call_output"
                } else {
                    "custom_tool_call_output"
                };
                self.repair |=
                    call.is_empty() || self.calls.insert(call.to_owned(), output).is_some();
            }
            "function_call_output" | "custom_tool_call_output" => {
                self.repair |= call.is_empty()
                    || self
                        .calls
                        .remove(call)
                        .map_or(!self.partial, |expected| expected != kind);
            }
            "message" => self.message(item),
            "" => self.repair = true,
            _ => {}
        }
    }

    fn message(&mut self, item: &Value) {
        let role = string(item, "role");
        let kind = match role {
            "user" => "input_text",
            "assistant" => "output_text",
            _ => return,
        };
        let Some(parts) = item["content"].as_array() else {
            self.repair = true;
            return;
        };
        let mut text = String::new();
        let mut separated = false;
        for part in parts {
            if part["type"] != kind {
                // A text-only checkpoint may omit media, never reinterpret
                // unknown blocks, dependent tool results or private content.
                if matches!(
                    string(part, "type"),
                    "input_image" | "image" | "image_url" | "local_image"
                ) {
                    separated = true;
                    continue;
                }
                return;
            }
            let Some(value) = part["text"].as_str() else {
                self.repair = true;
                return;
            };
            if separated && !text.is_empty() && !text.ends_with('\n') && !value.starts_with('\n') {
                text.push('\n');
            }
            separated = false;
            text.push_str(&transcript_media::text(value));
        }
        if text.trim().is_empty() || text.len() > TEXT_LIMIT {
            return;
        }
        self.bytes += text.len();
        self.messages.push_back((
            text.len(),
            json!({
                "type":"message", "role":role, "content":[{"type":kind,"text":text}]
            }),
        ));
        while self.bytes > TEXT_LIMIT || self.messages.len() > MESSAGES {
            if let Some((size, _)) = self.messages.pop_front() {
                self.bytes -= size;
            }
        }
    }

    fn unknown_turn(&self, value: &Value) -> bool {
        let turn = &value["turn_id"];
        !turn.is_null()
            && turn
                .as_str()
                .is_none_or(|id| id.is_empty() || !self.turns.contains(id))
    }

    fn row(&mut self, row: &Value, foreign: bool) {
        let payload = &row["payload"];
        match string(row, "type") {
            "compacted" => {
                // Compaction can occur inside an existing turn.
                *self = Self {
                    turns: std::mem::take(&mut self.turns),
                    ..Self::default()
                };
                if let Some(items) = payload["replacement_history"].as_array() {
                    for item in items {
                        self.item(item, foreign);
                    }
                }
            }
            "event_msg" if payload["type"] == "thread_rolled_back" => {
                // A fallback must never bring back messages the user undid.
                *self = Self {
                    partial: true,
                    repair: self.repair,
                    ..Self::default()
                };
            }
            "turn_context" | "event_msg"
                if row["type"] == "turn_context" || payload["type"] == "task_started" =>
            {
                if let Some(turn) = payload["turn_id"].as_str() {
                    self.turns.insert(turn.to_owned());
                }
            }
            "response_item" if self.unknown_turn(row) => {
                self.repair |= !self.partial;
                if payload["type"] != "message" {
                    self.item(payload, foreign);
                }
            }
            "response_item" => self.item(payload, foreign),
            // A UI-only warning matters to replay only if it identifies a
            // call in the actual Responses input, before or after this event.
            "event_msg" if !self.partial && self.unknown_turn(payload) => {
                for id in [payload["call_id"].as_str(), payload["item"]["id"].as_str()]
                    .into_iter()
                    .flatten()
                {
                    self.orphan_calls.insert(id.to_owned());
                }
            }
            _ => {}
        }
    }

    fn checkpoint(self, last: &Value) -> Result<Option<Vec<u8>>> {
        if !self.repair
            && self.calls.is_empty()
            && self.scoped_calls.is_disjoint(&self.orphan_calls)
        {
            return Ok(None);
        }
        let ordinal = last["ordinal"]
            .as_u64()
            .and_then(|n| n.checked_add(1))
            .ok_or(INVALID)?;
        let timestamp = last["timestamp"].as_str().ok_or(INVALID)?;
        // A strict allowlist removes dependent outputs and provider-specific
        // IDs together. Never turn an old tool result into a new user prompt.
        let history: Vec<_> = self.messages.into_iter().map(|(_, m)| m).collect();
        let checkpoint = json!({"timestamp":timestamp,"ordinal":ordinal,"type":"compacted",
            "payload":{"message":WARNING,"replacement_history":history}});
        Ok(Some(format!("{checkpoint}\n").into_bytes()))
    }
}

pub(super) fn check(
    record: &Value,
    home: &Path,
    leaf: &mut Prepared,
    budget: &Budget,
) -> Result<Option<Vec<u8>>> {
    let target = provider(record, home);
    let mut remaining = WINDOW;
    let mut chunks = vec![];
    let mut window = Window::default();
    let mut last = Value::Null;
    let len = leaf.copy_len();
    let sources = std::iter::once((&mut leaf._source_file, len)).chain(
        leaf.ancestors.iter_mut().rev().map(|parent| {
            let len = parent.copy_len();
            (&mut parent._source_file, len)
        }),
    );
    for (file, len) in sources {
        if remaining == 0 {
            window.partial = true;
            break;
        }
        file.rewind().map_err(|_| INVALID)?;
        let mut header = Vec::new();
        use std::io::BufRead;
        std::io::BufReader::new(file.take(256 << 10))
            .read_until(b'\n', &mut header)
            .map_err(|_| INVALID)?;
        let meta: Value = serde_json::from_slice(&header).map_err(|_| INVALID)?;
        let from = string(&meta["payload"], "model_provider");
        let foreign = !from.is_empty() && target.as_deref().is_some_and(|to| to != from);
        let start = len.saturating_sub(remaining as u64);
        file.seek(SeekFrom::Start(start)).map_err(|_| INVALID)?;
        let mut bytes = vec![0; (len - start) as usize];
        file.read_exact(&mut bytes).map_err(|_| INVALID)?;
        budget.progress()?;
        if !bytes.ends_with(b"\n") {
            return Err(INVALID.into());
        }
        remaining -= bytes.len();
        // The beginning of the bounded tail may be in the middle of
        // a single large user image. Reconstruct only that record, only
        // if its projection fits the space previously occupied by its tail.
        let mut clipped = start != 0;
        if clipped {
            let fragment = bytes.iter().position(|b| *b == b'\n').ok_or(INVALID)? + 1;
            let min = (start + fragment as u64).saturating_sub(transcript_media::MAX_WIRE as u64);
            let begin = transcript_media::line_start(file, start, min, || {
                budget.check().map_err(std::io::Error::other)
            })
            .map_err(|_| INVALID)?;
            if let Some(begin) = begin {
                file.seek(SeekFrom::Start(begin)).map_err(|_| INVALID)?;
                let mut reader =
                    std::io::BufReader::new(file.take(start + fragment as u64 - begin));
                let row =
                    transcript_media::read_row(&mut reader, fragment, transcript_media::MAX_WIRE)
                        .map_err(|_| INVALID)?;
                if let Some(line) = row.body.filter(|_| {
                    row.complete && row.wire == (start + fragment as u64 - begin) as usize
                }) {
                    bytes.splice(..fragment, line);
                    clipped = false;
                }
            }
        }
        chunks.push((bytes, foreign, clipped));
        if start != 0 {
            window.partial = true;
            break;
        }
    }
    for (bytes, foreign, clipped) in chunks.into_iter().rev() {
        let mut rows = bytes.split(|b| *b == b'\n');
        if clipped {
            rows.next();
        }
        for line in rows.filter(|line| !line.is_empty()) {
            // A malformed old row can be superseded by a complete checkpoint.
            // Never guess a new ordinal after an unreadable final record.
            let reduced;
            let line = if line.len() > (128 << 10) {
                let mut row = transcript_media::Row::default();
                row.feed(line, true, WINDOW);
                reduced = row.finish().ok_or(INVALID)?.0;
                &reduced[..]
            } else {
                line
            };
            last = serde_json::from_slice(line).unwrap_or(Value::Null);
            if !last.is_object() {
                window.repair = true;
            } else {
                window.row(&last, foreign);
            }
        }
        budget.check()?;
    }
    window.checkpoint(&last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const AT: &str = "2026-01-01T10:00:00.000Z";

    fn message(text: &str) -> Value {
        json!({"type":"message", "role":"user", "content":[{"type":"input_text","text":text}]})
    }

    fn fixture(home: &Path, rows: Vec<Value>) -> (Value, PathBuf) {
        let path = home.join(format!(
            "sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl"
        ));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = fs::File::create(&path).unwrap();
        crate::platform::make_private(&file).unwrap();
        let header = json!({"type":"session_meta","payload":{"id":ID,"session_id":ID,
            "model_provider":"openai","history_mode":"paginated"}});
        for (i, mut row) in std::iter::once(header).chain(rows).enumerate() {
            row["ordinal"] = json!(i);
            row["timestamp"] = json!(AT);
            writeln!(file, "{row}").unwrap();
        }
        let record =
            json!({"agent":"codex","conversation_id":ID,"transcript":path,"agent_home":home});
        (record, path)
    }

    fn checkpoint(path: &Path) -> Value {
        let data = fs::read_to_string(path).unwrap();
        serde_json::from_str(data.lines().next_back().unwrap()).unwrap()
    }

    #[test]
    fn mixed_message_checkpoint_preserves_text_but_never_replays_image_data() {
        let mut w = Window::default();
        w.message(&json!({"role":"user","content":[
            {"type":"input_text","text":"before"},
            {"type":"input_image","image_url":"data:image/png;base64,private"},
            {"type":"input_text","text":"after"}
        ]}));
        assert_eq!(w.messages[0].1, message("before\nafter"));
        w.message(&json!({"role":"user","content":[{"type":"input_text","text":"bad"},{"type":"tool_result"}]}));
        assert_eq!(w.messages.len(), 1);
    }

    #[test]
    fn unknown_turn_and_dependent_output_cannot_be_replayed_or_accumulate_on_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let mut orphan = message("orphan");
        orphan["turn_id"] = json!("lost");
        let (record, path) = fixture(
            tmp.path(),
            vec![
                json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"known"}}),
                json!({"type":"response_item","payload":message("first")}),
                json!({"type":"response_item","payload":orphan}),
                json!({"type":"response_item","payload":{"turn_id":"lost","type":"custom_tool_call","call_id":"exec-1"}}),
                json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"exec-1","output":"unsafe"}}),
                json!({"type":"response_item","payload":message("last")}),
            ],
        );
        let original = fs::read(&path).unwrap();
        assert!(check_resume(&record).unwrap_err().contains("Fork it"));
        let mut previous = None;
        for _ in 0..2 {
            let plan = recovery(&record).unwrap().unwrap();
            assert!(!plan.target.exists());
            let published = copy(&plan).unwrap();
            let row = checkpoint(&published.path);
            assert_eq!(row["ordinal"], 7);
            assert_eq!(
                row["payload"]["replacement_history"],
                json!([message("first"), message("last")])
            );
            if let Some(old) = previous {
                assert_eq!(old, row);
            }
            previous = Some(row);
            let mut safe = record.clone();
            safe["transcript"] = json!(published.path);
            safe["conversation_id"] = json!(plan.snapshot_id().unwrap());
            assert!(recovery(&safe).unwrap().is_none());
        }
        assert_eq!(original, fs::read(path).unwrap());
    }

    #[test]
    fn mid_turn_compaction_and_display_only_events_do_not_force_recovery() {
        let mut window = Window::default();
        for row in [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"started"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"stale"}}),
            json!({"type":"compacted","payload":{"replacement_history":[]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"older","item":{"id":"exec-old"}}}),
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"exec-1","turn_id":"started"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"exec-1"}}),
        ] {
            window.row(&row, false);
        }
        assert!(window.checkpoint(&Value::Null).unwrap().is_none());
    }

    #[test]
    fn scoped_item_invalidates_a_matching_pair_even_if_the_event_follows_the_output() {
        let mut window = Window::default();
        window.item(&json!({"type":"function_call","call_id":"exec-1"}), false);
        window.item(
            &json!({"type":"function_call_output","call_id":"exec-1"}),
            false,
        );
        let last = json!({"type":"event_msg","ordinal":5,"timestamp":AT,
            "payload":{"type":"item_completed","turn_id":"missing","item":{"id":"exec-1"}}});
        window.row(&last, false);
        let row: Value =
            serde_json::from_slice(&window.checkpoint(&last).unwrap().unwrap()).unwrap();
        assert_eq!(row["payload"]["replacement_history"], json!([]));
    }

    #[test]
    fn bounded_fallback_keeps_the_latest_complete_messages_in_order() {
        let mut window = Window::default();
        for n in 0..256 {
            window.item(&message(&format!("{n} {}", "x".repeat(4090))), false);
        }
        window.item(
            &json!({"type":"function_call_output","call_id":"missing"}),
            false,
        );
        let last = json!({"ordinal":257,"timestamp":AT});
        let row: Value =
            serde_json::from_slice(&window.checkpoint(&last).unwrap().unwrap()).unwrap();
        let history = row["payload"]["replacement_history"].as_array().unwrap();
        assert_eq!(history.len(), 32);
        for (i, item) in history.iter().enumerate() {
            assert_eq!(item, &message(&format!("{} {}", 224 + i, "x".repeat(4090))));
        }
    }

    #[test]
    fn large_paginated_switch_only_replaces_active_foreign_opaque_items() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("next");
        fs::create_dir(&target).unwrap();
        fs::write(
            target.join("config.toml"),
            "profile='remote'\n[profiles.remote]\nmodel_provider='other'\n",
        )
        .unwrap();
        let mut rows = vec![
            json!({"type":"event_msg","payload":{"type":"token_count","fixture":"x".repeat(256<<10)}});
            33
        ];
        rows.extend([
            json!({"type":"compacted","payload":{"replacement_history":[message("retained"),{"type":"compaction","encrypted_content":"opaque"}]}}),
            json!({"type":"turn_context","payload":{"turn_id":"valid"}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"older"}}),
            json!({"type":"response_item","payload":{"type":"reasoning","encrypted_content":"secret"}}),
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"exec-1"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"exec-1"}}),
        ]);
        let (mut record, path) = fixture(tmp.path(), rows);
        assert!(recovery(&record).unwrap().is_none());
        let Admission::Ready(plan) = super::super::check(&record, &target).unwrap() else {
            panic!()
        };
        let original = fs::read(&path).unwrap();
        let published = copy(&plan).unwrap();
        assert_eq!(
            checkpoint(&published.path)["payload"]["replacement_history"],
            json!([message("retained")])
        );
        assert_eq!(original, fs::read(path).unwrap());
        record["base"] = json!(["codex", "-c", "model_provider=openai"]);
        let Admission::Ready(plan) = super::super::check(&record, &target).unwrap() else {
            panic!()
        };
        assert!(plan.snapshot_id().is_none());
    }
}
