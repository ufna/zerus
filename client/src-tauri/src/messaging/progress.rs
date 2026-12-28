//! Owner-only progress controls. The polling cursor and the setting are
//! committed together. A card is short lived and is not an access grant.
use super::*;
use crate::native_text::render_in;
use zerus_client_core::text;

#[derive(Clone)]
pub(super) struct Request {
    pub chat: Address,
    pub actor: i64,
    pub message: i64,
    pub date: i64,
    pub bot: Option<String>,
    pub russian: bool,
    pub press: Option<Press>,
}

#[derive(Clone)]
pub(super) struct Press {
    pub id: String,
    pub ticket: String,
    pub author: i64,
    pub group: bool,
    pub choice: Option<bool>,
}

#[derive(PartialEq)]
struct Settings {
    // Opaque keys change on rebind even if the group or topic is reused.
    chat: Option<(String, Option<bool>, bool)>,
    group: Option<(String, Option<bool>)>,
}

pub(super) struct Panel {
    ticket: String,
    address: Address,
    message: i64,
    settings: Settings,
    expires: Instant,
}

#[derive(Serialize)]
pub(super) struct GroupRule {
    key: String,
    title: String,
    enabled: bool,
}

impl Store {
    // A single Telegram forum can serve several projects. Its rule follows
    // the actual destination, including topics left after removing a default.
    pub(super) fn progress_group(&self, group: i64) -> Option<(&str, &str)> {
        self.forums
            .iter()
            .find(|f| f.group == group)
            .map(|f| (f.key.as_str(), f.title.as_str()))
            .or_else(|| {
                self.links
                    .iter()
                    .find(|l| matches!(l.chat.id, Address::Topic {group: g, ..} if g == group))
                    .map(|l| (l.key.as_str(), l.chat.title.as_str()))
            })
    }

    pub(super) fn prune_group_updates(&mut self) {
        self.group_updates.retain(|group, _| {
            self.forums.iter().any(|f| f.group == *group)
                || self
                    .links
                    .iter()
                    .any(|l| matches!(l.chat.id, Address::Topic {group: g, ..} if g == *group))
        });
    }

    pub(super) fn group_rules(&self) -> Vec<GroupRule> {
        self.group_updates
            .iter()
            .filter_map(|(&group, &enabled)| {
                let (key, title) = self.progress_group(group)?;
                Some(GroupRule {
                    key: key.to_owned(),
                    title: title.to_owned(),
                    enabled,
                })
            })
            .collect()
    }
}

impl<A: Adapter, H: Sessions> Worker<A, H> {
    pub(super) fn change_group_updates(&mut self, group: i64, choice: Option<bool>) {
        if let Some(value) = choice {
            self.store.group_updates.insert(group, value);
        } else {
            self.store.group_updates.remove(&group);
        }
        self.revoke_updates(|l| l.chat.id.group() == group && l.update_override.is_none());
    }

    fn progress_settings(&self, chat: Address) -> Settings {
        let group = chat.group();
        let link = self
            .store
            .links
            .iter()
            .find(|l| l.chat.id == chat && !l.paused);
        Settings {
            chat: link.map(|l| {
                (
                    l.key.clone(),
                    l.update_override,
                    self.resolve_updates(&l.id, group, l.update_override),
                )
            }),
            group: self.store.progress_group(group).map(|(key, _)| {
                (
                    key.to_owned(),
                    self.store.group_updates.get(&group).copied(),
                )
            }),
        }
    }

    fn apply_press(&mut self, r: &Request, p: &Press, current: &Settings) -> bool {
        let Some(index) = self.store.progress_panels.iter().position(|panel| {
            panel.ticket == p.ticket
                && panel.address == r.chat
                && panel.message == r.message
                && panel.expires > Instant::now()
                && panel.settings == *current
        }) else {
            return false;
        };
        if p.group {
            if current.group.is_none() {
                return false;
            }
            self.change_group_updates(r.chat.group(), p.choice);
        } else {
            let Some((key, _, _)) = &current.chat else {
                return false;
            };
            let Some(link) = self
                .store
                .links
                .iter_mut()
                .find(|l| l.key == *key && l.chat.id == r.chat && !l.paused)
            else {
                return false;
            };
            link.update_override = p.choice;
            // Publish takes the fresh baseline. Never block a button on SSH.
            self.revoke_updates(|l| l.key == *key);
        }
        self.store.progress_panels.remove(index);
        true
    }

