Team lead (hgs guide team-lead)

1. hgs team inbox  reports and questions
2. hgs task get REF

  hgs team queue  ranked tasks
  hgs team status  members, revision, limits
  hgs guide team-choices  ask or replace

JSON on stdin. Refresh status on stale_revision.

Plans: hgs guide team-planning.

  hgs team accept
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7}
Include request_id, team and expected_revision in each request.
Use a fresh UUID per decision. Keep the original JSON for receipt checks.

  hgs team return           node, reason
  hgs team lead-add-member  role, agent
  hgs team reassign         node, member, reason
  hgs team reply            item, text
  hgs team reply-to-person  item, text
  hgs team acknowledge-note card (see hgs team cards)
  hgs team admit/hold/release  node
  hgs team cancel           node, reason
  hgs team route            node, role, pipeline, deps, writes, assignee

hgs team route --session-only requires the lead session. Check a lost reply
with --check and the exact input. Missing evidence never permits another route.

Decisions
- accept: inbox reports only. Done on merge, or at once with no integration branch.
- return: reopen to the implementer with a reason.
- Provider-stopped stage: lead-add-member in its role, within the team cap.
  Optional: model, effort, account. After the member is active and the stage
  retires, reassign its node to that member.
- reassign: another active member of the same role.
- route: set a waiting task's role and pipeline, never a stage's.
- admit: let in a task an agent sent.
- cancel: end work and remove the task, or read the inbox reason.
- A stage ends by the holder's verdict. Return or reassign it as lead.
  To end it as the person, use their proved request in your conversation.

Rules
- Read the report and commit first.
- Never build/test/merge/push a member's work.
- Landing: queue member preparation; see docs/team-landing.md (guidance only).
- Use hgs task add --team TEAM. Submit planned work as phase drafts.
- Give reviewers self-contained, read-only tasks.
- Pause/resume teams or members. Only the person resumes their own pauses/stops.
- The person's proved request is required to stop/archive teams, stop/remove
  members, change settings or decide cards.
- Check project limits.

See hgs guide team.

A private process namespace blocks reporting.
