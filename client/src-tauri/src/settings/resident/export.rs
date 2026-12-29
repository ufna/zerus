//! Save only an already matched copy. Native code chooses and pins the
//! folder. Only the installed helper can verify the receipt and write it.
use super::{Comparison, Entry, Reply, Result, Review, Target, UNAVAILABLE};
use crate::native_text::render;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri_plugin_dialog::DialogExt;
use zerus_client_core::{actions::Exit, send::snapshot::destination, text};

pub(super) fn pick_folder(app: &tauri::AppHandle) -> Result<PathBuf> {
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    app.dialog()
        .file()
        .set_title(render(&text!("Choose a folder for the matching copy")))
        .set_parent(&window)
        .blocking_pick_folder()
        .ok_or("cancelled")?
        .into_path()
        .map_err(|_| "destination")
}

// A failure after publication (including the response size limit) cannot
// establish that the file was never created. Only accept explicit refusals.
pub(super) fn failure(exit: Exit) -> &'static str {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Refusal {
        api_version: u8,
        error: String,
    }

    let Exit::Code {
        code: 1,
        stdout,
        stderr,
    } = exit
    else {
        return "unknown";
    };
    if !stdout.is_empty() || !stderr.trim_start().starts_with('{') {
        return "unknown";
    }
    let Ok(Refusal {
        api_version: 1,
        error,
    }) = serde_json::from_str(&stderr)
    else {
        return "unknown";
    };
    match error.as_str() {
        "exists" => "exists",
        "destination" => "destination",
        "receipt" => "receipt",
        "busy" => "busy",
        "stale" | "target" | "pending" | "review" | "command" | "revoked" | "paused" => "stale",
        "input" | "invalid" => "invalid",
        _ => "unknown",
    }
}

#[derive(Clone, Copy)]
pub(super) struct CopyReview<'a> {
    pub(super) recipient: &'a Target,
    pub(super) digest: &'a str,
    pub(super) destination: &'a str,
}

impl CopyReview<'_> {
    pub(super) fn body(&self, entry: &Entry) -> String {
        [
            render(&text!("Destination file")),
            self.destination.to_owned(),
            String::new(),
            format!("{}: {}", render(&text!("Recipient")), self.recipient.name),
            format!("{}: {}", render(&text!("Package")), entry.id),
            format!("SHA-256: {}", entry.sha256),
            format!("{} (SHA-256): {}", render(&text!("Sent copy")), self.digest),
            String::new(),
            format!(
                "{}: {}",
                render(&text!("Session ID")),
                self.recipient.session_id
            ),
            format!("{}: {}", render(&text!("Run ID")), self.recipient.run_id),
            format!(
                "{}: {}",
                render(&text!("Conversation")),
                self.recipient.conversation_id
            ),
        ]
        .join("\n")
    }
}

pub(super) fn execute(
    entry: &Entry,
    token: &str,
    mut exchange: impl FnMut(Value) -> Result<Reply>,
    pick_folder: impl FnOnce() -> Result<PathBuf>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    let last = entry.comparison_receipt(token, Comparison::Matched)?;
    let digest = last.snapshot_sha256.as_deref().ok_or("stale")?;
    let path = pick_folder()?;
    // Keep the original inode alive until the helper settles, including
    // across the final list read. The child receives only its identity.
    let (folder, _guard) = destination::pin(&path).ok_or("destination")?;
    let file = path.join(destination::filename(digest));
    let list = exchange(json!({"op":"list"}))?;
    let current = entry.refresh_comparison(&list, last)?;
    let copy = CopyReview {
        recipient: current.receipt_recipient(last)?,
        digest,
        destination: file.to_str().ok_or("destination")?,
    };
    if !confirm(current, Review::Export(copy))? {
        return Err("cancelled");
    }

    let latest = exchange(json!({"op":"list"}))?;
    let same = current.refresh_comparison(&latest, last)?;
    folder.reopen().ok_or("destination")?;
    exchange(json!({
        "op":"export","pin":same.pin,"token":token,"sha256":digest,"folder":folder
    }))
}
