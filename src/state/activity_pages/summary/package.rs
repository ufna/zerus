//! An Activity package can group the host's counters. It never receives
//! journal rows or a handle to the selected session.
use super::*;
use zerus_extension_contract::Preview;

const GROUPS: &str = "activity.groups/1";
const BREAKDOWN: &str = "activity.breakdown/1";

pub(super) struct Projection(Preview);

impl Projection {
    pub(super) fn parse(text: &str) -> Result<Self> {
        let preview = Preview::parse(text).map_err(|_| "Invalid Activity package")?;
        if !preview
            .manifest
            .contributions()
            .iter()
            .any(|c| matches!(c.query.as_str(), GROUPS | BREAKDOWN))
        {
            return Err("Expected a package with activity.groups/1 or activity.breakdown/1".into());
        }
        Ok(Self(preview))
    }

    pub(super) fn digest(&self) -> &str {
        &self.0.digest
    }

    pub(super) fn render(&self, counts: &Counts, reply: &mut Value) {
        let count = |kind| counts.by_kind.get(&kind).copied().unwrap_or_default();
        let valid: u64 = counts.by_kind.values().sum();
        for contribution in self.0.manifest.contributions() {
            match (contribution.query.as_str(), &contribution.rules) {
                (GROUPS, Some(rules)) => {
                    // The contract guarantees disjoint groups. Keep the
                    // remainder outside their namespace, even for an ID
                    // literally named "ungrouped".
                    let mut groups = serde_json::Map::new();
                    let mut matched = 0;
                    for group in &rules.groups {
                        let n: u64 = group
                            .kinds
                            .iter()
                            .map(|kind| count(Category::from_tag(kind)))
                            .sum();
                        matched += n;
                        groups.insert(group.id.clone(), Value::from(n));
                    }
                    reply["groups"] = Value::Object(groups);
                    reply["ungrouped"] = Value::from(valid - matched);
                }
                (BREAKDOWN, None) => {
                    // As in the Activity card, tool starts and finishes
                    // are separate records, including failed finishes.
                    let prompts = count(Category::UserPromptSubmit);
                    let replies = count(Category::AgentMessage);
                    let tools = count(Category::PreToolUse)
                        + count(Category::PostToolUse)
                        + count(Category::PostToolUseFailure);
                    reply["breakdown"] = json!({
                        "prompts": prompts, "replies": replies, "tools": tools,
                        "other": valid - prompts - replies - tools
                    });
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerus_extension_contract::ACTIVITY_KINDS;

    const GROUPED: &str =
        include_str!("../../../../client/src/extensions/examples/activity-groups.json");
    const FIXED: &str = include_str!("../../../../client/src/extensions/examples/activity.json");
    const FLEET: &str =
        include_str!("../../../../client/src/extensions/examples/fleet-review.json");

    #[test]
    fn percentage_preserves_additive_retained_counts_and_coverage() {
        let projection = Projection::parse(include_str!(
            "../../../../crates/extension-contract/examples/tool-outcomes.json"
        ))
        .unwrap();
        let mut counts = Counts::default();
        for kind in [
            Category::PreToolUse,
            Category::PostToolUse,
            Category::PostToolUse,
            Category::PostToolUseFailure,
            Category::StopFailure,
        ] {
            counts.accept(Observation::Event(kind));
        }
        counts.accept(Observation::Malformed);
        let mut reply = json!({"partial": true});
        projection.render(&counts, &mut reply);
        assert_eq!(
            reply,
            json!({"partial":true,"groups":{"successes":2,"failures":1},"ungrouped":2})
        );
    }

    #[test]
    fn shipped_projections_preserve_host_fields_and_count_only_valid_events() {
        let grouped = Projection::parse(GROUPED).unwrap();
        let fixed = Projection::parse(FIXED).unwrap();
        assert_eq!(
            grouped.digest(),
            "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6"
        );
        assert_eq!(
            fixed.digest(),
            "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c"
        );

        let mut counts = Counts::default();
        counts.accept(Observation::Malformed);
        counts.accept(Observation::Oversize);
        let mut empty = json!({});
        grouped.render(&counts, &mut empty);
        assert_eq!(
            empty,
            json!({"groups":{"messages":0,"tools":0,"errors":0},"ungrouped":0})
        );
        for kind in [
            Category::UserPromptSubmit,
            Category::UserPromptSubmit,
            Category::AgentMessage,
            Category::PostToolUseFailure,
            Category::StopFailure,
            Category::Stop,
            Category::Other,
        ] {
            counts.accept(Observation::Event(kind));
        }
        let mut first = json!({"partial": true});
        grouped.render(&counts, &mut first);
        assert_eq!(
            first,
            json!({"partial":true,"groups":{"messages":3,"tools":0,"errors":2},"ungrouped":2})
        );
        let mut second = json!({});
        fixed.render(&counts, &mut second);
        assert_eq!(
            second,
            json!({"breakdown":{"prompts":2,"replies":1,"tools":1,"other":3}})
        );
    }

    #[test]
    fn mixed_package_projects_both_queries_and_ignores_other_slots() {
        let mut mixed: Value = serde_json::from_str(GROUPED).unwrap();
        let fixed: Value = serde_json::from_str(FIXED).unwrap();
        let fleet: Value = serde_json::from_str(FLEET).unwrap();
        mixed["contributes"][0]["rules"]["groups"] = json!([
            {"id":"ungrouped","kinds":["PermissionResult","SubagentStart","SubagentStop",
                "Interrupt","CompactFailure","ToolProgress","CommandExecution"]},
            {"id":"tools","kinds":["PreToolUse","PostToolUse","PostToolUseFailure"]}
        ]);
        mixed["contributes"] = json!([
            mixed["contributes"][0],
            fleet["contributes"][0],
            fixed["contributes"][0]
        ]);
        mixed["requires"]["features"] = json!([
            "session.inspector/1",
            "overview.metric/1",
            "activity.groups/1",
            "overview.attention/1",
            "activity.breakdown/1"
        ]);
        mixed["permissions"] = json!([
            "activity.groups.render/1",
            "overview.attention.read/1",
            "activity.breakdown.render/1"
        ]);
        let projection = Projection::parse(&mixed.to_string()).unwrap();
        let mut counts = Counts::default();
        for tag in ACTIVITY_KINDS {
            counts.accept(Observation::Event(Category::from_tag(tag)));
        }
        counts.accept(Observation::Event(Category::Other));
        let mut reply = json!({});
        projection.render(&counts, &mut reply);
        assert_eq!(
            reply,
            json!({"groups":{"ungrouped":7,"tools":3},"ungrouped":7,
                "breakdown":{"prompts":1,"replies":1,"tools":3,"other":12}})
        );
    }

    #[test]
    fn rejects_foreign_or_invalid_packages_before_projecting() {
        assert!(Projection::parse(FLEET).is_err());
        for text in [
            GROUPED.replace("\"schema\":", "\"schema\":1,\"schema\":"),
            GROUPED.replace("PostToolUseFailure", "UserPromptSubmit"),
            GROUPED.replace("messages", "unsafe label"),
            GROUPED.replace("activity.groups.render/1", "overview.active.read/1"),
            format!(
                "{GROUPED}{}",
                " ".repeat(zerus_extension_contract::MAX_BYTES)
            ),
        ] {
            assert!(Projection::parse(&text).is_err());
        }
    }
}
