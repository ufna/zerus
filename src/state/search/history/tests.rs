use super::super::provider_event;
use super::*;
use serde_json::json;

#[test]
fn transcript_decoders_are_scoped_by_exact_native_id() {
    let mut providers = std::collections::BTreeSet::new();
    for decoder in BUILTINS {
        assert!(providers.insert(decoder.provider));
        let id = decoder.provider.id().strip_prefix("provider.").unwrap();
        assert_eq!(get(id).unwrap().provider, decoder.provider);
    }
    let row = json!({"type":"assistant","message":{"role":"assistant",
        "content":[{"type":"thinking","text":"hidden"},{"type":"text","text":"public"}]},
        "uuid":"message-id","timestamp":123});
    for agent in [
        "cursor",
        "grok",
        "",
        "provider.claude",
        "CLAUDE",
        "native-claude",
    ] {
        assert!(get(agent).is_none());
        assert!(provider_event(agent, &row).is_none());
    }
    for agent in ["codex", "kimi", "agy", "qwen"] {
        assert!(provider_event(agent, &row).is_none());
    }
    for agent in ["claude", "hermes"] {
        let (message, role) = provider_event(agent, &row).unwrap();
        assert_eq!(role, "assistant");
        assert_eq!(
            message,
            json!({"type":"AgentMessage","message_id":"message-id","agent_id":"",
            "at":123.0,"source":"claude_transcript","detail":"public"})
        );
    }
}

#[test]
fn user_visibility_is_enforced_after_decoding() {
    let record = json!({"type":"agent.message.appended","agentId":"main",
        "message":{"message":{"role":"user","content":"<environment_context>private"}}});
    assert!((get("kimi").unwrap().read)(&record).is_some());
    assert!(provider_event("kimi", &record).is_none());
}

#[test]
fn each_wire_shape_is_accepted_only_by_its_registered_readers() {
    // All formats describe the same public reply. Only Claude and Hermes
    // deliberately share a wire format and the persisted source label.
    let cases: &[(&[&str], &str, Value)] = &[
        (
            &["agy"],
            "agy_transcript",
            json!({
                "source":"MODEL","type":"PLANNER_RESPONSE","content":" public ",
                "step_index":7,"created_at":12
            }),
        ),
        (
            &["kimi"],
            "kimi_wire",
            json!({
                "type":"agent.message.appended","agentId":"main","time":12950,
                "message":{"meta":{"messageId":"m"},"message":{"role":"assistant",
                    "content":[{"type":"think","text":"private"},{"type":"text","text":"public"}]}}
            }),
        ),
        (
            &["claude", "hermes"],
            "claude_transcript",
            json!({
                "type":"assistant","uuid":"m","timestamp":12.95,
                "message":{"role":"assistant","content":"public"}
            }),
        ),
        (
            &["codex"],
            "codex_transcript",
            json!({
                "type":"event_msg","payload":{"type":"item_completed","completed_at_ms":12950,
                    "item":{"type":"AgentMessage","id":"m","phase":"final_answer",
                        "content":[{"type":"output_text","text":"public"}]}}
            }),
        ),
        (
            &["qwen"],
            "qwen_transcript",
            json!({
                "type":"assistant","uuid":"m","timestamp":12.95,
                "message":{"parts":[{"thought":true,"text":"private"},{"text":"pub"},{"text":"lic"}]}
            }),
        ),
    ];
    let agents: Vec<_> = registered()
        .map(|provider| provider.id().strip_prefix("provider.").unwrap())
        .collect();
    assert_eq!(agents, ["agy", "kimi", "claude", "hermes", "codex", "qwen"]);
    for (owners, source, event) in cases {
        for &agent in &agents {
            let result = provider_event(agent, event);
            if !owners.contains(&agent) {
                assert!(result.is_none(), "{agent} accepted {source}");
                continue;
            }
            let (mut message, role) = result.unwrap();
            assert_eq!(role, "assistant");
            if agent == "codex" {
                assert_eq!(
                    message.as_object_mut().unwrap().remove("message_phase"),
                    Some(json!("final_answer"))
                );
            }
            let id = if agent == "agy" { "agy-step-7" } else { "m" };
            assert_eq!(
                message,
                json!({"type":"AgentMessage","message_id":id,"agent_id":"",
                "at":12.95,"source":source,"detail":"public"})
            );
        }
    }
}

#[test]
fn hermes_shares_claude_origin_and_local_command_filters() {
    let literal = "<local-command-stdout>public only when typed</local-command-stdout>";
    for agent in ["claude", "hermes"] {
        let mut row = json!({"type":"user","message":{"role":"user","content":literal}});
        assert!(provider_event(agent, &row).is_none());
        row["origin"] = json!({"kind":"human"});
        assert_eq!(provider_event(agent, &row).unwrap().0["detail"], literal);
        row["isCompactSummary"] = json!(true);
        assert!(provider_event(agent, &row).is_none());
    }
}
