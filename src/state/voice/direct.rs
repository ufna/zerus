//! Direct audio to the single, launch-owned Codex thread. The voice worker
//! only wakes the supervisor. Only the supervisor can make a native offer.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command};
use std::time::Instant;
use tungstenite::WebSocket;
#[cfg(unix)]
#[path = "direct/unix.rs"]
mod transport;
#[cfg(windows)]
#[path = "direct/windows.rs"]
mod transport;

mod bridge;
use crate::providers::voice::codex as protocol;

fn flag() -> PathBuf {
    root().join("codex-direct-audio-v1")
}
fn enabled() -> bool {
    hook_health::read_bounded(&flag(), 32)
        .ok()
        .flatten()
        .as_deref()
        == Some(b"enabled\n")
}

pub(super) fn configure(action: &str) -> Result<i32> {
    let path = flag();
    match action {
        "enable" if !enabled() => {
            fs::create_dir_all(root()).map_err(err)?;
            crate::platform::private_open(OpenOptions::new().create_new(true).write(true))
                .open(path)
                .map_err(err)?
                .write_all(b"enabled\n")
                .map_err(err)?;
        }
        "disable" if path.exists() => fs::remove_file(path).map_err(err)?,
        "enable" | "disable" | "status" => (),
        _ => return Err("usage: hgs voice codex-direct enable|disable|status".into()),
    }
    println!("{}", json!({"schema":1,"codex_direct":enabled()}));
    Ok(0)
}

pub(in crate::state) fn supports_terminal(help: &str) -> bool {
    let has = |flag| help.split_whitespace().any(|word| word == flag);
    has("--remote") && (!cfg!(windows) || has("--remote-auth-token-env"))
}

pub(in crate::state) fn launchable(argv: &[String]) -> bool {
    if !enabled() || argv.first().is_none_or(|a| a != "codex") {
        return false;
    }
    // Only native ChatGPT sessions using the built-in endpoint. Keep all
    // custom launch commands, config overrides and resume recipes unchanged.
    if [
        "OPENAI_BASE_URL",
        "OPENAI_API_BASE",
        "CODEX_API_BASE_URL",
        "CHATGPT_BASE_URL",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "CODEX_CHATGPT_BASE_URL",
    ]
    .iter()
    .any(|key| std::env::var_os(key).is_some())
    {
        return false;
    }
    // Node launchers introduce another process between the supervised PID
    // and the WebSocket peer. Leave them on the existing terminal path.
    let Some(binary) = crate::platform::which("codex").and_then(|p| fs::canonicalize(p).ok())
    else {
        return false;
    };
    #[cfg(windows)]
    if !binary
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        // A Node shim is not the TCP peer. Keep ordinary terminals intact.
        return false;
    }
    if matches!(
        binary.extension().and_then(|s| s.to_str()),
        Some("js" | "mjs" | "cjs")
    ) {
        return false;
    }
    let Some(home) = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| crate::platform::home_dir().map(|p| p.join(".codex")))
    else {
        return false;
    };
    let mut model = None;
    let mut args = argv.iter().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dangerously-bypass-approvals-and-sandbox" | "--no-alt-screen" => (),
            "-m" | "--model" => {
                let Some(value) = args.next() else {
                    return false;
                };
                if model.replace(value.as_str()).is_some() {
                    return false;
                }
            }
            "-c" | "--config" => {
                let Some((key, value)) = args.next().and_then(|a| a.split_once('=')) else {
                    return false;
                };
                match key {
                    "model" => {
                        if model.replace(value.trim_matches(['\'', '"'])).is_some() {
                            return false;
                        }
                    }
                    "model_reasoning_effort" | "service_tier" => (),
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    hook_health::read_bounded(&home.join("config.toml"), 1024 * 1024)
        .is_ok_and(|bytes| protocol::candidate(bytes.as_deref().unwrap_or_default(), model))
}

const SERVER: [&str; 3] = ["app-server", "--listen", "stdio://"];

/// Check the private launch record and native arguments. The caller must
/// separately prove ancestry and the original supervised process birth.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(in crate::state) fn owns_server(record: &Value, argv: &[String]) -> bool {
    let owner = &record["codex_voice"];
    record["agent"] == "codex"
        && uuid(&owner["generation"])
        && uuid(&owner["run"])
        && owner["run"] == record["run_id"]
        && argv.get(1..=3).is_some_and(|args| args == SERVER)
}

