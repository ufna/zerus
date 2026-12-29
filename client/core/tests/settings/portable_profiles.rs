use super::*;

fn linked_profile() -> Value {
    json!({
        "schema":2, "name":"Review", "extensions":{"session.plan":true},
        "launchers":{"codex":true}, "options":{"machineCards":2,"tokenShortcut":true},
        "launcherOrder":null, "planOrder":["main","agents"],
        "overview":{"order":["metrics"],"wide":{"metrics":true},"hidden":{"metrics":false}},
        "packages":[{"id":"studio.groups","version":"0.1.0","digest":"a1".repeat(32),
            "permissions":["activity.groups.render/1"]}]
    })
}

fn library(profile: &Value) -> String {
    json!({"schema":profile["schema"], "profiles":[profile]}).to_string()
}

#[test]
fn widget_profile_exports_only_the_matching_reviewed_grant() {
    let scratch = Scratch::new("widget-profile");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    let mut profile = linked_profile();
    profile["packages"][0]["permissions"] = json!(["activity.counts.render/1"]);
    let next = json!({(LIST):"", (LINKED):library(&profile)});
    assert!(apply(&settings, json!({(LIST):"", (LINKED):""}), next).is_ok());
    assert!(settings
        .extension_profile_for_export(&profile.to_string())
        .is_some());
    profile["packages"][0]["permissions"] = json!(["activity.groups.render/1"]);
    assert!(settings
        .extension_profile_for_export(&profile.to_string())
        .is_none());
}

#[test]
fn schema_selects_one_exact_library_and_both_guard_the_review() {
    let scratch = Scratch::new("profile-libraries");
    let path = scratch.0.join("settings.json");
    let settings = Settings::open(path.clone(), None);
    let old = json!({"schema":1,"name":"Review","extensions":{"session.plan":true}});
    let linked = linked_profile();
    let list = library(&old);
    let references = library(&linked);
    assert_eq!(
        apply(&settings, json!({(LIST):""}), json!({(LIST):list})),
        Ok(1)
    );
    assert!(settings
        .extension_profile_for_export(&linked.to_string())
        .is_none());
    let guard = json!({(LIST):list, (LINKED):""});
    let next = json!({(LIST):list, (LINKED):references});
    assert_eq!(apply(&settings, guard.clone(), next.clone()), Ok(2));
    assert!(apply(&settings, guard, json!({(LIST):"", (LINKED):""})).is_err());
    assert!(settings.flush_within(FLUSH));
    drop(settings);
    let settings = Settings::open(path, None);
    for selected in [&old, &linked] {
        let bytes = settings
            .extension_profile_for_export(&selected.to_string())
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), *selected);
    }
    let mut changed = linked;
    changed["packages"][0]["version"] = json!("0.2.0");
    assert!(settings
        .extension_profile_for_export(&changed.to_string())
        .is_none());
    assert!(apply(
        &settings,
        next.clone(),
        json!({(LIST):references,(LINKED):list})
    )
    .is_err());
    assert_eq!(
        apply(&settings, next, json!({(LIST):list, (LINKED):""})),
        Ok(1)
    );
    assert_eq!(settings.text(LIST), list);
    assert!(settings.flush_within(FLUSH));
}

#[test]
fn team_phase_reference_round_trips_only_the_render_grant() {
    let scratch = Scratch::new("profile-phase");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    let mut profile = linked_profile();
    profile["packages"][0] = json!({
        "id":"ember.phase-progress", "version":"1.0.0", "digest":"a1".repeat(32),
        "permissions":["teams.progress.render/1"]
    });
    let accepted = json!({ (LINKED): library(&profile) });
    assert!(apply(&settings, json!({ (LINKED):"" }), accepted.clone()).is_ok());
    let bytes = settings
        .extension_profile_for_export(&profile.to_string())
        .unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), profile);
    profile["packages"][0]["permissions"] = json!(["teams.tasks.read/1"]);
    assert!(apply(&settings, accepted, json!({ (LINKED):library(&profile) })).is_err());
    assert!(settings.flush_within(FLUSH));
}

