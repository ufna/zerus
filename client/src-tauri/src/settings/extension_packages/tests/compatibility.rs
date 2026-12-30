use super::*;
use tauri::async_runtime::block_on;

const ACTIVITY: &str = "orbit.groups";
const SLOT: &str = "session.inspector/1";

fn activity(version: &str, minor: u16) -> Preview {
    let mut manifest: Value = serde_json::from_str(GROUPS).unwrap();
    manifest["id"] = json!(ACTIVITY);
    manifest["version"] = json!(version);
    manifest["requires"]["minimum"] = json!([{"slot":SLOT,"minor":minor}]);
    Preview::for_catalog(&manifest.to_string()).unwrap()
}

// A caller can submit a request without going through the preview command.
fn request(item: &Preview, revision: u64, current: Option<&str>) -> Value {
    json!({
        "id":item.manifest.id(), "revision":revision, "digest":item.digest,
        "text":serde_json::to_string(&item.manifest).unwrap(),
        "action":if current.is_some() { "update" } else { "install" },
        "current":current
    })
}

#[test]
fn preview_reports_only_the_mismatch_and_the_writer_enforces_it_independently() {
    let _slot = CATALOG_TEST.lock().unwrap();
    let next = activity("0.2.0", 4);
    let text = serde_json::to_string(&next.manifest).unwrap();
    let failure = block_on(extension_package_preview(text.clone())).unwrap_err();
    assert_eq!(
        json!(failure),
        json!({"slot":SLOT,"required":4,"supported":3})
    );
    let invalid = text.replace("activity.groups.render/1", "activity.breakdown.render/1");
    assert_eq!(
        block_on(extension_package_preview(invalid)).unwrap_err(),
        Error::Expected {
            permissions: vec!["activity.groups.render/1"]
        }
    );

    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    assert_eq!(
        change(&store, request(&next, 0, None)),
        Err(Error::Incompatible)
    );
    assert_eq!(store.read().unwrap().revision, 0);
    let compatible = activity("0.1.0", 2);
    let supported = block_on(extension_package_preview(
        serde_json::to_string(&compatible.manifest).unwrap(),
    ))
    .unwrap();
    assert_eq!(json!(supported), json!(compatible));
    let installed = change(&store, request(&compatible, 0, None)).unwrap();
    assert_eq!(
        change(&store, request(&next, 1, Some(&compatible.digest))),
        Err(Error::Incompatible)
    );
    assert_eq!(json!(store.read().unwrap().project().unwrap()), installed);
}

#[test]
fn signed_and_unsigned_catalogs_project_only_compatible_offers_and_keep_withdrawals() {
    let _slot = CATALOG_TEST.lock().unwrap();
    let supported = Preview::parse(&EXAMPLE.replace(ID, "orbit.fleet-review")).unwrap();
    let next = activity("0.2.0", 4);
    let catalog = Catalog::build(
        "orbit".into(),
        vec![next.clone(), supported.clone()],
        vec![activity("0.1.0", 4)],
    )
    .unwrap();
    let expected = json!({
        "schema":1,"kind":"zerus-extension-catalog","namespace":"orbit",
        "packages":[supported],"withdrawn":catalog.withdrawn,
        "unavailable":[{
            "id":ACTIVITY,"version":"0.2.0","digest":next.digest,
            "slot":SLOT,"required":4,"supported":3
        }]
    });
    let text = String::from_utf8(catalog.canonical_json().unwrap()).unwrap();
    assert_eq!(
        json!(block_on(extension_catalog_preview(text)).unwrap()),
        expected
    );
    let proof = publisher::proof_for(catalog, 9);
    let signed = block_on(extension_signed_catalog_preview(
        proof["text"].as_str().unwrap().into(),
        proof["publicKey"].as_str().unwrap().into(),
    ))
    .unwrap();
    assert_eq!(json!(signed), expected);

    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let mut blocked = request(&next, 0, None);
    blocked["proof"] = proof.clone();
    assert_eq!(change(&store, blocked), Err(Error::Publisher));
    let mut accepted = request(&supported, 0, None);
    accepted["proof"] = proof.clone();
    let state = change(&store, accepted).unwrap();
    assert_eq!(state["packages"][0]["publisherKey"], proof["publicKey"]);
    assert_eq!(state["packages"][0]["digest"], supported.digest);
}

