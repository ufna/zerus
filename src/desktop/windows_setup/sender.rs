use super::*;
use ed25519_dalek::{Signer, SigningKey};
use rand_core::{OsRng, RngCore};
use std::time::{Duration, Instant};

const SEED: &str = "signing-key";

fn signing_key(dir: &Directory, create: bool) -> Result<SigningKey> {
    if create
        && dir
            .read_private_optional(SEED)
            .map_err(anyhow::Error::msg)?
            .is_none()
    {
        let mut bytes = [0; 32];
        OsRng
            .try_fill_bytes(&mut bytes)
            .context("Windows setup random source unavailable")?;
        dir.write_new(SEED, &bytes).map_err(anyhow::Error::msg)?;
    }
    let seed: [u8; 32] = read_private(dir, SEED, 32)?
        .try_into()
        .map_err(|_| anyhow!("Invalid Windows setup signing identity"))?;
    Ok(SigningKey::from_bytes(&seed))
}

// Export only public deployment material. Neither review nor apply enrolls a
// controller. A received key can never replace an existing trust decision.
fn controller(config: &Config, target: &str, flags: &[&str]) -> Result<Value> {
    let mut flags = flags;
    let mut take = |word: &str| {
        if flags.first() == Some(&word) {
            flags = &flags[1..];
            true
        } else {
            false
        }
    };
    let allow_start_service = take("--allow-start-service");
    let allow_background = take("--allow-background");
    let allow_refresh_passive = take("--allow-refresh-passive");
    let refresh_service_cli = if let ["--refresh-service", cli, rest @ ..] = flags {
        ensure!(hash(cli), "Invalid Windows service CLI SHA-256");
        flags = rest;
        Some((*cli).to_owned())
    } else {
        None
    };
    let first_grant = match flags {
        [] => None,
        ["--first-grant", gui, cli, version, commit] => {
            let pair = Pair {
                gui: (*gui).into(),
                cli: (*cli).into(),
                version: (*version).into(),
                commit: (*commit).into(),
            };
            ensure!(pair.valid(), "Invalid Windows installation identity");
            Some(pair)
        }
        _ => bail!(
            "Expected [--allow-start-service] [--allow-background] [--allow-refresh-passive] [--refresh-service CLI_SHA256] [--first-grant GUI_SHA256 CLI_SHA256 VERSION COMMIT] before --json"
        ),
    };
    let source = crate::state::session_graph::caller_machine(config).map_err(anyhow::Error::msg)?;
    ensure!(
        uuid(&source) && uuid(target) && source != target,
        "Invalid controller or destination"
    );
    let key = signing_key(&directory(config, true)?, true)?;
    Ok(serde_json::to_value(Controller {
        source,
        target: target.into(),
        public_key: hex::encode(key.verifying_key().as_bytes()),
        allow_start_service,
        allow_background,
        allow_refresh_passive,
        first_grant,
        refresh_service_cli,
    })?)
}

fn request(
    config: &Config,
    alias: &str,
    machine: &str,
    verb: &str,
    action: &str,
    input: &Value,
) -> Result<Value> {
    let words = [
        "--expect-machine",
        machine,
        "desktop",
        "windows-setup",
        verb,
        action,
        "--json",
    ]
    .map(str::to_owned);
    crate::swarm::remote_hgs_input(config, alias, &words, input)
}

// Each action has its own one-use reservation. Keep the first destination
// separately so a clarification cannot redirect the remaining actions. A
// direct request may still address several PCs, in which case it must stay
// direct. The caller holds the same Root lock used by every signing writer.
pub(super) fn bind_target(
    dir: &Directory,
    claim: &Claim,
    scope: &Value,
    clarified: bool,
) -> Result<()> {
    let id = digest(&(&claim.source, &claim.request))?;
    let name = format!("target-{id}");
    let multiple = format!("multiple-{id}");
    let target = digest(&(&claim.target, &scope["sid"], &scope["configuration"]))?;
    let exists = |name| {
        dir.read_private_optional(name)
            .map_err(anyhow::Error::msg)
            .map(|file| file.is_some())
    };
    if exists(&multiple)? {
        ensure!(
            !clarified,
            "A multi-computer setup needs a direct person request."
        );
    } else if !exists(&name)? {
        dir.write_new_file(&name, target.as_bytes())
            .map_err(anyhow::Error::msg)?
            .sync_all()?;
    } else if read_private(dir, &name, 64)? != target.as_bytes() {
        ensure!(
            !clarified,
            "The original Windows setup destination changed."
        );
        dir.write_new_file(&multiple, b"multiple")
            .map_err(anyhow::Error::msg)?
            .sync_all()?;
    }
    dir.verify().map_err(anyhow::Error::msg)
}

