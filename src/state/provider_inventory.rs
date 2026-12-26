//! Build-time documentation of the native adapter tables. The desktop imports
//! the checked-in JSON. No running CLI, account or session is inspected.
use super::{effort, provider_binding, search};
use crate::providers::{self, ApiVersion, Provider};
use serde::Serialize;
use std::collections::BTreeMap;

type Versions = BTreeMap<&'static str, ApiVersion>;

#[derive(Serialize)]
struct Entry {
    id: &'static str,
    requires: Versions,
}

#[derive(Serialize)]
struct Inventory {
    available: Versions,
    adapters: Vec<Entry>,
}

fn registered() -> Inventory {
    // Independent host versions, never inferred from the most demanding
    // adapter. A registration cannot upgrade the host by declaring a floor.
    let available = Versions::from([
        ("catalog", ApiVersion::V1_3),
        ("defaults", ApiVersion::V1_0),
        ("launch", ApiVersion::V1_0),
        ("history", ApiVersion::V1_0),
        ("acp", ApiVersion::V1_1),
        ("binding", ApiVersion::V1_0),
    ]);
    let mut inventory = BTreeMap::<Provider, Versions>::new();
    let mut add = |capability: &'static str, provider: Provider, required| {
        let slots = inventory.entry(provider).or_default();
        assert!(
            slots.insert(capability, required).is_none(),
            "duplicate {capability} for {provider:?}"
        );
    };
    effort::registered_catalogs()
        .chain(providers::service_catalog::registered())
        .for_each(|(id, version)| add("catalog", id, version));
    providers::registered().for_each(|(id, capability)| add(capability, id, ApiVersion::V1_0));
    search::registered_history().for_each(|id| add("history", id, ApiVersion::V1_0));
    crate::cursor::registered_adapters().for_each(|(id, version)| add("acp", id, version));
    provider_binding::registered().for_each(|id| add("binding", id, ApiVersion::V1_0));

    let adapters = inventory
        .into_iter()
        .map(|(provider, requires)| Entry {
            id: provider.id(),
            requires,
        })
        .collect();
    Inventory {
        available,
        adapters,
    }
}

fn supports(available: &Versions, slot: &str, required: ApiVersion) -> bool {
    available.get(slot).is_some_and(|host| {
        host.major > 0 && host.major == required.major && host.minor >= required.minor
    })
}

#[test]
fn desktop_matches_registrations() {
    let actual = registered();
    for entry in &actual.adapters {
        for (&slot, &required) in &entry.requires {
            assert!(
                supports(&actual.available, slot, required),
                "{} requires unsupported {slot} {required:?}",
                entry.id
            );
        }
    }
    // Run this test with --nocapture to regenerate the complete inventory.
    let expected = serde_json::to_string_pretty(&actual).unwrap();
    println!("{expected}");
    let desktop = include_str!("../../client/src/extensions/provider-adapters.json");
    // Compare canonical text so duplicate JSON keys cannot silently collapse.
    assert_eq!(desktop.trim_end().replace("\r\n", "\n"), expected);
}

#[test]
fn lowering_a_host_minor_affects_only_adapters_that_require_it() {
    let mut data = registered();
    let requires = |id| data.adapters.iter().find(|row| row.id == id).unwrap();
    data.available.insert("catalog", ApiVersion::V1_2);
    assert!(supports(
        &data.available,
        "catalog",
        requires("provider.agy").requires["catalog"]
    ));
    assert!(!supports(
        &data.available,
        "catalog",
        requires("provider.opencode").requires["catalog"]
    ));
    data.available.insert("catalog", ApiVersion::V1_1);
    assert!(supports(
        &data.available,
        "catalog",
        requires("provider.claude").requires["catalog"]
    ));
    assert!(!supports(
        &data.available,
        "catalog",
        requires("provider.agy").requires["catalog"]
    ));
    for (slot, basic, extended) in [
        ("catalog", "provider.codex", "provider.claude"),
        ("acp", "provider.cursor", "provider.grok"),
    ] {
        let basic = requires(basic).requires[slot];
        let extended = requires(extended).requires[slot];
        data.available.insert(slot, ApiVersion::V1_0);
        assert!(supports(&data.available, slot, basic));
        assert!(!supports(&data.available, slot, extended));
        data.available
            .insert(slot, ApiVersion { major: 2, minor: 5 });
        assert!(!supports(&data.available, slot, basic));
        data.available.remove(slot);
        assert!(!supports(&data.available, slot, basic));
    }
    assert!(supports(
        &data.available,
        "history",
        requires("provider.claude").requires["history"]
    ));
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
