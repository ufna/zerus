use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::cell::Cell;

const SOURCE: &str = "11111111-1111-4111-8111-111111111111";
const PC: &str = "22222222-2222-4222-8222-222222222222";
const REQUEST: &str = "33333333-3333-4333-8333-333333333333";
const NOW: i64 = 123456789;
const INSTALL: Action = Action::InstallService;

#[cfg(unix)]
#[test]
fn clarification_cannot_switch_setup_target_or_refresh_a_spent_slot() {
    let (_root, dir, scope, envelope) = setup();
    let mut claim = envelope.claim;
    sender::bind_target(&dir, &claim, &scope, false).unwrap();
    claim.reserve(&dir, "sent").unwrap();
    claim.identity_sha256 = "b".repeat(64);
    sender::bind_target(&dir, &claim, &scope, true).unwrap();
    assert!(claim.reserve(&dir, "sent").is_err());
    claim.action = Action::InstallNotifications;
    sender::bind_target(&dir, &claim, &scope, true).unwrap();
    claim.reserve(&dir, "sent").unwrap();
    for field in ["sid", "configuration"] {
        let mut changed = scope.clone();
        changed[field] = json!("other");
        assert!(sender::bind_target(&dir, &claim, &changed, true).is_err());
    }
    claim.target = uuid::Uuid::new_v4().to_string();
    assert!(sender::bind_target(&dir, &claim, &scope, true).is_err());
    sender::bind_target(&dir, &claim, &scope, false).unwrap();
    claim.target = PC.into();
    assert!(sender::bind_target(&dir, &claim, &scope, true).is_err());
}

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
        allow_start_service: false,
        allow_background: false,
        first_grant: None,
        refresh_service_cli: None,
        allow_refresh_passive: false,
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

#[test]
fn existing_setup_trust_never_permits_start_or_background() {
    let (_root, dir, scope, mut envelope) = setup();
    let mut pin = receiver::policy(&dir).unwrap();
    let old = serde_json::to_value(&pin).unwrap();
    assert_eq!(old.as_object().unwrap().len(), 3);
    assert_eq!(serde_json::from_value::<Controller>(old).unwrap(), pin);
    let key = SigningKey::from_bytes(&[7; 32]);
    for action in [Action::StartService, Action::EnableBackground] {
        envelope.claim.action = action;
        envelope.claim.review = scope_digest(PC, action, &scope).unwrap();
        envelope.signature = hex::encode(key.sign(&envelope.claim.bytes().unwrap()).to_bytes());
        for (start, background) in [(false, false), (true, false), (false, true), (true, true)] {
            pin.allow_start_service = start;
            pin.allow_background = background;
            let expected = if action == Action::StartService {
                start
            } else {
                background
            };
            assert_eq!(
                receiver::verify(&pin, &envelope, PC, action, &envelope.claim.review, NOW).is_ok(),
                expected
            );
        }
    }
}

#[test]
fn signed_first_choice_spends_one_slot_and_cannot_follow_a_replaced_service() {
    let (root, dir, _, mut envelope) = setup();
    let action = Action::EnableBackground;
    let scope = json!({"task":{"service_epoch":REQUEST,"service_generation":7},
        "background":{"record":"one","binding":"original","boot":"boot","session":7,"logon":"31"}});
    envelope.claim.action = action;
    envelope.claim.review = scope_digest(PC, action, &scope).unwrap();
    let key = SigningKey::from_bytes(&[7; 32]);
    envelope.signature = hex::encode(key.sign(&envelope.claim.bytes().unwrap()).to_bytes());
    let mut pin = receiver::policy(&dir).unwrap();
    let replace = |policy: &Controller| {
        std::fs::remove_file(root.path().join(STORE).join("controller.json")).unwrap();
        dir.write_new("controller.json", &serde_json::to_vec(policy).unwrap())
            .unwrap();
    };
    pin.allow_background = true;
    replace(&pin);
    for (group, field) in [
        ("background", "record"),
        ("background", "binding"),
        ("background", "boot"),
        ("background", "session"),
        ("background", "logon"),
        ("task", "service_epoch"),
        ("task", "service_generation"),
    ] {
        let mut changed = scope.clone();
        changed[group][field] = json!("changed");
        assert!(receiver::execute(
            &dir,
            PC,
            action,
            &changed,
            &envelope,
            || NOW,
            |_| panic!("selection changed")
        )
        .is_err());
    }
    let outcome = receiver::execute(
        &dir,
        PC,
        action,
        &scope,
        &envelope,
        || NOW,
        |check| {
            check()?;
            pin.allow_background = false;
            replace(&pin);
            check()?;
            panic!("revoked controller")
        },
    );
    assert!(outcome.is_err());
    pin.allow_background = true;
    replace(&pin);
    assert!(receiver::execute(
        &dir,
        PC,
        action,
        &scope,
        &envelope,
        || NOW,
        |_| panic!("replayed after renewal")
    )
    .is_err());
}

