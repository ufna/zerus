//! Cursor and Grok Build are one provider, but not one command-line dialect.
//! Discovery runs only bounded public version/help commands, never a prompt.
use crate::platform;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) const FALLBACK: &str = "This Cursor CLI has no verified ACP transport. Use Terminal; Activity and UI answers are unavailable.";

mod adapters;
#[cfg(test)]
pub(crate) use adapters::registered as registered_adapters;
pub(crate) use adapters::VerifiedAcp;

pub(crate) const CURSOR: &str = "native-cursor";
pub(crate) const GROK: &str = "native-grok";

pub(crate) fn program(account: &str) -> &'static str {
    adapters::program(account).unwrap_or("cursor-agent")
}

pub(crate) fn label(account: &str) -> &'static str {
    adapters::label(account).unwrap_or("Cursor CLI")
}

pub(crate) fn executable(account: &str) -> Option<PathBuf> {
    // The Cursor installer provides cursor-agent. Never run the editor or
    // an unrelated "agent" executable, or change a saved account's program.
    platform::which(adapters::program(account)?)
}

pub(crate) fn command(argv: &[String]) -> Result<std::process::Command, String> {
    let mut command = platform::agent_command(argv).map_err(|e| e.to_string())?;
    for key in [
        "CURSOR_API_KEY",
        "GROK_BUILD_API_KEY",
        "XAI_API_KEY",
        "GROK_API_KEY",
    ] {
        command.env_remove(key);
    }
    Ok(command)
}

pub(crate) fn capture_until(
    program: &str,
    args: &[&str],
    deadline: Instant,
) -> Result<String, String> {
    if Instant::now() >= deadline {
        return Err("Cursor CLI probe timed out".into());
    }
    let mut argv = vec![program.to_owned()];
    argv.extend(args.iter().map(|s| (*s).to_owned()));
    let mut command = command(&argv)?;
    let (status, out, _) =
        platform::run_bounded(&mut command, [128 * 1024, 16 * 1024], deadline, &|| false)
            .map_err(|e| format!("Cursor capability probe failed: {e:?}"))?;
    if !status.success() {
        return Err("Cursor CLI capability probe failed".into());
    }
    String::from_utf8(out).map_err(|_| "Cursor CLI returned non-UTF-8 help".into())
}

pub(crate) fn discover(program: &str) -> Result<(Option<VerifiedAcp>, String), String> {
    discover_until(program, Instant::now() + Duration::from_secs(24))
}

pub(crate) fn discover_until(
    program: &str,
    deadline: Instant,
) -> Result<(Option<VerifiedAcp>, String), String> {
    let capture = |args: &[&str]| {
        capture_until(
            program,
            args,
            deadline.min(Instant::now() + Duration::from_secs(8)),
        )
    };
    let version = capture(&["--version"])?;
    let verified = adapters::verify(&version, &capture(&["--help"])?, |args| capture(args).ok());
    Ok((verified, version.trim().into()))
}

pub(crate) fn account(id: &str, installed: bool) -> Value {
    json!({"id":id,"provider":"cursor","label":label(id),
        "home":"","native":true,"portable":false,"installed":installed,
        "launch_supported":installed,"native_login_supported":installed,
        "credential_file":false,"auth_status":"unknown","account_status":"unknown",
        "permission_mode_supported":false,"model_options":[],"windows":[],
        "reason":"Uses the CLI's native subscription sign-in. Credentials are never imported. Models appear after the native session reports them. Refresh Accounts to see usage when the CLI provides it."})
}
