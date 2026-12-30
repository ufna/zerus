//! Voice uses this composer's current authoritative target and local-row owner.
//! Recording locks edits and text sends, without persisting any recording flag.
use super::send::SendReply;
use super::{delivery_result, Composers, DeliveryResult, DeliveryWatch};
use zerus_client_core::attachments::{self, Draft};
use zerus_client_core::voice_composer::{Composed, Target};

// An empty editor preserves the standalone voice route. Moving the caret
// never invalidates a countdown, changing the text or files does.
fn editor_revision(c: &super::Composer) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    if c.draft.text.is_empty() && c.draft.attachments.is_empty() {
        return None;
    }
    let mut stamp = std::collections::hash_map::DefaultHasher::new();
    (c.handle, c.text_epoch, c.attachments_rev, &c.draft.text).hash(&mut stamp);
    Some(stamp.finish())
}

fn compose(mut draft: Draft, message: Composed) -> Result<Draft, String> {
    if message.recordings.is_empty() {
        return Err("The voice recording is invalid.".into());
    }
    for (index, (file, transcript)) in message.recordings.into_iter().enumerate() {
        if transcript.trim().is_empty() {
            return Err("The voice recording is invalid.".into());
        }
        if !draft.text.is_empty() {
            draft.text.push_str("\n\n");
        }
        let label = if file.mime == "video/mp4" {
            "Video"
        } else {
            "Voice"
        };
        draft
            .text
            .push_str(&format!("{label} {}\n{}", index + 1, transcript));
        draft.attachments.push(file);
    }
    if draft.text.len() > super::MAX_TEXT_BYTES {
        return Err("Message exceeds 64 KiB.".into());
    }
    if draft.attachments.len() > attachments::MAX_ATTACHMENTS {
        return Err(attachments::ATTACHMENT_LIMIT_MESSAGE.into());
    }
    if draft
        .attachments
        .iter()
        .map(|file| file.bytes.len())
        .sum::<usize>()
        > attachments::MAX_TOTAL_BYTES
        || draft
            .attachments
            .iter()
            .any(|file| file.bytes.len() > attachments::MAX_ATTACHMENT_BYTES)
    {
        return Err("Attachments: 10 MiB per file, 20 MiB per message.".into());
    }
    Ok(draft)
}

/// A live host must explicitly support the pre-conversation voice contract.
/// Reuse the text composer's exact first-input checks after every reconnect.
pub(super) fn first_ready(ctx: &super::send::Context, composer: &super::Composer) -> bool {
    let Some(details) = ctx.details.as_deref() else {
        return false;
    };
    ctx.row.agent == "codex"
        && details["first_voice_can_send"] == true
        && ctx.session.subagent.is_none()
        && !composer.uncertain
        && composer.handed.is_none()
        && ctx.session.name == ctx.row.name
        && ctx
            .session
            .session_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && details["session_id"] == id)
        && super::send::first_input_details(&ctx.row, details)
}

impl Composers {
    pub(crate) fn voice_target(&self, handle: u64) -> Option<Target> {
        let hub = self.lock();
        self.voice_target_in(&hub, &self.context(&hub)?, handle)
    }

    /// The original session is still selected under the hub lock. Capture
    /// its handle, identity and draft revision before switching the view.
    pub(crate) fn voice_departing(&self, handle: u64, next: &super::SessionRef) -> Option<Target> {
        let mut hub = self.lock();
        let old = hub.open.as_ref()?;
        if super::same_session(old, next)
            || (old.computer == next.computer && old.key == next.key)
            || old.subagent.is_some()
            || old.archived()
        {
            return None;
        }
        let ctx = self.context(&hub)?;
        let target = self.voice_target_in(&hub, &ctx, handle)?;
        hub.composers.get_mut(&ctx.key)?.voice_departure = Some((target.clone(), ctx.session));
        Some(target)
    }

    fn voice_target_in(
        &self,
        hub: &super::Hub,
        ctx: &super::send::Context,
        handle: u64,
    ) -> Option<Target> {
        let input_visible = self.input_visible_for(hub, ctx);
        let composer = hub.composers.get(&ctx.key).filter(|c| c.handle == handle)?;
        let unsupported = cfg!(windows)
            && ctx.session.computer.is_empty()
            && !matches!(ctx.row.agent.as_str(), "codex" | "claude" | "kimi");
        let reason = if unsupported {
            "Voice messages are available for local Codex, Claude and Kimi sessions.".into()
        } else {
            ctx.reason().unwrap_or_default()
        };
        let details = ctx.details.as_deref().unwrap_or(&serde_json::Value::Null);
        let warning = if zerus_client_core::cache::expired(details, self.now()) {
            format!(
                "{}\n\nSend this voice message with the full conversation context?",
                zerus_client_core::cache::warning(details, self.now())
            )
        } else {
            String::new()
        };
        let (run, conversation) = (ctx.run(), ctx.conversation());
        let archived = ctx.session.archived();
        let first_message = conversation.is_empty()
            && first_ready(ctx, composer)
            && matches!(
                self.manual_send(hub, ctx, composer),
                super::outbox::ManualSend::Direct
            );
        Some(Target {
            legacy_key: super::legacy_draft_key(&ctx.session).unwrap_or_default(),
            key: ctx.key.clone(),
            host: ctx.session.computer.clone(),
            session: ctx.session.name.clone(),
            run,
            conversation,
            first_message,
            session_id: ctx.session.session_id.clone().unwrap_or_default(),
            available: ctx.online
                && !archived
                && reason.is_empty()
                && input_visible
                && composer.loaded
                && !composer.sending
                && composer.waiting.is_none()
                && !composer.renaming
                && !composer.attaching,
            reason,
            warning,
            draft_only: false,
            draft_revision: editor_revision(composer),
        })
    }

