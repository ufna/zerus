use super::*;
use serde_json::json;
use std::cell::Cell;

const SOURCE: &str = "11111111-1111-4111-8111-111111111111";
const PEER: &str = "22222222-2222-4222-8222-222222222222";
const NATIVE: &str = "33333333-3333-4333-8333-333333333333";
const TURN: &str = "44444444-4444-4444-8444-444444444444";
const NOW: i64 = 123456789;

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn profile() -> (tempfile::TempDir, Directory) {
    let root = tempfile::tempdir().unwrap();
    let dir = Directory::open(&root.path().canonicalize().unwrap())
        .unwrap()
        .create("owner-actions-v1", "staging")
        .unwrap();
    (root, dir)
}

fn policy(ops: Value) -> Value {
    json!({"source":SOURCE,"target":PEER,
        "public_key":hex::encode(key().verifying_key().as_bytes()),"operations":ops})
}

fn deploy(dir: &Directory, pin: Value) {
    dir.replace_file("controller.json", &serde_json::to_vec(&pin).unwrap())
        .unwrap();
}

fn original(request: &Value) -> Result<Value> {
    let scope = json!({"machine":PEER,"configuration":"c".repeat(64),"epoch":PEER,
        "request_sha256":digest(request)?,"current":true});
    Ok(
        json!({"schema":1,"machine":PEER,"review":digest(&scope)?,"request_id":request["request_id"],
        "configuration":"c".repeat(64),"epoch":PEER,"operation":request["op"],"scope":scope}),
    )
}

fn sign(claim: Claim, request: Value) -> Envelope {
    let signature = hex::encode(key().sign(&claim.bytes().unwrap()).to_bytes());
    Envelope {
        request,
        claim,
        signature,
    }
}

fn offer(dir: &Directory) -> Envelope {
    offer_request(
        dir,
        json!({"op":"question_routes","enabled":false,"request_id":NATIVE}),
    )
}

fn offer_request(dir: &Directory, request: Value) -> Envelope {
    let preview = inspect(dir, PEER, &request, original(&request).unwrap()).unwrap();
    assert_eq!(
        preview["controller_sha256"],
        trust::fingerprint(SOURCE, PEER, &key()).unwrap()
    );
    let scope = Scope::checked(PEER, &request, &preview).unwrap();
    let claim = Claim {
        scope,
        source_identity: json!({"machine":SOURCE,"session":"codex/project/review",
            "session_id":format!("run_id:{NATIVE}"),"run_id":NATIVE,"conversation_id":PEER,
            "request_id":TURN,"origin":"desktop"}),
        issued_ms: NOW,
        expires_ms: NOW + TTL_MS,
    };
    sign(claim, request)
}

fn unexpected(_: &Value, _: &Value, _: &Value, _: i64) -> Result<Value> {
    panic!("an unverified action reached the writer")
}

#[test]
fn independent_policy_is_required_and_only_names_exact_operations() {
    let (_root, dir) = profile();
    let allowed = || trust::policy(&dir, PEER, "question_routes").is_ok();
    assert!(!allowed());
    for ops in [
        json!([]),
        json!(["*"]),
        json!(["automatic_approvals"]),
        json!(["question_routes", "question_routes"]),
        json!(["question_routes", "shell"]),
    ] {
        deploy(&dir, policy(ops));
        assert!(!allowed());
    }
    deploy(&dir, policy(json!(["question_routes"])));
    assert!(allowed());
    assert!(trust::policy(&dir, SOURCE, "question_routes").is_err());
    let mut pin = policy(json!(["question_routes"]));
    pin["trust_on_first_use"] = json!(true);
    deploy(&dir, pin);
    assert!(!allowed());
    assert!(request_scope(&json!([{}, {}])).is_err());
    assert!(
        request_scope(&json!({"op":"question_routes","request_id":NATIVE,
        "enabled":true,"other":true}))
        .is_err()
    );
    assert!(
        request_scope(&json!({"op":"desktop_ownership","request_id":NATIVE,
        "action":"native_takeover","revision":0,"journal":null}))
        .is_err()
    );
}

#[test]
fn altered_requests_authority_and_stale_reviews_are_refused() {
    let (_root, dir) = profile();
    deploy(&dir, policy(json!(["question_routes"])));
    let reject = |env| accept(&dir, PEER, env, || NOW, original, unexpected).is_err();
    let mut env = offer(&dir);
    env.request["enabled"] = json!(true);
    assert!(reject(env));
    let mut env = offer(&dir);
    env.claim.source_identity["session"] = json!("codex/project/other");
    assert!(reject(env));
    let mut env = offer(&dir);
    env.claim.source_identity["unexpected"] = json!("extra data");
    assert!(reject(sign(env.claim, env.request)));
    let mut env = offer(&dir);
    env.claim.scope.machine = SOURCE.into();
    assert!(reject(env));
    let mut env = offer(&dir);
    env.signature = "0".repeat(128);
    assert!(reject(env));
    for field in [
        "epoch",
        "review",
        "configuration",
        "machine",
        "operation",
        "request_id",
    ] {
        let changed = |r: &Value| {
            let mut view = original(r)?;
            view[field] = match field {
                "configuration" | "review" => json!("f".repeat(64)),
                "operation" => json!("automatic_approvals"),
                _ => json!(TURN),
            };
            Ok(view)
        };
        assert!(accept(&dir, PEER, offer(&dir), || NOW, changed, unexpected).is_err());
    }
    let old = offer(&dir);
    deploy(
        &dir,
        policy(json!(["question_routes", "maintenance_configure"])),
    );
    assert!(reject(old));
}

