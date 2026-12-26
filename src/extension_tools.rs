//! Local authoring and review. Keep file I/O in the shared command modules
//! so the desktop contract library stays independent of the filesystem.
use std::ffi::OsString;
use std::process::ExitCode;

mod delivery;
mod desktop;
mod publish;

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

const HELP: &str = "hgs guide extension                                  author workflow for agents
hgs extension describe                               machine-readable author API and drafts
hgs extension compose DRAFT                          derive a complete manifest from queries
hgs extension draft FILE                             edit a validated manifest as a draft
hgs extension review [OLD] NEW                       preview, compare and prepare a handoff
hgs extension template                               write the Markdown submission form
hgs extension init ID overview|background|inspector   write a starter manifest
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
hgs extension digest FILE                            SHA-256 of exact catalog file bytes
hgs extension sign CATALOG ...                       sign via an authorized external signer
hgs extension publish SIGNED ...                     release to a directory or trusted publisher
hgs extension installed                              show local packages and store revision
hgs extension install|update|enable|disable ...       apply one exact desktop change
Exit codes: 0 success, 1 rejected or I/O error, 2 usage, 3 newer slot API required.";

fn deliver(args: &[OsString]) -> delivery::Result<String> {
    let [cmd, rest @ ..] = args else {
        return Err(delivery::usage());
    };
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
    if matches!(
        args.first().and_then(|cmd| cmd.to_str()),
        Some(
            "digest"
                | "sign"
                | "publish"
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
        [] => HELP.to_owned(),
        [flag] if flag == "-h" || flag == "--help" || flag == "help" => HELP.to_owned(),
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
