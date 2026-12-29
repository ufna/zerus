//! Linux integration fixture called by tests/test_resident_input.py. Only the
//! test binary can exercise the writer without the real desktop confirmation.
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
    let agent = bin.join("codex");
    let argv = fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    assert!(argv
        .split(|&v| v == 0)
        .any(|arg| arg == agent.as_os_str().as_encoded_bytes()));
    assert!(fs::read_to_string(agent)
        .unwrap()
        .contains("resident-input-log"));
    use sha2::{Digest, Sha256};
    let slot = state.join(format!("{:x}.json", Sha256::digest(NAME.as_bytes())));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(slot).unwrap()).unwrap();
    assert_eq!(record["pid"], pid);
    assert_eq!(record["name"], NAME);
    assert_eq!(record["session_id"], target.session_id);
    (target, token)
}

#[test]
#[ignore = "only tests/test_resident_input.py creates this private tmux fixture"]
fn confirmed_message() {
    let (target, token) = fixture();
    match env::var("RESIDENT_FIXTURE_PHASE").unwrap().as_str() {
        "refuse" => {
            assert_eq!(
                native::submit(&Admission(()), &target, token, TEXT),
                Err(native::SendFailure::NotOffered)
            );
            assert!(!native::submitted(&target, token, TEXT));
        }
        "send" => {
            assert_eq!(native::observe(&target), Ok(1));
            assert!(!native::submitted(&target, token, TEXT));
            native::submit(&Admission(()), &target, token, TEXT).unwrap();
            assert!(native::submitted(&target, token, TEXT));
        }
        "recover" => {
            assert!(native::submitted(&target, token, TEXT));
            assert!(!native::submitted(&target, token, "A different message"));
            assert!(!native::submitted(&target, Uuid::new_v4(), TEXT));
            // An accidental second entry with the very same UUID must
            // still produce no additional keys.
            let _ = native::submit(&Admission(()), &target, token, TEXT);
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
