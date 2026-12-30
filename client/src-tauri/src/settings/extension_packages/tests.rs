mod compatibility;
mod operations;
mod publisher;

use super::*;
use serde_json::{json, Value};
use std::fs;
use tempfile::TempDir;
use zerus_client_core::fsx;

pub(super) struct ProfileDir {
    _home: TempDir,
    path: std::path::PathBuf,
}

impl ProfileDir {
    pub(super) fn new() -> Self {
        let home = TempDir::new().unwrap();
        // SQLite NOFOLLOW also checks temporary directory aliases on Darwin.
        #[cfg(not(windows))]
        let path = home.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        // An elevated runner may give the TempDir to Administrators. Let the
        // client create the profile with the user's SID and protected DACL.
        #[cfg(windows)]
        let path = {
            let path = home.path().join("profile");
            fsx::ensure_private_dir(&path).unwrap();
            path
        };
        Self { _home: home, path }
    }

    pub(super) fn path(&self) -> &std::path::Path {
        &self.path
    }
}

const EXAMPLE: &str = include_str!("../../../../src/extensions/examples/fleet-review.json");
const GROUPS: &str = include_str!("../../../../src/extensions/examples/activity-groups.json");
const ID: &str = "studio.fleet-review";

// Catalog tests share one worker slot. The three kit export tests can
// occupy the other three concurrently and the production pool never queues.
static CATALOG_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sample() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn package(text: &str, revision: u64, current: Option<&str>) -> Value {
    let candidate = Preview::parse(text).unwrap();
    let mut request = json!({
        "action": "install", "id": candidate.manifest.id(), "revision": revision,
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
fn readers_of_one_profile_can_overlap_a_package_change() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    let digest = Preview::parse(EXAMPLE).unwrap().digest;
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            let client = store.clone();
            let start = &start;
            scope.spawn(move || {
                start.wait();
                for _ in 0..16 {
                    let view = client.read().unwrap();
                    assert!(matches!(view.revision, 1 | 2));
                    assert_eq!(view.packages[0].enabled, view.revision == 2);
                }
            });
        }
        start.wait();
        change(&store, control("enable", 1, &digest)).unwrap();
    });
    assert_eq!(store.read().unwrap().revision, 2);
}