#[test]
fn confirmed_background_receipt_binds_the_original_grant_and_new_service() {
    let review = json!({"configuration":"a".repeat(64),"task":{"service_epoch":SOURCE},
        "background":{"journal":REQUEST,"owner_epoch":PC}});
    let receipt = json!({"request_id":REQUEST,"outcome":"settled",
        "configuration":review["configuration"],"schema":1,"abi":"desktop-registration-mode-v1",
        "read_only":true,"code":"original_choice_result","effective_mode":"passive",
        "service_epoch":PC,"service_generation":23,
        "receipt":{"desired":"background","phase":"settled","request":REQUEST,
        "scope":{"journal":REQUEST,"owner_epoch":PC,"service_epoch":PC,"generation":23}}});
    assert!(settled_choice(&receipt, REQUEST, &review));
    assert!(!settled_choice(&receipt, SOURCE, &review));
    for field in [
        "/configuration",
        "/schema",
        "/abi",
        "/read_only",
        "/code",
        "/effective_mode",
        "/outcome",
        "/request_id",
        "/service_epoch",
        "/service_generation",
        "/receipt/request",
        "/receipt/desired",
        "/receipt/phase",
        "/receipt/scope/journal",
        "/receipt/scope/owner_epoch",
        "/receipt/scope/service_epoch",
        "/receipt/scope/generation",
    ] {
        let mut replaced = receipt.clone();
        *replaced.pointer_mut(field).unwrap() = json!(SOURCE);
        assert!(!settled_choice(&replaced, REQUEST, &review), "{field}");
    }
}

#[test]
fn background_selection_is_independent_of_live_writer_readiness() {
    let scope = json!({"configuration":"cfg","background":{"journal":REQUEST,"owner_epoch":PC}});
    let detail = json!({"service_epoch":SOURCE,"service_generation":23});
    let mut status = json!({
        "lifecycle":{"mode":"background","effective_mode":"passive","configuration":"cfg",
            "ipc_ready":true,"epoch":SOURCE,"generation":23},
        "desktop_ownership":{"journal":REQUEST,"owner_epoch":PC,"configuration":"cfg",
            "state":"service","identity_current":true,"rearm_required":false},
        "ownership":"passive","writers_enabled":false,
    });
    assert_eq!(observed_mode(&status, &scope, &detail).unwrap(), "passive");
    status["lifecycle"]["effective_mode"] = json!("background");
    assert!(observed_mode(&status, &scope, &detail).is_err());
    status["writers_enabled"] = json!(true);
    status["ownership"] = json!("background_service");
    assert_eq!(
        observed_mode(&status, &scope, &detail).unwrap(),
        "background"
    );
    for field in [
        "/lifecycle/epoch",
        "/lifecycle/generation",
        "/lifecycle/configuration",
        "/lifecycle/mode",
        "/lifecycle/ipc_ready",
        "/desktop_ownership/owner_epoch",
        "/desktop_ownership/journal",
        "/desktop_ownership/state",
        "/desktop_ownership/identity_current",
        "/desktop_ownership/rearm_required",
    ] {
        let mut changed = status.clone();
        *changed.pointer_mut(field).unwrap() = Value::Null;
        assert!(observed_mode(&changed, &scope, &detail).is_err(), "{field}");
    }
}

