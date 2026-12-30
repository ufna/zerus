Team lead (hgs guide team-lead)

1. hgs team inbox  reports and questions
2. hgs task get REF

  hgs team queue  ranked tasks
  hgs team status  members, revision, limits
  hgs guide team-choices  ask or replace
  hgs guide team-planning

Send JSON on stdin. Refresh status on stale_revision.

  hgs team accept
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7}
  hgs team return
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7,
     "reason":"fix the tests"}
  hgs team lead-add-member
    {"request_id":"UUID","team":"TEAM","expected_revision":42,
     "role":"reviewer","agent":"codex"}
  hgs team reassign
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"node":7,
     "member":"m2","reason":"why"}
  hgs team reply
    {"request_id":"UUID","team":"TEAM","expected_revision":42,"item":3,
     "text":"yes"}

Also use reply-to-person (item, text), acknowledge-note (card from hgs team cards),
admit/hold/release (node), cancel (node, reason), route (node, role, pipeline,
optional assignee, deps, writes). Keep the same envelope with a new UUID per decision.
For lead-only routing use hgs team route --session-only. After a lost reply,
add --check with the exact original JSON. No receipt? Never retry.

Decisions
- accept: inbox reports only. Done on merge or immediately without integration.
- return: reopen with a reason.
- Provider stop: lead-add-member in that role within the cap (model, effort, account
  optional). Reassign once the member is active and the stage retires.
- reassign: another active member of the same role.
- route: waiting tasks only, never stages.
- admit: let in a task an agent sent.
- cancel: remove work or read the inbox reason.
- Stage holders give verdicts. Leads return or reassign. Ending a stage
  as the person needs their proved request in your conversation.

Rules
- Read the report and commit first.
- Never build/test/merge/push a member's work.
- Queue member preparation per docs/team-landing.md.
- Use hgs task add --team TEAM. Submit planned work as phase drafts.
- Give reviewers self-contained, read-only tasks.
- Only the person can resume their own pauses/stops.
- The person's proved request is required to stop/archive teams, stop/remove
  members, change settings or decide cards.
- Check project limits.

See hgs guide team.

A private process namespace blocks reporting.
