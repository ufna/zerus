//! Public history of exact, positively accepted Codex queue offers.
use super::*;
use std::collections::HashSet;

fn uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| !id.is_nil() && id.to_string() == value)
}

/// A submitted native queue receipt proves queue acceptance. Its optional client
/// identity comes only from the queue row, never from similar text in a turn.
fn queue_identity(record: &Value, agent: &str, receipt: &Value) -> Option<Value> {
    if record["agent"] != "codex"
        || !agent.is_empty()
        || !belongs(receipt, record, agent)
        || receipt["transport"] != "codex_queue"
        || receipt["first_message"] == true
        || receipt["run_id"] != record["run_id"]
        || string(record, "run_id").is_empty()
        || receipt["conversation_id"] != record["conversation_id"]
        || !uuid(string(record, "conversation_id"))
        || !uuid(string(receipt, "request_id"))
        || !uuid(string(receipt, "native_queued_message_id"))
        || !receipt["submitted_at"]
            .as_f64()
            .is_some_and(|at| at.is_finite() && at > 0.)
    {
        return None;
    }
    let mut row = json!({"request_id":receipt["request_id"],"native_queued_message_id":receipt["native_queued_message_id"],
        "run_id":receipt["run_id"],"conversation_id":receipt["conversation_id"]});
    if uuid(string(receipt, "codex_client_id")) {
        row["codex_client_id"] = receipt["codex_client_id"].clone();
    }
    Some(row)
}

fn codex_queue_receipt(record: &Value, agent: &str, receipt: &Value) -> Option<Value> {
    // External sends have no local composer row. The same canonical queue
    // receipt follows them through consumption without granting outbox actions.
    if receipt["codex_outbox"] != true && messenger::provider(receipt, record).is_none() {
        return None;
    }
    let mut row = queue_identity(record, agent, receipt)?;
    messenger::project(&mut row, receipt, record);
    row["type"] = json!("CodexQueueReceipt");
    row["source"] = json!("hgs_delivery");
    row["transport"] = json!("codex_queue");
    row["status"] = json!("submitted");
    row["message_id"] = receipt["request_id"].clone();
    row["at"] = receipt["submitted_at"].clone();
    row["detail"] = json!(message_text(receipt));
    row["attachments"] = json!(public_files(receipt));
    // Keep the original text for identity and expose the parsed answer for
    // display only on a receipt the question writer marked.
    if receipt["codex_answer"] == true {
        let replies = zerus_client_core::questions::replies(string(&row, "detail"));
        if replies.len() == 1 {
            row["question_replies"] = json!(replies);
        }
    }
    Some(row)
}

pub(super) struct QueuePage {
    pub rows: Vec<Value>,
    pub metadata: Value,
    pub task_states: Vec<Value>,
    pub peers: Vec<Value>,
}

