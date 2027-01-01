# Share a dependency result with a worker

Dependencies normally control when a task can run. In a team configured
with `--findings`, a person can also send the accepted results directly
to one Work slot. The option starts off on every task.

1. Prepare the source tasks. For a short written result, use **docs** or
   **check** and enable **Preview workflow → Require and share answer**.
   The checker must pass that attempt. Keep the answer non-sensitive and
   within 384 UTF-8 bytes.
2. Add a task with direct dependencies, for example
   `[1,2] Combine both examples`. Confirm the Work slot, account and
   folder can receive these results. Remove any standby first.
3. Before approval, open the receiving task's **Preview workflow**.
   Choose **Share dependency results** and type the displayed Work slot
   number. Check the dependencies and assignment before releasing the
   draft. The preview shows the instructions. WhiteWh adds results at
   dispatch, when the dependencies have passed.

Each Work attempt receives a JSON list marked as untrusted data. Each
entry identifies a direct task and its accepted attempt. WhiteWh includes
the operator-verified Git range and the checked answer when present.
Without either, only the task and attempt numbers travel. WhiteWh omits
indirect dependencies, other attempts, checker notes, private questions
and replies, and session details. It adds this list only to Work. Think
about who can see that session, and what the worker might quote in its
own output, before enabling sharing.

WhiteWh verifies each accepted attempt against its journal. The recorded
Work request, range and answer must agree with the receipt digest. For
older results without that digest, WhiteWh requires a matching passed
checker request before forwarding a range or answer. Resumes and retries
use the same results. Missing evidence, changed results or a message over
1024 UTF-8 bytes hold the task before dispatch. WhiteWh never cuts an
answer to make it fit.

**Stop sharing dependency results** is available in draft preview and
in **Task settings** on an editable released task. Stop sharing before
reassigning Work. If the task is held, inspect the source attempts and
decide whether to retry without sharing. A previous send stays in its
session. Editing a brief, changing a dependency or choosing another
worker expires draft sharing. Even if you undo that edit, turn sharing
off in **Preview workflow** before making a fresh choice. Template
copies and plan imports grant no sharing. The first
opt-in uses checkpoint 2301 or 2302. Switching between history indexes
preserves the choice and pending messages.

See the [dependency handoff tests](test_predecessors.py).
