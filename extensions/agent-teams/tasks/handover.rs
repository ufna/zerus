//! An owner can lend a review or a set of pending tasks. This is a Teams
//! operation. The session SDK never sees a Teams credential or a task writer.
use super::*;
use serde::Serialize;

// Additive, created only by the first transfer. An older writer does not
// know about the hold, but its final revision update must still fail. The
// initial park increments the team revision in the same transaction.
const OBJECTS: &[(&str, &str, &str)] = &[
    (
        "team_review_holds",
        "table",
        "CREATE TABLE team_review_holds(
 team TEXT PRIMARY KEY REFERENCES teams(id), transfer TEXT NOT NULL UNIQUE,
 node INTEGER NOT NULL, revision INTEGER NOT NULL, task TEXT NOT NULL,
 history TEXT NOT NULL, attempt TEXT NOT NULL, digest TEXT NOT NULL, program TEXT NOT NULL)",
    ),
    (
        "team_review_paused",
        "trigger",
        "CREATE TRIGGER team_review_paused BEFORE UPDATE ON teams
 WHEN EXISTS(SELECT 1 FROM team_review_holds WHERE team=OLD.id AND revision<=OLD.revision)
 BEGIN SELECT RAISE(ABORT,'Reclaim the external review before changing this team'); END",
    ),
    (
        "team_review_intake",
        "trigger",
        "CREATE TRIGGER team_review_intake BEFORE INSERT ON person_action_originals
 WHEN EXISTS(SELECT 1 FROM team_review_holds WHERE team=NEW.team)
 BEGIN SELECT RAISE(ABORT,'Reclaim the external review before adding a task'); END",
    ),
    (
        "pending_team_intakes",
        "index",
        "CREATE INDEX pending_team_intakes ON person_action_originals(team)
 WHERE state='unknown'",
    ),
];

#[path = "queue_transfer.rs"]
mod transfer;
pub(crate) use transfer::queue_hold;
pub(super) use transfer::{park_queue, reclaim_queue, validate_pins};

fn installed(db: &Connection) -> Result<bool> {
    present(db, OBJECTS)
}

