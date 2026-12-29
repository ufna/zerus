//! Shared bounded guest protocol. Lab fixtures and resident installations
//! have disjoint stores, grants, admission and transports.
use serde_json::json;
use std::{ffi::OsString, process::ExitCode};

#[cfg(target_os = "linux")]
mod lab;
#[cfg(target_os = "linux")]
mod protocol;
#[cfg(target_os = "linux")]
pub(crate) mod resident;
#[cfg(target_os = "linux")]
mod sandbox;

const HELP: &str = "hgs extension service --describe
hgs extension service LAB_DIRECTORY < request.json
Linux author lab. Use a new directory for each installation. Only synthetic
sessions and messages. See docs/extension-service-lab.md for the v1 protocol.";

pub(super) fn run(args: &[OsString]) -> ExitCode {
    if matches!(args, [cmd] if cmd=="--help" || cmd=="-h") {
        return super::author::print_output(HELP, true);
    }
    let spec = json!({
        "apiVersion":1,"kind":"service-lab","synthetic":true,
        "supported":cfg!(all(target_os="linux",any(target_arch="x86_64",target_arch="aarch64"))),
        "export":"zerus_step_v1","moduleBytes":65536,"eventBytes":8192,"guestOutputBytes":8192,
        "requestBytes":8192,"replyBytes":16384,"directory":"new on install, one installation per directory",
        "guest":{
            "signature":"(input:i32,length:i32,output:i32,capacity:i32)->i32",
            "memory":{"pages":2,"input":98304,"output":114688},
            "input":["stateLength:u32le","event:u32le","value:u32le","cursor:u32le","state:ascii-hex"],
            "events":{"init":0,"status":1,"wake":2,"receipt":3,"action":4},
            "status":{"idle":1,"busy":2,"offline":3},
            "receipt":{"accepted":1,"refused":2,"unknown":3},
            "view":{"titleBytes":80,"rows":12,"actions":4,"labelBytes":80,"valueBytes":160},
            "stateHexBytes":4096,"intentTextBytes":512,"wakeRangeMs":[10,60000],
            "example":{"state":"00","wakeMs":null,"intent":null,
                "page":{"title":"Page","rows":[{"label":"Items","value":"1"}],"actions":[{"id":1,"label":"Reset"}]},
                "tab":{"title":"Status","rows":[],"actions":[]}}
        },
        "grants":["fixture.observe/1","fixture.send/1"],
        "operations":["install","show","fixture","snapshot","observe","act","supervise","approve","reject","resume","revoke"]
    });
    if matches!(args,[cmd] if cmd=="--describe") {
        return super::author::print_output(&spec.to_string(), true);
    }
    let [directory] = args else {
        eprintln!("{HELP}");
        return ExitCode::from(2);
    };
    #[cfg(target_os = "linux")]
    if directory == "--worker-v1" {
        return sandbox::worker();
    }
    #[cfg(target_os = "linux")]
    if spec["supported"] == true {
        return match lab::request(directory.as_ref()) {
            Ok(reply) => super::author::print_output(&reply.to_string(), true),
            Err(code) => {
                eprintln!("{}", json!({"apiVersion":1,"error":code}));
                ExitCode::FAILURE
            }
        };
    }
    let _ = directory;
    eprintln!("Service lab confinement unavailable");
    ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
use protocol::Result;

#[cfg(target_os = "linux")]
fn module_bytes(module: &std::path::Path, sha256: &str) -> Result<Vec<u8>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(module)
        .map_err(|_| "input")?;
    let meta = file.metadata().map_err(|_| "input")?;
    if !meta.is_file() || meta.len() > sandbox::MAX_MODULE as u64 {
        return Err("size");
    }
    let mut bytes = Vec::new();
    file.take(sandbox::MAX_MODULE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "input")?;
    verified(&bytes, sha256)?;
    Ok(bytes)
}
#[cfg(target_os = "linux")]
fn now() -> Result<u64> {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock")
}

