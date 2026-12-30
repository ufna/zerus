//! Native startup card and repository checks. Each caller must verify its
//! own launch, delegated scope and reservation before delivering an answer.
use serde_json::Value;

pub(crate) mod hooks;

fn need(yes: bool, why: &str) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err(why.into())
    }
}

/// Match a native folder prompt before validating its full contents.
pub(crate) fn folder_source(agent: &str) -> Option<&'static str> {
    provider(agent).ok().map(|(source, ..)| source)
}

pub(crate) fn checked_folder(
    q: &Value,
    agent: &str,
    folder: &str,
    repository_ok: bool,
) -> Result<String, String> {
    let expected = provider(agent)?;
    need(
        q["source"] == expected.0 && q["answer_transport"] == expected.1,
        "This prompt needs a person",
    )?;
    need(
        q["question_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 1024),
        "The prompt has no identity",
    )?;
    need(
        q["question_hash"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        "The prompt hash is unavailable",
    )?;
    let items = q["questions"]
        .as_array()
        .ok_or("The prompt has no question")?;
    need(items.len() == 1, "The prompt contains multiple questions")?;
    folder_item(
        &items[0],
        folder,
        expected.2,
        expected.3,
        agent,
        repository_ok,
    )
}

fn provider(
    agent: &str,
) -> Result<(&'static str, &'static str, &'static str, &'static str), String> {
    Ok(match agent {
        "claude" => (
            "claude_folder_trust",
            "claude_tui",
            "trust_1",
            "Yes, I trust this folder",
        ),
        "codex" => (
            "codex_folder_trust",
            "codex_tui",
            "trust_0",
            "Trust and continue",
        ),
        "kimi" => (
            "kimi_folder_trust",
            "kimi_tui",
            "trust_0",
            "Trust this folder",
        ),
        _ => return Err("This agent has no reviewed folder-trust grant".into()),
    })
}

/// The repository's main checkout a linked worktree belongs to, resolved
/// from Git, never from the card's text (zerus-63rru.66 round 2): the
/// common Git dir must be the main checkout's own `.git` — its file name is
/// `.git`, the repository is not bare, and the work tree's top level of the
/// common dir's parent is that parent — so a bare repository, a separate Git
/// directory and a submodule (a common dir under `.git/modules`) resolve to
/// nothing and stay the person's. A folder that is its own non-bare
/// repository resolves to itself.
pub(crate) fn main_checkout(folder: &str) -> Option<String> {
    let git = |at: &str, args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(at)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())
            .flatten()
    };
    let common = git(
        folder,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = common.trim();
    if common == ".git" {
        // The folder is its own repository: a main checkout only when the
        // repository is not bare.
        return non_bare(folder).then(|| folder.to_owned());
    }
    let git_dir = std::path::Path::new(common);
    if git_dir.file_name() != Some(std::ffi::OsStr::new(".git")) {
        return None;
    }
    let checkout = git_dir.parent()?.to_str()?;
    // The work tree's top level of the common dir's parent must be that
    // parent (a submodule's top level is elsewhere), and the repository is
    // not bare.
    if git(checkout, &["rev-parse", "--show-toplevel"])?.trim() != checkout {
        return None;
    }
    non_bare(checkout).then(|| checkout.to_owned())
}

fn non_bare(at: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(["rev-parse", "--is-bare-repository"])
        .output()
        .map(|o| o.status.success() && o.stdout.starts_with(b"false"))
        .unwrap_or(false)
}

/// Whether two paths name the same checkout, canonicalized: a symlink
/// spelling is accepted only when it canonicalizes to the other path
/// (zerus-63rru.66 round 2).
fn same_checkout(a: &str, b: &str) -> bool {
    let canon = |p: &str| std::fs::canonicalize(p).map(|c| c.to_string_lossy().into_owned());
    match (canon(a), canon(b)) {
        (Ok(a), Ok(b)) => a == b,
        (Err(_), Err(_)) => a == b,
        _ => false,
    }
}

fn folder_item(
    item: &Value,
    folder: &str,
    option: &str,
    label: &str,
    agent: &str,
    repository_ok: bool,
) -> Result<String, String> {
    let repository = item["question"] == "Trust this Git repository?";
    need(
        item["id"] == "trust"
            && (item["question"] == "Trust this folder?" || repository && repository_ok),
        "The prompt grants a different scope",
    )?;
    need(
        item["multi_select"] != true && item["allow_other"] != true,
        "The prompt has other answer modes",
    )?;
    let body = item["body"].as_str().ok_or("The prompt names no folder")?;
    let mut paragraphs = body.split("\n\n");
    need(
        paragraphs.next().is_some_and(|path| path == folder),
        "The prompt names a different folder",
    )?;
    need(
        paragraphs.next().is_some_and(|text| !text.is_empty()),
        "The prompt carries no disclosure",
    )?;
    // The repository card names the root it would grant, in the note its
    // producer writes: the launch folder itself, or the repository's main
    // checkout as Git resolves it. Anything else stays the person's.
    let (scope, label) = if repository && agent == "claude" {
        let checkout = main_checkout(folder).ok_or("The repository's main checkout is unknown")?;
        need(
            checkout != folder,
            "The prompt grants a different repository",
        )?;
        let affirmative = crate::state::claude_repository_choice(item, &checkout)
            .ok_or("The Claude repository disclosure changed")?;
        (checkout, affirmative)
    } else if repository {
        // The producer emits the note and its root on one line, the root as
        // the note's last words after its colon (state::codex_trust parse
        // and card). The root is required, and it must canonicalize to the
        // repository's main checkout as Git resolves it.
        const NOTE: &str = "Note: You\u{2019}re in a subdirectory of a Git project. Trusting will apply to the repository root:";
        let root = body
            .lines()
            .find_map(|line| {
                let line = line.trim();
                line.strip_prefix(NOTE)
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned)
            })
            .ok_or("The prompt grants no repository root")?;
        let checkout = main_checkout(folder).ok_or("The repository's main checkout is unknown")?;
        need(
            same_checkout(&root, &checkout),
            "The prompt grants a different repository",
        )?;
        (checkout, label)
    } else {
        (folder.to_owned(), label)
    };
    let choices = item["options"]
        .as_array()
        .ok_or("The prompt has no choices")?;
    need(
        choices.iter().filter(|o| o["id"] == option).count() == 1,
        "The grant choice is ambiguous",
    )?;
    need(choices.len() == 2, "The prompt has different choices")?;
    let count = choices
        .iter()
        .filter(|o| {
            o["id"] == option
                && (o["label"] == label || agent == "kimi" && o["label"] == "Trust and continue")
        })
        .count();
    need(count == 1, "The reviewed folder-trust choice changed")?;
    Ok(scope)
}

#[cfg(test)]
mod tests;
