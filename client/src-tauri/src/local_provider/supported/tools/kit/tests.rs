use super::*;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

const PROGRAM: &str = "raise RuntimeError('staging must not execute me')\n";
const DESCRIPTOR: &str = "{\"id\":\"sample.tools\"}\n";

fn row(name: &str, data: &str) -> String {
    format!("{:x}  {name}\n", Sha256::digest(data.as_bytes()))
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("Source kit");
    fs::create_dir_all(root.join("examples/sample")).unwrap();
    let mut sums = String::new();
    for (name, data) in [
        ("LICENSE", "text"),
        ("examples/sample/__init__.py", ""),
        ("examples/sample/helper.py", "# imported\n"),
        ("tool.json", DESCRIPTOR),
        ("tool.py", PROGRAM),
    ] {
        fs::write(root.join(name), data).unwrap();
        sums.push_str(&row(name, data));
    }
    let list = root.join("SHA256SUMS");
    fs::write(&list, sums).unwrap();
    (tmp, list)
}

#[test]
fn private_copy_contains_only_verified_sources_and_descriptor() {
    let (_tmp, list) = fixture();
    let root = list.parent().unwrap();
    fs::write(root.join("unlisted.py"), "pass").unwrap();
    fs::write(root.join("examples/sample/helper.pyc"), "cache").unwrap();
    let staged = stage(&list, None).unwrap();
    assert_eq!(staged.descriptor["id"], "sample.tools");
    assert_eq!(
        staged.digest,
        format!("{:x}", Sha256::digest(fs::read(&list).unwrap()))
    );
    let dir = staged.dir.path().to_owned();
    assert_eq!(dir.metadata().unwrap().mode() & 0o077, 0);
    for name in [
        "tool.py",
        "tool.json",
        "examples/sample/helper.py",
        "examples/sample/__init__.py",
    ] {
        assert_eq!(
            fs::read(dir.join(name)).unwrap(),
            fs::read(root.join(name)).unwrap()
        );
        assert_eq!(dir.join(name).metadata().unwrap().mode() & 0o222, 0);
    }
    for name in [
        "LICENSE",
        "unlisted.py",
        "SHA256SUMS",
        "examples/sample/helper.pyc",
    ] {
        assert!(!dir.join(name).exists());
    }
    fs::write(root.join("tool.py"), "changed").unwrap();
    assert_eq!(fs::read_to_string(dir.join("tool.py")).unwrap(), PROGRAM);
    drop(staged);
    assert!(!dir.exists());
}

#[test]
fn each_stage_checks_the_pinned_list_and_every_listed_file() {
    let (_tmp, list) = fixture();
    let root = list.parent().unwrap();
    let pin = stage(&list, None).unwrap().digest;
    stage(&list, Some(&pin)).unwrap();
    for name in [
        "tool.py",
        "tool.json",
        "examples/sample/helper.py",
        "LICENSE",
    ] {
        let path = root.join(name);
        let original = fs::read(&path).unwrap();
        fs::write(&path, "changed").unwrap();
        assert_eq!(stage(&list, None).err(), Some("invalid"));
        assert_eq!(stage(&list, Some(&pin)).err(), Some("stale"));
        fs::write(&path, original).unwrap();
    }
    let sums = fs::read_to_string(&list).unwrap();
    fs::write(root.join("tool.py"), "changed").unwrap();
    fs::write(
        &list,
        sums.replace(&row("tool.py", PROGRAM), &row("tool.py", "changed")),
    )
    .unwrap();
    assert_eq!(stage(&list, Some(&pin)).err(), Some("stale"));
    assert_ne!(stage(&list, None).unwrap().digest, pin);
    fs::remove_file(root.join("examples/sample/helper.py")).unwrap();
    assert_eq!(stage(&list, None).err(), Some("invalid"));
}

