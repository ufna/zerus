Extension authoring (hgs guide extension)

Data packages use built-in views without reading messages or running code.
Start in an empty folder.

  hgs extension describe
  hgs extension create ember.watch inspector > starter.json
  hgs extension dev starter.json
  hgs extension validate starter.json
  hgs extension schema --draft

API v1. Check sdk.starters, limits, queries, coverage and dataUse.
Overview spans all computers. Background follows Sessions filters. Inspector uses
one session. Teams needs a live preview phase. Dev simulates data. Validate
lists grants, slot APIs and digest.

See describe.examples.widget for counts and ratios. Set Activity kinds,
labels, placements and views. Commands cycle views locally.

Discovery grants no access.
  hgs extension board --describe
  hgs extension run --describe
  hgs extension service --describe
  hgs extension resident --describe

Board uses its own tasks. See hgs guide extension-runtime.
Run computes an offline metric. See hgs guide extension-wasm.
Service simulates effects. Resident previews private state on Linux with
up to four local Codex runs and native review per effect.
Stop if unsupported. Install or deliver only with authorization.

For session and process providers see hgs guide providers.

Save first.draft.json as UTF-8. Use your own namespace before sharing.
  {"id":"ember.watch","version":"1.0.0","contributes":[{"id":"now","query":"overview.attention/1"}]}

Use 1-4 distinct queries and unique contribution IDs. Compose derives slots,
scope, features and permissions. Use - for stdin.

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
