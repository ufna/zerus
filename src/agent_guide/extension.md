Extension authoring (hgs guide extension)

Data packages select built-in views. They cannot read messages or run code.
Use fresh paths in an empty directory.

  hgs extension describe
  hgs extension create ember.watch inspector > starter.json
  hgs extension dev starter.json
  hgs extension validate starter.json
  hgs extension schema --draft

Expect apiVersion 1. Read sdk.starters, queries, activity, limits and examples.
Check coverage and dataUse. Overview counts across all computers. Background
respects Sessions filters. Inspector uses the selected session. Teams needs
one live phase with Agent Teams preview on. Dev uses synthetic data.
Validate returns grants, slot APIs and digest.

For a counter or a ratio, start from describe.examples.widget. Read the
widget limits. Choose Activity kinds, labels, placements and views in the
draft. The command cycles views locally. Test with dev and compose below.
No client change or stored history access is needed.

Choose the runtime before drafting. Discovery grants no access.
  hgs extension board --describe
  hgs extension run --describe
  hgs extension service --describe
  hgs extension resident --describe

Board and workflow use the host's board model, separate from project Tasks.
See hgs guide extension-runtime.
Run computes one offline metric from two counts. See hgs guide extension-wasm.
Service is a synthetic lab. Resident is a separate Linux preview with private
state, up to four local Codex runs and native review for each effect.
Stop when supported is false. Never install or deliver without authorization.

Save this UTF-8 draft as first.draft.json. Use your own namespace before sharing.
  {"id":"ember.watch","version":"1.0.0","contributes":[{"id":"now","query":"overview.attention/1"}]}

Use 1 to 4 distinct queries and unique contribution IDs. Compose derives
slots, scope, features and permissions. Use - for one stdin input.

  hgs extension compose first.draft.json > first.json
  hgs extension validate first.json
  hgs extension draft first.json > next.draft.json

Keep the ID and API floors. Set version to 1.1.0 and append
{"id":"jobs","query":"sessions.background/1"} to contributes in next.draft.json.

  hgs extension compose next.draft.json > next.json
  hgs extension review first.json next.json
  hgs extension submit next.json --previous first.json > proposal.json

In review output check update.permissionsAdded and handoff.grants.
Submit prepares a local proposal. In proposal.json read
review.update.permissionsAdded and review.handoff.grants.
Omit --previous on a first release. On exit 1 or 2 read stderr
JSON. On 3 read stdout and stop. Keep keys out of chat.
See hgs guide extension-submit and hgs guide extension-delivery.
