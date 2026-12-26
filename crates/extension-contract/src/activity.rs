//! Group membership uses exact public event kinds. The desktop normalizes
//! events and renders counts without delivering events to a package.
use super::{label, Error, Result};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

pub const ACTIVITY_KINDS: &[&str] = &[
    "UserPromptSubmit",
    "AgentMessage",
    "TurnStarted",
    "Stop",
    "StopFailure",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "PermissionResult",
    "SubagentStart",
    "SubagentStop",
    "Interrupt",
    "CompactFailure",
    "ToolProgress",
    "CommandExecution",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityRules {
    pub display: String,
    pub groups: Vec<ActivityGroup>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityGroup {
    pub id: String,
    pub kinds: Vec<String>,
}

// A key present with null is invalid even for a query that omits rules.
pub(super) fn present<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<ActivityRules>, D::Error> {
    ActivityRules::deserialize(input).map(Some)
}

impl ActivityRules {
    pub(super) fn validate(&self) -> Result<()> {
        if self.groups.len() > 4 {
            return Err(Error::Limit);
        }
        if self.groups.is_empty()
            || !matches!(self.display.as_str(), "bars" | "counts" | "percentage")
        {
            return Err(Error::Invalid);
        }
        let mut ids = BTreeSet::new();
        let mut kinds = BTreeSet::new();
        for group in &self.groups {
            if group.kinds.len() > 8 {
                return Err(Error::Limit);
            }
            if !label(&group.id) || !ids.insert(&group.id) || group.kinds.is_empty() {
                return Err(Error::Invalid);
            }
            for kind in &group.kinds {
                if !ACTIVITY_KINDS.contains(&kind.as_str()) || !kinds.insert(kind.as_str()) {
                    return Err(Error::Invalid);
                }
            }
        }
        // Distinct, nonempty groups and globally unique kinds make these
        // two singletons. IDs and display order never choose the numerator.
        if self.display == "percentage"
            && (self.groups.len() != 2
                || kinds != BTreeSet::from(["PostToolUse", "PostToolUseFailure"]))
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
