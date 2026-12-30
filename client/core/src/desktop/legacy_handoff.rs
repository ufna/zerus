//! Persisted task handoffs and observed board states. The retired archive
//! reader verifies the original bytes even without the live Teams service.
use super::creation_clone::Scope;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PLAN_BYTES: usize = 262_144;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub request_id: String,
    pub team: String,
    pub expected_revision: u64,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    #[cfg(feature = "bundled-workflows")]
    Team {
        change: Box<crate::teams::action::TeamAction>,
    },
    NewTask {
        project: String,
        title: String,
        backlog: bool,
        /// The role and pipeline the person chose for the new team task; absent
        /// means the template's default, and an unrouted task keeps the exact
        /// older shape (zerus-63rru.199 B4).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pipeline: Option<String>,
    },
    Intake {
        project: String,
        task: String,
        revision: String,
        role: Option<String>,
        pipeline: Option<String>,
    },
}

pub(super) fn text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

impl Plan {
    pub fn reference(&self) -> Option<Reference> {
        let bytes = serde_json::to_vec(self).ok()?;
        (self.valid() && bytes.len() <= PLAN_BYTES).then(|| Reference {
            request_id: self.request_id.clone(),
            team: self.team.clone(),
            expected_revision: self.expected_revision,
            sha256: digest(self).expect("bounded serialized plan"),
            bytes: bytes.len() as u64,
        })
    }
    pub fn valid(&self) -> bool {
        let uuid = zerus_desktop_migration::canonical_uuid;
        if !uuid(&self.request_id)
            || !uuid(&self.team)
            || self.expected_revision > i64::MAX as u64
            || !serde_json::to_vec(self).is_ok_and(|bytes| bytes.len() <= PLAN_BYTES)
        {
            return false;
        }
        match &self.action {
            #[cfg(feature = "bundled-workflows")]
            Action::Team { change } => self.valid_change(change),
            Action::NewTask {
                project,
                title,
                role,
                pipeline,
                ..
            } => {
                text(project, 128)
                    && text(title, 512)
                    && !title.trim().is_empty()
                    && [role, pipeline]
                        .into_iter()
                        .flatten()
                        .all(|word| text(word, 200) && !word.trim().is_empty())
            }
            Action::Intake {
                project,
                task,
                revision,
                role,
                pipeline,
            } => {
                text(project, 256)
                    && uuid(task)
                    && text(revision, 4096)
                    && role.as_deref().is_none_or(|value| text(value, 256))
                    && pipeline.as_deref().is_none_or(|value| text(value, 256))
            }
        }
    }
}

/// A new task-intake review asks the service for the canonical team revision
/// before confirmation. Recovery never calls this preparation again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskDraft {
    pub request_id: String,
    pub team: String,
    pub action: Action,
}
impl TaskDraft {
    pub fn valid(&self) -> bool {
        let mut action = self.action.clone();
        if let Action::Intake { revision, .. } = &mut action {
            // Only the data-only read draft may leave this unset. The
            // returned Plan always binds the canonical task clock before
            // the native dialog, and Plan::valid still refuses an empty one.
            if revision.is_empty() {
                *revision = "unread draft".into();
            }
        }
        matches!(action, Action::NewTask { .. } | Action::Intake { .. })
            && Plan {
                request_id: self.request_id.clone(),
                team: self.team.clone(),
                expected_revision: 0,
                action,
            }
            .valid()
    }
    pub fn matches_plan(&self, plan: &Plan) -> bool {
        if !self.valid() || !plan.valid() {
            return false;
        }
        let mut expected = self.clone();
        if let (
            Action::Intake { revision, .. },
            Action::Intake {
                revision: actual, ..
            },
        ) = (&mut expected.action, &plan.action)
        {
            if revision.is_empty() {
                *revision = actual.clone();
            }
        }
        expected.plan(plan.expected_revision).as_ref() == Some(plan)
    }
    pub fn plan(&self, expected_revision: u64) -> Option<Plan> {
        let plan = Plan {
            request_id: self.request_id.clone(),
            team: self.team.clone(),
            expected_revision,
            action: self.action.clone(),
        };
        (self.valid() && plan.valid()).then_some(plan)
    }
}