#[cfg(target_os = "linux")]
fn verified(module: &[u8], sha256: &str) -> Result<()> {
    use sha2::{Digest, Sha256};
    if format!("{:x}", Sha256::digest(module)) != sha256 {
        return Err("digest");
    }
    Ok(())
}

pub(super) fn run_resident(args: &[OsString]) -> ExitCode {
    if matches!(args,[flag] if flag=="--help"||flag=="-h") {
        return super::author::print_output("hgs extension resident --describe\nhgs extension resident < request.json\nhgs extension resident reply REQUEST_UUID CODE\nOnly the original local recipient can reply. Use the reviewed request UUID and an integer from 1 to 65535.\nLocal session service preview. See docs/resident-services.md. Review messages and session starts only in the desktop app.",true);
    }
    const SUPPORTED: bool = cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    if matches!(args,[flag] if flag=="--describe") {
        let spec = json!({
            "apiVersion":1,"kind":"resident","supported":SUPPORTED,"guest":"zerus_step_v1",
            "scope":"One local Codex run, an optional second recipient and optional read-only runs, up to four total.","maxServices":4,"grantReview":"native desktop only",
            "operations":["install","list","act","reject","revoke","retire","verify-match"],
            "verifyMatch":{"readOnly":true,"request":{"op":"verify-match","generation":"UUID","token":"UUID","sha256":"sent snapshot SHA-256"},
                "scope":"Point-in-time check of the current matched reply and original delivery. No file contents, authorization or reservation.",
                "returns":["apiVersion","id","moduleSha256","generation","token","snapshotSha256","recipient","target","replyCode","matched"]},
            "reply":{"grant":"session.reply/1","default":false,"requires":["session.send.review/1","session.observe/1"],
                "command":"hgs extension resident reply REQUEST_UUID CODE","event":{"kind":8,"value":"Integer from 1 to 65535. No tail."},
                "review":"Only on explicit action. Reserve 400 bytes for guest text. The host appends the exact reply command with a CODE placeholder before confirmation.",
                "scope":"Current submitted request only. Run inside the selected local Codex session. Codes belong to the guest. Identical retries are idempotent while current.",
                "success":{"accepted":true},"incompatible":["session.start.review/1","session.interrupt.review/1"]},
            "snapshot":{"grant":"session.send.text.review/1","default":false,
                "requires":["session.observe/1","session.send.review/1","session.reply/1"],
                "maxBytes":zerus_client_core::send::snapshot::MAX_BYTES,
                "value":"Boolean. A person can add one UTF-8 text file to a reviewed message in the native desktop. The guest cannot supply a path or read the document.",
                "delivery":"Single-line JSON-quoted text and SHA-256 before the original prompt. Stored in the recipient session. No document bytes reach the guest. The optional compare grant can replace a reply with a difference event."},
            "export":{"nativeOnly":true,"requires":"Current matched receipt and native destination confirmation. Create a new digest-named text file only. No guest operation or event."},
            "compare":{"grant":"session.reply.compare/1","default":false,
                "requires":["session.observe/1","session.send.review/1","session.reply/1","session.send.text.review/1"],
                "intent":{"kind":"send","compare":1,"text":"Review the included text. Use code 1 to accept this copy or 2 to request changes."},
                "scope":"Optional integer 1 to 65535 on a send. Requires a native text selection. Hold only that reply value until a separate native comparison. All other codes use event 8 immediately.",
                "match":{"kind":8,"value":"Original reply code. Only the two selected copies matched."},
                "difference":{"kind":9,"value":0,"description":"No reply code. Require a new action to request another review."},
                "comparison":["waiting","held","skipped","matched","changed"]},
            "secondary":{"grant":"session.send.secondary.review/1","default":false,
                "requires":["session.observe/1","session.send.review/1","session.reply/1"],
                "value":"One distinct local Codex target with the same fields as install.target. Pins both original process launches at installation.",
                "event":{"kind":7,"tail":"Primary, secondary, then up to two read-only observations. One status byte per run."},
                "intent":{"kind":"send","recipient":"secondary","text":"Ask this recipient a question and explain the reply codes."},
                "recipients":["primary","secondary"],
                "review":"Only with this grant a send must specify a recipient. Both recipients must be idle. Explicit action and separate confirmation for each message. Only the selected recipient can answer."},
            "requestBytes":8192,"responseBytes":163840,
            "install":{"op":"install","id":"shift.desk","module":"shift.wasm","sha256":"<sha256>",
                "target":{"name":"<local session>","sessionId":"<uuid>","runId":"<uuid>","conversationId":"<uuid>"},
                "grants":{"session.observe/1":true,"session.send.review/1":true}},
            "observationSet":{"grant":"session.observe.set/1","default":false,"requires":"session.observe/1",
                "value":"Ordered array of 1 to 3 distinct read-only local Codex targets with the same fields as install.target. At most 2 with a secondary recipient.",
                "event":{"kind":7,"value":"Total run count, 2 to 4. Replaces event 1.",
                    "tail":"One status byte per run after state, primary first. 1 idle, 2 busy, 3 offline."},
                "review":"Only an explicit action may propose a send to an idle recipient. All observations must still match and be online. Observation never grants delivery.",
                "incompatible":["session.start.review/1","session.follow.review/1","session.worktree.review/1",
                    "session.follow.message.review/1","session.interrupt.review/1"]},
            "start":{"grant":"session.start.review/1","default":false,"event":"act while idle",
                "intent":{"kind":"start","text":"Purpose for the reviewer only"},
                "review":"Desktop confirmation for one blank local Codex in the source folder and account",
                "result":"Receipt only. No initial message or access to the new session."},
            "worktree":{"grant":"session.worktree.review/1","default":false,"requires":"session.start.review/1",
                "placement":"All start intents use a new managed sibling worktree at the reviewed source HEAD. Requires a local Git root.",
                "review":"Desktop confirmation before creating the branch or folder. Revoke never removes them."},
            "follow":{"grant":"session.follow.review/1","default":false,"requires":"session.start.review/1",
                "review":"Desktop only. Replace the source with its last verified creation. Observation only by default.",
                "event":{"kind":5,"value":{"1":"idle","2":"busy","3":"offline"}},
                "result":"No source rights carry over. Revoke stops observation."},
            "followMessage":{"grant":"session.follow.message.review/1","default":false,
                "requires":"session.follow.review/1","event":"act on a followed idle run",
                "intent":{"kind":"send","text":"Message for the created conversation"},
                "review":"Review the transfer with message enabled, then confirm the exact text and recipient separately.",
                "result":"One proposal. Acceptance, refusal or unknown consumes it. The launch receipt moves to follow.creation."},
            "interrupt":{"grant":"session.interrupt.review/1","default":false,"requires":"session.observe/1",
                "scope":"Selected original Codex run only. Does not follow a transfer.",
                "event":{"kind":6,"value":2,"meaning":"Busy with an eligible turn. Replaces event kind 1 for this busy sample."},
                "intent":{"kind":"interrupt","text":"Reason for the reviewer only"},
                "review":"Only on explicit action for the same turn. Confirm the recipient, turn and reason in the desktop.",
                "result":"Submission only. Check later status separately. No session termination, background cleanup or automatic retry."},
            "discovery":"hgs extension service --describe"
        });
        return super::author::print_output(&spec.to_string(), true);
    }
    let response = matches!(args, [cmd, _, _] if cmd=="reply");
    if !args.is_empty() && !response {
        return ExitCode::from(2);
    }
    #[cfg(target_os = "linux")]
    if SUPPORTED {
        let reply = if response {
            resident::respond(&args[1], &args[2]).map(|()| json!({"accepted":true}))
        } else {
            resident::request()
        }
        .and_then(|v| {
            let text = v.to_string();
            if text.len() >= 160 * 1024 {
                Err("size")
            } else {
                Ok(text)
            }
        });
        return match reply {
            Ok(value) => super::author::print_output(&value, true),
            Err(error) => {
                eprintln!("{}", json!({"apiVersion":1,"error":error}));
                ExitCode::FAILURE
            }
        };
    }
    eprintln!("Resident services unavailable");
    ExitCode::FAILURE
}
