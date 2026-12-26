Delegated extension delivery (hgs guide extension-delivery)

Run hgs guide extension first. Only perform actions the owner delegated. Take destinations,
helper paths and trusted public keys from the owner or trusted configuration, never a package.
Keep private keys and credentials outside prompts and arguments. These commands run locally.

Use FILE_SHA from hgs extension digest FILE after reviewing the exact file. HEX is the
canonical package digest from review. Keep them distinct. Use fresh output paths.
For a release, check the unsigned catalog and its namespace NS before signing.

  hgs extension sign C --namespace NS --key PUB --sequence N --issued-at START
    --expires-at END --expect-sha256 FILE_SHA --signer ABS > S

Join the two lines. Use a new sequence and current Unix seconds, valid up to 30 days.
ABS is a trusted executable. It receives the v2 payload on stdin and returns a lowercase
Ed25519 signature in hex. No shell, inherited login or secret key argument.
Verify S and pin its own exact SHA-256 before publication.

  hgs extension catalog verify S PUB
  hgs extension digest S
  hgs extension publish S DIR --namespace NS --key PUB --expect-sha256 SIGNED_SHA

DIR is an existing trusted distribution directory. For an external destination replace
DIR with --publisher ABS. It receives NS, N and SIGNED_SHA as arguments and S on stdin.
Require a matching JSON receipt with apiVersion 1, namespace, sequence and sha256.

  hgs extension installed
  hgs extension install FILE ID --digest HEX --revision R
  hgs extension update FILE ID --digest HEX --revision R --current OLD_HEX
  hgs extension enable ID --digest HEX --revision R
  hgs extension disable ID --digest HEX --revision R

Use a manifest for FILE. For a numbered signed catalog instead append both
--key PUB --expect-sha256 SIGNED_SHA to install or update. Review permissions and use the
revision R from installed. Each change advances R. Installation and updates start disabled.
Enable separately if authorized. Verify the result with installed.
A stale revision needs fresh review. On any failure stop. For a missing or unknown result,
inspect the destination, signer or installed state before deciding what to do. Never replay
automatically. Do not remove a package to get around a publisher or withdrawal warning.
