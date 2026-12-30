//! Admission for an exact desktop setting requested in the calling session.
//! The CLI owns the live turn check. The service accepts only that original
//! CLI process and compares its reviewed action to the actor's current state.
use super::{
    background, notification_controls, ownership, question_route, ui_authority::person, Location,
    Store,
};
use crate::{config::Config, state::repositories::directory::Directory};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{BufReader, Read},
    time::{Duration, Instant},
};
use zerus_client_core::desktop::{
    cache_maintenance, notification_control, ownership as wire,
    ui_requests::{self, Request},
};

mod remote;
#[cfg(test)]
mod tests;

const USAGE: &str = "Expected desktop owner-action review --json or apply --review SHA256 --json \
    with one desktop setting on stdin";
const UNKNOWN: &str = "Owner action unconfirmed. Inspect the original request and current status. \
    Do not retry automatically.";
const TTL: i64 = 8000;

fn operation(request: &Request) -> &'static str {
    match request {
        Request::DesktopOwnership {
            action: wire::Action::Rearm,
            ..
        } => "service_rearm",
        Request::CacheMaintenance { command, .. } => match command.as_ref() {
            cache_maintenance::Command::Prepare { .. } => "cache_prepare",
            cache_maintenance::Command::Execute { .. } => "cache_execute",
        },
        _ => request.operation(),
    }
}

pub(super) fn parse(input: &Value) -> Result<Request> {
    ensure!(
        serde_json::to_vec(input)?.len() <= 24 * 1024,
        "Desktop action exceeds 24 KiB"
    );
    let request: Request =
        serde_json::from_value(input.clone()).context("Invalid desktop setting")?;
    ensure!(
        matches!(
            &request,
            Request::AutomaticApprovals { .. }
                | Request::QuestionRoutes { .. }
                | Request::QuestionRouteChild { .. }
                | Request::NotificationControl {
                    control: notification_control::Command::Configure { .. },
                    ..
                }
                | Request::MaintenanceConfigure { .. }
                | Request::CacheMaintenance { .. }
                | Request::DesktopOwnership {
                    action: wire::Action::Rearm,
                    ..
                }
        ),
        "This operation is not a delegated desktop setting"
    );
    let checked = ui_requests::Envelope {
        abi: ui_requests::ABI.into(),
        attempt: request.id().into(),
        request,
    };
    ensure!(checked.valid(), "Invalid desktop setting or request ID");
    Ok(checked.request)
}

fn digest(value: &Value) -> Result<String> {
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&sorted)?)))
}

fn current(machine: &str, input: &Value, status: &Value, image: &Value) -> Result<Value> {
    let request = parse(input)?;
    ensure!(
        status["running"] == true
            && status["lifecycle"]["ipc_ready"] == true
            && status["epoch"]
                .as_str()
                .is_some_and(zerus_desktop_migration::canonical_uuid)
            && status["lifecycle"]["epoch"] == status["epoch"],
        "Desktop service is unavailable"
    );
    let config_id = status["configuration"]
        .as_str()
        .context("Missing configuration")?;
    let owner: wire::Status = serde_json::from_value(status["desktop_ownership"].clone())?;
    ensure!(owner.matches(config_id), "Desktop ownership is unavailable");
    let setting = match &request {
        Request::AutomaticApprovals { .. } => {
            ensure!(
                status["automatic_approvals"].is_boolean()
                    && status["automatic_approval_categories"].is_array(),
                "Approval policy unavailable"
            );
            json!({"enabled":status["automatic_approvals"],"categories":status["automatic_approval_categories"]})
        }
        Request::QuestionRoutes { .. } | Request::QuestionRouteChild { .. } => {
            ensure!(
                status["question_routes"].is_boolean(),
                "Question routing unavailable"
            );
            status["question_routes"].clone()
        }
        Request::NotificationControl { scope, .. } => {
            ensure!(
                scope.configuration == config_id && status["epoch"] == scope.service_epoch,
                "Notification scope changed"
            );
            status["notification_controls"]["preferences"].clone()
        }
        Request::MaintenanceConfigure { .. } => status["maintenance"]["revision"].clone(),
        Request::CacheMaintenance { command, .. } => {
            let (cache_maintenance::Command::Prepare { configuration, .. }
            | cache_maintenance::Command::Execute { configuration, .. }) = command.as_ref();
            ensure!(configuration == config_id, "Cache configuration changed");
            status["cache_maintenance"].clone()
        }
        Request::DesktopOwnership {
            journal, revision, ..
        } => {
            ensure!(
                *revision == owner.revision && journal == &owner.journal
                && status["lifecycle"]["requested_mode"] == "background" && owner.rearm_required
                && !matches!(owner.state, wire::State::Preparing | wire::State::Draining | wire::State::Unavailable),
                "Rearm needs the current paused background service and its exact ownership revision");
            json!({"rearm_required":true})
        }
        _ => bail!(USAGE),
    };
    ensure!(!setting.is_null(), "Desktop setting unavailable");
    let scope = json!({"machine":machine,"configuration":config_id,"epoch":status["epoch"],"owner":owner,
        "mode":status["lifecycle"]["effective_mode"],"image":image,"current":setting,"request_sha256":digest(input)?});
    Ok(
        json!({"schema":1,"machine":machine,"configuration":config_id,"epoch":status["epoch"],
        "operation":operation(&request),"request_id":request.id(),"review":digest(&scope)?,"scope":scope}),
    )
}

