use super::*;
use serde::{Deserialize, Serialize};
use std::path::Component;
pub(super) const SEED_BYTES: usize = 256 << 10;
const FIELD_BYTES: usize = 16 << 10;
// V1 could pair a writer's projection with a different writer's file stamp.
// Never reuse those rows: bounded repair must observe the canonical bytes.
const SEED_VERSION: u64 = 4;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Key(pub String);
impl Key {
    pub fn at(root: &Path, path: &Path) -> Option<Self> {
        let relative = path.strip_prefix(root).ok()?;
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let folder = relative.parent()?.to_str()?.replace('\\', "/");
        let stem = relative.file_stem()?.to_str()?;
        if relative.extension()? != "json" || !Self::valid_binding(&folder, stem) {
            return None;
        }
        Some(Self(relative.to_str()?.replace('\\', "/")))
    }

    fn valid_binding(folder: &str, stem: &str) -> bool {
        if !storage::BINDING_DIRS.contains(&folder) {
            return false;
        }
        if folder.ends_with("sessions") {
            session_id::canonical(stem)
        } else {
            stem.len() == 64
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
    }

    // Index keys already use slash separators on every platform. Keep
    // their spelling exact, without allocating a Path and a second Key.
    pub(super) fn parts(source: &str) -> anyhow::Result<(&str, &str)> {
        let (folder, leaf) = source.rsplit_once('/').unwrap_or(("", source));
        anyhow::ensure!(
            !source.starts_with('/')
                && leaf
                    .strip_suffix(".json")
                    .is_some_and(|stem| Self::valid_binding(folder, stem)),
            "Invalid display source"
        );
        Ok((folder, leaf))
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        Self::parts(&self.0).map(|_| ())
    }
    pub fn matches(&self, record: &Value) -> bool {
        let path = Path::new(&self.0);
        let id = path.file_stem().and_then(|v| v.to_str()).unwrap_or("");
        let native = if self.0.starts_with("dsh/") {
            Some("dsh")
        } else if self.0.starts_with("opencode/") {
            Some("opencode")
        } else {
            None
        };
        let schema = match native {
            Some(agent) => {
                record["backend"] == agent
                    && string(record, "name").starts_with(&format!("{agent}/"))
                    && if agent == "dsh" {
                        string(record, "conversation_id").starts_with("session-")
                            && string(record, "conversation_id").len() <= 2048
                    } else {
                        opencode::native_id(string(record, "conversation_id"), "ses_")
                    }
            }
            None => record["version"] == 1 && storage::binding_agent(record),
        };
        schema
            && !string(record, "name").is_empty()
            && if self.0.contains("sessions/") {
                storage::is_id_layout_record(record, id)
            } else {
                !storage::in_id_layout(record) && storage::label_key(string(record, "name")) == id
            }
    }
}
/// Pure, bounded public inputs. journal::summary does native/journal I/O and
/// must not be called here. No shell output, transcript, consent or tool args.
pub(super) struct Seed;
impl Seed {
    pub fn encode(key: &Key, record: &Value) -> anyhow::Result<String> {
        anyhow::ensure!(
            key.matches(record),
            "Display record identity/layout mismatch"
        );
        anyhow::ensure!(
            record.get("layout_transition").is_none(),
            "Legacy identity transition requires canonical reconciliation"
        );
        #[allow(unused_mut)]
        let Some(mut public) = Self::compact(record) else {
            return Self::deferred(key, record);
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if public["_listing"]["live_public"] == true
            || public["_listing"]["pending_launch"] == true
            || public["_listing"]["finished_children_digest"].is_string()
            || public["_listing"]["working_children_digest"].is_string()
        {
            use process_index::pins::{FIELD, Pin};
            if let Some(pin) = Pin::display_seed(record) {
                public[FIELD] = serde_json::to_value(pin)?;
            }
            public["_listing"]["process_pin_checked"] = json!(true);
            let extended = Self::envelope(&public)?;
            if extended.len() <= SEED_BYTES {
                return Ok(extended);
            }
            // This optional evidence must never invalidate a previously
            // representable seed. Keep the legacy shape at the byte boundary.
            public.as_object_mut().unwrap().remove(FIELD);
            let classification = public["_listing"].as_object_mut().unwrap();
            classification.remove("process_pin_checked");
            classification.remove("pending_launch");
            classification.remove("finished_children_digest");
            classification.remove("working_children_digest");
        }
        let encoded = Self::envelope(&public)?;
        if encoded.len() > SEED_BYTES {
            // Escaping, keys and envelope overhead count against the wire bound.
            return Self::deferred(key, record);
        }
        Ok(encoded)
    }

    // Capacity is the only reason for None. Never turn identity, layout,
    // serialization or source errors into permission to use a partial row.
    fn compact(record: &Value) -> Option<Value> {
        // Check cardinality before walking the roster for classification.
        for field in ROSTERS {
            if record[field]
                .as_object()
                .is_some_and(|entries| entries.len() > 128)
            {
                return None;
            }
        }
        let mut remaining = SEED_BYTES;
        let mut out = serde_json::Map::new();
        for key in [
            "version",
            "layout",
            "name",
            "journal_name",
            "session_id",
            "run_id",
            "conversation_id",
            "launch_id",
            "launch_label",
            "terminal_name",
            "pane",
            "agent",
            "backend",
            "activity",
            "phase",
            "state",
            "conversation_state",
            "created",
            "updated",
            "pid",
            "process_start",
            "supervisor_pid",
            "supervisor_start",
            "cwd",
            "launch_dir",
            "model",
            "effort",
            "last_event_at",
            "recovery_user_at",
            "recovery_success_at",
            "recovery_cancel_at",
            "keep_warm_prompt_at",
            "turn_started",
            "auth_required",
            "reply_at",
            "last_main_progress_at",
            "compaction_started",
            "attention_started",
            "main_done",
            "paused",
            "starting",
            "clearing",
            "resuming",
            "rename_shadow",
            "rename_target",
            "kimi_native_roster",
            "subagent_groups_complete",
            "subagents_completed_pruned",
            "subagents_ended_pruned",
            "attention_id",
            "reply_id",
            "last_reply_at",
            "last_error",
            "completion",
            "startup_kind",
            "cache_hint",
            "context_window",
            "context_tokens",
            "context_percent",
            "goal",
            "goal_progress",
            "account_id",
            "agent_home",
            "supervisor",
            "hgs",
            "expected_id",
            "requested_id",
            "run_identity_version",
            "error",
            "error_kind",
            "provider_error",
            "transcript",
            "model_source_path",
            "model_source_offset",
            "switch_effort_offset",
            "effort_source_path",
            "effort_source_offset",
            "fork_parent_id",
            "fork_source_name",
            "completion_source",
            "completion_reason",
            "exit_code",
            "termination_signal",
            "resume_pending",
            "cleared_conversations",
            "service",
            "instance_id",
            "permissions_pending",
            "permission_mode",
        ] {
            if let Some(value) = record.get(key) {
                charge(value, &mut remaining)?;
                out.insert(key.into(), value.clone());
            }
        }
        // Public availability depends on the presence of launch arguments,
        // never on a cached recipe granting authority. Do not retain argv.
        if record["base"].is_array() {
            out.insert("base".into(), json!([]));
        }
        // This legacy public field is complete, never clipped into a different
        // request. Large values require the original bounded canonical overlay.
        let recovery_needs_canonical = if let Some(value) = record.get("recovery_user_text") {
            let fits = match value.as_str() {
                Some(text) => text.len() <= SEED_BYTES / 2,
                None => charge(value, &mut remaining).is_some(),
            };
            if fits {
                out.insert("recovery_user_text".into(), value.clone());
            }
            !fits
        } else {
            false
        };
        let private_transition = [
            "pausing",
            "terminating",
            "original_owner",
            "clear_context_request",
            "restore_archive_cleanup",
            "restore_archive_clear_source",
            "restore_archive_id",
        ]
        .iter()
        .any(|key| record.get(*key).is_some());
        let public_run = matches!(string(record,"agent"),"claude"|"codex")
                && string(record,"expected_id").is_empty()
                && string(record,"error").is_empty()
                && ["expected_id","error"].iter().all(|key|record[*key].is_null()||record[*key].is_string())
                && ["paused","starting","clearing","resuming"].iter()
                    .all(|key|record[*key].is_null() || record[*key]==false)
                && !recovery_needs_canonical && !private_transition && !resume_input::pending(record) && !resume_input::fork_pending(record)
                && !["pending_approval","pending_approval_at","pending_child_approvals","child_approval_overflow","exited_at","session_end","permissions_pending","startup_choice"]
                    .iter().any(|key|record.get(*key).is_some())
                && (record["pending_questions"].is_null() || record["pending_questions"].as_object().is_some_and(|questions|questions.is_empty()));
        let live = public_run && matches!(string(record,"phase"),"idle"|"working"|"tool")
            && matches!(string(record,"activity"),"idle"|"busy")
            && !string(record,"conversation_id").is_empty();
        out.insert("_listing".into(),json!({
            // A parent always needs the original canonical overlay, even if
            // its own progress can be published within the same generation.
            "live_public":live && (record["subagents"].is_null() || record["subagents"].as_object().is_some_and(|children|children.is_empty())),
            "requires_canonical":recovery_needs_canonical || private_transition || resume_input::pending(record) || resume_input::fork_pending(record)
                || record["agent"]=="kimi" || record["subagents"].as_object().is_some_and(|children|children.values().any(|child| ["working","finished"].contains(&string(child,"state")))),
            "system_prompt":journal::system_prompt(string(record,"prompt")).is_some(),
        }));
        // The recipe is private. Cache only the display decision for launches
        // that might need a Saved row before their first native event.
        if record["startup_kind"] == "new" && string(record, "conversation_id").is_empty() {
            out.get_mut("_listing").unwrap()["saved_before_first_message"] =
                json!(lifecycle::saved_before_first_message(record));
            // Preserve a pin only after the actual child has been published.
            // The supervisor's first write cannot qualify. This never makes
            // an unconfirmed launch eligible for live activity projection.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if public_run && record["phase"] == "unknown" && record["activity"] == "unknown"
                && (record["conversation_id"].is_null() || record["conversation_id"] == "")
                && ["active_tools", "subagents"].iter()
                    .all(|k| record[*k].is_null() || record[*k].as_object().is_some_and(|v| v.is_empty()))
                && process_index::pins::Pin::display_seed(record).is_some()
            {
                out.get_mut("_listing").unwrap()["pending_launch"] = json!(true);
            }
        }
        for (key, fields) in [
            (
                "pending_settings",
                &["request_id", "model", "effort", "speed"][..],
            ),
            ("resume_settings", &["model", "speed"][..]),
            (
                "session_end",
                &["at", "run_id", "conversation_id", "reason"][..],
            ),
        ] {
            if record.get(key).is_some() {
                out.insert(key.into(), selected(&record[key], fields, &mut remaining)?);
            }
        }
        for key in ["prompt", "last_message"] {
            if record.get(key).is_some() {
                out.insert(key.into(), json!(journal::clipped(&record[key], 240)));
            }
        }
        if record["keep_warm_quiet"].is_object() {
            out.insert(
                "keep_warm_quiet".into(),
                json!({
            "prompt":journal::clipped(&record["keep_warm_quiet"]["prompt"],240),
            "last_message":journal::clipped(&record["keep_warm_quiet"]["last_message"],240)}),
            );
        }
        for (key, fields) in [
            ("worktree_owner", &["id"][..]),
            (person_turn::ADVISOR_CODEX_TURN, &["run_id", "conversation_id", "native_turn"][..]),
            ("account_binding", &["id", "home", "agent"][..]),
            (
                "parent",
                &[
                    "schema",
                    "machine",
                    "host",
                    "name",
                    "session_id",
                    "run_id",
                    "conversation_id",
                    "source",
                    "at",
                ][..],
            ),
        ] {
            if record[key].is_object() {
                out.insert(key.into(), selected(&record[key], fields, &mut remaining)?);
            }
        }
        let mut child_detail_needs_canonical = false;
        for (key, fields) in [
            ("active_tools", &["name", "detail", "started"][..]),
            (
                "subagents",
                &[
                    "id",
                    "name",
                    "state",
                    "display_state",
                    "provider",
                    "external",
                    "announced",
                    "model",
                    "reply_id",
                    "native_roster",
                    "revived_at",
                    "last_event_at",
                    "started",
                    "ended",
                    "current_tool",
                    "tool_detail",
                    "prompt",
                    "description",
                    "attention_id",
                    "detail",
                    "updated",
                    "completion_source",
                    "tracking_evidence",
                    "process_state",
                ][..],
            ),
            (
                "subagent_groups",
                &[
                    "active_count",
                    "total_count",
                    "completed_count",
                    "unknown_count",
                    "name",
                    "profile",
                    "started",
                    "label",
                    "detail",
                    "updated",
                ][..],
            ),
        ] {
            if let Some(values) = record[key].as_object() {
                let mut result = serde_json::Map::new();
                for (id, value) in values {
                    if id.len() > 2048 {
                        return None;
                    }
                    remaining = remaining.checked_sub(id.len())?;
                    let child = if key == "subagents"
                        && value["detail"]
                            .as_str()
                            .is_some_and(|text| text.len() > FIELD_BYTES)
                    {
                        // Native replies are bounded in characters and may be
                        // larger than this compact field's byte bound. Retain
                        // the canonical text; every listing path must read it
                        // before this incomplete hint can become a public row.
                        child_detail_needs_canonical = true;
                        let fields = fields
                            .iter()
                            .copied()
                            .filter(|field| *field != "detail")
                            .collect::<Vec<_>>();
                        selected(value, &fields, &mut remaining)?
                    } else {
                        selected(value, fields, &mut remaining)?
                    };
                    result.insert(id.clone(), child);
                }
                out.insert(key.into(), Value::Object(result));
            }
        }
        if child_detail_needs_canonical {
            let classification = out.get_mut("_listing").expect("projector classification");
            classification["requires_canonical"] = json!(true);
            classification["live_public"] = json!(false);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if live && !child_detail_needs_canonical && record["agent"] == "codex" {
            if let Some((field, digest)) = children_digest(record) {
                out.get_mut("_listing").unwrap()[field] = json!(digest);
            }
        }
        let mut public = Value::Object(out);
        // These two legacy repairs are pure and bounded by the compact roster.
        // Native child/process reconciliation requires the selected canonical
        // overlay; it is never performed by a publisher or from cached pins.
        journal::repair_kimi_main(&mut public);
        journal::repair_claude_internal(&mut public);
        Some(public)
    }

    fn deferred(key: &Key, record: &Value) -> anyhow::Result<String> {
        // Keep only the identity and routing evidence needed before the
        // verified read. No actions, partial child sets or guessed statuses.
        let mut remaining = SEED_BYTES;
        let mut header = selected(
            record,
            &[
                "version",
                "layout",
                "name",
                "agent",
                "backend",
                "session_id",
                "run_id",
                "conversation_id",
                "terminal_name",
                "pane",
                "rename_shadow",
            ],
            &mut remaining,
        )
        .ok_or_else(|| anyhow::anyhow!("Display identity exceeds its bound"))?;
        if retired_agy::identity(record) {
            header["account_id"] = record["account_id"].clone();
        }
        anyhow::ensure!(key.matches(&header), "Display header identity changed");
        header["_listing"] = json!({
            "projection_deferred": true, "requires_canonical": true, "live_public": false,
            "exit_candidate": record["paused"] != true && (record["phase"] == "ended"
                || record["completion_reason"] == "clean_exit"
                || record["completion_reason"] == archive::EMPTY_CODEX_EXIT
                || archive::known_exit(record))
        });
        let encoded = Self::envelope(&header)?;
        anyhow::ensure!(
            encoded.len() <= SEED_BYTES,
            "Display identity exceeds its bound"
        );
        Ok(encoded)
    }

    fn envelope(public: &Value) -> anyhow::Result<String> {
        // Reuse the exact bytes covered by the digest in the stored seed.
        #[derive(Serialize)]
        struct Envelope {
            digest: String,
            record: Box<serde_json::value::RawValue>,
            version: u64,
        }
        let record = serde_json::value::to_raw_value(public)?;
        Ok(serde_json::to_string(&Envelope {
            digest: storage::label_key(record.get()),
            record,
            version: SEED_VERSION,
        })?)
    }

    pub fn decode(key: &Key, encoded: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(
            encoded.len() <= SEED_BYTES,
            "Display seed exceeds its bound"
        );
        key.validate()?;
        Self::checked_value(key, serde_json::from_str(encoded)?)
    }
    fn checked_value(key: &Key, value: Value) -> anyhow::Result<Value> {
        anyhow::ensure!(
            value["version"] == SEED_VERSION && key.matches(&value["record"]),
            "Display seed identity changed"
        );
        let digest = storage::label_key(&serde_json::to_string(&value["record"])?);
        anyhow::ensure!(
            value["digest"].as_str() == Some(digest.as_str()),
            "Display seed checksum mismatch"
        );
        Ok(value)
    }
}

const ROSTERS: [&str; 3] = ["active_tools", "subagents", "subagent_groups"];

/// Include even fields omitted by the display projection in the equality
/// check. The compact roster count was checked before reaching this point.
/// Failure to fit this optional evidence leaves the usual canonical seed.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn children_digest(record: &Value) -> Option<(&'static str, String)> {
    let children = record["subagents"].as_object()?;
    let groups = &record["subagent_groups"];
    if children.is_empty() || !(groups.is_null() || groups.as_object().is_some_and(|v| v.is_empty())) {
        return None;
    }
    let mut working = false;
    let mut remaining = SEED_BYTES;
    for (id, child) in children {
        if id.is_empty()
            || !child["display_state"].is_null() || !child["attention_id"].is_null()
            || !child["pending_approval"].is_null() || !child["pending_questions"].is_null()
        {
            return None;
        }
        match string(child, "state") {
            "finished" => (),
            "working" if tool_progress(child) => working = true,
            _ => return None,
        }
        remaining = remaining.checked_sub(id.len())?;
        charge(child, &mut remaining)?;
    }
    if working {
        // Cover every field, including private identities and the entire
        // finished roster. Only a verified working hook has volatile fields.
        // Borrow values after charging the full roster, before filtering.
        use std::collections::BTreeMap;
        let mut finished = BTreeMap::new();
        let mut active = BTreeMap::new();
        for (id, child) in children {
            if child["state"] == "finished" {
                finished.insert(id, child);
                continue;
            }
            let stable = child.as_object()?.iter().filter(|(field, _)| {
                !matches!(field.as_str(), "current_tool" | "detail" | "tracking_evidence" | "updated")
            }).collect::<BTreeMap<_, _>>();
            active.insert(id, stable);
        }
        let bytes = serde_json::to_string(&(finished, active)).ok()?;
        return (bytes.len() <= SEED_BYTES).then(|| ("working_children_digest", storage::label_key(&bytes)));
    }
    let bytes = serde_json::to_string(children).ok()?;
    (bytes.len() <= SEED_BYTES).then(|| ("finished_children_digest", storage::label_key(&bytes)))
}

// Keep this shape aligned with the PreToolUse/PostToolUse writer in journal.
// Other evidence may describe an exit, revival or a change of native identity.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn tool_progress(child: &Value) -> bool {
    let evidence = &child["tracking_evidence"];
    let Some(tool) = child["current_tool"].as_str() else { return false };
    let Some(started) = child["started"].as_f64() else { return false };
    child["state"] == "working" && child["announced"] == true
        && (child["external"].is_null() || child["external"] == false)
        && ["completion_source", "ended", "process_state", "process_unknown", "process_display_state"]
            .iter().all(|key| child[*key].is_null())
        && child.get("detail").is_none_or(Value::is_string)
        && evidence.as_object().is_some_and(|fields| fields.len() == 3)
        && evidence["source"] == "hook" && evidence["at"] == child["updated"]
        && started > 0.0 && evidence["at"].as_f64().is_some_and(|at| at >= started)
        && match string(evidence, "kind") {
            "PreToolUse" => !tool.is_empty(),
            "PostToolUse" => tool.is_empty(),
            _ => false,
        }
}

pub(super) fn deferred(record: &Value) -> bool {
    let classification = &record["_listing"];
    // Existing v4 snapshots can have a roster-specific marker.
    classification["projection_deferred"] == true
        || classification["active_tools_deferred"] == true
        || classification["subagents_deferred"] == true
        // Older v4 seeds stripped the recipe without recording the decision.
        || (record["startup_kind"] == "new" && string(record, "conversation_id").is_empty()
            && !classification["saved_before_first_message"].is_boolean())
}

// Only the display-page reader accepts the distinct damaged-file envelope.
// Canonical and selected-binding readers keep Seed::decode's binding contract.
pub(super) fn display_decode(key: &Key, encoded: &str) -> anyhow::Result<Value> {
    anyhow::ensure!(
        encoded.len() <= SEED_BYTES,
        "Display seed exceeds its bound"
    );
    key.validate()?;
    let value: Value = serde_json::from_str(encoded)?;
    if value.get("damaged").is_some() {
        super::damage::decode(key, value)
    } else {
        Seed::checked_value(key, value)
    }
}
fn selected(value: &Value, fields: &[&str], remaining: &mut usize) -> Option<Value> {
    let mut result = serde_json::Map::new();
    for field in fields {
        if let Some(value) = value.get(*field) {
            charge(value, remaining)?;
            result.insert((*field).into(), value.clone());
        }
    }
    Some(Value::Object(result))
}

// Bound work before cloning repeated fields. The final serialized envelope
// is independently checked, including JSON escaping and structural bytes.
fn charge(value: &Value, remaining: &mut usize) -> Option<()> {
    fn visit(v: &Value, bytes: &mut usize, nodes: &mut usize, depth: usize) -> Option<()> {
        if depth > 8 {
            return None;
        }
        *nodes = nodes.checked_sub(1)?;
        let length = match v {
            Value::String(s) => s.len(),
            Value::Array(a) => {
                for v in a {
                    visit(v, bytes, nodes, depth + 1)?;
                }
                0
            }
            Value::Object(o) => {
                for (k, v) in o {
                    *bytes = bytes.checked_sub(k.len())?;
                    visit(v, bytes, nodes, depth + 1)?;
                }
                0
            }
            _ => 8,
        };
        *bytes = bytes.checked_sub(length)?;
        Some(())
    }
    let mut bytes = FIELD_BYTES;
    let mut nodes = 256;
    visit(value, &mut bytes, &mut nodes, 0)?;
    *remaining = remaining.checked_sub(FIELD_BYTES - bytes + 256 - nodes)?;
    Some(())
}