pub(in crate::state) fn run(argv: &[String], name: &str, run: &str) -> Result<i32> {
    let generation = uuid::Uuid::new_v4().to_string();
    let (listener, mut control) = transport::bind(&generation)?;
    let mut display = transport::terminal(&listener, argv)?;
    let server = [
        argv[0].clone(),
        SERVER[0].into(),
        SERVER[1].into(),
        SERVER[2].into(),
    ];
    let mut child = supervisor::spawn_checked(&server, name, run, None, |record| {
        if record["agent"] != "codex" || !string(record, "conversation_id").is_empty() {
            return Err("Direct voice requires a fresh Codex session".into());
        }
        record["codex_voice"] = json!({"run":run,"generation":generation});
        #[cfg(unix)]
        {
            record["codex_voice"]["dir"] = json!(control.directory.path());
        }
        Ok(())
    })?;
    let launch = zerus_client_core::child_environment::spawn(&mut display);
    drop(display);
    let outcome = match launch {
        Ok(mut tui) => {
            let result = bridge::serve(listener, &mut control, &mut child, &mut tui);
            // Dropping the pipe closes our own App Server. No process group
            // signal, PID lookup, daemon shutdown or external terminal action.
            drop(child.child.stdin.take());
            let deadline = Instant::now() + Duration::from_secs(2);
            while tui.try_wait().map_err(err)?.is_none() {
                if Instant::now() >= deadline {
                    // This is the ephemeral display client for our closed pipe.
                    let _ = tui.kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let status = tui.wait().map_err(err);
            result.and(status)
        }
        Err(e) => Err(err(e)),
    };
    drop(child.child.stdin.take());
    let until = Instant::now() + Duration::from_secs(5);
    while child.child.try_wait().map_err(err)?.is_none() {
        if Instant::now() >= until {
            let _ = child.child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let status = supervisor::wait(&mut child.child)?;
    let terminal_status = outcome.as_ref().copied().unwrap_or(status);
    let status = if !status.success() {
        status
    } else {
        terminal_status
    };
    supervisor::finish(name, run, child.child.id(), status)?;
    outcome?;
    Ok(crate::platform::ExitInfo::of(status).exit_code())
}

// The control endpoint accepts only an availability probe or a durable message ID.
// No client chooses audio bytes, a model, a thread or an arbitrary RPC.
fn contact(record: &Value, request: &str) -> Result<Value> {
    let owner = &record["codex_voice"];
    if owner["run"] != record["run_id"] || !uuid(&owner["generation"]) || !process_alive(record) {
        return Err("No live voice channel".into());
    }
    let mut socket = transport::contact(record)?;
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(err)?;
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(err)?;
    writeln!(socket, "{request}").map_err(err)?;
    let mut line = String::new();
    BufReader::new(socket.take(1024))
        .read_line(&mut line)
        .map_err(err)?;
    serde_json::from_str(&line).map_err(err)
}

pub(super) fn profile(target: &Value) -> Option<Value> {
    if !target["codex_voice"].is_object() || !enabled() {
        return None;
    }
    let reply = contact(target, "profile").ok()?;
    let first = first::eligible(target) && reply["first_prompt"] == true && uuid(&reply["thread"]);
    ((first || reply["thread"] == target["conversation_id"])
        && reply["route"]["direct"] == target["codex_voice"]["generation"]
        && rejection::direct_route(&reply["route"]))
    .then(|| reply["route"].clone())
}

pub(super) fn step(store: &Store, mut job: Value) -> Result<()> {
    if job["state"] == "direct_offered" {
        if now() - job["offered_at"].as_f64().unwrap_or_default() > 30. {
            settle(&mut job, None, true);
            store.save(&mut job)?;
        }
        return Ok(());
    }
    if job["state"] != "direct_pending" {
        return Err("Invalid direct voice state".into());
    }
    if now() - job["created_at"].as_f64().unwrap_or_default() > MAX_AGE {
        failure(
            &mut job,
            "processing_expired",
            "The recording expired before delivery.",
        );
    } else if let Ok(target) = current(&job) {
        if enabled()
            && target["codex_voice"]["generation"] == job["speech"]["direct"]
            && process_alive(&target)
        {
            // A timeout may happen after a successful reservation. Do not
            // save a speculative result. The next pass rereads the durable row.
            if contact(&target, string(&job, "id")).is_ok_and(|v| v == "changed") {
                failure(
                    &mut job,
                    "direct_changed",
                    "The audio destination changed. The recording was not sent.",
                );
            } else {
                return Ok(());
            }
        } else {
            failure(
                &mut job,
                "target_changed",
                "The original voice session is unavailable.",
            );
        }
    } else {
        failure(
            &mut job,
            "target_changed",
            "The original voice session is unavailable.",
        );
    }
    store.save(&mut job)?;
    Ok(())
}

struct Offer {
    job: Value,
    rpc: String,
    url: String,
    turn: Option<String>,
    echo: Option<(String, String)>,
    started: Instant,
}

impl Offer {
    fn reserve(
        target: &Value,
        route: &Value,
        id: &str,
        first_prompt: bool,
    ) -> Result<Option<Self>> {
        let store = Store::open()?;
        let Some(mut job) = store.get(id)? else {
            return Ok(None);
        };
        let first = first::unbound(&job);
        let matches = if first {
            first_prompt && first::same_run(&job, target)
        } else {
            belongs(&job, target)
        };
        if job["state"] != "direct_pending"
            || !matches
            || job["run_id"] != target["run_id"]
            || job["speech"] != *route
            || !enabled()
        {
            return Ok(None);
        }
        let audio = store.audio(id)?;
        if audio.len() < 46
            || audio.len() > 3_840_044
            || Some(audio.len() as u64) != job["audio"]["bytes"].as_u64()
            || job["direct_sha256"] != format!("{:x}", Sha256::digest(&audio))
        {
            failure(
                &mut job,
                "recording_changed",
                "The stored recording changed. No audio was sent.",
            );
            store.save(&mut job)?;
            return Ok(None);
        }
        let url = format!("data:audio/wav;base64,{}", STANDARD.encode(audio));
        let _guard = lock(None)?;
        let Ok(current) = input::direct_ready(
            string(&job, "name"),
            string(&job, "run_id"),
            string(target, "conversation_id"),
            first,
        ) else {
            return Ok(None);
        };
        if !belongs(&job, &current)
            || (first && !first::eligible(&current))
            || current["codex_voice"] != target["codex_voice"]
            || current["pid"] != target["pid"]
        {
            return Ok(None);
        }
        let earlier: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation=?1 AND (created,id)<(?2,?3)
             AND state NOT IN ('submitted','failed','cancelled','uncertain'))",
            params![first::storage_key(&job),job["created_at"].as_f64(),id], |r|r.get(0)
        ).map_err(err)?;
        if earlier || !enabled() {
            return Ok(None);
        }
        recovery::cancel_for_input(&current)?;
        // Only this supervisor knows the thread returned by thread/start.
        // Commit it with the sole offer, before the first byte can be sent.
        if first {
            job["conversation_id"] = target["conversation_id"].clone();
        }
        job["state"] = json!("direct_offered");
        job["offered_at"] = json!(now());
        job["boundary"] = boundary(&current);
        if !store.save(&mut job)? {
            return Ok(None);
        }
        Ok(Some(Self {
            job,
            url,
            rpc: uuid::Uuid::new_v4().to_string(),
            turn: None,
            echo: None,
            started: Instant::now(),
        }))
    }

    fn request(&self) -> Value {
        json!({"jsonrpc":"2.0","method":"turn/start","id":self.rpc,
            "params":{"threadId":self.job["conversation_id"],"clientUserMessageId":self.job["id"],
            "model":self.job["speech"]["model"],"input":[{"type":"text","text":"[Voice message]"},{"type":"audio","url":self.url}]}})
    }

    fn observe(&mut self, v: &Value) -> bool {
        if v["id"] == self.rpc && v.get("method").is_none() {
            if let Some(id) = v["result"]["turn"]["id"].as_str().filter(|s| !s.is_empty()) {
                self.turn = Some(id.into());
            }
        }
        let p = &v["params"];
        let item = &p["item"];
        if v["method"] == "item/completed"
            && p["threadId"] == self.job["conversation_id"]
            && item["type"] == "userMessage"
            && item["clientId"] == self.job["id"]
            && item["content"].as_array().is_some_and(|a| a.len() == 2)
            && item["content"][0]["type"] == "text"
            && item["content"][0]["text"] == "[Voice message]"
            && item["content"][1]["type"] == "audio"
            && item["content"][1]["url"] == self.url
            && bounded(&item["id"], 128, false)
            && bounded(&p["turnId"], 128, false)
        {
            self.echo = Some((
                string(p, "turnId").to_owned(),
                string(item, "id").to_owned(),
            ));
        }
        self.turn
            .as_ref()
            .zip(self.echo.as_ref())
            .is_some_and(|(turn, (echo, _))| turn == echo)
    }
    fn finish(mut self) -> Result<()> {
        if let Some((turn, item)) = self
            .echo
            .filter(|(turn, _)| self.turn.as_ref() == Some(turn))
        {
            self.job["native_binding"] = json!({"provider_source":"codex_transcript","provider_message_id":item,"turn_id":turn});
            let receipt = json!({"status":"submitted","submitted_at":self.job["offered_at"]});
            settle(&mut self.job, Some(&receipt), false);
            Store::open()?.save(&mut self.job)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn only_the_current_direct_server_has_a_terminal() {
        let run = uuid::Uuid::new_v4().to_string();
        let generation = uuid::Uuid::new_v4().to_string();
        let mut record = json!({"agent":"codex","run_id":run,
                                "codex_voice":{"run":run,"generation":generation}});
        let server = ["codex", "app-server", "--listen", "stdio://"].map(String::from);
        assert!(owns_server(&record, &server));
        for verb in ["exec", "review", "e"] {
            let mut other = server.clone();
            other[1] = verb.into();
            assert!(!owns_server(&record, &other));
        }
        let mut socket = server.clone();
        socket[3] = "ws://localhost".into();
        assert!(!owns_server(&record, &socket));
        record["run_id"] = json!(uuid::Uuid::new_v4().to_string());
        assert!(!owns_server(&record, &server));
        record["run_id"] = json!(run);
        record["codex_voice"]["generation"] = Value::Null;
        assert!(!owns_server(&record, &server));
        record["codex_voice"] = Value::Null;
        assert!(!owns_server(&record, &server));
    }

    #[test]
    fn only_a_matching_audio_echo_and_rpc_prove_delivery() {
        let mut offer = Offer {
            job: json!({"id":"message","conversation_id":"thread","speech":{"model":"model"}}),
            rpc: "rpc".into(),
            url: "data:audio/wav;base64,AAAA".into(),
            turn: None,
            echo: None,
            started: Instant::now(),
        };
        let request = offer.request();
        let event = json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn",
            "item":{"type":"userMessage","clientId":"message","id":"item","content":request["params"]["input"]}}});
        assert!(!offer.observe(&json!({"id":"wrong","result":{"turn":{"id":"turn"}}})));
        let mut altered = event.clone();
        altered["params"]["item"]["content"][1]["url"] = json!("another");
        assert!(!offer.observe(&altered));
        assert!(!offer.observe(&json!({"id":"rpc","result":{"turn":{"id":"turn"}}})));
        for key in ["turnId", "threadId"] {
            let mut other = event.clone();
            other["params"][key] = json!("other");
            assert!(!offer.observe(&other));
        }
        let mut other = event.clone();
        other["params"]["item"]["clientId"] = json!("other");
        assert!(!offer.observe(&other));
        assert!(offer.observe(&event));
    }
}
