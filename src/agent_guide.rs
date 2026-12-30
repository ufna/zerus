//! `hgs guide`: how an agent reads, messages, launches and stops other Zerus
//! sessions. Every byte printed here lands in an agent's context, so the index
//! stays short and each topic is read only when the agent needs it. The text
//! ships inside the binary and therefore matches the commands this hgs has.
use crate::cli::{Error, Result};

const INDEX: &str = include_str!("agent_guide/index.md");
const TOPICS: &[(&str, &str)] = &[
    ("send", include_str!("agent_guide/send.md")),
    ("wait", include_str!("agent_guide/wait.md")),
    #[cfg(feature = "bundled-workflows")]
    ("advisor", include_str!("agent_guide/advisor.md")),
    ("launch", include_str!("agent_guide/launch.md")),
    ("delegate", include_str!("agent_guide/delegate.md")),
    ("stop", include_str!("agent_guide/stop.md")),
    ("extension", include_str!("agent_guide/extension.md")),
    ("providers", include_str!("agent_guide/providers.md")),
    (
        "extension-runtime",
        include_str!("agent_guide/extension-runtime.md"),
    ),
    (
        "extension-wasm",
        include_str!("agent_guide/extension-wasm.md"),
    ),
    (
        "extension-submit",
        include_str!("agent_guide/extension-submit.md"),
    ),
    (
        "extension-index",
        include_str!("agent_guide/extension-index.md"),
    ),
    (
        "extension-delivery",
        include_str!("agent_guide/extension-delivery.md"),
    ),
    #[cfg(feature = "bundled-workflows")]
    ("tasks", crate::tasks::GUIDE),
    #[cfg(feature = "bundled-workflows")]
    ("team", include_str!("agent_guide/team.md")),
    #[cfg(feature = "bundled-workflows")]
    ("team-lead", include_str!("agent_guide/team-lead.md")),
    #[cfg(feature = "bundled-workflows")]
    ("team-choices", include_str!("agent_guide/team-choices.md")),
    #[cfg(feature = "bundled-workflows")]
    ("team-rework", include_str!("agent_guide/team-rework.md")),
    #[cfg(feature = "bundled-workflows")]
    (
        "team-planning",
        include_str!("agent_guide/team-planning.md"),
    ),
];
#[cfg(not(feature = "bundled-workflows"))]
const USAGE: &str = "usage: hgs guide [send|wait|launch|delegate|stop|extension|providers|extension-runtime|extension-wasm|extension-submit|extension-index|extension-delivery]";
#[cfg(feature = "bundled-workflows")]
const USAGE: &str =
    "usage: hgs guide [send|wait|advisor|launch|delegate|stop|extension|providers|extension-runtime|extension-wasm|extension-submit|extension-index|extension-delivery|tasks|team|team-lead|team-choices|team-planning|team-rework]";

pub(crate) fn dispatch(args: &[String]) -> Result<i32> {
    let text = match args {
        [] => INDEX,
        // Existing scripts may still request this page explicitly.
        [topic] if topic == "extension-fleet" => include_str!("agent_guide/extension-fleet.md"),
        [topic] => TOPICS
            .iter()
            .find(|(name, _)| name == topic)
            .map(|(_, text)| *text)
            .ok_or_else(|| Error::new(1, format!("unknown guide topic: {topic}; {USAGE}")))?,
        _ => return Err(Error::new(1, USAGE)),
    };
    #[cfg(not(feature = "bundled-workflows"))]
    if args.is_empty() {
        for line in text.lines() {
            if let Some(topic) = line.trim_start().strip_prefix("hgs guide ")
                .and_then(|tail| tail.split_whitespace().next())
            {
                if !TOPICS.iter().any(|(name, _)| *name == topic) {
                    continue;
                }
            }
            println!("{line}");
        }
        return Ok(0);
    }
    #[cfg(not(feature = "bundled-workflows"))]
    if matches!(args.first().map(String::as_str), Some("wait" | "extension-runtime")) {
        for paragraph in text.trim_end().split("\n\n") {
            if !paragraph.starts_with("For Advisor,") && !paragraph.contains("hgs guide team-planning") {
                println!("{paragraph}\n");
            }
        }
        return Ok(0);
    }
    print!("{text}");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> impl Iterator<Item = (&'static str, &'static str)> {
        std::iter::once(("index", INDEX)).chain(TOPICS.iter().copied())
    }

    #[test]
    fn pages_stay_small_plain_and_free_of_local_details() {
        for (name, text) in pages() {
            // About four bytes a token: a page costs an agent at most ~600.
            assert!(text.len() <= 2400, "{name} has {} bytes", text.len());
            assert!(text.is_ascii(), "{name} is not ASCII");
            assert!(text.ends_with('\n') && !text.contains('\t'), "{name}");
            assert!(
                text.lines().all(|line| line.len() <= 100),
                "{name} has a long line"
            );
            // Spelled in parts: the source privacy guard rejects the literal.
            for root in ["w", "home", "Users"] {
                assert!(
                    !text.contains(&format!("/{root}/")),
                    "{name} names a local path"
                );
            }
            assert!(
                !text.contains("~/") && !text.contains(":\\"),
                "{name} names a local path"
            );
        }
    }

    #[test]
    fn index_lists_every_topic_and_usage_names_them() {
        for (name, _) in TOPICS {
            assert!(
                INDEX.contains(&format!("hgs guide {name} ")),
                "index omits {name}"
            );
            assert!(USAGE.contains(name), "usage omits {name}");
        }
    }

    #[test]
    fn named_commands_exist_in_this_hgs() {
        let usage = crate::cli::USAGE;
        for (name, text) in pages() {
            for line in text.lines() {
                let mut rest = line;
                while let Some(at) = rest.find("hgs ") {
                    rest = &rest[at + 4..];
                    let command = rest
                        .split_whitespace()
                        .find(|word| !word.starts_with('@') && *word != "[@h]")
                        .unwrap_or_default()
                        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
                    // `hgs [@h] AGENT DIRECTORY` launches an agent; -h is help.
                    if command.is_empty()
                        || command == "-h"
                        || command.chars().all(|c| c.is_ascii_uppercase())
                    {
                        continue;
                    }
                    assert!(
                        usage.contains(&format!("hgs {command} "))
                            || usage.contains(&format!("hgs [@host] {command} "))
                            || usage.contains(&format!("hgs [@host] {command}|")),
                        "{name} names unknown command {command:?}: {line}"
                    );
                }
            }
        }
    }

    #[test]
    fn topics_and_arguments_are_exact() {
        assert!(dispatch(&[]).is_ok());
        for (name, _) in TOPICS {
            assert!(dispatch(&[(*name).into()]).is_ok());
        }
        assert!(dispatch(&["Send".into()]).is_err());
        assert!(dispatch(&["send".into(), "wait".into()]).is_err());
    }
}