#[test]
fn start_receipt_requires_verified_instance_in_the_reviewed_sign_in() {
    let scope = json!({"start":{"session":4}});
    let mut detail =
        json!({"instance":format!("{{{SOURCE}}}"),"epoch":REQUEST,"session":4,"generation":39});
    assert!(started_instance(&detail, &scope));
    for field in ["instance", "epoch", "session", "generation"] {
        let mut missing = detail.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(!started_instance(&missing, &scope));
    }
    detail["session"] = json!(5);
    assert!(!started_instance(&detail, &scope));
}

fn test_pair() -> Pair {
    Pair {
        gui: "a".repeat(64),
        cli: "b".repeat(64),
        version: "0.51.1-dev.15".into(),
        commit: "c".repeat(40),
    }
}

#[test]
fn old_permissions_and_replaced_installations_cannot_issue_a_first_grant() {
    let (root, dir, _, mut env) = setup();
    let mut pin = receiver::policy(&dir).unwrap();
    pin.allow_start_service = true;
    pin.allow_background = true;
    assert!(!pin.allows(Action::GrantBackground));
    assert!(!pin.allows(Action::RefreshPassive));
    pin.allow_refresh_passive = true;
    assert!(!pin.allows(Action::GrantBackground));
    pin.first_grant = Some(test_pair());
    let replace = |p: &Controller| {
        std::fs::remove_file(root.path().join(STORE).join("controller.json")).unwrap();
        dir.write_new("controller.json", &serde_json::to_vec(p).unwrap())
            .unwrap();
    };
    replace(&pin);
    let scope = json!({"grant":{"journal":SOURCE,"installation":test_pair()},"task":{"service_epoch":REQUEST,"service_generation":7}});
    let action = Action::GrantBackground;
    env.claim.action = action;
    env.claim.review = scope_digest(PC, action, &scope).unwrap();
    env.signature = hex::encode(
        SigningKey::from_bytes(&[7; 32])
            .sign(&env.claim.bytes().unwrap())
            .to_bytes(),
    );
    for path in [
        "/grant/installation/gui",
        "/grant/installation/cli",
        "/grant/journal",
        "/task/service_epoch",
        "/task/service_generation",
    ] {
        let mut changed = scope.clone();
        *changed.pointer_mut(path).unwrap() = json!("changed");
        assert!(receiver::execute(
            &dir,
            PC,
            action,
            &changed,
            &env,
            || NOW,
            |_| panic!("wrong review")
        )
        .is_err());
    }
    assert!(receiver::execute(
        &dir,
        PC,
        action,
        &scope,
        &env,
        || NOW,
        |check| {
            check()?;
            pin.first_grant.as_mut().unwrap().gui = "d".repeat(64);
            replace(&pin);
            check()?;
            panic!("different public deployment policy")
        }
    )
    .is_err());
    pin.first_grant = Some(test_pair());
    replace(&pin);
    assert!(
        receiver::execute(&dir, PC, action, &scope, &env, || NOW, |_| panic!("replay")).is_err()
    );
    for bad in ["", "../gui.exe", "abc", &"A".repeat(64), &"b".repeat(64)] {
        assert!(!Pair {
            gui: bad.into(),
            ..test_pair()
        }
        .valid());
    }
}

