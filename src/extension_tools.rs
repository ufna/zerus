//! Local authoring and review. Keep file I/O in the shared command modules
//! so the desktop contract library stays independent of the filesystem.
use std::ffi::OsString;
use std::process::ExitCode;

mod author_sdk;
mod board;
mod delivery;
mod desktop;
mod executable;
mod fleet;
mod incidents;
mod index;
#[cfg(feature = "bundled-workflows")]
mod plan;
#[cfg(feature = "bundled-workflows")]
mod propose;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod provider;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const SENDER_CUSTODY: &str = "HGS_PROVIDER_SENDER_CUSTODY_FD";
#[cfg(all(feature = "bundled-workflows", any(target_os = "linux", target_os = "macos")))]
pub(crate) use provider::released;
mod publish;
mod runner;
mod service;
#[cfg(target_os = "linux")]
pub(crate) use service::resident;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod worker_limits;

#[path = "../crates/extension-contract/src/tools/author.rs"]
mod author;
#[path = "../crates/extension-contract/src/tools/catalog.rs"]
mod catalog;
#[path = "../crates/extension-contract/src/tools/check.rs"]
mod check;
#[path = "../crates/extension-contract/src/tools/input.rs"]
mod input;
#[path = "../crates/extension-contract/src/tools/schema.rs"]
mod schema;

fn help() -> String {
    [
        "hgs guide extension                                  author workflow for agents
hgs extension create ID [starter]                    write a starter (overview, background, inspector, teams, board, workflow)
hgs extension board --describe                       local task board operations, event pages and receipts
hgs extension board [--check] FILE                  validate offline or send a local board request
hgs extension board [--remote ALIAS] [--replica NAME] -   use a board on stdin or save a sync page
hgs extension board --offline NAME [BEFORE]          read cached tasks without contacting a peer
hgs extension runner --describe                        build a reviewed manifest in an isolated workspace
",
        #[cfg(feature = "bundled-workflows")]
        "hgs extension plan FILE --next-node N                preview a portable Teams phase draft
hgs extension propose --describe                     preview a Teams decision against pinned evidence
",
        "hgs extension run --help                             run a pinned offline Wasm metric with an explicit grant
hgs extension wasm --help                            package, install and run local Wasm metrics
hgs extension resident --describe                    install and manage local session services
hgs extension provider --describe                    receive local process results on Linux and macOS
hgs extension service --describe                     test an independent scheduler with synthetic sessions
hgs extension dev FILE                               preview synthetic results locally
hgs extension validate FILE                          check APIs, grants and package digest
hgs extension submit FILE [--previous FILE]          prepare a local catalog proposal on stdout
hgs guide extension-submit                           register a publisher and submit a catalog PR
hgs extension describe                               machine-readable author API and drafts
hgs extension compose DRAFT                          derive a complete manifest from queries
hgs extension draft FILE                             edit a validated manifest as a draft
hgs extension review [OLD] NEW                       preview, compare and prepare a handoff
hgs extension template                               write the Markdown submission form
hgs extension init ID overview|background|inspector|teams|board|workflow   write a starter manifest
hgs extension schema [--draft]                       write a manifest or draft JSON Schema
hgs extension preview FILE                           preview on synthetic sessions
hgs extension diff OLD NEW                           review an update and its grants
hgs extension check [--expect-sha256 HEX] FILE        validate and fingerprint
hgs extension check --compatibility FILE             compare required and available APIs
hgs extension check --contracts                      list slot APIs and queries
hgs extension catalog --help                         build and verify local catalogs

Use a package ID like ember.shift-watch. Redirect stdout to save JSON.
Use - for one draft or manifest input from stdin. Authoring commands do not change installed packages.

hgs guide extension-delivery                         delegate signing, publishing and installation
hgs extension index --help                          sign or read a paged catalog snapshot
hgs extension digest FILE                            SHA-256 of exact catalog file bytes
hgs extension sign CATALOG ...                       sign via an authorized external signer
hgs extension publish SIGNED ...                     release to a directory or trusted publisher
hgs extension incidents --help                      review and apply two-signature safety decisions
hgs extension installed                              show local packages and store revision
hgs extension install|update|enable|disable ...       apply one exact desktop change
Exit codes: 0 success, 1 rejected or I/O error, 2 usage, 3 newer slot API required.",
    ]
    .concat()
}

