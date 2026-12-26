# Maintain the curated release catalog

The desktop downloads one first-party GitHub snapshot only when someone
explicitly selects it in **Settings → Extensions → Catalog → Import… →
Examples and developer tools**. The native
`extension_release_catalog_preview` command fixes the repository to
`ufna/zerus` and pins the path, commit and file fingerprint. It refuses
redirects, encoded bodies, files over 256 KiB and digest mismatches
before parsing. Browsing the catalog and opening the bundled
example require no download. Installation, updates and enabling remain
separate decisions.

For a new data file usable without updating the desktop, see the
[independent catalog release guide](../../../../../catalog/README.md).

## Reproduce the pinned bytes

[kiln.json](kiln.json) offers `kiln.batch-watch` 1.1.0 and withdraws
1.0.0. Run these checks from the repository root with the pinned commit
available locally and the locked Cargo dependencies cached.

```sh
set -euo pipefail
crate=crates/extension-contract
manifests="$crate/examples/batch-watch"
file=client/src/extensions/examples/catalogs/kiln.json
commit=a92240e65e7f8edc00ac06da7f16b3beaf368aae

cargo run --offline --locked --quiet --manifest-path "$crate/Cargo.toml" --example catalog -- \
  build kiln "$manifests/1.1.0.json" --withdraw "$manifests/1.0.0.json" | cmp - "$file"
cargo run --offline --locked --quiet --manifest-path "$crate/Cargo.toml" --example catalog -- check "$file"
git show "$commit:$file" | cmp - "$file"
git show "$commit:$file" | shasum -a 256
```

The SHA-256 of all 863 bytes, including the final newline, must be
`c508e9b420f8cb6a7b625e7e85c69e29e4d199f4b0e317239322c9ad6d6c3ef1`.
The checker separately reports each manifest digest.

Run the author, native and desktop tests with OpenSSL 3, the desktop
build prerequisites and the client's locked dependencies available.

```sh
python3 -B crates/extension-contract/tests/catalog.py
cargo test --offline --locked --manifest-path client/src-tauri/Cargo.toml --lib settings::extension_packages::release
(cd client && ./node_modules/.bin/vitest run src/ui/screens/settings/ExtensionCatalog.render.test.ts)
```

To opt in to an actual HTTPS check of the reviewed GitHub file, run

```sh
cargo test --locked --manifest-path client/src-tauri/Cargo.toml --lib check_live_release_catalog -- --ignored
```

## Submit a subsequent snapshot

1. In an internal PR, submit the versioned source manifests, a new static
   JSON file in this directory and its exact reproduction test. Preserve
   the previous snapshot. Check namespace stewardship, every package ID
   prefix, version increase, capability and permission change. Compare
   withdrawals against the original manifests. Exclude URLs, executable
   code, user data and secrets. Review and merge those exact bytes into
   `main` first.
2. In a separate internal PR, repeat the checks above for the new path
   and full merge commit. Update `FILE`, `COMMIT`, `DIGEST` and the
   test's matching `include_bytes!` in
   [release.rs](../../../../src-tauri/src/settings/extension_packages/release.rs).
   Review the pins together and rerun the tests. This order avoids a
   commit referring to its own hash. Never point the client at a mutable
   branch, tag or latest release.

The pin establishes which reviewed bytes this client accepts. This
unsigned snapshot has no publisher signature, expiry, freshness check
or revocation channel. A namespace alone cannot establish authorship.
An unsigned offer cannot update a publisher-pinned installation.
Withdrawals are exact-version advisories and leave installed copies
untouched. A newer PR takes effect for users when a client ships its
new pin. See the [author guide](../../../../../crates/extension-contract/README.md#share-an-offline-catalog)
for signed editions and publisher updates.
