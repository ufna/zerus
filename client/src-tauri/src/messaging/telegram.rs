//! Only this adapter knows Bot API payloads, limits and links. Never surface
//! a transport error: HTTP diagnostics can contain the token in the URL.
mod access;
mod cards;
mod format;
mod media;
mod preview;
mod profile;
#[cfg(all(test, unix))]
pub(super) use profile::menu_body;
#[cfg(test)]
mod transport_tests;

use super::{
    Adapter, Address, Attachment, Chat, Event, Incoming, Messenger, Pairing, Part, Person,
    PostFailure, Prompt, RemoteFile, Result, Scope, TopicEdit,
};
use serde_json::{json, Value};
use std::cell::Cell;
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig};

const UNAVAILABLE: &str = "Telegram is unavailable. Check your connection.";
const REJECTED: &str = "Telegram refused the request. Check the bot token and permissions.";
const RATE_LIMIT: &str = "Telegram rate limit reached. Try again later.";
const BACKLOG: &str = "Telegram still has pending updates. Try connecting again shortly.";
// Only an explicit Bot API refusal can switch the representation of a post.
const UNSUPPORTED: &str = "Telegram rejected this message format.";
const INVALID_ENTITIES: &str = "Telegram rejected the text formatting.";
// A refused URL may be private. Use it only to match the offending link
// in this send, never in the delivery journal or an error shown to the user.
enum SendError {
    Link(String),
    Other(PostFailure),
}

type SendResult = std::result::Result<Value, SendError>;

impl From<PostFailure> for SendError {
    fn from(error: PostFailure) -> Self {
        Self::Other(error)
    }
}

impl From<SendError> for PostFailure {
    fn from(error: SendError) -> Self {
        match error {
            SendError::Link(_) => Self::Rejected(INVALID_ENTITIES, 60),
            SendError::Other(error) => error,
        }
    }
}

const MAX_UPDATES: usize = 100;

// The registry keeps one thread per messenger across switch changes. Keep
// only the bot ID and deadline there, so dropping the API releases the token.
thread_local! {
    static POLL_RETRY: Cell<Option<(i64, Instant)>> = const { Cell::new(None) };
}

#[derive(Clone)]
pub(super) struct Telegram {
    bot_id: i64,
    token: std::sync::Arc<str>,
    agent: ureq::Agent,
    origin: String,
}

fn open_url(url: &str) -> Result<()> {
    crate::settings::open_url(url).map_err(|_| "Could not open Telegram.")
}

impl Messenger for Telegram {
    fn typing(&self, chat: Address) -> Duration {
        let body = address(chat, json!({"action":"typing"}));
        // A typing action lasts at most five seconds. Never queue or replay it.
        match self.request_bytes(
            "sendChatAction",
            "application/json",
            body.to_string().as_bytes(),
            Duration::from_secs(2),
        ) {
            Err(PostFailure::Rejected(_, delay)) => Duration::from_secs(delay.max(4) as u64),
            _ => Duration::from_secs(4),
        }
    }

    // Preserve the original pairing store and credential names across upgrades.
    const FILE: &'static str = "external-chat-v1.json";
    const KEYRING: &'static str = "dev.zerus.telegram";
    const MISSING: &'static str = "Connect Telegram in Settings first.";
    const INCOMPLETE: &'static str = "Complete pairing in Telegram first.";
    const LEAVE_FAILED: &'static str =
        "Chat disconnected. Remove the bot from the group in Telegram.";

    fn setup() -> Result<()> {
        open_url("https://t.me/BotFather")
    }

    fn pair(bot: &Person, nonce: &str, pairing: &Pairing) -> Result<()> {
        open_url(&pick(bot, nonce, pairing))
    }

    fn open_chat(chat: &Chat) -> Result<()> {
        open_url(&open(chat))
    }

    fn open_forum(group: i64) -> Result<()> {
        open_url(&forum_url(group)?)
    }

    fn restore(token: String, bot: &Person) -> Result<Self> {
        let api = Self::new(token)?;
        if api.bot_id != bot.id {
            return Err(super::LOCKED);
        }
        Ok(api)
    }

    fn new(token: String) -> Result<Self> {
        let bot_id = token_bot_id(&token).ok_or("Enter a valid Telegram bot token.")?;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .max_redirects(0)
            .http_status_as_error(false)
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .new_agent();
        Ok(Self {
            bot_id,
            token: token.into(),
            agent,
            origin: "https://api.telegram.org".into(),
        })
    }

    fn secret(&self) -> &str {
        &self.token
    }

