# Session Workflow

Use one agent to work through several steps in the same conversation,
bring in a reviewer in a second session, or ask a person to decide what
happens next. A decision can follow a measurement. A loop can revisit
a step or process items in order. This companion has its own approval
and state. It uses the public [session interface](../../docs/provider-sessions.md).
It does not need a team or write to the Tasks or Teams stores.

## Try it with no agent calls

1. Open `examples/whitewh/flow-studio.html` in the extracted kit. Start
   with the correction example. Inspect every instruction, outcome, limit
   and destination. Save the JSON definition. Keep the original file to
   reuse it as a template. A draft grants no access.
2. In [Local providers](../../docs/provider-sdk.md#install-a-session-provider)
   add `examples/whitewh/workflow-1.py` from the kit. Review the
   program and select one new or existing session. Use a disposable
   project first. Confirm the scope, including the sharing of result
   text. This enables the program. Each imported graph starts **Off**.
3. Open **Session Workflow**. Choose **Import workflow** on the main page.
   Compare the SHA-256 with the exact selected text. Check the original
   JSON before accepting an agent-authored graph. **Inspect steps** is a
   summary and can shorten long route lists.
4. Choose **Preview without sending**. Choose a sample outcome at each
   step, including agent steps. For a measurement choose **Set result
   data**, enter a JSON object with the fields the decision reads, then
   **Advance preview**. Use **View step history** to see where the
   path went. End this run to return to the definition.

The [fork's measurement example](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/crates/workflow/fixtures/measurement-loop.json)
uses `{"interval_ms":40,"share":0.12}` to select the optimizer.
A share of exactly 0.10 takes the other branch. The engine reads
finite JSON numbers. Strings are not numbers. Inspect the decision's
fallback path before using a workflow with missing values.

## Work in a session

1. Review the role assignments. The one-slot provider shares one chat
   between all agent steps. Use person review with it. For independent
   agent review install the four-slot version `workflow-4.py` instead.
   Select **Choose role sessions** before enabling. The initial mapping
   follows first appearance, wrapping at the slot count. Every reviewer
   must use a different slot from all the authors. Bindings use the
   approved order. A slot keeps its original session across runs, even
   after a role is renamed. Use fresh sessions when contexts must be separate.
2. Choose **Enable this workflow**. Only **Run with workflow** and a
   specific request can begin live work. The workflow sends the request,
   current item, previous outcome and last result where available.
   A role receives its instructions and numbered choices starting at 1.
   An agent may add a short comment. When a decision or list reads
   this step, the result must include a JSON value with every referenced
   numeric or array field, for example `{"files":["first","second"]}`.
   Include these fields on every outcome, even when another route
   uses them. For `metrics.errors`, send `{"metrics":{"errors":0}}`.
   A missing or wrongly typed agent measurement holds the run.
   Treat all output as untrusted.
   A session can access files according to its own account permissions.
   Never include secrets. Result data can reach later sessions.
3. Open the provider from a participating session or the main page.
   **Review request and data** shows the request and previous JSON.
   A number identifies a reported choice. It does not prove that the
   work was inspected or completed. Verify the evidence yourself.
   Use **Record decision** for person review. To send a correction,
   stage a JSON note before choosing the return outcome.
4. **Command** waits for a manual measurement. Review and perform
   the intended check independently. Choose **Set result data**,
   inspect the staged data and select the actual outcome. The name
   in a graph never launches an executable. The Teams provider has
   a separate [measured Command gate](command-stage.md).
5. **Pause after current step** prevents new instructions. An admitted
   effect can still finish. **Resume workflow** continues from that
   boundary. Use **End this run** at a boundary to stop. If a launch or
   delivery remains uncertain, inspect the original session and owner
   record. Do not retry the message. Disable the installation to withdraw
   access. Disable does not stop agents or recall instructions.
6. A finished run turns the graph off. You may then enable it again or
   import another template. Each new run has separate effect identities.
   History distinguishes preview and live work. The program does not
   apply a replacement graph to an active run.

## Working limits

Use schema 1 JSON with a single Start and one or more Finish nodes.
The provider accepts 32 nodes, 128 edges, eight roles, 16 outcomes per
step, eight enclosing containers and a 64 KiB document. Use printable
single-line text. Role names allow 64 characters, labels 96, command
names 128 and instructions 384. A request or result is at most 384 UTF-8
bytes. The complete outgoing message including context must fit 1,024
UTF-8 bytes. Oversize messages cause a hold without truncation.

A list takes a snapshot when entered. Inner iterations reset when the
outer loop advances. At a loop limit, **resume** begins a new block.
For a list over its limit, **resume** processes only the permitted
prefix. Choose **stop** when you need every item. The program limits
each run to 256 transitions between waits. The owner grant separately
limits starts and sends to 128 combined across the installation, for at
most 24 hours. Stale and unknown deliveries never authorize replay.

To generate the program from source for one to eight slots, choose a
new output path and run the following command from this directory.

```sh
python3 -IB flow_program.py --slots 2 workflow-2.py
```

All variants use the same provider ID. Review the exact generated file
and select one variant for the installation. Generating it neither
installs it nor changes existing grants. The built-in chat composer
does not route messages into this module. The graph editor works offline.
Roles cannot clear an agent's context, replace a running session or
change its model.

From the kit directory containing the program generator, run
`python3 -B -m unittest test_flow_engine test_flow_provider` for the
transition and receipt cases. Use `node test-flow-studio.mjs` with
Node 20 or later and local Chrome or Chromium to exercise the editor
in a temporary browser profile.