#[test]
fn lifecycle_is_explicit_pinned_and_durable_with_only_one_rollback() {
    let temp = ProfileDir::new();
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
fn catalog_withdrawal_keeps_the_installed_copy_until_explicit_disable_and_rollback() {
    let _slot = CATALOG_TEST.lock().unwrap();
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let text = EXAMPLE.replace(ID, "orbit.fleet-review");
    let first = Preview::parse(&text).unwrap();
    let second = Preview::parse(&text.replace("0.1.0", "0.2.0")).unwrap();
    let inspect = |listed, withdrawn| {
        let catalog = Catalog::build("orbit".into(), listed, withdrawn).unwrap();
        let bytes = catalog.canonical_json().unwrap();
        tauri::async_runtime::block_on(extension_catalog_preview(String::from_utf8(bytes).unwrap()))
            .unwrap()
    };
    let apply = |catalog: &CatalogView, revision, current: Option<&str>| {
        let item = &catalog.packages[0];
        let mut input = package(
            &serde_json::to_string(&item.manifest).unwrap(),
            revision,
            current,
        );
        input["digest"] = json!(item.digest);
        change(&store, input)
    };
    let control = |action: &str, revision: u64, item: &Preview| {
        change(&store, json!({"action":action,"revision":revision,"id":item.manifest.id(),"current":item.digest})).unwrap()
    };

    let initial = inspect(vec![first.clone()], vec![]);
    assert_eq!(store.read().unwrap().revision, 0);
    let installed = apply(&initial, 0, None).unwrap();
    assert_eq!(installed["packages"][0]["enabled"], false);
    control("enable", 1, &first);
    let release = inspect(vec![second.clone()], vec![]);
    let updated = apply(&release, 2, Some(&first.digest)).unwrap();
    assert_eq!(updated["packages"][0]["previous"]["digest"], first.digest);
    assert_eq!(updated["packages"][0]["enabled"], false);
    let active = control("enable", 3, &second);

    let withdrawn = inspect(vec![first.clone()], vec![second.clone()]);
    assert_eq!(withdrawn.withdrawn[0].digest, second.digest);
    assert_eq!(json!(store.read().unwrap()), active);
    assert_eq!(
        apply(&withdrawn, 4, Some(&second.digest)),
        Err(Error::Version)
    );
    let disabled = control("disable", 4, &second);
    assert_eq!(disabled["packages"][0]["enabled"], false);
    let restored = control("rollback", 5, &second);
    assert_eq!(restored["packages"][0]["digest"], first.digest);
    assert_eq!(restored["packages"][0]["enabled"], false);
    assert_eq!(restored["packages"][0]["previous"], Value::Null);
}

#[test]
fn four_metrics_and_sixteen_packages_with_rollback_fit_the_disk_bound() {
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
    assert!(full_store_size(full) <= LIMIT);
}

#[test]
fn four_groups_with_all_kinds_and_mixed_slots_fit_the_same_disk_bound() {
    let mut full: Value = serde_json::from_str(GROUPS).unwrap();
    let groups: Vec<_> = zerus_extension_contract::ACTIVITY_KINDS
        .chunks(4)
        .enumerate()
        .map(|(i, kinds)| json!({"id":format!("{}{i}", "g".repeat(39)), "kinds":kinds}))
        .collect();
    full["contributes"][0]["rules"] = json!({"display":"counts","groups":groups});
    let background: Value = serde_json::from_str(include_str!(
        "../../../../src/extensions/examples/background.json"
    ))
    .unwrap();
    let activity: Value = serde_json::from_str(include_str!(
        "../../../../src/extensions/examples/activity.json"
    ))
    .unwrap();
    full["contributes"] = json!([
        full["contributes"][0],
        background["contributes"][0],
        background["contributes"][1],
        activity["contributes"][0]
    ]);
    full["requires"]["features"] = json!([
        "session.inspector/1",
        "overview.metric/1",
        "sessions.view/1",
        "activity.groups/1",
        "overview.attention/1",
        "sessions.background/1",
        "activity.breakdown/1"
    ]);
    full["permissions"] = json!([
        "activity.groups.render/1",
        "overview.attention.read/1",
        "sessions.view.render/1",
        "activity.breakdown.render/1"
    ]);
    assert!(full_store_size(full) <= LIMIT);
}

#[test]
fn sixteen_mixed_workflows_fit_with_both_versions_and_publisher_metadata() {
    let mut full: Value = serde_json::from_str(include_str!(
        "../../../../../crates/extension-contract/examples/workflow.json"
    ))
    .unwrap();
    let stages: Vec<_> = (0..12)
        .map(|i| {
            let label = format!("s{i:039}");
            json!({"id":label,"onReturn":label})
        })
        .collect();
    full["contributes"][0]["workflow"]["stages"] = json!(stages);
    let mut groups: Value = serde_json::from_str(GROUPS).unwrap();
    let labels: Vec<_> = zerus_extension_contract::ACTIVITY_KINDS
        .chunks(4)
        .enumerate()
        .map(|(i, kinds)| json!({"id":format!("g{i:039}"),"kinds":kinds}))
        .collect();
    groups["contributes"][0]["rules"] = json!({"display":"counts","groups":labels});
    let phase: Value = serde_json::from_str(include_str!(
        "../../../../../crates/extension-contract/examples/phase-progress.json"
    ))
    .unwrap();
    full["contributes"] = json!([
        full["contributes"][0],
        full["contributes"][1],
        groups["contributes"][0],
        phase["contributes"][0]
    ]);
    full["requires"]["features"] = json!([
        "workspace.page/1",
        "session.tab/1",
        "session.inspector/1",
        "teams.phase/1",
        "board.tasks/1",
        "board.assigned/1",
        "activity.groups/1",
        "teams.progress/1"
    ]);
    full["permissions"] = json!([
        "board.tasks.render/1",
        "board.assigned.render/1",
        "activity.groups.render/1",
        "teams.progress.render/1"
    ]);
    full["requires"]["minimum"] = json!([
        {"slot":"workspace.page/1","minor":1},{"slot":"session.inspector/1","minor":3}
    ]);
    let bytes = full_store_size(full);
    assert!(
        bytes > LIMIT && bytes <= 128 * 1024,
        "encoded {bytes} bytes"
    );
}

#[test]
fn independent_session_widgets_round_trip_and_fit_with_rollback() {
    const FIRST: &str =
        include_str!("../../../../src/extensions/examples/tool-outcomes-widget.json");
    const SECOND: &str =
        include_str!("../../../../src/extensions/examples/message-mix-widget.json");
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let mut revision = 0;
    for text in [FIRST, SECOND] {
        let install = package(text, revision, None);
        let enable = json!({
            "action":"enable", "revision":revision + 1,
            "id":install["id"], "current":install["digest"]
        });
        let saved = change(&store, install).unwrap();
        assert_eq!(saved["packages"][revision as usize / 2]["enabled"], false);
        change(&store, enable).unwrap();
        revision += 2;
    }
    let reloaded = Packages::new(temp.path(), false).read().unwrap();
    assert_eq!(reloaded.packages.len(), 2);
    assert!(reloaded.packages.iter().all(|p| p.enabled));
    let mut full: Value = serde_json::from_str(FIRST).unwrap();
    let views: Vec<_> = (0..4)
        .map(|i| {
            let rows: Vec<_> = (0..4)
                .map(|j| {
                    json!({
                        "label": format!("{j}{}", "🌙".repeat(63)),
                        "count": ["PostToolUseFailure"],
                        "of": ["PostToolUse", "PostToolUseFailure"]
                    })
                })
                .collect();
            json!({"name":format!("View {i}"), "rows":rows})
        })
        .collect();
    full["contributes"][0]["widget"]["views"] = json!(views);
    assert!(full_store_size(full) > 2 * LIMIT);
}

fn full_store_size(mut full: Value) -> usize {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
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
    let mut snapshot = store.read().unwrap();
    assert_eq!(snapshot.packages.len(), MAX_PACKAGES);
    for package in &mut snapshot.packages {
        package.publisher_key = Some("a".repeat(64));
        package.publisher_sequence = Some(u32::MAX);
    }
    snapshot.encode().unwrap().len()
}

#[test]
fn tampering_or_corruption_never_publishes_or_overwrites_a_partial_store() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    let path = temp.path().join("extension-packages-v1.json");
    let original = fs::read_to_string(&path).unwrap();
    let mut checksummed = store.read().unwrap();
    checksummed.packages[0].digest = "0".repeat(64);
    let invalid = json!({
        "schema":1,
        "snapshot":checksummed,
        "checksum":storage::checksum(&serde_json::to_vec(&checksummed).unwrap())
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
fn fresh_reads_and_rejected_changes_leave_no_evidence_but_an_orphan_lock_blocks_reset() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    assert_eq!(store.read().unwrap().revision, 0);
    assert_eq!(change(&store, package(EXAMPLE, 1, None)), Err(Error::Stale));
    assert_eq!(
        change(&store, control("remove", 0, "missing")),
        Err(Error::Stale)
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);

    let lock = temp.path().join("extension-packages-v1.lock");
    fsx::write_private_durable(&lock, &[]).unwrap();
    assert_eq!(store.read().unwrap_err(), Error::Storage);
    assert_eq!(
        change(&store, package(EXAMPLE, 0, None)),
        Err(Error::Storage)
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    assert_eq!(fs::metadata(lock).unwrap().len(), 0);
}

#[test]
fn a_partial_restore_cannot_replace_the_latest_numbered_store_or_restart_it() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let path = temp.path().join("extension-packages-v1.json");
    let lock = path.with_extension("lock");
    let checkpoint = path.with_extension("checkpoint");
    let read = |file: &std::path::Path| fs::read(file).unwrap();
    let replace =
        |file: &std::path::Path, bytes: &[u8]| fsx::write_private_durable(file, bytes).unwrap();
    let refuse = || {
        let reopened = Packages::new(temp.path(), false);
        assert_eq!(reopened.read().unwrap_err(), Error::Storage);
        assert_eq!(
            change(&reopened, package(EXAMPLE, 0, None)),
            Err(Error::Storage)
        );
    };
    let installed = change(&store, package(EXAMPLE, 0, None)).unwrap();
    let old = read(&path);
    let old_checkpoint = read(&checkpoint);
    let old_lock = read(&lock);
    let digest = installed["packages"][0]["digest"].as_str().unwrap();
    let removed = change(&store, control("remove", 1, digest)).unwrap();
    let current = read(&path);
    let sealed = read(&checkpoint);
    let anchor = read(&lock);
    for file in [&path, &checkpoint, &lock] {
        let bytes = read(file);
        fs::remove_file(file).unwrap();
        refuse();
        assert!(!file.exists());
        replace(file, &bytes);
        assert_eq!(json!(store.read().unwrap()), removed);
    }

    replace(&path, &old);
    refuse();
    replace(&checkpoint, &old_checkpoint);
    refuse(); // Even both old files disagree with the latest lock.
    replace(&path, &current);
    refuse();
    replace(&checkpoint, &sealed);
    for bytes in [&old_lock[..], &[], &[0; 33]] {
        replace(&lock, bytes);
        refuse();
    }
    replace(&lock, &anchor);
    for bytes in [&b"{"[..], &[], &[0; 513]] {
        replace(&checkpoint, bytes);
        refuse();
        assert_eq!(read(&checkpoint), bytes);
    }
    replace(&checkpoint, &sealed);
    assert_eq!(json!(store.read().unwrap()), removed);
    change(&store, package(EXAMPLE, 2, None)).unwrap();
}

#[test]
fn legacy_authority_is_checkpointed_and_rollback_cannot_restore_a_retired_key() {
    use ed25519_dalek::SigningKey;
    use std::fmt::Write as _;
    let key = |seed| {
        let mut hex = String::new();
        for byte in SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .as_bytes()
        {
            write!(hex, "{byte:02x}").unwrap();
        }
        hex
    };
    let temp = ProfileDir::new();
    let path = temp.path().join("extension-packages-v1.json");
    let lock = path.with_extension("lock");
    let store = Packages::new(temp.path(), false);
    assert_eq!(store.read().unwrap().revision, 0);
    let id = "orbit.fleet-review";
    let text = EXAMPLE.replace(ID, id);
    let old = Preview::parse(&text).unwrap();
    let mut latest = Installed::from(Preview::parse(&text.replace("0.1.0", "0.2.0")).unwrap());
    latest.previous = Some(old.clone());
    latest.publisher_key = Some(key(2));
    latest.publisher_sequence = Some(41);
    let rollback = json!({"action":"rollback","id":id,"revision":2,"current":latest.digest});
    let legacy = Snapshot {
        incidents: None,
        revision: 2,
        packages: vec![latest],
    }
    .encode()
    .unwrap();
    fsx::write_private_durable(&path, &legacy).unwrap();
    fsx::write_private_durable(&lock, &[]).unwrap();
    assert_eq!(store.read().unwrap().revision, 2);
    assert_eq!(fs::read(&path).unwrap(), legacy);
    assert_eq!(fs::metadata(&lock).unwrap().len(), 32);
    assert!(path.with_extension("checkpoint").is_file());

    let mut forged = rollback.clone();
    forged["acceptNextKey"] = json!(key(1));
    assert_eq!(change(&store, forged), Err(Error::Publisher));
    let restored = change(&store, rollback).unwrap();
    assert_eq!(restored["packages"][0]["digest"], old.digest);
    assert_eq!(restored["packages"][0]["publisherKey"], key(2));
    assert_eq!(restored["packages"][0]["publisherSequence"], 41);
    let good = fs::read(&path).unwrap();
    let mut retired = store.read().unwrap();
    retired.packages[0].publisher_key = Some(key(1));
    retired.packages[0].publisher_sequence = Some(40);
    for revision in [1, 3, 4] {
        retired.revision = revision;
        let bytes = retired.encode().unwrap();
        fsx::write_private_durable(&path, &bytes).unwrap();
        let reopened = Packages::new(temp.path(), false);
        assert_eq!(reopened.read().unwrap_err(), Error::Storage);
        let remove = json!({"action":"remove","id":id,"revision":revision,"current":old.digest});
        assert_eq!(change(&reopened, remove), Err(Error::Storage));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fsx::write_private_durable(&path, &good).unwrap();
    assert_eq!(json!(store.read().unwrap()), restored);
}

#[test]
fn identical_live_and_replay_documents_have_independent_checkpoints() {
    let temp = ProfileDir::new();
    let live = Packages::new(temp.path(), false);
    let replay = Packages::new(temp.path(), true);
    let installed = change(&live, package(EXAMPLE, 0, None)).unwrap();
    assert_eq!(
        change(&replay, package(EXAMPLE, 0, None)).unwrap(),
        installed
    );
    let live_file = temp.path().join("extension-packages-v1.checkpoint");
    let replay_file = temp.path().join("extension-packages-replay-v1.checkpoint");
    let bytes = fs::read(live_file).unwrap();
    assert_ne!(bytes, fs::read(&replay_file).unwrap());
    fsx::write_private_durable(&replay_file, &bytes).unwrap();
    assert_eq!(replay.read().unwrap_err(), Error::Storage);
    assert_eq!(json!(live.read().unwrap()), installed);
}

#[cfg(unix)]
#[test]
fn checkpoint_requires_a_private_regular_single_link_file() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    let path = temp.path().join("extension-packages-v1.checkpoint");
    let other = temp.path().join("other");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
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

#[test]
fn stale_install_text_unknown_mutation_fields_and_concurrent_writers_are_refused() {
    let temp = ProfileDir::new();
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
    let temp = ProfileDir::new();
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

#[test]
fn deployed_v1_bytes_survive_the_contract_move_and_a_mixed_update_rolls_back() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let path = temp.path().join("extension-packages-v1.json");
    change(&store, package(EXAMPLE, 0, None)).unwrap();
    let original = fs::read(&path).unwrap();
    // SHA-256 of the entire pre-extraction v1 document, including its
    // envelope, activation bit, rollback field and nested checksum.
    assert_eq!(
        storage::checksum(&original),
        "7bc37f92824479b29981d2f6fd2ad9e2e156b038add1f7ea5ee49182aa0cf420"
    );
    let digest = Preview::parse(EXAMPLE).unwrap().digest;
    change(&store, control("enable", 1, &digest)).unwrap();
    let mixed = include_str!("../../../../src/extensions/examples/background.json")
        .replace("studio.background", ID)
        .replace("0.1.0", "0.2.0");
    let updated = change(&store, package(&mixed, 2, Some(&digest))).unwrap();
    assert_eq!(updated["packages"][0]["enabled"], false);
    assert_eq!(updated["packages"][0]["previous"]["manifest"], sample());
    assert_eq!(
        updated["packages"][0]["manifest"]["permissions"][1],
        "sessions.view.render/1"
    );
    assert_eq!(
        change(&store, control("enable", 3, &digest)),
        Err(Error::Stale)
    );
    let current = Preview::parse(&mixed).unwrap().digest;
    change(&store, control("enable", 3, &current)).unwrap();
    let reopened = Packages::new(temp.path(), false);
    let restored = change(&reopened, control("rollback", 4, &current)).unwrap();
    assert_eq!(restored["packages"][0]["manifest"], sample());
    assert_eq!(restored["packages"][0]["enabled"], false);
    assert_eq!(restored["packages"][0]["previous"], Value::Null);
}

#[test]
fn adding_an_inspector_card_requires_exact_grants_and_fresh_activation() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let both = include_str!("../../../../src/extensions/examples/inspector.json");
    let mut progress: Value = serde_json::from_str(both).unwrap();
    progress["version"] = json!("0.0.1");
    progress["contributes"].as_array_mut().unwrap().pop();
    progress["requires"]["features"]
        .as_array_mut()
        .unwrap()
        .pop();
    progress["permissions"].as_array_mut().unwrap().pop();
    let installed = change(&store, package(&progress.to_string(), 0, None)).unwrap();
    let original = installed["packages"][0]["digest"].as_str().unwrap();
    let enable = |revision: u64, current: &str| json!({"action":"enable","id":"studio.inspector","revision":revision,"current":current});
    let active = change(&store, enable(1, original)).unwrap();
    let update = package(both, 2, Some(original));
    let mut wrong = update.clone();
    wrong["text"] = json!(both.replace("session.subagents.render/1", "session.subagents.read/1"));
    assert_eq!(change(&store, wrong), Err(Error::Permissions));
    assert_eq!(json!(store.read().unwrap()), active);

    let updated = change(&store, update).unwrap();
    let item = &updated["packages"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(item["previous"]["manifest"], progress);
    assert_eq!(
        item["manifest"]["permissions"],
        json!(["session.progress.render/1", "session.subagents.render/1"])
    );
    let reopened = Packages::new(temp.path(), false);
    assert_eq!(change(&reopened, enable(3, original)), Err(Error::Stale));
    let accepted = change(&reopened, enable(3, item["digest"].as_str().unwrap())).unwrap();
    assert_eq!(accepted["packages"][0]["enabled"], true);
}

#[test]
fn activity_package_accepts_only_the_render_grant_and_no_snapshot_data() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let text = include_str!("../../../../src/extensions/examples/activity.json");
    let request = package(text, 0, None);
    let mut bad = request.clone();
    bad["text"] = json!(text.replace("activity.breakdown.render/1", "activity.journal.read/1"));
    assert_eq!(change(&store, bad), Err(Error::Permissions));
    let mut embedded: Value = serde_json::from_str(text).unwrap();
    embedded["contributes"][0]["snapshot"] = json!({"total": 12});
    let mut bad = request.clone();
    bad["text"] = json!(embedded.to_string());
    assert_eq!(change(&store, bad), Err(Error::Invalid));
    assert_eq!(store.read().unwrap().revision, 0);

    let installed = change(&store, request).unwrap();
    let item = &installed["packages"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(
        item["manifest"]["permissions"],
        json!(["activity.breakdown.render/1"])
    );
    let enable = json!({
        "action": "enable", "revision": 1, "id": "studio.activity", "current": item["digest"]
    });
    let mut injected = enable.clone();
    injected["snapshot"] = json!({"total": 12});
    assert!(serde_json::from_value::<Change>(injected).is_err());
    let active = change(&store, enable).unwrap();
    assert_eq!(active["packages"][0]["enabled"], true);
    assert_eq!(active["packages"][0]["manifest"], item["manifest"]);
}

#[test]
fn review_pins_activity_rules_and_rollback_preserves_the_original_version() {
    let temp = ProfileDir::new();
    let store = Packages::new(temp.path(), false);
    let request = package(GROUPS, 0, None);
    let mut replaced = request.clone();
    replaced["text"] = json!(GROUPS.replace("bars", "counts"));
    assert_eq!(change(&store, replaced), Err(Error::Stale));
    let installed = change(&store, request).unwrap();
    let original = &installed["packages"][0];
    let current = original["digest"].as_str().unwrap();
    let update = GROUPS.replace("0.1.0", "0.2.0").replace("bars", "counts");
    let mut duplicate = package(&update, 1, Some(current));
    duplicate["text"] = json!(update.replace("AgentMessage", "PostToolUse"));
    assert_eq!(change(&store, duplicate), Err(Error::Invalid));
    assert_eq!(json!(store.read().unwrap()), installed);
    let updated = change(&store, package(&update, 1, Some(current))).unwrap();
    let item = &updated["packages"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(
        item["manifest"]["contributes"][0]["rules"]["display"],
        "counts"
    );
    let reopened = Packages::new(temp.path(), false);
    let restored = change(
        &reopened,
        json!({
            "action":"rollback", "id":"studio.groups", "revision":2, "current":item["digest"]
        }),
    )
    .unwrap();
    assert_eq!(&restored["packages"][0], original);
}
