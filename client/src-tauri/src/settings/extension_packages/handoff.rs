//! Receipt-only compatibility with transfers made by the retired package
//! planner. No live installation, assignment or native worker is needed to
//! read a page. An explicit check can settle only the saved original.
use super::{Error, Packages, Result, MAX_REVISION};
#[cfg(feature = "bundled-workflows")]
use crate::desktop_service::team_person_actions;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
#[cfg(feature = "bundled-workflows")]
use tauri::Manager;
use tauri::State;
use zerus_client_core::desktop::legacy_handoff as wire;
use zerus_extension_contract::board::{engine, uuid, Request, WORKSPACE};

mod ledger;
pub(super) use ledger::{export, witness_exists};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    id: String,
    digest: String,
    package_revision: u64,
    epoch: String,
    revision: u64,
    task: String,
    member_id: String,
    attempt: u32,
    stage: u32,
    round: u32,
    #[serde(default)]
    project: String,
    #[serde(default)]
    team: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Queued,
    Created,
    Refused,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    installation: String,
    source: Source,
    title: String,
    original: wire::TaskOriginal,
    status: Status,
}

impl Source {
    // Retain the original board envelope validator for on-disk records.
    // The parsed request is never dispatched.
    fn validate(&self) -> Result<()> {
        if !(1..=MAX_REVISION).contains(&self.package_revision)
            || !(1..=MAX_REVISION).contains(&self.revision)
            || !(1..=12).contains(&self.stage)
            || !(1..=8).contains(&self.round)
            || self.attempt == 0
            || !uuid(&self.member_id)
            || !engine::task_id(&self.task)
            || self.id.len() > zerus_extension_contract::MAX_ID_BYTES
            || self.digest.len() != 64
            || self.epoch.len() != 64
        {
            return Err(Error::Invalid);
        }
        Request::parse(
            &json!({"api":WORKSPACE,"action":"plan","id":self.id,
            "digest":self.digest,"packageRevision":self.package_revision,"epoch":self.epoch})
            .to_string(),
        )
        .map(|_| ())
        .map_err(|_| Error::Invalid)
    }

    fn draft(&self, title: &str, request_id: &str) -> wire::TaskDraft {
        wire::TaskDraft {
            request_id: request_id.to_owned(),
            team: self.team.clone(),
            action: wire::Action::NewTask {
                project: self.project.clone(),
                title: title.to_owned(),
                backlog: false,
                role: None,
                pipeline: None,
            },
        }
    }
}

impl Record {
    fn valid(&self) -> bool {
        uuid(&self.installation)
            && self.source.validate().is_ok()
            && self.original.valid()
            && valid_title(&self.source.task, &self.title)
            && self
                .source
                .draft(&self.title, &self.original.plan.request_id)
                .matches_plan(&self.original.plan)
    }
    // Never return the private original, installation key or intent to the renderer.
    fn public(&self) -> Value {
        json!({"requestId":self.original.plan.request_id,"source":self.source,"title":self.title,"status":self.status})
    }
}

fn valid_title(task: &str, title: &str) -> bool {
    title.len() <= 512
        && (engine::Command::Create {
            task: task.to_owned(),
            title: title.to_owned(),
            depends_on: vec![],
        })
        .validate()
        .is_ok()
}

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Operation {
    History { before: Option<u64> },
    Check { request_id: String },
}

fn code(error: Error) -> String {
    match error {
        Error::Stale | Error::Permissions | Error::Incompatible => "stale",
        Error::Busy => "busy",
        Error::Invalid => "invalid",
        Error::Conflict => "conflict",
        _ => "storage",
    }
    .into()
}

// The native reader already checks the exact request, person, project,
// Task UUID and team. A task may exist even when intake failed.
#[cfg(any(feature = "bundled-workflows", test))]
fn classified(reply: &serde_json::Map<String, Value>) -> Status {
    match reply
        .get("team")
        .and_then(|v| v.get("queued"))
        .and_then(Value::as_bool)
    {
        Some(true) => Status::Queued,
        Some(false) => Status::Created,
        None => Status::Unknown,
    }
}

