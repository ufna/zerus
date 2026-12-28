//! Wire format of legacy package plans and their saved decisions.
use super::{invalid, uuid, valid_text, Invalid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "op",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Command {
    Staff {
        member_id: String,
        roles: Vec<String>,
    },
    Create {
        task: String,
        title: String,
        depends_on: Vec<String>,
    },
    Edit {
        task: String,
        depends_on: Vec<String>,
    },
    Assign {
        task: String,
        member_id: String,
    },
    Tick {},
    Archive {},
    Schedule {
        enabled: bool,
    },
    Start {
        task: String,
        attempt: u32,
    },
    Submit {
        task: String,
        attempt: u32,
        note: String,
    },
    Accept {
        task: String,
        attempt: u32,
    },
    Return {
        task: String,
        attempt: u32,
        note: String,
    },
    Cancel {
        task: String,
    },
    Restart {
        task: String,
    },
}

pub fn task_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

impl Command {
    pub fn task(&self) -> Option<&str> {
        use Command::*;
        match self {
            Staff { .. } | Schedule { .. } | Tick {} | Archive {} => None,
            Create { task, .. }
            | Assign { task, .. }
            | Edit { task, .. }
            | Start { task, .. }
            | Submit { task, .. }
            | Accept { task, .. }
            | Return { task, .. }
            | Cancel { task }
            | Restart { task } => Some(task),
        }
    }
    pub fn validate(&self) -> Result<(), Invalid> {
        use Command::*;
        if self.task().is_some_and(|s| !task_id(s)) {
            return Err(invalid(
                "$.engine.task",
                "Use a 1–64 character lowercase task key.",
            ));
        }
        let unique = |ids: &[String]| ids.iter().collect::<BTreeSet<_>>().len() == ids.len();
        match self {
            Assign { member_id, .. } if !uuid(member_id) => {
                return Err(invalid("$.engine.memberId", "Use an active member ID."))
            }
            Staff { member_id, roles } => {
                if !uuid(member_id)
                    || roles.len() > 2
                    || !unique(roles)
                    || roles
                        .iter()
                        .any(|r| !crate::Engine::ROLES.contains(&r.as_str()))
                {
                    return Err(invalid("$.engine.roles","Use an active member ID and distinct developer or reviewer roles. Use [] to remove roles."));
                }
            }
            Create { title, .. } if !valid_text(title, 160, false) => {
                return Err(invalid(
                    "$.engine.title",
                    "Use a trimmed single line of up to 160 characters.",
                ))
            }
            Edit { task, depends_on }
            | Create {
                task, depends_on, ..
            } => {
                if depends_on.len() > 8
                    || !unique(depends_on)
                    || depends_on.iter().any(|s| !task_id(s) || s == task)
                {
                    return Err(invalid(
                        "$.engine.dependsOn",
                        "Choose at most eight distinct prerequisites, excluding this task.",
                    ));
                }
            }
            Submit { note, .. } | Return { note, .. } if !valid_text(note, 500, true) => {
                return Err(invalid(
                    "$.engine.note",
                    "Supply a trimmed note of up to 500 characters.",
                ))
            }
            Submit { attempt: 0, .. }
            | Return { attempt: 0, .. }
            | Start { attempt: 0, .. }
            | Accept { attempt: 0, .. } => {
                return Err(invalid(
                    "$.engine.attempt",
                    "Pin the positive assignment number from plan.",
                ))
            }
            _ => (),
        }
        Ok(())
    }
}

/// Accept only the fields produced by the legacy writer. The native exporter
/// and CLI both expose the original receipt after validating it here.
pub fn receipt(r: &Value) -> bool {
    let Some(fields) = r.as_object() else {
        return false;
    };
    let Ok(cmd) = serde_json::from_value::<Command>(r["command"].clone()) else {
        return false;
    };
    let create = matches!(cmd, Command::Create { .. });
    let assigned = matches!(cmd, Command::Tick {} | Command::Assign { .. });
    if cmd.validate().is_err()
        || !fields.keys().all(|key| match key.as_str() {
            "action" | "revision" | "requestId" | "actor" | "background" | "command" | "digest"
            | "op" | "task" => true,
            "workflow" | "roles" => create,
            "assignments" => assigned,
            _ => false,
        })
        || !r["revision"]
            .as_u64()
            .is_some_and(|n| (1..=super::MAX_REVISION).contains(&n))
        || !r["digest"].as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
        || r["action"] != "engine"
        || r["op"] != r["command"]["op"]
        || r.get("task") != r["command"].get("task")
        || !r["requestId"].as_str().is_some_and(uuid)
        || !r["actor"].as_str().is_some_and(|s| s == "owner" || uuid(s))
        || !r["background"].is_boolean()
        || r["background"] == true && r["op"] != "tick"
    {
        return false;
    }
    if create {
        let Ok(workflow) = serde_json::from_value::<crate::Workflow>(r["workflow"].clone()) else {
            return false;
        };
        return workflow.validate().is_ok()
            && r["roles"].as_array().is_some_and(|roles| {
                roles.len() == workflow.stages.len()
                    && roles.first().is_some_and(|v| v == "developer")
                    && roles.last().is_some_and(|v| v == "reviewer")
                    && roles.iter().all(|v| {
                        v.as_str()
                            .is_some_and(|role| crate::Engine::ROLES.contains(&role))
                    })
            });
    }
    if assigned {
        return r["assignments"].as_array().is_some_and(|rows| {
            let mut ids = BTreeSet::new();
            let mut workers = BTreeSet::new();
            let exact = match &cmd {
                Command::Assign { task, member_id } => {
                    rows.len() == 1 && rows[0]["task"] == *task && rows[0]["memberId"] == *member_id
                }
                _ => true,
            };
            exact
                && rows.len() <= 32
                && rows.iter().all(|row| {
                    row.as_object().is_some_and(|fields| fields.len() == 4)
                        && row["task"]
                            .as_str()
                            .is_some_and(|id| task_id(id) && ids.insert(id))
                        && row["memberId"]
                            .as_str()
                            .is_some_and(|id| uuid(id) && workers.insert(id))
                        && row["attempt"]
                            .as_u64()
                            .is_some_and(|n| (1..=u64::from(u32::MAX)).contains(&n))
                        && row["stage"].as_u64().is_some_and(|n| (1..=12).contains(&n))
                })
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn assignment_receipt_requires_the_selected_worker_exactly_once() {
        let id = "00000000-1111-4444-aaaa-000000000001";
        let a = json!({"task":"review","memberId":id,"attempt":1,"stage":1});
        let mut r = json!({"revision":7,"background":false,"digest":"a".repeat(64),"requestId":id,"actor":"owner","action":"engine","task":"review","op":"assign",
            "command":{"op":"assign","task":"review","memberId":id},"assignments":[a]});
        assert!(receipt(&r));
        for rows in [
            json!([]),
            json!([a, a]),
            json!([{"task":"other","memberId":id,"attempt":1,"stage":1}]),
            json!([{"task":"review","memberId":id,"attempt":1,"stage":1,"token":"extra"}]),
            json!([{"task":"review","memberId":id,"attempt":4294967296u64,"stage":1}]),
        ] {
            r["assignments"] = rows;
            assert!(!receipt(&r));
        }
    }

    #[test]
    fn only_create_carries_a_complete_workflow_and_matching_roles() {
        let r = json!({
            "action":"engine","op":"create","revision":2,"task":"draft","actor":"owner",
            "background":false,"requestId":"10000000-1111-4444-aaaa-000000000001",
            "digest":"3".repeat(64),"roles":["developer","reviewer"],
            "command":{"op":"create","task":"draft","title":"Draft","dependsOn":[]},
            "workflow":{"api":"board.workflow/1","maxRounds":2,"stages":[
                {"id":"write","onReturn":"write"},{"id":"check","onReturn":"write"}
            ]}
        });
        assert!(receipt(&r));
        for field in ["task", "workflow", "roles", "requestId", "revision"] {
            let mut changed = r.clone();
            changed.as_object_mut().unwrap().remove(field);
            assert!(!receipt(&changed), "{field}");
        }
        for path in ["", "/command", "/workflow", "/workflow/stages/1"] {
            let mut changed = r.clone();
            changed.pointer_mut(path).unwrap()["token"] = json!("extra");
            assert!(!receipt(&changed), "{path}");
        }
        for (field, bad) in [
            ("roles", json!(["reviewer", "developer"])),
            ("roles", json!(["developer", "reviewer", "reviewer"])),
            ("roles", json!(["developer",{"token":"extra"}])),
            ("assignments", json!([])),
            ("revision", json!(0)),
            ("revision", json!(super::super::MAX_REVISION + 1)),
            ("requestId", json!("bad")),
            ("digest", json!("G".repeat(64))),
            ("background", json!(true)),
        ] {
            let mut changed = r.clone();
            changed[field] = bad;
            assert!(!receipt(&changed), "{field}");
        }
    }

    #[test]
    fn historical_background_ticks_require_exact_assignment_list() {
        let r = json!({
            "action":"engine","op":"tick","revision":3,
            "actor":"40000000-1111-4444-aaaa-000000000001",
            "background":true,"requestId":"10000000-1111-4444-aaaa-000000000001",
            "digest":"3".repeat(64),"command":{"op":"tick"},"assignments":[]
        });
        assert!(receipt(&r));
        for field in ["workflow", "roles", "task", "assignments"] {
            let mut changed = r.clone();
            changed[field] = Value::Null;
            assert!(!receipt(&changed), "{field}");
        }
    }

    #[test]
    fn duplicate_and_surplus_fields_are_rejected() {
        for s in [
            r#"{"op":"tick","actor":"owner"}"#,
            r#"{"op":"tick","op":"start"}"#,
            r#"{"op":"schedule","enabled":true,"enabled":false}"#,
            r#"{"op":"start","task":"x","attempt":1,"task":"y"}"#,
        ] {
            assert!(serde_json::from_str::<Command>(s).is_err());
        }
    }
}
