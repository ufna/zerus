# Watch one external wait

On the WhiteWh task, choose **Wait before dispatch** and enter
`external Desktop update` or another short label. Once the task is parked,
use the trusted source kit on the operator computer. The label is for
review only. It never selects a program, repository, run or commit.

Choose a trusted native executable by its absolute, canonical path outside
checkouts. The file and installation directories must belong to you or
root and disallow writes by others. Set `OPERATOR` to the private operator
directory, `UNTIL` to Unix seconds within seven days and the activation,
and `PLAN` to a new private file. Use one of these Bash examples.

```bash
umask 077
tool=examples/whitewh/conditions.py
args=(--operator "$OPERATOR" --task 3 --until "$UNTIL")

python3 -IB "$tool" plan "${args[@]}" --program "$GUI" \
  --commit "$SHA" --build 12345 > "$PLAN"

# Alternative for GitHub.com
python3 -IB "$tool" plan "${args[@]}" --program "$GH" \
  --repo example/project --run 123 --commit "$SHA" > "$PLAN"
```

* **Desktop** runs `hgs-tray --build-info`. Require an exact full source
  SHA, a minimum Dev build number, or both. Only clean sources count.
  Approval covers updates by the same owner at the reviewed installation
  path, including a replacement macOS bundle. Trust the installer and the
  executable's own report. The check says nothing about a running window.
* **CI** pins the selected `gh` executable and uses `gh api` with its local
  login and a fixed GitHub.com GET request. The watcher passes no token
  variables. It checks the exact repository name, numeric run ID and full
  head SHA. A completed success resumes the queue. Failure, cancellation,
  timeout, startup failure or required action holds the task for review.
  Skipped, neutral, incomplete and unreadable results keep waiting.

The provider checks the deadline again when applying a new notification.
An expired decision leaves the wait in place. A previous decision can
still be looked up by its original request.

Review the saved JSON, including generation, task, label, wait token,
target and deadline. Set `SCOPE` to the approved `scopeSha256`. Keep the
plan private. No probe runs during planning.

```bash
python3 -IB "$tool" watch --operator "$OPERATOR" --scope "$SCOPE" < "$PLAN"
```

Use `watch --once` for one due check. A foreground watch stops at the
deadline without releasing the task. Each probe has at most 15 seconds.
A private per-task clock in the operator directory limits checks across
restarts to once per minute for builds or every two minutes for CI.
Keep the system clock accurate. The watcher never dispatches a session
or approves a build gate.

Replace `watch` with `status` to read the notification or `recover` to
resolve an unknown outcome. Recovery never sends a new decision.
An absent notification means no recorded admission. Recheck the task
before watching again. Exit 0 means a plan or an applied met condition,
1 any other reported status, and 2 a refusal or unavailable watcher.
