//! A held reply belongs to one accepted snapshot. Compare only after native
//! selection, then ask for consent to settle that one reply exactly once.
use super::{snapshot, Entry, Receipt, Recipient, Reply, Result, Review, Target};
use crate::native_text::render;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zerus_client_core::text;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase", try_from = "String")]
pub(super) enum Comparison {
    Waiting,
    Held,
    Matched,
    Changed,
    Skipped,
}

// Do not accept the externally tagged object form of a unit variant.
impl TryFrom<String> for Comparison {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self> {
        match value.as_str() {
            "waiting" => Ok(Self::Waiting),
            "held" => Ok(Self::Held),
            "matched" => Ok(Self::Matched),
            "changed" => Ok(Self::Changed),
            "skipped" => Ok(Self::Skipped),
            _ => Err("invalid comparison"),
        }
    }
}

impl Entry {
    pub(super) fn valid_comparison(&self) -> bool {
        if self.compare && !self.snapshot
            || !self.compare && self.pending.as_ref().is_some_and(|p| p.compare.is_some())
        {
            return false;
        }
        let Some(last) = &self.last else {
            return true;
        };
        // Receipt::valid requires both fields and an accepted text snapshot.
        let Some(comparison) = &last.comparison else {
            return true;
        };
        self.compare
            && match comparison {
                Comparison::Waiting | Comparison::Held => {
                    self.pending.is_none() && self.reply_code.is_none()
                }
                Comparison::Changed => self.reply_code.is_none(),
                Comparison::Matched => self.reply_code == last.compare,
                Comparison::Skipped => self.reply_code.is_some() && self.reply_code != last.compare,
            }
    }

    pub(super) fn comparison_note(&self) -> Option<String> {
        let code = self.pending.as_ref()?.compare?;
        Some(render(&text!(
            "Reply code %1 requires a matching file before the extension can receive it.",
            code.to_string()
        )))
    }

    pub(super) fn comparison_receipt(&self, token: &str, state: Comparison) -> Result<&Receipt> {
        self.last
            .as_ref()
            .filter(|last| {
                last.token == token
                    && last.comparison == Some(state)
                    && self.pending.is_none()
                    && !self.admitted
                    && !matches!(self.status.as_str(), "fault" | "paused")
            })
            .ok_or("stale")
    }

    pub(super) fn receipt_recipient(&self, original: &Receipt) -> Result<&Target> {
        match original.recipient {
            Some(Recipient::Secondary) => self.secondary_target().ok_or("stale"),
            _ => Ok(&self.target),
        }
    }

    // A timer can advance the pin while either dialog is open. The
    // installation check in refresh alone does not bind the last receipt.
    pub(super) fn refresh_comparison<'a>(
        &self,
        list: &'a Reply,
        original: &Receipt,
    ) -> Result<&'a Entry> {
        let fresh = self.refresh(list)?;
        let last =
            fresh.comparison_receipt(&original.token, original.comparison.ok_or("stale")?)?;
        if last.recipient != original.recipient
            || last.compare != original.compare
            || last.snapshot_sha256 != original.snapshot_sha256
        {
            return Err("stale");
        }
        Ok(fresh)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Check<'a> {
    pub(super) matches: bool,
    recipient: &'a Target,
    digest: &'a str,
}

impl Check<'_> {
    pub(super) fn body(&self, entry: &Entry) -> String {
        let (result, effect) = if self.matches {
            (
                text!("The selected file matches the sent copy."),
                text!(
                    "The extension will receive the reply once. The selected file stays private."
                ),
            )
        } else {
            (
                text!("The selected file differs from the sent copy."),
                text!("The extension will learn only that the files differ. It will never receive this reply. Cancel to choose another file."),
            )
        };
        [
            render(&result),
            String::new(),
            format!("{}: {}", render(&text!("Package")), entry.id),
            format!("{}: {}", render(&text!("Recipient")), self.recipient.name),
            format!("{}: {}", render(&text!("Run ID")), self.recipient.run_id),
            format!("{} (SHA-256): {}", render(&text!("Sent copy")), self.digest),
            String::new(),
            render(&effect),
        ]
        .join("\n")
    }
}

pub(super) fn execute(
    entry: &Entry,
    token: &str,
    mut exchange: impl FnMut(Value) -> Result<Reply>,
    pick: impl FnOnce() -> Result<snapshot::Selection>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    let last = entry.comparison_receipt(token, Comparison::Held)?;
    let digest = last.snapshot_sha256.as_deref().ok_or("stale")?;
    let selected = pick()?;
    let list = exchange(json!({"op":"list"}))?;
    let current = entry.refresh_comparison(&list, last)?;
    let check = Check {
        matches: selected.matches(digest),
        recipient: current.receipt_recipient(last)?,
        digest,
    };
    if !confirm(current, Review::Compare(check))? {
        return Err("cancelled");
    }

    // Neither the renderer nor this dialog supplies a verdict. The CLI
    // verifies the accepted message and hashes the rechecked bytes itself.
    let latest = exchange(json!({"op":"list"}))?;
    let same = current.refresh_comparison(&latest, last)?;
    let sample = selected.recheck()?;
    exchange(json!({"op":"compare","pin":same.pin,"token":token,"sample":sample}))
}
