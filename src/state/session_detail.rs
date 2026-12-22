//! Long-lived activity is a linked history of private, immutable pages.
//! Only the live binding can grant control over a process, tool or child.
use super::*;
use pages::Pages;
use repositories::directory::Directory;

#[cfg(unix)]
pub(super) mod migration;
mod pages;

fn directory(create: bool) -> Result<Directory> {
    let parent = Directory::open(&crate::platform::canonical(&root()).map_err(|e| e.to_string())?)?;
    let dir = if create {
        parent.ensure_child("session-detail")?
    } else {
        parent.child("session-detail")?
    };
    if !dir.private()? {
        return Err("Expected private session detail directory".into());
    }
    Ok(dir)
}

pub(super) fn inspect(name: &str, archive_id: Option<&str>, cursor: Option<&str>) -> Result<Value> {
    let record = {
        let _guard = lock(None)?;
        if let Some(id) = archive_id {
            archive::read_archive(name, id)?
        } else {
            storage::read_selected_metadata(name)?
        }
    };
    pages::page(&record, cursor).map_err(|e| format!("Cannot read session detail: {e}"))
}

// Only display strings can be shortened. Never shorten IDs, job ownership,
// pending permissions, tracking evidence or any other lifecycle input.
fn preview(row: &mut Value, key: &str, max: usize, tail: bool) -> bool {
    let text = string(row, key);
    if text.len() <= max {
        return false;
    }
    if tail {
        let mut start = text.len() - max;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        row[key] = json!(&text[start..]);
    } else {
        let mut end = max - "…".len();
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        row[key] = json!(format!("{}…", &text[..end]));
    }
    row[format!("{key}_truncated")] = json!(true);
    true
}

fn trim_row(kind: &str, row: &mut Value, compact: bool) -> bool {
    let preview_bytes = if compact { 64 } else { 512 };
    match kind {
        "shell_jobs" => preview(row, "output", if compact { 256 } else { 4096 }, true),
        "active_tools" | "subagents" => {
            preview(row, "detail", preview_bytes, false)
                | preview(row, "description", preview_bytes, false)
        }
        _ => false,
    }
}

fn prune_children(record: &mut Value, pages: &mut Pages) -> anyhow::Result<()> {
    let Some(children) = record.get_mut("subagents").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    if children.len() <= 64 {
        return Ok(());
    }
    let mut removable: Vec<_> = children
        .iter()
        .filter(|(_, child)| {
            matches!(string(child, "state"), "finished" | "ended")
                && child.get("attention_id").is_none()
                && child["external"] != true
        })
        .map(|(key, child)| (key.clone(), child["updated"].as_f64().unwrap_or_default()))
        .collect();
    removable.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mut counts = [0u64; 2];
    for (key, _) in removable.into_iter().take(children.len() - 64) {
        let item = children.remove(&key).unwrap();
        pages.push("subagents", &key, &item)?;
        counts[usize::from(item["state"] == "ended")] += 1;
    }
    for (key, n) in ["subagents_completed_pruned", "subagents_ended_pruned"]
        .into_iter()
        .zip(counts)
    {
        if n > 0 {
            record[key] = json!(record[key].as_u64().unwrap_or(0).saturating_add(n));
        }
    }
    Ok(())
}

fn prune_jobs(record: &mut Value, pages: &mut Pages) -> anyhow::Result<()> {
    let Some(original) = record.get("shell_jobs").filter(|v| v.is_object()).cloned() else {
        return Ok(());
    };
    processes::compact(record);
    for (id, job) in original.as_object().unwrap() {
        if record["shell_jobs"].get(id) != Some(job) {
            pages.push("shell_jobs", id, job)?;
        }
    }
    Ok(())
}

fn pack(record: &mut Value) -> anyhow::Result<()> {
    if !["subagents", "shell_jobs", "active_tools"]
        .iter()
        .any(|key| {
            record[key]
                .as_object()
                .is_some_and(|items| !items.is_empty())
        })
    {
        return Ok(());
    }
    let mut pages = Pages::new(record);
    prune_children(record, &mut pages)?;
    prune_jobs(record, &mut pages)?;
    for kind in ["active_tools", "subagents", "shell_jobs"] {
        let Some(items) = record.get_mut(kind).and_then(Value::as_object_mut) else {
            continue;
        };
        let compact = items.len() > 1024;
        for (id, item) in items {
            if !["detail", "description", "output"]
                .iter()
                .any(|field| string(item, field).len() > 64)
            {
                continue;
            }
            let mut short = item.clone();
            if trim_row(kind, &mut short, compact) {
                pages.push(kind, id, item)?;
                *item = short;
            }
        }
    }
    pages.finish(record)
}

/// Called before the process and listing writers capture their input.
pub(super) fn prepare(record: &mut Value) -> Result<()> {
    pack(record).map_err(|e| format!("Cannot retain session detail: {e}"))
}

#[cfg(all(test, unix))]
mod tests;
