//! Build-time documentation of the native adapter tables. The desktop imports
//! the checked-in JSON. No running CLI, account or session is inspected.
use super::{effort, provider_binding, search};
use crate::providers::{defaults, launch, Provider};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry<'a> {
    id: &'a str,
    capabilities: Vec<&'a str>,
}

#[test]
fn desktop_matches_registrations() {
    let mut inventory = BTreeMap::<Provider, Vec<&str>>::new();
    let mut add = |capability: &'static str, provider: Provider| {
        let list = inventory.entry(provider).or_default();
        assert!(
            !list.contains(&capability),
            "duplicate {capability} for {provider:?}"
        );
        list.push(capability);
    };
    effort::registered_catalogs().for_each(|id| add("catalog", id));
    defaults::registered().for_each(|id| add("defaults", id));
    launch::registered().for_each(|id| add("launch", id));
    search::registered_history().for_each(|id| add("history", id));
    crate::cursor::registered_adapters().for_each(|id| add("acp", id));
    provider_binding::registered().for_each(|id| add("binding", id));

    let actual: Vec<_> = inventory
        .into_iter()
        .map(|(provider, capabilities)| Entry {
            id: provider.id(),
            capabilities,
        })
        .collect();
    // Run this test with --nocapture to regenerate the complete inventory.
    println!("{}", serde_json::to_string_pretty(&actual).unwrap());
    let desktop: Vec<Entry<'_>> = serde_json::from_str(include_str!(
        "../../client/src/extensions/provider-adapters.json"
    ))
    .unwrap();
    assert_eq!(desktop, actual);
}

#[test]
fn native_binding_dispatch_preserves_exact_backend_prefixes() {
    use provider_binding::Provider as Binding;
    for suffix in ["", "/", "/folder/tag"] {
        assert!(matches!(
            Binding::named(&format!("dsh{suffix}")),
            Some(Binding::DeepSeek)
        ));
        assert!(matches!(
            Binding::named(&format!("opencode{suffix}")),
            Some(Binding::OpenCode)
        ));
    }
    for other in [
        "",
        "/opencode",
        "OpenCode",
        "provider.dsh",
        "dsh-extra/p",
        "claude/p/dsh",
    ] {
        assert!(Binding::named(other).is_none());
    }
}
