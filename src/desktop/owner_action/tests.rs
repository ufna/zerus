use super::*;

const ID: &str = "11111111-1111-4111-8111-111111111111";
const PC: &str = "22222222-2222-4222-8222-222222222222";
const EPOCH: &str = "33333333-3333-4333-8333-333333333333";
const JOURNAL: &str = "44444444-4444-4444-8444-444444444444";

fn status() -> Value {
    let config = "a".repeat(64);
    json!({"running":true,"configuration":config,"epoch":EPOCH,"question_routes":true,
        "lifecycle":{"ipc_ready":true,"epoch":EPOCH,"requested_mode":"background","effective_mode":"passive"},
        "desktop_ownership":{"abi":wire::ABI,"journal":JOURNAL,"configuration":config,"revision":7,
            "state":"native","rearm_required":true,"owner_epoch":null,"request_id":null,"identity_current":false},
        "automatic_approvals":false,"automatic_approval_categories":["read"],
        "maintenance":{"revision":2}})
}

#[test]
fn desktop_actions_have_a_closed_scope() {
    for op in ["question_routes", "automatic_approvals"] {
        let request = json!({"op":op,"request_id":ID,"enabled":true});
        assert_eq!(operation(&parse(&request).unwrap()), op);
        for bad in [
            json!({"op":op,"enabled":true,"request_id":ID,"approved":true}),
            json!({"op":op,"enabled":false,"request_id":"bad"}),
        ] {
            assert!(parse(&bad).is_err());
        }
    }
    for action in ["grant", "native_takeover"] {
        let request = json!({"op":"desktop_ownership","request_id":ID,"journal":JOURNAL,"revision":7,"action":action});
        assert!(parse(&request).is_err());
    }
    for request in [
        json!({"op":"activation_wait","request_id":ID}),
        json!({"op":"notification_control","scope":{"configuration":"a".repeat(64),"service_epoch":EPOCH},
            "control":{"kind":"focus","request_id":ID}}),
        json!({"op":"command","request_id":ID}),
        json!({"op":"automatic_approvals","request_id":ID,"enabled":true,"categories":["shell","bogus"]}),
    ] {
        assert!(parse(&request).is_err(), "{request}");
    }
}

#[test]
fn review_binds_setting_image_payload_configuration_and_owner() {
    let input = json!({"op":"automatic_approvals","request_id":ID,"enabled":true});
    let review = |s: &Value, request: &Value| {
        current(PC, request, s, &Value::Null).unwrap()["review"].clone()
    };
    let original = review(&status(), &input);
    for (pointer, value) in [
        ("/automatic_approvals", json!(true)),
        ("/automatic_approval_categories", json!(["edit"])),
        ("/lifecycle/effective_mode", json!("background")),
        ("/desktop_ownership/revision", json!(8)),
    ] {
        let mut next = status();
        *next.pointer_mut(pointer).unwrap() = value;
        assert_ne!(original, review(&next, &input));
    }
    let mut next = input.clone();
    next["enabled"] = false.into();
    assert_ne!(original, review(&status(), &next));
    assert_ne!(
        original,
        current(EPOCH, &input, &status(), &Value::Null).unwrap()["review"]
    );
    let mut changed = status();
    changed["configuration"] = "b".repeat(64).into();
    assert!(current(PC, &input, &changed, &Value::Null).is_err());
    let rearm = json!({"op":"desktop_ownership","request_id":ID,"journal":JOURNAL,"revision":7,"action":"rearm"});
    let grant = |s: &Value, image: &str| current(PC, &rearm, s, &json!({"instance":image}));
    assert_ne!(
        grant(&status(), "one").unwrap()["review"],
        grant(&status(), "two").unwrap()["review"]
    );
    for (key, value) in [
        ("revision", json!(8)),
        ("state", json!("draining")),
        ("rearm_required", json!(false)),
        ("journal", json!(ID)),
    ] {
        let mut changed = status();
        changed["desktop_ownership"][key] = value;
        assert!(grant(&changed, "one").is_err());
    }
}

#[test]
fn the_same_turn_cannot_repeat_an_action_with_a_new_id() {
    let root = tempfile::tempdir().unwrap();
    let dir = Directory::open(&root.path().canonicalize().unwrap()).unwrap();
    let mut submission = Submission {
        pid: 42,
        birth: "start".into(),
        review: "a".repeat(64),
        remote: false,
        request: json!({"op":"question_routes","request_id":ID,"enabled":true}),
        actor: json!({"machine":PC,"request_id":JOURNAL}),
        machine: PC.into(),
        expires_ms: chrono::Utc::now().timestamp_millis() + 2000,
    };
    let admit = |s: &Submission| s.reserve(&dir, &parse(&s.request).unwrap());
    assert!(submission.check().is_ok());
    admit(&submission).unwrap();
    submission.request["request_id"] = EPOCH.into();
    submission.request["enabled"] = false.into();
    assert!(admit(&submission).is_err());
    submission.actor["request_id"] = ID.into();
    admit(&submission).unwrap();
    submission.expires_ms = 0;
    assert!(submission.check().is_err());
}
