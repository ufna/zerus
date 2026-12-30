//! Both signed refreshes retain the same native task and controller through
//! the original-instance engine. Only the background path can hold an existing
//! Service Grant. Neither path can issue one or change modes.
use super::*;
use crate::desktop::windows_registration::native::start::console;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) enum Refresh {
    Passive,
    Service,
}

impl Refresh {
    fn key(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Service => "service",
        }
    }
}

pub(in crate::desktop) fn review_refresh(
    config: &Config,
    location: &Location,
    kind: Refresh,
) -> Result<Value> {
    inspect(config, location, kind, Step::Review)
}

// Before staging, the *running* service must still match its selected image.
// Exercise the same admission checks and journal capacity without draining,
// persisting a selection or authorizing a future operation.
pub(in crate::desktop) fn preflight(
    config: &Config,
    location: &Location,
    candidate: String,
) -> Result<()> {
    inspect(
        config,
        location,
        Refresh::Service,
        Step::BeforeStaging(candidate),
    )?;
    Ok(())
}

enum Step<'a> {
    BeforeStaging(String),
    Review,
    Apply(Apply<'a>),
}

struct Apply<'a> {
    expected: &'a Value,
    request: &'a str,
    controller: &'a dyn Fn() -> Result<()>,
    overall: Instant,
}

pub(in crate::desktop) fn refresh_signed(
    kind: Refresh,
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
        kind,
        Step::Apply(Apply {
            expected,
            request,
            controller,
            overall,
        }),
    )?;
    let receipt = result(config, location, request)?;
    ensure!(
        receipt["outcome"] == "settled"
            && receipt["receipt"]["original"] == expected[kind.key()]["original"]
            && receipt["receipt"]["scope"] == expected[kind.key()]["scope"],
        "Signed refresh unconfirmed. Inspect the original refresh-result."
    );
    Ok(receipt)
}

