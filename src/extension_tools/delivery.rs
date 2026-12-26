//! Explicit delegation. Files supply data, never programs, destinations or
//! trust roots. A helper may have acted even when its reply is lost.
use super::{input, publish};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zerus_client_core::{
    actions::{Exit, Invocation},
    run::run_isolated_limited,
};
use zerus_extension_contract::{Catalog, CatalogEdition, MAX_CATALOG_BYTES};

pub(super) type Result<T> = std::result::Result<T, Value>;

pub(super) fn issue(error: &str, hint: &str) -> Value {
    json!({"apiVersion":1,"error":error,"path":"$","hint":hint})
}

pub(super) fn usage() -> Value {
    issue(
        "usage",
        "See hgs guide extension-delivery for argument order and required pins.",
    )
}

pub(super) fn string(value: &OsStr) -> Result<&str> {
    value.to_str().ok_or_else(usage)
}

pub(super) fn number<T: std::str::FromStr>(value: &OsStr) -> Result<T> {
    let value = string(value)?;
    if value.is_empty()
        || value.len() > 20
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(usage());
    }
    value.parse().map_err(|_| usage())
}

pub(super) fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn file(path: &OsStr) -> Result<String> {
    input::file(path, MAX_CATALOG_BYTES)
        .map_err(|_| issue("input", "Use a local UTF-8 catalog file up to 256 KiB."))
}

pub(super) fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub(super) fn digest(path: &OsStr) -> Result<Value> {
    let text = file(path)?;
    Ok(json!({"apiVersion":1,"scope":"file","sha256":sha(&text),"bytes":text.len()}))
}

// Credentials stay at the signer or publication endpoint. These programs
// receive the exact payload on stdin, with no inherited login environment.
fn invoke(program: &OsStr, args: Vec<String>, bytes: Vec<u8>, limit: usize) -> Result<Vec<u8>> {
    let path = Path::new(program);
    if !path.is_absolute()
        || !path.is_file()
        || (cfg!(windows)
            && !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
    {
        return Err(issue(
            "helper",
            "Specify the absolute path of a trusted installed executable.",
        ));
    }
    let system = cfg!(windows)
        .then(|| std::env::var("SystemRoot").ok())
        .flatten();
    let env = system.as_deref().map(|value| [("SystemRoot", value)]);
    let call = Invocation {
        args,
        stdin: Some(bytes),
        timeout: Duration::from_secs(30),
        request_id: None,
    };
    match run_isolated_limited(path, &call, env.as_ref().map_or(&[], |e| &e[..]), limit) {
        Ok(Exit::Code {
            code: 0, stdout, ..
        }) => Ok(stdout),
        Ok(Exit::StartFailed(_)) => Err(issue("helper", "The trusted helper could not start.")),
        _ => Err(unknown()),
    }
}

fn unknown() -> Value {
    issue(
        "unknown",
        "The helper may have acted. Check the signer or destination before any retry.",
    )
}

pub(super) fn sign(args: &[OsString]) -> Result<String> {
    let [path, ns, namespace, k, key, n, sequence, i, issued, e, expires, d, digest, s, signer] =
        args
    else {
        return Err(usage());
    };
    if ns != "--namespace"
        || k != "--key"
        || n != "--sequence"
        || i != "--issued-at"
        || e != "--expires-at"
        || d != "--expect-sha256"
        || s != "--signer"
    {
        return Err(usage());
    }
    let text = file(path)?;
    if sha(&text) != string(digest)? {
        return Err(issue(
            "digest_mismatch",
            "Review the unsigned catalog and pin the SHA-256 of that exact file.",
        ));
    }
    let catalog = Catalog::parse(&text)
        .map_err(|_| issue("invalid", "Check the unsigned file with catalog check."))?;
    if catalog.namespace != string(namespace)? {
        return Err(issue(
            "namespace",
            "The selected publisher namespace differs from the catalog.",
        ));
    }
    let key = string(key)?;
    let edition = CatalogEdition {
        sequence: number(sequence)?,
        issued_at: number(issued)?,
        expires_at: number(expires)?,
        next_key: None,
    };
    let current = || {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if edition.is_current(now) {
            Ok(())
        } else {
            Err(issue(
                "expired",
                "Use a current UTC window in Unix seconds of at most 30 days.",
            ))
        }
    };
    current()?;
    let payload = edition
        .signing_bytes(&catalog, key)
        .map_err(|_| issue("invalid", "Check the public key, edition number and dates."))?;
    let output = invoke(signer, vec![], payload, 130)?;
    let line = std::str::from_utf8(&output).map_err(|_| unknown())?;
    let signature = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    if !hex(signature, 128) {
        return Err(unknown());
    }
    let signed = edition.seal(&catalog, key, signature, None).map_err(|_| {
        issue(
            "signature",
            "The signature could not be verified. Check the signer and key before retrying.",
        )
    })?;
    current()?;
    // The CLI writes one newline. The exact emitted file must stay within the file limit.
    if signed.len() >= MAX_CATALOG_BYTES {
        return Err(issue(
            "limit",
            "Reduce the catalog size to fit the signed document.",
        ));
    }
    String::from_utf8(signed).map_err(|_| unknown())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Receipt {
    api_version: u32,
    namespace: String,
    sequence: u32,
    sha256: String,
}

pub(super) fn publish(args: &[OsString]) -> Result<Value> {
    let [file, flag, program, ns, namespace, k, key, d, pin] = args else {
        return publish::publish(args);
    };
    if flag != "--publisher" || ns != "--namespace" || k != "--key" || d != "--expect-sha256" {
        return Err(usage());
    }
    let (namespace, key, pin) = (string(namespace)?, string(key)?, string(pin)?);
    let (text, sequence) = publish::verified(file, namespace, key, pin)?;
    let args = vec![namespace.to_owned(), sequence.to_string(), pin.to_owned()];
    let response = invoke(program, args, text.into_bytes(), 1024)?;
    if response.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Err(unknown());
    }
    let receipt: Receipt = serde_json::from_slice(&response).map_err(|_| unknown())?;
    if receipt.api_version != 1
        || receipt.namespace != namespace
        || receipt.sequence != sequence
        || receipt.sha256 != pin
    {
        return Err(unknown());
    }
    Ok(
        json!({"apiVersion":1,"namespace":namespace,"sequence":sequence,"sha256":pin,"acknowledged":true}),
    )
}
