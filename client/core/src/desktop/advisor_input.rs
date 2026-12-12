//! Provenance for one frozen native Composer send. This does not send input.
use super::{creation_clone::Scope, digest};
use serde::{Deserialize, Serialize};
use zerus_desktop_migration::canonical_uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub scope: Scope,
    pub request_id: String,
    pub session: String,
    pub run_id: String,
    pub conversation_id: String,
    pub input_sha256: String,
}

impl Intent {
    pub fn valid(&self) -> bool {
        self.scope.valid()
            && canonical_uuid(&self.request_id)
            && self.request_id != uuid::Uuid::nil().to_string()
            && self.session.starts_with("codex/")
            && self.session.len() <= 512
            && !self.session.chars().any(char::is_control)
            && canonical_uuid(&self.run_id)
            && canonical_uuid(&self.conversation_id)
            && digest(&self.input_sha256)
    }
}