/// Rebuild the complete comparison under the mode lock. On apply the very
/// same COM objects, process, database, image pair and admission are retained
/// through the original-instance refresh engine. JSON never selects a runtime.
fn inspect(config: &Config, location: &Location, kind: Refresh, step: Step<'_>) -> Result<Value> {
    ensure_first_layout(config, location)?;
    let timing = Timing::new();
    let now = Instant::now();
    let overall = match &step {
        Step::Apply(action) => action.overall,
        _ => now + Budget::exchange_timeout(),
    };
    let deadlines = journal::budget::Deadlines::new(now, overall)?;
    let until = deadlines.until();
    let (session, logon) = console()?;
    let sid = crate::host::token::user_sid()?;
    let (passive, background) = plans(config, location, &sid)?;
    let _lock = Lock::acquire(&sid)?;
    let record = load(location, &passive)?;
    ensure!(
        record.pending.is_none()
            && record.reviewed.is_empty()
            && record
                .first_lost(read_anchor(config, location, &passive)?.as_deref())
                .is_none()
            && lost(config, location, &passive, &record)?.is_none(),
        "Service history changed. Inspect the original operation."
    );
    let apartment = Apartment::new().context("Signed refresh COM security")?;
    let mut native = signed::scheduler(&apartment).context("Signed refresh scheduler")?;
    let mode = match kind {
        Refresh::Passive => Mode::Passive,
        Refresh::Service => Mode::Background,
    };
    ensure!(
        selected(&mut native, &passive, &background)? == mode,
        "Expected the original service mode."
    );
    let plan = plan_for(mode, &passive, &background);
    let original =
        instances::original_in_session(&native, location, plan, &wanted(plan)?, until, session)?
            .context("The original Windows service is unavailable.")?;
    let (original_image, selected_image) = original.refresh_images()?;
    let replacement_image = match &step {
        Step::BeforeStaging(candidate) => {
            ensure!(
                original_image == selected_image,
                "The service is already retiring."
            );
            candidate.clone()
        }
        _ => selected_image,
    };
    let mut initial = None;
    let mut grant = None;
    let (operation, journal, owner_epoch, grant_binding, passive_binding) = match kind {
        Refresh::Passive => {
            let reader = ownership::InitialPassive::capture(location)?;
            let journal = reader.journal().to_owned();
            let binding = reader.binding(location)?;
            initial = Some(reader);
            (
                journal::Kind::InitialPassiveRefresh,
                journal,
                None,
                None,
                Some(binding),
            )
        }
        Refresh::Service => {
            let current = ownership::RegistrationGrant::capture(location)?
                .context("A current Service Grant is required for a background refresh.")?;
            let (journal, epoch) = current.incarnation();
            let binding = current.refresh_binding(location)?;
            grant = Some(current);
            (
                journal::Kind::OriginalInstanceRefresh,
                journal,
                Some(epoch),
                Some(binding),
                None,
            )
        }
    };
    let scope = Scope {
        kind: operation,
        mode,
        journal,
        owner_epoch,
        grant_binding,
        passive_binding,
        selection: hex::encode(Sha256::digest(record.encode(plan)?)),
        original_generation: original.scope().1,
        original_image,
        replacement_image,
    };
    scope.validate()?;
    ensure!(
        kind != Refresh::Passive || record.initial_refresh_available(&scope),
        "Refresh requires an initial passive registration with no interrupted history."
    );
    let check = || {
        ensure!(console()? == (session, logon), "Windows sign-in changed.");
        match (&initial, &grant) {
            (Some(reader), None) => reader.check(location),
            (None, Some(owner)) => owner.check(location),
            _ => bail!("Missing refresh guard"),
        }
    };
    // Check the shared history and byte limits before spending a signed
    // request. This disposable model has no authority and writes no anchor.
    if !matches!(step, Step::Apply(_)) {
        let consumer = policy::mode::review::Consumer {
            pid: std::process::id(),
            birth: u64::MAX,
            boot: boot::current()?,
        };
        record
            .clone()
            .reserve_refresh(
                &uuid::Uuid::new_v4().to_string(),
                original.observation(),
                scope.clone(),
                consumer,
            )
            .context("Insufficient refresh journal capacity or unresolved history")?;
    }
    if matches!(step, Step::BeforeStaging(_)) {
        instances::check_original_selection(
            &native,
            plan,
            &wanted(plan)?,
            &original,
            until,
            &mut { check },
        )?;
        return Ok(Value::Null);
    }
    // Do not reserve an intent for a reader that is still draining.
    before_stop(
        &StopScope {
            native: &native,
            location,
            plan,
            until,
        },
        &original,
        &mut || {
            if let Step::Apply(action) = &step {
                (action.controller)()?;
            }
            check()
        },
        &timing,
    )
    .context("Signed refresh validation")?;
    let view = json!({
        "session": session, "logon": logon.to_string(), "boot": boot_id()?,
        "original": original.observation(), "scope": scope,
    });
    let Step::Apply(action) = step else {
        return Ok(view);
    };
    let expected = action.expected;
    ensure!(
        expected[kind.key()] == view
            && expected["task"]["service_epoch"] == view["original"]["epoch"]
            && expected["task"]["service_generation"] == scope.original_generation
            && expected["stable"]["identity"]
                .as_str()
                .is_some_and(|id| id.replace(':', "") == scope.replacement_image),
        "The reviewed signed refresh target changed."
    );
    let controller = || {
        (action.controller)()?;
        if let Some(reader) = &initial {
            reader.check(location)?;
        }
        Ok(())
    };
    let admission = signed::admission(expected, &controller, session, logon)?;
    let image = Path::new(&plan.argv[0]);
    let (source, identity) = instances::selected_image(image)?;
    let mut fence = Fence {
        admission: &admission,
        location,
        background: kind == Refresh::Service,
        grant,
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
        plan,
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
    let view = review_refresh(&config, &location, Refresh::Passive)?;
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
