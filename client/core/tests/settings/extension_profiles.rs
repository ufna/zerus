use super::*;
use serde_json::Map;
use std::sync::Barrier;

const LIST: &str = "client/extensionProfiles";
const LINKED: &str = "client/extensionProfilesWithPackages";
const PLAN: &str = "extensions/session.plan";

fn object(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn apply(settings: &Settings, expected: Value, values: Value) -> Result<u64, String> {
    settings.apply_extension_profile(&object(expected), object(values), |_, _| {})
}

#[test]
fn all_controls_share_one_revision_and_the_batch_arrives_before_changed_keys() {
    let scratch = Scratch::new("profile-controls");
    let path = scratch.0.join("settings.json");
    let settings = Settings::open(path.clone(), None);
    let before = settings.all();
    assert_eq!(before[LIST], "");
    assert!(settings.set(LIST, json!("")).is_err());
    assert_eq!(before[LINKED], "");
    assert!(settings.set(LINKED, json!("")).is_err());
    let mut expected = object(json!({
        (LIST): "", (LINKED): "", "client/extensionMachineCards": 3, "client/extensionLimitPreview": 12,
        "client/extensionPackageNotices": true, "client/extensionTokenShortcut": true,
        "client/launcherOrder": "", "client/planOrder": "", "client/overviewLayout": ""
    }));
    for (name, value) in &before {
        if name.starts_with("extensions/") || name.starts_with("client/launcher/") {
            expected.insert(name.clone(), value.clone());
        }
    }
    assert_eq!(expected.len(), 37);
    let mut changed = expected.clone();
    changed.insert(PLAN.into(), json!(false));
    changed.insert("client/launcher/grok".into(), json!(false));
    changed.insert("client/extensionLimitPreview".into(), json!(8));
    let list = json!({"schema":1,"profiles":[{"schema":1,"name":"Focus"}]}).to_string();
    changed.insert(LIST.into(), json!(list));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let trace = seen.clone();
    settings.subscribe(Box::new(move |key, value, revision| {
        trace
            .lock()
            .unwrap()
            .push((key.to_owned(), value.clone(), revision));
    }));
    let revision = settings
        .apply_extension_profile(&expected, changed.clone(), |batch, rev| {
            assert!(seen.lock().unwrap().is_empty());
            assert_eq!(batch.len(), 4);
            assert_eq!(rev, 1);
            let (snapshot, current) = settings.all_tracked();
            assert_eq!(current, rev);
            for (key, value) in &changed {
                assert_eq!(&snapshot[key], value);
            }
        })
        .unwrap();
    assert_eq!(revision, 1);
    assert_eq!(
        settings.apply_extension_profile(&changed, changed.clone(), |_, _| panic!()),
        Ok(1)
    );
    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 4);
    for (key, value, rev) in events.iter() {
        assert_eq!(*rev, 1);
        assert_eq!(value, &changed[key]);
        assert_ne!(value, &expected[key]);
    }
    assert!(!settings.contains("client/planOrder"));
    assert!(settings.flush_within(FLUSH));
    let reopened = Settings::open(path, None);
    assert_eq!(reopened.text(LIST), list);
    assert!(!reopened.flag(PLAN));
    assert!(!reopened.flag("client/launcher/grok"));
    assert!(reopened.flag("client/launcher/cursor"));
    assert_eq!(reopened.get("client/extensionLimitPreview"), 8);
}

#[test]
fn writes_and_resets_the_current_layout_envelopes_at_the_utf8_byte_limits() {
    let scratch = Scratch::new("profile-layouts");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    let empty = json!({
        "client/launcherOrder":"", "client/planOrder":"", "client/overviewLayout":"", (LIST):""
    });
    let pad = |value: Value, bytes: usize| {
        let text = value.to_string();
        let padding = bytes - text.len();
        text + &" ".repeat(padding)
    };
    let list = pad(
        json!({"schema":1,"profiles":[{"schema":1,"name":"Фокус"}]}),
        128 << 10,
    );
    let launcher = pad(
        json!({"version":1,"order":[
            "claude","codex","kimi","qwen","hermes","cursor","agy","dsh","opencode","grok"
        ]}),
        512,
    );
    let plan = json!({"version":1,"order":[
        "main","goal","plan","agents","loops","package-progress","package-subagents",
        "package-activity","package-groups"
    ]})
    .to_string();
    let overview = json!({
        "version":1,"order":["sessions","limits","machines","metrics"],
        "wide":{"metrics":true,"sessions":true,"limits":false,"machines":false},
        "hidden":{"sessions":false,"metrics":false}
    })
    .to_string();
    let saved = json!({
        "client/launcherOrder":launcher, "client/planOrder":plan,
        "client/overviewLayout":overview, (LIST):list
    });
    assert_eq!(apply(&settings, empty.clone(), saved.clone()), Ok(1));
    for (name, value) in object(saved.clone()) {
        assert_eq!(settings.get(&name), value);
    }
    let mut over = saved.clone();
    over[LIST] = json!(list + " ");
    assert!(apply(&settings, saved.clone(), over).is_err());
    assert_eq!(apply(&settings, saved, empty), Ok(2));
    assert!(settings.flush_within(FLUSH));
}

