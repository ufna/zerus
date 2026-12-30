//! A voice submission has two distinct byte strings. The window marks the
//! recording and its route. Only the worker which saw this audio accepted
//! by speech can bind a fresh terminal receipt to the resulting text.
use super::*;
use crate::desktop::person_mark::Mark;

const FIELD: &str = "desktop_voice";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn admit(
    config: &crate::config::Config,
    job: &mut Value,
    request: &Value,
    raw: &[u8],
    pcm: &[u8],
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let frontend = || crate::desktop::person_mark::voice_frontend(config);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let frontend = || false;
    if let Some(mark) = crate::desktop::person_mark::lookup(config, string(job, "id")) {
        record(job, request, raw, pcm, &mark, frontend);
    }
}

fn context(job: &Value) -> Value {
    json!([
        job["id"],
        job["name"],
        job["run_id"],
        job["conversation_id"],
        job["agent"],
        job["account_id"],
        job["agent_home"],
        job["speech"]
    ])
}

fn record(
    job: &mut Value,
    request: &Value,
    raw: &[u8],
    pcm: &[u8],
    mark: &Mark,
    frontend: impl FnOnce() -> bool,
) {
    // This runs only on the proposed new row. Store::admit never updates an
    // existing job or reattaches proof from a refused operation to a retry.
    if request["action"] != "submit"
        || request.get("rejection").is_some()
        || request.get("message_id").is_some()
        || request.get("first_session_id").is_some()
        || request.get("video").is_some()
        || request["speech"].get("direct").is_some()
        || request["request_id"] != job["id"]
        || request["expected_run_id"] != job["run_id"]
        || request["expected_conversation_id"] != job["conversation_id"]
        || request["speech"] != job["speech"]
        || !matches!(string(job, "agent"), "codex" | "claude")
        || mark.session != job["name"]
        || mark.run_id != job["run_id"]
        || mark.conversation_id != job["conversation_id"]
        || mark.conversation_id.is_empty()
        || mark.input_sha256 != digest(raw)
        || !frontend()
    {
        return;
    }
    job[FIELD] =
        json!({"original":mark.input_sha256,"at":mark.at,"context":context(job),"pcm":digest(pcm)});
}

pub(super) fn take(job: &mut Value) -> Option<Value> {
    job.as_object_mut()?.remove(FIELD)
}

pub(super) fn missing(job: &Value, response: &Value) -> bool {
    response["schema"] == 1
        && response["job_id"] == job["asr_id"]
        && response["state"] == "failed"
        && response["error_code"] == "not_found"
}

fn clean(job: &Value, response: &Value) -> bool {
    uuid(&job["asr_id"])
        && response["schema"] == 1
        && response["job_id"] == job["asr_id"]
        && response.get("error_code").is_none()
        && response.get("error").is_none()
}

/// Speech permanently reserves each attempt UUID for one fingerprint of
/// profile, PCM and revision (jobs.py::_submit). A pre-existing status is
/// insufficient. Require the synchronous acknowledgement of our own submit.
pub(super) fn acknowledge(job: &mut Value, mut proof: Value, pcm: &[u8], reply: &Value) {
    if job["attempt"] == 1
        && proof.get("asr_id").is_none()
        && proof["context"] == context(job)
        && proof["pcm"] == digest(pcm)
        && clean(job, reply)
        && reply["state"] == "queued"
        && reply.get("text").is_none()
    {
        proof["asr_id"] = job["asr_id"].clone();
        job[FIELD] = proof;
    }
}

fn send(id: &Value, run: &Value, conversation: &Value, text: &Value) -> String {
    json!({"request_id":id,"expected_run_id":run,"expected_conversation_id":conversation,"text":text}).to_string()
}

pub(super) fn payload(job: &Value) -> String {
    send(
        &job["id"],
        &job["run_id"],
        &job["conversation_id"],
        &job["transcript"],
    )
}

