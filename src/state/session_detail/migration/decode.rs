//! Two streaming passes over a pinned backup. The first establishes identity
//! and pending tool IDs regardless of JSON key order. The second keeps only
//! control state and recent previews while writing older data in pages.
use super::*;
use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, Visitor};
use std::cell::Cell;
use std::io::BufReader;

const CONTROL: usize = storage::ID_RECORD_BYTES as usize;
// Bound individual legacy values, independently of total history length.
const ITEM: usize = 64 << 20;
const WINDOW: usize = 512 << 10;

struct Budget<'a> {
    remaining: &'a Cell<usize>,
    file: BufReader<&'a File>,
}

impl Read for Budget<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.remaining.get();
        if remaining == 0 {
            return Err(io::Error::other("Unusually large individual session field"));
        }
        let size = buf.len().min(remaining);
        let got = self.file.read(&mut buf[..size])?;
        self.remaining.set(remaining - got);
        Ok(got)
    }
}

struct Pass<'a> {
    record: &'a mut Value,
    pages: Option<&'a mut Pages>,
    remaining: &'a Cell<usize>,
}

pub(super) fn read(
    mut file: &File,
    record: &mut Value,
    pages: Option<&mut Pages>,
) -> anyhow::Result<()> {
    file.rewind()?;
    let remaining = Cell::new(CONTROL);
    let mut de = serde_json::Deserializer::from_reader(Budget {
        remaining: &remaining,
        file: BufReader::new(file),
    });
    (&mut de).deserialize_map(Pass {
        record,
        pages,
        remaining: &remaining,
    })?;
    de.end()?;
    Ok(())
}

impl<'de> Visitor<'de> for Pass<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a session binding")
    }
    fn visit_map<M: MapAccess<'de>>(mut self, mut map: M) -> std::result::Result<(), M::Error> {
        let mut keys = std::collections::BTreeSet::new();
        let mut header = 0usize;
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(M::Error::custom("Duplicate binding field"));
            }
            if matches!(key.as_str(), "active_tools" | "subagents" | "shell_jobs") {
                if self.pages.is_none() && key != "active_tools" {
                    self.remaining.set(usize::MAX);
                    map.next_value::<IgnoredAny>()?;
                } else {
                    if self.pages.is_none() || key != "active_tools" {
                        self.record[&key] = json!({});
                    }
                    map.next_value_seed(Roster {
                        pass: &mut self,
                        kind: &key,
                    })?;
                }
            } else if self.pages.is_none() {
                self.remaining.set(CONTROL - header);
                let raw = map.next_value::<Box<serde_json::value::RawValue>>()?;
                header += raw.get().len() + key.len() + 4;
                if header >= CONTROL {
                    return Err(M::Error::custom("Oversized control data"));
                }
                self.record[&key] = serde_json::from_str(raw.get()).map_err(M::Error::custom)?;
            } else {
                self.remaining.set(CONTROL);
                map.next_value::<IgnoredAny>()?;
            }
            self.remaining.set(CONTROL);
        }
        Ok(())
    }
}

struct Roster<'a, 'b> {
    pass: &'a mut Pass<'b>,
    kind: &'a str,
}
impl<'de> DeserializeSeed<'de> for Roster<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, de: D) -> std::result::Result<(), D::Error> {
        de.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Roster<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a session roster")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<(), M::Error> {
        let pass = self.pass;
        let kind = self.kind;
        let mut bytes = 0;
        if let Some(pages) = pass.pages.as_deref_mut() {
            pages.begin_roster().map_err(M::Error::custom)?;
        }
        let mut live_bytes = 0;
        while let Some(id) = map.next_key::<String>()? {
            pass.remaining.set(ITEM);
            let Some(pages) = pass.pages.as_deref_mut() else {
                // Only active tool IDs participate in settlement decisions.
                live_bytes += id.len() + 7;
                if live_bytes >= CONTROL {
                    return Err(M::Error::custom("Oversized pending tool identities"));
                }
                map.next_value::<IgnoredAny>()?;
                pass.record[kind][&id] = Value::Null;
                continue;
            };
            pages.unique(&id).map_err(M::Error::custom)?;
            let mut item = map.next_value::<Value>()?;
            if !item.is_object() {
                return Err(M::Error::custom("Invalid session roster entry"));
            }
            let mut short = item.clone();
            if trim_row(kind, &mut short, true) {
                pages.push(kind, &id, &item).map_err(M::Error::custom)?;
                item = short;
            }
            bytes += id.len() + item.to_string().len() + 4;
            pass.record[kind][&id] = item;
            if bytes >= WINDOW {
                match kind {
                    "subagents" => prune_children(pass.record, pages),
                    "shell_jobs" => prune_jobs(pass.record, pages),
                    _ => Ok(()),
                }
                .map_err(M::Error::custom)?;
                if pass.record.to_string().len() >= CONTROL {
                    return Err(M::Error::custom("Oversized live control data"));
                }
                bytes = 0;
            }
        }
        Ok(())
    }
}
