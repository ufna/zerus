//! Collapse rapid retries for display only. Never copy a reply, skip or
//! submission to a different native ID, or infer that its panel is unique.
use super::{matching_submission, pending, string};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const REPEAT_SECONDS: f64 = 60.0;

pub(super) fn hidden<'a>(record: &Value, cache: &'a Value) -> HashSet<&'a str> {
    let mut hidden = HashSet::new();
    let Some(items) = cache["items"].as_object().filter(|items| items.len() > 1) else {
        return hidden;
    };
    // Even an identical prompt may mean something else in a questionnaire.
    let multiple: HashSet<_> = items
        .values()
        .filter(|card| !string(card, "question_id").ends_with(":0"))
        .map(|card| string(card, "tool_call_id"))
        .collect();
    let mut groups = HashMap::new();
    for card in items.values() {
        let turn = string(card, "native_turn_id");
        if card["accepted"] != true
            || turn.is_empty()
            || card["run_id"] != record["run_id"]
            || card["conversation_id"] != record["conversation_id"]
            || multiple.contains(string(card, "tool_call_id"))
            || card["created_at"].as_f64().is_none_or(|at| at <= 0.0)
        {
            continue;
        }
        groups
            .entry((turn, &card["questions"], &card["closed"]))
            .or_insert_with(Vec::new)
            .push(card);
    }
    for group in groups.values_mut().filter(|g| g.len() > 1) {
        let time = |card: &Value| card["created_at"].as_f64().unwrap();
        group.sort_unstable_by(|a, b| {
            time(a)
                .total_cmp(&time(b))
                .then_with(|| string(a, "question_id").cmp(string(b, "question_id")))
        });
        let mut rest = group.as_slice();
        while let Some(first) = rest.first() {
            // Anchor at the first call. A chain of retries must not suppress
            // another decision indefinitely during a long turn.
            let end = time(first) + REPEAT_SECONDS;
            let (batch, next) = rest.split_at(rest.partition_point(|c| time(c) <= end));
            let acted = |card: &Value| {
                !card["response"].is_null()
                    || card["skipped"] == true
                    || matching_submission(record, card, &card["delivery"])
            };
            let keep_first = !batch.iter().any(|c| acted(c));
            for card in &batch[usize::from(keep_first)..] {
                if !acted(card) {
                    hidden.insert(string(card, "question_id"));
                }
            }
            rest = next;
        }
    }
    hidden
}

pub(super) fn visible(record: &Value, cache: &Value) -> Vec<Value> {
    let mut cards = pending(record, cache);
    if cards.is_empty() {
        return cards;
    }
    let hidden = hidden(record, cache);
    if !hidden.is_empty() {
        // A terminal panel has no call ID. Even a hidden sibling of an
        // answered question can still match a later visible prompt.
        let mut ambiguous = HashSet::new();
        cards.retain(|card| {
            let id = string(card, "question_id");
            if hidden.contains(id) {
                ambiguous.insert(&cache["items"][id]["questions"]);
                return false;
            }
            true
        });
        for card in &mut cards {
            if ambiguous.contains(&card["questions"]) {
                card["native_ambiguous"] = json!(true);
            }
        }
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::super::{envelope, observe, submission, unique};
    use super::*;

    fn calls() -> (Value, Value) {
        let record = json!({"run_id":"run","conversation_id":"thread"});
        let mut cache = json!({"items":{},"active_turn":"turn"});
        for (call, at) in [("first", 100), ("second", 115), ("last", 145)] {
            let args = json!({"questions":[{"title":"Priority","options":["All","Some"]}]});
            observe(
                &record,
                &mut cache,
                &json!({"type":"response_item","timestamp":at,
                "payload":{"type":"function_call","name":"request_user_input_async",
                    "arguments":args.to_string(),"call_id":call}}),
            );
            observe(
                &record,
                &mut cache,
                &json!({"type":"response_item","payload":{
                "type":"function_call_output","call_id":call,"output":"{\"accepted\":true}"}}),
            );
        }
        (record, cache)
    }

    const FIRST: &str = "codex-async:first:0";
    const SECOND: &str = "codex-async:second:0";
    const LAST: &str = "codex-async:last:0";

    #[test]
    fn a_reply_to_a_later_copy_retires_the_batch_without_resolving_other_ids() {
        let (record, mut cache) = calls();
        let shown = visible(&record, &cache);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["question_id"], FIRST);
        assert!(!unique(&shown[0], &shown));
        for id in [LAST, SECOND] {
            let reply = envelope(&cache["items"][id], "All");
            observe(
                &record,
                &mut cache,
                &json!({"type":"response_item","payload":{
                "type":"message","role":"user","content":[{"text":reply}]}}),
            );
            assert!(visible(&record, &cache).is_empty());
        }
        assert_eq!(hidden(&record, &cache), HashSet::from([FIRST]));
        assert!(cache["items"][FIRST]["response"].is_null());
        assert_eq!(pending(&record, &cache).len(), 1);
    }

    #[test]
    fn a_resolved_repeat_batch_releases_only_the_working_turn() {
        let (mut record, mut cache) = calls();
        record["phase"] = json!("tool");
        record["activity"] = json!("busy");
        assert!(!super::super::send_questions_clear(&record, &cache));
        let reply = envelope(&cache["items"][LAST], "Some");
        observe(
            &record,
            &mut cache,
            &json!({"type":"event_msg","payload":{
            "type":"user_message","message":reply}}),
        );
        assert!(super::super::send_questions_clear(&record, &cache));
        record["phase"] = json!("interrupted");
        record["activity"] = json!("unknown");
        assert!(!super::super::send_questions_clear(&record, &cache));
    }

    #[test]
    fn exact_submissions_stay_visible_and_only_a_matching_receipt_counts() {
        let (record, mut cache) = calls();
        let delivery = submission(&record, &cache["items"][SECOND], &json!([]), "request");
        cache["items"][SECOND]["delivery"] = delivery;
        let shown = visible(&record, &cache);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["question_id"], SECOND);
        assert_eq!(shown[0]["answer_delivery"]["status"], "submitted");
        cache["items"][SECOND]["delivery"]["run_id"] = json!("another");
        assert_eq!(visible(&record, &cache)[0]["question_id"], FIRST);
    }

    #[test]
    fn scope_content_and_the_first_timestamp_limit_each_batch() {
        let (record, cache) = calls();
        for (path, different) in [
            ("/native_turn_id", json!("new-turn")),
            ("/native_turn_id", json!("")),
            ("/created_at", json!(0)),
            ("/created_at", json!(161)),
            ("/run_id", json!("different-run")),
            ("/questions/0/question", json!("Other")),
            ("/questions/0/options/0/label", json!("None")),
        ] {
            let mut changed = cache.clone();
            *changed["items"][LAST].pointer_mut(path).unwrap() = different;
            assert_eq!(visible(&record, &changed).len(), 2, "{path}");
        }
        let mut multi = cache.clone();
        let mut sibling = multi["items"][LAST].clone();
        sibling["question_id"] = json!("codex-async:last:1");
        multi["items"]["codex-async:last:1"] = sibling;
        assert_eq!(visible(&record, &multi).len(), 3);
    }

    #[test]
    fn an_earlier_hidden_panel_can_still_match_a_later_question() {
        let (record, mut cache) = calls();
        cache["items"][FIRST]["skipped"] = json!(true);
        cache["items"][LAST]["created_at"] = json!(161);
        let shown = visible(&record, &cache);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["question_id"], LAST);
        assert!(!unique(&shown[0], &shown));
    }
}
