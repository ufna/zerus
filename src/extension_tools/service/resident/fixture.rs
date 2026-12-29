//! Linux integration fixtures for the resident input and service trials. Only
//! the test binary can exercise the writer without real desktop confirmation.
use super::{native, Admission, Target};
use std::env;
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const NAME: &str = "codex/p/resident-fixture";
const TEXT: &str = "One reviewed local resident message";

fn fixture() -> (Target, Uuid) {
    // Refuse to touch the transport unless this is the private test_pause
    // harness: its own home, socket, explicit wrapper and scripted owner.
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    assert_eq!(home.parent(), Some(Path::new("/tmp")));
    assert!(home
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("hgs-pause-"));
    assert_eq!(home.canonicalize().unwrap(), home);
    let meta = fs::metadata(&home).unwrap();
    // SAFETY: geteuid has no preconditions.
    assert_eq!(meta.uid(), unsafe { libc::geteuid() });
    assert_eq!(meta.mode() & 0o777, 0o700);
    let state = home.join("state");
    assert!(native::matches_root(&state));
    assert_eq!(state.canonicalize().unwrap(), state);
    let socket = home.join("tmux.sock");
    assert!(socket.symlink_metadata().unwrap().file_type().is_socket());
    let bin = home.join(".local/bin");
    assert_eq!(
        env::split_paths(&env::var_os("PATH").unwrap()).next(),
        Some(bin.clone())
    );
    let wrapper = fs::read_to_string(bin.join("tmux")).unwrap();
    let tmux = env::var("RESIDENT_FIXTURE_TMUX").unwrap();
    assert!(matches!(
        tmux.as_str(),
        "/usr/bin/tmux" | "/bin/tmux" | "/usr/local/bin/tmux"
    ));
    assert_eq!(
        wrapper,
        format!(
            "#!/bin/sh\nexec {tmux} -S \"{}\" -f /dev/null \"$@\"\n",
            socket.display()
        )
    );
    let (target, token, pid): (Target, Uuid, u32) =
        serde_json::from_slice(&fs::read(home.join("resident-fixture.json")).unwrap()).unwrap();
    assert_eq!(target.name, NAME);
    assert_eq!(scripted_pid(&home, &target), pid);
    (target, token)
}

fn scripted_pid(home: &Path, target: &Target) -> u32 {
    use sha2::{Digest, Sha256};
    let state = home.join("state");
    let slot = state.join(format!("{:x}.json", Sha256::digest(target.name.as_bytes())));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(slot).unwrap()).unwrap();
    assert_eq!(record["name"], target.name);
    assert_eq!(record["session_id"], target.session_id);
    let pid = u32::try_from(record["pid"].as_u64().unwrap()).unwrap();
    let agent = home.join(".local/bin/codex");
    let argv = fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    assert!(argv
        .split(|&v| v == 0)
        .any(|arg| arg == agent.as_os_str().as_encoded_bytes()));
    assert!(fs::read_to_string(agent)
        .unwrap()
        .contains("resident-input-log"));
    pid
}

