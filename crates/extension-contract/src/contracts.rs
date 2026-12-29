//! Slot majors identify distinct interfaces. Within a major, additions raise
//! only that slot's minor. A package version orders updates, never host APIs.
use super::{Error, Manifest, Preview, Result, Widget, GROUPS, INSPECTOR, OVERVIEW, VIEW};
use serde::{Deserialize, Deserializer, Serialize};

pub const TOOL_PERCENTAGE_SINCE: u16 = 3;
pub const BOARD_WORKFLOW_SINCE: u16 = 1;
pub const TEAM_ENGINE_SINCE: u16 = 2;

#[derive(Debug, Serialize)]
pub struct SlotContract {
    pub slot: &'static str,
    pub minor: u16,
    pub queries: &'static [QueryContract],
}

#[derive(Debug, Serialize)]
pub struct QueryContract {
    pub query: &'static str,
    pub since: u16,
    pub permission: &'static str,
}

const fn query(query: &'static str, since: u16, permission: &'static str) -> QueryContract {
    QueryContract {
        query,
        since,
        permission,
    }
}

/// The same entries drive validation, the offline checker and Settings.
pub fn slot_contracts() -> &'static [SlotContract] {
    const SLOTS: &[SlotContract] = &[
        SlotContract {
            slot: OVERVIEW,
            minor: 0,
            queries: &[
                query("overview.attention/1", 0, "overview.attention.read/1"),
                query("overview.active/1", 0, "overview.active.read/1"),
                query("overview.all/1", 0, "overview.all.read/1"),
                query("overview.offline/1", 0, "overview.offline.read/1"),
            ],
        },
        SlotContract {
            slot: VIEW,
            minor: 0,
            queries: &[query("sessions.background/1", 0, "sessions.view.render/1")],
        },
        SlotContract {
            slot: INSPECTOR,
            minor: TOOL_PERCENTAGE_SINCE,
            queries: &[
                query("session.progress/1", 0, "session.progress.render/1"),
                query("session.subagents/1", 0, "session.subagents.render/1"),
                query("activity.breakdown/1", 1, "activity.breakdown.render/1"),
                query(GROUPS, 2, "activity.groups.render/1"),
            ],
        },
        SlotContract {
            slot: "teams.phase/1",
            minor: 0,
            queries: &[query("teams.progress/1", 0, "teams.progress.render/1")],
        },
        SlotContract {
            slot: "workspace.page/1",
            minor: TEAM_ENGINE_SINCE,
            queries: &[query("board.tasks/1", 0, "board.tasks.render/1")],
        },
        SlotContract {
            slot: "session.tab/1",
            minor: 0,
            queries: &[query("board.assigned/1", 0, "board.assigned.render/1")],
        },
        SlotContract {
            slot: "session.widget/1",
            minor: 0,
            queries: &[query(Widget::QUERY, 0, "activity.counts.render/1")],
        },
    ];
    SLOTS
}

pub(super) fn lookup(
    slot: &str,
    query: &str,
) -> Result<(&'static SlotContract, &'static QueryContract)> {
    let contract = slot_contracts()
        .iter()
        .find(|row| row.slot == slot)
        .ok_or(Error::Incompatible)?;
    let entry = contract
        .queries
        .iter()
        .find(|row| row.query == query)
        .ok_or(Error::Incompatible)?;
    Ok((contract, entry))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Minimum {
    slot: String,
    minor: u16,
}

// An absent field preserves every original package fingerprint. Explicit
// null or [] must not canonicalize to the absent spelling.
pub(super) fn present<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Vec<Minimum>>, D::Error> {
    Vec::deserialize(input).map(Some)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
pub struct SlotRequirement {
    pub slot: &'static str,
    pub required: u16,
    pub supported: u16,
}

impl SlotRequirement {
    pub fn compatible(&self) -> bool {
        self.required <= self.supported
    }
}

impl Manifest {
    /// Check the full declaration, even when some minimum is too high.
    /// This result is diagnostic only. Admission still requires validate().
    pub fn slot_requirements(&self) -> Result<Vec<SlotRequirement>> {
        self.validate_declarations()?;
        let mut rows = Vec::<SlotRequirement>::new();
        for item in &self.contributes {
            let (contract, query) = lookup(&item.slot, &item.query)?;
            // Implicit floors apply only to the options actually used.
            let required = if item.engine.is_some() {
                TEAM_ENGINE_SINCE
            } else if item.workflow.is_some() {
                BOARD_WORKFLOW_SINCE
            } else if item
                .rules
                .as_ref()
                .is_some_and(|r| r.display == "percentage")
            {
                TOOL_PERCENTAGE_SINCE
            } else {
                query.since
            };
            if let Some(row) = rows.iter_mut().find(|row| row.slot == contract.slot) {
                row.required = row.required.max(required);
            } else {
                rows.push(SlotRequirement {
                    slot: contract.slot,
                    required,
                    supported: contract.minor,
                });
            }
        }
        if let Some(minimum) = &self.requires.minimum {
            if minimum.is_empty() || minimum.len() > rows.len() {
                return Err(Error::Invalid);
            }
            // Advance in contribution order so duplicate, surplus and
            // reordered declarations cannot acquire independent meanings.
            let mut slots = rows.iter_mut();
            for entry in minimum {
                let row = slots
                    .find(|row| row.slot == entry.slot)
                    .ok_or(Error::Invalid)?;
                if entry.minor == 0 {
                    return Err(Error::Invalid);
                }
                row.required = row.required.max(entry.minor);
            }
        }
        Ok(rows)
    }
}

/// A valid but unsupported minor remains inspectable without producing an
/// installable Preview. Unknown semantics and invalid grants still fail.
pub fn compatibility(text: &str) -> Result<Vec<SlotRequirement>> {
    Preview::decode(text)?.slot_requirements()
}
