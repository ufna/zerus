use super::*;
use ed25519_dalek::{Signature, VerifyingKey};

fn decode<const N: usize>(text: &str) -> Result<[u8; N]> {
    ensure!(
        text.len() == N * 2 && !text.bytes().any(|b| b.is_ascii_uppercase()),
        "Invalid Windows setup encoding"
    );
    let mut out = [0; N];
    hex::decode_to_slice(text, &mut out)?;
    Ok(out)
}

pub(super) fn policy(dir: &Directory) -> Result<Controller> {
    let pin: Controller = serde_json::from_slice(&read_private(dir, "controller.json", 1024)?)?;
    ensure!(
        uuid(&pin.source) && uuid(&pin.target) && pin.source != pin.target,
        "Invalid Windows setup controller"
    );
    Ok(pin)
}

pub(super) fn verify(
    pin: &Controller,
    envelope: &Envelope,
    machine: &str,
    action: Action,
    review: &str,
    now: i64,
) -> Result<()> {
    let claim = &envelope.claim;
    claim.validate(now)?;
    ensure!(
        pin.target == machine
            && claim.target == machine
            && claim.source == pin.source
            && claim.action == action
            && claim.review == review
            && pin.allows(action),
        "Windows setup scope changed"
    );
    let key = VerifyingKey::from_bytes(&decode(&pin.public_key)?)?;
    ensure!(
        !key.is_weak() && VerifyingKey::from(key.to_edwards()).to_bytes() == key.to_bytes(),
        "Invalid Windows setup controller key"
    );
    let signature = Signature::from_bytes(&decode(&envelope.signature)?);
    key.verify_strict(&claim.bytes()?, &signature)
        .context("Windows setup signature refused")
}

pub(super) fn execute(
    dir: &Directory,
    machine: &str,
    action: Action,
    scope: &Value,
    envelope: &Envelope,
    now: impl Fn() -> i64,
    apply: impl FnOnce(&dyn Fn() -> Result<()>) -> Result<Value>,
) -> Result<Value> {
    let review = scope_digest(machine, action, scope)?;
    let recheck = || {
        dir.verify().map_err(anyhow::Error::msg)?;
        ensure!(
            dir.private().map_err(anyhow::Error::msg)?,
            "Windows setup directory changed"
        );
        verify(&policy(dir)?, envelope, machine, action, &review, now())
    };
    recheck()?;
    // A lost reply, partial change or process death consumes the same slot.
    // Review is always independent and cannot resume a reserved operation.
    envelope.claim.reserve(dir, "accepted")?;
    recheck()?;
    let result = apply(&recheck)?;
    Ok(
        json!({"schema":1,"machine":machine,"request":envelope.claim.request,
        "review":review,"completed":true,"result":result}),
    )
}

#[cfg(windows)]
pub(super) fn dispatch(config: &Config, words: &[&str]) -> Result<Value> {
    let [verb @ ("inspect" | "accept"), name, "--json"] = *words else {
        bail!(USAGE)
    };
    let action = Action::parse(name)?;
    let machine = crate::swarm::existing_local_node_id(config)
        .context("Windows machine identity unavailable")?;
    ensure!(uuid(&machine), "Missing Windows machine identity");
    let mut input = Vec::new();
    std::io::stdin().lock().take(4097).read_to_end(&mut input)?;
    ensure!(input.len() <= 4096, "Oversized Windows setup request");
    if verb == "inspect" {
        ensure!(
            serde_json::from_slice::<Value>(&input)?.is_null(),
            "Expected a read-only setup query"
        );
        let scope = native::review(config, action)?;
        let controller = directory(config, false).and_then(|d| policy(&d)).ok();
        return Ok(json!({"schema":1,"machine":machine,
            "allow_start_service":controller.as_ref().is_some_and(|p| p.allow_start_service),
            "allow_background":controller.as_ref().is_some_and(|p| p.allow_background),
            "controller_sha256":controller.as_ref().map(digest).transpose()?,
            "review":scope_digest(&machine,action,&scope)?,"scope":scope}));
    }
    let envelope: Envelope = serde_json::from_slice(&input)?;
    let dir = directory(config, false)?;
    // Reject unauthenticated submissions before any registration helper.
    verify(
        &policy(&dir)?,
        &envelope,
        &machine,
        action,
        &envelope.claim.review,
        chrono::Utc::now().timestamp_millis(),
    )?;
    let scope = native::review(config, action)?;
    if action == Action::EnableBackground {
        ensure!(
            scope_digest(&machine, action, &scope)? == envelope.claim.review,
            "Windows setup scope changed"
        );
        return crate::desktop::windows_registration::signed::spawn(
            config,
            &serde_json::to_value(envelope)?,
        );
    }
    admitted(config, &machine, &dir, action, &scope, &envelope)
}

/// The bounded mode helper must prove the original signature and read the
/// current profile itself before spending the single destination slot.
#[cfg(windows)]
pub(in crate::desktop) fn background_worker(config: &Config, input: Value) -> Result<Value> {
    let envelope: Envelope = serde_json::from_value(input)?;
    let action = Action::EnableBackground;
    let machine = crate::swarm::existing_local_node_id(config)
        .context("Windows machine identity unavailable")?;
    let dir = directory(config, false)?;
    verify(
        &policy(&dir)?,
        &envelope,
        &machine,
        action,
        &envelope.claim.review,
        chrono::Utc::now().timestamp_millis(),
    )?;
    crate::host::token::private_creation::prepare()?;
    let scope = native::review(config, action)?;
    admitted(config, &machine, &dir, action, &scope, &envelope)
}

#[cfg(windows)]
fn admitted(
    config: &Config,
    machine: &str,
    dir: &Directory,
    action: Action,
    scope: &Value,
    envelope: &Envelope,
) -> Result<Value> {
    execute(
        dir,
        machine,
        action,
        scope,
        envelope,
        || chrono::Utc::now().timestamp_millis(),
        |check| {
            native::apply(config, action, scope, &envelope.claim.request, || {
                check()?;
                ensure!(
                    crate::swarm::existing_local_node_id(config)
                        .context("Windows machine identity unavailable")?
                        == machine,
                    "Windows machine identity changed"
                );
                Ok(())
            })
        },
    )
}