fn review(config: &Config, input: &Value) -> Result<Value> {
    let request = parse(input)?;
    let location = Location::new(config)?;
    let status =
        super::exchange(&location, "status", None)?.context("Desktop service is not running")?;
    person::check_installation(&status)?;
    let image = person::image(
        &super::ui_authority::Scope::new(config, &location),
        &request,
    )?;
    let machine =
        crate::state::session_graph::caller_machine(config).map_err(anyhow::Error::msg)?;
    current(&machine, input, &status, &image.scope()?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submission {
    pub request: Value,
    pub machine: String,
    pub review: String,
    pub actor: Value,
    pub expires_ms: i64,
    pub remote: bool,
    pub pid: u32,
    pub birth: String,
}

fn audit(config: &Config) -> Result<Directory> {
    let root = Directory::open(&config.dir).map_err(anyhow::Error::msg)?;
    let dir = root
        .child("desktop-owner-receipts-v1")
        .or_else(|_| {
            root.create(
                "desktop-owner-receipts-v1",
                &format!(".receipt-{}", uuid::Uuid::new_v4()),
            )
        })
        .map_err(anyhow::Error::msg)?;
    ensure!(
        dir.private().map_err(anyhow::Error::msg)?,
        "Unsafe desktop receipt directory"
    );
    Ok(dir)
}

impl Submission {
    pub(super) fn check(&self) -> Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        ensure!(
            self.expires_ms > now && self.expires_ms <= now + TTL,
            "Desktop action expired"
        );
        Ok(())
    }
    fn admission(&self, request: &Request) -> Result<(String, Vec<u8>)> {
        let key = digest(&json!([
            self.actor["machine"],
            self.actor["request_id"],
            self.machine,
            operation(request),
            self.request["session_id"]
        ]))?;
        // Never log settings payloads. Bind the private reservation to the
        // original relay incarnation and the exact message and review.
        let record = json!({"actor":self.actor,"request_id":request.id(),"operation":operation(request),
            "machine":self.machine,"remote":self.remote,"review":self.review,"expires_ms":self.expires_ms,
            "pid":self.pid,"birth":self.birth});
        Ok((format!("action-{key}.json"), serde_json::to_vec(&record)?))
    }
    fn reserve(&self, dir: &Directory, request: &Request) -> Result<()> {
        let (name, bytes) = self.admission(request)?;
        let file = dir.write_new_file(&name, &bytes).map_err(|_| {
            anyhow::anyhow!(
            "Desktop action already reserved or storage unavailable. Check the original result.")
        })?;
        file.sync_all()?;
        dir.verify().map_err(anyhow::Error::msg)
    }
    pub(super) fn verify_admission(&self, config: &Config, request: &Request) -> Result<()> {
        let dir = audit(config)?;
        let (name, bytes) = self.admission(request)?;
        let mut stored = Vec::new();
        dir.read_private(&name)
            .map_err(anyhow::Error::msg)?
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut stored)?;
        ensure!(bytes == stored, "Desktop owner admission changed");
        dir.verify().map_err(anyhow::Error::msg)?;
        // Read a bounded catalog outside the service actor thread.
        let machine =
            crate::state::session_graph::caller_machine(config).map_err(anyhow::Error::msg)?;
        ensure!(self.machine == machine, "Desktop target changed");
        Ok(())
    }
}

fn submit_remote(
    config: &Config,
    request: &Value,
    review: &Value,
    actor: &Value,
    expires: i64,
) -> Result<Value> {
    submit(config, request, review, actor, expires, None)
}

