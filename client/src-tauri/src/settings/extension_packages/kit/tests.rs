use super::*;
use crate::settings::extension_packages::{Action, Change};
use serde_json::json;
use tempfile::TempDir;
use zerus_extension_contract::Preview;

const STUDIO: &str = include_str!("../../../../../src/extensions/examples/profiles/studio.json");
const KIT: &str = include_str!("../../../../../src/extensions/examples/profiles/studio-kit.json");
const GROUPS: &str = include_str!("../../../../../src/extensions/examples/activity-groups.json");
const INSPECTOR: &str = include_str!("../../../../../src/extensions/examples/inspector.json");
const OTHER: &str = include_str!("../../../../../src/extensions/examples/fleet-review.json");

fn saved(temp: &TempDir, chosen: &str) -> Settings {
    let profile: Value = serde_json::from_str(chosen).unwrap();
    let path = temp.path().join("settings.json");
    let values = json!({
        "client/extensionProfilesWithPackages": json!({"schema":2,"profiles":[profile]}).to_string(),
        "client/extensionProfiles": json!({"schema":1,"profiles":[{"schema":1,"name":"Plain"}]}).to_string()
    });
    std::fs::write(&path, json!({"version":1,"values":values}).to_string()).unwrap();
    Settings::open(path, None)
}

fn put(store: &Packages, text: &str, current: Option<String>) -> String {
    let package = Preview::parse(text).unwrap();
    let action = if current.is_some() {
        Action::Update
    } else {
        Action::Install
    };
    store
        .change(Change {
            proof: None,
            accept_next_key: None,
            revision: store.read().unwrap().revision,
            id: package.manifest.id().into(),
            action,
            current,
            digest: Some(package.digest.clone()),
            text: Some(text.into()),
        })
        .unwrap();
    package.digest
}

#[test]
fn kit_matches_example_in_pin_order_without_install_state_or_unrelated_packages() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let settings = saved(&temp, STUDIO);
    let inspector = put(&store, INSPECTOR, None);
    store
        .change(Change {
            proof: None,
            accept_next_key: None,
            revision: 1,
            id: "studio.inspector".into(),
            action: Action::Enable,
            current: Some(inspector),
            digest: None,
            text: None,
        })
        .unwrap();
    put(&store, OTHER, None);
    let previous = put(&store, &GROUPS.replace("0.1.0", "0.0.1"), None);
    put(&store, GROUPS, Some(previous));
    let before = store.read().unwrap();
    assert!(before.packages[0].enabled);
    assert!(!before.packages[2].enabled);
    assert!(before.packages[2].previous.is_some());
    let bytes = store
        .kit_for_export(&settings, STUDIO, before.revision)
        .unwrap();
    assert!(bytes.len() <= KIT_LIMIT);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        serde_json::from_str::<Value>(KIT).unwrap()
    );
    assert_eq!(json!(store.read().unwrap()), json!(before));
}

#[test]
fn export_refuses_missing_stale_and_rollback_copies_and_unsaved_or_plain_profiles() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let settings = saved(&temp, STUDIO);
    let export = |profile: &str, revision| store.kit_for_export(&settings, profile, revision);
    put(&store, INSPECTOR, None);
    assert_eq!(export(STUDIO, 1), Err(Error::Stale));
    let current = put(&store, GROUPS, None);
    assert_eq!(export(STUDIO, 1), Err(Error::Stale));
    assert!(export(STUDIO, 2).is_ok());
    let forged = STUDIO.replace("Studio", "Forged");
    assert_eq!(export(&forged, 2), Err(Error::Invalid));
    let plain = r#"{"schema":1,"name":"Plain"}"#;
    assert!(settings.extension_profile_for_export(plain).is_some());
    assert_eq!(export(plain, 2), Err(Error::Invalid));
    put(&store, &GROUPS.replace("0.1.0", "0.2.0"), Some(current));
    assert_eq!(export(STUDIO, 2), Err(Error::Stale));
    assert_eq!(export(STUDIO, 3), Err(Error::Stale));
}

#[test]
fn saved_pins_must_match_every_manifest_field_including_permission_order() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    put(&store, GROUPS, None);
    put(&store, INSPECTOR, None);
    for (field, mismatch) in [
        ("id", json!("studio.other")),
        ("version", json!("0.2.0")),
        ("digest", json!("0".repeat(64))),
        (
            "permissions",
            json!(["session.subagents.render/1", "session.progress.render/1"]),
        ),
    ] {
        let mut profile: Value = serde_json::from_str(STUDIO).unwrap();
        profile["packages"][1][field] = mismatch;
        let requested = profile.to_string();
        let settings = saved(&temp, &requested);
        assert_eq!(
            store.kit_for_export(&settings, &requested, 2),
            Err(Error::Stale),
            "{field}"
        );
    }
}
