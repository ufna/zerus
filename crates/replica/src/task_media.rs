//! Task-local immutable objects travel with the Loro snapshot and deltas.
//! A description or discussion entry holds only an ordered manifest. Keep
//! the canonical native and mobile attachment ABI at the document boundary.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const FORMAT: &str = "attachment_format";
const BLOBS: &str = "attachment_blobs";
const FLAG: i64 = 1 << 16;
const INVALID: &str = "the task attachment manifest or blob is invalid";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    name: String,
    mime: String,
    reference: String,
    sha256: String,
    bytes: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    files: Vec<Reference>,
}

pub(super) struct Plan {
    raw: String,
    missing: BTreeMap<String, Vec<u8>>,
}

impl TaskDoc {
    // Separate the storage capability from the task lifecycle. An old peer
    // sees an unknown high schema, so it cannot overwrite references. A new
    // reader recognizes only this exact extension on a known base schema.
    fn media_v1(&self) -> bool {
        integer(&self.meta(), FORMAT) == Some(1)
    }

    pub(super) fn known_media_format(&self) -> bool {
        self.meta().get(FORMAT).is_none() || self.media_v1()
    }

    pub(super) fn media_schema(&self) -> i64 {
        let raw = integer(&self.meta(), "schema").unwrap_or(0);
        if raw & FLAG != 0
            && self.media_v1()
            && (BASE_TASK_SCHEMA..=TEAM_REVIEW_SCHEMA).contains(&(raw ^ FLAG))
        {
            raw ^ FLAG
        } else {
            raw
        }
    }

    pub(super) fn encode_schema(&self, base: i64) -> i64 {
        if self.media_v1() && (BASE_TASK_SCHEMA..=TEAM_REVIEW_SCHEMA).contains(&base) {
            base | FLAG
        } else {
            base
        }
    }

    pub(super) fn media_guard_missing(&self) -> bool {
        self.media_v1()
            && integer(&self.meta(), "schema")
                .is_some_and(|s| (1..=TEAM_REVIEW_SCHEMA).contains(&s))
    }

    pub(super) fn guard_media_format(&self) -> Result<()> {
        if self.media_guard_missing() {
            self.meta().insert(
                "schema",
                self.encode_schema(self.stored_schema().max(BASE_TASK_SCHEMA)),
            )?;
        }
        Ok(())
    }

    pub(super) fn decode_media(
        &self,
        map: &LoroMap,
        budget: &mut usize,
    ) -> Result<Vec<TaskAttachment>> {
        let raw = match map.get("attachments") {
            None => return Ok(Vec::new()),
            Some(v) => match v.into_value().ok() {
                Some(LoroValue::String(s)) => s,
                _ => return Err(Error::new(INVALID)),
            },
        };
        let files = if raw.trim_start().starts_with('[') {
            // Frozen legacy descriptions and comments remain readable.
            let files: Vec<TaskAttachment> = serde_json::from_str(&raw)?;
            for f in &files {
                *budget = budget
                    .checked_sub(f.bytes()?.len())
                    .ok_or_else(|| Error::new(INVALID))?;
            }
            files
        } else {
            if !self.media_v1() || raw.len() > 64 * 1024 {
                return Err(Error::new(INVALID));
            }
            let manifest: Manifest = serde_json::from_str(&raw)?;
            if manifest.version != 1 || manifest.files.len() > crate::MAX_ATTACHMENTS {
                return Err(Error::new(INVALID));
            }
            let blobs = self.doc.get_map(BLOBS);
            let mut files = Vec::with_capacity(manifest.files.len());
            for r in manifest.files {
                if r.bytes == 0 || r.bytes > crate::MAX_ATTACHMENT || r.sha256.len() != 64 {
                    return Err(Error::new(INVALID));
                }
                *budget = budget
                    .checked_sub(r.bytes)
                    .ok_or_else(|| Error::new(INVALID))?;
                let Some(LoroValue::Binary(bytes)) =
                    blobs.get(&r.sha256).and_then(|v| v.into_value().ok())
                else {
                    return Err(Error::new(INVALID));
                };
                if bytes.len() != r.bytes
                    || format!("{:x}", Sha256::digest(bytes.as_slice())) != r.sha256
                {
                    return Err(Error::new(INVALID));
                }
                files.push(TaskAttachment {
                    name: r.name,
                    mime: r.mime,
                    reference: r.reference,
                    data_base64: STANDARD.encode(bytes.as_slice()),
                });
            }
            files
        };
        check_attachments(&files)?;
        Ok(files)
    }

    /// Check the entire operation before touching either the log or schema.
    pub(super) fn prepare_media(&self, files: &[TaskAttachment], removal: bool) -> Result<Plan> {
        let blobs = self.doc.get_map(BLOBS);
        let mut missing = BTreeMap::new();
        let mut refs = Vec::with_capacity(files.len());
        for f in files {
            let bytes = f.bytes()?;
            let digest = format!("{:x}", Sha256::digest(&bytes));
            refs.push(Reference {
                name: f.name.clone(),
                mime: f.mime.clone(),
                reference: f.reference.clone(),
                sha256: digest.clone(),
                bytes: bytes.len(),
            });
            match blobs.get(&digest) {
                Some(v) => match v.into_value().ok() {
                    Some(LoroValue::Binary(stored)) if *stored == bytes => {}
                    _ => return Err(Error::new(INVALID)),
                },
                None => {
                    missing.entry(digest).or_insert(bytes);
                }
            }
        }
        let raw = serde_json::to_string(&Manifest {
            version: 1,
            files: refs,
        })?;
        let added = missing.values().map(Vec::len).sum::<usize>();
        // Loro's full snapshot can carry a new map value in both its
        // operation log and current state. Reusing an existing digest costs
        // only the new manifest. Reserve both copies before mutating.
        if raw.len() > 64 * 1024
            || ((!removal || added != 0)
                && self
                    .snapshot()?
                    .len()
                    .saturating_add(2 * (added + raw.len()) + 64 * 1024)
                    > crate::MAX_TASK_DOCUMENT)
        {
            return Err(Error::new(
                "this task's attachment history is full; remove attachments or start a new task",
            ));
        }
        Ok(Plan { raw, missing })
    }

    pub(super) fn write_media(&self, map: &LoroMap, plan: Plan) -> Result<()> {
        if !self.media_v1() {
            self.meta().insert(FORMAT, 1_i64)?;
        }
        let blobs = self.doc.get_map(BLOBS);
        for (digest, bytes) in plan.missing {
            blobs.insert(&digest, LoroValue::Binary(bytes.into()))?;
        }
        map.insert("attachments", plan.raw)?;
        self.guard_media_format()
    }
}
