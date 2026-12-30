//! Bundled task delivery through the native writer and receipt store.
use super::*;

/// [`submit_task_message`] for a writer acting at the person's request
/// (review D2): `admit` runs under the input writer's own Root, after its
/// duplicate check and before anything is typed or counted, so the request
/// is checked again at the send's first effect, ordered with every
/// revocation. Its refusal sends nothing. A DeepSeek session, whose
/// delivery holds no Root, is refused at the person's request.
pub(crate) fn submit_task_message_admitted(
    session: &zerus_replica::SessionKey,
    text: &str,
    attachments: &[Value],
    admit: &dyn Fn() -> std::result::Result<(), String>,
) -> Result<Value> {
    local_sessions()?;
    if session.session.starts_with("dsh/") {
        return Err("a DeepSeek session does not take a task at the person's request; ask the person to send it".into());
    }
    input::submit_task_admitted(session, text, attachments, admit)
}

/// Pastes a task prompt or cancel message into `name` for its current run and
/// conversation, the way `hgs send` does, and returns the durable receipt.
pub(crate) fn submit_task_message(
    session: &zerus_replica::SessionKey,
    text: &str,
    attachments: &[Value],
) -> Result<Value> {
    local_sessions()?;
    if session.session.starts_with("dsh/") {
        let request = input::task_reply(
            session,
            "",
            &uuid::Uuid::new_v4().to_string(),
            text,
            attachments,
            Continuation::SameConversation,
        )?;
        return match dsh::witness::submit_witnessed(
            &session.session,
            &request,
            std::time::Duration::from_secs(10),
        ) {
            dsh::witness::Witnessed::Receipt(receipt) => Ok(receipt),
            dsh::witness::Witnessed::NotOffered { code, reason, .. } => Err(format!(
                "DeepSeek cancel notice refused ({}): {reason}",
                code.code()
            )),
            dsh::witness::Witnessed::Unknown { code, .. } => Err(format!(
                "DeepSeek cancel notice uncertain ({}); it is never sent again",
                code.code()
            )),
        };
    }
    input::submit_task(session, text, attachments)
}

/// The terminal gate's sentence for a terminal that holds input, for the
/// Teams tests that answer as the task command does (zerus-63rru.79).
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) use input::DRAFT as TERMINAL_DRAFT;
pub(crate) use input::{Continuation, CONVERSATION_GONE};
pub(crate) fn prepare_task_reply(
    session: &zerus_replica::SessionKey,
    dispatch: &str,
    id: &str,
    text: &str,
    attachments: &[Value],
    continuation: Continuation,
) -> Result<Value> {
    local_sessions()?;
    input::task_reply(session, dispatch, id, text, attachments, continuation)
}
pub(crate) fn submit_task_reply(name: &str, request: &Value) -> Result<Value> {
    input::submit(name, request.to_string().as_bytes(), None)
}
/// `submit_task_reply` for an attempt's input: an exact submitted receipt,
/// a live witness that the payload was never offered, or unknown.
pub(crate) fn submit_task_reply_witnessed(name: &str, request: &Value) -> input::Submission {
    input::submit_witnessed(name, request.to_string().as_bytes())
}
pub(crate) fn technical_review_notice(
    name: &str,
    request: &Value,
    admit: &dyn Fn() -> std::result::Result<(), String>,
) -> input::Submission {
    input::technical_review_notice(name, request.to_string().as_bytes(), admit)
}

/// The receipt store's answer for `request`, typed (#1519 R2).
pub(crate) fn task_reply_lookup(name: &str, request: &Value) -> Result<ReceiptLookup> {
    input::task_reply_lookup(name, request)
}
pub(crate) fn task_reply_receipt(name: &str, request: &Value) -> Result<Option<Value>> {
    input::task_reply_receipt(name, request)
}
