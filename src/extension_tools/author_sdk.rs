//! Offline entry points for the catalog author workflow.
use super::author;
use serde::Serialize;
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::process::ExitCode;
use zerus_extension_contract::Manifest;

const HELP: &str =
    "hgs extension create ID [overview|background|inspector|teams|board|workflow]   manifest (default overview)
hgs extension dev FILE                                   synthetic preview
hgs extension validate FILE                              API, digest and grant review
hgs extension submit FILE [--previous FILE]              local JSON proposal for a catalog PR

Use a package ID like ember.watch and - for one input from stdin.
Use the last published manifest with --previous on updates. Check exit status before
saving stdout. Exit 3 returns diagnostics only. No files are written or uploaded.
See hgs guide extension-submit for the listing and registration steps.";

fn usage() -> Value {
    json!({"error":"usage", "path":"$", "hint":HELP})
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Proposal<'a> {
    api_version: u32,
    kind: &'static str,
    namespace: &'a str,
    manifest_path: String,
    manifest: &'a Manifest,
    review: Value,
    previous: Option<Value>,
}

fn submit(file: &OsStr, previous: Option<&OsStr>) -> Result<(String, bool), Value> {
    let (package, review) = author::reviewed(file, previous)?;
    author::authorable(&package.manifest)?;
    if review["preview"]["compatible"] != true {
        return Ok((format!("{review:#}"), false));
    }
    let (namespace, name) = package.manifest.id().split_once('.').ok_or_else(usage)?;
    let version = review["preview"]["version"].as_str().ok_or_else(usage)?;
    let previous = previous.map(|_| {
        let old = &review["update"]["old"];
        json!({"version":old["version"],"digest":old["digest"]})
    });
    let proposal = Proposal {
        api_version: 1,
        kind: "zerus-extension-proposal",
        namespace,
        manifest_path: format!("catalog/{namespace}/manifests/{name}-{version}.json"),
        manifest: &package.manifest,
        review,
        previous,
    };
    // Serialize the typed manifest directly to preserve canonical field order.
    let output = serde_json::to_string(&proposal).map_err(
        |_| json!({"error":"invalid","path":"$", "hint":"Could not encode the proposal."}),
    )?;
    Ok((output, true))
}

fn evaluate(args: &[OsString]) -> Result<(String, bool), Value> {
    if args.iter().any(|arg| arg.len() > 4096) {
        return Err(usage());
    }
    match args {
        [_, flag] if flag == "-h" || flag == "--help" => Ok((HELP.into(), true)),
        [cmd, id] if cmd == "create" => {
            author::evaluate(&["init".into(), id.clone(), "overview".into()])
        }
        [cmd, id, starter] if cmd == "create" => {
            author::evaluate(&["init".into(), id.clone(), starter.clone()])
        }
        [cmd, file] if cmd == "dev" => author::evaluate(&["preview".into(), file.clone()]),
        [cmd, file] if cmd == "validate" => author::evaluate(&["review".into(), file.clone()]),
        [cmd, file] if cmd == "submit" => submit(file, None),
        [cmd, file, flag, old] if cmd == "submit" && flag == "--previous" => {
            submit(file, Some(old))
        }
        _ => Err(usage()),
    }
}

pub(super) fn run(args: &[OsString]) -> ExitCode {
    author::print_result(evaluate(args).map_err(|mut err| {
        if err["error"] == "usage" {
            err["hint"] = json!(HELP);
        }
        err
    }))
}