fn history(dir: &Path, before: Option<u64>) -> Result<Value> {
    let (page, next) = ledger::list(dir, before)?;
    let mut reply = json!({"items":page.iter().map(Record::public).collect::<Vec<_>>()});
    if let Some(cursor) = next {
        reply["next"] = json!(cursor);
    }
    Ok(reply)
}

#[cfg(any(feature = "bundled-workflows", test))]
fn operate(
    packages: &Packages,
    request: Operation,
    read_original: impl FnOnce(&wire::TaskOriginal) -> Status,
) -> Result<Value> {
    let dir = packages.live_directory()?;
    match request {
        Operation::History { before } => history(dir, before),
        Operation::Check { request_id } => {
            let record = ledger::get(dir, &request_id)?;
            if record.status != Status::Unknown {
                return Ok(record.public());
            }
            // No lock spans the read. A concurrent check may settle this
            // exact original. A replaced or missing original is an error.
            ledger::reconcile(dir, &record, read_original(&record.original)).map(|r| r.public())
        }
    }
}

#[cfg(feature = "bundled-workflows")]
fn read_original(app: &tauri::AppHandle, original: &wire::TaskOriginal) -> Status {
    let service = app.state::<crate::commands::AppState>().desktop_service();
    match team_person_actions::check_task(service, original) {
        Ok(reply) => classified(&reply),
        Err(error) if error.closed_without_task => Status::Refused,
        Err(_) => Status::Unknown,
    }
}

// Only the saved history is available without the native Teams reader.
#[cfg(not(feature = "bundled-workflows"))]
fn archived(packages: &Packages, request: Operation) -> std::result::Result<Value, String> {
    match request {
        Operation::History { before } => {
            history(packages.live_directory().map_err(code)?, before).map_err(code)
        }
        Operation::Check { request_id } if !uuid(&request_id) => Err("invalid".into()),
        Operation::Check { .. } => Err("unavailable".into()),
    }
}

// No CLI dispatcher, extension job, provider or replay profile has this path.
#[tauri::command]
pub(crate) async fn extension_team_handoff(
    window: tauri::Webview,
    identity: State<'_, crate::identity::Identity>,
    packages: State<'_, Packages>,
    request: Operation,
) -> std::result::Result<Value, String> {
    if window.label() != crate::MAIN_WINDOW
        || !identity.is_switch()
        || crate::actions::blocked()
        || std::env::var_os("ZERUS_CLIENT_REPLAY").is_some_and(|s| !s.is_empty())
    {
        return Err("unavailable".into());
    }
    let permit = super::WORK.try_acquire().map_err(|_| "busy")?;
    let packages = packages.inner().clone();
    #[cfg(feature = "bundled-workflows")]
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(feature = "bundled-workflows")]
        {
            operate(&packages, request, |original| read_original(&app, original)).map_err(code)
        }
        #[cfg(not(feature = "bundled-workflows"))]
        archived(&packages, request)
    })
    .await
    .map_err(|_| "storage".to_owned())?
}

#[cfg(test)]
fn test_record() -> Record {
    let id = || uuid::Uuid::new_v4().to_string();
    let source = Source {
        id: "ember.studio".into(),
        digest: "d".repeat(64),
        epoch: "a".repeat(64),
        package_revision: 2,
        revision: 5,
        task: "release".into(),
        member_id: id(),
        stage: 1,
        attempt: 1,
        round: 1,
        project: "workshop".into(),
        team: id(),
    };
    let title = "Check the release";
    let plan = source.draft(title, &id()).plan(3).unwrap();
    let intent = wire::Intent {
        scope: zerus_client_core::desktop::creation_clone::Scope {
            configuration: "b".repeat(64),
            service_epoch: id(),
        },
        machine: id(),
        store: wire::StoreBinding::Existing {
            fingerprint: "a".repeat(64),
        },
        facts: "c".repeat(64),
        request: "e".repeat(64),
        plan: plan.reference().unwrap(),
    };
    Record {
        installation: id(),
        source,
        title: title.into(),
        original: wire::TaskOriginal { plan, intent },
        status: Status::Unknown,
    }
}

#[cfg(test)]
mod tests;