fn present(db: &Connection, objects: &[(&str, &str, &str)]) -> Result<bool> {
    let bad = || invalid("The team transfer store is incomplete or incompatible.");
    let mut lookup = db
        .prepare_cached(
            "SELECT type, CASE WHEN length(CAST(sql AS BLOB))<=2048 THEN sql END
         FROM sqlite_schema WHERE name=?1",
        )
        .map_err(storage)?;
    let mut count = 0;
    for &(name, kind, expected) in objects {
        let row: Option<(String, Option<String>)> = lookup
            .query_row([name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(storage)?;
        if let Some((actual, sql)) = row {
            if actual != kind || sql.as_deref() != Some(expected) {
                return Err(bad());
            }
            count += 1;
        }
    }
    if count != 0 && count != objects.len() {
        return Err(bad());
    }
    Ok(count != 0)
}

fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

#[derive(Serialize)]
pub(crate) struct Hold {
    transfer: String,
    node: u32,
    revision: u64,
    task: String,
    history_revision: String,
    attempt: String,
    digest: String,
    program: String,
}

pub(crate) fn current(db: &Connection, team: &str) -> Result<Option<Hold>> {
    if !installed(db)? {
        return Ok(None);
    }
    let hold = db
        .query_row(
            "SELECT CASE WHEN length(CAST(transfer AS BLOB))=36 THEN transfer END,node,revision,
            CASE WHEN length(CAST(task AS BLOB))=36 THEN task END,
            CASE WHEN length(CAST(history AS BLOB))=64 THEN history END,
            CASE WHEN length(CAST(attempt AS BLOB))=36 THEN attempt END,
            CASE WHEN length(CAST(digest AS BLOB))=64 THEN digest END,
            CASE WHEN length(CAST(program AS BLOB))=64 THEN program END
         FROM team_review_holds WHERE team=?1",
            [team],
            |row| {
                Ok(Hold {
                    transfer: row.get(0)?,
                    node: row.get(1)?,
                    revision: row.get(2)?,
                    task: row.get(3)?,
                    history_revision: row.get(4)?,
                    attempt: row.get(5)?,
                    digest: row.get(6)?,
                    program: row.get(7)?,
                })
            },
        )
        .optional()
        .map_err(storage)?;
    if let Some(h) = &hold {
        uuid(&h.transfer)?;
        uuid(&h.attempt)?;
        uuid(&h.task)?;
        if h.revision == 0
            || !sha256(&h.history_revision)
            || !sha256(&h.digest)
            || !sha256(&h.program)
        {
            return Err(invalid("The review transfer record is invalid."));
        }
    }
    Ok(hold)
}

pub(crate) fn held(db: &Connection, team: &str) -> Result<bool> {
    Ok(current(db, team)?.is_some() || queue_hold(db, team)?.is_some())
}

// Called inside the common writer, after actor proof and receipt lookup.
// No observer, lead or native decision may race the transfer.
pub(super) fn admit(db: &Connection, team: &Team, op: &Operation) -> Result<()> {
    if team.status == TeamStatus::Paused
        && ((!matches!(op, Operation::ReclaimReview { .. }) && current(db, &team.id)?.is_some())
            || (!matches!(op, Operation::ReclaimQueue { .. })
                && queue_hold(db, &team.id)?.is_some()))
    {
        return Err(invalid(
            "This team has an external transfer in progress. Reclaim it before changing the team.",
        ));
    }
    Ok(())
}

fn install(db: &Connection, objects: &[(&str, &str, &str)]) -> Result<()> {
    if !present(db, objects)? {
        for &(_, _, sql) in objects {
            db.execute_batch(sql).map_err(storage)?;
        }
        if !present(db, objects)? {
            return Err(stale());
        }
    }
    Ok(())
}

fn drained(ctx: &Context<'_>) -> Result<()> {
    let ready: bool = ctx
        .db
        .query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM teams WHERE id=?1 AND person_paused=1)
        AND NOT EXISTS(SELECT 1 FROM effects WHERE team=?1 AND state IN {})
        AND NOT EXISTS(SELECT 1 FROM decisions WHERE team=?1 AND state<>'settled')
        AND NOT EXISTS(SELECT 1 FROM stage_tasks WHERE team=?1 AND state IN ('wanted','reserved'))
        AND NOT EXISTS(SELECT 1 FROM phase_publications WHERE team=?1 AND state='reserved')
        AND NOT EXISTS(SELECT 1 FROM person_action_originals WHERE team=?1 AND state='unknown')
        AND NOT EXISTS(SELECT 1 FROM cards WHERE team=?1 AND state='open')
        AND NOT EXISTS(SELECT 1 FROM key_clear_work WHERE team=?1)
        AND NOT EXISTS(SELECT 1 FROM nodes WHERE team=?1 AND node_state='in_progress')",
                store::OPEN_EFFECT_STATES
            ),
            [&ctx.team.id],
            |r| r.get(0),
        )
        .map_err(storage)?;
    if ctx.team.status != TeamStatus::Paused || !ready {
        return Err(invalid(
            "Pause this team as its owner and settle outstanding work first.",
        ));
    }
    Ok(())
}

fn source<'a>(ctx: &'a Context<'_>, node: u32) -> Result<(TaskRef, &'a review::Evidence)> {
    let n = ctx.live_node(node)?;
    if n.kind != NodeKind::Task || n.state != NodeState::Reported || n.hold {
        return Err(invalid("Choose an unheld task with a completed report."));
    }
    let generation = ctx.generation(node)?;
    let source = review::evidence(ctx, &n)?;
    source.reported(ctx.db, ctx.team, &n, generation)?;
    let observed: bool = ctx.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM nodes n JOIN live_tasks t ON n.team=t.team AND n.id=t.node
        WHERE n.team=?1 AND n.id=?2 AND n.task_revision=?3 AND t.task_project=?4 AND t.task_uuid=?5)",
        params![ctx.team.id,node,source.revision,ctx.team.project,n.task.as_ref().ok_or_else(stale)?.uuid],
        |r| r.get(0)).map_err(storage)?;
    if !observed {
        return Err(stale());
    }
    Ok((n.task.ok_or_else(stale)?, source))
}

