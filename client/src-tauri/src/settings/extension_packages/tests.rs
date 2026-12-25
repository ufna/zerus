use super::*;
use serde_json::{json, Value};
use std::fs;
use tempfile::TempDir;
use zerus_client_core::fsx;

const EXAMPLE: &str = include_str!("../../../../src/extensions/examples/fleet-review.json");
const ID: &str = "studio.fleet-review";

fn sample() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn package(text: &str, revision: u64, current: Option<&str>) -> Value {
    let candidate = Preview::parse(text).unwrap();
    let mut request = json!({
        "action": "install", "id": candidate.manifest.id, "revision": revision,
        "digest": candidate.digest, "text": text
    });
    if let Some(current) = current {
        request["action"] = json!("update");
        request["current"] = json!(current);
    }
    request
}

fn control(action: &str, revision: u64, current: &str) -> Value {
    json!({"action":action,"id":ID,"revision":revision,"current":current})
}

fn change(store: &Packages, request: Value) -> Result<Value> {
    let result = json!(store.change(serde_json::from_value(request).unwrap())?);
    assert_eq!(json!(store.read().unwrap()), result);
    Ok(result)
}

#[test]
fn shared_example_and_canonical_digest() {
    let package = Preview::parse(EXAMPLE).unwrap();
    assert_eq!(json!(package.manifest), sample());
    assert_eq!(
        package.digest,
        "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d"
    );
    assert_eq!(
        Preview::parse(&sample().to_string()).unwrap().digest,
        package.digest
    );
    let at_cap = format!("{EXAMPLE}{}", " ".repeat(LIMIT - EXAMPLE.len()));
    assert_eq!(Preview::parse(&at_cap).unwrap().digest, package.digest);
    assert_eq!(Preview::parse(&(at_cap + " ")).unwrap_err(), Error::Limit);
    let mut one = sample();
    one["contributes"].as_array_mut().unwrap().pop();
    one["permissions"].as_array_mut().unwrap().pop();
    one["requires"]["features"].as_array_mut().unwrap().pop();
    Preview::parse(&one.to_string()).unwrap();
}