pub(super) fn dispatch(config: &Config, alias: &str, words: &[&str]) -> Result<Value> {
    if let ["controller", "--machine", target, flags @ .., "--json"] = words {
        ensure!(
            alias.is_empty(),
            "Export a controller only on its own computer"
        );
        return controller(config, target, flags);
    }
    let (name, machine, requested) = match *words {
        ["review", name, "--machine", machine, "--json"] => (name, machine, None),
        ["apply", name, "--machine", machine, "--review", review, "--json"] if hash(review) => {
            (name, machine, Some(review))
        }
        _ => bail!(USAGE),
    };
    let action = Action::parse(name)?;
    ensure!(
        uuid(machine)
            && !alias.is_empty()
            && !config.is_self(alias)
            && config.peers.iter().any(|a| a == alias),
        "Select a configured Windows peer and its exact machine UUID"
    );
    let proof = requested
        .map(|_| crate::caller::WindowsSetupRequest::current(config).map_err(anyhow::Error::msg))
        .transpose()?;
    let preview = request(config, alias, machine, "inspect", name, &Value::Null)?;
    let review = scope_digest(machine, action, &preview["scope"])?;
    ensure!(
        preview["machine"] == machine
            && preview["schema"] == 1
            && preview["review"] == review
            && preview["scope"]["schema"] == 1
            && preview["scope"]["action"] == serde_json::to_value(action)?
            && preview["scope"]["configuration"].as_str().is_some_and(hash),
        "Wrong Windows setup review"
    );
    let (Some(expected), Some(proof)) = (requested, proof) else {
        return Ok(preview);
    };
    ensure!(expected == review, "Windows setup changed since review");
    let dir = directory(config, false)?;
    let signing = signing_key(&dir, false)?;
    let policy = Controller {
        source: proof.source.clone(),
        target: machine.into(),
        public_key: hex::encode(signing.verifying_key().as_bytes()),
        allow_start_service: preview["allow_start_service"] == true,
        allow_background: preview["allow_background"] == true,
        allow_refresh_passive: preview["allow_refresh_passive"] == true,
        refresh_service_cli: serde_json::from_value(preview["refresh_service_cli"].clone())?,
        first_grant: serde_json::from_value(preview["first_grant"].clone())?,
    };
    ensure!(
        preview["controller_sha256"] == digest(&policy)?
            && policy.allows(action)
            && (action != Action::RefreshService
                || service_target(&preview["scope"], policy.refresh_service_cli.as_deref())),
        "Destination does not trust this Windows setup controller for the requested operation"
    );
    // Admission is the creation of one signed, reserved request. Serialize
    // it with the end of the source turn, never with either SSH exchange.
    let guard = crate::state::person_authority_until(Instant::now() + Duration::from_secs(2))
        .map_err(anyhow::Error::msg)?;
    proof.recheck(config).map_err(anyhow::Error::msg)?;
    let issued_ms = chrono::Utc::now().timestamp_millis();
    let claim = Claim {
        source: proof.source.clone(),
        target: machine.into(),
        action,
        review: review.clone(),
        request: proof.request.clone(),
        identity_sha256: digest(proof.identity())?,
        issued_ms,
        expires_ms: (issued_ms + TTL_MS).min(proof.expires_ms),
    };
    claim.validate(issued_ms)?;
    bind_target(&dir, &claim, &preview["scope"], proof.clarified)?;
    claim.reserve(&dir, "sent")?;
    let signature = hex::encode(signing.sign(&claim.bytes()?).to_bytes());
    let request_id = claim.request.clone();
    let envelope = serde_json::to_value(Envelope { claim, signature })?;
    proof.recheck(config).map_err(anyhow::Error::msg)?;
    drop(guard);
    // No retry on a timeout or malformed response. Neither an acknowledgement
    // nor an unrelated request can be mistaken for this action's receipt.
    let original = match action {
        Action::RefreshPassive => passive_refresh_id(&request_id),
        Action::RefreshService => service_refresh_id(&request_id),
        _ => request_id.clone(),
    };
    let result = request(config, alias, machine, "accept", name, &envelope).with_context(|| {
        format!(
            "Windows setup {original} unconfirmed. Inspect the original result and current state"
        )
    })?;
    ensure!(
        result["schema"] == 1
            && result["machine"] == machine
            && result["review"] == review
            && result["request"] == request_id
            && result["completed"] == true
            && result["result"]["schema"] == 1
            && result["result"]["action"] == preview["scope"]["action"]
            && result["result"]["configuration"] == preview["scope"]["configuration"]
            && result["result"]["changed"] == true
            && result["result"]["started"]
                == matches!(
                    action,
                    Action::StartService
                        | Action::EnableBackground
                        | Action::RefreshPassive
                        | Action::RefreshService
                )
            && result["result"]["stopped"]
                == matches!(
                    action,
                    Action::EnableBackground | Action::RefreshPassive | Action::RefreshService
                )
            && (action != Action::StartService
                || started_instance(&result["result"]["detail"], &preview["scope"]))
            && (action != Action::GrantBackground
                || confirmed_grant(&result["result"]["detail"], &request_id, &preview["scope"]))
            && (action != Action::RefreshPassive
                || settled_refresh(&result["result"]["detail"], &request_id, &preview["scope"]))
            && (action != Action::RefreshService
                || settled_service(&result["result"]["detail"], &request_id, &preview["scope"]))
            && (action != Action::EnableBackground
                || settled_choice(&result["result"]["detail"], &request_id, &preview["scope"])),
        "Windows setup receipt {original} unconfirmed"
    );
    Ok(result)
}
