//! The caller selects the publisher key out of band. An envelope cannot
//! choose its own key, publisher identity or verification algorithm.
use super::{Catalog, Error, Result, MAX_CATALOG_BYTES};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const DOMAIN: &[u8] = b"zerus-extension-catalog/v1\n";
pub(super) const KIND: &str = "zerus-signed-catalog";

impl Catalog {
    /// The exact bytes an external Ed25519 signer must sign.
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        Ok([DOMAIN, &self.canonical_json()?].concat())
    }
}

fn lowercase_hex<const N: usize>(text: &str) -> Result<[u8; N]> {
    if text.len() != N * 2 || text.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(Error::Invalid);
    }
    let mut bytes = [0; N];
    hex::decode_to_slice(text, &mut bytes).map_err(|_| Error::Invalid)?;
    Ok(bytes)
}

pub(super) fn publisher_key(text: &str) -> Result<VerifyingKey> {
    let bytes = lowercase_hex(text)?;
    let key = VerifyingKey::from_bytes(&bytes).map_err(|_| Error::Invalid)?;
    // from_bytes retains the supplied encoding. Ask the library to encode
    // the decoded key again so each accepted key has a single spelling.
    if key.is_weak() || VerifyingKey::from(key.to_edwards()).to_bytes() != bytes {
        return Err(Error::Invalid);
    }
    Ok(key)
}

pub fn valid_publisher_key(key: &str) -> bool {
    publisher_key(key).is_ok()
}

pub(super) fn verify(key: &VerifyingKey, bytes: &[u8], signature: &str) -> Result<()> {
    let sig = Signature::from_bytes(&lowercase_hex(signature)?);
    key.verify_strict(bytes, &sig).map_err(|_| Error::Invalid)
}

pub(super) fn envelope<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T> {
    if text.len() > MAX_CATALOG_BYTES {
        return Err(Error::Limit);
    }
    if !text.trim_start().starts_with('{') {
        return Err(Error::Invalid);
    }
    serde_json::from_str(text).map_err(|_| Error::Invalid)
}

pub(super) fn encode(envelope: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(envelope).map_err(|_| Error::Invalid)?;
    if bytes.len() > MAX_CATALOG_BYTES {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    schema: u32,
    kind: String,
    #[serde(borrow)]
    catalog: &'a RawValue,
    signature: String,
}

/// Immutable after verification. Editing a catalog requires a new signature.
#[derive(Clone, Debug, Serialize)]
pub struct SignedCatalog {
    schema: u32,
    kind: &'static str,
    catalog: Catalog,
    signature: String,
}

impl SignedCatalog {
    pub fn parse(text: &str, public_key: &str) -> Result<Self> {
        // Keep the original inner JSON for duplicate-key and raw-size checks.
        let data: Envelope<'_> = envelope(text)?;
        if data.schema != 1 {
            return Err(Error::Incompatible);
        }
        if data.kind != KIND {
            return Err(Error::Invalid);
        }
        Self::seal(
            Catalog::parse(data.catalog.get())?,
            public_key,
            &data.signature,
        )
    }

    pub fn seal(catalog: Catalog, public_key: &str, signature: &str) -> Result<Self> {
        let key = publisher_key(public_key)?;
        verify(&key, &catalog.signing_bytes()?, signature)?;
        let signed = Self {
            schema: 1,
            kind: KIND,
            catalog,
            signature: signature.to_owned(),
        };
        signed.canonical_json()?;
        Ok(signed)
    }

    pub fn canonical_json(&self) -> Result<Vec<u8>> {
        encode(self)
    }

    pub fn into_catalog(self) -> Catalog {
        self.catalog
    }
}

#[cfg(test)]
mod tests;
