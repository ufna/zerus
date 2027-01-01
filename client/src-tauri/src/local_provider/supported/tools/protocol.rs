//! Closed, data-only forms. A path is never a webview argument.
use super::*;
use crate::provider_views::forbidden;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) fn identifier(s: &str) -> bool {
    s.len() <= 32
        && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

pub(super) fn clean(s: &str, max: usize) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= max && !s.chars().any(forbidden)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Descriptor {
    version: u8,
    pub label: String,
    pub actions: Vec<Action>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    pub id: String,
    pub label: String,
    description: String,
    fields: Vec<Field>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    id: String,
    label: String,
    kind: String,
    optional: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<String>>,
}

impl Descriptor {
    pub fn parse(raw: Value) -> Result<Self> {
        let d: Self = serde_json::from_value(raw).map_err(|_| "invalid")?;
        let mut ids = BTreeSet::new();
        if d.version != 1
            || !clean(&d.label, 80)
            || !(1..=12).contains(&d.actions.len())
            || !d.actions.iter().all(|a| {
                let mut fields = BTreeSet::new();
                identifier(&a.id)
                    && ids.insert(&a.id)
                    && clean(&a.label, 80)
                    && clean(&a.description, 240)
                    && a.fields.len() <= 10
                    && a.fields.iter().all(|f| {
                        identifier(&f.id)
                            && fields.insert(&f.id)
                            && clean(&f.label, 80)
                            && match (f.kind.as_str(), &f.choices) {
                                ("file" | "folder" | "text" | "toggle", None) => true,
                                ("choice", Some(choices)) => {
                                    (1..=12).contains(&choices.len())
                                        && choices.iter().all(|s| clean(s, 80))
                                        && choices.iter().collect::<BTreeSet<_>>().len()
                                            == choices.len()
                                }
                                _ => false,
                            }
                    })
            })
        {
            return Err("invalid");
        }
        Ok(d)
    }

    pub fn panel(&self, digest: &str) -> Value {
        json!({"status":"connected","kit":digest,"label":self.label,"actions":self.actions})
    }

    pub fn action(&self, req: &Value) -> Result<&Action> {
        let a = self
            .actions
            .iter()
            .find(|a| req["operation"] == a.id)
            .ok_or("invalid")?;
        let vs = req["values"].as_object().ok_or("invalid")?;
        if vs.len() != a.fields.len()
            || !a.fields.iter().all(|f| {
                vs.get(&f.id).is_some_and(|v| match f.kind.as_str() {
                    "file" | "folder" => v.is_boolean() && (f.optional || v == true),
                    "toggle" => v.is_boolean(),
                    "text" => v
                        .as_str()
                        .is_some_and(|s| (f.optional && s.is_empty()) || clean(s, 240)),
                    "choice" => f
                        .choices
                        .as_ref()
                        .is_some_and(|cs| cs.iter().any(|c| v == c)),
                    _ => false,
                })
            })
        {
            return Err("invalid");
        }
        Ok(a)
    }
}

impl Action {
    pub fn inputs(&self, mut values: Value, ui: &impl Interface) -> Result<Option<Value>> {
        for f in &self.fields {
            if matches!(f.kind.as_str(), "folder" | "file") {
                values[&f.id] = if values[&f.id] == true {
                    let Some(path) = ui.pick(&f.label, f.kind == "folder")? else {
                        return Ok(None);
                    };
                    json!(path_text(&selected(&path)?)?)
                } else {
                    Value::Null
                };
            }
        }
        Ok(Some(values))
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum ReviewMode {
    Ordinary,
    Unapplied,
    LookupOnly,
}

pub(super) enum Response {
    Review {
        digest: String,
        lines: Vec<String>,
        mode: ReviewMode,
    },
    Terminal(Value),
}

pub(super) fn response(bytes: &[u8], applying: bool) -> Result<Response> {
    let bad = if applying { "unknown" } else { "unavailable" };
    let v: Value = serde_json::from_slice(bytes).map_err(|_| bad)?;
    let fields = v.as_object().ok_or(bad)?;
    match v["status"].as_str() {
        Some("review") if !applying => {
            let mode = match fields.len() {
                3 => ReviewMode::Ordinary,
                4 if v["unapplied"] == true => ReviewMode::Unapplied,
                4 if v["lookupOnly"] == true => ReviewMode::LookupOnly,
                _ => return Err(bad),
            };
            let digest = v["scopeSha256"]
                .as_str()
                .filter(|s| hex(s, 64))
                .ok_or(bad)?;
            let pairs = v["review"]
                .as_array()
                .filter(|r| (1..=24).contains(&r.len()))
                .ok_or(bad)?;
            let mut lines = Vec::new();
            for pair in pairs {
                if pair.as_object().is_none_or(|o| o.len() != 2) {
                    return Err(bad);
                }
                let label = pair["label"].as_str().filter(|s| clean(s, 80)).ok_or(bad)?;
                let value = pair["value"]
                    .as_str()
                    .filter(|s| clean(s, 2048))
                    .ok_or(bad)?;
                lines.push(format!("{label}  {value}"));
            }
            if lines.iter().map(String::len).sum::<usize>() > 6000 {
                return Err(bad);
            }
            Ok(Response::Review {
                digest: digest.to_owned(),
                lines,
                mode,
            })
        }
        Some("done" | "refused" | "unknown")
            if fields.len() == 2 && v["message"].as_str().is_some_and(|s| clean(s, 480)) =>
        {
            Ok(Response::Terminal(v))
        }
        _ => Err(bad),
    }
}
