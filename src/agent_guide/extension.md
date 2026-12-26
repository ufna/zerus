Extension authoring (hgs guide extension)

Run locally in a new directory. No account, source checkout or network is needed.
Packages select built-in views. They cannot read messages or run code.

  hgs extension describe
  hgs extension schema --draft

Expect apiVersion 1. Read queries, activity, limits, examples.first and examples.update.
If the exact result is missing, describe the gap with a synthetic example in
the proposal. Never invent queries or broaden access to approximate the request.

Save this draft as first.draft.json in UTF-8. Choose your own namespace before sharing.

  {"id":"ember.watch","version":"1.0.0","contributes":[{"id":"now","query":"overview.attention/1"}]}

Use 1 to 4 distinct queries and unique contribution IDs. Supply rules for activity.groups/1
only. Omit unused fields. Compose derives slots, scope, features and permissions.
Use - for one draft or manifest on stdin. Write to fresh paths only.

  hgs extension compose first.draft.json > first.json
  hgs extension review first.json
  hgs extension check first.json
  hgs extension draft first.json > next.draft.json

Keep the package ID and any explicit minimum API versions. Set version to 1.1.0 and
append {"id":"jobs","query":"sessions.background/1"} to contributes in next.draft.json.

  hgs extension compose next.draft.json > next.json
  hgs extension review first.json next.json
  hgs extension preview next.json
  hgs extension diff first.json next.json
  hgs extension check next.json

In the review, read preview for synthetic results, required APIs, permissions and digest.
Check update.permissionsAdded for sessions.view.render/1. Explain each new permission
using handoff.grants.
Remove unnecessary contributions and compose again. For an unsigned catalog, match the
namespace to the package ID. Attach the diff to an update proposal.

  hgs extension catalog build ember next.json > catalog.json
  hgs extension catalog check catalog.json
  hgs extension template > proposal.md

Check each exit code. On 1 (invalid input or I/O) or 2 (usage), read JSON stderr.
Use path and hint when present, fix the input and rerun. On 3 the API is too old.
Inspect output for diagnostics and stop. Never lower minimums to bypass a rejection.

Give the person the manifest, catalog, review and proposal for approval. Keep keys,
signing, publishing, installation and enabling with the person.