    fn test(&self, configured: bool) -> Result<Person> {
        let me = self.call("getMe", json!({}))?;
        if configured {
            group_permissions(&me)?;
        }
        let name = me["username"]
            .as_str()
            .filter(|n| {
                !n.is_empty()
                    && n.len() <= 64
                    && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            .ok_or(REJECTED)?;
        self.webhook_info()?;
        Ok(Person {
            id: me["id"].as_i64().filter(|i| *i > 0).ok_or(REJECTED)?,
            name: name.into(),
        })
    }

    fn allow_groups(&self) -> Result<()> {
        let me = self.call("getMe", json!({}))?;
        if group_permissions(&me).is_err() {
            self.call(
                "setMySettings",
                json!({"can_join_groups":true, "can_read_all_group_messages":true}),
            )?;
            group_permissions(&self.call("getMe", json!({}))?)?;
        }
        Ok(())
    }
}

impl Telegram {
    fn call(&self, method: &str, body: Value) -> Result<Value> {
        self.call_with(method, || self.request(method, body))
    }

    fn call_with(
        &self,
        method: &str,
        request: impl FnOnce() -> std::result::Result<Value, PostFailure>,
    ) -> Result<Value> {
        if method == "getUpdates"
            && POLL_RETRY
                .get()
                .is_some_and(|(bot, until)| bot == self.bot_id && until > Instant::now())
        {
            return Err(RATE_LIMIT);
        }
        request().map_err(|e| match e {
            PostFailure::Rejected(RATE_LIMIT, delay) if method == "getUpdates" => {
                let until = Instant::now().checked_add(Duration::from_secs(delay as u64));
                POLL_RETRY.set(until.map(|deadline| (self.bot_id, deadline)));
                RATE_LIMIT
            }
            PostFailure::Unknown(msg) | PostFailure::Rejected(msg, _) => msg,
        })
    }

    fn request(&self, method: &str, body: Value) -> std::result::Result<Value, PostFailure> {
        self.send_json(method, body).map_err(Into::into)
    }

    fn send_json(&self, method: &str, body: Value) -> SendResult {
        self.send_bytes(
            method,
            "application/json",
            body.to_string().as_bytes(),
            Duration::from_secs(8),
        )
    }

    fn request_bytes(
        &self,
        method: &str,
        content_type: &str,
        body: &[u8],
        timeout: Duration,
    ) -> std::result::Result<Value, PostFailure> {
        self.send_bytes(method, content_type, body, timeout)
            .map_err(Into::into)
    }

    fn send_bytes(
        &self,
        method: &str,
        content_type: &str,
        body: &[u8],
        timeout: Duration,
    ) -> SendResult {
        let endpoint = format!("{}/bot{}/{method}", self.origin, self.token);
        let mut response = self
            .agent
            .post(&endpoint)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", content_type)
            .send(body)
            .map_err(|_| PostFailure::Unknown(UNAVAILABLE))?;
        let status = response.status().as_u16();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .map_err(|_| PostFailure::Unknown(UNAVAILABLE))?;
        // An edit may have succeeded before a restart or a lost response.
        // Telegram rejects identical edits even when the desired card is visible.
        if method == "editMessageText"
            && status == 400
            && serde_json::from_slice::<Value>(&bytes)
                .ok()
                .is_some_and(|body| {
                    body["ok"] == false
                        && body["description"]
                            .as_str()
                            .is_some_and(|d| d.starts_with("Bad Request: message is not modified"))
                })
        {
            return Ok(Value::Bool(true));
        }
        match answer(status, &bytes) {
            Err(SendError::Other(PostFailure::Rejected(UNSUPPORTED, delay)))
                if !matches!(
                    method,
                    "sendPhoto"
                        | "sendMediaGroup"
                        | "sendAnimation"
                        | "sendRichMessage"
                        | "sendRichMessageDraft"
                ) =>
            {
                Err(PostFailure::Rejected(REJECTED, delay).into())
            }
            result => result,
        }
    }

    fn webhook_info(&self) -> Result<Value> {
        let hook = self.call("getWebhookInfo", json!({}))?;
        if hook["url"] != "" {
            return Err("This bot has a webhook. Use a dedicated bot for Zerus.");
        }
        Ok(hook)
    }
}

// Never replay an ambiguous response, even if it came with an HTTP error.
fn answer(status: u16, bytes: &[u8]) -> SendResult {
    use PostFailure::{Rejected, Unknown};
    let mut body: Value = serde_json::from_slice(bytes).map_err(|_| Unknown(UNAVAILABLE))?;
    if status == 200 && body["ok"] == true && !body["result"].is_null() {
        return Ok(body["result"].take());
    }
    if body["ok"] != false {
        return Err(Unknown(UNAVAILABLE).into());
    }
    let code = body["error_code"].as_u64().unwrap_or(status.into());
    if code == 400 {
        // Album errors can wrap an individual item's refusal.
        let description = body["description"].as_str().unwrap_or_default();
        if let Some((url, _)) = description
            .split_once("Entity URL '")
            .and_then(|(_, rest)| rest.rsplit_once("' is invalid"))
            .filter(|(url, _)| !url.is_empty())
        {
            return Err(SendError::Link(url.to_owned()));
        }
        let reason = description.to_ascii_lowercase();
        if reason.contains("wrong http url")
            || reason
                .split(|c: char| !c.is_ascii_alphabetic())
                .any(|word| matches!(word, "entity" | "entities"))
        {
            return Err(Rejected(INVALID_ENTITIES, 60).into());
        }
    }
    Err(match code {
        400 | 404 => Rejected(UNSUPPORTED, 60),
        401 | 403 => Rejected(REJECTED, 60),
        409 => Rejected("Another service is already using this bot.", 10),
        429 => Rejected(
            RATE_LIMIT,
            body["parameters"]["retry_after"]
                .as_i64()
                .unwrap_or(30)
                .max(1),
        ),
        _ => Unknown(UNAVAILABLE),
    }
    .into())
}

fn group_permissions(me: &Value) -> Result<()> {
    if me["can_read_all_group_messages"] == true && me["can_join_groups"] == true {
        Ok(())
    } else {
        Err("Allow the bot to join groups and read group messages in BotFather.")
    }
}

fn token_bot_id(token: &str) -> Option<i64> {
    let (id, secret) = token.split_once(':')?;
    if !(1..=20).contains(&id.len())
        || !id.bytes().all(|c| c.is_ascii_digit())
        || !(20..=128).contains(&secret.len())
        || !secret
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    id.parse().ok()
}

pub(super) fn decode(update: &Value) -> Option<Event> {
    if !update["callback_query"].is_null() {
        return cards::callback(&update["callback_query"]);
    }
    let m = &update["message"];
    let chat = &m["chat"];
    let id = chat["id"].as_i64()?;
    let sender = &m["from"];
    let actor = access::human(m)?;
    let forward = access::forward(m);
    if !m["users_shared"].is_null() {
        return (id == actor && chat["type"] == "private" && forward.is_none())
            .then(|| access::shared(actor, &m["users_shared"]))
            .flatten();
    }
    let (text, file) = if let Some(text) = m["text"].as_str() {
        (text, None)
    } else {
        (m["caption"].as_str().unwrap_or(""), Some(media::remote(m)?))
    };
    if id == actor && chat["type"] == "private" && forward.is_none() {
        if let Some(request) = profile::parse(m, actor) {
            return Some(Event::Menu(request));
        }
        if m["is_topic_message"] != true && m["message_thread_id"].is_null() {
            let root = Address::Private {
                owner: actor,
                thread: 0,
            };
            if let Some(command) = cards::progress(m, root, actor) {
                return Some(command);
            }
            if !text.trim_start().starts_with('/') && (file.is_some() || !text.trim().is_empty()) {
                return Some(Event::Menu(super::profile::Request {
                    actor,
                    date: m["date"].as_i64()?,
                    bot: None,
                    help: false,
                    russian: cards::russian(sender),
                    unlinked: Some(root),
                }));
            }
        }
    }
    let nonce = m["text"]
        .as_str()
        .and_then(|s| s.split_once(' '))
        .filter(|(cmd, t)| {
            (*cmd == "/start" || cmd.starts_with("/start@"))
                && t.len() == 32
                && t.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .map(|(_, t)| t.to_owned());
    match chat["type"].as_str()? {
        "private" if id == actor && forward.is_none() && nonce.is_some() => Some(Event::PairOwner(
            nonce?,
            Person {
                id: actor,
                name: sender["username"].as_str().unwrap_or("").to_string(),
            },
        )),
        kind if (matches!(kind, "group" | "supergroup") && id < 0)
            || (kind == "private" && id > 0 && id == actor && m["is_topic_message"] == true) =>
        {
            if let Some(key) = nonce.filter(|_| id < 0 && forward.is_none()) {
                // Use the pairing message only. Group settings can change after linking.
                if !chat["username"].is_null() {
                    return None;
                }
                let candidate = Chat {
                    id: Address::Group(id),
                    scope: Scope::Session,
                    topic: None,
                    title: chat["title"].as_str()?.to_owned(),
                    message: m["message_id"].as_i64()?,
                    large: chat["type"] == "supergroup",
                };
                let forum = chat["is_forum"] == true && candidate.large;
                return Some(Event::PairChat(key, actor, candidate, forum));
            }
            // General has no thread. Accept the owner menu there without
            // turning General into a route for agent input.
            if id < 0
                && chat["is_forum"] == true
                && m["is_topic_message"] != true
                && forward.is_none()
                && chat["username"].is_null()
            {
                return cards::progress(m, Address::Group(id), actor);
            }
            let address = if kind == "private" {
                Address::Private {
                    owner: actor,
                    thread: m["message_thread_id"].as_i64().filter(|v| *v > 1)?,
                }
            } else if chat["is_forum"] == true || m["is_topic_message"] == true {
                if m["is_topic_message"] != true || chat["is_forum"] != true {
                    return None;
                }
                Address::Topic {
                    group: id,
                    thread: m["message_thread_id"].as_i64().filter(|v| *v > 0)?,
                }
            } else {
                Address::Group(id)
            };
            if forward.is_none() && text.trim_start().starts_with('/') {
                if address.private() || chat["username"].is_null() {
                    if let Some(command) = cards::progress(m, address, actor) {
                        return Some(command);
                    }
                }
                if let Some(command) = cards::command(m, address, actor) {
                    return Some(command);
                }
                if !address.private() {
                    if let Some(command) = access::management(m, address, actor) {
                        return Some(command);
                    }
                }
            }
            // Ignore bot commands but keep paths such as /help/capture.png.
            let command = text.trim_start().starts_with('/')
                && zerus_client_core::send::is_terminal_command(text);
            if (file.is_none() && text.trim().is_empty())
                || command
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
            {
                return None;
            }
            Some(Event::Message {
                russian: cards::russian(sender),
                chat: address,
                album: m["media_group_id"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .map(str::to_owned),
                photo: m["photo"].is_array(),
                forward,
                date: m["date"].as_i64().unwrap_or_default(),
                message: m["message_id"].as_i64()?,
                actor,
                text: text.to_owned(),
                file,
            })
        }
        _ => None,
    }
}

impl Telegram {
    fn updates(&self, offset: i64, limit: usize, timeout: u8) -> Result<Vec<Incoming>> {
        let updates = self.call(
            "getUpdates",
            json!({"offset":offset,"limit":limit,"timeout":timeout,
            "allowed_updates":["message","callback_query"]}),
        )?;
        updates
            .as_array()
            .ok_or(UNAVAILABLE)?
            .iter()
            .map(|u| {
                Ok(Incoming {
                    id: u["update_id"]
                        .as_i64()
                        .filter(|x| *x >= 0 && *x < i64::MAX)
                        .ok_or(UNAVAILABLE)?,
                    event: decode(u),
                })
            })
            .collect()
    }
}

fn address(chat: Address, mut body: Value) -> Value {
    body["chat_id"] = json!(chat.group());
    if let Some(thread) = chat.thread() {
        body["message_thread_id"] = json!(thread);
    }
    body
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
    Original,
    Corrected,
    Plain,
}

fn message_prefix(text: &str) -> &str {
    let source = format::fit(text, 4096);
    if source.trim().is_empty() {
        prefix(text, 4096)
    } else {
        source
    }
}

fn with_link_retry(
    source: &str,
    mut send: impl FnMut(&str, Attempt) -> SendResult,
) -> std::result::Result<(Value, usize), PostFailure> {
    let cleaned = format::unlink(source, None);
    if cleaned.trim().is_empty() && !source.trim().is_empty() {
        return Err(PostFailure::Rejected(INVALID_ENTITIES, 60));
    }
    let initial = if cleaned == source {
        Attempt::Original
    } else {
        Attempt::Corrected
    };
    let (result, rejected) = match send(&cleaned, initial) {
        Err(SendError::Link(url)) => {
            let fixed = format::unlink(&cleaned, Some(&url));
            if fixed == cleaned {
                (Err(SendError::Link(url)), None)
            } else if fixed.trim().is_empty() {
                return Err(PostFailure::Rejected(INVALID_ENTITIES, 60));
            } else {
                (send(&fixed, Attempt::Corrected), Some(url))
            }
        }
        result => (result, None),
    };
    match result {
        Err(
            SendError::Link(_)
            | SendError::Other(PostFailure::Rejected(INVALID_ENTITIES | UNSUPPORTED, _)),
        ) if initial == Attempt::Corrected || rejected.is_some() => {
            // Rich replies can exceed sendMessage's limit. Split the original
            // first so the durable cursor advances by the exact source bytes.
            let prefix = message_prefix(source);
            let plain = format::unlink(prefix, rejected.as_deref());
            Ok((send(&plain, Attempt::Plain)?, prefix.len()))
        }
        result => Ok((result?, source.len())),
    }
}

fn verify_message(chat: Address, sent: &Value) -> std::result::Result<(), PostFailure> {
    if sent["chat"]["id"] != chat.group()
        || !sent["message_id"].is_i64()
        || chat
            .thread()
            .is_some_and(|thread| sent["message_thread_id"] != thread)
    {
        return Err(PostFailure::Unknown(UNAVAILABLE));
    }
    Ok(())
}

fn markdown(text: &str) -> bool {
    text.contains(['*', '_', '`', '|', '$'])
        || ["~~", "](", "=="].iter().any(|token| text.contains(token))
        || text.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with(['#', '>'])
                || line.starts_with("- ")
                || line.starts_with("+ ")
                || line.starts_with("---")
                || line
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with(". ")
        })
}

fn message_body(chat: Address, formatted: format::Formatted, update: bool) -> Value {
    let mut body = address(
        chat,
        json!({"text":formatted.text, "link_preview_options":{"is_disabled":true}}),
    );
    if update {
        body["disable_notification"] = json!(true);
    }
    if !formatted.entities.is_empty() {
        body["entities"] = json!(formatted.entities);
    }
    body
}

fn visit_label() -> String {
    crate::native_text::render(&zerus_client_core::text!("Open in Zerus"))
}

fn album_caption_limit() -> usize {
    1024 - 2 - visit_label().encode_utf16().count()
}

fn append_visit(
    body: &mut Value,
    field: &str,
    entities: &str,
    link: &crate::session_link::SessionLink,
) {
    let label = visit_label();
    let mut text = body[field].as_str().unwrap_or("").to_owned();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    let entity = json!({"type":"text_link","url":link.url(),"offset":text.encode_utf16().count(),"length":label.encode_utf16().count()});
    text.push_str(&label);
    body[field] = json!(text);
    if let Some(spans) = body[entities].as_array_mut() {
        spans.push(entity);
    } else {
        body[entities] = json!([entity]);
    }
}

fn visit_row(link: &crate::session_link::SessionLink) -> Value {
    json!([{"text":visit_label(),"url":link.url()}])
}

fn visit_markup(link: &crate::session_link::SessionLink) -> Value {
    json!({"inline_keyboard":[visit_row(link)]})
}

fn send_text(
    chat: Address,
    part: Part<'_>,
    mut request: impl FnMut(&str, Value) -> SendResult,
) -> std::result::Result<usize, PostFailure> {
    let mut request = |method: &str, mut body: Value| {
        if let Some(link) = part.link {
            body["reply_markup"] = visit_markup(link);
        }
        request(method, body)
    };
    let text = part.text;
    let rich = !part.update && markdown(text);
    if rich {
        let mut original = true;
        let sent = with_link_retry(text, |text, attempt| {
            original = attempt == Attempt::Original;
            if attempt == Attempt::Plain {
                let plain = format::render(Part { text, ..part }, 4096, attempt)?;
                return request("sendMessage", message_body(chat, plain, part.update));
            }
            let markdown = if part.heading {
                let (heading, body) = text.split_once('\n').unwrap_or((text, ""));
                format!("**{heading}**\n{body}")
            } else {
                text.to_owned()
            };
            request(
                "sendRichMessage",
                address(chat, json!({"rich_message":{"markdown":markdown}})),
            )
        });
        match sent {
            Err(PostFailure::Rejected(UNSUPPORTED, _)) if original => (),
            result => {
                let (sent, consumed) = result?;
                verify_message(chat, &sent)?;
                return Ok(consumed);
            }
        }
    }
    let (sent, consumed) = with_link_retry(message_prefix(text), |text, attempt| {
        let part = Part { text, ..part };
        let formatted = format::render(part, 4096, attempt)?;
        // Older Bot API servers can accept equivalent formatting via entities.
        if rich
            && attempt == Attempt::Original
            && formatted.entities.len() <= usize::from(part.heading)
        {
            return Err(PostFailure::Rejected(UNSUPPORTED, 60).into());
        }
        request("sendMessage", message_body(chat, formatted, part.update))
    })?;
    verify_message(chat, &sent)?;
    Ok(consumed)
}

fn prefix(text: &str, limit: usize) -> &str {
    let mut size = 0;
    for (i, c) in text.char_indices() {
        size += c.len_utf16();
        if size > limit {
            return &text[..i];
        }
    }
    text
}

impl Adapter for Telegram {
    const ID: &'static str = zerus_client_core::messaging::TELEGRAM;
    // Update IDs can reset after a week. Expire the offset after retention
    // (up to 24h from creation) but well before the sequence can restart.
    const OFFSET_TTL: Option<i64> = Some(2 * 86400);

    fn profile_step(
        &self,
        step: super::profile::Step,
        avatar: super::profile::Avatar,
    ) -> Result<super::profile::Step> {
        self.apply_profile(step, avatar)
    }
    fn menu(
        &self,
        request: &super::profile::Request,
        role: super::profile::Role,
        links: &[super::Binding],
    ) -> Result<()> {
        self.send_menu(request, role, links)
    }

    fn inbox_key(&self, link: &super::Binding) -> Result<super::inbox::Key> {
        super::inbox::Key::derive(self.secret().as_bytes(), link)
    }

    fn poll(&self, offset: i64) -> Result<Vec<Incoming>> {
        self.updates(offset, 20, 1)
    }

    fn pending_updates(&self) -> Result<Vec<Incoming>> {
        // Offset zero reads from the oldest unconfirmed update. Advancing
        // to another page here would acknowledge other sessions' messages.
        let count = self.webhook_info()?["pending_update_count"]
            .as_u64()
            .ok_or(UNAVAILABLE)?;
        if count >= MAX_UPDATES as u64 {
            return Err(BACKLOG);
        }
        let batch = self.updates(0, MAX_UPDATES, 0)?;
        if batch.len() < count as usize || batch.len() >= MAX_UPDATES {
            return Err(BACKLOG);
        }
        Ok(batch)
    }

    fn draft(
        &self,
        chat: Address,
        id: u32,
        text: &str,
        link: Option<&crate::session_link::SessionLink>,
    ) -> std::result::Result<(), PostFailure> {
        if !chat.private() || id == 0 {
            return Err(PostFailure::Rejected(REJECTED, 0));
        }
        let text = prefix(text, 4096);
        let send = |method, body| {
            self.request_bytes(
                method,
                "application/json",
                address(chat, body).to_string().as_bytes(),
                Duration::from_secs(2),
            )
        };
        let markdown = link.map_or_else(
            || text.to_owned(),
            |link| {
                let suffix = format!("\n\n[{}]({})", visit_label(), link.url());
                let head = prefix(text, 4096 - suffix.encode_utf16().count());
                format!("{head}{suffix}")
            },
        );
        let rich = json!({"draft_id":id, "rich_message":{"markdown":markdown}});
        let result = match send("sendRichMessageDraft", rich) {
            Err(PostFailure::Rejected(UNSUPPORTED, _)) => {
                let mut body = json!({"draft_id":id, "text":text});
                if let Some(link) = link {
                    body["text"] = json!(prefix(
                        text,
                        4096 - 2 - visit_label().encode_utf16().count()
                    ));
                    append_visit(&mut body, "text", "entities", link);
                }
                send("sendMessageDraft", body)
            }
            result => result,
        };
        match result? {
            Value::Bool(true) => Ok(()),
            _ => Err(PostFailure::Unknown(UNAVAILABLE)),
        }
    }

    fn post_prompt(
        &self,
        chat: Address,
        part: Part<'_>,
    ) -> std::result::Result<(usize, Option<Prompt>), PostFailure> {
        let mut prompt = None;
        let bytes = send_text(chat, part, |method, body| {
            let sent = self.send_json(method, body.clone())?;
            prompt = preview::prompt(chat, &sent, body);
            Ok(sent)
        })?;
        Ok((bytes, prompt))
    }

    fn edit_prompt(
        &self,
        prompt: &Prompt,
        preview: Option<&str>,
    ) -> std::result::Result<(), PostFailure> {
        self.edit_preview(prompt, preview)
    }

    fn post(&self, chat: Address, part: Part<'_>) -> std::result::Result<usize, PostFailure> {
        send_text(chat, part, |method, body| self.send_json(method, body))
    }

    fn card(
        &self,
        chat: Address,
        id: Option<i64>,
        card: &super::collect::Card,
    ) -> std::result::Result<i64, PostFailure> {
        self.write_card(chat, id, card)
    }
    fn delete_card(&self, chat: Address, id: i64) -> Result<()> {
        self.call(
            "deleteMessage",
            json!({"chat_id":chat.group(),"message_id":id}),
        )
        .map(|_| ())
    }
    fn answer_button(&self, id: &str, text: &str) -> Result<()> {
        self.call(
            "answerCallbackQuery",
            json!({"callback_query_id":id,"text":text}),
        )
        .map(|_| ())
    }
    fn deferred_download(&self, file: RemoteFile) -> super::voice::Download {
        let api = self.clone();
        Box::new(move || api.fetch(&file))
    }

    fn download(&self, file: &RemoteFile) -> Result<Attachment> {
        self.fetch(file)
    }

    fn caption<'a>(&self, text: &'a str) -> &'a str {
        format::fit(text, 1024)
    }

    fn album_caption<'a>(&self, text: &'a str) -> &'a str {
        format::fit(text, album_caption_limit())
    }

    fn album_limit(file: &Attachment) -> usize {
        match file.mime.as_str() {
            "image/png" | "image/jpeg" | "image/webp" | "image/bmp" => media::ALBUM_LIMIT,
            _ => 1,
        }
    }

    fn post_files(
        &self,
        chat: Address,
        files: &[Attachment],
        caption: Part<'_>,
    ) -> std::result::Result<Option<Prompt>, PostFailure> {
        let first = match files {
            [file] => self.upload(chat, file, caption),
            _ => self.upload_album(chat, files, caption),
        }?;
        if !caption.heading || chat.private() {
            return Ok(None);
        }
        let mut body = json!({"caption":first["caption"]});
        if first["caption_entities"].is_array() {
            body["caption_entities"] = first["caption_entities"].clone();
        }
        if files.len() == 1 {
            if let Some(link) = caption.link {
                body["reply_markup"] = visit_markup(link);
            }
        }
        Ok(preview::prompt(chat, &first, body))
    }

    fn request_user(&self, owner: i64, request: i32) -> Result<()> {
        self.choose_user(owner, request)
    }
    fn check_admin(&self, group: i64, actor: i64) -> Result<()> {
        self.verify_admin(group, actor)
    }
    fn check_forum(&self, group: i64) -> super::topics::TopicResult {
        use super::topics::TopicError;
        // Both operations are read-only. Keep Telegram's retry window
        // without granting the same treatment to createForumTopic.
        let get = |method, body| {
            self.request(method, body).map_err(|error| match error {
                PostFailure::Unknown(msg) => TopicError::Retry(msg, Duration::ZERO),
                PostFailure::Rejected(RATE_LIMIT, delay) => {
                    TopicError::Retry(RATE_LIMIT, Duration::from_secs(delay.max(1) as u64))
                }
                PostFailure::Rejected(msg, _) => TopicError::Stop(msg),
            })
        };
        if group > 0 {
            let me = get("getMe", json!({}))?;
            if me["id"] != self.bot_id || me["has_topics_enabled"] != true {
                return Err(
                    "Enable topics in private chats for this bot in BotFather first.".into(),
                );
            }
            return Ok(());
        }
        let chat = get("getChat", json!({"chat_id":group}))?;
        if chat["id"] != group
            || chat["type"] != "supergroup"
            || chat["is_forum"] != true
            || !chat["username"].is_null()
            || chat["active_usernames"]
                .as_array()
                .is_some_and(|names| !names.is_empty())
        {
            return Err("Choose a private Telegram group with topics enabled.".into());
        }
        let member = get(
            "getChatMember",
            json!({"chat_id":group,"user_id":self.bot_id}),
        )?;
        if member["user"]["id"] != self.bot_id
            || member["status"] != "administrator"
            || member["can_manage_topics"] != true
        {
            return Err("Give the bot Manage Topics permission in Telegram.".into());
        }
        Ok(())
    }

    fn create_topic(&self, group: i64, title: &str) -> Result<i64> {
        const UNKNOWN: &str = "Topic creation is uncertain. Check Telegram before trying again.";
        let reply = self
            .request("createForumTopic", json!({"chat_id":group,"name":title}))
            .map_err(|error| match error {
                PostFailure::Unknown(_) => UNKNOWN,
                PostFailure::Rejected(RATE_LIMIT, _) => RATE_LIMIT,
                PostFailure::Rejected(_, _) => REJECTED,
            })?;
        reply["message_thread_id"]
            .as_i64()
            .filter(|v| *v > 1)
            .ok_or(UNKNOWN)
    }

    fn edit_topic(&self, group: i64, thread: i64, title: &str) -> TopicEdit {
        let body = json!({"chat_id":group,"message_thread_id":thread,"name":title});
        match self.request("editForumTopic", body) {
            Ok(Value::Bool(true)) => TopicEdit::Confirmed,
            Err(PostFailure::Rejected(RATE_LIMIT, delay)) => TopicEdit::RetryAfter(delay),
            _ => TopicEdit::Unconfirmed,
        }
    }

    fn leave(&self, chat: i64) -> Result<()> {
        self.call("leaveChat", json!({"chat_id":chat})).map(|_| ())
    }

    fn parts<'a>(&self, mut text: &'a str) -> Vec<&'a str> {
        let mut parts = Vec::new();
        while !text.is_empty() {
            // Keep tables and code fences together within the larger rich-message limit.
            let mut part = prefix(text, 32768);
            if !markdown(part) {
                part = prefix(part, 4096);
            }
            if part.len() < text.len() {
                if let Some(end) = part
                    .rfind("\n\n")
                    .map(|i| i + 2)
                    .filter(|&end| end >= part.len() / 2)
                    .or_else(|| {
                        part.rfind('\n')
                            .map(|i| i + 1)
                            .filter(|&end| end >= part.len() / 2)
                    })
                {
                    part = &part[..end];
                }
            }
            let rest = &text[part.len()..];
            parts.push(part);
            text = rest;
        }
        parts
    }
}

