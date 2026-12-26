use super::*;
use crate::{Client, Saved};
use std::os::unix::fs::{symlink, PermissionsExt};

fn sandbox() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[test]
fn state_is_exclusive_bound_to_the_source_and_required_after_initialization() {
    let dir = sandbox();
    let path = dir.path();
    let (writer, mut state) = State::writer(path, [1; 32]).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Busy)));
    state.accept(40, [9; 32]);
    state.save(path).unwrap();
    drop(writer);
    assert!(matches!(State::writer(path, [2; 32]), Err(Error::Storage)));
    let last = State::writer(path, [1; 32])
        .unwrap()
        .1
        .checkpoint()
        .unwrap();
    assert_eq!((last.sequence, last.sha256), (40, [9; 32]));
    let file = path.join("state.json");
    let mut disk: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    disk["state"]["last"] = serde_json::Value::Null;
    fs::write(&file, disk.to_string()).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Storage)));
    fs::remove_file(file).unwrap();
    assert!(matches!(State::writer(path, [1; 32]), Err(Error::Storage)));
}

#[test]
fn local_files_must_be_private_regular_single_link_and_bounded() {
    let dir = sandbox();
    let f = dir.path().join("connection.json");
    let link = dir.path().join("alias");
    fs::write(&f, "ab").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(read(&f, 2), Err(Error::Storage));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read(&f, 2), Ok(b"ab".to_vec()));
    assert_eq!(read(&f, 1), Err(Error::Storage));
    symlink(&f, &link).unwrap();
    assert_eq!(read(&link, 2), Err(Error::Storage));
    fs::remove_file(&link).unwrap();
    fs::hard_link(&f, &link).unwrap();
    assert_eq!(read(&f, 2), Err(Error::Storage));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(private_directory(dir.path()), Err(Error::Storage));
}

#[test]
fn an_unreadable_checkpoint_never_starts_an_empty_generation() {
    let dir = sandbox();
    let state = dir.path().join("state.json");
    symlink("missing", &state).unwrap();
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Storage)
    ));
    assert!(state.is_symlink());
}

#[test]
fn first_writer_owns_the_lock_before_publishing_the_initial_checkpoint() {
    let dir = sandbox();
    let (guard, new) = writer_lock(&dir.path().join("writer.lock")).unwrap();
    assert!(new);
    assert!(!dir.path().join("state.json").exists());
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Busy)
    ));
    drop(guard);
    // A vanished writer cannot authorize resetting a missing checkpoint.
    assert!(matches!(
        State::writer(dir.path(), [1; 32]),
        Err(Error::Storage)
    ));
}

#[test]
fn offline_status_never_initializes_and_forget_requires_the_exact_saved_revision() {
    let dir = sandbox();
    let store = dir.path().join("store");
    let source = hex::encode([1; 32]);
    assert_eq!(Client::status(&store), Ok(None));
    let mut expected = Saved {
        source: source.clone(),
        revision: "0".repeat(64),
        last_accepted: 7,
    };
    assert_eq!(Client::forget(&store, &expected), Err(Error::Changed));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    let (writer, saved) = binding(&store, true).unwrap().unwrap();
    assert!(saved.is_none());
    assert_eq!(
        fs::metadata(&store).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let fixture = sandbox();
    let (_fixture_writer, mut state) = State::writer(fixture.path(), [1; 32]).unwrap();
    state.accept(7, [3; 32]);
    state.enroll(&store).unwrap();
    assert_eq!(Client::status(&store), Err(Error::Busy));
    assert_eq!(Client::forget(&store, &expected), Err(Error::Busy));
    drop(writer);

    let file = store.join("state.json");
    let disk = fs::read(&file).unwrap();
    expected.revision = state.revision().unwrap();
    assert_eq!(Client::status(&store).unwrap().unwrap(), expected);
    assert_eq!(
        serde_json::to_value(&expected).unwrap(),
        serde_json::json!({
            "source": source, "lastAccepted": 7, "revision":expected.revision,
        })
    );
    assert_eq!(
        Client::forget(
            &store,
            &Saved {
                source: hex::encode([2; 32]),
                ..expected.clone()
            }
        ),
        Err(Error::Changed)
    );
    assert_eq!(
        Client::forget(
            &store,
            &Saved {
                last_accepted: 6,
                ..expected.clone()
            }
        ),
        Err(Error::Changed)
    );
    assert_eq!(fs::read(&file).unwrap(), disk);
    Client::forget(&store, &expected).unwrap();
    assert_eq!(Client::status(&store), Ok(None));
    assert_eq!(Client::forget(&store, &expected), Err(Error::Changed));
    assert!(file.is_file());
}

#[test]
fn partial_store_loss_or_corruption_never_reinitializes_the_binding() {
    for fault in [
        "head",
        "pair",
        "witness",
        "directory",
        "file",
        "corrupt",
        "missing",
        "link",
    ] {
        let dir = sandbox();
        let store = dir.path().join("store");
        let lock = dir.path().join(".store.writer.lock");
        let file = store.join("state.json");
        let (writer, _) = binding(&store, true).unwrap().unwrap();
        let mut state = State {
            source: [1; 32],
            history: History::default(),
            enrollment: None,
            last: None,
        };
        state.accept(20, [2; 32]);
        state.enroll(&store).unwrap();
        drop(writer);
        match fault {
            "head" => fs::remove_file(dir.path().join(".store.head")).unwrap(),
            "pair" => {
                fs::remove_file(&lock).unwrap();
                fs::remove_dir_all(&store).unwrap();
            }
            "witness" => fs::remove_file(&lock).unwrap(),
            "directory" => fs::remove_dir_all(&store).unwrap(),
            "file" => fs::remove_file(&file).unwrap(),
            "corrupt" => fs::write(&file, b"{").unwrap(),
            "missing" => {
                let mut disk =
                    serde_json::from_slice::<serde_json::Value>(&fs::read(&file).unwrap()).unwrap();
                disk.as_object_mut().unwrap().remove("state");
                fs::write(&file, disk.to_string()).unwrap();
            }
            "link" => {
                fs::remove_file(&lock).unwrap();
                symlink(&file, &lock).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(Client::status(&store), Err(Error::Storage), "{fault}");
        assert!(
            matches!(binding(&store, true), Err(Error::Storage)),
            "{fault}"
        );
        assert_eq!(
            Client::forget(
                &store,
                &Saved {
                    source: hex::encode([1; 32]),
                    last_accepted: 20,
                    revision: state.revision().unwrap()
                }
            ),
            Err(Error::Storage)
        );
    }
}

#[test]
fn saved_store_rejects_writable_parents_and_symlinks() {
    let dir = sandbox();
    let parent = dir.path().join("parent");
    fs::create_dir(&parent).unwrap();
    let store = parent.join("store");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(binding(&store, true), Err(Error::Storage)));
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
    let alias = dir.path().join("alias");
    symlink(&parent, &alias).unwrap();
    assert_eq!(Client::status(&alias.join("store")), Err(Error::Storage));
    symlink(&parent, &store).unwrap();
    assert!(matches!(binding(&store, true), Err(Error::Storage)));
    assert_eq!(Client::status(Path::new("store")), Err(Error::Storage));
}
