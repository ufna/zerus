//! Per-computer preview switch for Google Antigravity (`agy`).
//!
//! Off by default: while inactive, Antigravity entry points stay hidden and
//! launches refuse before touching worktrees, panes, or hooks. Existing
//! archived or saved sessions remain inspectable read-only.
use crate::cli::Result;
use crate::config::Config;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const DIR: &str = "agy";
const PREVIEW: &str = "preview";

pub(crate) const INACTIVE_CODE: &str = "agy_preview_inactive";
pub(crate) const INACTIVE_MESSAGE: &str =
    "Google Antigravity preview is off on this computer. Turn it on in Settings > Antigravity or run: hgs preview agy on";

fn preview_file(state: &Path) -> PathBuf {
    state.join(DIR).join(PREVIEW)
}

/// Whether the person turned the Antigravity preview on for this computer.
pub(crate) fn enabled(state: &Path) -> bool {
    preview_file(state).is_file()
}

fn words(args: &[String]) -> Vec<&str> {
    args.iter()
        .map(String::as_str)
        .filter(|word| *word != "--json")
        .collect()
}

/// Whether `args` after `hgs preview` would change the preview state.
pub(crate) fn mutation(args: &[String]) -> bool {
    matches!(words(args).as_slice(), ["agy", "on" | "off", ..])
}

fn turn_on(state: &Path) -> std::io::Result<()> {
    crate::platform::private_dir(&state.join(DIR))?;
    std::fs::write(preview_file(state), b"on\n")
}

fn turn_off(state: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(preview_file(state)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let _ = std::fs::remove_dir(state.join(DIR));
    Ok(())
}

fn shown(state: &Path) -> Value {
    json!({
        "ok": true,
        "preview": if enabled(state) { "on" } else { "off" },
    })
}

fn refusal(code: &str, message: &str) -> (Value, i32) {
    (
        json!({
            "ok": false,
            "error": { "code": code, "message": message },
        }),
        1,
    )
}

fn handle(state: &Path, args: &[String], dry: bool, from_agent: bool) -> (Value, i32) {
    let words = words(args);
    let action = match words.as_slice() {
        ["agy"] => "status",
        ["agy", action] => *action,
        _ => return refusal("invalid_usage", "Usage: hgs preview agy on|off|status"),
    };
    if action == "status" {
        return (shown(state), 0);
    }
    if !matches!(action, "on" | "off") {
        return refusal("invalid_usage", "Usage: hgs preview agy on|off|status");
    }
    if dry {
        return refusal(
            "not_allowed",
            "A dry run cannot change the Antigravity preview.",
        );
    }
    if from_agent {
        return refusal(
            "not_allowed",
            "An agent session cannot change the Antigravity preview.",
        );
    }
    match action {
        "on" => match turn_on(state) {
            Ok(()) => (shown(state), 0),
            Err(_) => refusal("invalid_state", "Cannot turn the Antigravity preview on."),
        },
        "off" => match turn_off(state) {
            Ok(()) => (shown(state), 0),
            Err(_) => refusal("invalid_state", "Cannot turn the Antigravity preview off."),
        },
        _ => unreachable!(),
    }
}

fn caller_is_agent(args: &[String]) -> bool {
    if crate::cli::agent_caller() {
        return true;
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if mutation(args) && crate::tasks::person::check().is_err() {
        return true;
    }
    let _ = args;
    false
}

pub(crate) fn dispatch(config: &Config, args: &[String], dry: bool) -> Result<i32> {
    let from_agent = caller_is_agent(args);
    let (reply, exit) = handle(&config.state, args, dry, from_agent);
    println!("{reply}");
    Ok(exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_toggles_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path();
        assert!(!enabled(state));
        let (reply, exit) = handle(state, &["agy".into(), "status".into()], false, false);
        assert_eq!(exit, 0);
        assert_eq!(reply, json!({"ok": true, "preview": "off"}));
        assert!(!state.join(DIR).exists());

        let (reply, exit) = handle(
            state,
            &["agy".into(), "on".into(), "--json".into()],
            false,
            false,
        );
        assert_eq!(exit, 0);
        assert_eq!(reply, json!({"ok": true, "preview": "on"}));
        assert!(enabled(state));

        let (reply, exit) = handle(state, &["agy".into(), "status".into()], false, false);
        assert_eq!(exit, 0);
        assert_eq!(reply, json!({"ok": true, "preview": "on"}));

        let (reply, exit) = handle(state, &["agy".into(), "off".into()], false, false);
        assert_eq!(exit, 0);
        assert_eq!(reply, json!({"ok": true, "preview": "off"}));
        assert!(!enabled(state));
        assert!(!state.join(DIR).exists());
    }

    #[test]
    fn refuses_dry_run_and_agent_caller_on_mutations() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path();

        let (reply, exit) = handle(state, &["agy".into(), "on".into()], true, false);
        assert_eq!(exit, 1);
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["code"], "not_allowed");
        assert!(!enabled(state));

        let (reply, exit) = handle(state, &["agy".into(), "on".into()], false, true);
        assert_eq!(exit, 1);
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["code"], "not_allowed");
        assert!(!enabled(state));

        // Read-only status still succeeds for dry-run and agent callers.
        let (reply, exit) = handle(state, &["agy".into(), "status".into()], true, true);
        assert_eq!(exit, 0);
        assert_eq!(reply, json!({"ok": true, "preview": "off"}));
    }

    #[test]
    fn rejects_invalid_usage() {
        let tmp = tempfile::tempdir().unwrap();
        let (reply, exit) = handle(tmp.path(), &["unknown".into()], false, false);
        assert_eq!(exit, 1);
        assert_eq!(reply["error"]["code"], "invalid_usage");
    }
}
