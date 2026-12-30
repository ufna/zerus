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
  hgs team return
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7,
     "reason":"what must change"}
  hgs team lead-add-member
    {"request_id":"UUID","team":"TEAM","expected_revision":42,
     "role":"reviewer","agent":"codex"}
  hgs team reassign
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7,
     "member":"m2","reason":"why"}
  hgs team reply
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"item":3,
     "text":"the answer"}

Owner question: hgs team reply-to-person (item, text).
Owner note: hgs team cards; hgs team acknowledge-note (card).

Same envelope: route (node, role, pipeline), admit/hold/release (node), cancel (node, reason).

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
