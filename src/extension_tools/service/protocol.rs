//! Only this projection crosses the guest boundary. No native handles, pins or paths.
use super::sandbox;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Output {
    pub state: String,
    pub wake_ms: Option<u32>,
    pub page: View,
    pub tab: View,
    pub intent: Option<Intent>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    title: String,
    rows: Vec<Row>,
    actions: Vec<Action>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    label: String,
    value: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    id: u32,
    label: String,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    #[default]
    Send,
    Start,
    Interrupt,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Intent {
    #[serde(default)]
    pub kind: Kind,
    pub text: String,
    #[serde(
        default,
        deserialize_with = "recipient",
        skip_serializing_if = "Option::is_none"
    )]
    pub recipient: Option<Recipient>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub compare: Option<std::num::NonZeroU16>,
}

// Only omission selects the legacy protocol. An explicit null is invalid.
pub(super) fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

/// A guest can name a slot, never a session or an index into a watch list.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Recipient {
    Primary,
    Secondary,
}

pub(super) fn recipient<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Recipient>, D::Error> {
    match String::deserialize(input)?.as_str() {
        "primary" => Ok(Some(Recipient::Primary)),
        "secondary" => Ok(Some(Recipient::Secondary)),
        _ => Err(serde::de::Error::custom("invalid recipient")),
    }
}

pub(super) fn label(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len()<=limit &&
    !s.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Output {
    /// The new target must not inherit rows or controls from an old snapshot.
    pub fn clear_views(&mut self, id: &str) {
        self.wake_ms = None;
        for view in [&mut self.page, &mut self.tab] {
            view.title = id.to_owned();
            view.rows.clear();
            view.actions.clear();
        }
    }

    pub fn offers(&self, id: u32) -> bool {
        self.page
            .actions
            .iter()
            .chain(&self.tab.actions)
            .any(|a| a.id == id)
    }

    pub fn validate(&self) -> Result<()> {
        if self.state.len() > 4096
            || !self.state.len().is_multiple_of(2)
            || !self.state.bytes().all(|b| b.is_ascii_hexdigit())
            || self.wake_ms.is_some_and(|ms| !(10..=60_000).contains(&ms))
            || self
                .intent
                .as_ref()
                .is_some_and(|i| self.wake_ms.is_some() || !label(&i.text, 512))
        {
            return Err("output");
        }
        let mut ids = BTreeSet::new();
        for v in [&self.page, &self.tab] {
            if !label(&v.title, 80)
                || v.rows.len() > 12
                || v.actions.len() > 4
                || !v
                    .rows
                    .iter()
                    .all(|r| label(&r.label, 80) && label(&r.value, 160))
                || !v
                    .actions
                    .iter()
                    .all(|a| a.id != 0 && ids.insert(a.id) && label(&a.label, 80))
            {
                return Err("view");
            }
        }
        Ok(())
    }
}

pub(super) enum Event {
    Init,
    Status(u32),
    Wake,
    Receipt(u32),
    Act(u32),
    FollowedStatus(u32),
    Interruptible,
    Snapshot(Vec<u8>),
    Reply(std::num::NonZeroU16),
    Changed,
}

fn frame(state: &str, cursor: u32, event: Event) -> Vec<u8> {
    let mut tail = Vec::new();
    let (kind, value) = match event {
        Event::Init => (0, 0),
        Event::Status(status) => (1, status),
        Event::Wake => (2, 0),
        Event::Receipt(result) => (3, result),
        Event::Act(id) => (4, id),
        Event::FollowedStatus(status) => (5, status),
        Event::Interruptible => (6, 2),
        Event::Changed => (9, 0),
        Event::Reply(code) => (8, u32::from(code.get())),
        Event::Snapshot(statuses) => {
            tail = statuses;
            (7, tail.len() as u32)
        }
    };
    let mut input = Vec::with_capacity(16 + state.len() + tail.len());
    for word in [state.len() as u32, kind, value, cursor] {
        input.extend(word.to_le_bytes());
    }
    input.extend(state.as_bytes());
    input.extend(tail);
    input
}

pub(super) fn step(module: &[u8], state: &str, cursor: u32, event: Event) -> Result<Output> {
    let input = frame(state, cursor, event);
    let bytes = sandbox::invoke(module, &input)?;
    let output: Output = serde_json::from_slice(&bytes).map_err(|_| "output")?;
    output.validate()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_a_set_snapshot_extends_the_state_frame() {
        let legacy = frame("ab", 4, Event::Status(2));
        assert_eq!(&legacy, b"\x02\0\0\0\x01\0\0\0\x02\0\0\0\x04\0\0\0ab");
        let snapshot = frame("ab", 4, Event::Snapshot(vec![2, 1, 3]));
        assert_eq!(
            &snapshot,
            b"\x02\0\0\0\x07\0\0\0\x03\0\0\0\x04\0\0\0ab\x02\x01\x03"
        );
        assert_eq!(frame("ab", 4, Event::Act(7)).len(), legacy.len());
        let reply = frame("ab", 4, Event::Reply(std::num::NonZeroU16::MAX));
        assert_eq!(reply.len(), legacy.len());
        assert_eq!(reply[4..8], 8u32.to_le_bytes());
        assert_eq!(reply[8..12], 65535u32.to_le_bytes());
        assert_eq!(reply[12..], legacy[12..]);
        let changed = frame("ab", 4, Event::Changed);
        assert_eq!(changed[4..8], 9u32.to_le_bytes());
        assert_eq!(changed[8..12], 0u32.to_le_bytes());
        assert_eq!(changed[12..], legacy[12..]);
    }

    #[test]
    fn only_bounded_descriptions_can_cross_the_boundary() {
        let view = json!({"title":"Ready","rows":[],"actions":[{"id":7,"label":"Run"}]});
        let mut out =
            json!({"state":"abcd","page":view,"tab":{"actions":[], "title":"Status","rows":[]}});
        let parse = |v: &serde_json::Value| {
            serde_json::from_value::<Output>(v.clone())
                .unwrap()
                .validate()
        };
        assert_eq!(parse(&out), Ok(()));
        for (path, bad) in [
            ("/state", json!("1")),
            ("/state", json!("fe".repeat(2049))),
            ("/page/title", json!("x\u{202e}yz")),
            ("/tab/actions", view["actions"].clone()),
            (
                "/page/rows",
                json!(vec![json!({"label":"x","value":"1"}); 13]),
            ),
        ] {
            let mut probe = out.clone();
            *probe.pointer_mut(path).unwrap() = bad;
            assert!(parse(&probe).is_err());
        }
        out["wakeMs"] = json!(1);
        assert!(parse(&out).is_err());
        out["wakeMs"] = json!(10);
        out["intent"] = json!({"text":"go"});
        assert!(parse(&out).is_err());
        out["intent"]["target"] = json!("foreign");
        assert!(serde_json::from_value::<Output>(out).is_err());
    }
}