fn pick(bot: &Person, key: &str, pairing: &Pairing) -> String {
    let (command, rights) = match pairing {
        Pairing::Owner { .. } => ("start", ""),
        Pairing::Group { .. } => ("startgroup", ""),
        Pairing::Forum { .. } => ("startgroup", "&admin=manage_topics"),
    };
    format!("https://t.me/{}?{command}={key}{rights}", bot.name)
}

const CHANNEL_OFFSET: i64 = 1_000_000_000_000;

fn forum_url(group: i64) -> Result<String> {
    // Telegram reserves message 1 for General in a forum. This works even
    // before exporting the first session and never creates an invitation.
    let channel = group
        .checked_neg()
        .and_then(|id| id.checked_sub(CHANNEL_OFFSET))
        .filter(|id| *id > 0)
        .ok_or(super::STALE)?;
    Ok(format!("https://t.me/c/{channel}/1"))
}

fn open(chat: &Chat) -> String {
    if let Address::Private { thread, .. } = chat.id {
        let name = chat.title.trim_start_matches('@');
        if !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return format!("https://t.me/{name}/{thread}");
        }
        return "https://t.me/".into();
    }
    if chat.large {
        format!(
            "https://t.me/c/{}/{}",
            -chat.id.group() - CHANNEL_OFFSET,
            chat.id.thread().unwrap_or(chat.message)
        )
    } else {
        // Basic groups have no t.me/c post links. Web A accepts their
        // signed peer ID in the fragment, without a group invitation.
        format!("https://web.telegram.org/a/#{}", chat.id.group())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forum_link_targets_general_without_an_invite_or_exported_session() {
        assert_eq!(
            forum_url(-1_001_234_567_890).unwrap(),
            "https://t.me/c/1234567890/1"
        );
        for invalid in [0, -22, -CHANNEL_OFFSET, 1_001_234_567_890, i64::MIN] {
            assert!(forum_url(invalid).is_err());
        }
    }

    #[test]
    fn polling_limit_survives_reactivation_only_for_the_same_bot() {
        let token = format!("42:{}", "a".repeat(24));
        let bot = Person {
            id: 42,
            name: "test_bot".into(),
        };
        let api = Telegram::restore(token.clone(), &bot).unwrap();
        assert_eq!(
            api.call_with("getUpdates", || Err(PostFailure::Rejected(RATE_LIMIT, 33))),
            Err(RATE_LIMIT)
        );
        drop(api);
        let other = Telegram::new(format!("43:{}", "a".repeat(24))).unwrap();
        assert!(other.call_with("getUpdates", || Ok(json!([]))).is_ok());
        let resumed = Telegram::restore(token, &bot).unwrap();
        assert_eq!(
            resumed.call_with("getUpdates", || panic!("polled before retry_after")),
            Err(RATE_LIMIT)
        );
        assert!(resumed.call_with("getMe", || Ok(json!(true))).is_ok());
    }

    #[test]
    fn poll_rate_limit_does_not_block_other_requests() {
        let api = Telegram::new(format!("1:{}", "a".repeat(24))).unwrap();
        let limited = || Err(PostFailure::Rejected(RATE_LIMIT, 33));
        let skipped = || panic!("request during retry_after");
        assert_eq!(api.call_with("getUpdates", limited), Err(RATE_LIMIT));
        assert_eq!(api.call_with("getUpdates", skipped), Err(RATE_LIMIT));
        assert!(api.call_with("leaveChat", || Ok(json!(true))).is_ok());
        POLL_RETRY.set(Some((api.bot_id, Instant::now())));
        assert!(api.call_with("getUpdates", || Ok(json!([]))).is_ok());
    }

    #[test]
    fn separate_forum_pairs_and_never_treat_general_as_a_direct_group() {
        let mut u = json!({"message":{"message_id":12,"chat":{"type":"supergroup","id":-3,"title":"Project"},
            "from":{"id":2,"is_bot":false},"text":format!("/start {}", "a".repeat(32))}});
        assert!(matches!(decode(&u), Some(Event::PairChat(_, 2, _, false))));
        for field in ["username", "is_forum"] {
            let mut changed = u.clone();
            changed["message"]["chat"][field] = if field == "username" {
                json!("project")
            } else {
                json!(true)
            };
            if field == "is_forum" {
                assert!(matches!(
                    decode(&changed),
                    Some(Event::PairChat(_, 2, _, true))
                ));
                changed["message"]["text"] = json!("hello");
                assert!(decode(&changed).is_none());
                changed["message"]["is_topic_message"] = json!(true);
                changed["message"]["message_thread_id"] = json!(42);
                assert!(matches!(
                    decode(&changed),
                    Some(Event::Message {
                        chat: Address::Topic {
                            group: -3,
                            thread: 42
                        },
                        ..
                    })
                ));
                continue;
            }
            assert!(decode(&changed).is_none());
            changed["message"]["text"] = json!("hello");
            assert!(matches!(
                decode(&changed),
                Some(Event::Message {
                    chat: Address::Group(-3),
                    actor: 2,
                    ..
                })
            ));
        }
        u["message"].as_object_mut().unwrap().remove("text");
        for field in [
            "new_chat_members",
            "left_chat_member",
            "community_chat_joined",
        ] {
            u["message"][field] = json!({});
            assert!(decode(&u).is_none());
        }
    }

    #[test]
    fn bot_needs_permission_to_join_groups_and_receive_messages() {
        for join in [true, false] {
            for read in [true, false] {
                assert_eq!(
                    group_permissions(
                        &json!({"can_join_groups":join,"can_read_all_group_messages":read})
                    )
                    .is_ok(),
                    join && read
                );
            }
        }
    }

    #[test]
    fn ignore_spoofed_messages_and_slash_commands() {
        let mut u = json!({"message":{"message_id":12,"chat":{"type":"group","id":-3},"from":{"id":2,"is_bot":false},"text":"hello"}});
        assert!(matches!(
            decode(&u),
            Some(Event::Message {
                actor: 2,
                chat: Address::Group(-3),
                ..
            })
        ));
        for field in ["is_automatic_forward", "sender_chat", "via_bot"] {
            u["message"][field] = json!({});
            assert!(decode(&u).is_none());
            u["message"][field] = Value::Null;
        }
        for command in [" /quit", "/tmp", "/help arg /tmp/file", "/start@other_bot"] {
            u["message"]["text"] = json!(command);
            assert!(decode(&u).is_none());
        }
        for path in ["/work/a", "  /help/capture.png please review"] {
            u["message"]["text"] = json!(path);
            assert!(matches!(decode(&u), Some(Event::Message { text, .. }) if text == path));
        }
        u["message"]["text"] = json!("hello");
        u["message"]["from"]["is_bot"] = json!(true);
        assert!(decode(&u).is_none());
        assert!(token_bot_id("1:abcdefghijklmnopqrst/../../method").is_none());
    }

    #[test]
    fn only_a_confirmed_refusal_allows_retry() {
        assert!(matches!(
            answer(
                429,
                br#"{"ok":false,"error_code":429,"parameters":{"retry_after":33}}"#
            ),
            Err(SendError::Other(PostFailure::Rejected(_, 33)))
        ));
        assert!(matches!(
            answer(502, b""),
            Err(SendError::Other(PostFailure::Unknown(_)))
        ));
        assert!(matches!(
            answer(200, br#"{"ok":true}"#),
            Err(SendError::Other(PostFailure::Unknown(_)))
        ));
    }

    #[test]
    fn unicode_parts_keep_every_character() {
        let text = "a🚀中".repeat(3000);
        let api = Telegram::new(format!("1:{}", "a".repeat(32))).unwrap();
        let parts = api.parts(&text);
        assert_eq!(parts.concat(), text);
        assert!(parts.iter().all(|p| p.encode_utf16().count() <= 4096));
    }
    #[test]
    fn accept_largest_photo_or_document_with_optional_caption_and_forward_origin() {
        let mut u = json!({"message":{"message_id":12,"chat":{"type":"group","id":-3},"from":{"id":2,"is_bot":false},
            "photo":[{"file_id":"large","width":120,"height":120},{"file_id":"small","width":10,"height":10}]}});
        assert!(
            matches!(decode(&u),Some(Event::Message{text,file:Some(f),..}) if f.id == "large" && f.name == "photo.jpg" && text.is_empty())
        );
        u["message"]["caption"] = json!("what is this?");
        assert!(
            matches!(decode(&u),Some(Event::Message{text,file:Some(f),..}) if f.id == "large" && text == "what is this?")
        );
        u["message"]["photo"] = Value::Null;
        u["message"]["document"] =
            json!({"file_id":"doc","file_name":"../../отчёт.md","file_size":42});
        assert!(
            matches!(decode(&u),Some(Event::Message{text,file:Some(f),..}) if f.id == "doc" && f.name == "отчёт.md" && f.size == Some(42) && text == "what is this?")
        );
        u["message"]["caption"] = json!(format!("/start {}", "a".repeat(32)));
        assert!(decode(&u).is_none());
        u["message"]["caption"] = Value::Null;
        assert!(matches!(decode(&u),Some(Event::Message{text,file:Some(_),..}) if text.is_empty()));
        u["message"]["forward_origin"] = json!({"type":"hidden_user"});
        assert!(matches!(
            decode(&u),
            Some(Event::Message {
                forward: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn direct_and_forwarded_voice_notes_enter_transcription() {
        let mut u = json!({"message":{"message_id":12,"chat":{"type":"supergroup","id":-3,"is_forum":true},
            "from":{"id":2,"is_bot":false},"message_thread_id":42,"is_topic_message":true,
            "voice":{"file_id":"note","duration":5,"mime_type":"audio/ogg"}}});
        assert!(
            matches!(decode(&u),Some(Event::Message{chat:Address::Topic{group:-3,thread:42},file:Some(f),..}) if f.voice_seconds==Some(5) && f.id=="note")
        );
        u["message"]["forward_origin"] = json!({"type":"hidden_user"});
        assert!(matches!(
            decode(&u),
            Some(Event::Message {
                forward: Some(_),
                ..
            })
        ));
        u["message"]["forward_origin"] = Value::Null;
        u["message"]["audio"] = u["message"]["voice"].take();
        assert!(
            matches!(decode(&u),Some(Event::Message{file:Some(f),..}) if f.voice_seconds.is_none())
        );
    }

    #[test]
    fn plain_progress_only_styles_the_heading() {
        let part = Part {
            link: None,
            text: "💭 Progress\nChecking the result",
            heading: true,
            update: true,
        };
        let sent = send_text(Address::Group(-9), part, |method, body| {
            assert_eq!(method, "sendMessage");
            assert_eq!(body["text"], part.text);
            assert_eq!(
                body["entities"],
                json!([{"type":"bold","offset":0,"length":11}])
            );
            Ok(json!({"chat":{"id":-9},"message_id":123}))
        });
        assert_eq!(sent.ok(), Some(part.text.len()));
    }

    #[test]
    fn progress_formats_markdown_in_utf16_without_previews_even_across_parts() {
        let title = "💭 Ход работы";
        let detail = "Проверяю 🛠 **пример**";
        let text = format!("{title}\n{detail}");
        for heading in [true, false] {
            let text = if heading { text.as_str() } else { detail };
            let part = Part {
                link: None,
                text,
                heading,
                update: true,
            };
            let result = send_text(Address::Group(-9), part, |method, body| {
                assert_eq!(method, "sendMessage");
                let rendered = text.replace("**", "");
                assert_eq!(body["text"], rendered);
                assert_eq!(body["link_preview_options"]["is_disabled"], true);
                let mut expected = Vec::new();
                let mut offset = 0;
                if heading {
                    let len = title.encode_utf16().count();
                    expected.push(json!({"type":"bold","offset":0,"length":len}));
                    offset = len + 1;
                }
                offset += "Проверяю 🛠 ".encode_utf16().count();
                expected.push(json!({"type":"bold","offset":offset,"length":6}));
                assert_eq!(body["entities"], json!(expected));
                Ok(json!({"chat":{"id":-9},"message_id":123}))
            });
            assert_eq!(result.ok(), Some(text.len()));
        }
    }

    #[test]
    fn progress_removes_only_the_refused_link_and_keeps_source_offsets() {
        let part = Part {
            link: None,
            text: "💭 Progress\n[Report](https://bad.example.test/) [OK](https://example.test/)",
            heading: true,
            update: true,
        };
        let chat = Address::Topic {
            group: -9,
            thread: 42,
        };
        let rejected =
            br#"{"ok":false,"error_code":400,"description":"Bad Request: Entity URL 'https://bad.example.test/' is invalid: Wrong HTTP URL"}"#;
        let mut calls = 0;
        let sent = send_text(chat, part, |method, body| {
            calls += 1;
            assert_eq!(method, "sendMessage");
            assert_eq!(body["message_thread_id"], 42);
            assert_eq!(body["link_preview_options"]["is_disabled"], true);
            assert_eq!(body["text"], "💭 Progress\nReport OK");
            let entities = body["entities"].as_array().unwrap();
            assert_eq!(entities[0]["type"], "bold");
            assert_eq!(
                entities.last().unwrap(),
                &json!({"type":"text_link","url":"https://example.test/","offset":19,"length":2})
            );
            if calls == 1 {
                assert_eq!(entities[1]["url"], "https://bad.example.test/");
                return answer(400, rejected);
            }
            assert_eq!(entities.len(), 2);
            Ok(json!({"chat":{"id":-9},"message_id":12,"message_thread_id":42}))
        });
        assert_eq!(sent.ok(), Some(part.text.len()));
        assert_eq!(calls, 2);

        for (status, response) in [
            (502, b"".as_slice()),
            (400, br#"{"description":"can't parse entities"}"#),
            (400, br#"{"ok":false,"description":"Bad Request: can't parse entities"}"#),
            (400, br#"{"ok":false,"description":"Bad Request: Entity URL 'https://unknown.example.test/' is invalid: Wrong HTTP URL"}"#),
            (400, br#"{"ok":false,"description":"Chat not found"}"#),
            (403, br#"{"ok":false,"description":"Forbidden"}"#),
            (429, br#"{"ok":false,"parameters":{"retry_after":33}}"#),
        ] {
            let mut attempts = 0;
            assert!(send_text(chat, part, |_, _| {
                attempts += 1;
                answer(status, response)
            })
            .is_err());
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn rich_retry_keeps_markdown_and_advances_by_the_original_bytes() {
        let text = "**Result** [local](http://localhost:3000/) [bad](https://bad.example.test) [ok](https://example.test)";
        let mut calls = 0;
        let result = send_text(Address::Group(-9), text.into(), |method, body| {
            calls += 1;
            assert_eq!(method, "sendRichMessage");
            let markdown = &body["rich_message"]["markdown"];
            if calls == 1 {
                assert_eq!(
                    markdown,
                    "**Result** local [bad](https://bad.example.test) [ok](https://example.test)"
                );
                return answer(400, br#"{"ok":false,"description":"Bad Request: Entity URL 'https://bad.example.test/' is invalid: Wrong HTTP URL"}"#);
            }
            assert_eq!(markdown, "**Result** local bad [ok](https://example.test)");
            Ok(json!({"chat":{"id":-9},"message_id":123}))
        });
        assert_eq!(result.ok(), Some(text.len()));
        assert_eq!(calls, 2);
    }

    #[test]
    fn rich_retry_matches_a_malformed_url_then_tries_plain_once() {
        let text = "**Result** [bad](https://example.test:99999) [ok](https://example.test)";
        let mut calls = 0;
        let result = send_text(Address::Group(-9), text.into(), |method, body| {
            calls += 1;
            if calls == 3 {
                assert_eq!(method, "sendMessage");
                assert_eq!(
                    body,
                    json!({"chat_id":-9,"text":"Result bad ok (https://example.test)","link_preview_options":{"is_disabled":true}})
                );
                return answer(400, br#"{"ok":false,"error_code":400}"#);
            }
            assert_eq!(method, "sendRichMessage");
            if calls == 2 {
                assert_eq!(
                    body["rich_message"]["markdown"],
                    "**Result** bad [ok](https://example.test)"
                );
            }
            answer(400, br#"{"ok":false,"description":"Bad Request: Entity URL 'https://example.test:99999' is invalid: Wrong HTTP URL"}"#)
        });
        assert!(result.is_err());
        assert_eq!(calls, 3);
    }

    #[test]
    fn plain_after_link_correction_keeps_topic_heading_and_original_bytes() {
        for update in [false, true] {
            let text = "💭 Progress\n**Result** [bad](https://bad.example.test/) `a_b`";
            let chat = Address::Topic {
                group: -9,
                thread: 42,
            };
            let mut calls = 0;
            let result = send_text(
                chat,
                Part {
                    link: None,
                    text,
                    heading: true,
                    update,
                },
                |method, body| {
                    calls += 1;
                    assert_eq!(body["message_thread_id"], 42);
                    assert_eq!(body["disable_notification"] == true, update);
                    if calls == 1 {
                        return answer(400, br#"{"ok":false,"description":"Bad Request: Entity URL 'https://bad.example.test/' is invalid: Wrong HTTP URL"}"#);
                    }
                    assert!(!body.to_string().contains("bad.example.test"));
                    if calls == 2 {
                        assert!(
                            body.get("rich_message").is_some() || body.get("entities").is_some()
                        );
                        return answer(
                            400,
                            br#"{"ok":false,"description":"Bad Request: can't parse entities"}"#,
                        );
                    }
                    assert_eq!(method, "sendMessage");
                    assert_eq!(body["chat_id"], -9);
                    assert_eq!(body["text"], "💭 Progress\nResult bad a_b");
                    assert_eq!(body["link_preview_options"]["is_disabled"], true);
                    assert!(body.get("entities").is_none());
                    assert!(body.get("parse_mode").is_none());
                    Ok(json!({"chat":{"id":-9},"message_id":12,"message_thread_id":42}))
                },
            );
            assert_eq!(result.ok(), Some(text.len()));
            assert_eq!(calls, 3);
        }
    }

    #[test]
    fn precleaned_rich_fallback_counts_a_utf16_limited_original_prefix() {
        let text = format!(
            "**Test** [local](http://localhost:3000/) {}",
            "🚀".repeat(3000)
        );
        let mut calls = 0;
        let result = send_text(Address::Group(-9), text.as_str().into(), |method, body| {
            calls += 1;
            assert!(!body.to_string().contains("localhost"));
            if calls == 1 {
                assert_eq!(method, "sendRichMessage");
                return answer(
                    400,
                    br#"{"ok":false,"description":"Bad Request: can't parse entities"}"#,
                );
            }
            assert_eq!(method, "sendMessage");
            let prefix = prefix(&text, 4096);
            assert_eq!(
                body["text"],
                format!("Test local {}", prefix.split_once(") ").unwrap().1)
            );
            assert!(body.get("entities").is_none());
            Ok(json!({"chat":{"id":-9},"message_id":12}))
        });
        assert_eq!(result.ok(), Some(prefix(&text, 4096).len()));
        assert_eq!(calls, 2);
    }

    #[test]
    fn uncertain_or_non_format_errors_after_link_correction_are_never_replayed() {
        for (status, response) in [
            (502, b"".as_slice()),
            (200, br#"{"ok":true,"result":{}}"#),
            (400, br#"{"description":"can't parse entities"}"#),
            (403, br#"{"ok":false,"description":"Forbidden"}"#),
            (429, br#"{"ok":false,"parameters":{"retry_after":33}}"#),
        ] {
            let mut calls = 0;
            let text = "**Test** [bad](https://bad.example.test/)";
            let result = send_text(Address::Group(-9), text.into(), |_, _| {
                calls += 1;
                if calls == 1 {
                    return answer(400, br#"{"ok":false,"description":"Bad Request: Entity URL 'https://bad.example.test/' is invalid: Wrong HTTP URL"}"#);
                }
                answer(status, response)
            });
            assert!(result.is_err());
            assert_eq!(calls, 2);
        }
    }

    #[test]
    fn a_generic_formatting_error_never_resends_raw_markdown() {
        for text in ["**strong** [ok](https://example.test)", "| a | b |"] {
            let mut attempts = 0;
            let result = send_text(Address::Group(-9), text.into(), |method, _| {
                attempts += 1;
                assert_eq!(method, "sendRichMessage");
                if text.starts_with('|') {
                    answer(400, br#"{"ok":false,"error_code":400}"#)
                } else {
                    answer(
                        400,
                        br#"{"ok":false,"description":"Bad Request: can't parse entities"}"#,
                    )
                }
            });
            assert!(result.is_err());
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn rich_markdown_passes_through_and_fallback_uses_entities() {
        let ack = || Ok(json!({"chat":{"id":-9},"message_id":123}));
        for text in [
            "**strong**",
            "_em_",
            "`a_b`",
            "# Heading",
            "1. abc",
            "> quote",
            "[link](https://example.test)",
            "| a | b |",
            "~~done~~",
        ] {
            let result = send_text(Address::Group(-9), text.into(), |method, body| {
                assert_eq!(method, "sendRichMessage");
                assert_eq!(body, json!({"chat_id":-9,"rich_message":{"markdown":text}}));
                ack()
            });
            assert_eq!(result.ok(), Some(text.len()));
        }
        let text = format!("```rust\n{}\n```", "🚀".repeat(3000));
        let api = Telegram::new(format!("1:{}", "a".repeat(32))).unwrap();
        assert_eq!(api.parts(&text), vec![text.as_str()]);
        let mut calls = Vec::new();
        let result = send_text(Address::Group(-9), text.as_str().into(), |method, body| {
            calls.push(method.to_owned());
            if calls.len() == 1 {
                answer(400, br#"{"ok":false,"error_code":400}"#)
            } else {
                assert_eq!(body["text"], "🚀".repeat(2044));
                assert_eq!(
                    body["entities"],
                    json!([{"type":"pre","offset":0,"length":4088}])
                );
                ack()
            }
        });
        assert_eq!(calls, ["sendRichMessage", "sendMessage"]);
        assert_eq!(result.ok(), Some(prefix(&text, 4096).len()));
        for code in [401, 403, 429, 500] {
            let mut attempts = 0;
            assert!(send_text(Address::Group(-9), "**test**".into(), |_, _| {
                attempts += 1;
                answer(code, br#"{"ok":false}"#)
            })
            .is_err());
            assert_eq!(attempts, 1);
        }
        assert!(matches!(
            send_text(Address::Group(-9), "plain".into(), |method, body| {
                assert_eq!(method, "sendMessage");
                assert_eq!(body["text"], "plain");
                Ok(json!({"chat":{"id":-10},"message_id":123}))
            }),
            Err(PostFailure::Unknown(_))
        ));
    }
}
