//! The native profile selects the executable. Its verified help selects the
//! wire dialect independently, since cursor-agent can ship the unified CLI.
//! Only the host probes processes, supplies credentials policy and owns ACP.
use super::{CURSOR, GROK};
use crate::providers::Provider;

struct Adapter {
    provider: Provider,
    profile: &'static str,
    program: &'static str,
    label: &'static str,
    recognizes: fn(&str, &str) -> bool,
    probe: &'static [&'static str],
    verifies: fn(&str) -> bool,
    prefix: &'static [&'static str],
    transport: &'static str,
    usage: Option<&'static [&'static str]>,
}

const BUILTINS: &[Adapter] = &[
    Adapter {
        provider: Provider::CURSOR,
        profile: CURSOR,
        program: "cursor-agent",
        label: "Cursor CLI",
        recognizes: |version, help| {
            version.trim().split_once('.').is_some_and(|(year, _)| {
                year.len() == 4 && year.chars().all(|c| c.is_ascii_digit())
            }) && help.contains("--workspace")
                && help.contains("--resume")
        },
        probe: &["acp", "--help"],
        verifies: |help| help.contains("agent acp") && help.contains("Agent Client Protocol"),
        prefix: &[],
        transport: "acp",
        usage: None,
    },
    Adapter {
        provider: Provider::GROK,
        profile: GROK,
        program: "grok",
        label: "Grok Build",
        recognizes: |version, help| {
            version.starts_with("grok 2.")
                && version.contains("[unified]")
                && help.contains("--cwd")
                && help.contains("--session-id")
        },
        probe: &["agent", "--help"],
        verifies: |help| help.contains("stdio") && help.contains("--no-leader"),
        prefix: &["agent", "--no-leader"],
        transport: "stdio",
        usage: Some(&["usage", "--json"]),
    },
];

#[cfg(test)]
pub(crate) fn registered() -> impl Iterator<Item = (Provider, crate::providers::ApiVersion)> {
    use crate::providers::ApiVersion;
    BUILTINS.iter().map(|adapter| {
        // ACP 1.1 adds optional account usage arguments to the verified dialect.
        let required = if adapter.usage.is_some() {
            ApiVersion::V1_1
        } else {
            ApiVersion::V1_0
        };
        (adapter.provider, required)
    })
}

fn profile(account: &str) -> Option<&'static Adapter> {
    let name = account.strip_prefix("native-")?;
    BUILTINS
        .iter()
        .find(|adapter| adapter.provider.matches(name))
}

pub(super) fn program(account: &str) -> Option<&'static str> {
    Some(profile(account)?.program)
}

pub(super) fn label(account: &str) -> Option<&'static str> {
    Some(profile(account)?.label)
}

pub(crate) struct VerifiedAcp(&'static Adapter);

pub(super) fn verify(
    version: &str,
    help: &str,
    probe: impl FnOnce(&[&str]) -> Option<String>,
) -> Option<VerifiedAcp> {
    let adapter = BUILTINS.iter().find(|a| (a.recognizes)(version, help))?;
    let transport_help = probe(adapter.probe)?;
    (adapter.verifies)(&transport_help).then_some(VerifiedAcp(adapter))
}

impl VerifiedAcp {
    pub(crate) fn argv(&self, program: &str, model: Option<String>) -> Vec<String> {
        let mut argv = vec![program.to_owned()];
        argv.extend(self.0.prefix.iter().map(|arg| (*arg).to_owned()));
        if let Some(model) = model {
            argv.extend(["--model".into(), model]);
        }
        argv.push(self.0.transport.into());
        argv
    }

    pub(crate) fn usage(&self) -> Option<&'static [&'static str]> {
        self.0.usage
    }

    // Older launch recipes can lack an account. Never rebind an explicit
    // Cursor account to Grok just because its executable was upgraded.
    pub(crate) fn account(&self, selected: Option<&str>) -> &'static str {
        selected.and_then(profile).unwrap_or(self.0).profile
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURSOR_VERSION: &str = "2026.12.10-example";
    const CURSOR_HELP: &str = "--workspace --resume --print";
    const CURSOR_ACP: &str = "Usage: agent acp - Agent Client Protocol";
    const GROK_VERSION: &str = "grok 2.0.21 (87734434fd21, public 1.0.112) [unified]";
    const GROK_HELP: &str = "--cwd --session-id";
    const GROK_ACP: &str = "agent --no-leader stdio";

    #[test]
    fn dialect_requires_identity_root_flags_and_its_own_transport_help() {
        for (version, help) in [
            ("grok 2.0.21", GROK_HELP),
            ("grok 3.0 [unified]", GROK_HELP),
            (CURSOR_VERSION, "--cwd --single"),
            (CURSOR_VERSION, GROK_HELP),
            (GROK_VERSION, CURSOR_HELP),
            ("", ""),
        ] {
            assert!(verify(version, help, |_| panic!("unexpected probe")).is_none());
        }
        for (version, root, foreign) in [
            (CURSOR_VERSION, CURSOR_HELP, GROK_ACP),
            (GROK_VERSION, GROK_HELP, CURSOR_ACP),
        ] {
            assert!(verify(version, root, |_| None).is_none());
            assert!(verify(version, root, |_| Some(foreign.to_owned())).is_none());
        }
    }

    #[test]
    fn selected_profile_survives_a_unified_cli_upgrade_without_changing_a_live_adapter() {
        let cursor = verify(CURSOR_VERSION, CURSOR_HELP, |args| {
            assert_eq!(args, ["acp", "--help"]);
            Some(CURSOR_ACP.into())
        })
        .unwrap();
        let upgraded = verify(GROK_VERSION, GROK_HELP, |args| {
            assert_eq!(args, ["agent", "--help"]);
            Some(GROK_ACP.into())
        })
        .unwrap();
        let program = "/example/bin/cursor-agent";
        assert_eq!(upgraded.account(Some(CURSOR)), CURSOR);
        assert_eq!(upgraded.account(None), GROK);
        assert_eq!(
            upgraded.argv(program, Some("model".into())),
            [program, "agent", "--no-leader", "--model", "model", "stdio"]
        );
        assert_eq!(upgraded.usage(), Some(["usage", "--json"].as_slice()));
        assert_eq!(cursor.account(None), CURSOR);
        assert_eq!(
            cursor.argv(program, Some("model".into())),
            [program, "--model", "model", "acp"]
        );
        assert_eq!(cursor.argv(program, None), [program, "acp"]);
        assert_eq!(cursor.usage(), None);
    }

    #[test]
    fn profile_selection_is_exact_and_does_not_accept_other_providers() {
        for account in [
            "",
            "native-codex",
            "native-Grok",
            "provider.cursor",
            "cursor",
            "native-cursor-other",
        ] {
            assert_eq!(program(account), None);
            assert_eq!(label(account), None);
        }
        assert_eq!(program(CURSOR), Some("cursor-agent"));
        assert_eq!(program(GROK), Some("grok"));
        for adapter in BUILTINS {
            assert_eq!(profile(adapter.profile).unwrap().provider, adapter.provider);
            assert_eq!(
                BUILTINS
                    .iter()
                    .filter(|a| a.provider == adapter.provider)
                    .count(),
                1
            );
        }
    }
}
