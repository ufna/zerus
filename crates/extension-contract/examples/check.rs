//! Offline package inspection using the same schema and digest as the desktop.
use serde::Serialize;
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use zerus_extension_contract::{
    compatibility, requirements, slot_contracts, Error, Preview, MAX_BYTES,
};

const USAGE: &str = "check [--expect-sha256 HEX] <MANIFEST.json|->\n\
                     check --contracts\n\
                     check --compatibility <MANIFEST.json|->";

// Keep input bytes, path names and OS diagnostics out of error reports.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Usage,
    Io,
    DigestMismatch,
    #[serde(untagged)]
    Contract(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Contract(error)
    }
}

fn read(input: impl Read) -> Result<String, Failure> {
    let mut bytes = Vec::new();
    input
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Io)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit.into());
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid.into())
}

fn load(path: &OsStr) -> Result<String, Failure> {
    if path == "-" {
        return read(io::stdin().lock());
    }
    if path.is_empty() || path.as_encoded_bytes().starts_with(b"-") {
        return Err(Failure::Usage);
    }
    // Avoid waiting on named pipes. Streaming input requires an explicit '-'.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(Failure::Io);
    }
    read(File::open(path).map_err(|_| Failure::Io)?)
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

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    match run(&args) {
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
