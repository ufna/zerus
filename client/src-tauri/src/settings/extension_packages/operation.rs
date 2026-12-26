//! One local request from hgs on stdin. The request names a package and
//! pins the revision and contents. Only the running bundle selects a store.
use super::{
    check_time, verify_signed_catalog, Action, CatalogProof, Change, Error, Packages, Result,
    Snapshot, LIMIT, MAX_CATALOG_BYTES, MAX_ID_BYTES, MAX_REVISION,
};
use crate::identity::Identity;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::Path;
use zerus_extension_contract::requirements;

// Allow a full signed document encoded as a JSON string with escapes.
const REQUEST_LIMIT: usize = 2 << 20;

// An explicitly null key must never select the unsigned path.
fn key<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields, rename_all = "lowercase")]
enum Request {
    List {},
    Install {
        revision: u64,
        id: String,
        digest: String,
        text: String,
        #[serde(rename = "publicKey", default, deserialize_with = "key")]
        public_key: Option<String>,
    },
    Update {
        revision: u64,
        id: String,
        digest: String,
        current: String,
        text: String,
        #[serde(rename = "publicKey", default, deserialize_with = "key")]
        public_key: Option<String>,
    },
    Enable {
        revision: u64,
        id: String,
        digest: String,
    },
    Disable {
        revision: u64,
        id: String,
        digest: String,
    },
}

fn pin(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn change(request: Request) -> Result<Option<Change>> {
    let (revision, id, action, digest, current, input) = match request {
        Request::List {} => return Ok(None),
        Request::Install {
            revision,
            id,
            digest,
            text,
            public_key,
        } => (
            revision,
            id,
            Action::Install,
            Some(digest),
            None,
            Some((text, public_key)),
        ),
        Request::Update {
            revision,
            id,
            digest,
            current,
            text,
            public_key,
        } => (
            revision,
            id,
            Action::Update,
            Some(digest),
            Some(current),
            Some((text, public_key)),
        ),
        Request::Enable {
            revision,
            id,
            digest,
        } => (
            revision,
            id,
            Action::EnableUnwithdrawn,
            None,
            Some(digest),
            None,
        ),
        Request::Disable {
            revision,
            id,
            digest,
        } => (revision, id, Action::Disable, None, Some(digest), None),
    };
    if revision > MAX_REVISION
        || id.is_empty()
        || id.len() > MAX_ID_BYTES
        || !digest.iter().chain(&current).all(|s| pin(s))
    {
        return Err(Error::Invalid);
    }
    let (text, proof) = match input {
        None => (None, None),
        Some((text, None)) => {
            if text.len() > LIMIT {
                return Err(Error::Limit);
            }
            (Some(text), None)
        }
        Some((text, Some(public_key))) => {
            if text.len() > MAX_CATALOG_BYTES || public_key.len() > 64 {
                return Err(Error::Limit);
            }
            let (catalog, edition) =
                verify_signed_catalog(&text, &public_key).map_err(|_| Error::Publisher)?;
            if edition.as_ref().is_none_or(|e| e.next_key.is_some()) {
                return Err(Error::Publisher);
            }
            check_time(edition.as_ref())?;
            let entry = catalog
                .packages
                .iter()
                .find(|p| p.manifest.id() == id && digest.as_ref() == Some(&p.digest))
                .ok_or(Error::Stale)?;
            let manifest =
                String::from_utf8(entry.manifest.canonical_json()?).map_err(|_| Error::Invalid)?;
            // Pass the complete proof. The native writer authenticates the
            // offer again, then compares time, key and floor under its lock.
            let proof = CatalogProof {
                text,
                public_key,
                repository: false,
                repository_source: None,
                repository_saved: None,
            };
            (Some(manifest), Some(proof))
        }
    };
    Ok(Some(Change {
        revision,
        id,
        action,
        current,
        digest,
        text,
        proof,
        accept_next_key: None,
    }))
}

fn summary(snapshot: Snapshot) -> Result<Value> {
    let mut packages = Vec::with_capacity(snapshot.packages.len());
    for item in snapshot.packages {
        let [major, minor, patch] = item.manifest.version()?;
        let compatible = item
            .manifest
            .slot_requirements()?
            .iter()
            .all(|r| r.compatible());
        let mut row = json!({
            "id": item.manifest.id(),
            "version": format!("{major}.{minor}.{patch}"),
            "digest": item.digest,
            "enabled": item.enabled && compatible,
            "compatible": compatible,
            "withdrawn": item.withdrawn(),
            "permissions": requirements(item.manifest.contributions())?.permissions,
        });
        if let Some(key) = item.publisher_key {
            row["publisherKey"] = json!(key);
        }
        if let Some(sequence) = item.publisher_sequence {
            row["publisherSequence"] = json!(sequence);
        }
        packages.push(row);
    }
    Ok(json!({"apiVersion":1, "revision":snapshot.revision, "packages":packages}))
}

pub(super) fn execute(input: impl Read, dir: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    input
        .take(REQUEST_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Invalid)?;
    if bytes.len() > REQUEST_LIMIT {
        return Err(Error::Limit);
    }
    // Serde also accepts positional arrays for some tagged variants.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Error::Invalid);
    }
    let request = serde_json::from_slice::<Request>(&bytes).map_err(|_| Error::Invalid)?;
    let change = change(request)?;
    if !dir.is_absolute() {
        return Err(Error::Storage);
    }
    let store = Packages::new(dir, false);
    if matches!(dir.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        match change.as_ref().map(|c| &c.action) {
            None => return summary(Snapshot::default()),
            Some(Action::Install) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(dir)
                        .map_err(|_| Error::Storage)?;
                }
                #[cfg(not(unix))]
                zerus_client_core::fsx::ensure_private_dir(dir).map_err(|_| Error::Storage)?;
            }
            _ => return Err(Error::Stale),
        }
    }
    summary(match change {
        Some(change) => store.change(change)?,
        None => store.read()?,
    })
}

pub(super) fn reply(result: Result<Value>, mut output: impl Write) -> i32 {
    let (status, value) = match result {
        Ok(value) => (0, value),
        Err(error) => {
            let code = match error {
                Error::Unsupported(_) => Error::Incompatible,
                Error::Expected { .. } => Error::Permissions,
                other => other,
            };
            (1, json!({"apiVersion":1, "error":code}))
        }
    };
    if writeln!(output, "{value}").is_err() {
        1
    } else {
        status
    }
}

pub(crate) fn operation(identity: &Identity) -> i32 {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let result = if std::env::args_os().len() != 2 {
        Err(Error::Invalid)
    } else if std::env::var_os("ZERUS_CLIENT_REPLAY").is_some_and(|s| !s.is_empty())
        || !std::env::var_os(home).is_some_and(|s| Path::new(&s).is_absolute())
    {
        Err(Error::Storage)
    } else {
        execute(io::stdin().lock(), &identity.data_dir_now())
    };
    reply(result, io::stdout().lock())
}
