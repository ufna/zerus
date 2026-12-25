//! Codex may open this picker after a turn without emitting a hook. The
//! highlighted row spends a reset. Only an explicit dismissal is supported.
use super::*;
use std::time::{Duration, Instant};

pub(super) const HEADING: &str = "  Usage limit resets";
pub(super) const HINT: &str = "enter choose · esc back";
pub(in crate::state) const WAIT: &str =
    "Codex is waiting for a usage limit reset choice. Close the menu in Activity or open Terminal.";
const PREFIX: &str = "codex-usage-reset:";
const DISMISS: &str = "dismiss_reset";

pub(in crate::state) fn is_reset(question: &Value) -> bool {
    question["source"] == "codex_rate_limit" && string(question, "question_id").starts_with(PREFIX)
}

pub(super) fn parse(rows: &[&str], text: String) -> Option<Panel> {
    let rows = rows
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    // Never recognize a picker quotation followed by a live composer/footer.
    if rows.iter().any(|r| r.contains("? for shortcuts"))
        || rows
            .iter()
            .position(|r| r.trim() == HINT)
            .is_some_and(|i| i + 1 != rows.len())
    {
        return None;
    }
    let complete = (|| {
        let [_, "  1 usage limit reset available.", first, last, hint] = rows.as_slice() else {
            return None;
        };
        if hint.trim() != HINT {
            return None;
        }
        let selected = match (first.strip_prefix("› "), last.strip_prefix("› ")) {
            (Some(_), None) if *last == "  2. Cancel" => 0,
            (None, Some("2. Cancel")) if first.starts_with("  ") => 1,
            _ => return None,
        };
        let row = first
            .strip_prefix("› ")
            .or_else(|| first.strip_prefix("  "))?;
        static EXPIRY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"^1\. Full reset  +Expires [0-9]{1,2}:[0-9]{2} (AM|PM) on [0-9]{1,2} [A-Z][a-z]{2} [0-9]{4}$").unwrap()
        });
        EXPIRY.is_match(row).then_some(selected)
    })();
    Some(Panel {
        text,
        selected: complete,
    })
}

pub(super) fn card(record: &Value, panel: &Panel, hash: &str) -> Value {
    let supported = panel.selected.is_some();
    let options = if supported {
        vec![json!({"id":DISMISS,"label":"Continue without resetting",
            "description":"Close the menu so queued messages can be sent."})]
    } else {
        Vec::new()
    };
    json!({
        "question_id":format!("{PREFIX}{hash}"),"question_hash":hash,
        "tool_call_id":"codex_rate_limit","agent_id":"main","run_id":record["run_id"],
        "conversation_id":record["conversation_id"],"created_at":record["created"].as_f64().unwrap_or(0.),
        "source":"codex_rate_limit","can_answer":supported,
        "answer_transport":if supported {"codex_tui"} else {""},
        "answer_unavailable_reason":if supported {""} else {"Open Terminal to review this usage limit reset menu."},
        "questions":[{"id":"codex_rate_limit","header":"Usage limits","question":"Codex is waiting for a usage limit reset choice.",
            "body":"This menu blocks message delivery. To use a reset, open Terminal.",
            "multi_select":false,"allow_other":false,"options":options}]
    })
}

pub(super) fn dismiss(record: &Value, question: &Value, answers: &Value) -> Result<()> {
    if answers[0]["selected_option_ids"] != json!([DISMISS]) {
        return Err("Only closing the usage limit reset menu is supported".into());
    }
    // Never navigate to Cancel with arrows and Enter. A repaint could
    // otherwise commit a highlighted Full reset.
    available(record, question)?;
    let pane = string(record, "pane");
    let send_once = || -> Result<()> {
        backend::current().send(pane, &[backend::Key::Named("Escape")])?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(40));
            let active = kimi_tui_choice::identity(record)?;
            let screen = kimi_tui_choice::capture(&active)?;
            if !screen.contains(HEADING)
                && !screen.contains(HINT)
                && screen.lines().any(|r| input::codex_prompt(r).is_some())
            {
                return input::checked_terminal(&active, false);
            }
        }
        Err("Codex did not confirm closing the usage limit reset menu. Check Terminal.".into())
    };
    send_once().map_err(|e| format!("delivery uncertain: {e}"))
}
