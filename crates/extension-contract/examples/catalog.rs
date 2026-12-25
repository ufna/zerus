//! Build or inspect a local data-only catalog with the desktop's validator.
use serde::Serialize;
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use zerus_extension_contract::{
    Catalog, Error, Preview, SignedCatalog, Withdrawal, MAX_BYTES, MAX_CATALOG_BYTES,
    MAX_CATALOG_PACKAGES, MAX_WITHDRAWALS,
};

const USAGE: &str = "catalog build NAMESPACE [MANIFEST.json ...] [--withdraw OLD.json] ...\n\
                     catalog check <CATALOG.json|->\n\
                     catalog payload CATALOG.json\n\
                     catalog seal CATALOG.json PUBLIC_KEY_HEX SIGNATURE_HEX\n\
                     catalog verify SIGNED.json PUBLIC_KEY_HEX";
const MAX_ARGS: usize = 2 + MAX_CATALOG_PACKAGES + 2 * MAX_WITHDRAWALS;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Usage,
    Io,
    #[serde(untagged)]
    Contract(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Contract(error)
    }
}

type Result<T> = std::result::Result<T, Failure>;

fn read(input: impl Read, limit: usize) -> Result<String> {
    let mut bytes = Vec::new();
    input
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Io)?;
    if bytes.len() > limit {
        return Err(Error::Limit.into());
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid.into())
}

fn file(path: &OsStr, limit: usize) -> Result<String> {
    let raw = path.as_encoded_bytes();
    if raw.is_empty()
        || raw.starts_with(b"-")
        || matches!(raw, [b'/' | b'\\', b'/' | b'\\', ..])
        || raw.windows(3).any(|s| s == b"://")
    {
        return Err(Failure::Usage);
    }
    // Avoid waiting on named pipes. Only an explicit check - reads stdin.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(Failure::Io);
    }
    read(File::open(path).map_err(|_| Failure::Io)?, limit)
}

fn manifests(paths: Vec<&OsStr>) -> Result<Vec<Preview>> {
    paths
        .into_iter()
        .map(|path| Ok(Preview::parse(&file(path, MAX_BYTES)?)?))
        .collect()
}

fn build(namespace: &OsStr, inputs: &[OsString]) -> Result<Vec<u8>> {
    let namespace = argument(namespace)?;
    if namespace.is_empty() || namespace.starts_with('-') || inputs.is_empty() {
        return Err(Failure::Usage);
    }
    // Check both counts before reading any of the input files.
    let (mut packages, mut withdrawn) = (Vec::new(), Vec::new());
    let mut args = inputs.iter();
    while let Some(arg) = args.next() {
        let (path, list, cap) = if arg == "--withdraw" {
            (
                args.next().ok_or(Failure::Usage)?,
                &mut withdrawn,
                MAX_WITHDRAWALS,
            )
        } else {
            (arg, &mut packages, MAX_CATALOG_PACKAGES)
        };
        if list.len() >= cap {
            return Err(Error::Limit.into());
        }
        list.push(path.as_os_str());
    }
    let catalog = Catalog::build(
        namespace.to_owned(),
        manifests(packages)?,
        manifests(withdrawn)?,
    )?;
    Ok(catalog.canonical_json()?)
}

#[derive(Serialize)]
struct Summary<'a> {
    namespace: String,
    packages: Vec<Withdrawal>,
    withdrawn: Vec<Withdrawal>,
    #[serde(rename = "publisherKey", skip_serializing_if = "Option::is_none")]
    publisher_key: Option<&'a str>,
}

fn summary(catalog: Catalog, publisher_key: Option<&str>) -> Result<Vec<u8>> {
    let summary = Summary {
        namespace: catalog.namespace,
        packages: catalog.packages.into_iter().map(Withdrawal::from).collect(),
        withdrawn: catalog.withdrawn,
        publisher_key,
    };
    serde_json::to_vec(&summary).map_err(|_| Error::Invalid.into())
}

fn unsigned(path: &OsStr) -> Result<Catalog> {
    Ok(Catalog::parse(&file(path, MAX_CATALOG_BYTES)?)?)
}

fn argument(value: &OsStr) -> Result<&str> {
    value.to_str().ok_or(Failure::Usage)
}

fn write(bytes: &[u8]) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(|_| Failure::Io)
}

fn run(args: &[OsString]) -> Result<()> {
    if args.len() > MAX_ARGS || args.iter().any(|arg| arg.as_encoded_bytes().len() > 4096) {
        return Err(Error::Limit.into());
    }
    let mut line = match args {
        [arg] if arg == "--help" => USAGE.as_bytes().to_vec(),
        [arg, namespace, inputs @ ..] if arg == "build" => build(namespace, inputs)?,
        [arg, path] if arg == "check" && path == "-" => {
            let text = read(io::stdin().lock(), MAX_CATALOG_BYTES)?;
            summary(Catalog::parse(&text)?, None)?
        }
        [arg, path] if arg == "check" => summary(unsigned(path)?, None)?,
        // The external signer must receive exactly these bytes without the
        // line terminator used by the human-readable commands.
        [arg, path] if arg == "payload" => return write(&unsigned(path)?.signing_bytes()?),
        [arg, path, key, signature] if arg == "seal" => {
            SignedCatalog::seal(unsigned(path)?, argument(key)?, argument(signature)?)?
                .canonical_json()?
        }
        [arg, path, key] if arg == "verify" => {
            let key = argument(key)?;
            let signed = SignedCatalog::parse(&file(path, MAX_CATALOG_BYTES)?, key)?;
            summary(signed.into_catalog(), Some(key))?
        }
        _ => return Err(Failure::Usage),
    };
    line.push(b'\n');
    write(&line)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).take(MAX_ARGS + 1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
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