/// Check a proposed change of worker while holding the same project lock as
/// the Tasks reader and the Teams write transaction. An observation can lag
/// an edit or a report even if the team revision has not changed.
pub(super) fn check_attempt(ctx: &Context<'_>) -> Result<()> {
    let Operation::ReassignAttempt {
        node,
        member,
        task,
        history_revision,
        attempt,
        from_member,
        ..
    } = ctx.op
    else {
        unreachable!()
    };
    ctx.undecided(*node)?;
    let n = ctx.live_node(*node)?;
    if n.kind != NodeKind::Task
        || n.state != NodeState::InProgress
        || n.hold
        || n.task.as_ref() != Some(task)
        || member == from_member
    {
        return Err(stale());
    }
    let generation = ctx.generation(*node)?;
    let source = review::evidence(ctx, &n)?;
    source.check(ctx.db, ctx.team, &n, generation)?;
    let observation = rows::observation(ctx.db, &ctx.team.id, *node)?.ok_or_else(stale)?;
    if source.outcome != "active"
        || &source.attempt != attempt
        || &source.revision != history_revision
        || observation.stage != TaskStage::InProgress
        || observation.attempt_id != source.attempt
        || observation.revision != source.revision
        || observation.cancelled
        || observation.attempt_conflict
    {
        return Err(stale());
    }
    let submitted: bool = ctx
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM effects
         WHERE request_id=?1 AND team=?2 AND node=?3 AND generation=?4
         AND member=?5 AND state='submitted')",
            params![attempt, ctx.team.id, node, generation, from_member],
            |r| r.get(0),
        )
        .map_err(storage)?;
    if !submitted {
        return Err(stale());
    }
    Ok(())
}

pub(super) fn park(ctx: &mut Context<'_>) -> Result<()> {
    let Operation::ParkReview {
        node,
        task,
        history_revision,
        program,
    } = ctx.op
    else {
        unreachable!()
    };
    if !sha256(program) {
        return Err(invalid("Supply the approved program SHA-256."));
    }
    install(ctx.db, OBJECTS)?;
    drained(ctx)?;
    let (actual, source) = source(ctx, *node)?;
    if actual != *task || source.revision != *history_revision {
        return Err(stale());
    }
    uuid(&source.attempt)?;
    uuid(&task.uuid)?;
    if !sha256(history_revision) || !sha256(&source.digest) {
        return Err(stale());
    }
    // Reclaim must always have a representable successor revision.
    let revision = ctx
        .team
        .revision
        .checked_add(1)
        .filter(|rev| *rev < i64::MAX as u64)
        .ok_or_else(|| over("Reserve a team revision for reclaim."))?;
    ctx.db.execute(
        "INSERT INTO team_review_holds(team,transfer,node,revision,task,history,attempt,digest,program)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![ctx.team.id,ctx.request_id,node,revision,task.uuid,history_revision,source.attempt,source.digest,program],
    ).map_err(storage)?;
    ctx.reply.node = Some(*node);
    Ok(())
}

pub(super) fn reclaim(ctx: &mut Context<'_>) -> Result<()> {
    let Operation::ReclaimReview {
        node,
        transfer,
        receipt,
        note,
    } = ctx.op
    else {
        unreachable!()
    };
    let held = current(ctx.db, &ctx.team.id)?.ok_or_else(stale)?;
    if ctx.team.status != TeamStatus::Paused
        || held.revision != ctx.team.revision
        || held.node != *node
        || held.transfer != *transfer
    {
        return Err(stale());
    }
    if let Some(id) = receipt {
        uuid(id)?;
        reason(note)?;
        text(note, 1024)?;
        if note.chars().any(char::is_control) {
            return Err(invalid("Use one line of plain text."));
        }
        drained(ctx)?;
        let (task, source) = source(ctx, *node)?;
        if source.attempt != held.attempt
            || source.digest != held.digest
            || source.revision != held.history_revision
            || task.uuid != held.task
        {
            return Err(stale());
        }
    } else if !note.is_empty() {
        return Err(invalid("Discarding a transfer cannot supply a result."));
    }
    // Discard remains possible after late edits. Neither path resumes the
    // team or changes a task, a report, a verdict or a person's decision.
    if ctx
        .db
        .execute(
            "DELETE FROM team_review_holds WHERE team=?1 AND transfer=?2",
            params![ctx.team.id, transfer],
        )
        .map_err(storage)?
        != 1
    {
        return Err(stale());
    }
    ctx.reply.node = Some(*node);
    Ok(())
}
