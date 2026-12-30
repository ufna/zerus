//! A signed first background choice or same-mode refresh enters the mode engine only
//! after the bounded worker has independently verified the same envelope.
//! It cannot select another mode, supply a session, grant ownership, resume a
//! transition or enter the cancellation, recovery or reviewed-choice routes.
use super::super::start::console;
pub(in crate::desktop) use super::refresh::delegated::{
    preflight, refresh_signed, review_refresh, Refresh,
};
use super::*;
use sha2::{Digest, Sha256};
use zerus_client_core::desktop::windows::process::Original;

pub(in crate::desktop) fn spawn(config: &Config, envelope: &Value) -> Result<Value> {
    let result_command = if matches!(
        envelope["claim"]["action"].as_str(),
        Some("refresh_passive" | "refresh_service")
    ) {
        "refresh-result"
    } else {
        "mode-result"
    };
    let binary = crate::self_exec::current()?;
    let frame = serde_json::to_vec(&json!({
        "schema":1,"operation":"signed_background","envelope":envelope
    }))?;
    ensure!(frame.len() <= CAP, "Oversized signed mode request.");
    let invocation = zerus_client_core::actions::Invocation {
        args: vec![ENTRY.into(), frame.len().to_string()],
        stdin: Some(frame),
        timeout: Budget::exchange_timeout(),
        request_id: None,
    };
    let env = environment(config, "")?;
    let refs: Vec<_> = env
        .iter()
        .filter(|(k, _)| k != "HGS_EXECUTABLE")
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let result = zerus_client_core::run::run_hidden_limited(&binary, &invocation, &refs, CAP)
        .map_err(|error| {
            anyhow::anyhow!(
                "Signed mode helper unavailable ({error:?}). Inspect the original {result_command}."
            )
        })?;
    let zerus_client_core::actions::Exit::Code {
        code: 0, stdout, ..
    } = result
    else {
        bail!("Signed mode helper unconfirmed. Inspect the original {result_command}.");
    };
    let reply: Value = serde_json::from_slice(&stdout)?;
    if reply["abi"] == MODE_ABI && reply["code"] == "mode_transition_unconfirmed" {
        // The helper's full error can include local paths and timing details.
        // Only send closed diagnostics to the controller.
        let stage = failure_stage(reply["error"].as_str().unwrap_or_default());
        bail!("Signed Windows operation unconfirmed ({stage}). Inspect the original {result_command}.");
    }
    ensure!(
        reply["completed"] == true
            && reply["request"] == envelope["claim"]["request"]
            && reply["review"] == envelope["claim"]["review"]
            && reply["machine"] == envelope["claim"]["target"],
        "Signed mode change unconfirmed. Inspect the original {result_command}."
    );
    Ok(reply)
}

fn failure_stage(message: &str) -> &'static str {
    for (prefix, stage) in [
        ("Windows setup already reserved", "request reservation"),
        ("Windows setup request expired", "request deadline"),
        ("Windows setup scope changed", "review changed"),
        ("Windows setup signature refused", "controller signature"),
        ("Windows setup changed", "installation changed"),
        ("Signed refresh COM security", "COM security"),
        ("Signed refresh scheduler", "scheduler connection"),
        ("Signed refresh validation", "service validation"),
        ("Selected refresh helper", "CLI check"),
        ("Original refresh timing", "service transition"),
        ("Refresh intent publication", "refresh journal"),
        ("Refresh anchor publication", "refresh anchor"),
        ("Refresh journal reservation", "refresh reservation"),
        ("Mode transition deadline", "mode deadline"),
        (
            "The reviewed signed refresh target changed",
            "service target changed",
        ),
        ("The original Windows session", "sign-in changed"),
    ] {
        if message.starts_with(prefix) {
            return stage;
        }
    }
    "mode helper"
}

#[test]
fn worker_errors_only_expose_a_known_stage() {
    assert_eq!(
        failure_stage("Refresh anchor publication: private path"),
        "refresh anchor"
    );
    assert_eq!(failure_stage("arbitrary helper text"), "mode helper");
}

fn record_id(record: &Record) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(record)?)))
}

pub(in crate::desktop) fn review(config: &Config, location: &Location) -> Result<Value> {
    ensure_first_layout(config, location)?;
    let (session, logon) = console()?;
    let sid = crate::host::token::user_sid()?;
    let (passive, _) = plans(config, location, &sid)?;
    let (record, lost) = journal(&sid, config, location, &passive)?;
    ensure!(lost.is_none(), "Desktop mode journal requires review.");
    ensure!(
        record.pending.is_none() && record.reviewed.is_empty() && record.choices.is_empty(),
        "Only an uninterrupted first background choice can be requested remotely."
    );
    let grant = ownership::RegistrationGrant::capture(location)?
        .context("Open Zerus on the PC and grant the desktop service ownership before selecting background mode.")?;
    let (journal, owner_epoch) = grant.incarnation();
    Ok(json!({
        "session":session,"logon":logon.to_string(),"journal":journal,"owner_epoch":owner_epoch,
        "binding":grant.refresh_binding(location)?,"record":record_id(&record)?,
        "boot":boot_id()?
    }))
}