#[test]
fn first_grant_only_accepts_original_idle_actor_and_current_exact_receipt() {
    let scope = json!({"configuration":"cfg","task":{"service_epoch":SOURCE,"service_generation":3},"grant":{"journal":PC}});
    let mut state = json!({"lifecycle":{"mode":"passive","effective_mode":"passive","ipc_ready":true,"configuration":"cfg","epoch":SOURCE,"generation":3},
        "writers_enabled":false,"desktop_ownership":{"journal":PC,"configuration":"cfg","revision":0,"state":"passive","request_id":null,
        "owner_epoch":null,"rearm_required":false,"identity_current":false}});
    assert!(first_actor(&state, &scope));
    for (path, v) in [
        ("/lifecycle/mode", json!("background")),
        ("/lifecycle/epoch", json!(PC)),
        ("/lifecycle/generation", json!(4)),
        ("/desktop_ownership/journal", json!(SOURCE)),
        ("/desktop_ownership/revision", json!(1)),
        ("/desktop_ownership/state", json!("revoked")),
        ("/desktop_ownership/rearm_required", json!(true)),
        ("/writers_enabled", json!(true)),
    ] {
        let mut other = state.clone();
        *other.pointer_mut(path).unwrap() = v;
        assert!(!first_actor(&other, &scope));
    }
    state["executable_upgrade"] = json!({"state":"manual_refresh_required"});
    assert!(!first_actor(&state, &scope));
    let detail = json!({"accepted":true,"durable":true,"request_id":REQUEST,"revision":1,"action":"grant","configuration":"cfg","journal":PC,
        "current":{"configuration":"cfg","request_id":REQUEST,"state":"service","rearm_required":false,"identity_current":true,"journal":PC,"revision":1,"owner_epoch":SOURCE},
        "outcome":{"state":"granted","owner_epoch":SOURCE},"connected_at_startup":true});
    assert!(confirmed_grant(&detail, REQUEST, &scope));
    for path in [
        "/accepted",
        "/durable",
        "/action",
        "/revision",
        "/current/revision",
        "/current/request_id",
        "/current/owner_epoch",
        "/current/journal",
        "/outcome/state",
        "/connected_at_startup",
    ] {
        let mut other = detail.clone();
        *other.pointer_mut(path).unwrap() = Value::Null;
        assert!(!confirmed_grant(&other, REQUEST, &scope));
    }
}

#[test]
fn passive_refresh_needs_distinct_original_and_an_exact_settled_receipt() {
    let id = passive_refresh_id(REQUEST);
    assert!(uuid(&id) && id != REQUEST && id != passive_refresh_id(PC));
    let scope = json!({"configuration":"cfg","task":{"service_epoch":SOURCE,"service_generation":3},
        "passive":{"original":{"epoch":SOURCE},"scope":{"kind":"initial_passive_refresh","journal":PC,"passive_binding":"a".repeat(64),
        "mode":"passive","original_generation":3}}});
    let detail = json!({"schema":1,"configuration":"cfg","read_only":true,"refresh_abi":"desktop-registration-refresh-v1",
        "outcome":"settled","request_id":id,"receipt":{"request":id,"phase":"settled","original":scope["passive"]["original"],
        "scope":scope["passive"]["scope"],"ready":{"instance":{"epoch":PC},"generation":4}}});
    assert!(settled_refresh(&detail, REQUEST, &scope));
    for path in [
        "/receipt/scope/journal",
        "/receipt/phase",
        "/receipt/request",
        "/request_id",
        "/receipt/ready/instance/epoch",
        "/receipt/ready/generation",
    ] {
        let mut other = detail.clone();
        *other.pointer_mut(path).unwrap() = Value::Null;
        assert!(!settled_refresh(&other, REQUEST, &scope));
    }
}

fn service_scope() -> Value {
    let image = json!({"identity":format!("{}:{}", "a".repeat(16), "b".repeat(32)),
        "path": "staged", "sha256":"e".repeat(64)});
    json!({"configuration":"cfg", "cli":image,"stable":image, "task":{"registered":true,
        "state":4,"selected_mode":"background","running_mode":"background",
        "service_epoch":SOURCE,"service_generation":7},
        "service":{"session":3,"logon":"47","boot":"example",
        "original":{"epoch":SOURCE,"guid":PC,"pid":123,"birth":5432},
        "scope":{"kind":"original_instance_refresh","mode":"background","journal":PC,
        "owner_epoch":REQUEST,"grant_binding":"a".repeat(64),"selection":"b".repeat(64),
        "original_generation":7,"original_image":"c".repeat(48),
        "replacement_image":format!("{}{}", "a".repeat(16), "b".repeat(32))}}})
}

