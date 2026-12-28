//! Read-only compatibility for existing package plans and their receipts.
use super::{json, uuid, Value, PAGE_SIZE};
use zerus_extension_contract::{
    board::engine::{receipt, task_id},
    Engine, Workflow,
};

pub(super) fn describe() -> Value {
    json!({
        "api":"team.engine/1","readOnly":true,
        "scope":"Existing board.tasks/1 installations only. Keep the installation pins and use private stdin for credentials.",
        "reads":{
            "plan":"Read the recorded plan and members. This host reports readOnly:true and scheduled:false.",
            "journal":"Use after:0, then next until it equals revision. Pin epoch on resume.",
            "receipt":"Look up an existing requestId. Never replay a command from a receipt."
        }
    })
}

fn shared_result(reply: &Value, task: &Value) -> bool {
    let Some(result) = task.get("teamResult") else {
        return true;
    };
    reply["protected"] == true
        && (reply["role"] == "lead"
            || (reply["role"] == "member" && reply["actor"] == task["memberId"]))
        && task["memberId"].as_str().is_some_and(uuid)
        && task["role"] == "developer"
        && matches!(task["status"].as_str(), Some("assigned" | "working"))
        && task["attempt"].as_u64().is_some_and(|n| n > 0)
        && result.as_object().is_some_and(|obj| obj.len() == 3)
        && matches!(
            result["state"].as_str(),
            Some("waiting" | "pending" | "in_progress" | "reported" | "accepted" | "cancelled")
        )
        && result["report"].is_boolean()
        && result["checkedAt"]
            .as_u64()
            .is_some_and(|n| (1..=8_640_000_000_000_000).contains(&n))
}

fn plan(r: &Value) -> bool {
    let Ok(workflow) = serde_json::from_value::<Workflow>(r["workflow"].clone()) else {
        return false;
    };
    let Ok(engine) = serde_json::from_value::<Engine>(r["engine"].clone()) else {
        return false;
    };
    engine.validate(&workflow).is_ok()
        && r["scheduled"].is_boolean()
        && r.get("readOnly")
            .is_none_or(|flag| *flag == true && r["scheduled"] == false)
        && r["plan"]["tasks"].as_array().is_some_and(|tasks| {
            tasks.len() <= 32
                && tasks.iter().all(|t| {
                    shared_result(r, t)
                        && t["id"].as_str().is_some_and(task_id)
                        && t["title"].is_string()
                        && t["attempt"].is_u64()
                        && t["dependsOn"].as_array().is_some_and(|deps| {
                            deps.len() <= 8 && deps.iter().all(|d| d.as_str().is_some_and(task_id))
                        })
                        && t["role"]
                            .as_str()
                            .is_some_and(|role| Engine::ROLES.contains(&role))
                        && t["stage"].as_u64().is_some_and(|n| (1..=12).contains(&n))
                        && matches!(
                            t["status"].as_str(),
                            Some(
                                "blocked"
                                    | "ready"
                                    | "vacant"
                                    | "assigned"
                                    | "working"
                                    | "review"
                                    | "escalated"
                                    | "accepted"
                                    | "cancelled"
                            )
                        )
                })
        })
        && r["plan"]["members"].as_array().is_some_and(|members| {
            members.len() <= 32
                && members
                    .iter()
                    .all(|m| m["memberId"].as_str().is_some_and(uuid) && m.get("token").is_none())
        })
}

pub(super) fn confirms(req: &Value, r: &Value, rev: u64) -> bool {
    match req["action"].as_str() {
        Some("plan") => plan(r),
        Some("journal") if r["protected"] == true => {
            let Some(mut last) = req["after"].as_u64().filter(|n| *n <= rev) else {
                return false;
            };
            let Some(events) = r["events"].as_array().filter(|v| v.len() <= PAGE_SIZE) else {
                return false;
            };
            for e in events {
                let Some(n) = e["revision"].as_u64().filter(|n| *n > last && *n <= rev) else {
                    return false;
                };
                if !receipt(e) {
                    return false;
                }
                last = n;
            }
            r["next"] == if events.len() == PAGE_SIZE { last } else { rev }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_status_is_optional_closed_and_scoped_to_the_assignment() {
        let id = "00000000-1111-4444-aaaa-000000000001";
        let member = json!({"protected":true,"actor":id,"role":"member"});
        let lead =
            json!({"protected":true,"actor":"00000000-1111-4444-aaaa-000000000002","role":"lead"});
        let task = json!({"memberId":id,"status":"working","role":"developer","attempt":1,
                          "teamResult":{"state":"reported","report":true,"checkedAt":42}});
        assert!(shared_result(&member, &task));
        assert!(shared_result(&lead, &task));
        assert!(shared_result(&lead, &json!({})));
        let mut other = lead.clone();
        other["role"] = json!("member");
        assert!(!shared_result(&other, &task));
        for (key, bad) in [
            ("report", json!("yes")),
            ("state", json!("done")),
            ("checkedAt", json!(0)),
            ("worker", json!(id)),
        ] {
            let mut changed = task.clone();
            changed["teamResult"][key] = bad;
            assert!(!shared_result(&member, &changed));
        }
        for (key, bad) in [
            ("role", json!("reviewer")),
            ("status", json!("cancelled")),
            ("attempt", json!(0)),
        ] {
            let mut changed = task.clone();
            changed[key] = bad;
            assert!(!shared_result(&lead, &changed));
        }
    }
}