/// Persisted data for one task original. It grants no execution authority:
/// reopening a form can only read the exact recorded original result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskOriginal {
    pub plan: Plan,
    pub intent: Intent,
}
impl TaskOriginal {
    pub fn valid(&self) -> bool {
        matches!(
            self.plan.action,
            Action::NewTask { .. } | Action::Intake { .. }
        ) && self.intent.valid()
            && self.plan.reference().as_ref() == Some(&self.intent.plan)
            && matches!(self.intent.store, StoreBinding::Existing { .. })
    }
}

/// Only this bounded reference crosses the original-child control line.
/// The full typed plan is staged as bounded pieces and compared byte-for-byte
/// by its digest before review. Staging data never creates an admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub request_id: String,
    pub team: String,
    pub expected_revision: u64,
    pub sha256: String,
    pub bytes: u64,
}
impl Reference {
    pub fn valid(&self) -> bool {
        zerus_desktop_migration::canonical_uuid(&self.request_id)
            && zerus_desktop_migration::canonical_uuid(&self.team)
            && self.expected_revision <= i64::MAX as u64
            && super::digest(&self.sha256)
            && (1..=PLAN_BYTES as u64).contains(&self.bytes)
    }
}

/// Absence binds the existing canonical state object, before first Create.
/// An original receipt separately records the database object actually born.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum StoreBinding {
    Existing { fingerprint: String },
    Absent { root: String },
}
impl StoreBinding {
    fn valid(&self) -> bool {
        match self {
            Self::Existing { fingerprint } => super::digest(fingerprint),
            Self::Absent { root } => super::digest(root),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub scope: Scope,
    pub machine: String,
    pub store: StoreBinding,
    pub facts: String,
    /// Digest of the canonical store request, including a resolved template.
    pub request: String,
    pub plan: Reference,
}
impl Intent {
    pub fn valid(&self) -> bool {
        self.scope.valid()
            && zerus_desktop_migration::canonical_uuid(&self.machine)
            && self.store.valid()
            && super::digest(&self.facts)
            && super::digest(&self.request)
            && self.plan.valid()
    }
}

pub fn digest(value: &impl Serialize) -> Option<String> {
    let bytes = serde_json::to_vec(value).ok()?;
    (bytes.len() <= 1 << 20).then(|| format!("{:x}", Sha256::digest(bytes)))
}

/// Read-only observation of the original project task. Neither a plan nor
/// an approval. A handout identifies a holder independently of the roster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkState {
    Waiting,
    Pending,
    InProgress,
    Reported,
    Accepted,
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn archived_original_requires_the_exact_persisted_plan() {
        let bytes = concat!(
            r#"{"request_id":"11111111-1111-4111-8111-111111111111","#,
            r#""team":"22222222-2222-4222-8222-222222222222","expected_revision":7,"#,
            r#""action":{"kind":"new_task","project":"sample","title":"Review","backlog":true}}"#
        );
        let plan: Plan = serde_json::from_str(bytes).unwrap();
        let mut original: TaskOriginal = serde_json::from_value(json!({
            "plan": plan,
            "intent": {
                "scope": {"configuration":"a".repeat(64), "service_epoch":plan.request_id},
                "machine": "33333333-3333-4333-8333-333333333333",
                "store": {"state":"existing","fingerprint":"b".repeat(64)},
                "facts":"c".repeat(64),"request":"d".repeat(64),
                "plan": {"request_id":plan.request_id,"team":plan.team,"expected_revision":7,
                         "sha256":zerus_desktop_migration::sha256(bytes.as_bytes()),"bytes":bytes.len()}
            }
        })).unwrap();
        assert!(original.valid());
        original.plan.expected_revision += 1;
        assert!(!original.valid());
    }
}
