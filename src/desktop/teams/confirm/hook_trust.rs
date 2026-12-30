//! Codex hook trust under a team's trust setting (zerus-f67qp, review round 2).
//! Zerus never answers Codex's "Hooks need review" panel: "Trust all and
//! continue" trusts whatever inventory the panel captured. Instead, just before
//! the service starts or resumes a team member's Codex, Zerus brings its own
//! hook entries in the member's account up to date (the same writer a session
//! start uses), asks that account's Codex for its pending inventory (app server
//! `hooks/list` for the member's folder, each hook's key and current hash), and
//! records trust for exactly the covered entries through Codex's own
//! `config/batchWrite` of `hooks.state` (what the panel itself writes), at the
//! user configuration's version it just read. Covered: Zerus's own state hook,
//! its matcher group in the account's `hooks.json` exactly as this installation
//! writes it; and a project hook whose `.codex` file is byte for byte the team's
//! base commit's. The write is verified: those keys now hold those hashes,
//! nothing else in the configuration changed, and Codex lists them as trusted.
//! Codex then starts without a panel for them; any panel that still appears is
//! the person's.
use crate::state::startup_trust::{
    hooks::{self, canonical, grant_json, Grant, Prepared},
    main_checkout,
};
use serde_json::{json, Value};
use std::{path::Path, process::Stdio};

fn prepare(
    home: &Path,
    folder: &Path,
    main: Option<&Path>,
    base: &str,
) -> Result<Prepared, String> {
    hooks::prepare(home, folder, |path| committed(path, folder, main, base))
}

/// The person's notice of what Codex asks about that Zerus did not trust.
fn named(uncovered: &[String]) -> String {
    let more = uncovered.len().saturating_sub(5);
    let mut list = uncovered
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if more > 0 {
        list.push_str(&format!("; and {more} more"));
    }
    list
}

/// The person's card for a hooks panel that still appears: what the member's
/// Codex lists that Zerus did not trust, read again now.
pub(in crate::desktop::teams) fn listing(home: Option<&Path>, folder: &str, base: &str) -> String {
    let main = main_checkout(folder);
    let prepared = home
        .ok_or_else(|| "The member's Codex account is unknown".to_owned())
        .and_then(|home| {
            prepare(
                home,
                Path::new(folder),
                main.as_deref().map(Path::new),
                base,
            )
        });
    match prepared {
        Ok(prepared) if !prepared.uncovered().is_empty() => format!(
            "Codex asks you to review hooks it lists: {}",
            named(prepared.uncovered())
        ),
        Ok(prepared) if prepared.grant().is_empty() => {
            "Codex asks you to review hooks; it now lists none as new or changed".into()
        }
        Ok(prepared) => format!(
            "Codex asks you to review {} hooks, each Zerus's own or the team's committed one, whose trust Zerus could not record before Codex started",
            prepared.grant().len()
        ),
        Err(why) => format!("Codex asks you to review its hooks; their list is unavailable: {why}"),
    }
}

/// Whether the project hook file at `path` is the team's: under `.codex` in
/// the member's worktree `folder` or in the repository's main checkout `main`
/// (Codex reads a linked worktree's hooks there), and byte for byte the file
/// at the same path in the team's base commit `base`.
fn committed(path: &Path, folder: &Path, main: Option<&Path>, base: &str) -> Result<bool, String> {
    let path = canonical(path);
    for root in std::iter::once(folder).chain(main) {
        let root = canonical(root);
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if !matches!(
            relative.as_str(),
            ".codex/hooks.json" | ".codex/config.toml"
        ) {
            return Ok(false);
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(false);
        };
        let blob = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["-c", "core.hooksPath=/dev/null", "show"])
            .arg(format!("{base}:{relative}"))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| "Git is unavailable to compare the project hooks".to_owned())?;
        return Ok(blob.status.success() && blob.stdout == bytes);
    }
    Ok(false)
}

/// A team member whose Codex the service is about to start or resume.
pub(in crate::desktop::teams) struct Start<'a> {
    pub team: &'a str,
    pub member: &'a str,
    pub person: &'a str,
    pub machine: &'a str,
    /// The member's launch: the feed line's member binding.
    pub launch: &'a str,
    /// The session's name, for the approval journal.
    pub session: &'a str,
    /// The run the journal row names: the run being resumed, or the launch.
    pub run: &'a str,
    pub conversation: &'a str,
    /// The member's worktree, which Zerus created for the team.
    pub folder: &'a str,
    /// The team's base commit.
    pub base: &'a str,
    /// The member's Codex account.
    pub home: &'a Path,
}

/// What the pre-trust did.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::desktop::teams) enum Pretrust {
    /// Nothing pending was covered: Codex asks the person, if at all.
    Nothing,
    /// Codex now trusts exactly these entries.
    Trusted(usize),
    /// The write's outcome was not confirmed; it is never repeated.
    Unknown(String),
    /// The journal already holds this exact grant: never repeated.
    Repeated,
    /// Nothing was written.
    Refused(String),
}

