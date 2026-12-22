//! Bound list presentation after computing counts and attention identities.
//! Canonical data, internal summaries, seeds and selected inspection are unchanged.
use super::listing_fields::{clipped, label_key};
use serde_json::Value;

pub(super) const SELECTED_ONLY_FIELDS: [&str; 6] = [
    "recovery_user_text",
    "recovery_user_at",
    "recovery_success_at",
    "recovery_cancel_at",
    "keep_warm_prompt_at",
    "model_options",
];

const ROSTER_BYTES: usize = 64 << 10;
pub(super) const MAX_CHILDREN: usize = 256;

// Count encoded bytes without allocating a temporary copy of a large field.
struct Room(usize);

impl std::io::Write for Room {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(data.len())
            .ok_or(std::io::ErrorKind::WriteZero)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// A full inspection still owns every child. Use whole entries here, giving
// priority to approvals, other questions and running work over history.
pub(super) fn priority(child: &Value) -> u8 {
    if child["state"] == "approval" {
        return 0;
    }
    match child["display_state"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| child["state"].as_str())
    {
        Some("approval") => 0,
        Some("input" | "attention") => 1,
        Some("working") => 2,
        _ => 3,
    }
}

fn bound_roster(row: &mut serde_json::Map<String, Value>) {
    let Some(children) = row.get_mut("subagents").and_then(Value::as_object_mut) else {
        return;
    };
    if children.is_empty()
        || (children.len() <= MAX_CHILDREN
            && serde_json::to_writer(Room(ROSTER_BYTES), &*children).is_ok())
    {
        return;
    }
    let mut budget = ROSTER_BYTES - 2;
    let mut kept = serde_json::Map::new();
    for rank in 0..=3 {
        for (id, child) in children.iter_mut() {
            if kept.len() == MAX_CHILDREN || budget < 5 {
                break;
            }
            if priority(child) != rank || kept.contains_key(id) || id.len() > budget {
                continue;
            }
            // The tuple includes two delimiters and a comma, enough to
            // cover both the colon and separator in the output object.
            let mut room = Room(budget);
            if serde_json::to_writer(&mut room, &(id, &*child)).is_ok() {
                budget = room.0;
                kept.insert(id.clone(), child.take());
            }
        }
        if kept.len() == children.len() {
            break;
        }
    }
    let truncated = kept.len() < children.len();
    *children = kept;
    if truncated {
        row.insert("subagents_truncated".into(), Value::Bool(true));
    }
}

pub(super) fn project(rows: &mut [Value]) {
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        for key in SELECTED_ONLY_FIELDS {
            row.remove(key);
        }
        bound_roster(row);
        for key in [
            "current_tool",
            "tool_detail",
            "activity_summary",
            "activity_detail",
            "last_error",
        ] {
            if let Some(text) = row
                .get_mut(key)
                .filter(|v| v.as_str().is_some_and(|s| s.len() > 4096))
            {
                *text = Value::String(clipped(text, 512));
            }
        }
        if let Some(Value::String(id)) = row.get_mut("attention_id") {
            if id.len() > 4096 {
                *id = format!("sha256:{}", label_key(id));
            }
        }
        if let Some(previews) = row
            .get_mut("subagent_previews")
            .and_then(Value::as_array_mut)
        {
            previews.retain(|entry| serde_json::to_writer(Room(4096), entry).is_ok());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn large_rosters_keep_counts_questions_and_stable_display_identity() {
        let mut children = serde_json::Map::new();
        for i in 0..5000 {
            children.insert(
                format!("done-{i}"),
                json!({"state":"finished","detail":"界".repeat(240)}),
            );
        }
        children.insert(
            "z-approval".into(),
            json!({"state":"working","display_state":"approval","attention_id":"request"}),
        );
        children.insert("z-active".into(), json!({"state":"working"}));
        let mut row = json!({"subagents":children, "subagent_total_count":5002,
            "tool_detail":"界".repeat(80_000),"attention_id":"call".repeat(20_000)});
        project(std::slice::from_mut(&mut row));
        assert_eq!(row["subagent_total_count"], 5002);
        assert_eq!(row["subagents_truncated"], true);
        assert_eq!(row["subagents"]["z-approval"]["attention_id"], "request");
        assert_eq!(row["subagents"]["z-active"]["state"], "working");
        assert!(serde_json::to_vec(&row["subagents"]).unwrap().len() <= ROSTER_BYTES);
        assert!(row["attention_id"].as_str().unwrap().starts_with("sha256:"));
        assert!(row["tool_detail"].as_str().unwrap().ends_with('…'));
        let once = row.clone();
        project(std::slice::from_mut(&mut row));
        assert_eq!(row, once);
    }

    #[test]
    fn projection_removes_only_the_six_top_level_properties() {
        let source = json!({
            "name":"claude/example/session", "run_id":"run", "conversation_id":"conversation",
            "phase":"working", "activity":"busy", "reply_id":"reply",
            "pending_questions":[{"id":"question"}], "optional_questions_complete":true,
            "subagents":{"count":1}, "allowed_actions":["inspect"],
            "recovery":{"id":"job","state":"waiting","recovery_user_text":"nested unchanged"},
            "recovery_capability":true, "recovery_error_class":"quota",
            "model":"fixture-a", "effort":"high", "effort_options":["low","high"],
            "model_options":[{"id":"fixture-a","effort_options":["low","high"]}],
            "catalog":{"model_options":[{"id":"nested-kept"}]},
            "recovery_user_text":"quoted \"text\"\nКириллица", "recovery_user_at":1,
            "recovery_success_at":2, "recovery_cancel_at":3, "keep_warm_prompt_at":4,
            "recovery_future_field":"not a prefix filter"
        });
        let mut expected = source.clone();
        for key in SELECTED_ONLY_FIELDS {
            expected.as_object_mut().unwrap().remove(key);
        }
        let mut rows = vec![source.clone(), Value::Null];
        project(&mut rows);
        assert_eq!(rows, vec![expected, Value::Null]);
        assert_eq!(source["recovery_user_text"], "quoted \"text\"\nКириллица");
        assert_eq!(rows[0]["recovery"], source["recovery"]);
        let once = rows.clone();
        project(&mut rows);
        assert_eq!(rows, once);
    }
}
