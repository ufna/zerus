//! Evidence shared by local observers and the input writer. A match proves
//! identity only. It never grants access to a session or permission to send.
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    pub name: &'a str,
    pub run_id: &'a str,
    pub conversation_id: &'a str,
}

impl Run<'_> {
    pub(crate) fn matches(self, value: &Value) -> bool {
        self.same_run(value) && value["conversation_id"] == self.conversation_id
    }

    fn same_run(self, value: &Value) -> bool {
        value["name"] == self.name && value["run_id"] == self.run_id
    }

    // Only the catalog encodes the lack of a first conversation as null.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn matches_row(self, row: &Value) -> bool {
        self.matches(row)
            || (self.conversation_id.is_empty()
                && row.get("conversation_id") == Some(&Value::Null)
                && self.same_run(row))
    }
}

/// The original input binding, retained independently of today's session.
/// A first message was submitted before the conversation was known.
pub(crate) struct Input<'a> {
    pub target: Run<'a>,
    pub request_id: &'a str,
    pub digest: &'a str,
}

impl Input<'_> {
    pub(super) fn matches(&self, receipt: &Value) -> bool {
        self.target.matches(receipt)
            && receipt["request_id"] == self.request_id
            && receipt["digest"] == self.digest
            && receipt["first_message"] == self.target.conversation_id.is_empty()
    }

    pub(crate) fn confirmed(&self, receipt: &Value) -> bool {
        self.matches(receipt) && submitted(receipt)
    }
}

/// Older terminal writers could retain a submitted status while recording
/// uncertainty after a failed persist. Explicit acknowledgements from the
/// Cursor transport also carry a delivery field.
pub(super) fn submitted(receipt: &Value) -> bool {
    receipt["status"] == "submitted"
        && (receipt["delivery"].is_null() || receipt["delivery"] == "submitted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_original_submission_can_confirm_an_input() {
        for conversation in ["", "original"] {
            let input = Input {
                target: Run {
                    name: "codex/example/test",
                    run_id: "run",
                    conversation_id: conversation,
                },
                request_id: "request",
                digest: "digest",
            };
            let first = conversation.is_empty();
            let receipt = json!({
                "name":input.target.name, "run_id":"run", "conversation_id":conversation,
                "request_id":"request", "digest":"digest", "first_message":first, "status":"submitted"
            });
            assert!(input.confirmed(&receipt));
            for (field, other) in [
                ("name", json!("other")),
                ("run_id", json!("other")),
                ("conversation_id", json!("other")),
                ("request_id", json!("other")),
                ("digest", json!("other")),
                ("first_message", json!(!first)),
                ("status", json!("in_progress")),
                ("delivery", json!("uncertain")),
                ("delivery", json!("not_confirmed")),
                ("delivery", json!(false)),
            ] {
                let mut changed = receipt.clone();
                changed[field] = other;
                assert!(!input.confirmed(&changed), "{field}");
            }
        }
    }
}
