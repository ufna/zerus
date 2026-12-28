use super::*;

pub(super) const TOO_LARGE: &str =
    "Collection not sent. Send fewer messages and keep attachments under 20 MiB in total.";
const UNCONFIRMED: &str =
    "Could not confirm the Telegram collection card. Use /send or /cancel in the chat.";

impl Batch {
    fn view(&self, at: i64) -> Card {
        let mut lines = Vec::new();
        let mut buttons = Vec::new();
        let button = |label, verb| (label, format!("z1:{}:{verb}", self.id));
        let cancel = button(render(&text!("Cancel")), "cancel");
        match self.phase {
            Phase::Overflow(_) => {
                return Card {
                    link: None,
                    reply_to: Some(self.anchor),
                    text: ResultKind::TooLarge.label(None),
                    buttons: vec![],
                }
            }
            Phase::Ready => {
                lines.push(if self.waiting_run.is_some() {
                    render(&text!("⏳ Queued. Zerus will send this when the agent accepts the previous message."))
                } else if self.unavailable {
                    render(&text!("Waiting for the session…"))
                } else {
                    render(&text!("Preparing your message…"))
                });
                buttons.push(vec![cancel]);
            }
            Phase::Retry => {
                lines.push(render(&text!("Download failed. Nothing was sent.")));
                buttons.push(vec![
                    button(render(&text!("Retry download")), "retry"),
                    cancel,
                ]);
            }
            Phase::Timed(_) | Phase::Held => {
                lines.push(render(&text!("Collecting for one message")));
                if self.count == 0 {
                    lines.push(render(&text!("Add messages, photos or voice notes.")));
                }
                let mut row = Vec::new();
                if self.count > 0 {
                    row.push(button(render(&text!("Send now")), "send"))
                }
                if matches!(self.phase, Phase::Timed(_)) {
                    row.push(button(render(&text!("Add more")), "hold"));
                }
                if !row.is_empty() {
                    buttons.push(row)
                }
                buttons.push(vec![cancel]);
            }
        }
        let messages = self
            .count
            .saturating_sub(self.photos + self.files + self.voices);
        let mut counts = Vec::new();
        if self.photos > 0 {
            counts.push(render(&text!("Photos: %1", self.photos as i64)));
        }
        if self.files > 0 {
            counts.push(render(&text!("Files: %1", self.files as i64)));
        }
        if messages > 0 {
            counts.push(render(&text!("Messages: %1", messages as i64)));
        }
        if self.voices > 0 {
            counts.push(render(&text!("Voice notes: %1", self.voices as i64)));
        }
        if !counts.is_empty() {
            lines.push(counts.join(", "));
        }
        match self.phase {
            Phase::Timed(deadline) => {
                let left = (deadline.saturating_sub(at).saturating_add(999) / 1000).max(1);
                lines.push(render(&text!(
                    "Sending in %1 s. New messages restart the timer.",
                    left
                )));
            }
            Phase::Held if self.count > 0 => {
                lines.push(render(&text!("Auto-send paused. Tap Send now when ready.")))
            }
            _ => {}
        }
        Card {
            link: None,
            reply_to: (self.anchor > 0).then_some(self.anchor),
            text: lines.join("\n"),
            buttons,
        }
    }
}

impl ResultKind {
    fn label(self, refusal: Option<Refusal>) -> String {
        match self {
            Self::Accepted => render(&text!("✓ Zerus accepted your message.")),
            Self::Cancelled => render(&text!("Collection cancelled.")),
            Self::RunChanged => render(&text!("Session restarted. The queued message was not sent. Please send it again.")),
            Self::Refused => refusal.unwrap_or(Refusal::Other).label(),
            Self::Unknown => render(&text!("Delivery is uncertain. Check both chats before resending.")),
            Self::TooLarge => render(&text!("Collection not sent. Send fewer messages and keep attachments under 20 MiB in total.")),
            Self::Voice => render(&text!("Voice note unavailable. Nothing was sent. Check voice settings in Zerus.")),
        }
    }
}

impl<A: Adapter, H: Sessions> Worker<A, H> {
    pub(in crate::messaging) fn clear_cards(&self, link: &Binding) {
        if let Some(api) = self.api.as_ref() {
            for id in link.batches.iter().filter_map(|b| b.card) {
                if self.activation.check().is_err() {
                    break;
                }
                let _ = api.delete_card(link.chat.id, id);
            }
        }
    }