    /// Called off the UI thread after all transcripts are durably saved.
    /// Claim one normal send under the same lock as its last identity check.
    pub(crate) fn send_composed(&self, message: Composed) -> DeliveryResult {
        const CHANGED: &str = "The draft or session changed. Review the message and send again.";
        // A departure is a one-shot native binding, not permission to send
        // using another session's editor. Inspect outside the hub lock.
        let target = &message.target;
        let mut hub = self.lock();
        let departed = hub
            .composers
            .get_mut(&target.key)
            .ok_or(CHANGED)?
            .voice_departure
            .take();
        let ctx = if hub.open_key.as_ref() == Some(&target.key) {
            self.context(&hub).ok_or(CHANGED)?
        } else {
            let (saved, session) = departed.ok_or(CHANGED)?;
            if !saved.permits_send_to(target) {
                return Err(CHANGED.into());
            }
            drop(hub);
            let expected = super::Target {
                computer: target.host.clone(),
                name: target.session.clone(),
                run_id: target.run.clone(),
                conversation_id: target.conversation.clone(),
            };
            let details = (self.0.deps.inspect)(&expected, None, None).map_err(|_| CHANGED)?;
            if details["run_id"].as_str() != Some(&target.run)
                || details["conversation_id"].as_str().unwrap_or_default() != target.conversation
            {
                return Err(CHANGED.into());
            }
            hub = self.lock();
            let ctx = self
                .context_for(
                    &hub,
                    session,
                    target.key.clone(),
                    Some(std::sync::Arc::new(details)),
                )
                .ok_or(CHANGED)?;
            if ctx.row.run_id.as_deref() != Some(&target.run)
                || ctx.row.conversation_id.as_deref().unwrap_or_default() != target.conversation
                || ctx.row.name != target.session
                || (!target.session_id.is_empty()
                    && ctx.row.session_id.as_deref() != Some(&target.session_id))
            {
                return Err(CHANGED.into());
            }
            ctx
        };
        let c = hub.composers.get(&ctx.key).ok_or(CHANGED)?;
        let current = self.voice_target_in(&hub, &ctx, c.handle).ok_or(CHANGED)?;
        if hub.closed
            || !current.permits_send_to(target)
            || c.busy()
            || c.uncertain
            || c.checkpoint.is_some()
            || c.handed.is_some()
            || c.storage_error.is_some()
            || c.composed_done.is_some()
            || ctx.session.subagent.is_some()
        {
            return Err(CHANGED.into());
        }
        let (supported, reason) = super::send::attachment_support(&ctx);
        if !supported {
            return Err(reason);
        }
        let draft = compose(c.draft.clone(), message)?;
        let (handle, rev, epoch, editor) = (c.handle, c.rev, c.text_epoch, c.draft.text.clone());
        match self.offer_draft(&mut hub, handle, rev, epoch, &editor, super::outbox::DraftSource::Combined(&draft, &ctx)) {
            Ok(Some(receipt)) => {
                drop(hub);
                return match receipt.blocking_recv() {
                    Ok(SendReply::Accepted { .. }) => delivery_result(true, false, ""),
                    Ok(SendReply::Notice { text, .. }) => Err(text),
                    _ => delivery_result(false, true, ""),
                };
            }
            Err(SendReply::Notice { text, .. }) => return Err(text),
            Err(_) => return Err(CHANGED.into()),
            Ok(None) => {}
        }
        if ctx.ordinary_input_held(&hub) {
            return Err(CHANGED.into());
        }
        let mut delivery = self.delivery(
            &hub,
            &ctx,
            draft.text,
            draft.attachments,
            None,
            None,
            !current.warning.is_empty(),
        );
        delivery.verified_send = ctx.verified_send.clone();
        let (done, result) = std::sync::mpsc::channel();
        if !self.deliver(&mut hub, delivery) {
            return Err(CHANGED.into());
        }
        let c = hub
            .composers
            .get_mut(&ctx.key)
            .expect("delivery owns composer");
        c.composed_done = Some(DeliveryWatch {
            draft: c.draft.clone(),
            done,
        });
        drop(hub);
        result
            .recv_timeout(std::time::Duration::from_secs(180))
            .unwrap_or_else(|_| delivery_result(false, true, ""))
    }

    #[cfg(feature = "media")]
    pub(crate) fn voice_recording(&self, owner: &str, key: Option<&str>) {
        let mut hub = self.lock();
        let mut changed = false;
        for composer in hub.composers.values_mut() {
            let next = if Some(composer.key.as_str()) == key {
                Some(owner.to_owned())
            } else if composer.recording_owner.as_deref() == Some(owner) {
                None
            } else {
                continue;
            };
            if composer.recording_owner != next {
                composer.recording_owner = next;
                changed = true;
            }
        }
        drop(hub);
        if changed {
            self.changed();
        }
    }

    #[cfg(feature = "media")]
    pub(crate) fn voice_message(&self, key: &str, message: &serde_json::Value) {
        self.lock().local.voice_message(key, message);
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Composer, Hub};
    use super::*;

    #[test]
    fn recording_is_an_in_memory_edit_and_send_lock() {
        let mut composer = Composer::new(1, "peer\ncodex/example/review".into());
        composer.loaded = true;
        assert!(!composer.busy());
        composer.recording_owner = Some("private-voice-owner".into());
        assert!(composer.busy());
        assert!(!composer.stored().sending);
        let mut hub = Hub::default();
        hub.composers.insert(composer.key.clone(), composer);
        assert!(Composers::editable(&mut hub, 1).is_none());
        hub.composers.values_mut().next().unwrap().recording_owner = None;
        assert!(Composers::editable(&mut hub, 1).is_some());
    }
}