// Model a store written by a more capable host. Adopt the real v1 bytes
// through the same empty-lock migration as the publisher downgrade tests.
fn prior_store(temp: &ProfileDir, now: &Preview, previous: &Preview) -> Packages {
    let mut item = Installed::from(now.clone());
    item.enabled = true;
    item.previous = Some(previous.clone());
    let mut other = Installed::from(Preview::parse(EXAMPLE).unwrap());
    other.enabled = true;
    let bytes = Snapshot {
        incidents: None,
        revision: 7,
        packages: vec![item, other],
    }
    .encode()
    .unwrap();
    let path = temp.path().join("extension-packages-v1.json");
    fsx::write_private_durable(&path, &bytes).unwrap();
    fsx::write_private_durable(&path.with_extension("lock"), &[]).unwrap();
    let store = Packages::new(temp.path(), false);
    assert_eq!(store.read().unwrap().revision, 7);
    assert_eq!(fs::read(path).unwrap(), bytes);
    store
}

fn action(verb: &str, revision: u64, item: &Preview) -> Value {
    json!({"action":verb,"revision":revision,"id":ACTIVITY,"current":item.digest})
}

#[test]
fn downgraded_host_pauses_only_the_unavailable_activity_without_rewriting_consent() {
    let temp = ProfileDir::new();
    let current = activity("0.2.0", 4);
    let previous = activity("0.1.0", 2);
    let store = prior_store(&temp, &current, &previous);
    let path = temp.path().join("extension-packages-v1.json");
    let original = fs::read(&path).unwrap();
    let projected = json!(store.read().unwrap().project().unwrap());
    assert_eq!(projected["revision"], 7);
    let item = &projected["packages"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(
        item["incompatible"],
        json!({
            "slot":SLOT,"required":4,"supported":3,"wasEnabled":true
        })
    );
    assert_eq!(item["previous"], json!(previous));
    assert!(item.get("rollbackIncompatible").is_none());
    assert_eq!(projected["packages"][1]["enabled"], true);
    assert_eq!(
        change(&store, action("enable", 7, &current)),
        Err(Error::Incompatible)
    );
    let reopened = Packages::new(temp.path(), false);
    let raw = reopened.read().unwrap();
    assert!(raw.packages[0].enabled);
    assert_eq!(json!(raw.project().unwrap()), projected);
    assert_eq!(fs::read(&path).unwrap(), original);

    change(&reopened, action("disable", 7, &current)).unwrap();
    let disabled = json!(store.read().unwrap().project().unwrap());
    assert_eq!(disabled["packages"][0]["incompatible"]["wasEnabled"], false);
    assert_eq!(
        change(&store, action("enable", 8, &current)),
        Err(Error::Incompatible)
    );
    let restored = change(&store, action("rollback", 8, &current)).unwrap();
    assert_eq!(restored["packages"][0]["digest"], previous.digest);
    assert_eq!(restored["packages"][0]["enabled"], false);
    let enabled = change(&store, action("enable", 9, &previous)).unwrap();
    assert_eq!(enabled["packages"][0]["enabled"], true);
    assert_eq!(json!(reopened.read().unwrap().project().unwrap()), enabled);
}

#[test]
fn unsupported_rollback_copy_cannot_replace_the_active_supported_package() {
    let temp = ProfileDir::new();
    let current = activity("0.2.0", 2);
    let previous = activity("0.1.0", 4);
    let store = prior_store(&temp, &current, &previous);
    let projected = json!(store.read().unwrap().project().unwrap());
    let item = &projected["packages"][0];
    assert_eq!(item["enabled"], true);
    assert!(item.get("incompatible").is_none());
    assert_eq!(
        item["rollbackIncompatible"],
        json!({"slot":SLOT,"required":4,"supported":3})
    );
    assert_eq!(
        change(&store, action("rollback", 7, &current)),
        Err(Error::Incompatible)
    );
    assert_eq!(json!(store.read().unwrap().project().unwrap()), projected);
    let removed = change(&store, action("remove", 7, &current)).unwrap();
    assert_eq!(removed["packages"], json!([projected["packages"][1]]));
}
