Delegate to another model (hgs guide delegate)

Hand a task to an agent from another provider in your folder and get its
result back as a message: a review of your design doc, inline comments in
three files. Start one only when the person asks.

  hgs review [--agent A] [--to NAME] [--focus TEXT] PATH...
      read only; findings return as text with severity and location
  hgs delegate [--agent A] [--to NAME] [--file PATH]... [--edit PATH]... -- TASK
      any task; read only unless --edit names the only files it may change

Named paths must exist. Scope limits are instructions, not a sandbox.
The worker is codex for claude, claude for codex or kimi; others pass
--agent claude, codex or kimi. --to NAME instead reuses a worker in this folder on
this computer, with its context, for another round. --timeout SECONDS
(default 600, max 3600) bounds the wait for the worker to be ready, not the
task. Both report any trust, hook or update screen the person must answer,
declare the wait, send the assignment with its reply ticket and print JSON
with worker, wait_id and next.

0. Before --edit, note git status and git diff; an already changed file can
   hide the worker's edits.
1. If it fails after starting a worker, rerun only with --to that worker. If
   the wait exists but the send failed, inspect the worker, never resend,
   and cancel the wait if you abandon it (hgs guide wait).
2. Keep working or end your turn; with --edit leave those files alone. The
   result arrives as a message; hgs guide wait lists waits.
3. After --edit, compare with step 0 and report any change outside the named
   files to the person. Judge the result; the worker can be wrong. Tell the
   person what you accepted and rejected. One round unless they ask more.
4. Retire a worker you launched (hgs guide stop) once you accept its result
   and inspect shows it idle; a settled wait alone does not prove that.
   Keep a reused session you did not start.

By hand, where these commands are missing: launch the worker in your
DIRECTORY with a first prompt (hgs guide launch), wait until inspect shows
it idle with a conversation_id, declare the wait for its reference (hgs
guide wait), then send (hgs guide send) the paths, the scope, the result
format, the reply_ticket, your host and session name, and "Run hgs guide
wait, acknowledge, send your result to my session, then finish."
