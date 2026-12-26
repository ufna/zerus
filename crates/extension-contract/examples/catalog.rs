//! Build or inspect a local data-only catalog with the desktop's validator.
use serde::Serialize;
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};
use zerus_extension_contract::{
    verify_catalog_target, verify_signed_catalog, Catalog, CatalogCheckpoint, CatalogEdition,
    Error, Preview, SignedCatalog, Withdrawal, MAX_BYTES, MAX_CATALOG_BYTES, MAX_CATALOG_PACKAGES,
    MAX_WITHDRAWALS,
};

const USAGE: &str = "catalog build NAMESPACE [MANIFEST.json ...] [--withdraw OLD.json] ...\n\
                     catalog check <CATALOG.json|->\n\
                     catalog payload CATALOG.json\n\
                     catalog seal CATALOG.json PUBLIC_KEY_HEX SIGNATURE_HEX\n\
                     catalog edition-payload CATALOG.json PUBLIC_KEY SEQUENCE ISSUED_AT EXPIRES_AT [NEXT_KEY]\n\
                     catalog edition-seal CATALOG.json PUBLIC_KEY SEQUENCE ISSUED_AT EXPIRES_AT SIGNATURE [NEXT_KEY NEXT_SIGNATURE]\n\
                     catalog verify SIGNED.json PUBLIC_KEY_HEX\n\
                     catalog verify-target SIGNED.json NAMESPACE PUBLIC_KEY_HEX [LAST_SEQUENCE LAST_SHA256]";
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
        .map(|path| Ok(Preview::for_catalog(&file(path, MAX_BYTES)?)?))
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
    #[serde(flatten)]
    edition: Option<CatalogEdition>,
}

fn summary(
    catalog: Catalog,
    publisher_key: Option<&str>,
    edition: Option<CatalogEdition>,
) -> Result<Vec<u8>> {
    let summary = Summary {
        namespace: catalog.namespace,
        packages: catalog.packages.into_iter().map(Withdrawal::from).collect(),
        withdrawn: catalog.withdrawn,
        publisher_key,
        edition,
    };
    serde_json::to_vec(&summary).map_err(|_| Error::Invalid.into())
}

fn unsigned(path: &OsStr) -> Result<Catalog> {
    Ok(Catalog::parse(&file(path, MAX_CATALOG_BYTES)?)?)
}

fn argument(value: &OsStr) -> Result<&str> {
    value.to_str().ok_or(Failure::Usage)
}

fn decimal<T: std::str::FromStr>(arg: &OsStr) -> Result<T> {
    let text = argument(arg)?;
    if (text.starts_with('0') && text.len() > 1) || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid.into());
    }
    text.parse().map_err(|_| Error::Invalid.into())
}

fn edition(args: &[OsString], seal: bool) -> Result<Vec<u8>> {
    let [path, key, sequence, issued, expires, extra @ ..] = args else {
        return Err(Failure::Usage);
    };
    let (next_key, signatures) = match (seal, extra) {
        (false, []) => (None, None),
        (false, [next]) => (Some(argument(next)?), None),
        (true, [sig]) => (None, Some((argument(sig)?, None))),
        (true, [sig, next, proof]) => (
            Some(argument(next)?),
            Some((argument(sig)?, Some(argument(proof)?))),
        ),
        _ => return Err(Failure::Usage),
    };
    let edition = CatalogEdition {
        sequence: decimal(sequence)?,
        issued_at: decimal(issued)?,
        expires_at: decimal(expires)?,
        next_key: next_key.map(str::to_owned),
    };
    let catalog = unsigned(path)?;
    let key = argument(key)?;
    // An author can sign a future edition. A recipient verifies it against
    // the local clock before seeing its summary.
    Ok(match signatures {
        Some((sig, proof)) => edition.seal(&catalog, key, sig, proof)?,
        None => edition.signing_bytes(&catalog, key)?,
    })
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Invalid)?
        .as_secs())
}

fn verify(path: &OsStr, key: &str) -> Result<Vec<u8>> {
    let (catalog, edition) = verify_signed_catalog(&file(path, MAX_CATALOG_BYTES)?, key)?;
    if let Some(window) = &edition {
        if !window.is_current(now()?) {
            return Err(Error::Invalid.into());
        }
    }
    summary(catalog, Some(key), edition)
}

// The repository client verifies metadata and target bytes independently.
// This command has no network access and cannot change the selected publisher.
fn verify_target(args: &[OsString]) -> Result<Vec<u8>> {
    let [path, namespace, key, checkpoint @ ..] = args else {
        return Err(Failure::Usage);
    };
    let previous = match checkpoint {
        [] => None,
        [sequence, digest] => {
            let digest = argument(digest)?;
            if digest.bytes().any(|b| b.is_ascii_uppercase()) {
                return Err(Error::Invalid.into());
            }
            let mut sha256 = [0; 32];
            hex::decode_to_slice(digest, &mut sha256).map_err(|_| Error::Invalid)?;
            Some(CatalogCheckpoint {
                sequence: decimal(sequence)?,
                sha256,
            })
        }
        _ => return Err(Failure::Usage),
    };
    let key = argument(key)?;
    let (catalog, edition) = verify_catalog_target(
        &file(path, MAX_CATALOG_BYTES)?,
        argument(namespace)?,
        key,
        now()?,
        previous,
    )?;
    summary(catalog, Some(key), Some(edition))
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
            summary(Catalog::parse(&text)?, None, None)?
        }
        [arg, path] if arg == "check" => summary(unsigned(path)?, None, None)?,
        // The external signer must receive exactly these bytes without the
        // line terminator used by the human-readable commands.
        [arg, path] if arg == "payload" => return write(&unsigned(path)?.signing_bytes()?),
        [arg, path, key, signature] if arg == "seal" => {
            SignedCatalog::seal(unsigned(path)?, argument(key)?, argument(signature)?)?
                .canonical_json()?
        }
        [arg, rest @ ..] if arg == "edition-payload" => return write(&edition(rest, false)?),
        [arg, rest @ ..] if arg == "edition-seal" => edition(rest, true)?,
        [arg, path, key] if arg == "verify" => verify(path, argument(key)?)?,
        [arg, rest @ ..] if arg == "verify-target" => verify_target(rest)?,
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
