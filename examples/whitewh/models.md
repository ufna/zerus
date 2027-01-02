# Require a model for a task or check

Use the [Linux source operator](control.md) with a Standard draft. Suppose
you want quick edits from one model and an independent review from another.
Choose the accounts and models when installing the team. You can give two
workers different reasoning levels on the same model. Keep their folders
and access appropriate for the work.

In the plan, choose the pipeline, roles and any standby first. Check the
assignment before restricting it. **A restriction is permanent for this
task and stage.** To try other settings first, use `plan` without `apply`.
The restriction grants no access and does not change any running session.

## Use a model server

Zerus and the WhiteWh fork both include the original Model servers code
from PR #2396. Their launch options differ. In Zerus, [session launch
is a preview](../../docs/reference.md#session-preview).
Start the desktop with `HGS_MODEL_SERVERS_PREVIEW=1`. Add a direct API in
**Settings > Model servers**. In the installed team, open **Choose agents
and computers**. Choose Codex (OpenAI Responses) or Claude (Anthropic)
on **This computer**, select the server and enter the **Exact model ID**,
for example `org/edge:q4`. Check the endpoint and folder during approval.
WhiteWh can then start that session when it has a job. Keep the server
running. See the [slot format and limits](../../docs/provider-sessions.md#choosing-a-model-server)
for the source operator.

You can also start a tracked session on **Model servers** first.
Once it has a conversation ID, choose **Use an existing
session** for that slot during provider approval, or supply its
[verified origin](control.md) to the source operator. The original run
must remain live in the approved folder and idle for delivery. A resume
cannot replace it.
The [integration tests](../../tests/test_whitewh_provider.py) exercise
both paths with scripted agents. Only the owner chooses the endpoint.
The source operator can restrict a task to new slots with a particular
direct server model. Pass `--choice server=org/edge:q4` to both `plan`
and `apply`. The ID after `server=` is literal, including any `@`.
For example, `server=writer@high` selects that exact server model, while
`writer@high` requires the model `writer` with high effort. A model
restriction never changes an approved endpoint or selects a reused session.

## Preview and apply

From the kit root, set `OPERATOR` to the private operator directory. Replace
the example models with exact IDs from the approved installation. The
example accepts either a writer at high effort or an editor at any effort.

```bash
models=examples/whitewh/models.py
python3 -IB "$models" plan --operator "$OPERATOR" --task 1 --stage work \
  --choice writer@high --choice editor
```

Inspect the task number, phase, revision, current slot and role. Each
`matches` entry shows the slots matching that choice. Their union in
`slots` is the maximum set allowed by model. The provider still applies
roles, availability, independent review and standby rules. It refuses
the request if no valid assignment remains.

* Specify one to twenty distinct alternatives. The order gives no priority.
  Ordinary model IDs are case sensitive, begin with a letter or digit and use at
  most 120 ASCII letters, digits, periods, underscores and hyphens.
* A bare ID matches that model at any effort. A suffix such as `@high`
  requires an explicit matching effort. An omitted setting cannot satisfy
  an explicit level, including `@none`. Only new-session slots with an
  explicit model qualify. Reused conversations are excluded.
* Choose `work`, `review`, `test` or `lead`. The stage must exist.
  Verify runs on the author's own session. To constrain both Work and
  Review, apply the first request, then preview the next on the new revision.

If the proposed scope is correct, set `SCOPE` to the returned
`scopeSha256`. Repeat the exact choices.

```bash
python3 -IB "$models" apply --operator "$OPERATOR" --task 1 --stage work \
  --choice writer@high --choice editor --scope "$SCOPE"
```

After a lost response, read the outcome with that same digest.

```bash
python3 -IB "$models" outcome --operator "$OPERATOR" --scope "$SCOPE"
```

`applied` records the restriction. `refused` and `stale` leave the task
unchanged. A different proposal requires a fresh preview. An `unknown`
outcome requires investigation. Keep the operator directory and original
checkpoint and use only the outcome command to recover the decision.
The CLI returns 0 for a preview or a known status, 1 for an unknown result
and 2 for an error. Read the JSON status even on exit 0.

## Check the result

Open the task's **Choose members and roles** page. **Eligible model slots**
shows the fixed pool per stage. The current assignee stays if eligible.
Otherwise the scheduler prefers the lightest eligible queue, breaking
ties in role order. A Lead or Reviewer manually assigned Work can keep
that task only on its own matching slot. Review, Test and Lead exclude
the authors of the task and its children. A standby must also respect
the restriction. Clearing a role or reassigning after a lost reply cannot
widen the approved set. A restricted phase cannot become Free or be
copied as a template.

Review the changed assignment and remaining operation budget, then
[approve the phase](control.md#draft-approve-and-run). Applying a model
filter alone cannot launch a session or send input. The operator keeps
the proposal locally. The provider receives slot numbers and a digest.
The computer owning a session checks its observable model and any pinned
effort again before each input. A mismatch prevents that handoff. This
check does not attest to how a remote model service executes a request.
