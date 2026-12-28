//! Inline keyboards act on the bot's own progress message. The opaque ticket
//! alone never conveys authority to another participant, group or topic.
use super::super::progress::{Action as Progress, Press, Request};
use super::*;
use crate::messaging::collect::{Action, Card, Control};

pub(super) fn russian(user: &Value) -> bool {
    user["language_code"]
        .as_str()
        .is_some_and(|s| s.split('-').next() == Some("ru"))
}

pub(super) fn progress(m: &Value, chat: Address, actor: i64) -> Option<Event> {
    let cmd = m["text"].as_str()?.trim();
    let (verb, bot) = cmd
        .split_once('@')
        .map_or((cmd, None), |(v, b)| (v, Some(b.to_owned())));
    if verb != "/progress"
        || bot.as_ref().is_some_and(|b| {
            b.is_empty()
                || b.len() > 64
                || !b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return None;
    }
    Some(Event::Progress(Request {
        chat,
        actor,
        date: m["date"].as_i64()?,
        message: m["message_id"].as_i64().filter(|v| *v > 0)?,
        bot,
        russian: russian(&m["from"]),
        press: None,
    }))
}

pub(super) fn callback(query: &Value) -> Option<Event> {
    let message = &query["message"];
    let bot = &message["from"];
    if bot["is_bot"] != true || query["from"]["is_bot"] != false {
        return None;
    }
    let group = message["chat"]["id"].as_i64()?;
    let chat = if group >= 0 {
        if group == 0 || message["chat"]["type"] != "private" || query["from"]["id"] != group {
            return None;
        }
        Address::Private {
            owner: group,
            thread: if message["is_topic_message"] == true {
                message["message_thread_id"].as_i64().filter(|v| *v > 1)?
            } else if message["message_thread_id"].is_null() {
                0
            } else {
                return None;
            },
        }
    } else if message["is_topic_message"] == true {
        Address::Topic {
            group,
            thread: message["message_thread_id"].as_i64().filter(|v| *v > 1)?,
        }
    } else {
        Address::Group(group)
    };
    let (prefix, data) = query["data"].as_str()?.split_once(':')?;
    let (ticket, verb) = data.split_once(':')?;
    if ticket.len() != 32 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if prefix == "zp" {
        if !message["chat"]["username"].is_null() && group < 0 || access::forward(message).is_some()
        {
            return None;
        }
        let change = |group, choice| Progress::Change { group, choice };
        let action = match verb {
            "on" => change(false, Some(true)),
            "off" => change(false, Some(false)),
            "reset" => change(false, None),
            "all-on" => change(true, Some(true)),
            "all-off" => change(true, Some(false)),
            "all-reset" => change(true, None),
            "prev" => Progress::Previous,
            "next" => Progress::Next,
            "back" => Progress::Back,
            _ => Progress::Pick(verb.strip_prefix("pick")?.parse().ok()?),
        };
        return Some(Event::Progress(Request {
            chat,
            actor: query["from"]["id"].as_i64().filter(|v| *v > 0)?,
            message: message["message_id"].as_i64().filter(|v| *v > 0)?,
            date: 0,
            bot: None,
            russian: russian(&query["from"]),
            press: Some(Press {
                id: query["id"].as_str()?.to_owned(),
                ticket: ticket.into(),
                author: bot["id"].as_i64()?,
                action,
            }),
        }));
    }
    if prefix != "z1" || (chat.private() && chat.thread().is_none()) {
        return None;
    }
    Some(Event::Control(Control {
        chat,
        date: 0,
        actor: query["from"]["id"].as_i64().filter(|v| *v > 0)?,
        message: message["message_id"].as_i64()?,
        action: match verb {
            "send" => Action::Send,
            "hold" => Action::Hold,
            "cancel" => Action::Cancel,
            "retry" => Action::Retry,
            _ => return None,
        },
        callback: Some((
            query["id"].as_str()?.to_owned(),
            ticket.into(),
            bot["id"].as_i64()?,
        )),
        bot: None,
    }))
}

pub(super) fn command(m: &Value, chat: Address, actor: i64) -> Option<Event> {
    let cmd = m["text"].as_str()?.trim();
    let (verb, bot) = cmd
        .split_once('@')
        .map_or((cmd, None), |(v, b)| (v, Some(b.to_owned())));
    let action = match verb {
        "/collect" => Action::Hold,
        "/send" => Action::Send,
        "/cancel" => Action::Cancel,
        _ => return None,
    };
    Some(Event::Control(Control {
        chat,
        actor,
        date: m["date"].as_i64()?,
        message: m["message_id"].as_i64()?,
        action,
        callback: None,
        bot,
    }))
}

impl Telegram {
    pub(super) fn write_card(
        &self,
        chat: Address,
        id: Option<i64>,
        card: &Card,
    ) -> std::result::Result<i64, PostFailure> {
        let keyboard = card
            .buttons
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(label, data)| json!({"text":label,"callback_data":data}))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut body = json!({"chat_id":chat.group(),"text":card.text,"reply_markup":{"inline_keyboard":keyboard}});
        if let Some(link) = &card.link {
            if let Some(rows) = body["reply_markup"]["inline_keyboard"].as_array_mut() {
                rows.push(visit_row(link));
            }
        }
        if let Some(id) = id {
            body["message_id"] = json!(id);
            self.request("editMessageText", body)?;
            return Ok(id);
        }
        if let Some(message) = card.reply_to {
            body["reply_parameters"] =
                json!({"message_id":message,"allow_sending_without_reply":true});
        }
        body["disable_notification"] = json!(true);
        let sent = self.request("sendMessage", address(chat, body))?;
        verify_message(chat, &sent)?;
        sent["message_id"]
            .as_i64()
            .filter(|id| *id > 0 && sent["chat"]["id"] == chat.group())
            .ok_or(PostFailure::Unknown(UNAVAILABLE))
    }
}
