//! Google Antigravity (`agy`) first-run onboarding (color scheme picker) detector.
//!
//! Surfaces a read-only Activity notice directing the user to complete one-time
//! theme setup in Terminal (never auto-completing first-run onboarding).
use super::*;
use sha2::{Digest, Sha256};

const WELCOME: &str = "Welcome to Antigravity CLI!";
const SCHEME_PROMPT: &str = "Choose your color scheme:";
pub(super) const SOURCE: &str = "agy_onboarding";

fn matches_screen(screen: &str) -> bool {
    screen.contains(WELCOME) && screen.contains(SCHEME_PROMPT)
}

fn eligible(record: &Value) -> bool {
    string(record, "agent") == "agy"
        && record["run_identity_version"] == 1
        && record["supervisor"].is_object()
        && !string(record, "run_id").is_empty()
        && string(record, "error").is_empty()
        && !pause_active(record)
        && record.get("session_end").is_none()
}

fn card(record: &Value) -> Option<Value> {
    if !eligible(record) {
        return None;
    }
    let identity = json!([
        record["run_id"],
        record["pane"],
        record["pid"],
        record["process_start"],
        WELCOME,
        SCHEME_PROMPT
    ]);
    let hash = format!("{:x}", Sha256::digest(identity.to_string()));
    Some(json!({
        "question_id": format!("agy-onboarding:{hash}"),
        "question_hash": hash,
        "tool_call_id": SOURCE,
        "agent_id": "main",
        "run_id": record["run_id"],
        "conversation_id": record["conversation_id"],
        "created_at": 0,
        "source": SOURCE,
        "can_answer": false,
        "answer_transport": "",
        "answer_unavailable_reason": "Complete Google Antigravity's one-time color scheme setup in Terminal.",
        "questions": [{
            "id": "onboarding",
            "header": "Antigravity setup",
            "question": WELCOME,
            "body": "Google Antigravity is waiting for you to choose a color scheme on first launch. Open Terminal to complete this one-time setup.",
            "multi_select": false,
            "allow_other": false,
            "options": [],
        }],
    }))
}

pub(super) fn current(record: &Value) -> Option<Value> {
    if !eligible(record) {
        return None;
    }
    let screen = kimi_tui_choice::capture(record).ok()?;
    if !matches_screen(&screen) {
        return None;
    }
    if !process_alive(record) || !matches(record, panes_of(&live().ok()?, record)) {
        return None;
    }
    input::checked_terminal(record, false).ok()?;
    card(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_first_run_color_scheme_onboarding_as_readonly_card() {
        let screen =
            "Welcome to Antigravity CLI!\n\nChoose your color scheme:\n  > terminal\n    dark\n";
        assert!(matches_screen(screen));
        let record = json!({
            "agent": "agy",
            "run_id": "run-1",
            "run_identity_version": 1,
            "supervisor": {},
        });
        let q = card(&record).unwrap();
        assert_eq!(q["source"], SOURCE);
        assert_eq!(q["can_answer"], false);
        assert!(q["question_id"]
            .as_str()
            .unwrap()
            .starts_with("agy-onboarding:"));
    }
}
