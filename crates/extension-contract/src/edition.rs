//! Signed, sequenced editions. The caller supplies the currently trusted
//! key, decides when to accept an edition and remembers accepted sequences.
use super::{signed, Catalog, Error, Result, SignedCatalog};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"zerus-extension-catalog/v2\n";
pub const MAX_EDITION_TIME: u64 = 253_402_300_799;
pub const MAX_EDITION_SPAN: u64 = 30 * 86_400;

// Field order is part of the signed payload.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEdition {
    pub sequence: u32,
    pub issued_at: u64,
    pub expires_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_key: Option<String>,
}

/// Last accepted target for one publisher and namespace. The caller owns
/// this scope and the durable state, including the exact file's SHA-256.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CatalogCheckpoint {
    pub sequence: u32,
    pub sha256: [u8; 32],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Payload<'a> {
    public_key: &'a str,
    #[serde(flatten)]
    edition: &'a CatalogEdition,
    catalog: &'a RawValue,
}

// Missing fields are allowed when there is no rotation. Explicit nulls
// must not collapse into the same signed representation as absent keys.
fn present<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope<'a> {
    schema: u32,
    kind: String,
    #[serde(borrow)]
    catalog: &'a RawValue,
    sequence: u32,
    issued_at: u64,
    expires_at: u64,
    signature: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    next_key: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    next_signature: Option<String>,
}

impl CatalogEdition {
    fn valid_window(&self) -> bool {
        self.issued_at > 0
            && self.expires_at <= MAX_EDITION_TIME
            && self.expires_at > self.issued_at
            && self.expires_at - self.issued_at <= MAX_EDITION_SPAN
    }

    /// UTC Unix seconds, including the instant of issue and excluding expiry.
    pub fn is_current(&self, now: u64) -> bool {
        self.valid_window() && self.issued_at <= now && now < self.expires_at
    }

    fn payload(&self, catalog: &RawValue, public_key: &str) -> Result<Vec<u8>> {
        if self.sequence == 0
            || !self.valid_window()
            || self.next_key.as_deref() == Some(public_key)
        {
            return Err(Error::Invalid);
        }
        let mut bytes = DOMAIN.to_vec();
        serde_json::to_writer(
            &mut bytes,
            &Payload {
                public_key,
                edition: self,
                catalog,
            },
        )
        .map_err(|_| Error::Invalid)?;
        Ok(bytes)
    }

    /// Both publishers sign exactly these bytes during a rotation.
    pub fn signing_bytes(&self, catalog: &Catalog, public_key: &str) -> Result<Vec<u8>> {
        signed::publisher_key(public_key)?;
        if let Some(next) = &self.next_key {
            signed::publisher_key(next)?;
        }
        let bytes = catalog.canonical_json()?;
        self.payload(
            serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?,
            public_key,
        )
    }

    fn verify(
        &self,
        catalog: &RawValue,
        public_key: &str,
        signature: &str,
        next_signature: Option<&str>,
    ) -> Result<()> {
        let current = signed::publisher_key(public_key)?;
        let next = match (&self.next_key, next_signature) {
            (Some(key), Some(sig)) => Some((signed::publisher_key(key)?, sig)),
            (None, None) => None,
            _ => return Err(Error::Invalid),
        };
        let payload = self.payload(catalog, public_key)?;
        signed::verify(&current, &payload, signature)?;
        if let Some((key, sig)) = next {
            signed::verify(&key, &payload, sig)?;
        }
        Ok(())
    }

    /// Return a compact, verified schema 2 document, without a line ending.
    pub fn seal(
        &self,
        catalog: &Catalog,
        public_key: &str,
        signature: &str,
        next_signature: Option<&str>,
    ) -> Result<Vec<u8>> {
        let bytes = catalog.canonical_json()?;
        let catalog = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
        self.verify(catalog, public_key, signature, next_signature)?;
        signed::encode(&Envelope {
            schema: 2,
            kind: signed::KIND.into(),
            catalog,
            sequence: self.sequence,
            issued_at: self.issued_at,
            expires_at: self.expires_at,
            signature: signature.into(),
            next_key: self.next_key.clone(),
            next_signature: next_signature.map(str::to_owned),
        })
    }
}

/// Verify a signed document under an independently supplied publisher key.
/// Schema 1 has no edition. The caller checks freshness and local history.
pub fn verify_signed_catalog(
    text: &str,
    public_key: &str,
) -> Result<(Catalog, Option<CatalogEdition>)> {
    #[derive(Deserialize)]
    struct Header {
        schema: u32,
    }
    // Choose the strict decoder without converting the original into a map.
    match signed::envelope::<Header>(text)?.schema {
        1 => return Ok((SignedCatalog::parse(text, public_key)?.into_catalog(), None)),
        2 => {}
        _ => return Err(Error::Incompatible),
    }
    let data: Envelope<'_> = signed::envelope(text)?;
    if data.kind != signed::KIND {
        return Err(Error::Invalid);
    }
    let edition = CatalogEdition {
        sequence: data.sequence,
        issued_at: data.issued_at,
        expires_at: data.expires_at,
        next_key: data.next_key,
    };
    let catalog = Catalog::parse(data.catalog.get())?;
    let bytes = catalog.canonical_json()?;
    edition.verify(
        serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?,
        public_key,
        &data.signature,
        data.next_signature.as_deref(),
    )?;
    Ok((catalog, Some(edition)))
}

/// Verify publisher policy on the original UTF-8 bytes of a repository target.
/// The caller checks repository metadata separately and supplies the trusted
/// key, namespace and previous checkpoint for that publisher and namespace.
/// Use `None` only for first acceptance. Key changes require manual review.
pub fn verify_catalog_target(
    text: &str,
    namespace: &str,
    public_key: &str,
    now: u64,
    previous: Option<CatalogCheckpoint>,
) -> Result<(Catalog, CatalogEdition)> {
    let (catalog, edition) = verify_signed_catalog(text, public_key)?;
    let edition = edition.ok_or(Error::Invalid)?;
    if catalog.namespace != namespace || edition.next_key.is_some() || !edition.is_current(now) {
        return Err(Error::Invalid);
    }
    if let Some(last) = previous {
        if last.sequence == 0 || edition.sequence < last.sequence {
            return Err(Error::Invalid);
        }
        if edition.sequence == last.sequence {
            let sha256: [u8; 32] = Sha256::digest(text.as_bytes()).into();
            if sha256 != last.sha256 {
                return Err(Error::Invalid);
            }
        }
    }
    Ok((catalog, edition))
}

#[cfg(test)]
mod tests;
