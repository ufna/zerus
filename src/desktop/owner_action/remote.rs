//! One signed settings change on a configured Unix peer. Neither the session
//! proof nor the peer's operation policy can be supplied as command arguments.
use crate::{config::Config, state::repositories::directory::Directory};
use anyhow::{anyhow, bail, ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;
mod trust;

const DOMAIN: &[u8] = b"Zerus desktop owner action v1\n";
const TTL_MS: i64 = 60_000;
const LIMIT: usize = 48 * 1024;
const USAGE: &str = "Expected owner-action controller or remote review/apply for one machine";
const UNKNOWN: &str =
    "Owner action unconfirmed. Inspect the original request before any further action.";
const OPERATIONS: &[&str] = &[
    "question_routes",
    "question_route_child",
    "automatic_approvals",
    "notification_preferences",
    "maintenance_configure",
    "service_rearm",
    "cache_prepare",
    "cache_execute",
];

fn uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| !id.is_nil() && id.to_string() == value)
}

fn digest(value: &impl Serialize) -> Result<String> {
    super::digest(&serde_json::to_value(value)?)
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn request_scope(request: &Value) -> Result<(String, &'static str)> {
    ensure!(request.is_object(), "Expected one owner action");
    let typed = super::parse(request)?;
    let op = super::operation(&typed);
    ensure!(
        OPERATIONS.contains(&op) && uuid(typed.id()),
        "Unsupported remote owner action"
    );
    Ok((typed.id().to_owned(), op))
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Scope {
    machine: String,
    operation: String,
    request_id: String,
    request_sha256: String,
    review: String,
    configuration: String,
    epoch: String,
    policy_sha256: String,
}

impl Scope {
    fn checked(machine: &str, request: &Value, preview: &Value) -> Result<Self> {
        let (id, operation) = request_scope(request)?;
        let reviewed = &preview["scope"];
        let field = |key: &str| preview[key].as_str().unwrap_or_default().to_owned();
        let scope = Self {
            machine: field("machine"),
            request_id: field("request_id"),
            operation: field("operation"),
            review: field("review"),
            configuration: field("configuration"),
            epoch: field("epoch"),
            request_sha256: super::digest(request)?,
            policy_sha256: field("policy_sha256"),
        };
        ensure!(
            preview["schema"] == 1
                && scope.machine == machine
                && scope.request_id == id
                && scope.operation == operation
                && reviewed["machine"] == scope.machine
                && reviewed["configuration"] == scope.configuration
                && reviewed["epoch"] == scope.epoch
                && reviewed["request_sha256"] == scope.request_sha256
                && scope.review == super::digest(reviewed)?
                && hash(&scope.policy_sha256)
                && hash(&scope.configuration)
                && uuid(&scope.epoch),
            "Owner action review does not match the request"
        );
        Ok(scope)
    }

    fn check_receipt(&self, reply: &Value) -> Result<()> {
        // Preserve the native receipt, including a definitive refusal.
        ensure!(
            reply["machine"] == self.machine
                && reply["review"] == self.review
                && reply["request_id"] == self.request_id
                && reply["result"]["request_id"] == self.request_id,
            UNKNOWN
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    scope: Scope,
    source_identity: Value,
    issued_ms: i64,
    expires_ms: i64,
}

impl Claim {
    fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = DOMAIN.to_vec();
        let mut value = serde_json::to_value(self)?;
        value.sort_all_objects();
        serde_json::to_writer(&mut bytes, &value)?;
        Ok(bytes)
    }

    fn validate(&self, source: &str, now: i64) -> Result<()> {
        let who = &self.source_identity;
        let field = |name: &str| who[name].as_str().unwrap_or_default();
        ensure!(
            who.as_object().is_some_and(|obj| obj.len() == 7)
                && field("machine") == source
                && uuid(source)
                && source != self.scope.machine
                && field("origin") == "desktop"
                && uuid(field("request_id"))
                && uuid(field("run_id"))
                && uuid(field("conversation_id"))
                && ["session", "session_id"].into_iter().all(|k| {
                    let v = field(k);
                    !v.is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control)
                }),
            "Invalid owner action source identity"
        );
        ensure!(
            self.issued_ms > 0
                && self.expires_ms > self.issued_ms
                && self.expires_ms - self.issued_ms <= TTL_MS
                && now >= self.issued_ms - 5000
                && now < self.expires_ms,
            "Owner action expired or clocks disagree"
        );
        Ok(())
    }

    fn reserve(&self, dir: &Directory, side: &str, request: &Value) -> Result<()> {
        // Keep both the native ID and the originating turn's action spent
        // across retries. Only question_route_child carries a session ID.
        let slot = digest(&(
            &self.scope.machine,
            &self.scope.operation,
            &request["session_id"],
            &self.source_identity["machine"],
            &self.source_identity["request_id"],
        ))?;
        let native = digest(&(&self.scope.machine, &self.scope.request_id))?;
        let bytes = serde_json::to_vec(self)?;
        for (kind, id) in [("turn", slot), ("request", native)] {
            dir.write_new(&format!("{side}-{kind}-{id}.json"), &bytes)
                .map_err(|_| {
                    anyhow!(
                        "Owner action reserved or storage unavailable. Check the original request."
                    )
                })?;
        }
        dir.verify().map_err(anyhow::Error::msg)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    request: Value,
    claim: Claim,
    signature: String,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn inspect(dir: &Directory, machine: &str, request: &Value, mut preview: Value) -> Result<Value> {
    let (_, op) = request_scope(request)?;
    let policy = trust::policy(dir, machine, op)?;
    ensure!(preview.is_object(), "Missing owner action review");
    preview["controller_sha256"] = policy.fingerprint()?.into();
    preview["policy_sha256"] = digest(&policy)?.into();
    Ok(preview)
}

fn accept(
    dir: &Directory,
    machine: &str,
    envelope: Envelope,
    clock: impl Fn() -> i64,
    review: impl FnOnce(&Value) -> Result<Value>,
    submit: impl FnOnce(&Value, &Value, &Value, i64) -> Result<Value>,
) -> Result<Value> {
    let Envelope {
        request,
        claim,
        signature,
    } = envelope;
    let (id, op) = request_scope(&request)?;
    let scope = &claim.scope;
    ensure!(
        scope.machine == machine
            && scope.operation == op
            && scope.request_id == id
            && scope.request_sha256 == super::digest(&request)?,
        "Owner action binding changed"
    );
    let signature = Signature::from_bytes(&trust::decode(&signature)?);
    let bytes = claim.bytes()?;
    let recheck = || {
        let policy = trust::policy(dir, machine, op)?;
        ensure!(
            digest(&policy)? == scope.policy_sha256,
            "Owner action policy changed"
        );
        policy
            .verifier()?
            .verify_strict(&bytes, &signature)
            .context("Owner action signature refused")?;
        claim.validate(&policy.source, clock())
    };
    recheck()?;
    let preview = review(&request)?;
    let checked = inspect(dir, machine, &request, preview.clone())?;
    ensure!(
        *scope == Scope::checked(machine, &request, &checked)?,
        "Owner action review changed"
    );
    claim.reserve(dir, "accepted", &request)?;
    recheck()?;
    let reply = submit(&request, &preview, &claim.source_identity, claim.expires_ms)?;
    scope.check_receipt(&reply)?;
    Ok(reply)
}

fn bounded(input: &Value) -> Result<()> {
    ensure!(
        serde_json::to_vec(input)?.len() <= LIMIT,
        "Owner action exceeds transport limit"
    );
    Ok(())
}

fn send(config: &Config, alias: &str, machine: &str, verb: &str, input: &Value) -> Result<Value> {
    bounded(input)?;
    let words = [
        "--expect-machine",
        machine,
        "desktop",
        "owner-action",
        verb,
        "--json",
    ]
    .map(str::to_owned);
    let reply = crate::swarm::remote_hgs_input(config, alias, &words, input)?;
    bounded(&reply)?;
    Ok(reply)
}

pub(super) fn dispatch(
    config: &Config,
    alias: &str,
    words: &[&str],
    request: Option<Value>,
    proof: Option<&crate::caller::PersonRequest>,
) -> Result<Value> {
    if crate::state::guarded() {
        ensure!(alias.is_empty() && proof.is_none(), USAGE);
        let input = request.context(USAGE)?;
        bounded(&input)?;
        let machine = crate::swarm::existing_local_node_id(config)
            .filter(|m| uuid(m))
            .context("Owner action machine identity unavailable")?;
        let dir = trust::directory(config, false)?;
        return match words {
            ["inspect", "--json"] => {
                let (_, op) = request_scope(&input)?;
                trust::policy(&dir, &machine, op)?;
                inspect(&dir, &machine, &input, super::review(config, &input)?)
            }
            ["accept", "--json"] => accept(
                &dir,
                &machine,
                serde_json::from_value(input)?,
                now,
                |request| super::review(config, request),
                |request, preview, source, expires| {
                    super::submit_remote(config, request, preview, source, expires)
                },
            ),
            _ => bail!(USAGE),
        };
    }
    if let ["controller", "--machine", target, "--json"] = words {
        ensure!(
            alias.is_empty() && request.is_none() && proof.is_none(),
            USAGE
        );
        return trust::controller(config, target);
    }
    let (machine, expected) = match *words {
        ["review", "--machine", machine, "--json"] => (machine, None),
        ["apply", "--machine", machine, "--review", hash_value, "--json"] if hash(hash_value) => {
            (machine, Some(hash_value))
        }
        _ => bail!(USAGE),
    };
    ensure!(
        uuid(machine)
            && !alias.is_empty()
            && !config.is_self(alias)
            && config.peers.iter().any(|peer| peer == alias),
        "Select a configured peer and its exact machine UUID"
    );
    let request = request.context(USAGE)?;
    request_scope(&request)?;
    // The outer command pinned this turn before reading stdin. Never let a
    // later turn supply authority for a command waiting for its input.
    ensure!(proof.is_some() == expected.is_some(), USAGE);
    if let Some(proof) = proof {
        proof.recheck().map_err(anyhow::Error::msg)?;
    }
    let preview = send(config, alias, machine, "inspect", &request)?;
    let scope = Scope::checked(machine, &request, &preview)?;
    let (Some(expected), Some(proof)) = (expected, proof) else {
        return Ok(preview);
    };
    ensure!(
        scope.review == expected,
        "Owner action changed since review"
    );
    let dir = trust::directory(config, false)?;
    let key = trust::signer(&dir, false)?;
    let source = proof.reference().machine;
    ensure!(
        preview["controller_sha256"] == trust::fingerprint(&source, machine, &key)?,
        "Destination does not trust this owner controller"
    );

    // Serialize the local reservation and signature with turn termination.
    // The state lock must not cover an SSH exchange.
    let guard = crate::state::person_authority_until(Instant::now() + Duration::from_secs(2))
        .map_err(anyhow::Error::msg)?;
    proof.recheck().map_err(anyhow::Error::msg)?;
    let issued_ms = now();
    let seconds = proof.summary(issued_ms)["expires_in_seconds"]
        .as_i64()
        .unwrap_or_default();
    let claim = Claim {
        scope,
        source_identity: proof.identity(),
        issued_ms,
        expires_ms: issued_ms + TTL_MS.min(seconds * 1000),
    };
    claim.validate(&source, issued_ms)?;
    claim.reserve(&dir, "sent", &request)?;
    let signature = hex::encode(key.sign(&claim.bytes()?).to_bytes());
    let envelope = Envelope {
        request,
        claim,
        signature,
    };
    proof.recheck().map_err(anyhow::Error::msg)?;
    drop(guard);

    let result = send(
        config,
        alias,
        machine,
        "accept",
        &serde_json::to_value(&envelope)?,
    )
    .context(UNKNOWN)?;
    envelope.claim.scope.check_receipt(&result)?;
    Ok(result)
}