#[test]
fn strict_json_shapes_and_duplicate_keys_at_every_level() {
    for text in [
        EXAMPLE.replace("\"schema\":", "\"schema\":1, \"schema\":"),
        EXAMPLE.replace("\"extensions\":", r#""\u0065xtensions":1, "extensions":"#),
        EXAMPLE.replace("\"scope\":", "\"scope\":\"selection\", \"scope\":"),
        EXAMPLE.replace("\"schema\":", "\"script\":\"run()\", \"schema\":"),
        EXAMPLE.replace(
            "\"extensions\":",
            "\"url\":\"https://example.test/\", \"extensions\":",
        ),
        EXAMPLE.replace("\"scope\":", "\"label\":\"<html>\", \"scope\":"),
        EXAMPLE.replace("\"query\":", "\"path\":\"../secrets\", \"query\":"),
        format!("{EXAMPLE}{{}}"),
    ] {
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
    let mut positional = sample();
    positional["requires"] = json!([1, sample()["requires"]["features"]]);
    assert_eq!(
        Preview::parse(&positional.to_string()).unwrap_err(),
        Error::Invalid
    );
}

#[test]
fn capability_set_is_derived_exactly_from_the_ordered_metrics() {
    let mut extra = sample()["contributes"].clone();
    extra[1] = extra[0].clone();
    let mut too_many = extra.clone();
    too_many.as_array_mut().unwrap().resize(5, extra[0].clone());
    for (field, replacement, expected) in [
        ("/schema", json!(2), Error::Incompatible),
        ("/requires/extensions", json!(0), Error::Incompatible),
        (
            "/requires/features/1",
            json!("overview.offline/1"),
            Error::Incompatible,
        ),
        ("/requires/features", json!([]), Error::Incompatible),
        ("/contributes/0/id", json!("unavailable"), Error::Invalid),
        ("/contributes/0/id", json!("../folder"), Error::Invalid),
        (
            "/contributes/0/query",
            json!("overview.offline/1"),
            Error::Invalid,
        ),
        (
            "/contributes/0/query",
            json!("file:///keys"),
            Error::Incompatible,
        ),
        (
            "/contributes/0/slot",
            json!("overview.metric/2"),
            Error::Incompatible,
        ),
        ("/contributes/0/scope", json!("fleet"), Error::Incompatible),
        ("/contributes", too_many, Error::Limit),
        ("/contributes", json!([]), Error::Invalid),
        (
            "/permissions/1",
            json!("overview.attention.read/1"),
            Error::Permissions,
        ),
        ("/permissions", json!([]), Error::Permissions),
        (
            "/permissions/2",
            json!("commands.run/1"),
            Error::Permissions,
        ),
    ] {
        let mut candidate = sample();
        if field == "/permissions/2" {
            candidate["permissions"]
                .as_array_mut()
                .unwrap()
                .push(replacement);
        } else {
            *candidate.pointer_mut(field).unwrap() = replacement;
        }
        assert_eq!(
            Preview::parse(&candidate.to_string()).unwrap_err(),
            expected,
            "{field}"
        );
    }
}

#[test]
fn strict_names_and_numeric_versions() {
    for id in [
        "name",
        ".name",
        "a..b",
        "0a.bar",
        "a.b-",
        "a.B",
        "a.b c",
        "a.b/../c",
        "a.b\n",
        "a.b:script",
        "a.è",
        &format!("a.{}", "b".repeat(41)),
    ] {
        assert_eq!(
            Preview::parse(&EXAMPLE.replace(ID, id)).unwrap_err(),
            Error::Invalid
        );
    }
    for version in [
        "1",
        "1.2",
        "1.2.3.4",
        "1.0.0-beta",
        "01.2.3",
        "+1.2.3",
        "1..3",
        "1.0.0 ",
        "4294967296.0.0",
    ] {
        assert_eq!(
            Preview::parse(&EXAMPLE.replace("0.1.0", version)).unwrap_err(),
            Error::Version
        );
    }
}

#[test]
fn lifecycle_is_explicit_pinned_and_durable_with_only_one_rollback() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    assert_eq!(
        json!(store.read().unwrap()),
        json!({"revision":0,"packages":[]})
    );
    let original = Preview::parse(EXAMPLE).unwrap().digest;
    let installed = change(&store, package(EXAMPLE, 0, None)).unwrap();
    assert_eq!(
        installed,
        json!({"revision":1,"packages":[{
            "source":"local", "manifest":sample(),"digest":original,"enabled":false,"previous":null
        }]})
    );
    let enabled = change(&store, control("enable", 1, &original)).unwrap();
    assert_eq!(enabled["packages"][0]["enabled"], true);
    assert_eq!(
        change(&store, control("disable", 1, &original)),
        Err(Error::Stale)
    );
    assert_eq!(
        change(&store, control("disable", 2, "wrong")),
        Err(Error::Stale)
    );
    assert_eq!(change(&store, package(EXAMPLE, 2, None)), Err(Error::Stale));
    assert_eq!(
        change(&store, package(EXAMPLE, 2, Some(&original))),
        Err(Error::Version)
    );
    let first = EXAMPLE.replace("0.1.0", "0.9.9");
    let second = EXAMPLE.replace("0.1.0", "0.10.0");
    let mut swapped = package(&first, 2, Some(&original));
    swapped["text"] = json!(second);
    assert_eq!(change(&store, swapped), Err(Error::Stale));
    let mut other = package(&first, 2, Some(&original));
    other["id"] = json!("someone.else");
    assert_eq!(change(&store, other), Err(Error::Stale));
    assert_eq!(
        change(&store, package(&first, 2, Some("wrong"))),
        Err(Error::Stale)
    );
    assert_eq!(json!(store.read().unwrap()), enabled);
    let updated = change(&store, package(&first, 2, Some(&original))).unwrap();
    assert_eq!(updated["packages"][0]["enabled"], false);
    assert_eq!(updated["packages"][0]["previous"]["digest"], original);
    let current = Preview::parse(&first).unwrap().digest;
    assert_eq!(
        change(&store, package(EXAMPLE, 3, Some(&current))),
        Err(Error::Version)
    );
    let updated = change(&store, package(&second, 3, Some(&current))).unwrap();
    assert_eq!(updated["packages"][0]["previous"]["digest"], current);
    let newer = Preview::parse(&second).unwrap().digest;
    let reopened = Packages::new(temp.path(), false);
    change(&reopened, control("enable", 4, &newer)).unwrap();
    let rolled = change(&reopened, control("rollback", 5, &newer)).unwrap();
    assert_eq!(rolled["packages"][0]["digest"], current);
    assert_eq!(rolled["packages"][0]["enabled"], false);
    assert_eq!(rolled["packages"][0]["previous"], Value::Null);
    assert_eq!(
        change(&store, control("rollback", 6, &current)),
        Err(Error::Stale)
    );
    change(&store, control("enable", 6, &current)).unwrap();
    change(&store, control("disable", 7, &current)).unwrap();
    let removed = change(&store, control("remove", 8, &current)).unwrap();
    assert_eq!(removed, json!({"revision":9,"packages":[]}));
    assert_eq!(change(&store, package(EXAMPLE, 0, None)), Err(Error::Stale));
    assert_eq!(Packages::new(temp.path(), true).read().unwrap().revision, 0);
}

#[test]
fn four_metrics_and_sixteen_packages_with_rollback_fit_the_disk_bound() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let mut full = sample();
    for metric in ["active", "all"] {
        let query = format!("overview.{metric}/1");
        full["contributes"].as_array_mut().unwrap().push(json!({
            "slot":"overview.metric/1","query":query,"scope":"selection","id":metric
        }));
        full["requires"]["features"]
            .as_array_mut()
            .unwrap()
            .push(json!(query));
        full["permissions"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("overview.{metric}.read/1")));
    }
    for (i, item) in full["contributes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        item["id"] = json!(format!("{}{i}", "x".repeat(39)));
    }
    for i in 0..MAX_PACKAGES as u64 {
        full["id"] = json!(format!(
            "{}.{}.ext{:011}",
            "a".repeat(40),
            "b".repeat(40),
            i
        ));
        full["version"] = json!("4294967295.4294967295.4294967294");
        let text = full.to_string();
        let package_digest = Preview::parse(&text).unwrap().digest;
        change(&store, package(&text, 2 * i, None)).unwrap();
        full["version"] = json!("4294967295.4294967295.4294967295");
        change(
            &store,
            package(&full.to_string(), 2 * i + 1, Some(&package_digest)),
        )
        .unwrap();
    }
    assert_eq!(
        change(&store, package(EXAMPLE, 32, None)),
        Err(Error::Limit)
    );
    assert_eq!(store.read().unwrap().packages.len(), MAX_PACKAGES);
}