#[test]
fn invalid_references_never_change_a_preference_or_become_exportable() {
    let scratch = Scratch::new("profile-bad-ref");
    let path = scratch.0.join("settings.json");
    let settings = Settings::open(path.clone(), None);
    let reject = |list: String| {
        assert!(apply(
            &settings,
            json!({(PLAN):true,(LINKED):""}),
            json!({(PLAN):false,(LINKED):list})
        )
        .is_err());
    };
    let single = linked_profile();
    for (field, invalid) in [
        ("id", json!("name")),
        ("id", json!("Example.group")),
        ("id", json!("a.example-")),
        ("id", json!(format!("a.{}", "b".repeat(41)))),
        ("version", json!("1.0")),
        ("version", json!("1.00.0")),
        ("version", json!("+1.0.0")),
        ("version", json!("4294967296.0.0")),
        ("digest", json!("a".repeat(63))),
        ("digest", json!("A".repeat(64))),
        ("digest", json!("g".repeat(64))),
        ("permissions", json!([])),
        ("permissions", json!(["session.messages.read/1"])),
        (
            "permissions",
            json!(["activity.groups.render/1", "activity.groups.render/1"]),
        ),
        (
            "permissions",
            json!([
                "overview.attention.read/1",
                "overview.active.read/1",
                "overview.all.read/1",
                "overview.offline.read/1",
                "session.progress.render/1"
            ]),
        ),
        ("manifest", json!({"schema":1})),
        ("enabled", json!(true)),
    ] {
        let mut bad = single.clone();
        bad["packages"][0][field] = invalid;
        reject(library(&bad));
    }
    reject(json!({"schema":2,"profiles":[{"schema":1}]}).to_string());
    reject(json!({"schema":2,"profiles":[single,single]}).to_string());
    reject(library(&single).replace("\"version\":", "\"version\":\"1.0.0\",\"version\":"));
    let mut bad = single.clone();
    bad["packages"] = json!([]);
    reject(library(&bad));
    bad["packages"] = json!([single["packages"][0], single["packages"][0]]);
    reject(library(&bad));
    assert_eq!(settings.all_tracked().1, 0);
    assert!(settings.flag(PLAN));
    assert!(!path.exists());
    drop(settings);

    // A malformed list brought in from disk cannot bypass export checks.
    fs::write(
        &path,
        json!({"version":1,"values":{(LINKED):library(&bad)}}).to_string(),
    )
    .unwrap();
    assert!(Settings::open(path, None)
        .extension_profile_for_export(&bad.to_string())
        .is_none());
}

#[test]
fn maximum_library_preserves_references_but_rejects_overflow() {
    let scratch = Scratch::new("profile-library-cap");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    let mut profile = linked_profile();
    let packages: Vec<_> = (0..17)
        .map(|i| {
            json!({
                "id":format!("studio.example-{i}"), "version":"4294967295.4294967295.4294967295",
                "digest":"af".repeat(32), "permissions":["overview.attention.read/1",
                    "overview.active.read/1","overview.all.read/1","overview.offline.read/1"]
            })
        })
        .collect();
    profile["packages"] = json!(&packages[..16]);
    let profiles: Vec<_> = (0..13)
        .map(|i| {
            let mut named = profile.clone();
            named["name"] = json!(format!("Profile {i}"));
            named
        })
        .collect();
    let list = json!({"schema":2,"profiles":&profiles[..12]}).to_string();
    let current = json!({(LINKED): list});
    assert_eq!(
        apply(&settings, json!({(LINKED):""}), current.clone()),
        Ok(1)
    );
    assert!(settings
        .extension_profile_for_export(&profiles[11].to_string())
        .is_some());
    profile["packages"] = json!(packages);
    for over in [
        json!({"schema":2,"profiles":profiles}).to_string(),
        library(&profile),
        format!("{list}{}", " ".repeat((128 << 10) - list.len() + 1)),
    ] {
        assert!(apply(&settings, current.clone(), json!({(LINKED):over})).is_err());
    }
    assert_eq!(settings.text(LINKED), list);
    assert!(settings.flush_within(FLUSH));
}

#[test]
fn profile_export_limits_include_pretty_printing_and_the_final_newline() {
    let scratch = Scratch::new("profile-export-limit");
    let settings = Settings::open(scratch.0.join("settings.json"), None);
    for (key, mut profile, max) in [
        (
            LIST,
            json!({"name":"Example","schema":1,"extensions":{}}),
            8192,
        ),
        (LINKED, linked_profile(), 16384),
    ] {
        profile["extensions"] = json!({"":true});
        let len = max - serde_json::to_vec_pretty(&profile).unwrap().len() - 1;
        profile["extensions"] = json!({("a".repeat(len)):true});
        let accepted = json!({(key):library(&profile)});
        apply(&settings, json!({(key):""}), accepted.clone()).unwrap();
        let bytes = settings
            .extension_profile_for_export(&profile.to_string())
            .unwrap();
        assert_eq!(bytes.len(), max);
        assert_eq!(bytes.last(), Some(&b'\n'));
        let padded = profile.to_string() + &" ".repeat(max);
        assert!(settings.extension_profile_for_export(&padded).is_none());
        profile["extensions"] = json!({("a".repeat(len + 1)):true});
        apply(&settings, accepted, json!({(key):library(&profile)})).unwrap();
        assert!(profile.to_string().len() <= max);
        assert!(settings
            .extension_profile_for_export(&profile.to_string())
            .is_none());
    }
    assert!(settings.flush_within(FLUSH));
}
