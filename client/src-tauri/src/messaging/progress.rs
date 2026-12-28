//! Owner-only progress controls. The polling cursor and the setting are
//! committed together. A card is short lived and is not an access grant.
mod picker;
use super::*;
use crate::native_text::render_in;
use picker::{Page, Target};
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
    pub action: Action,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Change { group: bool, choice: Option<bool> },
    Pick(usize),
    Previous,
    Next,
    Back,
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
    view: View,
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

    fn initial_view(&self, address: Address, russian: bool) -> Option<View> {
        let settings = self.progress_settings(address);
        if settings.chat.is_some() || settings.group.is_some() {
            Some(View::Edit {
                address,
                settings,
                origin: None,
            })
        } else if address.private() {
            Some(View::Choose(self.store.progress_page(0, russian)))
        } else {
            None
        }
    }

    fn apply_press(&mut self, r: &Request, p: &Press) -> Option<(View, bool)> {
        let index = self.store.progress_panels.iter().position(|panel| {
            panel.ticket == p.ticket
                && panel.address == r.chat
                && panel.message == r.message
                && panel.expires > Instant::now()
        })?;
        let panel = &self.store.progress_panels[index];
        // An unlinked owner thread can become a session between taps. Never
        // apply an old selection under that new binding, or vice versa.
        let picker =
            r.chat.private() && !self.store.links.iter().any(|link| link.chat.id == r.chat);
        if r.chat.private()
            && self
                .store
                .links
                .iter()
                .any(|link| link.chat.id == r.chat && link.paused)
        {
            return None;
        }
        let next = match &panel.view {
            View::Choose(page) if picker => {
                if *page != self.store.progress_page(page.index, r.russian) {
                    return None;
                }
                match p.action {
                    Action::Pick(i) => {
                        let target = page.entries.get(i)?.clone();
                        View::Edit {
                            address: target.address,
                            settings: self.progress_settings(target.address),
                            origin: Some((page.index, target)),
                        }
                    }
                    Action::Next if page.more => {
                        View::Choose(self.store.progress_page(page.index + 1, r.russian))
                    }
                    Action::Previous if page.index > 0 => {
                        View::Choose(self.store.progress_page(page.index - 1, r.russian))
                    }
                    _ => return None,
                }
            }
            View::Edit {
                address,
                settings,
                origin,
            } if picker == origin.is_some() => {
                let address = *address;
                let origin = origin.clone();
                if let Some((page, item)) = &origin {
                    if matches!(p.action, Action::Back) {
                        let view = View::Choose(self.store.progress_page(*page, r.russian));
                        self.store.progress_panels.remove(index);
                        return Some((view, false));
                    }
                    if !self
                        .store
                        .progress_page(*page, r.russian)
                        .entries
                        .contains(item)
                    {
                        return None;
                    }
                }
                let Action::Change { group, choice } = p.action else {
                    return None;
                };
                if self.progress_settings(address) != *settings {
                    return None;
                }
                if group {
                    settings.group.as_ref()?;
                    self.change_group_updates(address.group(), choice);
                } else {
                    let (key, _, _) = settings.chat.as_ref()?;
                    let key = key.clone();
                    let link = self
                        .store
                        .links
                        .iter_mut()
                        .find(|l| l.key == key && l.chat.id == address && !l.paused)?;
                    link.update_override = choice;
                    self.revoke_updates(|l| l.key == key);
                }
                View::Edit {
                    address,
                    settings: self.progress_settings(address),
                    origin,
                }
            }
            _ => return None,
        };
        self.store.progress_panels.remove(index);
        Some((next, matches!(p.action, Action::Change { .. })))
    }

    pub(super) fn progress_request(&mut self, r: Request, now: i64) -> Result<bool> {
        self.activation.check()?;
        let t = |message| render_in(&message, r.russian);
        let Some(account) = self.store.account.as_ref() else {
            return Ok(false);
        };
        let authorized = account.owner.id == r.actor
            && (!r.chat.private() || r.chat.group() == r.actor)
            && r.bot
                .as_ref()
                .is_none_or(|b| account.bot.name.eq_ignore_ascii_case(b))
            && r.press.as_ref().is_none_or(|p| p.author == account.bot.id);
        let (view, changed) = if let Some(p) = &r.press {
            match authorized.then(|| self.apply_press(&r, p)).flatten() {
                Some((view, changed)) => (Some(view), changed),
                None => (None, false),
            }
        } else {
            if !authorized
                || r.date.abs_diff(now) > 600
                || self.store.links.iter().any(|l| {
                    l.chat.id == r.chat
                        && (l.paused || r.message <= l.input_after.max(l.chat.message))
                })
            {
                return Ok(false);
            }
            let Some(view) = self.initial_view(r.chat, r.russian) else {
                return Ok(false);
            };
            (Some(view), false)
        };
        self.persist()?;
        self.activation.check()?;
        if changed {
            if let Some(changed) = &self.settings_changed {
                changed();
            }
        }
        let api = self.api.as_ref().ok_or(LOCKED)?;
        if let Some(p) = &r.press {
            let answer = if !authorized {
                t(text!("Only the bot owner can change progress settings."))
            } else if view.is_none() {
                t(text!("This menu has expired. Send /progress again."))
            } else if changed {
                t(text!("Progress settings saved."))
            } else {
                String::new()
            };
            let _ = api.answer_button(&p.id, &answer);
            self.activation.check()?;
        }
        let Some(view) = view else { return Ok(true) };
        let ticket = Uuid::new_v4().simple().to_string();
        let card = match &view {
            View::Choose(page) => page.card(&r, &ticket),
            View::Edit {
                address,
                settings,
                origin,
            } => {
                let mut card = settings.card(&r, &ticket, *address, origin.is_some());
                if let Some((_, target)) = origin {
                    card.text = format!("{}\n\n{}", target.label, card.text);
                    card.buttons.push(vec![(
                        t(text!("Choose another chat")),
                        format!("zp:{ticket}:back"),
                    )]);
                }
                card.link = self
                    .store
                    .links
                    .iter()
                    .find(|l| !l.paused && l.chat.id == *address)
                    .and_then(|l| l.id.link(None));
                card
            }
        };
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
                view,
                expires: Instant::now() + Duration::from_secs(600),
            });
        }
        Ok(true)
    }
}

enum View {
    Choose(Page),
    Edit {
        address: Address,
        settings: Settings,
        origin: Option<(usize, Target)>,
    },
}

impl Settings {
    fn card(&self, r: &Request, ticket: &str, address: Address, selected: bool) -> collect::Card {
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
            let here = if selected {
                t(text!("Selected session"))
            } else if address.thread().is_some() {
                t(text!("This topic"))
            } else {
                t(text!("This chat"))
            };
            lines.push(format!("{here} — {} ({source})", state(*enabled)));
            let (on, off) = if selected {
                (
                    t(text!("Enable for session")),
                    t(text!("Disable for session")),
                )
            } else {
                (t(text!("Enable here")), t(text!("Disable here")))
            };
            buttons.push(vec![
                button(on, "on", *choice == Some(true)),
                button(off, "off", *choice == Some(false)),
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
