use super::*;

#[test]
fn large_tool_sets_defer_to_the_verified_binding_without_clipping() {
    let mut value = record();
    let key = Key(format!(
        "{}.json",
        storage::label_key(string(&value, "name"))
    ));
    for (count, size, deferred) in [(128, 1200, false), (129, 1200, true), (128, 3000, true)] {
        value["active_tools"] = Value::Object(
            (0..count)
                .map(|i| {
                    (
                        format!("call-{i}"),
                        json!({"started":i, "name":"Bash", "detail":"x".repeat(size)}),
                    )
                })
                .collect(),
        );
        let encoded = Seed::encode(&key, &value).unwrap();
        assert!(encoded.len() <= model::SEED_BYTES);
        let seed = Seed::decode(&key, &encoded).unwrap();
        let projected = &seed["record"];
        assert_eq!(projected["run_id"], value["run_id"]);
        if deferred {
            assert!(projected.get("active_tools").is_none());
            assert_eq!(projected["_listing"]["projection_deferred"], true);
            assert_eq!(projected["_listing"]["requires_canonical"], true);
            assert_eq!(projected["_listing"]["live_public"], false);
        } else {
            assert_eq!(projected["active_tools"], value["active_tools"]);
        }
    }
}

#[test]
#[cfg(unix)]
fn an_oversized_child_roster_does_not_block_a_complete_listing_cut() {
    let root = fixture();
    let healthy = record();
    fs::write(path(root.path()), healthy.to_string()).unwrap();

    let mut parent = record();
    parent["name"] = json!("codex/example/parent");
    parent["session_id"] = json!("44444444-4444-4444-8444-444444444444");
    parent["run_id"] = json!("55555555-5555-4555-8555-555555555555");
    parent["conversation_id"] = json!("66666666-6666-4666-8666-666666666666");
    parent["journal_name"] = json!("session:44444444-4444-4444-8444-444444444444");
    parent["subagents"] = Value::Object(
        (0..32)
            .map(|index| {
                (
                    format!("child-{index}"),
                    json!({
                        "state": "finished",
                        "reply_id": format!("reply-{index}"),
                        "detail": "界".repeat(4_000)
                    }),
                )
            })
            .collect(),
    );
    let key = Key(format!(
        "{}.json",
        storage::label_key(string(&parent, "name"))
    ));
    let source = root.path().join(&key.0);
    let original = parent.to_string();
    fs::write(&source, &original).unwrap();
    assert!(repair_to_end(root.path()).complete);
    let page = Store::open(root.path()).unwrap().page(None).unwrap();
    assert!(page.fresh);
    assert_eq!(page.rows.len(), 2);
    assert!(
        page.rows
            .iter()
            .any(|(_, seed)| seed["record"]["name"] == healthy["name"])
    );

    let (_, seed) = page
        .rows
        .iter()
        .find(|(source, _)| source == &key.0)
        .unwrap();
    let projected = &seed["record"];
    assert_eq!(projected["session_id"], parent["session_id"]);
    assert_eq!(projected["run_id"], parent["run_id"]);
    assert_eq!(projected["conversation_id"], parent["conversation_id"]);
    assert!(projected.get("subagents").is_none());
    assert_eq!(projected["_listing"]["projection_deferred"], true);
    assert_eq!(projected["_listing"]["requires_canonical"], true);
    assert_eq!(projected["_listing"]["live_public"], false);
    assert_eq!(fs::read_to_string(source).unwrap(), original);
}

#[test]
fn long_native_child_replies_are_canonical_only_without_changing_the_text() {
    for state in ["working", "finished", "ended", "unknown"] {
        for text in [
            "x".repeat(16_384),
            "x".repeat(16_385),
            "界".repeat(8_000),
            "🦀".repeat(journal::REPLY_LIMIT),
        ] {
            let mut value = record();
            value["subagents"] = json!({"child":{
                "state":state,"detail":text,"reply_id":"original-child-reply",
                "attention_id":"original-child-question","name":"Worker"}});
            let original = value.clone();
            let key = Key(format!(
                "{}.json",
                storage::label_key(string(&value, "name"))
            ));
            let encoded =
                Seed::encode(&key, &value).expect("a valid native reply must not poison the index");
            assert!(encoded.len() <= model::SEED_BYTES);
            let projected = Seed::decode(&key, &encoded).unwrap();
            let child = &projected["record"]["subagents"]["child"];
            assert_eq!(child["reply_id"], "original-child-reply");
            assert_eq!(child["attention_id"], "original-child-question");
            if text.len() > 16_384 {
                assert!(child.get("detail").is_none());
                assert_eq!(projected["record"]["_listing"]["requires_canonical"], true);
                assert_eq!(projected["record"]["_listing"]["live_public"], false);
            } else {
                assert_eq!(child["detail"], text);
            }
            assert_eq!(value, original, "canonical reply/attention data changed");
        }
    }
}

#[test]
fn all_projection_limits_preserve_a_verified_header_without_partial_rows() {
    let base = record();
    let key = Key(format!(
        "{}.json",
        storage::label_key(string(&base, "name"))
    ));
    let check = |value: &Value| {
        let encoded = Seed::encode(&key, value).unwrap();
        assert!(encoded.len() <= model::SEED_BYTES);
        let seed = Seed::decode(&key, &encoded).unwrap();
        let header = &seed["record"];
        assert!(model::deferred(header));
        assert_eq!(header["_listing"]["requires_canonical"], true);
        assert_eq!(header["_listing"]["live_public"], false);
        for field in ["session_id", "name", "conversation_id", "run_id", "pane"] {
            assert_eq!(header[field], base[field]);
        }
        for field in ["goal", "subagents", "active_tools", "subagent_groups"] {
            assert!(header.get(field).is_none());
        }
    };
    for field in ["subagents", "active_tools", "subagent_groups"] {
        let mut value = base.clone();
        value[field] = Value::Object((0..10_000).map(|i| (i.to_string(), json!({}))).collect());
        check(&value);
        value[field] = json!({"i".repeat(2049): {}});
        check(&value);
        value[field] = json!({"child":{"detail":["x".repeat(16_385)]}});
        check(&value);
    }
    let mut value = base.clone();
    for field in ["prompt", "description", "model"] {
        value["subagents"] = json!({"child":{field:"x".repeat(16_385)}});
        check(&value);
    }
    value = base.clone();
    for field in [
        json!("x".repeat(16_385)),
        json!(vec![0; 257]),
        json!([[[[[[[[[0]]]]]]]]]),
    ] {
        value["goal"] = field;
        check(&value);
    }
    value = base.clone();
    value["pending_settings"] = json!({"model":"x".repeat(20_000)});
    check(&value);
    value = base.clone();
    for field in ["goal", "last_error", "completion", "error"] {
        value[field] = json!("\u{1}".repeat(16_384));
    }
    check(&value);
    value["layout_transition"] = json!(true);
    assert!(Seed::encode(&key, &value).is_err());
    value["name"] = json!("codex/example/wrong");
    value.as_object_mut().unwrap().remove("layout_transition");
    assert!(Seed::encode(&key, &value).is_err());
    for flag in ["active_tools_deferred", "subagents_deferred"] {
        assert!(model::deferred(&json!({"_listing":{flag:true}})));
    }
}
