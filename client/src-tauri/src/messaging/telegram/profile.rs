//! Private bot menu and one-time public profile setup. Only the built-in
//! artwork and localized copy below can be published by the renderer.
use super::super::{
    profile::{Avatar, Request, Role, Step},
    Binding,
};
use super::*;
use crate::native_text::render_in;
use zerus_client_core::text;

pub(super) fn parse(m: &Value, actor: i64) -> Option<Request> {
    let cmd = m["text"].as_str()?.trim();
    let (verb, bot) = cmd
        .split_once('@')
        .map_or((cmd, None), |(v, b)| (v, Some(b.to_owned())));
    if !matches!(verb, "/start" | "/help")
        || bot.as_ref().is_some_and(|b| {
            b.len() > 64
                || b.is_empty()
                || !b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return None;
    }
    Some(Request {
        actor,
        bot,
        date: m["date"].as_i64()?,
        russian: m["from"]["language_code"]
            .as_str()
            .is_some_and(|l| l.split('-').next() == Some("ru")),
        help: verb == "/help",
        unlinked: None,
    })
}

pub(in crate::messaging) fn menu_body(req: &Request, role: Role, links: &[Binding]) -> Value {
    let ru = req.russian;
    let t = |msg| render_in(&msg, ru);
    let mut keys = Vec::new();
    let mut lines = if req.unlinked.is_some() {
        vec![t(text!("Nothing was sent. This thread is not connected to a session. Open a connected chat and resend your message there."))]
    } else {
        vec![t(text!("I connect Telegram with AI agents in Zerus ADE."))]
    };
    if role == Role::Visitor {
        lines.push(t(text!("Send a task from your phone and get the result in the same chat. Install Zerus to connect your own agents, or ask the owner for access to an existing session.")));
        keys.push(json!([{"text":t(text!("Get started with Zerus")),"url":"https://zerus.dev/#download"}]));
        keys.push(json!([{"text":t(text!("Explore Zerus ADE")),"url":"https://zerus.dev/"}]));
    } else {
        if role == Role::Owner {
            let active = links.iter().rev().filter(|l| !l.paused && !l.uncertain);
            let count = active.clone().count();
            if count == 0 {
                lines.push(t(text!("You own this bot. In Zerus, open a session and choose External Chat to connect a group or topic.")));
            } else {
                if req.unlinked.is_none() {
                    lines.push(t(text!("You own this bot. Connected sessions: %1. Open a recent chat below or use External Chat in Zerus to manage access.",count.to_string())));
                }
                for link in active.take(5) {
                    let chat = &link.chat;
                    let name = chat
                        .topic
                        .as_ref()
                        .map_or(chat.title.as_str(), |v| v.name.as_str());
                    let label: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
                    if !label.trim().is_empty() {
                        keys.push(json!([{"text":label,"url":open(chat)}]));
                    }
                }
            }
        } else {
            lines.push(t(text!("You have access. Send text, photos or files in the connected group or topic. Private messages here do not go to an agent.")));
        }
        if req.help || role != Role::Owner {
            lines.push(t(text!("In a session chat, use /collect to combine messages, /send to send them now or /cancel to discard the batch.")));
        }
        if role == Role::Manager {
            lines.push(t(text!("Where you manage guests, reply to a person's message with /allow or /revoke. You and the bot must both be Telegram group administrators.")));
        }
        if role == Role::Owner {
            lines.push(t(text!("Send /progress here to choose a group or session. In a connected topic, /progress opens its settings.")));
        }
        keys.push(json!([{"text":t(text!("Zerus guide")),"url":"https://github.com/ufna/zerus/blob/main/docs/reference.md#telegram-and-external-chat"},{"text":"zerus.dev","url":"https://zerus.dev/"}]));
    }
    let body = json!({"chat_id":req.actor,"text":lines.join("\n\n"),"link_preview_options":{"is_disabled":true},
        "reply_markup":{"inline_keyboard":keys}});
    if let Some(chat) = req.unlinked {
        let mut body = address(chat, body);
        body["disable_notification"] = json!(true);
        body
    } else {
        body
    }
}

#[derive(Clone, Copy)]
enum Field {
    Short,
    Description,
    Private,
    Groups,
}

const FIELDS: [Field; 4] = [
    Field::Short,
    Field::Description,
    Field::Private,
    Field::Groups,
];
const LANGUAGES: [&str; 2] = ["", "ru"];
const TOTAL: usize = FIELDS.len() * LANGUAGES.len();
// A scoped menu would hide a custom default menu set through BotFather.
const INSPECTIONS: usize = TOTAL + LANGUAGES.len();

fn field_request(index: usize, write: bool) -> (&'static str, Value) {
    let language = LANGUAGES[index / FIELDS.len()];
    let t = |msg| render_in(&msg, language == "ru");
    let mut args = json!({"language_code":language});
    let method = match FIELDS[index % FIELDS.len()] {
        Field::Short => {
            if write {
                args["short_description"] = json!(t(text!(
                    "Chat with your Zerus ADE agents from Telegram. https://zerus.dev"
                )));
                "setMyShortDescription"
            } else {
                "getMyShortDescription"
            }
        }
        Field::Description => {
            if write {
                args["description"]=json!(t(text!("I connect Telegram to your Zerus ADE sessions. Send your agent a task, a screenshot or a file in a linked chat and get the reply there. Press Start to see what you can do. Explore Zerus at https://zerus.dev")));
                "setMyDescription"
            } else {
                "getMyDescription"
            }
        }
        field => {
            let private = matches!(field, Field::Private);
            args["scope"] =
                json!({"type":if private {"all_private_chats"} else {"all_group_chats"}});
            if write {
                args["commands"] = if private {
                    json!([
                        {"command":"start","description":t(text!("Open the Zerus bot menu"))},
                        {"command":"help","description":t(text!("Learn how to use Zerus in Telegram"))},
                        {"command":"progress","description":t(text!("Manage progress updates in a linked topic"))}
                    ])
                } else {
                    json!([
                        {"command":"collect","description":t(text!("Collect several messages for one task"))},
                        {"command":"send","description":t(text!("Send the collected messages now"))},
                        {"command":"cancel","description":t(text!("Discard the collected messages"))},
                        {"command":"progress","description":t(text!("Manage progress updates here or for the group"))}
                    ])
                };
                "setMyCommands"
            } else {
                "getMyCommands"
            }
        }
    };
    (method, args)
}

fn artifact(avatar: Avatar) -> &'static [u8] {
    match avatar {
        Avatar::Original => include_bytes!("avatars/original.jpg"),
        Avatar::Carapace => include_bytes!("avatars/carapace.jpg"),
        Avatar::Watcher => include_bytes!("avatars/watcher.jpg"),
        Avatar::Shadow => include_bytes!("avatars/shadow.jpg"),
        Avatar::HoodArmor => include_bytes!("avatars/hood_armor.jpg"),
        Avatar::Larva => include_bytes!("avatars/larva.jpg"),
        Avatar::Squint => include_bytes!("avatars/squint.jpg"),
        Avatar::Ambush => include_bytes!("avatars/ambush.jpg"),
        Avatar::Crest => include_bytes!("avatars/crest.jpg"),
        Avatar::Sting => include_bytes!("avatars/sting.jpg"),
        Avatar::Mark => include_bytes!("avatars/mark.jpg"),
        Avatar::Chat => include_bytes!("avatars/chat.jpg"),
        Avatar::Pilot => include_bytes!("avatars/pilot.jpg"),
        Avatar::Jade => include_bytes!("avatars/jade.jpg"),
        Avatar::Orbit => include_bytes!("avatars/orbit.jpg"),
        Avatar::Frost => include_bytes!("avatars/frost.jpg"),
        Avatar::Chitin => include_bytes!("avatars/chitin.jpg"),
        Avatar::Prism => include_bytes!("avatars/prism.jpg"),
        Avatar::Flame => include_bytes!("avatars/flame.jpg"),
        Avatar::Platinum => include_bytes!("avatars/platinum.jpg"),
        Avatar::Fold => include_bytes!("avatars/fold.jpg"),
        Avatar::Buddy => include_bytes!("avatars/buddy.jpg"),
        Avatar::Flight => include_bytes!("avatars/flight.jpg"),
        Avatar::Prompt => include_bytes!("avatars/prompt.jpg"),
        Avatar::Swift => include_bytes!("avatars/swift.jpg"),
    }
}

