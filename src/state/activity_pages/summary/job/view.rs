//! A desktop view never discovers a different report's identity or counters.
//! A token records the exact review, not permission to read the journal.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    pub(super) run_id: String,
    pub(super) conversation_id: String,
    #[serde(default, deserialize_with = "present_value")]
    pub(super) expected: Option<String>,
}

pub(super) fn parse<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<View>, D::Error> {
    let raw = <&serde_json::value::RawValue>::deserialize(input)?;
    if !raw.get().starts_with('{') {
        return Err(serde::de::Error::custom(BAD));
    }
    serde_json::from_str(raw.get())
        .map(Some)
        .map_err(serde::de::Error::custom)
}

impl View {
    pub(super) fn valid(&self, verb: &str) -> bool {
        match (verb, self.expected.as_deref()) {
            ("inspect", None) | ("start", Some("idle")) => true,
            ("start" | "resume" | "pause", Some(value)) => {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            }
            _ => false,
        }
    }
}

pub(super) fn selection(request: &Request) -> String {
    let identity = if request.run_id.is_some() {
        json!([
            "activity-view-v1",
            request.name,
            request.session_id,
            request.run_id,
            request.conversation_id
        ])
    } else {
        // Preserve the established CLI resume key for both schemas.
        json!([request.name, request.session_id])
    };
    format!("{:x}", Sha256::digest(identity.to_string()))
}

fn owns(request: &Request, job: &Job) -> bool {
    job.selection == selection(request)
        && job.package_digest.as_deref() == request.package.as_ref().map(Projection::digest)
}

fn token(request: &Request, job: &Job) -> String {
    // The report can advance while Pause travels to the worker. Pin that
    // invocation across page commits. Replacement requires an exact snapshot.
    let state = match job.phase {
        Phase::Running | Phase::Pausing => json!([job.job_id, job.attempt, job.phase]),
        _ => json!(job),
    };
    let review = json!([
        "activity-review-v1",
        selection(request),
        request.package.as_ref().map(Projection::digest),
        state
    ]);
    format!("{:x}", Sha256::digest(review.to_string()))
}

// Called under the same control lock as the transition. A new job keeps the
// worker lease through its first verified page before replacing the old one.
pub(super) fn admit(
    verb: &str,
    request: &Request,
    expected: &str,
    job: Option<&Job>,
) -> Result<()> {
    let Some(job) = job else {
        return if verb == "start" && expected == "idle" {
            Ok(())
        } else {
            Err(STALE.into())
        };
    };
    if token(request, job) != expected {
        return Err(STALE.into());
    }
    let active = matches!(job.phase, Phase::Running | Phase::Pausing);
    if active && matches!(verb, "start" | "resume") {
        return Err(BUSY.into());
    }
    if verb != "start"
        && (!owns(request, job)
            || !matches!(
                (verb, job.phase),
                ("pause", Phase::Running) | ("resume", Phase::Paused(_))
            ))
    {
        return Err(STALE.into());
    }
    Ok(())
}

pub(super) fn output(request: &Request, current: Option<&Job>) -> Result<Value> {
    binding(request)?;
    let Some(job) = current else {
        let mut reply = idle(2);
        reply["token"] = json!("idle");
        return Ok(reply);
    };
    let mut reply = if owns(request, job) {
        let mut reply = job.output(request.package.as_ref());
        reply.as_object_mut().unwrap().remove("job_id");
        reply
    } else {
        json!({"schema":2, "scope":"retained_activity", "status":"other",
            "active":matches!(job.phase, Phase::Running | Phase::Pausing)})
    };
    reply["token"] = json!(token(request, job));
    Ok(reply)
}
