# Check a team's queue from a phone

The Linux launcher can keep a private text file up to date while its
window is open. An Android or iOS phone already paired with this computer
can use the normal [computer file link](../../docs/mobile-architecture.md#computer-file-links)
in a Zerus conversation. Each time you choose **Open**, the phone checks
the current file on the computer. An open copy stays unchanged.

The launcher sends no messages or push alerts. Reading the file cannot
approve a decision or start an agent. For usage totals, phases and pipeline
details, save a separate [offline report](usage.md).

## Start updates

1. Open an active team in the Linux launcher. Under **Check from your
   phone**, choose **Set up status file…**. Review the private path and
   choose **Start updates**. You can leave scheduling off.
2. Wait for **Copy status link**. It copies a Markdown link to a new
   `status.txt` under the team's private folder. The link reveals the local
   path. Share it only with a conversation and participants you trust.
3. Use a Zerus conversation on the computer running the launcher. If you
   choose to share the path with its agent, ask it to repeat the copied
   Markdown link in a reply without opening the file. The reply provides a
   tappable link on the phone. Your own message can appear as plain text.
4. On the phone, tap the link in that reply. Check the computer and full
   path against the launcher's review before choosing **Open**. On Android,
   choose a trusted text viewer. **Save** keeps a separate copy. Both
   actions require computer file support on the phone, gateway and
   computer. If unavailable, use the offline report instead.

## Read and refresh

Check the **Checked** and **Stale after** times in UTC. The file shows the
remaining operation budget and the first 12 items from the team's
[attention queue](attention.md). An entry can include a task, phase,
attempt, author slot, request number or budget in minutes. A delayed Lead
request has reached the team's wait limit (20 minutes by default).
The [desktop timer rules](attention.md) apply at snapshot time, including
pauses and recent work. Open the team in Zerus to inspect details or act.

No task text, findings, account names, machine or session identifiers,
paths, digests or tickets appear in the report. Queue counts and assignments
can still be sensitive. The launcher reads only the local operator journal
and checkpoint. Check individual sessions for native permission prompts,
questions and session status.

The launcher checks the queue every 30 seconds. Close and reopen the same
link to read changes. If the operator is busy, the launcher retries after
three seconds. After a minute without a fresh reading, discard the old
copy and check the launcher. Each reading also expires with the approved
team access.

Updates require Linux support for `renameat2` with `RENAME_NOREPLACE` on
the private folder's filesystem. The launcher briefly moves the previous
file aside to verify its identity and contents before removing it. If you
open the link during that interval, the file can be unavailable. Try
opening it again after checking the launcher.

## Stop updates

Choose **Stop updates** before closing the launcher. A change to the
installation, an expired or revoked grant, or an unreadable operator stops
updates. The launcher removes its unchanged file on exit. It leaves edited
or replaced files for you to review. If an editor saves during an update,
the launcher restores the changed file only when the original path is
vacant. If a second save already occupies that path, look for the earlier
version under `saved-*.txt` in the same private folder. An interruption
can also leave a stale or staged file. Restarting updates creates a new
folder and a new link. Previously saved or downloaded copies remain on
the devices that received them.