// Shared by local package and workflow tools, including platforms without Wasm.
fn package_identity(id: &str) -> delivery::Result<()> {
    let label = |s: &str| {
        (1..=40).contains(&s.len())
            && s.as_bytes()[0].is_ascii_lowercase()
            && !s.ends_with('-')
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    };
    if id.len() > zerus_extension_contract::MAX_ID_BYTES
        || !id.contains('.')
        || !id.split('.').all(label)
        || matches!(id.split('.').next(), Some("studio" | "zerus" | "review"))
    {
        return Err(delivery::issue(
            "id",
            "Use an unreserved package ID such as ember.progress.",
        ));
    }
    Ok(())
}

fn deliver(args: &[OsString]) -> delivery::Result<String> {
    let [cmd, rest @ ..] = args else {
        return Err(delivery::usage());
    };
    if cmd == "incidents" {
        return incidents::run(rest);
    }
    if cmd == "index" {
        return index::run(rest);
    }
    if cmd == "fleet" {
        return fleet::run(rest);
    }
    if cmd == "runner" {
        return runner::run(rest);
    }
    if cmd == "board" {
        return board::run(rest);
    }
    match cmd.to_str() {
        #[cfg(feature = "bundled-workflows")]
        Some("plan") => return plan::run(rest),
        #[cfg(feature = "bundled-workflows")]
        Some("propose") => return propose::run(rest),
        #[cfg(not(feature = "bundled-workflows"))]
        Some("plan" | "propose") => {
            return Err(delivery::issue("unavailable", "This build has no bundled Teams tools."));
        }
        _ => {}
    }
    if cmd == "run" {
        return executable::run(rest);
    }
    if cmd == "wasm" {
        return executable::packages(rest);
    }
    if matches!(rest, [flag] if flag=="--help" || flag=="-h") {
        return Ok(include_str!("agent_guide/extension-delivery.md")
            .trim_end()
            .to_owned());
    }
    if args.iter().any(|arg| arg.len() > 4096) {
        return Err(delivery::usage());
    }
    let report = match cmd.to_str() {
        Some("digest") if rest.len() == 1 => delivery::digest(&rest[0])?,
        Some("sign") => return delivery::sign(rest),
        Some("publish") => delivery::publish(rest)?,
        _ => desktop::run(args)?,
    };
    Ok(report.to_string())
}

pub fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    // Read one extra argument so excess inputs are rejected, never truncated.
    let args: Vec<_> = args.take(catalog::MAX_ARGS + 2).collect();
    if let [cmd, rest @ ..] = args.as_slice() {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if cmd == "provider" {
            return provider::run(rest);
        }
        if cmd == "resident" {
            return service::run_resident(rest);
        }
        if cmd == "service" {
            return service::run(rest);
        }
    }
    if matches!(
        args.first().and_then(|cmd| cmd.to_str()),
        Some(
            "digest"
                | "board"
                | "runner"
                | "plan"
                | "propose"
                | "run"
                | "wasm"
                | "index"
                | "fleet"
                | "sign"
                | "publish"
                | "incidents"
                | "installed"
                | "install"
                | "update"
                | "enable"
                | "disable"
        )
    ) {
        use std::io::Write;
        return match deliver(&args) {
            Ok(output) => author::print_output(&output, true),
            Err(error) => {
                let _ = writeln!(std::io::stderr().lock(), "{error}");
                if error["error"] == "usage" {
                    ExitCode::from(2)
                } else {
                    ExitCode::FAILURE
                }
            }
        };
    }
    let output = match args.as_slice() {
        [] => help(),
        [flag] if flag == "-h" || flag == "--help" || flag == "help" => help(),
        [cmd, ..] if matches!(cmd.to_str(), Some("create" | "dev" | "validate" | "submit")) => {
            return author_sdk::run(&args);
        }
        [cmd, flag]
            if matches!(
                cmd.to_str(),
                Some("compose" | "describe" | "draft" | "review" | "template")
            ) && (flag == "-h" || flag == "--help") =>
        {
            include_str!("agent_guide/extension.md")
                .trim_end()
                .to_owned()
        }
        [cmd] if cmd == "schema" => schema::manifest(false).to_string(),
        [cmd, flag] if cmd == "schema" && flag == "--draft" => schema::manifest(true).to_string(),
        // Machine setup copies src but not docs. The installed-command test
        // checks this snapshot against the GitHub submission template.
        [cmd] if cmd == "template" => include_str!("extension-proposal.md").trim_end().to_owned(),
        [cmd, rest @ ..] if cmd == "catalog" => return catalog::dispatch(rest),
        [cmd, rest @ ..] if cmd == "check" => return check::dispatch(rest),
        _ => return author::run(&args),
    };
    author::print_output(&output, true)
}
