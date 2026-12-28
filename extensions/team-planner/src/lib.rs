//! Read-only compatibility for stored `team.engine/1` plans. Each task
//! retains its original workflow, attempts and assignment history.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use zerus_extension_contract::{board::engine::Command, Engine, Workflow};

mod validation;

#[cfg(test)]
mod tests;

const MAX_TASKS: usize = 32;
const MAX_MEMBERS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Storage,
}

type Result<T> = std::result::Result<T, Error>;

/// The legacy board projection. Validate it after loading persisted data.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    tasks: Vec<Task>,
    members: Vec<Member>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Member {
    member_id: String,
    roles: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Blocked,
    Ready,
    Assigned,
    Working,
    Review,
    Accepted,
    Cancelled,
    Vacant,
    Escalated,
}

use Status::*;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Task {
    id: String,
    title: String,
    depends_on: Vec<String>,
    // Changing the active package must never change an existing task's
    // stages, role checks or return destinations.
    workflow: Workflow,
    roles: Vec<String>,
    status: Status,
    stage: u32,
    role: String,
    round: u32,
    // Assigned by the scheduler, before the worker gets a chance to start.
    // Survives a restart, role removal and the cancellation of a handoff.
    attempt: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    implementers: Vec<String>,
}

impl Task {
    fn eligible(&self, member: &Member) -> bool {
        let author = self.implementers.contains(&member.member_id);
        member.roles.contains(&self.role)
            && match self.role.as_str() {
                "reviewer" => !author,
                // Never evict an older author to make space for a new one.
                "developer" => author || self.implementers.len() < MAX_MEMBERS,
                _ => false,
            }
    }
}

impl Plan {
    // At most 32 vertices. A pass removes all tasks with resolved edges.
    // A missing dependency, duplicate ID or cycle leaves a nonempty residue.
    fn dag(&self) -> bool {
        let mut resolved = BTreeSet::new();
        while resolved.len() < self.tasks.len() {
            let before = resolved.len();
            for task in &self.tasks {
                if task.depends_on.iter().all(|id| resolved.contains(id)) {
                    resolved.insert(&task.id);
                }
            }
            if before == resolved.len() {
                return false;
            }
        }
        true
    }
}