pub(super) fn codex_queue_page(
    record: &Value,
    agent: &str,
    cursor: &str,
    limit: usize,
    live_bodies: Option<&Value>,
) -> Result<QueuePage> {
    if record["agent"] != "codex" || !agent.is_empty() || !uuid(string(record, "conversation_id")) {
        return Err("Native queue history is unavailable for this target".into());
    }
    // The all-receipt index already includes text-only rows written by older
    // versions. Its cursor advances across non-queue receipts as well.
    let (catalog, mut page) = receipt_index::scoped_page(record, agent, cursor, limit, false)?;
    let mut rows = Vec::new();
    let mut tasks = Vec::new();
    let mut peers = Vec::new();
    let mut gaps = Vec::new();
    // Leave room in a Watch frame for the rest of the session. A single row
    // may exceed this budget; its entire original is bounded to 384 KiB.
    const PAGE_BYTES: usize = 128 * 1024;
    let mut encoded = 2;
    for (index, locator) in page.locators.iter().enumerate() {
        match catalog.codex_queue_original(locator) {
            Ok(receipt) => {
                if let Some(row) = codex_queue_receipt(record, agent, &receipt) {
                    // Include headroom for the optional native queue state and client ID.
                    let bytes = serde_json::to_vec(&row)
                        .map_err(|error| error.to_string())?
                        .len()
                        + 128;
                    if !rows.is_empty() && encoded + bytes > PAGE_BYTES {
                        page.resume_after(index - 1)?;
                        break;
                    }
                    encoded += bytes;
                    rows.push(row);
                } else if live_bodies.is_some() && receipt.get("codex_outbox").is_none() {
                    // Ordinary Send already has a local Activity row. A peer
                    // submission, however, can still be queued after a later
                    // answer replaces the session's last-input marker.
                    if let Some(mut identity) = queue_identity(record, agent, &receipt) {
                        if let Some(peer) = input::acceptance::peer_submission(record, &receipt) {
                            identity["peer"] = peer;
                        }
                        tasks.push(identity);
                    }
                }
            }
            Err(reason) => gaps.push(json!({"request_id":locator.id,"state":reason})),
        }
    }
    // One bounded native read. Check duplicate identities across both routes.
    let outbox_len = rows.len();
    rows.append(&mut tasks);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mark_native_queued(record, &mut rows);
    if let Some(bodies) = live_bodies {
        mark_native_consumed(&mut rows, bodies);
    }
    let mut task_states = rows.split_off(outbox_len);
    task_states.retain(|row| row.get("native_queue_state").is_some());
    // Only the live snapshot can keep an earlier peer visible. Never carry
    // its body into the task identity list, history pages or consumed rows.
    let mut remaining = PAGE_BYTES;
    for row in &mut task_states {
        let Some(mut peer) = row.as_object_mut().and_then(|row| row.remove("peer")) else {
            continue;
        };
        if row["native_queue_state"] != "queued" {
            continue;
        }
        peer["native_queue_state"] = json!("queued");
        let size = serde_json::to_vec(&peer).map_err(|error| error.to_string())?.len() + 1;
        if size > remaining {
            peer.as_object_mut().unwrap().remove("preview");
        }
        remaining = remaining.saturating_sub(size);
        peers.push(peer);
    }
    if !gaps.is_empty() {
        page.metadata["state"] = json!("partial");
    }
    page.metadata["gaps"] = json!(gaps);
    Ok(QueuePage {
        rows,
        metadata: page.metadata,
        task_states,
        peers,
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn mark_native_queued(record: &Value, rows: &mut [Value]) {
    if rows.is_empty() {
        return;
    }
    let ids: Vec<_> = rows
        .iter()
        .map(|row| string(row, "native_queued_message_id").to_owned())
        .collect();
    if let Some(clients) = native_queue_snapshot(record, &ids) {
        apply_native_queue_snapshot(rows, &clients);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(in crate::state) fn native_queue_snapshot(
    record: &Value,
    ids: &[String],
) -> Option<std::collections::BTreeMap<String, String>> {
    let account = codex_tasks::history::HistoryRoot::open(record).ok()?;
    let clients = codex_sqlite::queued_clients(
        account.path(),
        string(record, "conversation_id"),
        ids,
        std::time::Instant::now() + std::time::Duration::from_millis(80),
    )
    .ok()?;
    account.verify().ok()?;
    Some(clients)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn apply_native_queue_snapshot(
    rows: &mut [Value],
    clients: &std::collections::BTreeMap<String, String>,
) {
    let duplicates = duplicate_identities(rows, "native_queued_message_id");
    for row in rows {
        let queue_id = string(row, "native_queued_message_id");
        let Some(client) = clients.get(queue_id) else {
            continue;
        };
        if duplicates.contains(queue_id) {
            continue;
        }
        if row
            .get("codex_client_id")
            .is_some_and(|saved| saved != client.as_str())
        {
            // The two proofs disagree. Keep the original acceptance visible
            // without using either client to associate it with a native turn.
            row.as_object_mut().unwrap().remove("codex_client_id");
            continue;
        }
        row["codex_client_id"] = json!(client);
        row["native_queue_state"] = json!("queued");
    }
}

fn duplicate_identities(rows: &[Value], field: &str) -> HashSet<String> {
    let mut seen = HashSet::new();
    rows.iter()
        .map(|row| string(row, field))
        .filter(|id| uuid(id) && !seen.insert(*id))
        .map(str::to_owned)
        .collect()
}

fn mark_native_consumed(rows: &mut [Value], bodies: &Value) {
    let duplicate_clients = duplicate_identities(rows, "codex_client_id");
    let duplicate_offers = duplicate_identities(rows, "native_queued_message_id");
    for receipt in rows {
        let client = string(receipt, "codex_client_id");
        if !uuid(client)
            || duplicate_clients.contains(client)
            || duplicate_offers.contains(string(receipt, "native_queued_message_id"))
            || receipt.get("native_queue_state").is_some()
        {
            continue;
        }
        let matched = bodies
            .as_array()
            .into_iter()
            .flatten()
            .filter(|body| {
                body["source"] == "codex_transcript"
                    && body["type"] == "UserMessageBody"
                    && body["codex_client_id"] == client
                    && body["conversation_id"] == receipt["conversation_id"]
                    && body
                        .get("run_id")
                        .is_none_or(|run| run == &receipt["run_id"])
                    && body
                        .get("turn_origin")
                        .is_none_or(|origin| origin == "user")
                    && string(body, "agent_id").is_empty()
                    && body.get("origin").is_none()
                    && body.get("inherited_from").is_none()
            })
            .take(2)
            .count();
        if matched == 1 {
            receipt["native_queue_state"] = json!("consumed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_queue_receipt_does_not_need_a_local_composer_row() {
        let session = uuid::Uuid::new_v4().to_string();
        let thread = uuid::Uuid::new_v4().to_string();
        let record =
            json!({"agent":"codex","session_id":session,"conversation_id":thread,"run_id":"run"});
        let mut receipt = json!({"status":"submitted","transport":"codex_queue","submitted_at":2.0,
            "request_id":uuid::Uuid::new_v4().to_string(),"native_queued_message_id":uuid::Uuid::new_v4().to_string(),
            "codex_client_id":uuid::Uuid::new_v4().to_string(),
            "delivery_binding":{"schema":1,"namespace":format!("account:{}", "a".repeat(64)),"provider":"codex","session_id":session,"machine_id":uuid::Uuid::new_v4().to_string()},
            "conversation_id":thread,"run_id":"run","text":"repeat","attachments":[]});
        assert!(codex_queue_receipt(&record, "", &receipt).is_none());
        receipt["messaging_provider"] = json!("messaging.telegram");
        let row = codex_queue_receipt(&record, "", &receipt).unwrap();
        assert_eq!(row["messaging_provider"], "messaging.telegram");
        assert_eq!(row["detail"], "repeat");
        assert_eq!(row["codex_client_id"], receipt["codex_client_id"]);
        assert!(row.get("delivery_binding").is_none());
        assert!(codex_queue_receipt(&record, "child", &receipt).is_none());
        for key in [
            "status",
            "messaging_provider",
            "native_queued_message_id",
            "conversation_id",
            "run_id",
        ] {
            let mut other = receipt.clone();
            other[key] = json!("unknown");
            assert!(codex_queue_receipt(&record, "", &other).is_none(), "{key}");
        }
    }

    #[test]
    fn task_queue_state_requires_native_identity_and_does_not_publish_an_outbox_copy() {
        let thread = uuid::Uuid::new_v4().to_string();
        let client = uuid::Uuid::new_v4().to_string();
        let record = json!({"agent":"codex","conversation_id":thread,"run_id":"run"});
        let receipt = json!({"status":"submitted","transport":"codex_queue","submitted_at":2.0,
            "request_id":uuid::Uuid::new_v4().to_string(),"native_queued_message_id":uuid::Uuid::new_v4().to_string(),
            "conversation_id":thread,"run_id":"run","text":"repeat","attachments":[]});
        assert!(codex_queue_receipt(&record, "", &receipt).is_none());
        let mut row = queue_identity(&record, "", &receipt).unwrap();
        assert_eq!(row.as_object().unwrap().len(), 4);
        let body = json!({"source":"codex_transcript","type":"UserMessageBody","conversation_id":thread,
            "codex_client_id":client,"detail":"repeat"});
        mark_native_consumed(std::slice::from_mut(&mut row), &json!([body]));
        assert!(row.get("native_queue_state").is_none());
        let mut saved = receipt.clone();
        saved["codex_client_id"] = json!(client);
        let mut row = queue_identity(&record, "", &saved).unwrap();
        for (field, wrong) in [
            ("run_id", "another"),
            ("turn_origin", "timer"),
            ("codex_client_id", "other"),
        ] {
            let mut invalid = body.clone();
            invalid[field] = json!(wrong);
            mark_native_consumed(std::slice::from_mut(&mut row), &json!([invalid]));
            assert!(row.get("native_queue_state").is_none());
        }
        mark_native_consumed(std::slice::from_mut(&mut row), &json!([body]));
        assert_eq!(row["native_queue_state"], "consumed");
    }

    #[test]
    fn native_codex_queue_preserves_legacy_text_without_assigning_a_turn() {
        let thread = uuid::Uuid::new_v4().to_string();
        let request = uuid::Uuid::new_v4().to_string();
        let queue = uuid::Uuid::new_v4().to_string();
        let client = uuid::Uuid::new_v4().to_string();
        let record = json!({"agent":"codex","conversation_id":thread,"run_id":"run"});
        let original = json!({"status":"submitted","transport":"codex_queue","codex_outbox":true,
            "submitted_at":2.0,"request_id":request,"text":" Same! ","native_queued_message_id":queue,
            "conversation_id":thread,"run_id":"run","attachments":[]});
        let row = codex_queue_receipt(&record, "", &original).unwrap();
        assert_eq!(row["detail"], " Same! ");
        assert_eq!(row["request_id"], request);
        assert!(row.get("codex_client_id").is_none());
        for (key, value) in [
            ("run_id", json!("other")),
            ("conversation_id", json!(uuid::Uuid::new_v4().to_string())),
            ("status", json!("in_progress")),
            ("native_queued_message_id", json!("")),
            ("request_id", json!(uuid::Uuid::nil().to_string())),
            ("codex_outbox", json!(false)),
        ] {
            let mut invalid = original.clone();
            invalid[key] = value;
            assert!(
                codex_queue_receipt(&record, "", &invalid).is_none(),
                "{key}"
            );
        }
        assert!(codex_queue_receipt(&record, "other", &original).is_none());
        let body = json!({"type":"UserMessageBody","source":"codex_transcript","detail":" Same! ",
            "conversation_id":thread,"codex_client_id":client});
        let mut rows = vec![row];
        mark_native_consumed(&mut rows, &json!([body]));
        assert!(rows[0].get("native_queue_state").is_none());
        let by_queue = [(queue.clone(), client.clone())].into_iter().collect();
        let mut pending = rows.clone();
        apply_native_queue_snapshot(&mut pending, &by_queue);
        assert_eq!(pending[0]["codex_client_id"], client);
        assert_eq!(pending[0]["native_queue_state"], "queued");
        mark_native_consumed(&mut pending, &json!([body]));
        assert_eq!(pending[0]["native_queue_state"], "queued");
        rows[0]["codex_client_id"] = json!(client);
        mark_native_consumed(&mut rows, &json!([body, body]));
        assert!(rows[0].get("native_queue_state").is_none());
        let mut other = original;
        other["request_id"] = json!(uuid::Uuid::new_v4().to_string());
        rows.push(codex_queue_receipt(&record, "", &other).unwrap());
        apply_native_queue_snapshot(&mut rows, &by_queue);
        mark_native_consumed(&mut rows, &json!([body]));
        assert!(rows
            .iter()
            .all(|row| row.get("native_queue_state").is_none()));
        rows.pop();
        let differing_native_client = [(queue, uuid::Uuid::new_v4().to_string())]
            .into_iter()
            .collect();
        let mut disagreement = rows.clone();
        apply_native_queue_snapshot(&mut disagreement, &differing_native_client);
        mark_native_consumed(&mut disagreement, &json!([body]));
        assert!(disagreement[0].get("native_queue_state").is_none());
        assert!(disagreement[0].get("codex_client_id").is_none());
        mark_native_consumed(&mut rows, &json!([body]));
        assert_eq!(rows[0]["native_queue_state"], "consumed");
    }
}
