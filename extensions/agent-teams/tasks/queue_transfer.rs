//! An exclusive, reversible loan of a dependency-closed part of a queue.
//! Keep the ordinary task writer authoritative. External results are owner
//! notes, so the corresponding nodes need explicit release before reissue.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const MAX_NODES: usize = 16;

// Keep the one-report storage readable on its own. Reference the exact park
// request in the same transaction instead of maintaining another graph copy.
const QUEUE_OBJECTS: &[(&str, &str, &str)] = &[
    (
        "team_queue_holds",
        "table",
        "CREATE TABLE team_queue_holds(
 team TEXT PRIMARY KEY REFERENCES teams(id), transfer TEXT NOT NULL UNIQUE,
 revision INTEGER NOT NULL, digest TEXT NOT NULL)",
    ),
    (
        "team_queue_paused",
        "trigger",
        "CREATE TRIGGER team_queue_paused BEFORE UPDATE ON teams
 WHEN EXISTS(SELECT 1 FROM team_queue_holds WHERE team=OLD.id AND revision<=OLD.revision)
 BEGIN SELECT RAISE(ABORT,'Reclaim the queue before changing this team'); END",
    ),
    (
        "team_queue_intake",
        "trigger",
        "CREATE TRIGGER team_queue_intake BEFORE INSERT ON person_action_originals
 WHEN EXISTS(SELECT 1 FROM team_queue_holds WHERE team=NEW.team)
 BEGIN SELECT RAISE(ABORT,'Reclaim the queue before adding a task'); END",
    ),
];

#[derive(Serialize)]
pub(crate) struct QueueHold {
    pub(in crate::teams::ops) transfer: String,
    revision: u64,
    program: String,
    pub(in crate::teams::ops) items: Vec<QueuePin>,
}

impl QueueHold {
    pub(crate) fn permits(&self, transfer: &str, program: &str, revision: u64) -> bool {
        self.transfer == transfer && self.program == program && self.revision == revision
    }
}

pub(crate) fn queue_hold(db: &Connection, team: &str) -> Result<Option<QueueHold>> {
    if !present(db, QUEUE_OBJECTS)? {
        return Ok(None);
    }
    let row: Option<(String, u64, String, String)> = db
        .query_row(
            "SELECT CASE WHEN length(CAST(h.transfer AS BLOB))=36 THEN h.transfer END, h.revision,
            CASE WHEN length(CAST(h.digest AS BLOB))=64 THEN h.digest END,
            CASE WHEN length(CAST(r.content AS BLOB))<=262144 THEN r.content END
         FROM team_queue_holds h LEFT JOIN requests r ON r.id=h.transfer AND r.team=h.team
         WHERE h.team=?1",
            [team],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(storage)?;
    let Some((transfer, revision, digest, body)) = row else {
        return Ok(None);
    };
    if digest != format!("{:x}", Sha256::digest(body.as_bytes())) {
        return Err(stale());
    }
    let request: Request = decode(&body)?;
    let Operation::ParkQueue { items, program } = request.operation else {
        return Err(stale());
    };
    if request.team != team
        || request.request_id != transfer
        || request.expected_revision.checked_add(1) != Some(revision)
        || !sha256(&program)
        || !installed(db)?
    {
        return Err(stale());
    }
    validate_pins(&items)?;
    Ok(Some(QueueHold {
        transfer,
        revision,
        program,
        items,
    }))
}

pub(in crate::teams::ops) fn validate_pins(items: &[QueuePin]) -> Result<()> {
    let bad =
        || invalid("Choose 1 to 16 distinct tasks with all their hard predecessors and no cycles.");
    if !(1..=MAX_NODES).contains(&items.len()) {
        return Err(bad());
    }
    let mut ids = BTreeSet::new();
    let mut tasks = BTreeSet::new();
    for pin in items {
        uuid(&pin.task.uuid)?;
        if pin.node == 0
            || !ids.insert(pin.node)
            || !tasks.insert(&pin.task.uuid)
            || !sha256(&pin.history_revision)
            || pin.deps.len() >= items.len()
            || !pin.deps.windows(2).all(|pair| pair[0] < pair[1])
        {
            return Err(bad());
        }
    }
    let mut reached = BTreeSet::new();
    while reached.len() != items.len() {
        let next = items
            .iter()
            .find(|pin| {
                !reached.contains(&pin.node) && pin.deps.iter().all(|id| reached.contains(id))
            })
            .ok_or_else(bad)?;
        reached.insert(next.node);
    }
    Ok(())
}

fn ready(ctx: &Context<'_>, items: &[QueuePin]) -> Result<()> {
    drained(ctx)?;
    review::pending(ctx, items)?;
    if ctx.team.settings.integration != Integration::None || !ctx.team.settings.queue {
        return Err(invalid(
            "Choose a queue without automatic branch integration.",
        ));
    }
    for pin in items {
        let node = ctx.live_node(pin.node)?;
        if node.kind != NodeKind::Task
            || node.source != NodeSource::Sent
            || node.state != NodeState::Pending
            || !node.admitted
            || node.hold
            || node.assignee.is_some()
            || node.implementer.is_some()
            || !node.writes.is_empty()
            || node.task.as_ref() != Some(&pin.task)
            || node.role.is_empty()
            || node.deps.iter().any(|d| d.kind != DepKind::Hard)
            || node
                .deps
                .iter()
                .map(|d| d.node)
                .ne(pin.deps.iter().copied())
            || linked::binding(ctx.db, &ctx.team.id, pin.node)?.is_some()
        {
            return Err(invalid(
                "Choose pending, unassigned queue tasks with unchanged hard dependencies.",
            ));
        }
        if !store::dependency_edit::editable(ctx.db, &ctx.team.id, pin.node)? {
            return Err(invalid(store::dependency_edit::PRESTART_CAUSE));
        }
        let fresh: bool = ctx.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM nodes n JOIN live_tasks t ON n.team=t.team AND n.id=t.node
            WHERE n.team=?1 AND n.id=?2 AND n.task_revision=?3 AND t.task_project=?4 AND t.task_uuid=?5)",
            params![ctx.team.id, pin.node, pin.history_revision, ctx.team.project, pin.task.uuid],
            |r| r.get(0),
        ).map_err(storage)?;
        if !fresh {
            return Err(stale());
        }
    }
    Ok(())
}