    pub(super) fn progress_request(&mut self, r: Request, now: i64) -> Result<bool> {
        self.activation.check()?;
        let t = |message| render_in(&message, r.russian);
        let authorized = self.store.account.as_ref().is_some_and(|a| {
            a.owner.id == r.actor
                && r.bot
                    .as_ref()
                    .is_none_or(|b| a.bot.name.eq_ignore_ascii_case(b))
                && r.press.as_ref().is_none_or(|p| p.author == a.bot.id)
        });
        if self.store.account.is_none() || (!authorized && r.press.is_none()) {
            return Ok(false);
        }
        let mut settings = self.progress_settings(r.chat);
        let mut show = authorized && (settings.chat.is_some() || settings.group.is_some());
        let mut response = None;
        if let Some(p) = &r.press {
            show = show && self.apply_press(&r, p, &settings);
            response = Some(if !authorized {
                t(text!("Only the bot owner can change progress settings."))
            } else if !show {
                t(text!("This menu has expired. Send /progress again."))
            } else {
                settings = self.progress_settings(r.chat);
                t(text!("Progress settings saved."))
            });
        } else {
            show &=
                r.date.abs_diff(now) <= 600
                    && !self.store.links.iter().any(|l| {
                        l.chat.id == r.chat && r.message <= l.input_after.max(l.chat.message)
                    });
        }
        if !show && r.press.is_none() {
            return Ok(false);
        }
        self.persist()?;
        self.activation.check()?;
        if show && r.press.is_some() {
            if let Some(changed) = &self.settings_changed {
                changed();
            }
        }
        let api = self.api.as_ref().ok_or(LOCKED)?;
        if let (Some(p), Some(answer)) = (&r.press, response) {
            let _ = api.answer_button(&p.id, &answer);
            self.activation.check()?;
        }
        if !show {
            return Ok(true);
        }
        let ticket = Uuid::new_v4().simple().to_string();
        let mut card = settings.card(&r, &ticket);
        card.link = self
            .store
            .links
            .iter()
            .find(|l| !l.paused && l.chat.id == r.chat)
            .and_then(|l| l.id.link(None));
        let edit = r.press.as_ref().map(|_| r.message);
        // Unknown sends and edits are never replayed. A new command is safe.
        if let Ok(message) = api.card(r.chat, edit, &card) {
            let panels = &mut self.store.progress_panels;
            if panels.len() >= 16 {
                panels.pop_front();
            }
            panels.push_back(Panel {
                ticket,
                address: r.chat,
                message,
                settings,
                expires: Instant::now() + Duration::from_secs(600),
            });
        }
        Ok(true)
    }
}

impl Settings {
    fn card(&self, r: &Request, ticket: &str) -> collect::Card {
        let t = |message| render_in(&message, r.russian);
        let state = |enabled| {
            if enabled {
                t(text!("Enabled"))
            } else {
                t(text!("Disabled"))
            }
        };
        let button = |label: String, action: &str, selected: bool| {
            (
                if selected {
                    format!("✓ {label}")
                } else {
                    label
                },
                format!("zp:{ticket}:{action}"),
            )
        };
        let mut lines = vec![t(text!("Progress updates"))];
        let mut buttons = vec![];
        let group = self.group.as_ref().and_then(|(_, value)| *value);
        if let Some((_, choice, enabled)) = &self.chat {
            let source = if choice.is_some() {
                t(text!("Custom rule"))
            } else if group.is_some() {
                t(text!("Group rule"))
            } else {
                t(text!("Zerus settings"))
            };
            let here = if r.chat.thread().is_some() {
                t(text!("This topic"))
            } else {
                t(text!("This chat"))
            };
            lines.push(format!("{here} — {} ({source})", state(*enabled)));
            buttons.push(vec![
                button(t(text!("Enable here")), "on", *choice == Some(true)),
                button(t(text!("Disable here")), "off", *choice == Some(false)),
            ]);
            if choice.is_some() {
                buttons.push(vec![button(
                    if group.is_some() {
                        t(text!("Use group rule"))
                    } else {
                        t(text!("Use Zerus settings"))
                    },
                    "reset",
                    false,
                )]);
            }
        }
        if self.group.is_some() {
            let value = group
                .map(state)
                .unwrap_or_else(|| t(text!("Zerus settings")));
            lines.push(format!("{} — {value}", t(text!("Whole group"))));
            lines.push(t(text!("Group changes apply to new and existing topics. Topics with their own rule keep it.")));
            buttons.push(vec![
                button(t(text!("Enable for group")), "all-on", group == Some(true)),
                button(
                    t(text!("Disable for group")),
                    "all-off",
                    group == Some(false),
                ),
            ]);
            if group.is_some() {
                buttons.push(vec![button(
                    t(text!("Use Zerus settings for group")),
                    "all-reset",
                    false,
                )]);
            }
        }
        lines.push(t(text!("This setting does not affect final replies.")));
        collect::Card {
            text: lines.join("\n\n"),
            buttons,
            reply_to: r.press.is_none().then_some(r.message),
            link: None,
        }
    }
}
