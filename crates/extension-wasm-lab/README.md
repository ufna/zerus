# Aggregate Wasm experiment

This standalone developer trial exercises a request from `kiln.batch-watch`.
The author wants the share of tool outcomes that failed. Activity groups can
count the outcomes, but cannot express that ratio. The [example module](examples/batch-watch.wat)
owns the arithmetic. The host owns the selection and disclosure decision.

The crate is unpublished and independent of Zerus. It has no application,
installer, repository or package-loader entry point. The permission and ABI
below exist only in this experiment. Nothing here changes the data-only
extension manifest or enables executable packages.

## Run on Linux or macOS

From the project root, use Rust 1.100 or newer. Cargo honors the usual
`CARGO_TARGET_DIR` so these commands can reuse a development cache.

```sh
manifest=crates/extension-wasm-lab/Cargo.toml
cargo test --locked --manifest-path "$manifest"
cargo run --locked --manifest-path "$manifest" -- --demo --grant activity.tool-outcomes/1
cargo run --locked --manifest-path "$manifest" -- --empty-demo --grant activity.tool-outcomes/1
```

The demo has 17 finished and 3 failed outcomes. It prints
`{"basisPoints":1500}` for 15%. The empty demo prints
`{"basisPoints":null}`. Omitting the grant or supplying any other grant
fails with `Denied` and no result.

To try an original compiled module against the same synthetic counts, pipe
the binary and close stdin. The host collects at most 4,097 bytes and rejects
modules larger than 4,096. Buffered stdin may read ahead. Only the built-in
example uses the WAT parser.

```sh
cargo run --locked --manifest-path "$manifest" -- --stdin --grant activity.tool-outcomes/1 < my-module.wasm
```

## Input and result

The experiment models two **disjoint** counts over an already eligible
selection of at most 256 non-inherited Activity rows. The example uses
synthetic values exclusively. It never opens a journal or contacts an agent.

| Argument | Meaning |
| --- | --- |
| `finished` | Count of `PostToolUse` |
| `failed` | Count of `PostToolUseFailure` |

The single export is `summarize_v1(i32, i32) -> i32` in that argument order.
The example rounds `10000 × failed / (finished + failed)` to the nearest
basis point. The value `-1` is required exactly when both counts are zero.
Otherwise the result must be between 0 and 10,000 inclusive. A result in
range may still be wrong. The host cannot infer the author's intent or stop
a module encoding information about the two permitted inputs in its result.

## Host and worker

1. The host checks the capability and binds the grant to the exact module
   bytes for this invocation. A nonblocking slot admits one child per host.
2. The same executable starts a fresh worker with cleared environment,
   working directory `/`, discarded stderr and a private Unix socket pair
   for standard input and output. It receives the length as a little-endian
   `u16`, then the binary. No selection data has crossed the socket yet.
3. [Wasmi](https://docs.rs/wasmi/2.0.6/wasmi/) validates and translates the
   binary inside the child. Start functions, imports, additional exports
   and incompatible signatures fail before the one-byte ready signal.
   The guest has no WASI, filesystem, network, clock or host callbacks.
4. The parent checks cancellation, grant and deadline before reading the
   two counters and again before sending two little-endian `u16` values.
   Both endpoints enforce the total limit. Neither side accepts raw event
   text, other counts, identifiers, credentials or paths as arguments.
5. The only result frame is a little-endian `i32`. The host requires the
   exact reply length, a successful child exit and a still-valid grant.
   It discards late results, protocol failures and partial replies.

| Resource | Bound per invocation |
| --- | --- |
| Wasm binary | 4 KiB plus Wasmi strict validation limits |
| Guest instances | One |
| Linear memory | One memory up to 64 KiB |
| Tables | One table up to 16 entries |
| Value stack and call depth | 16 KiB and 32 calls |
| Interpreter fuel | 20,000 units |
| Wall time | One second starting before child creation |
| Selection and reply | Four bytes in, one ready byte and four result bytes out |

The parent uses nonblocking I/O and checks the deadline while waiting.
SIGINT and SIGTERM cancel execution. SIGHUP revokes the grant. The host sets
a non-reaping SIGCHLD handler before spawning its only worker. On normal
returns and Rust unwinding the supervisor attempts to kill and reap a
still-running child. Loss of wait ownership disarms signalling. Revocation
after disclosure can discard the result but cannot retract data already sent.

## Evaluation limits

This is a process-lifetime and interpreter-boundary experiment. The child
runs under the caller's OS identity. No kernel sandbox restricts the native
interpreter. Open nonstandard file descriptors lacking close-on-exec can
pass into the native worker even with a cleared environment. Run from a
clean launcher without sensitive descriptors. The interpreter's heap and
total process RSS are outside the guest memory limit. Abrupt parent death
can skip cleanup and leave a worker running. Any wider trial needs independent
OS confinement and external resource and lifetime limits covering both
processes. The timer excludes waiting for the developer to supply stdin.
It cannot interrupt a blocked OS spawn, a synchronous host callback or a
kernel wait. The only count provider is an immediate synthetic value.
Separate command invocations each have their own slot.

Tests exercise the actual worker with malformed modules, forbidden imports,
oversized allocations, growth, recursion, loops and invalid results. The
supervisor tests also use a silent disposable child and a controlled peer
to exercise timeouts, cancellation, revocation, excess bytes and a crash
after a complete reply. These checks cover resource handling on the tested
platform. They do not qualify running third-party code in the application.
