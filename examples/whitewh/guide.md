# Exercise the five WhiteWh scenarios

[test_guide.py](test_guide.py) follows the five scenarios in the
[WhiteWh guide at cefaef4][guide]. Each exercise contains a refusal or
failed check and assertions about what can happen next. These checks cover
specific paths through the shipped provider and its companion tools. See
the [compatibility table](compatibility.md) for broader differences.

## Run locally

From the repository root on Linux, use the standard Python environment
with Bubblewrap enabled, `/usr/bin/git` and `/usr/bin/cc` available, and
working unprivileged user namespaces.

```sh
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p test_guide.py -v
```

Look for six tests ending in `ok` and no skips. The shared-folder scenario
has two tests. To repeat one exercise,
append `-k shared_folder`, for example. Without the Bubblewrap opt-in,
only the docs exercise runs. A skipped case provides no evidence about
that scenario.

The tests use temporary directories, synthetic sources and a scripted
session owner. The docs case runs the provider's page commands and receipt
loop directly. The other cases use the [operator](control.md), actual
isolated worker and local journal. The build cases create disposable Git
repositories and compile a small C program in the [runner](runner.md).
The release changes only a disposable local ref. The tests never contact
running agents, read a real project or push a branch. The fork supplies
the scenario descriptions only.

## What to check

### A feature in a Git repository, with worktrees

Run `-k git_worktrees`. The operator creates four reviewed Git work areas
and binds them to the Lead, two workers and the reviewer. Three linked
tasks run in order. The first Build refuses an unmapped change and the
Lead receives nothing. Repairing the map selects the unit suite alone.
The first measurement establishes the artifact digest. The second warms
the explicitly enabled cache. The third uses that artifact in a different
worktree and runs the unit test again.

The exercise uses Designer to insert a measured **Build** between Test and
Lead in the ordinary `code` sequence. Test records a session verdict.
Build runs the reviewed recipe. This is reuse of an exact compiled
artifact on the same commit, with separate work areas prepared before
approval. It does not test compiler-object caching, automatic branch
rotation, synchronization of edited files or merging parallel changes.

### A game project in one shared folder, with the build broker

Run `-k shared_folder`. All four slots share one checkout. A tracked header
contains an unfinished edit that would break compilation. Changing the
reviewed baseline blocks the [automatic run](auto.md) before any sends.
After a fresh review the scripted worker edits only `sum.c`. The four
stage prompts name the prior file. The isolated build combines the selected
working source with the committed header and passes one affected suite.
The broken working header and original index entry remain untouched.

Two more tasks use the same selected source with the measured artifact
pinned in the recipe. The first builds it. The next reuses it and runs
both tests again, including a direct check of the committed header.
See [shared build caching](runner.md#cache-a-shared-working-copy).

The second test alternates the writer between slots 2 and 3. Both use
one checkout and one committed base. Each build selects just its own
change while the other file contains a compiler error. The two programs
must print 6 and 7 respectively. The test checks distinct snapshot hashes,
both working files and the original index after both builds.

These fixtures check [selected overlays](selection.md) and specific
prior edits. They do not measure large asset performance, arbitrate
simultaneous writes or isolate arbitrary commands an agent runs outside
the recipe sandbox.

### A docs or research team

Run `-k docs_or_research`. Assign named researcher, editor and peer
[roles](roster.md). Routing the review to the author is refused. The peer
receives the acceptance criteria and returns the first attempt for
incomplete work. The dependent editor waits through the correction and
the pending second review. The peer's pass accepts the `docs` task without
a Lead message. The editor's `check` task then goes to the Lead.

The numeric verdicts are scripted. This verifies who gets each prompt and
when the dependency clears. A person still needs to assess the writing
and the cited sources.

### A long stream in free plan mode

Run `-k long_stream`. Turn on [automatic acceptance](operator.md#auto-accept-new-drafts-in-free-mode)
for a new Free phase. A one-use intake key admits two reviewed urgent
titles together, ahead of routine work. A wrong key, a title override and
a second request are refused. Repeating the original request produces no
additional tasks. After three completions the queue stays open, accepts
one last item and drains after **Close intake**. No new key can be issued
for that closed phase.

This short exercise checks repeated intake and explicit close. It does
not simulate indefinite service, key rotation or a build during the
stream. The installation still has finite task and operation limits.

### A release with a full run

Run `-k full_run`. The operator chooses [publication](publication.md) on
a standard plan and prepares a task branch. An affected-only run is
refused. The first full run passes the unit test and fails the version
smoke test. The integration branch stays unchanged. The worker corrects
the disposable candidate, Review and Test repeat and a new Build ticket
measures the corrected commit against the same full recipe. Lead approval
opens Land. The local fast-forward alone leaves the task waiting. Only
delivery of its confirmed receipt completes the task.

Here a full run means every suite in the two-suite fixture recipe.
The built-in `release` pipeline ends at Lead. This exercise uses the
separate publication pipeline and a direct-child candidate. It does not
cover arbitrary exit-code policies, a conflicting merge or remote
publication.

[guide]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L195-L246
