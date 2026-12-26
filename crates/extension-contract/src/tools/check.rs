//! Offline package inspection using the same schema and digest as the desktop.
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::ExitCode;
use zerus_extension_contract::{compatibility, requirements, slot_contracts, Preview, MAX_BYTES};

const USAGE: &str = "check [--expect-sha256 HEX] <MANIFEST.json|->\n\
                     check --contracts\n\
                     check --compatibility <MANIFEST.json|->";

use super::input::{self, Failure};

fn load(path: &OsStr) -> Result<String, Failure> {
    if path == "-" {
        input::read(io::stdin().lock(), MAX_BYTES)
    } else {
        input::file(path, MAX_BYTES)
    }
}

fn check(args: &[OsString]) -> Result<Value, Failure> {
    let (path, expected) = match args {
        [path] => (path, None),
        [flag, digest, path] if flag == "--expect-sha256" => {
            let hex = digest.to_str().ok_or(Failure::Usage)?;
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Failure::Usage);
            }
            (path, Some(hex))
        }
        _ => return Err(Failure::Usage),
    };
    let preview = Preview::parse(&load(path)?)?;
    if expected.is_some_and(|hex| !hex.eq_ignore_ascii_case(&preview.digest)) {
        return Err(Failure::DigestMismatch);
    }
    let required = requirements(preview.manifest.contributions())?;
    let [major, minor, patch] = preview.manifest.version()?;
    Ok(json!({
        "id": preview.manifest.id(),
        "version": format!("{major}.{minor}.{patch}"),
        "digest": preview.digest,
        "features": required.features,
        "permissions": required.permissions,
    }))
}

fn print_report(report: impl std::fmt::Display) -> Result<(), Failure> {
    writeln!(io::stdout().lock(), "{report}").map_err(|_| Failure::Io)
}

fn run(args: &[OsString]) -> Result<ExitCode, Failure> {
    match args {
        [flag] if flag == "--help" => print_report(USAGE)?,
        [flag] if flag == "--contracts" => {
            print_report(serde_json::to_value(slot_contracts()).map_err(|_| Failure::Io)?)?;
        }
        [flag, path] if flag == "--compatibility" => {
            let slots = compatibility(&load(path)?)?;
            print_report(serde_json::to_value(&slots).map_err(|_| Failure::Io)?)?;
            // A complete diagnostic is still a failed compatibility check.
            if slots.iter().any(|slot| !slot.compatible()) {
                return Ok(ExitCode::from(3));
            }
        }
        _ => print_report(check(args)?)?,
    }
    Ok(ExitCode::SUCCESS)
}

pub fn dispatch(args: &[OsString]) -> ExitCode {
    match run(args) {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "{}", json!({ "error": error }));
            if matches!(error, Failure::Usage) {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