#[test]
fn rejects_aliases_redirects_and_nonregular_sources() {
    let (_tmp, list) = fixture();
    let root = list.parent().unwrap();
    let alias = root.with_file_name("alias");
    symlink(root, &alias).unwrap();
    assert_eq!(
        stage(&alias.join("SHA256SUMS"), None).err(),
        Some("invalid")
    );
    assert_eq!(
        stage(&root.join("./SHA256SUMS"), None).err(),
        Some("invalid")
    );
    assert_eq!(
        stage(&root.join("examples/../SHA256SUMS"), None).err(),
        Some("invalid")
    );
    for entry in ["tool.py", "examples/sample", "SHA256SUMS"] {
        let path = root.join(entry);
        let saved = root.join("saved");
        fs::rename(&path, &saved).unwrap();
        symlink(&saved, &path).unwrap();
        assert_eq!(stage(&list, None).err(), Some("invalid"));
        fs::remove_file(&path).unwrap();
        fs::rename(&saved, &path).unwrap();
    }
    let path = root.join("tool.py");
    fs::hard_link(&path, root.join("other")).unwrap();
    assert_eq!(stage(&list, None).err(), Some("invalid"));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(stage(&list, None).err(), Some("invalid"));
}

#[test]
fn strict_manifest_shape_paths_and_collisions() {
    let descriptor = row("tool.json", DESCRIPTOR);
    let program = row("tool.py", PROGRAM);
    let valid = format!("{descriptor}{program}");
    for bad in [
        descriptor,
        program,
        valid.trim_end().to_owned(),
        valid.replace('\n', "\r\n"),
        valid.replace("  ", " "),
        valid.replace("  ", "   "),
        valid.replace("  ", "\t"),
        valid.to_ascii_uppercase(),
        format!("{valid}\n"),
        format!("0  file\n{valid}"),
    ] {
        assert!(manifest(bad.as_bytes()).is_none(), "{bad:?}");
    }
    for name in [
        "",
        "tool.py",
        "TOOL.py",
        "tool.json/file",
        "sha256sums",
        "/file",
        "../x.py",
        "dir/../x.py",
        "dir/./x.py",
        "dir//x.py",
        "x.py/",
        "a\\b.py",
        "x.y.",
        "ad:d",
        "bad\0name",
        "a b.py",
        "föo.py",
        "a/b/c/d/e/f/g/h/i.py",
    ] {
        assert!(
            manifest((valid.clone() + &row(name, "")).as_bytes()).is_none(),
            "{name:?}"
        );
    }
    for second in ["DIR/b.py", "dir", "dir/A.py"] {
        let text = valid.clone() + &row("dir/a.py", "") + &row(second, "");
        assert!(manifest(text.as_bytes()).is_none(), "{second}");
    }
    let mut many = valid;
    for i in 2..FILES {
        many.push_str(&row(&format!("{i}.py"), ""));
    }
    assert_eq!(manifest(many.as_bytes()).unwrap().len(), FILES);
    many.push_str(&row("extra.py", ""));
    assert!(manifest(many.as_bytes()).is_none());
}

#[test]
fn malformed_descriptor_and_byte_limits_fail_closed() {
    let (_tmp, list) = fixture();
    let root = list.parent().unwrap();
    let oversized = format!("{{}}{}", " ".repeat(DESCRIPTOR_BYTES as usize));
    for data in ["{", &oversized] {
        fs::write(root.join("tool.json"), data).unwrap();
        fs::write(&list, row("tool.py", PROGRAM) + &row("tool.json", data)).unwrap();
        assert_eq!(stage(&list, None).err(), Some("invalid"));
    }
    File::create(&list)
        .unwrap()
        .set_len(LIST_BYTES + 1)
        .unwrap();
    let dir = File::open(root).unwrap();
    assert!(read(&dir, "SHA256SUMS", LIST_BYTES).is_none());
    File::create(root.join("tool.py"))
        .unwrap()
        .set_len(FILE_BYTES + 1)
        .unwrap();
    assert!(read(&dir, "tool.py", FILE_BYTES).is_none());
}