#[test]
fn malformed_out_of_scope_or_mismatched_maps_never_publish() {
    let scratch = Scratch::new("profile-invalid");
    let path = scratch.0.join("settings.json");
    let settings = Settings::open(path.clone(), None);
    settings.subscribe(Box::new(|_, _, _| panic!()));
    let good = json!({(PLAN):true});
    for (expected, values) in [
        (json!({}), json!({})),
        (good.clone(), json!({(PLAN):false, (LIST):""})),
        (good.clone(), json!({"extensions/session.goal":false})),
        (
            json!({"extensions/session.goal":true, (PLAN):true}),
            good.clone(),
        ),
        (json!({(PLAN):null}), json!({(PLAN):false})),
        (good.clone(), json!({(PLAN):1})),
        (good.clone(), json!({(PLAN):null})),
    ] {
        assert!(apply(&settings, expected, values).is_err());
    }
    for key in [
        "workspace/alwaysOnTop",
        "automaticApprovals/enabled",
        "extensions/unknown",
        "client/launcher/unknown",
        "client/launcher/grok/extra",
        "accounts/hide/test",
        "client/activitySnapshot",
        "workspace/inspectorOpen",
        "client/overviewFullWidth",
    ] {
        assert!(
            apply(
                &settings,
                json!({(PLAN):true,(key):settings.get(key)}),
                json!({(PLAN):false,(key):settings.get(key)})
            )
            .is_err(),
            "{key}"
        );
    }
    for (key, bad) in [
        ("client/extensionMachineCards", json!(0)),
        ("client/extensionLimitPreview", json!(6)),
        ("client/extensionMachineCards", json!(1.5)),
        ("client/extensionTokenShortcut", json!("false")),
        ("client/launcherOrder", json!("x".repeat(513))),
        ("client/planOrder", json!("{\"version\":1,\"order\":{}}")),
        ("client/overviewLayout", json!("x".repeat(513))),
        (LIST, json!("é".repeat(65537))),
        (LIST, json!("[]")),
        (
            LIST,
            json!(json!({"schema":1,"profiles":vec![json!({});13]}).to_string()),
        ),
    ] {
        assert!(
            apply(
                &settings,
                json!({(PLAN):true,(key):settings.get(key)}),
                json!({(PLAN):false,(key):bad})
            )
            .is_err(),
            "{key}"
        );
    }
    assert_eq!(settings.all_tracked().1, 0);
    assert!(settings.flag(PLAN));
    assert!(settings.flush_within(FLUSH));
    assert!(!path.exists());
}

#[test]
fn compares_effective_values_including_unchanged_guards_but_ignores_unrelated_writes() {
    let scratch = Scratch::new("profile-guards");
    let path = scratch.0.join("settings.json");
    fs::write(
        &path,
        json!({"version":1,"values": {
        (PLAN): "legacy", "client/planOrder":"unsupported", "unknown/key":42
    }, "future":{"saved":true}})
        .to_string(),
    )
    .unwrap();
    let settings = Settings::open(path.clone(), None);
    settings.set("workspace/theme", json!("dark")).unwrap();
    let old = json!({(PLAN):true, "client/planOrder":"unsupported", (LIST):""});
    let new = json!({(PLAN):false, "client/planOrder":"unsupported", (LIST):""});
    assert_eq!(apply(&settings, old, new.clone()), Ok(2));
    let list = json!({"schema":1,"profiles":[]}).to_string();
    assert_eq!(
        apply(&settings, json!({(LIST):""}), json!({(LIST):list})),
        Ok(3)
    );
    assert!(apply(
        &settings,
        new,
        json!({(PLAN):true,"client/planOrder":"",(LIST):""})
    )
    .is_err());
    assert!(!settings.flag(PLAN));
    assert_eq!(settings.text("client/planOrder"), "unsupported");
    assert!(settings.flush_within(FLUSH));
    let disk: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(disk["values"]["unknown/key"], 42);
    assert_eq!(disk["future"]["saved"], true);
    assert_eq!(disk["values"]["workspace/theme"], "dark");
}

#[test]
fn only_one_of_two_racing_reviews_can_claim_the_same_values() {
    let scratch = Scratch::new("profile-race");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    let barrier = Arc::new(Barrier::new(2));
    let writers = [1, 2].map(|cards| {
        let settings = settings.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            apply(
                &settings,
                json!({(PLAN):true, "client/extensionMachineCards":3}),
                json!({(PLAN):false, "client/extensionMachineCards":cards}),
            )
        })
    });
    let results = writers.map(|writer| writer.join().unwrap());
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(settings.all_tracked().1, 1);
    assert_eq!(
        settings.get("client/extensionMachineCards"),
        if results[0].is_ok() { 1 } else { 2 }
    );
    assert!(settings.flush_within(FLUSH));
}

#[test]
fn damaged_paused_and_oversized_stores_keep_their_contents() {
    let scratch = Scratch::new("profile-blocked");
    let path = scratch.0.join("settings.json");
    fs::write(&path, b"broken").unwrap();
    let damaged = Settings::open(path.clone(), None);
    assert!(apply(&damaged, json!({(PLAN):true}), json!({(PLAN):false})).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
    drop(damaged);
    fs::remove_file(&path).unwrap();
    let settings = Settings::open(path.clone(), None);
    settings
        .set(
            "workspace/launchAccounts",
            json!("a".repeat((4 << 20) - 1024)),
        )
        .unwrap();
    assert!(settings.flush_within(FLUSH));
    let before = fs::read(&path).unwrap();
    let list = json!({"schema":1,"profiles":[{"schema":1,"name":"a".repeat(2048)}]}).to_string();
    assert!(apply(
        &settings,
        json!({(PLAN):true,(LIST):""}),
        json!({(PLAN):false,(LIST):list})
    )
    .is_err());
    #[cfg(any(unix, windows))]
    {
        let lease = settings
            .capture_for_migration(std::time::Instant::now() + FLUSH)
            .unwrap();
        assert!(apply(&settings, json!({(PLAN):true}), json!({(PLAN):false})).is_err());
        drop(lease);
    }
    assert_eq!(settings.all_tracked().1, 1);
    assert!(settings.flag(PLAN));
    assert!(settings.flush_within(FLUSH));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[path = "portable_profiles.rs"]
mod portable;