#[test]
#[ignore = "only tests/test_resident_input.py creates this private tmux fixture"]
fn confirmed_message() {
    let (target, token) = fixture();
    match env::var("RESIDENT_FIXTURE_PHASE").unwrap().as_str() {
        "refuse" => {
            assert_eq!(
                native::submit(&Admission(Vec::new(), None), &target, token, TEXT),
                Err(native::SendFailure::NotOffered)
            );
            assert!(!native::submitted(&target, token, TEXT));
        }
        "send" => {
            assert_eq!(native::observe(&target), Ok(1));
            assert!(!native::submitted(&target, token, TEXT));
            native::submit(&Admission(Vec::new(), None), &target, token, TEXT).unwrap();
            assert!(native::submitted(&target, token, TEXT));
        }
        "recover" => {
            assert!(native::submitted(&target, token, TEXT));
            assert!(!native::submitted(&target, token, "A different message"));
            assert!(!native::submitted(&target, Uuid::new_v4(), TEXT));
            // An accidental second entry with the very same UUID must
            // still produce no additional keys.
            let _ = native::submit(&Admission(Vec::new(), None), &target, token, TEXT);
        }
        _ => panic!("unknown resident fixture phase"),
    }
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_start() {
    let (target, token) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let super::Request::Start { pin, review } =
        serde_json::from_slice(&fs::read(home.join("resident-start.json")).unwrap()).unwrap()
    else {
        panic!("expected start");
    };
    assert_eq!(review.target, target);
    assert_eq!(review.token, token);
    let program = PathBuf::from(env::var_os("HGS_TEST_BIN").unwrap());
    assert!(program.is_absolute());
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let lease = store.lease(&s).unwrap();
    let result = crate::state::repositories::with_direct_owned_git(|| {
        super::start::fixture(&mut store, &s, review, &lease, &program)
    });
    if env::var("RESIDENT_FIXTURE_EXPECT_TARGET").as_deref() == Ok("1") {
        assert_eq!(result, Err("target"));
    } else {
        result.unwrap();
    }
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_follow() {
    let (target, token) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let super::Request::Follow { pin, review } =
        serde_json::from_slice(&fs::read(home.join("resident-follow.json")).unwrap()).unwrap()
    else {
        panic!("expected follow");
    };
    assert_eq!(review.target, target);
    assert_eq!(review.token, token);
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let _lease = store.lease(&s).unwrap();
    super::follow::fixture(&mut store, &s, review).unwrap();
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_interrupt() {
    let (target, token) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let super::Request::Interrupt { pin, review } =
        serde_json::from_slice(&fs::read(home.join("resident-interrupt.json")).unwrap()).unwrap()
    else {
        panic!("expected interrupt");
    };
    assert_eq!(review.target, target);
    assert_eq!(review.token, token);
    assert_eq!(review.id, "example.turn-control");
    assert_eq!(
        review.text,
        "Interrupt the current turn to revise the request."
    );
    assert_eq!(review.interrupt.as_deref(), Some("1793000000.5"));
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let _lease = store.lease(&s).unwrap();
    assert_eq!(s.target, target);
    if env::var("RESIDENT_FIXTURE_PHASE").as_deref() == Ok("refuse") {
        // Check the transport directly, as in confirmed_message. The test
        // executable cannot run the guest to settle an immediate refusal.
        assert!(s.review().unwrap() == review);
        assert_eq!(
            native::interrupt(&Admission(Vec::new(), None), &target, token, "1793000000.5"),
            Err(native::SendFailure::NotOffered)
        );
        return;
    }
    // Drop confirmation only after the durable reservation. The supervisor
    // must resolve the outcome without ever repeating an Escape.
    let interrupt = env::var("RESIDENT_FIXTURE_LOST_CONFIRMATION").as_deref() == Ok("1");
    let checked = std::cell::Cell::new(false);
    let confirm = || {
        if checked.replace(true) && interrupt {
            return Err("consent");
        }
        Ok(())
    };
    let result = super::interrupt::admit(&mut store, &s, review, confirm);
    assert_eq!(result, if interrupt { Err("unknown") } else { Ok(()) });
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_review_message() {
    let (_, start_token) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let super::Request::Approve { pin, review } =
        serde_json::from_slice(&fs::read(home.join("resident-approve.json")).unwrap()).unwrap()
    else {
        panic!("expected message approval");
    };
    let folder = format!("project with spaces-work-{:.8}", start_token.to_string());
    assert_eq!(
        review.target.name,
        format!("codex/{folder}/service-{start_token}")
    );
    assert_eq!(review.id, "example.review");
    assert!(review.secondary.is_none() && review.recipient.is_none());
    assert_eq!(
        review.text,
        "Review the latest commit for regressions and report your findings here."
    );
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let _lease = store.lease(&s).unwrap();
    assert!(s.following());
    assert_eq!(s.last.as_ref().unwrap().token, start_token);
    assert_eq!(s.target, review.target);
    let pid = scripted_pid(&home, &s.target);
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/cwd")).unwrap(),
        home.join(folder)
    );
    confirm_delivery(&mut store, &s, review);
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_relay_message() {
    confirm_relay("approve");
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_snapshot() {
    confirm_relay("snapshot");
}

fn totals(total: u8) -> String {
    format!("North 18\nSouth 42\nTotal {total}\n")
}

// The private Git trial permits a two-file packet or a tree reference.
// Only the repository identity and object IDs vary. Check the original
// bytes too, so extra fields, duplicate keys and alternate encodings cannot pass.
fn git_packet(sample: &[u8]) -> bool {
    let Ok(packet) = serde_json::from_slice::<serde_json::Value>(sample) else {
        return false;
    };
    for (field, len) in [("repo", 64), ("base", 40), ("commit", 40), ("tree", 40)] {
        if !packet[field]
            .as_str()
            .is_some_and(|id| crate::extension_tools::delivery::hex(id, len))
        {
            return false;
        }
    }
    if packet["kind"] == "revision-desk.git-tree/1" {
        let expected = serde_json::json!({
            "base":packet["base"], "commit":packet["commit"],
            "kind":"revision-desk.git-tree/1", "ref":"refs/heads/main",
            "repo":packet["repo"], "tree":packet["tree"],
        });
        return sample
            == format!("{}\n", serde_json::to_string_pretty(&expected).unwrap()).as_bytes();
    }
    let expected = format!(
        r#"{{
  "changes": [
    {{
      "path": "heading.txt",
      "before": "Seats\n",
      "after": "Seats by region\n"
    }},
    {{
      "path": "seats.txt",
      "before": "North 18\nSouth 42\nTotal 60\n",
      "after": "North 18\nSouth 43\nTotal 61\n"
    }}
  ],
  "message": "Update the seat report\n",
  "ref": "refs/heads/main",
  "base": {},
  "commit": {},
  "tree": {},
  "repo": {},
  "v": 1
}}
"#,
        packet["base"], packet["commit"], packet["tree"], packet["repo"]
    );
    sample == expected.as_bytes()
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_compare() {
    let (target, key) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let bytes = fs::read(home.join("resident-compare.json")).unwrap();
    let super::Request::Compare { pin, token, sample } = serde_json::from_slice(&bytes).unwrap()
    else {
        panic!("expected comparison")
    };
    assert_eq!(token, key);
    assert!(
        [60, 61]
            .iter()
            .any(|total| sample == totals(*total).as_bytes())
            || git_packet(&sample)
    );
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let _lease = store.lease(&s).unwrap();
    assert_eq!(s.target, target);
    assert_eq!(s.id, "example.revision-desk");
    assert_eq!(s.slot(), Some(super::Recipient::Primary));
    let secondary = s.grants.secondary.as_ref().unwrap();
    assert_eq!(secondary.name, "codex/p/producer-fixture");
    assert_ne!(scripted_pid(&home, secondary), scripted_pid(&home, &target));
    let program = PathBuf::from(env::var_os("HGS_TEST_BIN").unwrap());
    assert!(program.is_absolute());
    let exe = fs::metadata("/proc/self/exe").unwrap();
    let cli = fs::metadata(&program).unwrap();
    assert!(cli.is_file() && (cli.dev(), cli.ino()) != (exe.dev(), exe.ino()));
    super::super::sandbox::FIXTURE_CLI.set(program).unwrap();
    super::compare::confirmed(&mut store, &s, token, &sample, || Ok(())).unwrap();
}

fn confirm_relay(op: &str) {
    let (target, token) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let bytes = fs::read(home.join(format!("resident-{op}.json"))).unwrap();
    let (pin, review, snapshot) = match serde_json::from_slice(&bytes).unwrap() {
        super::Request::Approve { pin, review } if op == "approve" => (pin, review, None),
        super::Request::Snapshot {
            pin,
            review,
            document,
        } if op == "snapshot" => (pin, review, Some(document)),
        _ => panic!("expected the exact fixture operation"),
    };
    assert_eq!(review.target, target);
    assert_eq!(review.token, token);
    let desk = review.id == "example.revision-desk";
    let producer = if desk {
        let secondary = review.secondary.as_ref().unwrap();
        assert_eq!(secondary.name, "codex/p/producer-fixture");
        assert_ne!(scripted_pid(&home, secondary), scripted_pid(&home, &target));
        assert!(review.watch.is_none());
        matches!(
            review.recipient.as_ref().unwrap(),
            super::protocol::Recipient::Secondary
        )
    } else {
        assert!(review.secondary.is_none() && review.recipient.is_none());
        false
    };
    if producer {
        assert!(review.reply);
        assert_eq!(
            review.text,
            format!("Revise the text using the feedback I shared. Use code 1 when ready or 2 if blocked. Reply using hgs extension resident reply {token} CODE")
        );
    } else if desk {
        assert!(review.reply && snapshot.is_some());
        assert_eq!(review.compare.unwrap().get(), 1);
        let text = &snapshot.as_ref().unwrap().text;
        let prompt = if git_packet(text.as_bytes()) && text.contains("revision-desk.git-tree/1") {
            "Review the referenced Git tree change from base to commit in your authorized local repository. Verify the reference digest and inspect the objects. Use code 1 only after review or 2 for changes or unavailable objects."
        } else {
            "Review only the included text. Use code 1 to approve this copy or 2 to request changes."
        };
        assert_eq!(
            review.text,
            format!("{prompt} Reply using hgs extension resident reply {token} CODE")
        );
    } else if review.id == "example.review-loop" {
        assert!(review.reply);
        assert!(["latest", "revised"].iter().any(|which| {
            review.text == format!(
                "Review the {which} commit. Use code 1 to approve or 2 to request changes. Reply using hgs extension resident reply {token} CODE"
            )
        }));
    } else {
        assert_eq!(review.id, "example.relay-desk");
        assert!(!review.reply);
        assert_eq!(
            review.text,
            "Review the handoff in the latest commit and report any required changes here."
        );
    }
    let mut store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    let _lease = store.lease(&s).unwrap();
    assert!(!s.following());
    assert_eq!(s.target, target);
    assert!(s.review().unwrap() == review);
    if let Some(document) = snapshot {
        let expected = if producer {
            zerus_client_core::send::snapshot::Document::new(
            concat!(
                "Private snapshot DS-42\r\n",
                "North 18 + South 42 = 60. Replace \"Total 59\" with \"Total 60\" in seats.txt.\n",
                "Expected labels:\n\tСевер\t18\n\tЮг\t42\n",
                "Keep the existing order and spelling. Update only the total, then check the diff. ",
                "Reference: seats\\totals.\n"
            ).into()
        ).unwrap()
        } else {
            assert!(desk);
            assert!(
                [59, 60, 61]
                    .iter()
                    .any(|total| document.text == totals(*total))
                    || git_packet(document.text.as_bytes())
            );
            zerus_client_core::send::snapshot::Document::new(document.text.clone()).unwrap()
        };
        assert_eq!(document.text, expected.text);
        assert_eq!(document.sha256, expected.sha256);
        super::snapshot::send_with_confirmation(
            &mut store,
            &s,
            review,
            document,
            || Ok(()),
            |_, admitted| {
                // Save the real admitted image for the interrupted settlement trial.
                fs::write(
                    home.join("resident-admitted.json"),
                    serde_json::to_vec(admitted).unwrap(),
                )
                .unwrap();
                Ok(())
            },
        )
        .unwrap();
    } else {
        confirm_delivery(&mut store, &s, review);
    }
}

fn confirm_delivery(store: &mut super::Store, s: &super::Entry, review: super::Review) {
    // Drop confirmation either immediately after durable admission or after
    // physical delivery. The production supervisor settles without a replay.
    let interrupt = env::var("RESIDENT_FIXTURE_LOST_CONFIRMATION").as_deref() == Ok("1");
    let checked = std::cell::Cell::new(false);
    let confirm = || {
        if checked.replace(true) && interrupt {
            return Err("consent");
        }
        Ok(())
    };
    let result = super::send_with_confirmation(store, s, review, confirm, |_, _| Ok(()));
    assert_eq!(result, if interrupt { Err("unknown") } else { Ok(()) });
}

/// A native agent can ask the test executable to prove its own process
/// ancestry without handling a message, prior receipt or desktop consent.
#[test]
#[ignore = "read-only child of an isolated official Codex fixture"]
fn prove_reply_origin() {
    let target: Target =
        serde_json::from_str(&env::var("RESIDENT_ORIGIN_TARGET").unwrap()).unwrap();
    let launch = native::reply_launch(&target).expect("live original agent");
    assert!(native::reply_origin(&target, &launch));
    println!("verified-resident-origin");
}

pub(super) fn kill_export(at: &str) {
    if env::var("RESIDENT_FIXTURE_EXPORT_KILL").as_deref() == Ok(at) {
        // SAFETY: this is the isolated ignored fixture process itself.
        unsafe {
            libc::raise(libc::SIGKILL);
        }
        panic!("fixture survived SIGKILL");
    }
}

#[test]
#[ignore = "only tests/test_resident_service.py creates this private tmux fixture"]
fn confirmed_export() {
    let (target, key) = fixture();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let bytes = fs::read(home.join("resident-export.json")).unwrap();
    let super::Request::Export {
        pin,
        token,
        sha256,
        folder,
    } = serde_json::from_slice(&bytes).unwrap()
    else {
        panic!("expected export")
    };
    assert_eq!(token, key);
    assert_eq!(Path::new(&folder.path), home.join("export"));
    let store = super::Store::open(&super::store::path(&home.join("state")))
        .unwrap()
        .unwrap();
    let s = store.get(&pin).unwrap();
    assert_eq!(s.target, target);
    assert_eq!(s.id, "example.revision-desk");
    let start = std::time::Instant::now();
    let _lease = loop {
        match store.lease(&s) {
            Ok(lock) => break lock,
            Err("busy") if start.elapsed().as_secs() < 2 => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => panic!("fixture lease unavailable"),
        }
    };
    store.get(&pin).unwrap();
    let expected = env::var("RESIDENT_FIXTURE_EXPORT_ERROR").ok();
    assert_eq!(
        super::export::confirmed(&store, &s, token, &sha256, &folder, || Ok(())),
        expected.as_deref().map_or(Ok(()), Err)
    );
}
