//! The standing grant is narrower than ordinary automatic approvals.
use super::types::*;
use crate::state::startup_trust;
use serde_json::Value;
use zerus_team_plan::model::{MemberState, TeamStatus};

fn need(yes: bool, why: &str) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err(why.into())
    }
}

pub(super) fn stored(b: &Binding, f: &Facts) -> Result<(), String> {
    need(f.preview, "Teams preview is off")?;
    need(
        f.team.status == TeamStatus::Running
            || (f.team.status == TeamStatus::Planning
                && b.member == f.team.lead
                && !f.planning_paused),
        "The team is not running",
    )?;
    need(f.team.id == b.team, "The team changed")?;
    need(f.team.home == b.machine, "The team's computer changed")?;
    need(f.team.owner == b.person, "The team's owner changed")?;
    need(f.member.id == b.member, "The member changed")?;
    need(
        f.member.state == MemberState::Active,
        "The member is not active",
    )?;
    need(f.member.role == b.role, "The member's role changed")?;
    need(f.member.agent == b.agent, "The member's agent changed")?;
    need(
        f.member.account == b.account,
        "The member's account changed",
    )?;
    let key = f
        .member
        .session
        .as_ref()
        .ok_or("The member has no bound session")?;
    need(key.machine == b.machine, "The member's computer changed")?;
    need(
        key.session_id == format!("launch_id:{}", b.launch),
        "The member's launch changed",
    )?;
    need(
        f.member.worktree == b.folder,
        "The member's working folder changed",
    )?;
    need(
        f.member.ownership_nonce == b.nonce,
        "The member's ownership changed",
    )?;
    need(f.binding == *b, "The member's launch provenance changed")
}

pub(super) fn session(b: &Binding, s: &Snapshot) -> Result<(), String> {
    need(s.machine == b.machine, "The session's computer changed")?;
    need(s.launch == b.launch, "The session's launch changed")?;
    need(
        !b.session.is_empty() && s.session == b.session,
        "The native session changed",
    )?;
    need(
        !s.run.is_empty() && s.run == b.run,
        "The native run changed",
    )?;
    need(
        b.conversation.is_empty() || s.conversation == b.conversation,
        "The conversation changed",
    )?;
    need(s.agent == b.agent, "The native agent changed")?;
    need(s.account == b.account, "The native account changed")?;
    need(s.folder == b.folder, "The native folder changed")
}

pub(super) fn ownership(b: &Binding, o: &Ownership) -> Result<(), String> {
    need(o.exists, "The owned checkout is missing")?;
    need(o.unchanged, "The checkout ownership was replaced")?;
    need(o.folder == b.folder, "The owned checkout path changed")?;
    need(o.common == b.common, "The owned repository changed")?;
    need(o.nonce == b.nonce, "The checkout's ownership nonce changed")?;
    need(
        o.launch == b.launch,
        "The checkout belongs to another launch",
    )
}

/// The member's pending trust prompt: the only question the standing
/// confirmation considers (zerus-63rru.73). It is decided here, once, by the
/// producer's source: the folder-trust source of the member's own agent
/// ([`startup_trust::folder_source`]), and for a Codex member Codex's own hooks-trust prompt
/// (zerus-f67qp, owner decision 2026-11-18). Every other pending question is
/// the person's, through the session's ordinary attention, and plans nothing
/// here: the agent's own question, a permission prompt, another startup or
/// terminal choice.
pub(super) fn trust_candidate<'a>(b: &Binding, s: &'a Snapshot) -> Option<&'a Value> {
    let source = startup_trust::folder_source(&b.agent)?;
    s.questions
        .iter()
        .find(|q| q["source"] == source)
        .or_else(|| {
            if b.agent == "codex" {
                s.questions.iter().find(|q| hooks(q))
            } else {
                None
            }
        })
}

/// Codex's startup prompt to trust its new or changed hooks, by its
/// producer's source (`state::codex_hooks_trust`). It is never answered: a
/// Codex member's panel gets one card naming what Codex lists, since the
/// trust the setting covers is recorded before Codex starts (zerus-f67qp,
/// `hook_trust`).
pub(super) fn hooks(question: &Value) -> bool {
    question["source"] == "codex_hooks_trust"
}

pub(super) fn trust(b: &Binding, s: &Snapshot) -> Result<Value, String> {
    session(b, s)?;
    need(
        s.live && !s.paused && !s.ended,
        "The member is not at a live startup",
    )?;
    need(
        s.questions.len() == 1,
        "The member does not have exactly one pending prompt",
    )?;
    let q = &s.questions[0];
    need(q["can_answer"] == true, "The prompt cannot be answered")?;
    need(
        q["run_id"] == s.run
            && crate::state::native_identity(q, "conversation_id") == Some(s.conversation.as_str()),
        "The prompt identity changed",
    )?;
    need(
        s.conversation.is_empty(),
        "The folder prompt is not a startup prompt",
    )?;
    startup_trust::checked_folder(q, &b.agent, &b.folder, b.agent == "codex")?;
    Ok(q.clone())
}

/// The granted scope for the audit row and the texts: the repository's
/// main checkout when the folder is a linked worktree of one, else the
/// folder itself (zerus-63rru.66).
pub(super) fn scope_for(folder: &str) -> String {
    startup_trust::main_checkout(folder).unwrap_or_else(|| folder.to_owned())
}

#[cfg(test)]
pub(super) mod tests;

/// What the person can do for a seat whose exited session cannot come back
/// (zerus-63rru.62), from what this build offers: Remove on the member card
/// (`archive_member`), and `hgs team reassign`, which the person or the lead
/// may run; the desktop has no Reassign button. A fresh start is not offered:
/// it ends the member's binding here.
pub(super) const SEAT: &str = "If its session cannot come back, remove the member with Remove on its member card; you or the lead can reassign its tasks to another member with hgs team reassign.";
pub(super) const NO_SUPERVISOR_EVIDENCE: &str = "The exit has no exact supervisor evidence";

pub(super) fn resume(s: &Snapshot) -> Result<(), String> {
    need(
        !s.live && s.ended && !s.paused,
        "The member is not an exited, unpaused session",
    )?;
    need(
        s.questions.is_empty(),
        "An exited member has a pending question",
    )?;
    need(
        s.self_exit && !s.exit_identity.is_empty(),
        NO_SUPERVISOR_EVIDENCE,
    )?;
    need(
        !s.conversation.is_empty(),
        "The exited conversation is unknown",
    )?;
    match &s.restore_refusal {
        Some(why) => Err(format!(
            "The archive of its exited session offers no restore: {why}. {SEAT}"
        )),
        None => Ok(()),
    }
}

/// A lead's initial brief is routine launch context; resumed briefs retain
/// their existing resume grant. Frozen provenance and ownership still apply.
pub(super) fn brief_granted(plan: &Plan, facts: &Facts) -> bool {
    if plan.parent.is_none() && facts.team.lead == plan.binding.member {
        let expected = super::engine::lead_brief(&plan.binding, &plan.snapshot, &facts.team);
        return plan.kind == Kind::Brief
            && plan.key == expected.key
            && plan.text == expected.text
            && plan.question == expected.question
            && matches!(plan.binding.agent.as_str(), "claude" | "codex" | "kimi");
    }
    facts.team.settings.delegations.resume_exited
}