    // Only the initial post has an unknown-message-ID window. Reserve it
    // before contacting Telegram. All later updates target that exact card.
    pub(in crate::messaging) fn refresh_cards(&mut self, can_expire: bool) -> Result<()> {
        let at = now();
        let mut changed = false;
        for link in &mut self.store.links {
            let previous = link.batches.len();
            link.batches
                .retain(|b| !matches!(b.phase,Phase::Overflow(t) if at>=t));
            changed |= link.batches.len() != previous;
            for b in &mut link.batches {
                if b.card.is_none() && b.attempted && matches!(b.phase, Phase::Timed(_)) {
                    // A crash between publishing a card and recording its ID
                    // must not submit unseen content or duplicate the post.
                    b.phase = Phase::Held;
                    link.problem = Some(UNCONFIRMED);
                    changed = true;
                }
                if can_expire && b.card.is_some() && matches!(b.phase,Phase::Timed(t) if t<=at) {
                    b.phase = Phase::Ready;
                    b.next_edit = 0;
                    changed = true;
                }
            }
        }
        if changed {
            self.persist()?
        }
        let mut edits = 0;
        for i in 0..self.store.links.len() {
            let chat = self.store.links[i].chat.id;
            for j in 0..self.store.links[i].batches.len() {
                let visit = self.store.links[i].id.link(None);
                let b = &mut self.store.links[i].batches[j];
                if b.next_edit > at {
                    continue;
                }
                let id = b.card;
                if id.is_none() && b.attempted {
                    continue;
                }
                let mut card = b.view(at);
                card.link = visit;
                if b.shown.as_ref() == Some(&card) {
                    continue;
                }
                if id.is_none() {
                    b.attempted = true;
                    self.persist()?;
                }
                self.activation.check()?;
                let result = self.api.as_ref().ok_or(LOCKED)?.card(chat, id, &card);
                self.activation.check()?;
                let link = &mut self.store.links[i];
                let b = &mut link.batches[j];
                b.next_edit = now()
                    + match b.phase {
                        Phase::Timed(t) if t.saturating_sub(at) > 6000 => 3000,
                        _ => 1500,
                    };
                match result {
                    Ok(card_id) => {
                        b.card = Some(card_id);
                        b.shown = Some(card);
                        if id.is_none() {
                            if matches!(b.phase, Phase::Timed(_)) {
                                b.reset();
                            }
                            self.persist()?
                        }
                    }
                    Err(PostFailure::Rejected(_, seconds)) => {
                        b.next_edit = now().saturating_add(seconds.max(2).saturating_mul(1000));
                        if id.is_none() {
                            b.attempted = false;
                            link.problem = Some(UNCONFIRMED);
                            self.persist()?
                        }
                    }
                    Err(PostFailure::Unknown(_)) => {
                        b.next_edit = now() + 5000;
                        if id.is_none() {
                            link.problem = Some(UNCONFIRMED);
                        }
                    }
                }
                edits += 1;
                if edits >= 4 {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    // A positive receipt is only produced after the native send succeeds.
    // Keep failures visible and remove short-lived confirmations quietly.
    pub(in crate::messaging) fn finish_cards(&mut self) -> Result<()> {
        for _ in 0..4 {
            let at = now();
            let Some(i) = self
                .store
                .receipts
                .iter()
                .position(|r| r.retry_at <= at && r.delete_at.is_none_or(|t| t <= at))
            else {
                break;
            };
            let mut r = self.store.receipts.remove(i).ok_or(STATE)?;
            self.activation.check()?;
            let api = self.api.as_ref().ok_or(LOCKED)?;
            let cleanup = matches!(r.result, ResultKind::Accepted | ResultKind::Cancelled);
            if r.delete_at.is_some() {
                if api.delete_card(r.chat, r.card).is_err() && r.attempts < 2 {
                    r.attempts += 1;
                    r.delete_at = Some(at + 10000);
                    self.store.receipts.push_back(r);
                }
            } else {
                let card = Card {
                    link: self
                        .store
                        .links
                        .iter()
                        .find(|l| l.chat.id == r.chat && Some(&l.key) == r.binding.as_ref())
                        .and_then(|l| l.id.link(None)),
                    reply_to: None,
                    text: r.result.label(r.refusal),
                    buttons: vec![],
                };
                if let Err(failure) = api.card(r.chat, Some(r.card), &card) {
                    let delay = match failure {
                        PostFailure::Rejected(_, delay) => delay.max(2),
                        PostFailure::Unknown(_) => 5,
                    };
                    r.retry_at = now().saturating_add(delay.saturating_mul(1000));
                    if r.attempts < 2 {
                        r.attempts += 1;
                        self.store.receipts.push_back(r);
                        self.persist()?;
                        continue;
                    }
                }
                if cleanup {
                    r.delete_at = Some(now() + 4500);
                    r.attempts = 0;
                    self.store.receipts.push_back(r);
                }
            }
            self.persist()?;
        }
        Ok(())
    }
}