pub(super) fn recognized(job: &mut Value, result: &Value) {
    let Some(mut proof) = take(job) else { return };
    if !clean(job, result) || proof["asr_id"] != job["asr_id"] || proof["context"] != context(job) {
        return;
    }
    match string(result, "state") {
        "queued" | "running" if result.get("text").is_none() => (),
        "completed"
            if job["state"] == "ready"
                && !string(job, "transcript").is_empty()
                && string(result, "text").trim() == job["transcript"]
                && job["transcript_truncated"] != true =>
        {
            proof["send"] = json!(digest(payload(job).as_bytes()));
        }
        _ => return,
    }
    job[FIELD] = proof;
}

/// Only this module can construct one. It travels into the original input
/// writer in memory, never through an argument, a request or a retry.
pub(in crate::state) struct Delivery(Value);

pub(super) fn delivery(job: &mut Value, bytes: &str) -> Option<Delivery> {
    let proof = take(job)?;
    (job["state"] == "ready"
        && job["attempt"] == 1
        && proof["context"] == context(job)
        && proof["asr_id"] == job["asr_id"]
        && proof["send"] == digest(bytes.as_bytes()))
    .then(|| {
        Delivery(json!({"original":proof["original"],"at":proof["at"],
            "asr_id":proof["asr_id"],"send":proof["send"]}))
    })
}

impl Delivery {
    pub(in crate::state) fn bind(&self, receipt: &mut Value) {
        if receipt["transport"] == "terminal" && receipt["digest"] == self.0["send"] {
            receipt[FIELD] = self.0.clone();
        }
    }
}

