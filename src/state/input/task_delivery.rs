//! Task input preparation. Native submission remains shared with ordinary sends.
use super::*;

/// Plain text for the session's current run and conversation (task prompts).
pub(in crate::state) fn submit_task(
    session: &zerus_replica::SessionKey,
    text: &str,
    attachments: &[Value],
) -> Result<Value> {
    let name = session.session.as_str();
    let record = read(name)?;
    if !session.session_id.is_empty() {
        let key = if string(&record, "launch_id").is_empty() {
            "run_id"
        } else {
            "launch_id"
        };
        if session.session_id != format!("{key}:{}", string(&record, key)) {
            return Err("task session identity changed; refresh the task".into());
        }
    }
    let request = json!({"request_id": uuid::Uuid::new_v4().to_string(), "text": text,
        "expected_run_id": string(&record, "run_id"),
        "expected_conversation_id": string(&record, "conversation_id"), "attachments": attachments});
    submit(name, request.to_string().as_bytes(), None)
}

/// [`submit_task`] whose `admit` check runs under Root right before the
/// first effect; see [`super::super::submit_task_message_admitted`].
pub(in crate::state) fn submit_task_admitted(
    session: &zerus_replica::SessionKey,
    text: &str,
    attachments: &[Value],
    admit: &dyn Fn() -> std::result::Result<(), String>,
) -> Result<Value> {
    let name = session.session.as_str();
    let record = read(name)?;
    if !session.session_id.is_empty() {
        let key = if string(&record, "launch_id").is_empty() {
            "run_id"
        } else {
            "launch_id"
        };
        if session.session_id != format!("{key}:{}", string(&record, key)) {
            return Err("task session identity changed; refresh the task".into());
        }
    }
    let request = json!({"request_id": uuid::Uuid::new_v4().to_string(), "text": text,
        "expected_run_id": string(&record, "run_id"),
        "expected_conversation_id": string(&record, "conversation_id"), "attachments": attachments});
    submit_admitted(
        name,
        request.to_string().as_bytes(),
        Origin::Person,
        false,
        Some(admit),
    )
}

/// How a task input is bound to the task's original dispatch when it
/// continues that dispatch, as a reopen does (zerus-63rru.64).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Continuation {
    /// The dispatch's run, and its conversation when the receipt records one:
    /// a task's session outside a team.
    SameRun,
    /// A team member, whose launch identity is checked first: the
    /// dispatch's conversation. A resumed member keeps its launch and its
    /// conversation, so a new run is no change; a dispatch receipt without a
    /// conversation still needs the same run, the only thing that binds it.
    SameConversation,
}
/// The team route's refusal when the member's session no longer has the
/// conversation the task was dispatched to: a clear or a replacement.
pub(crate) const CONVERSATION_GONE: &str =
    "the member's session no longer has the conversation this task was dispatched to";

pub(in crate::state) fn task_reply(
    session: &zerus_replica::SessionKey,
    dispatch: &str,
    id: &str,
    text: &str,
    attachments: &[Value],
    continuation: Continuation,
) -> Result<Value> {
    let hosted = session.session.starts_with("dsh/");
    if hosted && continuation == Continuation::SameRun {
        return Err("Hosted task inputs require the team's retained witnessed route".into());
    }
    let record = if hosted {
        super::super::dsh::binding(&session.session)?
    } else {
        read(&session.session)?
    };
    let key = if string(&record, "launch_id").is_empty() {
        "run_id"
    } else {
        "launch_id"
    };
    if session.session_id.is_empty()
        || session.session_id != format!("{key}:{}", string(&record, key))
    {
        return Err("task execution identity changed; refresh before sending".into());
    }
    if let Ok(dispatch) = uuid::Uuid::parse_str(dispatch) {
        let bytes = fs::read(
            absolute_root()?
                .join(if hosted {
                    "dsh/receipts"
                } else {
                    "input_receipts"
                })
                .join(format!("{dispatch}.json")),
        )
        .map_err(|_| "the task dispatch receipt is unavailable; delivery is not authorized")?;
        let receipt: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let changed = || {
            "the task's dispatched run or conversation changed; refresh or hand off the task explicitly".to_owned()
        };
        let same_run = string(&receipt, "run_id") == string(&record, "run_id");
        let recorded = !string(&receipt, "conversation_id").is_empty();
        let same_conversation =
            !recorded || receipt["conversation_id"] == record["conversation_id"];
        if !session_ops::submitted(&receipt) {
            return Err(changed());
        }
        match continuation {
            Continuation::SameRun if !same_run || !same_conversation => return Err(changed()),
            Continuation::SameConversation if !same_conversation => {
                return Err(CONVERSATION_GONE.into())
            }
            Continuation::SameConversation if !recorded && !same_run => return Err(changed()),
            _ => {}
        }
    }
    let request = json!({"request_id":id,"text":text,"attachments":attachments,
        "expected_run_id":string(&record,"run_id"),"expected_conversation_id":string(&record,"conversation_id")});
    let parsed: Request = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
    validate(&parsed)?;
    Ok(request)
}

/// Recovery is read-only, even when no receipt exists. Absence after a crash
/// does not authorize another terminal submission.
pub(in crate::state) fn task_reply_receipt(name: &str, request: &Value) -> Result<Option<Value>> {
    match task_reply_lookup(name, request)? {
        Lookup::Absent => Ok(None),
        Lookup::Found(receipt) => Ok(Some(receipt)),
        Lookup::Other => Err("message receipt identity or content does not match".into()),
    }
}

pub(in crate::state) fn task_reply_lookup(name: &str, request: &Value) -> Result<Lookup> {
    let parsed: Request = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
    let digest = format!("{:x}", Sha256::digest(request.to_string().as_bytes()));
    lookup(&session_ops::Input {
        target: session_ops::Run {
            name,
            run_id: &parsed.expected_run_id,
            conversation_id: &parsed.expected_conversation_id,
        },
        request_id: &parsed.request_id,
        digest: &digest,
    })
}

/// An automatic review notice only offers its own exact payload. It does
/// not apply settings, cancel recovery or grant person-request authority.
pub(in crate::state) fn technical_review_notice(
    name: &str,
    input: &[u8],
    admit: &dyn Fn() -> std::result::Result<(), String>,
) -> Submission {
    match submit_core(
        name,
        input,
        Origin::TechnicalReview,
        false,
        SendMode::Ordinary,
        Some(admit),
        ProcessCheck::Legacy,
    ) {
        Ok(receipt) => Submission::Receipt(receipt),
        Err(Failure::NotOffered(witness)) => Submission::NotOffered(*witness),
        Err(Failure::Unknown(error)) => Submission::Unknown(error),
        Err(Failure::TerminalRefusal(_)) => {
            Submission::Unknown("Review notice result unavailable.".into())
        }
    }
}