/// The worker retains the verified submission for the lifetime of the
/// manager effects. Review values are compared only, never used as handles.
struct Signed<'a> {
    expected: &'a Value,
    check_controller: &'a dyn Fn() -> Result<()>,
    worker: Original,
    session: u32,
    logon: i64,
}
impl Admission for Signed<'_> {
    fn check(&self) -> Result<()> {
        ensure!(
            self.worker.current() && self.worker.own && console()? == (self.session, self.logon),
            "The original Windows session or mode worker changed."
        );
        (self.check_controller)()
    }
    fn consumer(&self) -> (u32, u64) {
        (self.worker.pid, self.worker.birth)
    }
    fn attached(&self) -> bool {
        false
    }
    fn session(&self) -> Result<u32> {
        self.check()?;
        Ok(self.session)
    }
    fn check_original(
        &self,
        location: &Location,
        record: &Record,
        original: Option<&instances::Running>,
        grant: Option<&ownership::RegistrationGrant>,
    ) -> Result<()> {
        let original = original.context("Original passive instance unavailable.")?;
        let (epoch, generation) = original.scope();
        let (loaded, selected) = original.refresh_images()?;
        let grant = grant.context("Original Service Grant unavailable.")?;
        let background = &self.expected["background"];
        let (journal, owner_epoch) = grant.incarnation();
        ensure!(
            loaded == selected
                && self.expected["task"]["service_epoch"] == epoch
                && self.expected["task"]["service_generation"] == generation
                && background["record"] == record_id(record)?
                && background["journal"] == journal
                && background["owner_epoch"] == owner_epoch
                && background["binding"] == grant.refresh_binding(location)?
                && background["boot"] == boot_id()?,
            "Reviewed passive service or Service Grant changed."
        );
        self.check()
    }
}

pub(super) fn scheduler(_apartment: &Apartment) -> Result<Native> {
    // SAFETY: this thread retains its COM apartment and uses the caller's
    // own credentials for the local Task Scheduler.
    let scheduler: ITaskService =
        unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }?;
    unsafe {
        scheduler.Connect(
            &VARIANT::default(),
            &VARIANT::default(),
            &VARIANT::default(),
            &VARIANT::default(),
        )
    }?;
    Ok(Native {
        folder: unsafe { scheduler.GetFolder(&BSTR::from("\\")) }?,
        scheduler,
    })
}

pub(super) fn admission<'a>(
    expected: &'a Value,
    check_controller: &'a dyn Fn() -> Result<()>,
    session: u32,
    logon: i64,
) -> Result<impl Admission + 'a> {
    Ok(Signed {
        expected,
        check_controller,
        worker: Original::open(std::process::id())?,
        session,
        logon,
    })
}

pub(in crate::desktop) fn enable(
    config: &Config,
    location: &Location,
    expected: &Value,
    request: &str,
    check_controller: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    ensure_first_layout(config, location)?;
    let (session, logon) = console()?;
    ensure!(
        expected["background"]["session"] == session
            && expected["background"]["logon"].as_str() == Some(logon.to_string().as_str()),
        "Interactive session changed."
    );
    let admission = admission(expected, check_controller, session, logon)?;
    admission.check()?;
    let sid = crate::host::token::user_sid()?;
    let (passive, background) = plans(config, location, &sid)?;
    {
        let _lock = Lock::acquire(&sid)?;
        admission.check()?;
        let record = load(location, &passive)?;
        ensure!(
            record
                .first_lost(read_anchor(config, location, &passive)?.as_deref())
                .is_none()
                && refresh::lost(config, location, &passive, &record)?.is_none()
                && expected["background"]["record"] == record_id(&record)?,
            "Desktop mode history changed. Inspect the original choice."
        );
        let apartment = Apartment::new()?;
        let mut native = scheduler(&apartment)?;
        let scheduler = native.scheduler.clone();
        let reply = effect(
            Runtime {
                config,
                location,
                native: &mut native,
                scheduler: &scheduler,
                admission: &admission,
                passive: &passive,
                background: &background,
            },
            Mode::Background,
            None,
            Some(&policy::mode::first::First {
                request: request.into(),
            }),
        )?;
        ensure!(
            reply["request_id"] == request
                && reply["pending"].is_null()
                && reply["changed"] == true
                && reply["running_mode"] == "background",
            "Background change unconfirmed. Inspect the original mode-result."
        );
    }
    result(config, location, request)
}

/// A signed first grant must name the same live Task Scheduler instance
/// as the service accepting it. Run on the connection thread, never the actor.
pub(in crate::desktop) fn first_instance(
    config: &Config,
    location: &Location,
    task: &Value,
) -> Result<Value> {
    let (session, logon) = console()?;
    let sid = crate::host::token::user_sid()?;
    let (plan, background) = plans(config, location, &sid)?;
    let _lock = Lock::acquire(&sid)?;
    let record = load(location, &plan)?;
    ensure!(
        record.pending.is_none()
            && record.reviewed.is_empty()
            && record.choices.is_empty()
            && record.first_choices.is_empty()
            && record
                .first_lost(read_anchor(config, location, &plan)?.as_deref())
                .is_none()
            && refresh::lost(config, location, &plan, &record)?.is_none(),
        "Only an uninterrupted initial registration can grant access remotely."
    );
    let apartment = Apartment::new()?;
    let mut native = scheduler(&apartment)?;
    ensure!(
        selected(&mut native, &plan, &background)? == Mode::Passive,
        "Expected the registered passive service."
    );
    let until = Instant::now() + std::time::Duration::from_secs(5);
    let running =
        instances::original_in_session(&native, location, &plan, &wanted(&plan)?, until, session)?
            .context("The original passive task is unavailable.")?;
    let (loaded, selected) = running.refresh_images()?;
    let (epoch, generation) = running.scope();
    ensure!(
        loaded == selected
            && task["service_epoch"] == epoch
            && task["service_generation"] == generation
            && console()? == (session, logon)
            && Instant::now() < until,
        "Passive service or sign-in changed."
    );
    Ok(json!({"instance":running.observation(),"registration":record_id(&record)?}))
}
