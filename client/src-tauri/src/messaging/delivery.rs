use super::*;

// Deadlines persist in whole seconds. Never shorten the provider's retry interval.
pub(super) fn retry_deadline(now: chrono::DateTime<chrono::Utc>, delay: i64) -> i64 {
    now.timestamp()
        .saturating_add(delay)
        .saturating_add(i64::from(now.timestamp_subsec_nanos() != 0))
}

// Poll only after the previous batch's cursor reached durable storage. A
// request that may have crossed a process/network boundary is never replayed.
impl<A: Adapter, H: Sessions> Worker<A, H> {
    pub(super) fn tick(&mut self) -> Result<()> {
        self.activation.check()?;
        let now = chrono::Utc::now().timestamp();
        if self.store.last_update > 0
            && A::OFFSET_TTL.is_some_and(|ttl| now.saturating_sub(self.store.last_update) >= ttl)
        {
            self.store.offset = 0;
        }
        let batch = self.api.as_ref().ok_or(LOCKED)?.poll(self.store.offset)?;
        self.activation.check()?;
        let mut dirty = false;
        let mut drained = batch.len() < 20;
        let mut updates = batch.into_iter().peekable();
        while let Some(update) = updates.next() {
            if update.id < self.store.offset {
                continue;
            }
            let mut stop_after = false;
            let mut notice = None;
            let chat = match &update.event {
                Some(Event::Message { chat, .. }) => Some(*chat),
                Some(Event::Manage(c)) => Some(c.chat),
                _ => None,
            };
            if let Some(i) = chat.and_then(|chat| {
                self.store
                    .links
                    .iter()
                    .position(|l| l.chat.id == chat && !l.paused)
            }) {
                self.pin_access(i)?;
            }
            // A new private thread has no implied destination. Drop its
            // content before the owner-only menu and never download media.
            let event = match update.event {
                Some(Event::Message {
                    chat,
                    actor,
                    date,
                    russian,
                    ..
                }) if chat.private() && !self.store.links.iter().any(|l| l.chat.id == chat) => {
                    Some(Event::Menu(profile::Request {
                        actor,
                        date,
                        russian,
                        bot: None,
                        help: false,
                        unlinked: Some(chat),
                    }))
                }
                event => event,
            };
            match event {
                Some(Event::Progress(request)) => {
                    // One local transaction commits both the choice and the
                    // polling offset before Telegram sees any acknowledgement.
                    self.store.offset = update.id + 1;
                    self.store.last_update = now;
                    if !self.progress_request(request, now)? {
                        dirty = true;
                        continue;
                    }
                    dirty = false;
                    drained &= updates.peek().is_none();
                    break;
                }
                Some(Event::Menu(request)) => {
                    if let Some(role) = self.menu_role(&request, now)? {
                        // A private command never enters Activity. A lost
                        // response must not repeat after a crash.
                        self.store.offset = update.id + 1;
                        self.store.last_update = now;
                        self.persist()?;
                        dirty = false;
                        self.activation.check()?;
                        let _ = self.api.as_ref().ok_or(LOCKED)?.menu(
                            &request,
                            role,
                            &self.store.links,
                        );
                        drained &= updates.peek().is_none();
                        break;
                    }
                }
                Some(Event::PairOwner(key, owner)) => {
                    if let Some(Pending {
                        nonce,
                        pairing: Pairing::Owner { candidate, .. },
                        ..
                    }) = &mut self.pending
                    {
                        if key == *nonce && candidate.is_none() {
                            *candidate = Some(owner);
                        }
                    }
                }
                Some(Event::PairChat(key, actor, chat, forum)) => {
                    let owner = self
                        .store
                        .account
                        .as_ref()
                        .is_some_and(|a| a.owner.id == actor);
                    if let Some(p) = self.pending.as_mut().filter(|p| owner && key == p.nonce) {
                        let target = match &mut p.pairing {
                            Pairing::Group { candidate, .. } => Some((candidate, false)),
                            Pairing::Forum { candidate, .. } => Some((candidate, true)),
                            Pairing::Owner { .. } => None,
                        };
                        if let Some((candidate, wants_forum)) =
                            target.filter(|(candidate, _)| candidate.is_none())
                        {
                            if wants_forum == forum {
                                *candidate = Some(chat);
                                p.problem = None;
                            } else {
                                p.problem = Some(if wants_forum {
                                    "Choose a private Telegram group with topics enabled."
                                } else {
                                    "Choose a private Telegram group without topics."
                                });
                            }
                        }
                    }
                }
                Some(Event::SharedUser {
                    actor,
                    request,
                    person,
                }) => self.shared_user(actor, request, person),
                Some(Event::Manage(command)) => {
                    let chat = command.chat;
                    notice = self.manage(command)?.map(|value| (chat, value));
                }
                Some(Event::Control(c)) => {
                    let answer = self.control(&c)?;
                    if let Some((id, ..)) = c.callback {
                        self.store.offset = update.id + 1;
                        self.store.last_update = now;
                        self.persist()?;
                        dirty = false;
                        self.activation.check()?;
                        let _ = self.api.as_ref().ok_or(LOCKED)?.answer_button(&id, &answer);
                        continue;
                    }
                }
                Some(Event::Message {
                    russian: _,
                    date,
                    forward,
                    album,
                    photo,
                    chat,
                    actor,
                    message,
                    text,
                    file,
                }) => {
                    let forwarded = forward.is_some();
                    if let Some((i, (grant, header))) = self
                        .store
                        .accepts(chat, actor)
                        .filter(|&i| {
                            let l = &self.store.links[i];
                            message > l.input_after.max(l.chat.message)
                        })
                        .and_then(|i| {
                            self.store
                                .attribution(i, actor, date, forward)
                                .map(|from| (i, from))
                        })
                    {
                        let series = matches!(updates.peek().and_then(|u|u.event.as_ref()),
                            Some(Event::Message{chat:next,actor:user,date:when,..})
                            if *next==chat && *user==actor && date.abs_diff(*when)<=1);
                        let m = collect::Message {
                            message,
                            date,
                            album,
                            photo,
                            forwarded,
                            header,
                            grant,
                            text,
                            file,
                        };
                        if !self.stage(i, m, series)? {
                            drained = false;
                            break;
                        }
                        stop_after = self.store.links[i]
                            .inbox
                            .back()
                            .is_some_and(|p| p.batch.is_none());
                    }
                }
                None => {}
            }
            // Only acknowledge consumed updates. A full inbox leaves the
            // blocked update on the provider without rewriting the same store.
            self.store.offset = update.id + 1;
            self.store.last_update = now;
            dirty = true;
            if let Some((chat, text)) = notice {
                // Commit the ACL with the update cursor before sending a receipt.
                self.persist()?;
                dirty = false;
                self.activation.check()?;
                let visit = self
                    .store
                    .links
                    .iter()
                    .find(|l| l.chat.id == chat && !l.paused)
                    .and_then(|l| l.id.link(None));
                let _ = self.api.as_ref().ok_or(LOCKED)?.post(
                    chat,
                    Part {
                        link: visit.as_ref(),
                        ..text.as_str().into()
                    },
                );
                drained &= updates.peek().is_none();
                break;
            }
            if stop_after {
                drained &= updates.peek().is_none();
                break;
            }
        }
        if self.store.account.is_none() {
            return Ok(());
        }
        if dirty && self.store.links.iter().any(|l| !l.batches.is_empty()) {
            self.persist()?;
            dirty = false;
        }
        self.refresh_cards(drained)?;
        // One input per cycle, rotating independently of output. Keep a
        // failed preflight local to its binding, with no change of recipient.
        for _ in 0..self.store.links.len() {
            let i = self.input_next % self.store.links.len();
            self.input_next = i + 1;
            if self.store.links[i].paused || self.store.links[i].inbox.is_empty() {
                continue;
            }
            match self.receive(i) {
                // receive durably reserved the update and the new offset.
                Ok(true) => dirty = false,
                Ok(false) => continue,
                Err(STATE) if self.stopped => return Err(STATE),
                Err(e) => {
                    let link = &mut self.store.links[i];
                    if self.voice_job.as_ref().is_some_and(|job| job.matches(link)) {
                        self.voice_job = None;
                    }
                    link.problem = Some(e);
                }
            }
            break;
        }
        if dirty {
            self.persist()?;
        }
        self.finish_cards()?;
        // Rotate to keep one busy session from starving quieter conversations.
        for _ in 0..self.store.links.len() {
            let i = self.next % self.store.links.len();
            self.next = i + 1;
            if self.store.links[i].paused {
                continue;
            }
            self.activation.check()?;
            match self.publish(i) {
                Ok(true) => break,
                Ok(false) => continue,
                Err(STATE) => return Err(STATE),
                Err(e) => {
                    let link = &mut self.store.links[i];
                    link.problem = Some(if e == activity::GAP && link.progress.is_some() {
                        "Sending stopped because the original message changed or is unavailable. Reconnect External Chat."
                    } else {
                        e
                    });
                    break;
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, i: usize) -> Result<bool> {
        let link = &self.store.links[i];
        let active_voice = self.voice_job.as_ref().filter(|j| j.matches(link));
        let active =
            active_voice.and_then(|job| link.inbox.iter().position(|p| p.batch == job.batch));
        let first = active
            .or_else(|| {
                link.inbox.iter().position(|p| {
                    p.batch.as_ref().is_none_or(|id| {
                        link.batches
                            .iter()
                            .any(|b| &b.id == id && b.phase == collect::Phase::Ready)
                    })
                })
            })
            .or_else(|| {
                link.inbox.iter().position(|p| {
                    link.batches
                        .iter()
                        .any(|b| Some(&b.id) == p.batch.as_ref() && b.needs_preparation())
                })
            });
        let Some(first) = first else { return Ok(false) };
        let batch = link.inbox[first].batch.clone();
        let grant = link.inbox[first].grant.clone();
        if grant.is_some() {
            if !self.pin_access(i)? {
                return Ok(false);
            }
            self.prune_access();
            if !self.store.links[i]
                .inbox
                .get(first)
                .is_some_and(|p| p.batch == batch && p.grant == grant)
            {
                self.persist()?;
                return Ok(true);
            }
        }
        let link = &mut self.store.links[i];
        let collection = batch
            .as_ref()
            .map(|id| {
                link.batches
                    .iter()
                    .position(|b| b.id == *id && b.grant == grant)
                    .ok_or(STATE)
            })
            .transpose()?;
        let positions = if batch.is_some() {
            link.inbox
                .iter()
                .enumerate()
                .filter_map(|(j, p)| (p.batch == batch).then_some(j))
                .collect::<Vec<_>>()
        } else {
            vec![first]
        };
        let prepared = self.host.prepare(&link.id);
        if let Some(j) = collection {
            link.batches[j].unavailable = prepared.is_err();
        }
        if prepared.is_err() && collection.is_some() {
            return Ok(false);
        }
        let run = prepared?;
        self.activation.check()?;
        let waiting = collection.filter(|&j| link.batches[j].waiting_run.is_some());
        if let Some(j) = waiting {
            if link.batches[j].waiting_run.as_ref() != Some(&run) {
                let id = batch.as_deref().ok_or(STATE)?;
                self.store
                    .discard_batch(i, id, collect::ResultKind::RunChanged);
                self.persist()?;
                return Ok(true);
            }
            // Let an active speech job finish and persist its result. It
            // cannot submit this collection until the next receive cycle.
            if active.is_none() {
                if link.batches[j]
                    .check_after
                    .is_some_and(|at| at > Instant::now())
                {
                    return self.wait_for_input(i, &run);
                }
                link.batches[j].check_after = Some(Instant::now() + collect::INPUT_CHECK);
                if self.host.previous_pending(&link.id, &run, true)? {
                    return self.wait_for_input(i, &run);
                }
                link.batches[j].check_after = None;
            }
        }
        self.activation.check()?;
        let request = Uuid::new_v4().to_string();
        let key = self
            .api
            .as_ref()
            .ok_or(LOCKED)?
            .inbox_key(link)?
            .for_grant(grant)
            .for_batch(batch.clone());
        let (text, attachments) = if let Some(j) = collection {
            match self.prepare_collection(i, j, &run, &key, &positions)? {
                collect::Prepared::Wait => return Ok(false),
                collect::Prepared::Reject(collect::ResultKind::TooLarge) => {
                    // A size check can fail while later album members are
                    // still arriving. Block its tail across poll boundaries.
                    self.store.links[i].overflow(j);
                    self.persist()?;
                    return Ok(true);
                }
                collect::Prepared::Reject(kind) => {
                    let id = self.store.links[i].batches[j].id.clone();
                    self.store.discard_batch(i, &id, kind);
                    self.persist()?;
                    return Ok(true);
                }
                collect::Prepared::Send(text, files) => (text, Ok(files)),
            }
        } else {
            match key.open_message(&link.inbox[first])? {
                inbox::Input::Ordinary(text, file) => {
                    let api = self.api.as_ref().ok_or(LOCKED)?;
                    (
                        text,
                        file.as_ref()
                            .map(|file| api.download(file))
                            .transpose()
                            .map(|f| f.into_iter().collect()),
                    )
                }
                inbox::Input::Voice(note) => match self.voice_step(i, first, &run, &key, note)? {
                    voice::Step::Waiting => return Ok(false),
                    voice::Step::Ready(text) => (text, Ok(Vec::new())),
                    voice::Step::Refused(error) => (String::new(), Err(error)),
                },
            }
        };
        self.activation.check()?;
        // Do not probe during downloads or transcription. In particular,
        // never change a plain voice note's batch while it owns a speech job.
        if waiting.is_none()
            && attachments.is_ok()
            && self
                .host
                .previous_pending(&self.store.links[i].id, &run, false)?
        {
            return self.wait_for_input(i, &run);
        }
        self.activation.check()?;
        let link = &mut self.store.links[i];
        let mut pending = Vec::new();
        for j in positions.into_iter().rev() {
            pending.push((j, link.inbox.remove(j).ok_or(STATE)?));
        }
        let draft = collection.map(|j| link.batches.remove(j));
        let card = draft.as_ref().and_then(|b| b.card);
        let chat = link.chat.id;
        if link.id.selection.run != run {
            link.draft = Draft::default();
        }
        link.id.selection.run = run.clone();
        let prior_requests = link.cursor.requests.clone();
        link.cursor.remember(request.clone());
        // Remove the input and reserve its exact request together. If the
        // process dies after this write, recovery must never submit it again.
        link.sending = true;
        self.store.receipt(chat, card, collect::ResultKind::Unknown);
        self.persist()?;
        self.activation.check()?;
        let link = &mut self.store.links[i];
        let result = match attachments {
            Ok(files) => self
                .host
                .deliver(A::ID, &link.id, &run, &text, files, request),
            Err(error) => Err(InputFailure::Media(error)),
        };
        if let Some(card) = card {
            self.store.take_receipt(chat, card)?;
            let kind = match &result {
                Ok(_) => Some(collect::ResultKind::Accepted),
                Err(InputFailure::Refused(_) | InputFailure::Media(_)) => {
                    Some(collect::ResultKind::Refused)
                }
                Err(InputFailure::Unknown(_)) => Some(collect::ResultKind::Unknown),
                Err(InputFailure::NotStarted(_) | InputFailure::Pending) => None,
            };
            if let Some(kind) = kind {
                let refusal = match &result {
                    Err(InputFailure::Refused(reason)) => Some(*reason),
                    _ => None,
                };
                self.store
                    .receipt_with_reason(chat, Some(card), kind, refusal);
            }
        }
        let link = &mut self.store.links[i];
        link.polled = None;
        link.sending = false;
        let mut notice = None;
        // A successful new notice cannot acknowledge an older, unseen one.
        let previous_notice = link.missed_notice.clone();
        link.problem = match result {
            Ok(native) => {
                // Telegram input is never mirrored. An earlier Zerus prompt
                // cannot serve as the edit target for the new request.
                if !chat.private() {
                    link.draft = Draft::default();
                }
                if let Some(native) = native {
                    link.cursor.remember(native);
                }
                None
            }
            Err(ref failure @ (InputFailure::NotStarted(_) | InputFailure::Pending)) => {
                for (j, p) in pending.into_iter().rev() {
                    link.inbox.insert(j, p)
                }
                if let Some(mut b) = draft {
                    b.unavailable = matches!(failure, InputFailure::NotStarted(_));
                    if matches!(failure, InputFailure::Pending) {
                        b.check_after = Some(Instant::now() + collect::INPUT_CHECK);
                    }
                    link.batches.push(b);
                }
                link.cursor.requests = prior_requests;
                if let InputFailure::NotStarted(e) = failure {
                    Some(*e)
                } else {
                    // The gate raced our read. The CLI proved this exact
                    // attempt never reached input, so only now restore it.
                    if !self.wait_for_input(i, &run)? {
                        self.persist()?;
                    }
                    return Ok(true);
                }
            }
            Err(InputFailure::Refused(e)) => {
                link.missed_notice = Some(Uuid::new_v4().to_string());
                notice = Some(e.label());
                Some(e.source())
            }
            Err(InputFailure::Media(e)) => {
                link.missed_notice = Some(Uuid::new_v4().to_string());
                notice = Some(e.to_owned());
                Some(e)
            }
            Err(InputFailure::Unknown(e)) => {
                link.uncertain = true;
                notice = Some(e.to_owned());
                Some(e)
            }
        };
        self.persist()?;
        if let Some(e) = notice.filter(|_| card.is_none()) {
            self.activation.check()?;
            let link = &mut self.store.links[i];
            if self
                .api
                .as_ref()
                .ok_or(LOCKED)?
                .post(
                    link.chat.id,
                    Part {
                        link: link.id.link(None).as_ref(),
                        ..e.as_str().into()
                    },
                )
                .is_ok()
                && link.missed_notice != previous_notice
            {
                link.missed_notice = previous_notice;
                self.persist()?;
            }
        }
        Ok(true)
    }

    // Look ahead only inside one publication, keeping order and the
    // provider's album limit. A missing file gets its own notice in turn.
    fn media_batch(
        host: &H,
        link: &Binding,
        run: &str,
        files: &activity::Files,
        index: usize,
    ) -> Result<(Vec<Attachment>, Option<String>)> {
        let expected = link
            .progress
            .as_ref()
            .and_then(|p| p.file_digest.as_deref());
        let mut hashes: Vec<_> = expected
            .map(|s| s.split(':').map(str::to_owned).collect())
            .unwrap_or_default();
        let mut batch = Vec::new();
        let mut size = 0;
        for i in index..files.len() {
            if batch
                .first()
                .is_some_and(|file| batch.len() >= A::album_limit(file))
            {
                break;
            }
            let file = match files {
                activity::Files::Receipt { request, .. } => {
                    host.attachment(&link.id, run, request, i)?
                }
                activity::Files::Reply(refs) => match host.reply_file(&link.id, run, &refs[i]) {
                    Ok(file) => file,
                    Err(FILE_READ) => {
                        if batch.is_empty() && hashes.is_empty() {
                            hashes.push(String::new());
                        }
                        break;
                    }
                    Err(e) => return Err(e),
                },
            };
            size += file.bytes.len();
            if !batch.is_empty()
                && (A::album_limit(&file) == 1
                    || size > zerus_client_core::attachments::MAX_TOTAL_BYTES)
            {
                break;
            }
            if matches!(files, activity::Files::Reply(_)) {
                let hash = reply_files::digest(&file);
                match hashes.get(batch.len()) {
                    Some(old) if *old != hash => break,
                    Some(_) => (),
                    None => hashes.push(hash),
                }
            }
            batch.push(file);
        }
        Ok((batch, (!hashes.is_empty()).then(|| hashes.join(":"))))
    }

    fn publish(&mut self, i: usize) -> Result<bool> {
        let now = chrono::Utc::now().timestamp();
        let link = &mut self.store.links[i];
        if link.progress.as_ref().is_some_and(|p| p.retry_at > now) {
            return Ok(false);
        }
        let Stamp {
            updated_at,
            working,
            title,
            ..
        } = self.host.stamp(&link.id)?;
        // A rename need not change the Activity timestamp.
        if self.sync_topic_title(i, &title, now)? {
            return Ok(true);
        }
        let link = &self.store.links[i];
        let enabled = self.resolve_updates(&link.id, link.chat.id.group(), link.update_override);
        let private = link.chat.id.private();
        let inline = !private
            && self
                .store
                .update_defaults
                .as_ref()
                .is_some_and(|d| !d.separate_messages);
        let link = &mut self.store.links[i];
        if enabled != link.cursor.updates_enabled() {
            if enabled {
                let page = self.host.read(&link.id, link.cursor.seq, true)?;
                page.start_updates(&mut link.cursor);
                link.polled = None;
            } else {
                link.stop_updates();
            }
            self.persist()?;
            return Ok(true);
        }
        let pending_update = link.progress.as_ref().is_some_and(|p| p.update);
        let poll_seconds = if pending_update || (working && link.cursor.updates_enabled()) {
            3
        } else {
            20
        };
        if (link.progress.is_none() || pending_update)
            && link.polled.is_some_and(|(t, updated)| {
                updated == updated_at && t.elapsed() < Duration::from_secs(poll_seconds)
            })
        {
            return Ok(false);
        }
        let page = self
            .host
            .read(&link.id, link.cursor.seq, link.cursor.updates_enabled())?;
        let (next, message) = if private || inline {
            page.preview_delivery(&link.cursor, link.progress.as_ref())?
        } else {
            page.delivery(&link.cursor, link.progress.as_ref())?
        };
        if private || inline {
            if page.run != link.id.selection.run {
                link.draft = Draft::default();
            }
            if !working
                || page.run != link.id.selection.run
                || message.as_ref().is_some_and(|m| !m.update)
            {
                link.draft.id = None;
                link.draft.visible_until = None;
            }
            if let Some(preview) = message.as_ref().filter(|m| m.update) {
                // Commit the Activity cursor once. There is no preview retry,
                // timer, attachment access or durable outgoing reservation.
                let current = page.run == link.id.selection.run;
                link.cursor = next;
                link.id.selection.run = page.run;
                link.polled = Some((Instant::now(), updated_at));
                self.persist()?;
                let link = &mut self.store.links[i];
                if current
                    && working
                    && !link.uncertain
                    && link.draft.limited_until.is_none_or(|t| t <= Instant::now())
                    && matches!(
                        self.host.stamp(&link.id)?,
                        Stamp {
                            working: true,
                            current_run: true,
                            needs_action: false,
                            ..
                        }
                    )
                {
                    self.activation.check()?;
                    let api = self.api.as_ref().ok_or(LOCKED)?;
                    let result = if private {
                        let id = *link.draft.id.get_or_insert_with(|| {
                            ((Uuid::new_v4().as_u128() as u32) & 0x7fff_ffff).max(1)
                        });
                        api.draft(link.chat.id, id, &preview.text, link.id.link(None).as_ref())
                    } else if let Some(prompt) = link
                        .draft
                        .prompt
                        .as_ref()
                        .filter(|p| p.chat == link.chat.id)
                    {
                        let edit = api.edit_prompt(prompt, Some(&preview.text));
                        // Do not issue a restore for a definitively refused first edit.
                        link.draft.edited |= !matches!(edit, Err(PostFailure::Rejected(..)));
                        edit
                    } else {
                        // No bot-owned prompt (e.g. Telegram input). Typing only.
                        return Ok(true);
                    };
                    match result {
                        Ok(()) if private => {
                            link.draft.visible_until =
                                Some(Instant::now() + Duration::from_secs(30))
                        }
                        Ok(()) => {}
                        Err(PostFailure::Rejected(_, delay)) => {
                            link.draft.limited_until = Instant::now()
                                .checked_add(Duration::from_secs(delay.max(1) as u64));
                        }
                        Err(PostFailure::Unknown(_)) => {}
                    }
                    if let Some(watch) = &self.typing {
                        watch.update(&self.store.links);
                    }
                }
                return Ok(true);
            }
        }
        // A failed transcript read is not proof of expiry. Keep the confirmed
        // offset until the window recovers or a regular message needs to go.
        let expired = pending_update
            && match &message {
                Some(m) => !m.update,
                None => page.updates_available(),
            };
        if expired {
            link.progress = None;
        }
        let Some(activity::Publication {
            seq,
            text,
            digest,
            files,
            heading,
            update,
        }) = message
        else {
            if link.progress.as_ref().is_some_and(|p| !p.update) {
                return Err(activity::GAP);
            }
            let catching_up = page.more_journal && next.seq > link.cursor.seq;
            link.polled = (!catching_up).then(|| (Instant::now(), updated_at));
            if link.inbox.is_empty() {
                link.problem = None;
            }
            if expired || next != link.cursor || link.id.selection.run != page.run {
                link.cursor = next;
                link.id.selection.run = page.run;
                self.persist()?;
            }
            return Ok(true);
        };
        let (sent, file_index) = match &link.progress {
            Some(p) if p.digest == digest => (p.sent, p.file_index),
            Some(_) => return Err(activity::GAP),
            None => (0, 0),
        };
        let rest = text.get(sent..).ok_or(activity::GAP)?;
        let api = self.api.as_ref().ok_or(LOCKED)?;
        let count = files.as_ref().map_or(0, activity::Files::len);
        if file_index > count {
            return Err(activity::GAP);
        }
        let mut file_digest = None;
        let (first, batch, start) = if let Some(files) = files.filter(|_| file_index < count) {
            match Self::media_batch(&self.host, link, &page.run, &files, file_index) {
                Ok((batch, hashes)) => {
                    file_digest = hashes;
                    let first = if batch.is_empty() {
                        "Zerus could not send this attachment. Check the original file in Activity."
                    } else if sent == 0 && batch.len() > 1 {
                        api.album_caption(rest)
                    } else if sent == 0 {
                        api.caption(rest)
                    } else {
                        ""
                    };
                    (first, batch, sent)
                }
                Err(error) => {
                    link.progress = Some(Progress {
                        update,
                        digest,
                        sent,
                        file_index,
                        file_digest: link.progress.as_ref().and_then(|p| p.file_digest.clone()),
                        retry_at: retry_deadline(chrono::Utc::now(), 30),
                    });
                    return Err(error);
                }
            }
        } else {
            // Skip complete blank parts, counting their original bytes for retries.
            let mut parts = api.parts(rest).into_iter();
            let mut consumed = sent;
            let first = parts.find(|part| {
                consumed += part.len();
                !part.trim().is_empty()
            });
            let Some(first) = first else {
                if consumed != text.len() {
                    return Err(STATE);
                }
                link.cursor = next;
                link.id.selection.run = page.run;
                link.progress = None;
                link.polled = None;
                if link.inbox.is_empty() {
                    link.problem = None;
                }
                self.persist()?;
                return Ok(true);
            };
            (first, Vec::new(), consumed - first.len())
        };
        // Last local check before reserving the send. Preflight failure
        // leaves both the cursor and the last confirmed part intact.
        self.host.stamp(&link.id)?;
        self.activation.check()?;
        let prior = std::mem::replace(&mut link.cursor, next);
        link.id.selection.run = page.run;
        link.posting = true;
        link.progress = None;
        link.polled = None;
        self.persist()?;

        let link = &mut self.store.links[i];
        let api = self.api.as_ref().ok_or(LOCKED)?;
        let visit = link
            .id
            .link(seq.map(|n| (link.id.selection.run.as_str(), n)));
        let part = Part {
            link: visit.as_ref(),
            text: first,
            heading: heading && start == 0 && file_index == 0,
            update,
        };
        let capture = inline && enabled && part.heading && !update;
        let result = if !batch.is_empty() {
            api.post_files(link.chat.id, &batch, part)
                .map(|target| (first.len(), target))
        } else if file_index < count {
            // A notice advances just that file, not the caption.
            api.post(
                link.chat.id,
                Part {
                    link: visit.as_ref(),
                    ..first.into()
                },
            )
            .map(|_| (0, None))
        } else if capture {
            api.post_prompt(link.chat.id, part)
        } else {
            api.post(link.chat.id, part).map(|bytes| (bytes, None))
        };
        link.posting = false;
        let mut restore = None;
        let outcome = match result {
            Ok((bytes, target)) => {
                if inline && !update && sent == 0 && file_index == 0 {
                    let old = std::mem::take(&mut link.draft);
                    if old.edited && old.limited_until.is_none_or(|t| t <= Instant::now()) {
                        restore = old.prompt.filter(|p| p.chat == link.chat.id);
                    }
                    if capture {
                        link.draft.prompt = target;
                    }
                }
                let consumed = start + bytes;
                let advanced = batch.len().max(usize::from(file_index < count));
                let file_index = file_index + advanced;
                // Keep pins on later reply files if a refused album was
                // shortened by a missing or changed file on retry.
                let remaining = file_digest.and_then(|hashes| {
                    hashes
                        .splitn(advanced + 1, ':')
                        .nth(advanced)
                        .map(str::to_owned)
                });
                if file_index < count || !text[consumed..].trim().is_empty() {
                    // Progress has its own cursor. Once Telegram has accepted
                    // a part, losing the source must never restart it at zero.
                    if !update {
                        link.cursor = prior;
                    }
                    link.progress = Some(Progress {
                        update,
                        digest,
                        sent: consumed,
                        file_index,
                        file_digest: remaining,
                        retry_at: 0,
                    });
                }
                if link.inbox.is_empty() {
                    link.problem = None;
                }
                Ok(true)
            }
            Err(PostFailure::Rejected(e, delay)) => {
                link.cursor = prior;
                link.progress = Some(Progress {
                    update,
                    digest,
                    sent,
                    file_index,
                    file_digest,
                    retry_at: retry_deadline(chrono::Utc::now(), delay),
                });
                Err(e)
            }
            Err(PostFailure::Unknown(e)) => {
                link.uncertain = true;
                Err(e)
            }
        };
        self.persist()?;
        // Never delay or retry a final because a best-effort edit failed.
        if let Some(prompt) = restore {
            if self.activation.check().is_ok() {
                let _ = self.api.as_ref().ok_or(LOCKED)?.edit_prompt(&prompt, None);
            }
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_deadline_covers_the_entire_requested_delay() {
        let at = |ns| chrono::DateTime::from_timestamp(100, ns).unwrap();
        assert_eq!(retry_deadline(at(0), 1), 101);
        assert_eq!(retry_deadline(at(734_000_000), 1), 102);
        assert_eq!(retry_deadline(at(999_999_999), 33), 134);
        assert_eq!(retry_deadline(at(1), i64::MAX), i64::MAX);
    }

    #[test]
    fn owner_pairing_is_scoped_and_expires() {
        let p = Pending::new(Pairing::Owner {
            bot: Person {
                id: 4,
                name: "agent".into(),
            },
            candidate: None,
        });
        assert!(p.matches(None));
        assert!(!p.matches(Some(&Selection {
            computer: "".into(),
            session: "s".into(),
            run: "r".into(),
            conversation: "c".into()
        })));
        assert!(p.expires > Instant::now());
        assert_ne!(p.nonce, p.ticket);
    }
}