/// Just before the service starts or resumes a team member's Codex, under
/// the team's trust setting (the caller checked the setting, the member's
/// binding and the worktree's ownership): Zerus's own entries are brought up
/// to date in the account, the covered pending entries are trusted through
/// Codex's own write, journaled in the approval journal before the write, and
/// a confirmed write owes one feed line.
pub(in crate::desktop::teams) fn before_start(
    config: &crate::config::Config,
    start: &Start,
    admit: impl Fn() -> bool,
) -> Pretrust {
    const CHANGED: &str = "Member checkout or trust delegation changed";
    if !admit() {
        return Pretrust::Refused(CHANGED.into());
    }
    if let Err(why) = crate::state::install_codex_hooks(start.home, "codex") {
        return Pretrust::Refused(why);
    }
    let main = main_checkout(start.folder);
    let prepared = match prepare(
        start.home,
        Path::new(start.folder),
        main.as_deref().map(Path::new),
        start.base,
    ) {
        Ok(prepared) => prepared,
        Err(why) => return Pretrust::Refused(why),
    };
    if prepared.grant().is_empty() {
        return Pretrust::Nothing;
    }
    if !admit() {
        return Pretrust::Refused(CHANGED.into());
    }
    let count = prepared.grant().len();
    let question = journal_question(start, prepared.grant());
    let payload = json!({"host":start.machine,"session":start.session,"provider":"codex","question":question});
    let audit = (|| {
        let mut db = crate::approval_log::open(&config.state.join("approval-audit"))
            .map_err(|e| e.to_string())?;
        let reserved = crate::approval_log::begin_team(
            &mut db,
            &payload,
            crate::approval_log::TeamKind::HookTrust,
        )
        .map_err(|e| e.to_string())?;
        if reserved["eligible"] != true {
            return Err("The team audit refused the hook trust".to_owned());
        }
        Ok((db, reserved))
    })();
    let (db, reserved) = match audit {
        Ok(audit) => audit,
        Err(why) => return Pretrust::Refused(why),
    };
    if reserved["fresh"] != true {
        return Pretrust::Repeated;
    }
    let outcome = if admit() {
        prepared.write()
    } else {
        Err(CHANGED.into())
    };
    let (status, detail) = match &outcome {
        Ok(true) => ("approved", SAVED.to_owned()),
        Ok(false) => ("unknown", NOT_SAVED.to_owned()),
        Err(why) => ("unknown", why.clone()),
    };
    let _ = crate::approval_log::finish(
        &db,
        &json!({"id":reserved["id"],"request_id":reserved["request_id"],"status":status,"detail":detail}),
    );
    if status != "approved" {
        return Pretrust::Unknown(detail);
    }
    if let Err(why) = owe_line(
        config,
        start,
        reserved["request_id"].as_str().unwrap_or(""),
        count,
    ) {
        return Pretrust::Unknown(why);
    }
    Pretrust::Trusted(count)
}

/// The one feed line a confirmed pre-trust owes the member's launch, keyed by
/// its journal request; the confirmation engine writes it.
pub(in crate::desktop::teams) fn owe_line(
    config: &crate::config::Config,
    start: &Start,
    request: &str,
    count: usize,
) -> Result<(), String> {
    let text = format!(
        "Zerus trusted {count} of its own and the team's committed Codex hooks for member {} before its agent started.",
        start.member
    );
    super::ledger::Ledger::open(&config.state)?.owe_note(
        &format!("hooks:{request}"),
        start.team,
        start.member,
        start.launch,
        start.person,
        &text,
    )
}

/// The journal's outcome of a confirmed write, and of a write whose saved
/// trust is not exactly the grant.
pub(in crate::desktop::teams) const SAVED: &str = "Codex saved trust for exactly these hooks";
pub(in crate::desktop::teams) const NOT_SAVED: &str =
    "Codex's saved trust is not exactly these hooks";

/// The approval journal's question for a grant: the trusted keys and hashes,
/// with no native answer (Zerus wrote the trust through Codex's own request).
pub(in crate::desktop::teams) fn journal_question(start: &Start, grant: &Grant) -> Value {
    use sha2::{Digest, Sha256};
    let hooks = grant_json(grant);
    let hash = format!(
        "{:x}",
        Sha256::digest(json!([start.launch, start.run, hooks]).to_string())
    );
    json!({"source":"team_hook_trust","question_id":format!("hooks:{}:{}", start.launch, &hash[..16]),
        "question_hash":hash,"run_id":start.run,"conversation_id":start.conversation,"can_answer":false,
        "hooks":hooks,"questions":[{"id":"hooks_trust","header":"Hook trust",
        "question":"Trust Zerus's own and the team's committed Codex hooks",
        "body":format!("Hooks to trust: {}", grant.len()),"options":[]}]})
}

#[cfg(test)]
mod tests;
