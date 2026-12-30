//! Task-delivery evidence validated against the original writer's schema.
use super::{bounded_json, qt_forms::part, Origin, SourceError, SourceResult, SourceStream};
use crate::{creation, tasks_write::outbox};
use serde_json::json;
use zerus_desktop_migration::{sha256, SourceRecord, MAX_SNAPSHOT_BYTES};

/// `project`/`task` come from the exact marker scope. The caller reads only
/// outbox::path(root,project,task), then freshly rechecks that file and marker
/// after the drain. There is no caller-selected final evidence path.
pub fn task_delivery(
    origin: Origin,
    project: &str,
    task: &str,
    marker_id: &str,
    bytes: &[u8],
) -> SourceResult<SourceStream> {
    if !part(project) || !creation::uuid(task) || !creation::uuid(marker_id) {
        return Err(SourceError::UnsupportedSource);
    }
    // A delivery is one indivisible original intent. Refuse an oversized
    // source item before JSON allocation rather than buffering/truncating it.
    if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
        return Err(SourceError::TooLarge);
    }
    let record = outbox::decode(bytes).map_err(|_| SourceError::UnsupportedSource)?;
    if record["id"].as_str() != Some(marker_id)
        || !record["intent"]["content"].is_object()
        || !record["intent"]["mode"].is_string()
        || !record["intent"]["dispatch"].is_string()
    {
        return Err(SourceError::UnsupportedSource);
    }
    let item = json!({"project":project,"task":task,"marker_id":marker_id,"record":record});
    bounded_json(&item, MAX_SNAPSHOT_BYTES as usize)?;
    let family = origin.family(&format!(
        "task-delivery/{}",
        sha256(format!("{project}\n{task}").as_bytes())
    ));
    Ok(SourceStream::new(
        SourceRecord {
            family,
            schema: 1,
            format: "task-outbox-json-v1".into(),
            sha256: sha256(bytes),
            build: None,
        },
        std::iter::once(Ok(item)),
    ))
}

/// Next's existing-executor Start checkpoint, separate from discussion
/// delivery. The caller reads only outbox::path(root.join("task-start"),
/// project, task) and verifies/rechecks that exact file and reservation marker
/// under G1's fresh drain. This never opens a task, recovers or releases it.
pub fn task_start_delivery(
    project: &str,
    task: &str,
    marker_id: &str,
    bytes: &[u8],
) -> SourceResult<SourceStream> {
    // Use the live writer's scope validator, without running its TaskCall.
    crate::task_details::document_call(project, task)
        .map_err(|_| SourceError::UnsupportedSource)?;
    if !creation::canonical_uuid(marker_id) {
        return Err(SourceError::UnsupportedSource);
    }
    // The original guarded plan is one indivisible item. Refuse before JSON
    // allocation rather than dropping its prompt, target or unknown fields.
    if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
        return Err(SourceError::TooLarge);
    }
    let record = outbox::decode(bytes).map_err(|_| SourceError::UnsupportedSource)?;
    crate::task_start::checked(&record, project, task)
        .map_err(|_| SourceError::UnsupportedSource)?;
    if record["id"].as_str() != Some(marker_id) {
        return Err(SourceError::UnsupportedSource);
    }
    let item = json!({"project":project,"task":task,"marker_id":marker_id,"record":record});
    bounded_json(&item, MAX_SNAPSHOT_BYTES as usize)?;
    Ok(SourceStream::new(
        SourceRecord {
            family: format!(
                "next-task-start/{}",
                sha256(format!("{project}\n{task}").as_bytes())
            ),
            schema: 1,
            format: "task-start-outbox-json-v1".into(),
            sha256: sha256(bytes),
            build: None,
        },
        std::iter::once(Ok(item)),
    ))
}