impl Telegram {
    pub(super) fn send_menu(&self, req: &Request, role: Role, links: &[Binding]) -> Result<()> {
        let message = self.call("sendMessage", menu_body(req, role, links))?;
        if message["chat"]["id"] != req.actor || !message["message_id"].is_i64() {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }

    fn upload_avatar(&self, avatar: Avatar) -> Result<Value> {
        let boundary = uuid::Uuid::new_v4().simple().to_string();
        let file = Attachment {
            name: "zerus.jpg".into(),
            mime: "image/jpeg".into(),
            bytes: artifact(avatar).into(),
            reference: String::new(),
        };
        let mut body = Vec::with_capacity(file.bytes.len() + 512);
        media::text_part(
            &mut body,
            &boundary,
            "photo",
            r#"{"type":"static","photo":"attach://avatar"}"#,
        );
        media::file_part(&mut body, &boundary, "avatar", &file);
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        self.call_with("setMyProfilePhoto", || {
            self.request_bytes(
                "setMyProfilePhoto",
                &format!("multipart/form-data; boundary={boundary}"),
                &body,
                Duration::from_secs(12),
            )
        })
    }

    pub(super) fn apply_profile(&self, step: Step, avatar: Avatar) -> Result<Step> {
        match step {
            // Only extend the previous exact stock command list. Never
            // replace a custom scope or reapply an avatar during an upgrade.
            Step::CheckMenu(i) | Step::AppendMenu(i) if i < 2 * LANGUAGES.len() => {
                let field = (i / 2) * FIELDS.len() + 2 + i % 2;
                let next = if i + 1 == 2 * LANGUAGES.len() {
                    Step::Synced
                } else {
                    Step::CheckMenu(i + 1)
                };
                let (_, mut desired) = field_request(field, true);
                if matches!(step, Step::CheckMenu(_)) {
                    let (method, args) = field_request(field, false);
                    let current = self.call(method, args)?;
                    desired["commands"].as_array_mut().ok_or(UNAVAILABLE)?.pop();
                    return Ok(if current == desired["commands"] {
                        Step::AppendMenu(i)
                    } else {
                        next
                    });
                }
                if self.call("setMyCommands", desired)? != true {
                    return Err(UNAVAILABLE);
                }
                Ok(next)
            }
            // Existing installations may already have their own branding.
            // Every field we would overwrite must be verifiably empty.
            Step::Inspect(0) => {
                let photos = self.call(
                    "getUserProfilePhotos",
                    json!({"user_id":self.bot_id,"limit":1}),
                )?;
                let count = photos["total_count"].as_u64().ok_or(UNAVAILABLE)?;
                Ok(if count == 0 {
                    Step::Inspect(1)
                } else {
                    Step::Preserve
                })
            }
            Step::Inspect(i) if i <= INSPECTIONS => {
                let (method, args) = if i <= TOTAL {
                    field_request(i - 1, false)
                } else {
                    (
                        "getMyCommands",
                        json!({"language_code":LANGUAGES[i-TOTAL-1],"scope":{"type":"default"}}),
                    )
                };
                let value = self.call(method, args)?;
                let empty = match method {
                    "getMyCommands" => value.as_array().ok_or(UNAVAILABLE)?.is_empty(),
                    "getMyDescription" => {
                        value["description"].as_str().ok_or(UNAVAILABLE)?.is_empty()
                    }
                    _ => value["short_description"]
                        .as_str()
                        .ok_or(UNAVAILABLE)?
                        .is_empty(),
                };
                Ok(if !empty {
                    Step::Preserve
                } else if i == INSPECTIONS {
                    Step::Apply(0)
                } else {
                    Step::Inspect(i + 1)
                })
            }
            Step::Apply(i) if i < TOTAL => {
                let (method, args) = field_request(i, true);
                if self.call(method, args)? != true {
                    return Err(UNAVAILABLE);
                }
                Ok(Step::Apply(i + 1))
            }
            Step::Apply(TOTAL) => {
                if self.upload_avatar(avatar)? != true {
                    return Err(UNAVAILABLE);
                }
                Ok(Step::Synced)
            }
            _ => Err(UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_start_commands_never_replace_a_pairing_ticket_or_accept_a_forward() {
        let mut u = json!({"message":{"chat":{"type":"private","id":9},"from":{"id":9,"is_bot":false,"language_code":"ru-RU"},"text":"/start","date":7}});
        assert!(matches!(
            decode(&u),
            Some(Event::Menu(Request {
                actor: 9,
                russian: true,
                unlinked: None,
                help: false,
                ..
            }))
        ));
        u["message"]["text"] = json!("/help@Zerus_bot");
        assert!(
            matches!(decode(&u),Some(Event::Menu(Request{bot:Some(b),help:true,..})) if b=="Zerus_bot")
        );
        for invalid in [
            "/start arg",
            "/startover",
            "/help payload",
            "/start@",
            "/start@a b",
        ] {
            u["message"]["text"] = json!(invalid);
            assert!(decode(&u).is_none());
        }
        u["message"]["text"] = json!(format!("/start {}", "a".repeat(32)));
        assert!(matches!(
            decode(&u),
            Some(Event::PairOwner(_, Person { id: 9, .. }))
        ));
        u["message"]["text"] = json!("/start");
        u["message"]["forward_origin"] = json!({"type":"hidden_user"});
        assert!(decode(&u).is_none());
        u["message"]["forward_origin"] = Value::Null;
        u["message"]["from"]["id"] = json!(7);
        assert!(decode(&u).is_none());
    }

    #[test]
    fn all_profile_assets_and_localizations_fit_telegram() {
        assert_eq!(Avatar::default(), Avatar::Shadow);
        for avatar in [
            Avatar::Original,
            Avatar::Carapace,
            Avatar::Watcher,
            Avatar::Shadow,
            Avatar::HoodArmor,
            Avatar::Larva,
            Avatar::Squint,
            Avatar::Ambush,
            Avatar::Crest,
            Avatar::Sting,
            Avatar::Mark,
            Avatar::Chat,
            Avatar::Pilot,
            Avatar::Jade,
            Avatar::Orbit,
            Avatar::Frost,
            Avatar::Chitin,
            Avatar::Prism,
            Avatar::Flame,
            Avatar::Platinum,
            Avatar::Fold,
            Avatar::Buddy,
            Avatar::Flight,
            Avatar::Prompt,
            Avatar::Swift,
        ] {
            let bytes = artifact(avatar);
            assert_eq!(
                image::guess_format(bytes).unwrap(),
                image::ImageFormat::Jpeg
            );
            let image = image::load_from_memory(bytes).unwrap();
            assert_eq!((image.width(), image.height()), (640, 640));
            let id = serde_json::to_value(avatar).unwrap();
            let id = id.as_str().unwrap();
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
            let file = dir.join(format!("src/messaging/telegram/avatars/{id}.jpg"));
            assert_eq!(std::fs::read(file).unwrap().as_slice(), bytes);
            for size in [36, 64, 72, 128] {
                let path = dir.join(format!("../public/telegram/{id}-{size}.webp"));
                assert_eq!(image::image_dimensions(path).unwrap(), (size, size));
            }
        }
        for i in 0..TOTAL {
            let (_, body) = field_request(i, true);
            for (key, limit) in [("description", 512), ("short_description", 120)] {
                if let Some(text) = body[key].as_str() {
                    assert!(text.contains("Zerus ADE") && text.contains("https://zerus.dev"));
                    assert!(text.chars().count() <= limit);
                    assert_eq!(!text.is_ascii(), body["language_code"] == "ru");
                }
            }
            if let Some(items) = body["commands"].as_array() {
                let names: Vec<_> = items
                    .iter()
                    .map(|v| v["command"].as_str().unwrap())
                    .collect();
                if body["scope"]["type"] == "all_private_chats" {
                    assert_eq!(names, ["start", "help", "progress"]);
                } else {
                    assert_eq!(names, ["collect", "send", "cancel", "progress"]);
                }
                for item in items {
                    let description = item["description"].as_str().unwrap();
                    assert!((1..=256).contains(&description.chars().count()));
                    assert_eq!(!description.is_ascii(), body["language_code"] == "ru");
                }
            }
        }
    }

    #[test]
    fn private_help_only_explains_guest_management_to_an_assigned_manager() {
        let mut req = Request {
            actor: 9,
            date: 17,
            bot: None,
            help: true,
            unlinked: None,
            russian: false,
        };
        for role in [Role::Manager, Role::Member, Role::Visitor, Role::Owner] {
            let content = menu_body(&req, role, &[]);
            let message = content["text"].as_str().unwrap();
            assert_eq!(message.contains("/allow"), role == Role::Manager);
            assert_eq!(message.contains("/collect"), role != Role::Visitor);
            assert!(content["reply_markup"]["inline_keyboard"]
                .to_string()
                .contains("zerus.dev"));
            assert_eq!(content["chat_id"], 9);
        }
        req.russian = true;
        let visitor = menu_body(&req, Role::Visitor, &[]);
        assert!(visitor["text"]
            .as_str()
            .unwrap()
            .contains("Я бот Zerus ADE"));
        assert!(visitor["reply_markup"]["inline_keyboard"]
            .to_string()
            .contains("https://zerus.dev/#download"));
    }
}