#[test]
fn signed_refresh_requires_the_exact_deployed_replacement_at_every_fence() {
    let (root, dir, _, mut envelope) = setup();
    let action = Action::RefreshService;
    let scope = service_scope();
    envelope.claim.action = action;
    envelope.claim.review = scope_digest(PC, action, &scope).unwrap();
    let key = SigningKey::from_bytes(&[7; 32]);
    envelope.signature = hex::encode(key.sign(&envelope.claim.bytes().unwrap()).to_bytes());
    let mut policy = receiver::policy(&dir).unwrap();
    let replace = |policy: &Controller| {
        std::fs::remove_file(root.path().join(STORE).join("controller.json")).unwrap();
        dir.write_new("controller.json", &serde_json::to_vec(policy).unwrap())
            .unwrap();
    };
    policy.allow_refresh_passive = true;
    policy.allow_background = true;
    policy.first_grant = Some(test_pair());
    assert!(!policy.allows(action));
    let refused = |value: &Value| {
        assert!(receiver::execute(
            &dir,
            PC,
            action,
            value,
            &envelope,
            || NOW,
            |_| panic!("unexpected admission")
        )
        .is_err());
    };
    for pin in [None, Some("D".repeat(64)), Some("d".repeat(64))] {
        policy.refresh_service_cli = pin;
        replace(&policy);
        refused(&scope);
    }
    policy.refresh_service_cli = Some("e".repeat(64));
    replace(&policy);
    for field in [
        "/service/session",
        "/service/logon",
        "/service/boot",
        "/service/original/pid",
        "/service/scope/grant_binding",
        "/service/scope/owner_epoch",
        "/service/scope/selection",
        "/service/scope/original_image",
        "/task/selected_mode",
        "/cli/identity",
        "/stable/sha256",
    ] {
        let mut changed = scope.clone();
        *changed.pointer_mut(field).unwrap() = json!("changed");
        refused(&changed);
    }
    let reached = Cell::new(false);
    assert!(receiver::execute(
        &dir,
        PC,
        action,
        &scope,
        &envelope,
        || NOW,
        |check| {
            check()?;
            reached.set(true);
            policy.refresh_service_cli = Some("f".repeat(64));
            replace(&policy);
            check()?;
            panic!("replacement changed during operation")
        }
    )
    .is_err());
    assert!(reached.get());
    policy.refresh_service_cli = Some("e".repeat(64));
    replace(&policy);
    refused(&scope);
}

#[test]
fn background_refresh_requires_a_new_instance_and_the_original_grant() {
    let scope = service_scope();
    let id = service_refresh_id(REQUEST);
    assert!(uuid(&id) && id != REQUEST && id != passive_refresh_id(REQUEST));
    let detail = json!({"schema":1,"configuration":"cfg","read_only":true,
        "refresh_abi":"desktop-registration-refresh-v1","outcome":"settled","request_id":id,
        "pending":null,"lost_original":null,"receipt":{"phase":"settled","request":id,
        "scope":scope["service"]["scope"],"original":scope["service"]["original"],
        "ready":{"generation":8,"instance":{"guid":REQUEST,"pid":123,"birth":5678,"epoch":PC}}}});
    assert!(settled_service(&detail, REQUEST, &scope));
    for (field, changed) in [
        ("/pending", json!({})),
        ("/lost_original", json!(id)),
        ("/request_id", json!(REQUEST)),
        ("/receipt/phase", json!("unknown")),
        ("/receipt/scope/mode", json!("passive")),
        ("/receipt/scope/journal", json!(SOURCE)),
        ("/receipt/scope/grant_binding", json!("c".repeat(64))),
        ("/receipt/original/birth", json!(5678)),
        ("/receipt/ready/instance/guid", json!(format!("{{{PC}}}"))),
        ("/receipt/ready/instance/birth", json!(5432)),
        ("/receipt/ready/instance/epoch", json!(SOURCE)),
        ("/receipt/ready/generation", Value::Null),
    ] {
        let mut edited = detail.clone();
        *edited.pointer_mut(field).unwrap() = changed;
        assert!(!settled_service(&edited, REQUEST, &scope), "{field}");
    }
}