/// Rechecked from the private receipt at prompt binding and on every use.
/// The ordinary pending request, native witness and turn checks still apply.
pub(in crate::state) fn matches(mark: &Mark, receipt: &Value) -> bool {
    let proof = &receipt[FIELD];
    proof["original"] == mark.input_sha256
        && proof["at"] == mark.at
        && uuid(&proof["asr_id"])
        && receipt["transport"] == "terminal"
        && receipt["attachments"].as_array().is_some_and(Vec::is_empty)
        && receipt["text"] == receipt["submitted_text"]
        && !string(receipt, "text").is_empty()
        && proof["send"] == receipt["digest"]
        && proof["send"]
            == digest(
                send(
                    &receipt["request_id"],
                    &receipt["run_id"],
                    &receipt["conversation_id"],
                    &receipt["text"],
                )
                .as_bytes(),
            )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PCM: &[u8] = &[42; 3200];
    const WORDS: &str = "Собери тестовый проект";
    fn fixture() -> (Value, Value, Mark) {
        let id = uuid::Uuid::new_v4().to_string();
        let profile = json!({"machine_id":uuid::Uuid::new_v4().to_string(),"profile_id":"fixture","profile_revision":1});
        let request = json!({"action":"submit","request_id":id,"expected_run_id":"run","expected_conversation_id":"conversation",
            "speech":profile,"audio":{"format":"pcm_s16le","sample_rate":16000,"channels":1,"data_base64":STANDARD.encode(PCM)}});
        prepare_request(&request).unwrap();
        let mark = Mark {
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            session: "codex/example/voice".into(),
            origin: "desktop".into(),
            input_sha256: digest(request.to_string().as_bytes()),
            at: 1000,
        };
        let job = json!({"id":id,"agent":"codex","name":mark.session,"agent_home":"/synthetic/codex","account_id":"fixture",
            "run_id":mark.run_id,"conversation_id":mark.conversation_id,"attempt":0,"speech":profile,
            "state":"queued","created_at":1.0,"revision":1,"audio":{"bytes":PCM.len()+44,"waveform":vec![0;64]}});
        (job, request, mark)
    }

    // Stub only the native frontend ancestry. The rest of the binding is real.
    fn offered() -> (Value, Value, Mark) {
        let (mut job, request, mark) = fixture();
        record(
            &mut job,
            &request,
            request.to_string().as_bytes(),
            PCM,
            &mark,
            || true,
        );
        assert!(job[FIELD].is_object());
        assert!(public(&job).get(FIELD).is_none());
        (job, request, mark)
    }
    fn attempt(job: &mut Value) -> Value {
        job["attempt"] = json!(1);
        job["state"] = json!("transcribing");
        job["asr_id"] = json!(uuid::Uuid::new_v4().to_string());
        assert!(missing(
            job,
            &json!({"schema":1,"job_id":job["asr_id"],"state":"failed","error_code":"not_found"})
        ));
        json!({"schema":1,"job_id":job["asr_id"],"state":"queued"})
    }
    fn complete(job: &mut Value) {
        let response = json!({"schema":1,"job_id":job["asr_id"],"state":"completed","text":WORDS});
        speech_result(job, &response).unwrap();
        recognized(job, &response);
    }

    #[test]
    fn only_a_fresh_gui_offer_binds_the_original_audio_route_and_target() {
        let (mut job, request, mark) = fixture();
        record(
            &mut job,
            &request,
            request.to_string().as_bytes(),
            PCM,
            &mark,
            || false,
        );
        assert!(take(&mut job).is_none());
        for field in [
            "request_id",
            "expected_run_id",
            "expected_conversation_id",
            "message_id",
            "rejection",
            "first_session_id",
            "video",
        ] {
            let mut changed = request.clone();
            changed[field] = json!("different");
            record(
                &mut job,
                &changed,
                changed.to_string().as_bytes(),
                PCM,
                &mark,
                || true,
            );
            assert!(take(&mut job).is_none(), "{field}");
        }
        let mut changed = request.clone();
        changed["audio"]["data_base64"] = json!(STANDARD.encode([43; 3200]));
        record(
            &mut job,
            &changed,
            changed.to_string().as_bytes(),
            PCM,
            &mark,
            || true,
        );
        assert!(take(&mut job).is_none());
        job["name"] = json!("codex/example/another");
        record(
            &mut job,
            &request,
            request.to_string().as_bytes(),
            PCM,
            &mark,
            || true,
        );
        assert!(take(&mut job).is_none());
    }

    #[test]
    fn status_without_exact_submit_and_colliding_jobs_never_prove_delivery() {
        let (mut original, _, _) = offered();
        let ack = attempt(&mut original);
        for (field, value) in [
            ("job_id", json!("other")),
            ("state", json!("completed")),
            ("error_code", json!("request_conflict")),
            ("text", json!(WORDS)),
            ("schema", json!(2)),
        ] {
            let mut response = ack.clone();
            response[field] = value;
            let mut job = original.clone();
            let proof = take(&mut job).unwrap();
            acknowledge(&mut job, proof, PCM, &response);
            assert!(take(&mut job).is_none(), "{field}");
        }
        for bad in ["pcm", "profile", "stale", "missing"] {
            let mut job = original.clone();
            if bad == "profile" {
                job["speech"]["profile_revision"] = json!(2);
            }
            if bad == "stale" {
                job["attempt"] = json!(2);
            }
            if bad != "missing" {
                let proof = take(&mut job).unwrap();
                acknowledge(
                    &mut job,
                    proof,
                    if bad == "pcm" { b"other" } else { PCM },
                    &ack,
                );
            }
            complete(&mut job);
            assert_eq!(job["transcript"], WORDS);
            let bytes = payload(&job);
            assert!(delivery(&mut job, &bytes).is_none(), "{bad}");
        }
    }

    #[test]
    fn transcribed_voice_binds_one_terminal_receipt_and_the_observed_native_turn() {
        let (mut job, _, mark) = offered();
        let ack = attempt(&mut job);
        let proof = take(&mut job).unwrap();
        acknowledge(&mut job, proof, PCM, &ack);
        recognized(&mut job, &ack);
        complete(&mut job);
        let mut edited = job.clone();
        edited["transcript"] = json!("replaced");
        let changed = payload(&edited);
        assert!(delivery(&mut edited, &changed).is_none());
        let bytes = payload(&job);
        let proof = delivery(&mut job, &bytes).unwrap();
        assert!(delivery(&mut job, &bytes).is_none());
        let mut receipt = json!({"request_id":job["id"],"run_id":mark.run_id,"conversation_id":mark.conversation_id,
            "text":WORDS,"submitted_text":WORDS,"attachments":[],"digest":digest(bytes.as_bytes()),
            "transport":"terminal","status":"submitted","codex_terminal_turn_id":"turn-1"});
        // An identical ordinary send, even with the same UUID, has no proof.
        assert!(!matches(&mark, &receipt));
        proof.bind(&mut receipt);
        assert!(matches(&mark, &receipt));
        assert!(person_turn::delivered(&job, &receipt, &json!("turn-1")));
        assert!(!person_turn::delivered(&job, &receipt, &json!("turn-2")));
        for key in [
            "text",
            "submitted_text",
            "digest",
            "request_id",
            "run_id",
            "conversation_id",
            "transport",
            "attachments",
        ] {
            let mut other = receipt.clone();
            other[key] = json!("other");
            assert!(!matches(&mark, &other), "{key}");
        }
    }

    #[test]
    fn speech_worker_requires_the_original_submit_ack_before_reading_the_transcript() {
        for lose_ack in [false, true] {
            let (mut job, _, _) = offered();
            let ack = attempt(&mut job);
            let directory = crate::platform::user_tempdir();
            let path = directory.path().join("voice");
            let mut store = Store::open_at(&path).unwrap();
            let message = string(&job, "id").to_owned();
            let asr = job["asr_id"].clone();
            let audio = wav(PCM);
            store.insert(&job, &digest(&audio), &audio).unwrap();
            let mut calls = Vec::new();
            transcribe(&store, job, |request| {
                let action = string(request, "action");
                calls.push(action.to_owned());
                if action == "status" {
                    assert_eq!(request["job_id"], asr);
                    return Ok(
                        json!({"schema":1,"job_id":asr,"state":"failed","error_code":"not_found"}),
                    );
                }
                assert_eq!(request["request_id"], asr);
                assert_eq!(request["profile_id"], "fixture");
                assert_eq!(request["profile_revision"], 1);
                assert_eq!(request["audio"]["data_base64"], STANDARD.encode(PCM));
                assert!(store.get(&message).unwrap().unwrap().get(FIELD).is_none());
                if lose_ack {
                    Err("lost".into())
                } else {
                    Ok(ack.clone())
                }
            })
            .unwrap();
            assert_eq!(calls, ["status", "submit"]);
            drop(store);
            let reopened = Store::open_at(&path).unwrap();
            let waiting = reopened.get(&message).unwrap().unwrap();
            transcribe(&reopened, waiting, |request| {
                assert_eq!(request["action"], "status");
                assert_eq!(request["job_id"], asr);
                Ok(json!({"schema":1,"job_id":asr,"state":"completed","text":WORDS}))
            })
            .unwrap();
            let mut ready = reopened.get(&message).unwrap().unwrap();
            assert_eq!(ready["state"], "ready");
            assert_eq!(ready["transcript"], WORDS);
            let bytes = payload(&ready);
            assert_eq!(delivery(&mut ready, &bytes).is_some(), !lose_ack);
            assert!(delivery(&mut ready, &bytes).is_none());
        }
    }

    #[test]
    fn a_replayed_voice_admission_cannot_restore_an_already_spent_offer() {
        let (original, request, _) = offered();
        let directory = crate::platform::user_tempdir();
        let path = directory.path().join("voice");
        let mut store = Store::open_at(&path).unwrap();
        let audio = wav(PCM);
        let mut job = match store
            .admit(&request, &original, &original, &audio, &[], false)
            .unwrap()
        {
            acceptance::Admission::Accepted(job) => job,
            _ => panic!("expected admission"),
        };
        let _ = attempt(&mut job);
        assert!(take(&mut job).is_some());
        assert!(store.save(&mut job).unwrap());
        drop(store);
        let mut reopened = Store::open_at(&path).unwrap();
        let acceptance::Admission::Accepted(mut replay) = reopened
            .admit(&request, &original, &original, &audio, &[], false)
            .unwrap()
        else {
            panic!("expected the original")
        };
        assert!(take(&mut replay).is_none());
        complete(&mut replay);
        let bytes = payload(&replay);
        assert!(delivery(&mut replay, &bytes).is_none());
    }
}
