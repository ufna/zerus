//! Saved identity routing for the bundled task provider.
use super::*;

/// Task routing uses saved identity metadata only: no provider inspection,
/// history, process reconciliation or native API calls for each task row.
pub(crate) fn task_bindings() -> Result<TaskBindingInventory> {
    task_binding_inventory_in(&root())
}

/// The record fields task routing reads (`tasks::sessions`).
const TASK_BINDING_FIELDS: [&str; 7] = [
    "name",
    "run_id",
    "launch_id",
    "journal_name",
    "launch_label",
    "legacy_shadow",
    "rename_shadow",
];

/// A saved record reduced to [`TASK_BINDING_FIELDS`]. Every other field, such
/// as up to 128 shell jobs with their full command texts, is skipped while
/// parsing rather than built into a value.
pub(super) struct TaskBinding(pub(super) serde_json::Map<String, Value>);

impl<'de> serde::Deserialize<'de> for TaskBinding {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Fields;
        impl<'de> serde::de::Visitor<'de> for Fields {
            type Value = TaskBinding;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a session record object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<TaskBinding, A::Error> {
                let mut row = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if TASK_BINDING_FIELDS.contains(&key.as_str()) {
                        row.insert(key, map.next_value()?);
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(TaskBinding(row))
            }
        }
        deserializer.deserialize_map(Fields)
    }
}

pub(crate) struct TaskBindingInventory {
    pub rows: Vec<Value>,
    pub complete: bool,
}

#[cfg(test)]
pub(crate) fn task_bindings_in(root: &Path) -> Result<Vec<Value>> {
    Ok(task_binding_inventory_in(root)?.rows)
}

/// [`task_bindings`] below the state directory `root`. A record that cannot be
/// read is reported. Any unreadable or disappearing record leaves an incomplete
/// inventory, so it cannot establish that a name has only one claimant.
/// One buffer, bounded by the session graph's record limit, serves every
/// record: a record it indexes also routes tasks.
fn task_binding_inventory_in(root: &Path) -> Result<TaskBindingInventory> {
    use std::fs;
    let limit = session_graph::MAX_RECORD;
    let mut bytes = Vec::new();
    let mut rows = Vec::new();
    let mut complete = true;
    for name in storage::BINDING_DIRS {
        let directory = root.join(name);
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.to_string()),
        };
        for entry in entries {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let path = entry.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let hashed = stem.len() == 64 && stem.bytes().all(|c| c.is_ascii_hexdigit());
            let named = match name {
                "dsh/bindings" | "opencode/bindings" => hashed,
                _ => storage::binding_stem(name, stem),
            };
            if path.extension().is_none_or(|s| s != "json") || !named {
                continue;
            }
            let row = (|| -> Result<Option<Value>> {
                let file = match crate::platform::no_follow(fs::OpenOptions::new().read(true))
                    .open(&path)
                {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        complete = false;
                        return Ok(None);
                    }
                    Err(error) => return Err(error.to_string()),
                };
                let metadata = file.metadata().map_err(|e| e.to_string())?;
                let too_large = || format!("larger than {} MiB", limit >> 20);
                if !metadata.is_file() {
                    return Err("not a regular file".into());
                }
                if metadata.len() > limit {
                    return Err(too_large());
                }
                bytes.clear();
                file.take(limit + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() as u64 > limit {
                    return Err(too_large());
                }
                // Parser text may quote private record data; report its position only.
                let TaskBinding(row) = serde_json::from_slice(&bytes).map_err(|e| {
                    format!(
                        "invalid saved binding at line {} column {}",
                        e.line(),
                        e.column()
                    )
                })?;
                let row = Value::Object(row);
                Ok((row["rename_shadow"] != true
                    && !string(&row, "name").is_empty()
                    && !string(&row, "run_id").is_empty())
                .then_some(row))
            })();
            match row {
                Ok(Some(row)) => rows.push(row),
                Ok(None) => {}
                Err(error) => {
                    complete = false;
                    eprintln!(
                        "hgs: cannot read {} for task routing: {error}",
                        path.display()
                    );
                }
            }
        }
    }
    Ok(TaskBindingInventory { rows, complete })
}
