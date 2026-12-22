//! Portable changes are applied only in a freshly allocated detached worktree.
//! Never change the source index, the selected checkout, or either branch.
use super::*;
use std::process::Command;

pub(super) const LIMIT: u64 = 32 << 20;
const SMALL: usize = 1 << 20;

fn git(dir: &Path, args: &[&str], max: usize, until: Instant) -> Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args([
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    crate::platform::git_noninteractive(&mut cmd);
    let (rc, out, _) = crate::platform::run_bounded(&mut cmd, [max, 65536], until, &|| false)
        .map_err(|e| match e {
            crate::platform::RunError::TooLarge => "Git changes exceed the move limit",
            _ => "Git is unavailable or the session move timed out",
        })?;
    if rc.success() || (args.contains(&"--no-index") && rc.code() == Some(1)) {
        Ok(out)
    } else {
        Err("Git could not prepare the changes. Check the repository and resolve any conflicts first.".into())
    }
}

fn root_check(dir: &Path, until: Instant) -> Result<()> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"], 4096, until)?;
    if !prefix.iter().all(u8::is_ascii_whitespace)
        || git(dir, &["rev-parse", "--is-inside-work-tree"], 64, until)? != b"true\n"
    {
        return Err("Choose the root of a Git working folder to move changes".into());
    }
    Ok(())
}

pub(super) fn head(dir: &Path) -> Result<String> {
    let until = Instant::now() + Duration::from_secs(8);
    root_check(dir, until)?;
    let commit = git(dir, &["rev-parse", "--verify", "HEAD^{commit}"], 128, until)?;
    Ok(String::from_utf8(commit).map_err(msg)?.trim().to_owned())
}

pub(super) fn check(dir: &Path, commit: &str) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(8);
    root_check(dir, until)?;
    if !matches!(commit.len(), 40 | 64)
        || !commit.bytes().all(|c| c.is_ascii_hexdigit())
        || git(dir, &["cat-file", "-t", commit], 64, until)
            .ok()
            .as_deref()
            != Some(b"commit\n")
    {
        return Err(
            "The destination repository needs the source commit. Fetch it there first.".into(),
        );
    }
    Ok(())
}

pub(super) fn changes(dir: &Path, commit: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    let until = Instant::now() + Duration::from_secs(25);
    if head(dir)? != commit || !git(dir, &["ls-files", "-u", "-z"], SMALL, until)?.is_empty() {
        return Err("The Git checkout changed or contains unresolved conflicts".into());
    }
    let diff = [
        "diff",
        "--binary",
        "--full-index",
        "--no-renames",
        "--no-textconv",
        "--no-ext-diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--ignore-submodules=none",
    ];
    let mut cached = diff.to_vec();
    cached.extend(["--cached", commit, "--"]);
    let staged = git(dir, &cached, LIMIT as usize, until)?;
    let mut work = git(dir, &diff, LIMIT as usize - staged.len(), until)?;
    let files = git(
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        SMALL,
        until,
    )?;
    for (n, raw) in files
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        let path = std::str::from_utf8(raw).map_err(|_| "A new file path is not UTF-8")?;
        if n >= 256
            || !Path::new(path)
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
        {
            return Err("Cannot transfer this path or more than 256 untracked files".into());
        }
        let info = std::fs::symlink_metadata(dir.join(path)).map_err(msg)?;
        if !info.is_file() || info.len() > LIMIT {
            return Err("Only regular new files up to 32 MiB can move".into());
        }
        let mut extra = diff.to_vec();
        extra.extend(["--no-index", "--", "/dev/null", path]);
        work.extend(git(
            dir,
            &extra,
            LIMIT as usize - staged.len() - work.len(),
            until,
        )?);
    }
    if [&staged, &work].iter().any(|patch| {
        patch.split(|b| *b == b'\n').any(|line| {
            line.starts_with(b"+Subproject commit ") || line.starts_with(b"-Subproject commit ")
        })
    }) {
        return Err("Move submodule changes separately".into());
    }
    if head(dir)? != commit {
        return Err("The source commit changed while copying".into());
    }
    Ok((staged, work))
}

pub(super) fn checkout(dir: &Path, commit: &str, staged: &Path, work: &Path) -> Result<PathBuf> {
    check(dir, commit)?;
    let parent = dir
        .parent()
        .ok_or("Choose a repository with room for a sibling worktree")?;
    let until = Instant::now() + Duration::from_secs(40);
    let path = parent.join(format!("zerus-move-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&path).map_err(msg)?;
    let apply = || {
        let dest = path.to_str().ok_or("The new worktree needs a UTF-8 path")?;
        git(
            dir,
            &["worktree", "add", "--detach", "--", dest, commit],
            SMALL,
            until,
        )?;
        if head(&path)? != commit {
            return Err("The new worktree is at another commit".to_owned());
        }
        for (file, index) in [(staged, true), (work, false)] {
            if file.metadata().map_err(msg)?.len() == 0 {
                continue;
            }
            let mut args = vec!["apply", "--binary", "--whitespace=nowarn"];
            if index {
                args.push("--index");
            }
            args.extend(["--", file.to_str().ok_or("Git patch path is not UTF-8")?]);
            git(&path, &args, SMALL, until)?;
        }
        Ok(())
    };
    apply().map_err(|e| format!("{e} Inspect the new worktree at {}", path.display()))?;
    Ok(path)
}
