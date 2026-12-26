## Extension proposal

- What should someone be able to do and where will they see it?
- Package ID, namespace, maintainer handle and license
- Link to the previous reviewed release, or evidence of namespace ownership for a first submission
- Manifest paths, proposed catalog version and digest
- Minimum slot APIs, changes to permissions and why each new permission is necessary
- Data boundaries, failure behavior, test results on synthetic data and rollback steps
- For a new API request, describe the missing result, a synthetic example including empty input, expected limits and how an older host should respond.

## Review

- [ ] Author ran preview and check. For an update, link the output of `hgs extension diff OLD NEW` and explain each new permission.
- [ ] Author verified the files contain no credentials, private data or executable payloads.
- [ ] Maintainer recorded the reviewer, checked namespace ownership independently and reproduced the catalog from the proposed manifests.
- [ ] Reviewer checked changes to permissions, API floors, old releases and withdrawals, tried rejection and re-review, and recorded a decision on this revision.

Keep access tokens, private keys, live logs and unpublished incident details out of this PR.