#[test]
fn tampering_or_corruption_never_publishes_or_overwrites_a_partial_store() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    let path = temp.path().join("extension-packages-v1.json");
    let original = fs::read_to_string(&path).unwrap();
    let mut checksummed = store.read().unwrap();
    checksummed.packages[0].digest = "0".repeat(64);
    let invalid = json!({
        "schema":1,
        "snapshot":checksummed,
        "checksum":manifest::digest(&serde_json::to_vec(&checksummed).unwrap())
    });
    for content in [
        original.replace("\"enabled\":false", "\"enabled\":true"),
        original.replace("\"revision\":1", "\"revision\":2"),
        original.replace("\"source\":\"local\"", "\"source\":\"other\""),
        original.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
        invalid.to_string(),
        "{".to_owned(),
        "x".repeat(LIMIT + 1),
    ] {
        fsx::write_private_durable(&path, content.as_bytes()).unwrap();
        assert_eq!(store.read().unwrap_err(), Error::Storage);
        assert_eq!(
            change(&store, package(EXAMPLE, 0, None)),
            Err(Error::Storage)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }
}

#[test]
fn stale_install_text_unknown_mutation_fields_and_concurrent_writers_are_refused() {
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let mut wrong = package(EXAMPLE, 0, None);
    wrong["digest"] = json!("0".repeat(64));
    assert_eq!(change(&store, wrong), Err(Error::Stale));
    let mut extra = package(EXAMPLE, 0, None);
    extra["path"] = json!("/tmp/untrusted");
    assert!(serde_json::from_value::<Change>(extra).is_err());
    let both = std::sync::Barrier::new(2);
    let winners = std::thread::scope(|scope| {
        let run = |text: String| {
            let request = serde_json::from_value(package(&text, 0, None)).unwrap();
            let other = Packages::new(temp.path(), false);
            both.wait();
            match other.change(request) {
                Ok(_) => 1,
                Err(Error::Storage | Error::Stale) => 0,
                Err(error) => panic!("unexpected write failure {error:?}"),
            }
        };
        let one = scope.spawn(move || run(EXAMPLE.to_owned()));
        let two = scope.spawn(move || run(EXAMPLE.replace(ID, "studio.second")));
        one.join().unwrap() + two.join().unwrap()
    });
    assert_eq!(winners, 1);
    assert_eq!(store.read().unwrap().revision, 1);
}

#[cfg(unix)]
#[test]
fn linked_or_public_store_and_linked_lock_are_refused() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = TempDir::new().unwrap();
    let store = Packages::new(temp.path(), false);
    let path = temp.path().join("extension-packages-v1.json");
    let lock = path.with_extension("lock");
    let other = temp.path().join("other");
    fsx::write_private_durable(&other, b"").unwrap();
    symlink(&other, &lock).unwrap();
    assert_eq!(
        change(&store, package(EXAMPLE, 0, None)),
        Err(Error::Storage)
    );
    fs::remove_file(lock).unwrap();
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    fs::rename(&path, &other).unwrap();
    symlink(&other, &path).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
    fs::remove_file(&path).unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
    fs::remove_file(&other).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
    fs::remove_file(&path).unwrap();
    let fifo = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(store.read().unwrap_err(), Error::Storage);
}