#[test]
fn transport_limits_include_the_whole_envelope() {
    assert!(bounded(&json!("x".repeat(LIMIT - 2))).is_ok());
    assert!(bounded(&json!("x".repeat(LIMIT - 1))).is_err());
    let request = json!({"op":"question_routes","request_id":NATIVE,"enabled":false});
    let oversized = json!({"request":request,"claim":{"padding":"x".repeat(LIMIT)}});
    assert!(bounded(&oversized).is_err());
}

#[test]
fn late_expiry_and_revocation_never_authorize_submission() {
    for expire in [true, false] {
        let (_root, dir) = profile();
        let pin = policy(json!(["question_routes"]));
        deploy(&dir, pin.clone());
        let tick = Cell::new(NOW);
        let count = Cell::new(0);
        let clock = || {
            count.set(count.get() + 1);
            tick.get()
        };
        let change = |request: &Value| {
            if expire {
                tick.set(NOW + TTL_MS);
            } else {
                std::fs::remove_file(dir.path.join("controller.json"))?;
            }
            original(request)
        };
        assert!(accept(&dir, PEER, offer(&dir), clock, change, unexpected).is_err());
        assert!(count.get() > 0);
        deploy(&dir, pin);
        if expire {
            assert!(accept(&dir, PEER, offer(&dir), || NOW, original, unexpected).is_err());
        }
    }
}

#[test]
fn lost_reply_competing_offers_and_changed_ids_never_replay() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_root, dir) = profile();
    deploy(&dir, policy(json!(["question_routes"])));
    let calls = AtomicUsize::new(0);
    let send = || {
        accept(
            &dir,
            PEER,
            offer(&dir),
            || NOW,
            original,
            |_, _, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                bail!("lost reply")
            },
        )
    };
    std::thread::scope(|s| {
        let one = s.spawn(send);
        let two = s.spawn(send);
        assert!(one.join().unwrap().is_err());
        assert!(two.join().unwrap().is_err());
    });
    let reopened = Directory::open(&dir.path).unwrap();
    assert!(accept(&reopened, PEER, offer(&dir), || NOW, original, unexpected).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut offer = offer(&dir);
    offer.claim.scope.request_id = TURN.into();
    assert!(offer
        .claim
        .reserve(&dir, "accepted", &offer.request)
        .is_err());
    offer.claim.source_identity["request_id"] = json!(NATIVE);
    offer.claim.scope.request_id = NATIVE.into();
    assert!(offer
        .claim
        .reserve(&dir, "accepted", &offer.request)
        .is_err());
}

#[test]
fn one_child_change_per_session_in_the_same_person_turn() {
    let (_root, dir) = profile();
    deploy(&dir, policy(json!(["question_route_child"])));
    let child = |session: &str, off: bool| {
        let request = json!({"op":"question_route_child","request_id":uuid::Uuid::new_v4().to_string(),
            "session_id":session,"run_id":NATIVE,"conversation_id":TURN,
            "expected_revision":0,"person_off":off});
        offer_request(&dir, request)
    };
    for side in ["sent", "accepted"] {
        let reserve = |offer: Envelope| offer.claim.reserve(&dir, side, &offer.request);
        reserve(child(SOURCE, true)).unwrap();
        reserve(child(PEER, true)).unwrap();
        assert!(reserve(child(SOURCE, false)).is_err());
        assert!(reserve(child(PEER, true)).is_err());
    }
}

#[test]
fn signed_identity_reaches_one_writer_and_refusal_remains_visible() {
    let (_root, dir) = profile();
    deploy(&dir, policy(json!(["question_routes"])));
    let envelope = offer(&dir);
    let reply = json!({"machine":PEER,"review":envelope.claim.scope.review,"request_id":NATIVE,
        "result":{"request_id":NATIVE,"accepted":false,"code":"stale"}});
    let mut wrong = reply.clone();
    wrong["result"]["request_id"] = json!(TURN);
    assert!(envelope.claim.scope.check_receipt(&wrong).is_err());
    let result = accept(
        &dir,
        PEER,
        envelope,
        || NOW,
        original,
        |input, preview, source, expires| {
            assert_eq!(input["enabled"], false);
            assert_eq!(*preview, original(input)?);
            assert_eq!(source["request_id"], TURN);
            assert_eq!(expires, NOW + TTL_MS);
            Ok(reply.clone())
        },
    )
    .unwrap();
    assert_eq!(result, reply);
}
