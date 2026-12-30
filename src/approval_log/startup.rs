//! Child and team startup reservations share a native question identity.
//! Ordinary automatic tool approvals cannot reserve these prompts.
use super::*;

/// An exact child launch reserves the same native identity as other
/// delegations. A second path to the same question can never replay it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn begin_child(db: &mut Connection, mut payload: Value, hooks: bool) -> Result<Value> {
    let (kind, answers) = if hooks {
        (
            "child_hook_trust",
            hook_answers(&payload, "child_hook_trust"),
        )
    } else {
        ("child_folder_trust", folder_answers(&payload, true))
    };
    let Some(answers) = answers else {
        return Ok(json!({"eligible":false}));
    };
    payload["categories"] = json!([kind]);
    reserve(db, &payload, answers, true)
}

/// Only Zerus's own prelaunch record with exact hook keys and hashes
/// is eligible. A native hook review panel is never answered.
pub(super) fn hook_answers(payload: &Value, source: &str) -> Option<Value> {
    let q = &payload["question"];
    if payload["provider"] != "codex"
        || q["source"] != source
        || q["can_answer"] != false
        || !q["question_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("hooks:"))
    {
        return None;
    }
    let hooks = q["hooks"].as_array()?;
    if hooks.is_empty()
        || !hooks.iter().all(|hook| {
            hook.as_object().is_some_and(|o| o.len() == 2)
                && hook["key"].as_str().is_some_and(|key| !key.is_empty())
                && hook["hash"]
                    .as_str()
                    .is_some_and(|hash| hash.starts_with("sha256:"))
        })
    {
        return None;
    }
    let items = q["questions"].as_array()?;
    if items.len() != 1 || items[0]["id"] != "hooks_trust" {
        return None;
    }
    Some(json!([]))
}

pub(super) fn folder_answers(payload: &Value, child: bool) -> Option<Value> {
    let q = &payload["question"];
    let (source, transport, id, label) = match payload["provider"].as_str()? {
        "claude" => (
            "claude_folder_trust",
            "claude_tui",
            "trust_1",
            "Yes, I trust this folder",
        ),
        "codex" => (
            "codex_folder_trust",
            "codex_tui",
            "trust_0",
            "Trust and continue",
        ),
        "kimi" => (
            "kimi_folder_trust",
            "kimi_tui",
            "trust_0",
            "Trust this folder",
        ),
        _ => return None,
    };
    if q["source"] != source
        || q["answer_transport"] != transport
        || q["can_answer"] != true
        // A startup card has no conversation yet: the producers copy the
        // record's null, which is the same identity as "" (zerus-63rru.60).
        || crate::state::native_identity(q, "conversation_id") != Some("")
    {
        return None;
    }
    let items = q["questions"].as_array()?;
    let claude_repository = child
        && source == "claude_folder_trust"
        && items.first()?["question"] == "Trust this Git repository?";
    let label = if claude_repository {
        crate::state::claude_repository_choice(&items[0], payload["scope"].as_str()?)?
    } else {
        label
    };
    if items.len() != 1
        || items[0]["id"] != "trust"
        || (items[0]["question"] != "Trust this folder?"
            && !claude_repository
            && !(q["source"] == "codex_folder_trust"
                && items[0]["question"] == "Trust this Git repository?"))
        || items[0]["multi_select"] == true
        || items[0]["allow_other"] == true
    {
        return None;
    }
    let options = items[0]["options"].as_array()?;
    if options.iter().filter(|o| o["id"] == id).count() != 1
        || options.len() != 2
        || options
            .iter()
            .filter(|o| {
                o["id"] == id
                    && (o["label"] == label
                        || source == "kimi_folder_trust" && o["label"] == "Trust and continue")
            })
            .count()
            != 1
    {
        return None;
    }
    Some(json!([{"question_id":"trust","selected_option_ids":[id],"text":""}]))
}
