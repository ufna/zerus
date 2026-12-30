//! Replace a retired passive actor before its first ownership grant. The
//! old actor supplies only its existing retirement/drain observations. No
//! grant, revoke, mode change or scheduler update is part of this action.
use super::*;
use crate::desktop::windows_registration::native::start::console;
use sha2::{Digest, Sha256};

pub(in crate::desktop) fn review_passive(config: &Config, location: &Location) -> Result<Value> {
    inspect(config, location, None)
}

struct Apply<'a> {
    expected: &'a Value,
    request: &'a str,
    controller: &'a dyn Fn() -> Result<()>,
    overall: Instant,
}

pub(in crate::desktop) fn refresh_passive(
    config: &Config,
    location: &Location,
    expected: &Value,
    request: &str,
    controller: &dyn Fn() -> Result<()>,
    overall: Instant,
) -> Result<Value> {
    controller()?;
    inspect(
        config,
        location,
        Some(Apply {
            expected,
            request,
            controller,
            overall,
        }),
    )?;
    let receipt = result(config, location, request)?;
    ensure!(
        receipt["outcome"] == "settled"
            && receipt["receipt"]["original"] == expected["passive"]["original"]
            && receipt["receipt"]["scope"] == expected["passive"]["scope"],
        "Passive refresh unconfirmed. Inspect the original refresh-result."
    );
    Ok(receipt)
}

/// Rebuild the complete comparison under the mode lock. On apply the very
/// same COM objects, process, database, image pair and admission are retained
/// through the original-instance refresh engine. JSON never selects a runtime.
fn inspect(config: &Config, location: &Location, apply: Option<Apply<'_>>) -> Result<Value> {
    ensure_first_layout(config, location)?;
    let timing = Timing::new();
    let now = Instant::now();
    let overall = apply
        .as_ref()
        .map_or_else(|| now + Budget::exchange_timeout(), |a| a.overall);
    let deadlines = journal::budget::Deadlines::new(now, overall)?;
    let until = deadlines.until();
    let (session, logon) = console()?;
    let sid = crate::host::token::user_sid()?;
    let (plan, background) = plans(config, location, &sid)?;
    let _lock = Lock::acquire(&sid)?;
    let record = load(location, &plan)?;
    ensure!(
        record
            .first_lost(read_anchor(config, location, &plan)?.as_deref())
            .is_none()
            && lost(config, location, &plan, &record)?.is_none(),
        "Initial passive service history changed. Inspect the original operation."
    );
    let initial = ownership::InitialPassive::capture(location)?;
    let apartment = Apartment::new()?;
    let mut native = signed::scheduler(&apartment)?;
    ensure!(
        selected(&mut native, &plan, &background)? == Mode::Passive,
        "Expected an owned passive registration."
    );
    let original =
        instances::original_in_session(&native, location, &plan, &wanted(&plan)?, until, session)?
            .context("The original passive task is unavailable.")?;
    let (original_image, replacement_image) = original.refresh_images()?;
    let scope = Scope {
        kind: journal::Kind::InitialPassiveRefresh,
        mode: Mode::Passive,
        journal: initial.journal().into(),
        owner_epoch: None,
        grant_binding: None,
        passive_binding: Some(initial.binding(location)?),
        selection: hex::encode(Sha256::digest(record.encode(&plan)?)),
        original_generation: original.scope().1,
        original_image,
        replacement_image,
    };
    scope.validate()?;
    ensure!(
        record.initial_refresh_available(&scope),
        "Refresh requires an initial passive registration with no interrupted history."
    );
    let check = || {
        ensure!(console()? == (session, logon), "Windows sign-in changed.");
        initial.check(location)
    };
    // Do not reserve an intent for a reader that is still draining.
    before_stop(
        &StopScope {
            native: &native,
            location,
            plan: &plan,
            until,
        },
        &original,
        &mut || {
            if let Some(action) = &apply {
                (action.controller)()?;
            }
            check()
        },
        &timing,
    )?;
    let view = json!({
        "session": session, "logon": logon.to_string(), "boot": boot_id()?,
        "original": original.observation(), "scope": scope,
    });
    let Some(action) = apply else { return Ok(view) };
    let expected = action.expected;
    ensure!(
        expected["passive"] == view
            && expected["task"]["service_epoch"] == view["original"]["epoch"]
            && expected["task"]["service_generation"] == scope.original_generation
            && expected["stable"]["identity"]
                .as_str()
                .is_some_and(|id| id.replace(':', "") == scope.replacement_image),
        "The reviewed passive refresh target changed."
    );
    let controller = || {
        (action.controller)()?;
        initial.check(location)
    };
    let admission = signed::admission(expected, &controller, session, logon)?;
    let image = Path::new(&plan.argv[0]);
    let (source, identity) = instances::selected_image(image)?;
    let mut fence = Fence {
        admission: &admission,
        location,
        background: false,
        grant: None,
        exclusion: None,
        until,
        stop_timing: None,
        source,
        identity,
        image,
    };
    fence.check()?;
    marker(config, &plan.argv[0])?;
    fence.check()?;
    OriginalSession {
        config,
        fence,
        native: &native,
        plan: &plan,
        original,
        replacement: scope.replacement_image.clone(),
        ready: None,
        timing,
        deadlines,
        console_session: Some(session),
    }
    .execute(action.request, record, scope)
}
