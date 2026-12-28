//! Only the owner's private menu can address another chat. Telegram receives
//! a page-local slot, never a binding key, group ID or editable destination.
use super::*;

const SIZE: usize = 6;

#[derive(Clone, PartialEq)]
pub(super) struct Target {
    pub address: Address,
    pub label: String,
    key: String,
}

#[derive(PartialEq)]
pub(super) struct Page {
    pub index: usize,
    pub entries: Vec<Target>,
    pub more: bool,
}

fn short(name: &str, max: usize) -> String {
    name.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl Store {
    pub(super) fn progress_page(&self, index: usize, russian: bool) -> Page {
        let mut entries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let groups = self
            .forums
            .iter()
            .map(|f| f.group)
            .chain(self.links.iter().filter_map(|l| match l.chat.id {
                Address::Topic { group, .. } if !l.paused => Some(group),
                _ => None,
            }));
        for group in groups.filter(|g| seen.insert(*g)) {
            if let Some((key, title)) = self.progress_group(group) {
                entries.push(Target {
                    address: Address::Group(group),
                    key: key.to_owned(),
                    label: render_in(&text!("Group — %1", short(title, 44)), russian),
                });
            }
        }
        for link in self.links.iter().rev().filter(|l| !l.paused) {
            let chat = &link.chat;
            let name = match &chat.topic {
                Some(topic) => format!("{} / {}", short(&chat.title, 18), short(&topic.name, 34)),
                None => short(&chat.title, 52),
            };
            entries.push(Target {
                address: chat.id,
                key: link.key.clone(),
                label: name,
            });
        }
        let index = index.min(entries.len().saturating_sub(1) / SIZE);
        let more = entries.len() > (index + 1) * SIZE;
        Page {
            index,
            entries: entries.into_iter().skip(index * SIZE).take(SIZE).collect(),
            more,
        }
    }
}

impl Page {
    pub(super) fn card(&self, r: &Request, ticket: &str) -> collect::Card {
        let t = |message| render_in(&message, r.russian);
        let text = if self.entries.is_empty() {
            t(text!(
                "No connected sessions or groups. Open External Chat in Zerus to connect one."
            ))
        } else {
            t(text!("Progress updates\n\nChoose a group or session. This private thread only changes settings. It does not send messages to an agent."))
        };
        let mut buttons: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, item)| vec![(item.label.clone(), format!("zp:{ticket}:pick{i}"))])
            .collect();
        let mut nav = Vec::new();
        if self.index > 0 {
            nav.push((t(text!("Previous")), format!("zp:{ticket}:prev")));
        }
        if self.more {
            nav.push((t(text!("Next")), format!("zp:{ticket}:next")));
        }
        if !nav.is_empty() {
            buttons.push(nav)
        }
        collect::Card {
            text,
            buttons,
            reply_to: r.press.is_none().then_some(r.message),
            link: None,
        }
    }
}