pub(in crate::teams::ops) fn park_queue(ctx: &mut Context<'_>) -> Result<()> {
    let Operation::ParkQueue { items, program } = ctx.op else {
        unreachable!()
    };
    if !sha256(program) {
        return Err(invalid("Supply the approved program SHA-256."));
    }
    validate_pins(items)?;
    install(ctx.db, OBJECTS)?;
    install(ctx.db, QUEUE_OBJECTS)?;
    ready(ctx, items)?;
    let revision = ctx
        .team
        .revision
        .checked_add(1)
        .filter(|rev| *rev < i64::MAX as u64)
        .ok_or_else(|| over("Reserve a team revision for reclaim."))?;
    let request = Request {
        team: ctx.team.id.clone(),
        expected_revision: ctx.team.revision,
        request_id: ctx.request_id.into(),
        operation: ctx.op.clone(),
    };
    let digest = format!("{:x}", Sha256::digest(encode(&request)?.as_bytes()));
    ctx.db
        .execute(
            "INSERT INTO team_queue_holds(team,transfer,revision,digest) VALUES(?1,?2,?3,?4)",
            params![ctx.team.id, ctx.request_id, revision, digest],
        )
        .map_err(storage)?;
    Ok(())
}

pub(in crate::teams::ops) fn reclaim_queue(ctx: &mut Context<'_>) -> Result<()> {
    let Operation::ReclaimQueue { transfer, results } = ctx.op else {
        unreachable!()
    };
    let held = queue_hold(ctx.db, &ctx.team.id)?.ok_or_else(stale)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use crate::session_control::{available, Resource};
        let scope = if results.is_empty() {Resource::Discard(transfer)} else {Resource::Project(transfer)};
        if !available(ctx.state, scope) {
            return Err(invalid("End session grants and wait for senders to exit. To return results every delivery must be settled."));
        }
    }
    if ctx.team.status != TeamStatus::Paused
        || held.revision != ctx.team.revision
        || held.transfer != *transfer
        || results.len() > held.items.len()
    {
        return Err(stale());
    }
    let mut returned = BTreeSet::new();
    if results.is_empty() {
        // Even a late task edit must allow an owner to retire the transfer.
        // Without positive evidence no borrowed item is safe to reissue.
        returned.extend(held.items.iter().map(|item| item.node));
    } else {
        ready(ctx, &held.items)?;
        let mut receipts = BTreeSet::new();
        for r in results {
            uuid(&r.receipt)?;
            reason(&r.note)?;
            text(&r.note, 128)?;
            let item = held
                .items
                .iter()
                .find(|p| p.node == r.node)
                .ok_or_else(stale)?;
            if r.note.chars().any(char::is_control)
                || !receipts.insert(&r.receipt)
                || r.receipt == uuid::Uuid::nil().to_string()
                || !item.deps.iter().all(|id| returned.contains(id))
                || !returned.insert(item.node)
            {
                return Err(invalid("Supply distinct results in dependency order with one receipt and line per task."));
            }
        }
    }
    for node in returned {
        rows::set_explicit_hold(ctx.db, &ctx.team.id, node, Some("person"))?;
    }
    if ctx
        .db
        .execute(
            "DELETE FROM team_queue_holds WHERE team=?1 AND transfer=?2",
            params![ctx.team.id, transfer],
        )
        .map_err(storage)?
        != 1
    {
        return Err(stale());
    }
    Ok(())
}
