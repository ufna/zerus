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
    let apartment = Apartment::new().context("Passive refresh COM security")?;
    let mut native = signed::scheduler(&apartment).context("Passive refresh scheduler")?;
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
    )
    .context("Passive refresh validation")?;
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

#[test]
#[ignore = "requires an unused, retired passive reader in the active Windows sign-in"]
fn inspect_retired_reader_without_offering_a_transition() -> Result<()> {
    crate::host::token::private_creation::prepare()?;
    let config = Config::load().map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let location = Location::new(&config)?;
    let view = review_passive(&config, &location)?;
    let start = Instant::now();
    let (session, logon) = console()?;
    let sid = crate::host::token::user_sid()?;
    let (plan, _) = plans(&config, &location, &sid)?;
    let _lock = Lock::acquire(&sid)?;
    let mut record = load(&location, &plan)?;
    let initial = ownership::InitialPassive::capture(&location)?;
    let apartment = Apartment::new()?;
    let native = signed::scheduler(&apartment)?;
    let until = Budget::Preflight.deadline(start);
    let original =
        instances::original_in_session(&native, &location, &plan, &wanted(&plan)?, until, session)?
            .context("missing passive reader")?;
    let cli =
        zerus_client_core::desktop::windows::image::PinnedImage::open(Path::new(&plan.argv[0]))?;
    let mut check = || -> Result<()> {
        ensure!(
            crate::host::token::Token::of_thread()?.is_none()
                && crate::host::token::user_sid()? == sid,
            "identity changed"
        );
        cli.revalidate()?;
        location.check_existing()?;
        crate::desktop::windows_setup::check_pinned_profile(&config)?;
        initial.check(&location)
    };
    before_stop(
        &StopScope {
            native: &native,
            location: &location,
            plan: &plan,
            until,
        },
        &original,
        &mut check,
        &Timing::new(),
    )?;
    let admission = signed::admission(&view, &check, session, logon)?;
    let image = Path::new(&plan.argv[0]);
    let (source, identity) = instances::selected_image(image)?;
    let mut fence = Fence {
        admission: &admission,
        location: &location,
        background: false,
        grant: None,
        exclusion: None,
        until,
        stop_timing: None,
        source,
        identity,
        image,
    };
    fence.check().context("first fence")?;
    marker(&config, &plan.argv[0]).context("marker")?;
    fence.check().context("after marker")?;
    let (pid, birth) = admission.consumer();
    let consumer = policy::mode::review::Consumer {
        pid,
        birth,
        boot: boot::current()?,
    };
    let scope: Scope = serde_json::from_value(view["scope"].clone())?;
    // Exercise only the in-memory journal. No anchor, durable intent or scheduler operation.
    record.reserve_refresh(
        &uuid::Uuid::new_v4().to_string(),
        original.observation(),
        scope,
        consumer,
    )?;
    // Keep the receiver's native sharing restrictions across a real
    // publication. Only the random scratch name belongs to this test.
    let scratch = tempfile::Builder::new()
        .suffix(".json")
        .tempfile_in(&config.dir)?
        .into_temp_path();
    let pin = crate::state::repositories::directory::Directory::open(&config.dir)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        anchor_layout_separate(&config, &location),
        "Unsafe config layout"
    );
    let id = uuid::Uuid::new_v4().to_string();
    let mut verify = || {
        fence.check()?;
        original.check()
    };
    verify()?;
    publish_anchor(&config, &location, &plan, &id, &scratch, &mut verify)?;
    let bytes = crate::desktop::handoff::read_private(&scratch, ANCHOR_BYTES)?;
    ensure!(
        serde_json::from_slice::<Value>(&bytes)?["request"] == id,
        "Scratch readback changed"
    );
    pin.verify().map_err(anyhow::Error::msg)?;
    drop(pin);
    scratch.close()?;
    eprintln!("fences {:?}", start.elapsed());
    Ok(())
}
