//! Per-computer preview switch for Google Antigravity (`agy`).
//!
//! Calls `hgs preview agy status|on|off --json` with fixed arguments (no
//! renderer-supplied argv) and refreshes the accounts cache after a toggle so
//! entry points appear or disappear without restarting Zerus.
use crate::screens::Screens;
use serde_json::Value;
use std::time::Duration;
use tauri::State;
use zerus_client_core::{run_limited, Exit, Invocation};

fn args(action: &'static str) -> &'static [&'static str] {
    match action {
        "on" => &["preview", "agy", "on", "--json"],
        "off" => &["preview", "agy", "off", "--json"],
        _ => &["preview", "agy", "status", "--json"],
    }
}

fn decode_reply(code: i32, stdout: &[u8], stderr: &[u8]) -> Result<Value, String> {
    if let Ok(reply) = serde_json::from_slice::<Value>(stdout) {
        if reply.get("ok").and_then(Value::as_bool) == Some(false) {
            let refusal = reply["error"]["code"].as_str().unwrap_or_default();
            let message = reply["error"]["message"].as_str().unwrap_or_default();
            return Err(if message.is_empty() {
                format!("hgs refused: {refusal}")
            } else {
                format!("{refusal}: {message}")
            });
        }
    }
    if code != 0 {
        let text = String::from_utf8_lossy(stderr);
        let text = text.trim();
        return Err(if text.is_empty() {
            "hgs refused the preview request".into()
        } else {
            text.to_owned()
        });
    }
    serde_json::from_slice(stdout).map_err(|error| error.to_string())
}

fn preview_shape(reply: &Value, expected: Option<bool>) -> Result<Value, String> {
    let preview = reply.get("preview").and_then(Value::as_str);
    let ok = reply.get("ok").and_then(Value::as_bool) == Some(true);
    let matches_expected = match expected {
        Some(true) => preview == Some("on"),
        Some(false) => preview == Some("off"),
        None => matches!(preview, Some("on" | "off")),
    };
    if !ok || !matches_expected {
        return Err("The Antigravity preview answer had an unexpected shape.".into());
    }
    Ok(reply.clone())
}

async fn run_preview(action: &'static str) -> Result<Value, String> {
    let invocation = Invocation {
        args: args(action).iter().map(|s| (*s).to_owned()).collect(),
        stdin: None,
        timeout: Duration::from_secs(15),
        request_id: None,
    };
    let hgs = zerus_client_core::default_hgs();
    let exit = tauri::async_runtime::spawn_blocking(move || {
        run_limited(&hgs, &invocation, &[], zerus_client_core::reads::READ_LIMIT)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|too_large| format!("hgs answer passed {} bytes", too_large.cap))?;
    let (code, stdout, stderr) = match exit {
        Exit::Code {
            code,
            stdout,
            stderr,
        } => (code, stdout, stderr),
        Exit::Abnormal { stderr } => (1, Vec::new(), stderr),
        Exit::TimedOut => return Err("hgs did not answer in time".into()),
        Exit::StartFailed(message) => return Err(format!("hgs did not start: {message}")),
        Exit::WriteFailed => return Err("hgs did not take the request".into()),
    };
    decode_reply(code, &stdout, stderr.as_bytes())
}

#[tauri::command]
pub async fn agy_preview_status() -> Result<Value, String> {
    let reply = run_preview("status").await?;
    preview_shape(&reply, None)
}

#[tauri::command]
pub async fn agy_preview_set(
    on: bool,
    screens: State<'_, Screens>,
) -> Result<Value, String> {
    let reply = run_preview(if on { "on" } else { "off" }).await?;
    let verified = preview_shape(&reply, Some(on))?;
    let screens = screens.inner().clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = screens.accounts(true);
    })
    .await;
    Ok(verified)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shape_and_refusal_decoding_are_strict() {
        let on = json!({"ok": true, "preview": "on"});
        assert!(preview_shape(&on, Some(true)).is_ok());
        assert!(preview_shape(&on, Some(false)).is_err());
        assert!(preview_shape(&on, None).is_ok());

        let refused = br#"{"ok":false,"error":{"code":"not_allowed","message":"denied"}}"#;
        let err = decode_reply(1, refused, b"").unwrap_err();
        assert_eq!(err, "not_allowed: denied");
    }
}
