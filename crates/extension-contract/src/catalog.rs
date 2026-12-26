//! A bounded exchange of local manifests and exact version withdrawals.
//! A namespace groups packages. It does not authenticate their publisher.
use super::{label, version_parts, Error, Preview, Result, MAX_ID_BYTES};
use serde::{
    de::{SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::value::RawValue;
use std::{collections::BTreeSet, fmt};

pub const MAX_CATALOG_BYTES: usize = 256 << 10;
pub const MAX_CATALOG_PACKAGES: usize = 16;
pub const MAX_WITHDRAWALS: usize = 32;
const KIND: &str = "zerus-extension-catalog";

#[derive(Clone, Debug, Serialize)]
pub struct Catalog {
    schema: u32,
    kind: &'static str,
    pub namespace: String,
    pub packages: Vec<Preview>,
    pub withdrawn: Vec<Withdrawal>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Withdrawal {
    pub id: String,
    pub version: String,
    pub digest: String,
}

impl From<Preview> for Withdrawal {
    fn from(package: Preview) -> Self {
        Self {
            id: package.manifest.id,
            version: package.manifest.version,
            digest: package.digest,
        }
    }
}

// Keep at most one excess entry to identify a limit error. Borrow the raw
// objects so neither a large array nor a large manifest is materialized
// before its own bound is checked.
fn entries<'de, D: Deserializer<'de>, const MAX: usize>(
    input: D,
) -> std::result::Result<Vec<&'de RawValue>, D::Error> {
    struct Entries(usize);
    impl<'de> Visitor<'de> for Entries {
        type Value = Vec<&'de RawValue>;

        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("a list of catalog entries")
        }

        fn visit_seq<A: SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(value) = seq.next_element::<&RawValue>()? {
                if rows.len() <= self.0 {
                    rows.push(value);
                }
            }
            Ok(rows)
        }
    }
    input.deserialize_seq(Entries(MAX))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    schema: u32,
    kind: String,
    namespace: String,
    #[serde(borrow, deserialize_with = "entries::<_, MAX_CATALOG_PACKAGES>")]
    packages: Vec<&'a RawValue>,
    #[serde(borrow, deserialize_with = "entries::<_, MAX_WITHDRAWALS>")]
    withdrawn: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing<'a> {
    #[serde(borrow)]
    manifest: &'a RawValue,
    digest: String,
}

// Serde structs also accept positional arrays. The exchange admits only
// objects, parsed directly to catch duplicate and unknown keys.
fn object<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T> {
    if !text.trim_start().starts_with('{') {
        return Err(Error::Invalid);
    }
    serde_json::from_str(text).map_err(|_| Error::Invalid)
}

fn header(namespace: &str, packages: usize, withdrawn: usize) -> Result<()> {
    if packages > MAX_CATALOG_PACKAGES || withdrawn > MAX_WITHDRAWALS {
        return Err(Error::Limit);
    }
    if (packages == 0 && withdrawn == 0)
        || !label(namespace)
        || matches!(namespace, "studio" | "zerus")
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Catalog {
    /// Verify the entire catalog independently of the local minor versions.
    /// Call Preview::verify before using any listing on this host.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_CATALOG_BYTES {
            return Err(Error::Limit);
        }
        let data: Envelope<'_> = object(text)?;
        if data.schema != 1 {
            return Err(Error::Incompatible);
        }
        if data.kind != KIND {
            return Err(Error::Invalid);
        }
        header(&data.namespace, data.packages.len(), data.withdrawn.len())?;
        let mut packages = Vec::with_capacity(data.packages.len());
        for raw in data.packages {
            let entry: Listing<'_> = object(raw.get())?;
            let preview = Preview::for_catalog(entry.manifest.get())?;
            if preview.digest != entry.digest {
                return Err(Error::Invalid);
            }
            packages.push(preview);
        }
        let withdrawn = data
            .withdrawn
            .iter()
            .map(|raw| object(raw.get()))
            .collect::<Result<_>>()?;
        Self::checked(data.namespace, packages, withdrawn)
    }

    pub fn build(
        namespace: String,
        packages: Vec<Preview>,
        withdrawn: Vec<Preview>,
    ) -> Result<Self> {
        header(&namespace, packages.len(), withdrawn.len())?;
        for preview in packages.iter().chain(&withdrawn) {
            if preview.digest != preview.manifest.declared_digest()? {
                return Err(Error::Invalid);
            }
        }
        Self::checked(
            namespace,
            packages,
            withdrawn.into_iter().map(Withdrawal::from).collect(),
        )
    }

    fn checked(
        namespace: String,
        packages: Vec<Preview>,
        withdrawn: Vec<Withdrawal>,
    ) -> Result<Self> {
        let catalog = Self {
            schema: 1,
            kind: KIND,
            namespace,
            packages,
            withdrawn,
        };
        catalog.identities()?;
        Ok(catalog)
    }

    fn identities(&self) -> Result<()> {
        let mut active = BTreeSet::new();
        let mut versions = BTreeSet::new();
        let mut digests = BTreeSet::new();
        for package in &self.packages {
            if !active.insert(package.manifest.id()) {
                return Err(Error::Invalid);
            }
        }
        let listed = self
            .packages
            .iter()
            .map(|p| (&p.manifest.id, &p.manifest.version, &p.digest));
        let withdrawn = self
            .withdrawn
            .iter()
            .map(|p| (&p.id, &p.version, &p.digest));
        for (id, version, digest) in listed.chain(withdrawn) {
            let (prefix, rest) = id.split_once('.').ok_or(Error::Invalid)?;
            if prefix != self.namespace
                || id.len() > MAX_ID_BYTES
                || !rest.split('.').all(label)
                || digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || !versions.insert((id, version))
                || !digests.insert(digest)
            {
                return Err(Error::Invalid);
            }
            version_parts(version)?;
        }
        Ok(())
    }

    pub fn canonical_json(&self) -> Result<Vec<u8>> {
        header(&self.namespace, self.packages.len(), self.withdrawn.len())?;
        self.identities()?;
        for preview in &self.packages {
            if preview.digest != preview.manifest.declared_digest()? {
                return Err(Error::Invalid);
            }
        }
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Invalid)?;
        if bytes.len() > MAX_CATALOG_BYTES {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
