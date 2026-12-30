//! A signed start is limited to the existing, idle passive registration.
//! Never launch a replacement process or choose a session supplied by SSH.
use super::{native, registration, Config, Location};
use anyhow::{ensure, Result};
use serde_json::{json, Value};

pub(in crate::desktop) fn interactive_session() -> Result<u32> {
    Ok(native::start::console()?.0)
}

pub(in crate::desktop) fn start_scope(config: &Config, location: &Location) -> Result<Value> {
    let (session, logon) = native::start::console()?;
    let plan = registration::windows_plan(config, location)?;
    let history = native::mode::pending_status(config, location, &plan)?;
    ensure!(
        history["pending_transition"].is_null()
            && history["first_choice_lost"].is_null()
            && history["activation_automatic_blocked"] == false,
        "An interrupted Windows service change needs review before start."
    );
    // A numeric session ID can be reused after logoff.
    Ok(
        json!({"session":session,"logon":logon.to_string(),"boot":native::mode::boot_id()?,
        "completed":history["completed_request_id"],"cancelled":history["cancelled_request_id"]}),
    )
}

pub(in crate::desktop) fn start_registered(
    config: &Config,
    location: &Location,
    expected: &Value,
    recheck: impl Fn() -> Result<()>,
) -> Result<Value> {
    let sid = crate::host::token::user_sid()?;
    let plan = registration::windows_plan(config, location)?;
    let verify = || {
        ensure!(
            &start_scope(config, location)? == expected,
            "The reviewed Windows sign-in or service history changed."
        );
        recheck()
    };
    verify()?;
    native::start::run(location, &plan, &sid, interactive_session()?, verify)
}

pub(in crate::desktop) fn check_console(scope: &Value) -> Result<()> {
    let (session, logon) = native::start::console()?;
    ensure!(
        scope["session"] == session
            && scope["logon"].as_str() == Some(logon.to_string().as_str())
            && scope["boot"] == native::mode::boot_id()?,
        "The reviewed sign-in changed."
    );
    Ok(())
}
