use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::cell::Cell;

const SOURCE: &str = "11111111-1111-4111-8111-111111111111";
const PC: &str = "22222222-2222-4222-8222-222222222222";
const REQUEST: &str = "33333333-3333-4333-8333-333333333333";
const NOW: i64 = 123456789;
const INSTALL: Action = Action::InstallService;

fn setup() -> (tempfile::TempDir, Directory, Value, Envelope) {
    let root = crate::platform::user_tempdir();
    let dir = Directory::open(&root.path().canonicalize().unwrap())
        .unwrap()
        .create(STORE, "staging")
        .unwrap();
    let key = SigningKey::from_bytes(&[7; 32]);
    let policy = Controller {
        source: SOURCE.into(),
        target: PC.into(),
        public_key: hex::encode(key.verifying_key().as_bytes()),
    };
    dir.write_new("controller.json", &serde_json::to_vec(&policy).unwrap())
        .unwrap();
    let scope = json!({"sid":"own","registered":false,"configuration":"original","image":"one"});
    let claim = Claim {
        source: SOURCE.into(),
        target: PC.into(),
        action: INSTALL,
        review: scope_digest(PC, INSTALL, &scope).unwrap(),
        request: REQUEST.into(),
        identity_sha256: "a".repeat(64),
        issued_ms: NOW,
        expires_ms: NOW + TTL_MS,
    };
    let signature = hex::encode(key.sign(&claim.bytes().unwrap()).to_bytes());
    (root, dir, scope, Envelope { claim, signature })
}

#[test]
fn only_the_deployed_key_can_authorize_the_exact_review() {
    let (_root, d, scope, env) = setup();
    let pin = receiver::policy(&d).unwrap();
    let review = &env.claim.review;
    receiver::verify(&pin, &env, PC, INSTALL, review, NOW).unwrap();
    for (machine, action, when) in [
        (SOURCE, INSTALL, NOW),
        (PC, Action::RepairFolders, NOW),
        (PC, Action::InstallNotifications, NOW),
        (PC, INSTALL, NOW + TTL_MS),
        (PC, INSTALL, NOW - 5001),
    ] {
        assert!(receiver::verify(&pin, &env, machine, action, review, when).is_err());
    }
    for field in ["sid", "configuration", "image", "registered"] {
        let mut changed = scope.clone();
        changed[field] = json!("changed");
        assert!(receiver::execute(
            &d,
            PC,
            INSTALL,
            &changed,
            &env,
            || NOW,
            |_| panic!("changed scope")
        )
        .is_err());
    }
    let bytes = serde_json::to_value(&env).unwrap();
    for (field, change) in [
        ("source", json!(REQUEST)),
        ("request", json!(SOURCE)),
        ("issued_ms", json!(NOW + 1)),
        ("identity_sha256", json!("b".repeat(64))),
        ("expires_ms", json!(NOW + 100)),
        ("review", json!("b".repeat(64))),
    ] {
        let mut edited = bytes.clone();
        edited["claim"][field] = change;
        let edited = serde_json::from_value(edited).unwrap();
        assert!(receiver::execute(
            &d,
            PC,
            INSTALL,
            &scope,
            &edited,
            || NOW,
            |_| panic!("forged request")
        )
        .is_err());
    }
    let mut supplied = bytes;
    supplied["controller"] = json!(pin);
    assert!(serde_json::from_value::<Envelope>(supplied).is_err());
    let other = SigningKey::from_bytes(&[9; 32]);
    let mut wrong = env;
    wrong.signature = hex::encode(other.sign(&wrong.claim.bytes().unwrap()).to_bytes());
    assert!(receiver::execute(
        &d,
        PC,
        INSTALL,
        &scope,
        &wrong,
        || NOW,
        |_| panic!("wrong key")
    )
    .is_err());
}

#[test]
fn one_winner_and_no_replay_after_a_lost_reply() {
    let (_root, dir, scope, request) = setup();
    let dispatches = std::sync::atomic::AtomicUsize::new(0);
    let send = || {
        receiver::execute(
            &dir,
            PC,
            INSTALL,
            &scope,
            &request,
            || NOW,
            |check| {
                check()?;
                dispatches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                bail!("lost the response")
            },
        )
    };
    std::thread::scope(|s| {
        let a = s.spawn(send);
        let b = s.spawn(send);
        assert!(a.join().unwrap().is_err());
        assert!(b.join().unwrap().is_err());
    });
    assert!(send().is_err());
    assert_eq!(dispatches.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn commit_rechecks_expiry_and_controller_removal() {
    for revoke in [true, false] {
        let (_root, dir, scope, request) = setup();
        let now = Cell::new(NOW);
        let entered = Cell::new(false);
        let result = receiver::execute(
            &dir,
            PC,
            INSTALL,
            &scope,
            &request,
            || now.get(),
            |check| {
                entered.set(true);
                if revoke {
                    std::fs::remove_file(dir.path.join("controller.json"))?;
                } else {
                    now.set(NOW + TTL_MS);
                }
                check()?;
                panic!("expired or revoked authority");
            },
        );
        assert!(entered.get());
        assert!(result.is_err());
    }
}

#[test]
fn exact_receipt_matches_the_original_request() {
    let (_root, dir, scope, request) = setup();
    let reply = receiver::execute(
        &dir,
        PC,
        INSTALL,
        &scope,
        &request,
        || NOW,
        |check| {
            check()?;
            Ok(json!({"changed":true}))
        },
    )
    .unwrap();
    assert_eq!(reply["completed"], true);
    assert_eq!(reply["review"], request.claim.review);
    assert_eq!(reply["request"], REQUEST);
    assert_eq!(reply["machine"], PC);
}

#[test]
fn only_setup_actions_are_admitted() {
    for action in [
        "install",
        "uninstall",
        "remove",
        "grant",
        "mode",
        "start",
        "resume",
        "--json",
        "repair-folders extra",
    ] {
        assert!(Action::parse(action).is_err());
    }
    assert!(scope_digest(PC, INSTALL, &json!({"payload":"a".repeat(8192)})).is_err());
}
