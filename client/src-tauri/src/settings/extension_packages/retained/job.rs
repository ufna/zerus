//! Saved reports use an opaque view token. Only inspection can reveal that
//! another report exists, without its identity, package or counters.
use super::{digest, Manifest, Read, Request, UNAVAILABLE};
use serde_json::{json, Value};

const SAFE_INTEGER: u64 = (1 << 53) - 1;

pub(super) enum Job {
    Inspect,
    Start(String),
    Pause(String),
    Resume(String),
}

impl Job {
    pub(super) fn take(value: &mut Value) -> Read<Self> {
        let fields = value.as_object_mut().ok_or(UNAVAILABLE)?;
        let action = fields.remove("action").ok_or(UNAVAILABLE)?;
        match (action.as_str(), fields.remove("token")) {
            (Some("inspect"), None) => Ok(Self::Inspect),
            (Some("start"), Some(Value::String(t))) if t == "idle" || digest(&t) => {
                Ok(Self::Start(t))
            }
            (Some("pause"), Some(Value::String(t))) if digest(&t) => Ok(Self::Pause(t)),
            (Some("resume"), Some(Value::String(t))) if digest(&t) => Ok(Self::Resume(t)),
            _ => Err(UNAVAILABLE),
        }
    }

    pub(super) fn control(&self) -> bool {
        matches!(self, Self::Inspect | Self::Pause(_))
    }

    pub(super) fn verb(&self) -> &'static str {
        match self {
            Self::Inspect => "inspect",
            Self::Start(_) => "start",
            Self::Pause(_) => "pause",
            Self::Resume(_) => "resume",
        }
    }

    pub(super) fn view(&self, request: &Request) -> Value {
        let mut view = json!({"run_id":request.run_id,"conversation_id":request.conversation_id});
        if let Self::Start(token) | Self::Pause(token) | Self::Resume(token) = self {
            view["expected"] = json!(token);
        }
        view
    }

    pub(super) fn project(
        &self,
        request: &Request,
        manifest: &Manifest,
        bytes: &[u8],
    ) -> Read<Value> {
        let source: Value = serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?;
        let token = source["token"].as_str().ok_or(UNAVAILABLE)?;
        let status = source["status"].as_str().ok_or(UNAVAILABLE)?;
        let mut reply =
            json!({"schema":2, "scope":"retained_activity","status":status,"token":token});
        match status {
            "idle" if matches!(self, Self::Inspect) && token == "idle" => {}
            "other" if matches!(self, Self::Inspect) && digest(token) => {
                reply["active"] = json!(source["active"].as_bool().ok_or(UNAVAILABLE)?);
            }
            _ if digest(token) => {
                let pages = source["pages"]
                    .as_u64()
                    .filter(|n| *n <= SAFE_INTEGER)
                    .ok_or(UNAVAILABLE)?;
                let counters =
                    request.counters(manifest, &source, SAFE_INTEGER.min(pages * 128))?;
                let rows = counters["rows"].as_u64().ok_or(UNAVAILABLE)?;
                let reason = &source["reason"];
                let prefix = pages > 0 && pages <= rows;
                let valid = match status {
                    "running" | "pausing" => prefix && reason.is_null(),
                    // A final page can be empty, as in the owner's Job::valid.
                    "complete" => pages > 0 && reason.is_null(),
                    "paused" => {
                        prefix
                            && matches!(
                                reason.as_str(),
                                Some(
                                    "requested"
                                        | "budget"
                                        | "busy"
                                        | "interrupted"
                                        | "source_unavailable"
                                )
                            )
                    }
                    "invalid" => {
                        pages == 0
                            && matches!(reason.as_str(), Some("source_changed" | "retention_gap"))
                    }
                    _ => false,
                };
                if !valid {
                    return Err(UNAVAILABLE);
                }
                reply = counters;
                reply["token"] = json!(token);
                reply["pages"] = json!(pages);
                reply["status"] = json!(status);
                reply["reason"] = reason.clone();
            }
            _ => return Err(UNAVAILABLE),
        }
        // Check the entire shape, including missing nulls and any attempt
        // to expose the opaque job ID, saved cursor or a different grant.
        if reply != source {
            return Err(UNAVAILABLE);
        }
        Ok(reply)
    }
}