fn submit(
    config: &Config,
    input: &Value,
    preview: &Value,
    actor: &Value,
    expires: i64,
    proof: Option<&crate::caller::PersonRequest>,
) -> Result<Value> {
    let request = parse(input)?;
    let location = Location::new(config)?;
    let pid = std::process::id();
    let submission = Submission {
        request: input.clone(),
        actor: actor.clone(),
        machine: preview["machine"].as_str().context(USAGE)?.into(),
        review: preview["review"].as_str().context(USAGE)?.into(),
        remote: proof.is_none(),
        pid,
        birth: crate::platform::process_identity(pid)
            .context("Original CLI identity unavailable")?
            .birth,
        expires_ms: expires.min(chrono::Utc::now().timestamp_millis() + TTL),
    };
    let dir = audit(config)?;
    let packet = serde_json::to_value(&submission)?;
    let until = Instant::now() + Duration::from_secs(2);
    // Admission ends at the original IPC write. Do not hold the state lock
    // while waiting for the actor, its database or any worker.
    let stream = {
        let _hold = proof
            .map(|_| crate::state::person_authority_until(until).map_err(anyhow::Error::msg))
            .transpose()?;
        if let Some(proof) = proof {
            proof.recheck().map_err(anyhow::Error::msg)?;
        }
        submission.check()?;
        submission.reserve(&dir, &request)?;
        submission.check()?;
        if let Some(proof) = proof {
            proof.recheck().map_err(anyhow::Error::msg)?;
        }
        super::connection_until(&location, "owner_action", Some(packet), until)
            .context(UNKNOWN)?
            .context(UNKNOWN)?
    };
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let line = super::protocol::line(&mut BufReader::new(stream), super::protocol::FRAME_BYTES)
        .context(UNKNOWN)?
        .context(UNKNOWN)?;
    let mut reply: Value = serde_json::from_slice(&line).context(UNKNOWN)?;
    let result = &reply["value"];
    ensure!(
        reply["abi"] == super::ABI
            && reply["t"] == "response"
            && result["machine"] == submission.machine
            && result["review"] == submission.review
            && result["request_id"] == request.id()
            && result["result"]["request_id"] == request.id(),
        UNKNOWN
    );
    Ok(reply["value"].take())
}

pub(super) fn dispatch(config: &Config, target: &str, args: &[String]) -> Result<Value> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    // Pin before even a blocked stdin can span a change of person turn.
    let proof = if !crate::state::guarded() && words.first() == Some(&"apply") {
        Some(crate::caller::person_request().map_err(anyhow::Error::msg)?)
    } else {
        None
    };
    let request = if words.first() == Some(&"controller") {
        None
    } else {
        let mut bytes = Vec::new();
        std::io::stdin()
            .lock()
            .take(48 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 48 * 1024, "Oversized owner action");
        Some(serde_json::from_slice(&bytes).context(USAGE)?)
    };
    if crate::state::guarded() || !target.is_empty() || words.first() == Some(&"controller") {
        return remote::dispatch(config, target, &words, request, proof.as_ref());
    }
    let input = request.context(USAGE)?;
    match words.as_slice() {
        ["review", "--json"] => review(config, &input),
        ["apply", "--review", expected, "--json"] => {
            let proof = proof.context(USAGE)?;
            proof.recheck().map_err(anyhow::Error::msg)?;
            let preview = review(config, &input)?;
            ensure!(preview["review"] == *expected, "Desktop review changed");
            submit(
                config,
                &input,
                &preview,
                &proof.identity(),
                i64::MAX,
                Some(&proof),
            )
        }
        _ => bail!(USAGE),
    }
}

pub(super) struct Runtime<'a> {
    pub config: &'a Config,
    pub location: &'a Location,
    pub status: &'a Value,
    pub store: &'a mut Store,
    pub background: &'a mut Option<background::Runtime>,
    pub notifications: &'a mut notification_controls::Runtime,
}
impl Runtime<'_> {
    pub fn apply(self, ticket: person::Ticket) -> Result<Value> {
        let preview = current(
            &ticket.submission.machine,
            &ticket.submission.request,
            self.status,
            &ticket.image.scope()?,
        )?;
        ensure!(
            preview["machine"] == ticket.submission.machine
                && preview["review"] == ticket.submission.review,
            "Desktop review changed at admission"
        );
        let permit = ticket.consume()?;
        let result = match permit.operation() {
            "desktop_ownership" => {
                let handoff = self
                    .background
                    .as_ref()
                    .and_then(background::Runtime::handoff);
                let receipt = ownership::frontend(
                    self.location,
                    self.store,
                    preview["epoch"].as_str().context(USAGE)?,
                    permit,
                    handoff.as_deref(),
                    |store| {
                        self.background.as_mut().map_or(Ok(()), |runtime| {
                            runtime.drain(store, Duration::from_millis(750))
                        })
                    },
                )?;
                serde_json::to_value(receipt)?
            }
            "question_routes" => question_route::frontend(&mut self.store.db, permit),
            "question_route_child" => {
                question_route::latch_frontend(&mut self.store.db, &self.config.state, permit)
            }
            "notification_preferences" => self.notifications.frontend(self.store, permit),
            "automatic_approvals" | "maintenance_configure" | "cache_maintenance" => {
                match self.background.as_mut() {
                    Some(runtime) => runtime.frontend_request(self.store, permit),
                    None => super::delivery::passive_frontend_request(self.store, permit),
                }
            }
            _ => bail!(USAGE),
        };
        ensure!(result["request_id"] == preview["request_id"], UNKNOWN);
        Ok(
            json!({"machine":preview["machine"],"request_id":preview["request_id"],"review":preview["review"],"result":result}),
        )
    }
}
