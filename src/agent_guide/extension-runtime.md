Boards, jobs and team workflows (hgs guide extension-runtime)

Use hgs extension create ember.board board for a workspace page and session
tab. board.assigned/1 binds the exact machine and conversation. Board grants
confer no native Tasks or agent access.

  hgs extension board --describe
  hgs extension board --check FILE
  hgs extension installed
  hgs extension board -

Check syntax offline. Read the enabled digest and packageRevision from
installed. List gives board revision. Send JSON on stdin. Use fresh requestId
per decision. On uncertainty read receipt and history. Never replay a write.

Use hgs extension create ember.workflow workflow for two review rounds.
Copy list.workflow.stages[].id into stages on create. Send no workflow,
round or escalated. Tasks retain their original rules. Read before review.
Return follows onReturn. At maxRounds a lead must reassign to restart.

Existing package plans are read-only. See teamEngine.reads in
hgs extension board --describe for plan, journal and receipt.
Never replay a recorded command or assume a scheduled flag is active.

Keep tokens in private stdin only. Protect and grant return them once.
Pin stage and attempt for protected or staged task decisions. Submitters
cannot accept or return their own report.

  hgs extension board --remote ALIAS -
  hgs extension board --replica NAME -
  hgs extension board --offline NAME

Use SSH and a protected board. For board replicas sync after 0, then follow
resume.epoch and resume.after. Revocation does not erase existing copies.

  hgs extension runner --describe
  hgs extension runner --draft FILE --sha256 HEX

Pass one job claim on stdin. Pin exact draft bytes including newlines at
enqueue and claim. Use a fresh requestId and current job revision. Offline
only. On uncertainty read jobs by ID. Never retry on expiry.

hgs extension plan --describe covers phase drafts. Preview with
hgs extension plan FILE --next-node N. Read hgs guide team-planning.
For decisions use hgs extension propose --describe. Pin provider and task
independently. Compare team, revision, node and generation to fresh evidence.
Only an authorized lead can issue the real command after review. Never copy a
request ID from an extension. Stale evidence requires fresh review.
