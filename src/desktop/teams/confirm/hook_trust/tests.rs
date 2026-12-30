use super::*;
use std::path::PathBuf;

#[test]
fn many_uncovered_hooks_are_named_within_a_bound() {
    let names: Vec<String> = (0..9).map(|n| format!("user x stop (other {n})")).collect();
    let text = named(&names);
    assert!(text.starts_with("user x stop (other 0); "), "{text}");
    assert!(text.ends_with("(other 4); and 4 more"), "{text}");
    assert_eq!(
        named(&names[..2]),
        "user x stop (other 0); user x stop (other 1)"
    );
}

/// The project file must be the base commit's, byte for byte, in the
/// member's worktree or in the main checkout Codex reads for a linked one.
#[test]
fn a_project_hook_file_is_covered_only_as_the_base_commit_has_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = crate::platform::canonical(temp.path()).unwrap();
    let git = |at: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(at)
            .args([
                "-c",
                "user.email=review@example.invalid",
                "-c",
                "user.name=review",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let main = root.join("repo");
    std::fs::create_dir_all(main.join(".codex")).unwrap();
    git(&main, &["init", "-q"]);
    std::fs::write(main.join(".codex/hooks.json"), "{\"hooks\":{}}\n").unwrap();
    std::fs::write(main.join("README"), "fixture\n").unwrap();
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "base"]);
    let base = git(&main, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&main, &["worktree", "add", "-q", "--detach", "../member"]);
    let member = root.join("member");
    let check = |path: &Path| committed(path, &member, Some(&main), &base).unwrap();
    assert!(check(&member.join(".codex/hooks.json")));
    assert!(check(&main.join(".codex/hooks.json")));
    // A member edits its worktree's hooks: no longer the base's.
    std::fs::write(
        member.join(".codex/hooks.json"),
        "{\"hooks\":{\"Stop\":[]}}\n",
    )
    .unwrap();
    assert!(!check(&member.join(".codex/hooks.json")));
    // The main checkout moved on after the base.
    std::fs::write(
        main.join(".codex/hooks.json"),
        "{\"hooks\":{\"Stop\":[]}}\n",
    )
    .unwrap();
    git(&main, &["commit", "-qam", "later"]);
    assert!(!check(&main.join(".codex/hooks.json")));
    // A file the base commit does not have, or outside `.codex`.
    std::fs::write(member.join(".codex/config.toml"), "[hooks]\n").unwrap();
    assert!(!check(&member.join(".codex/config.toml")));
    assert!(!check(&member.join("README")));
    assert!(!check(&root.join("elsewhere/.codex/hooks.json")));
    // A symlink spelling of the worktree is the worktree.
    let spelling = root.join("spelling");
    std::os::unix::fs::symlink(&member, &spelling).unwrap();
    std::fs::write(member.join(".codex/hooks.json"), "{\"hooks\":{}}\n").unwrap();
    assert!(check(&spelling.join(".codex/hooks.json")));
}

fn fixture_grant() -> Grant {
    let answer: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/codex-hooks-list-0.170.0.json"
    ))
    .unwrap();
    answer["result"]["data"][0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                h["key"].as_str().unwrap().to_owned(),
                h["currentHash"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn start<'a>(home: &'a Path) -> Start<'a> {
    Start {
        team: "team-1",
        member: "m1",
        person: "person-1",
        machine: "machine-1",
        launch: "launch-1",
        session: "codex/example/m1",
        run: "run-1",
        conversation: "conversation-1",
        folder: "/work/repository",
        base: "0123456789abcdef0123456789abcdef01234567",
        home,
    }
}

/// The journal's record of a pre-trust, as `before_start` writes it, is the
/// hook kind's own question: admitted only by that kind, only for Codex, with
/// no answer and its own category, once for the same keys and hashes; a new
/// run's record without a conversation is admitted too.
#[test]
fn the_journal_record_is_the_hook_kinds_own_question() {
    use crate::approval_log::{self, TeamKind};
    let dir = tempfile::tempdir().unwrap();
    let mut db = approval_log::open(&dir.path().join("audit")).unwrap();
    let grant = fixture_grant();
    let payload = |start: &Start, grant: &Grant, provider: &str| {
        json!({"host":start.machine,"session":start.session,"provider":provider,
            "question":journal_question(start, grant)})
    };
    let resumed = start(Path::new("/work/account"));
    let mut launched = start(Path::new("/work/account"));
    launched.run = "launch-1";
    launched.conversation = "";
    for s in [&resumed, &launched] {
        let p = payload(s, &grant, "codex");
        assert_eq!(p["question"]["hooks"].as_array().unwrap().len(), 8);
        assert_eq!(approval_log::begin(&mut db, &p).unwrap()["eligible"], false);
        assert_eq!(
            approval_log::begin_child(&mut db, p.clone(), true).unwrap()["eligible"],
            false
        );
        assert_eq!(
            approval_log::begin_team(&mut db, &p, TeamKind::FolderTrust).unwrap()["eligible"],
            false
        );
        for provider in ["claude", "kimi"] {
            assert_eq!(
                approval_log::begin_team(
                    &mut db,
                    &payload(s, &grant, provider),
                    TeamKind::HookTrust
                )
                .unwrap()["eligible"],
                false
            );
        }
        let reserved = approval_log::begin_team(&mut db, &p, TeamKind::HookTrust).unwrap();
        assert_eq!(
            (reserved["fresh"].clone(), reserved["answers"].clone()),
            (json!(true), json!([]))
        );
        assert_eq!(
            approval_log::begin_team(&mut db, &p, TeamKind::HookTrust).unwrap()["fresh"],
            false
        );
    }
    // Another set of hashes is another record.
    let mut other = grant.clone();
    other[0].1 = "sha256:other".into();
    assert_eq!(
        approval_log::begin_team(
            &mut db,
            &payload(&resumed, &other, "codex"),
            TeamKind::HookTrust
        )
        .unwrap()["fresh"],
        true
    );
    for (what, change) in [
        (
            "an answerable question",
            (|q: &mut Value| q["can_answer"] = json!(true)) as fn(&mut Value),
        ),
        ("Codex's own card", |q| {
            q["source"] = json!("codex_hooks_trust")
        }),
        ("an ordinary child launch", |q| {
            q["source"] = json!("child_hook_trust")
        }),
        ("no hooks", |q| q["hooks"] = json!([])),
        ("a hook without its hash", |q| {
            q["hooks"][0] = json!({"key": q["hooks"][0]["key"]})
        }),
        ("a hash of another kind", |q| {
            q["hooks"][0]["hash"] = json!("md5:x")
        }),
        ("an extra field", |q| q["hooks"][0]["trusted"] = json!(true)),
        ("another identity", |q| {
            q["question_id"] = json!("trust:launch-1")
        }),
        ("another item", |q| q["questions"][0]["id"] = json!("trust")),
    ] {
        let mut p = payload(&resumed, &grant, "codex");
        change(&mut p["question"]);
        assert_eq!(
            approval_log::begin_team(&mut db, &p, TeamKind::HookTrust).unwrap()["eligible"],
            false,
            "{what}"
        );
    }
    let mut saved = db
        .prepare("SELECT question FROM attempts ORDER BY id")
        .unwrap();
    let categories: Vec<Value> = saved
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|raw| serde_json::from_str::<Value>(&raw.unwrap()).unwrap()["categories"].clone())
        .collect();
    assert_eq!(categories, vec![json!(["team_hook_trust"]); 3]);
}

/// The journal record as the desktop client reads it (zerus-f67qp review):
/// committed as the fixture client/core's detail test reads, whose output the
/// Russian journal test reads in turn. Regenerate with
/// HGS_F67QP_WRITE_FIXTURE set.
#[test]
fn the_journal_record_is_the_committed_client_fixture() {
    let grant = fixture_grant();
    let home = PathBuf::from("/work/account");
    let produced = json!({
        "question": journal_question(&start(&home), &grant),
        "approved_detail": SAVED,
        "unknown_detail": NOT_SAVED,
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/team-hook-trust-record.json"
    );
    if std::env::var_os("HGS_F67QP_WRITE_FIXTURE").is_some() {
        std::fs::write(
            path,
            serde_json::to_string_pretty(&produced).unwrap() + "\n",
        )
        .unwrap();
    }
    let committed: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        produced, committed,
        "the journal record drifted; regenerate with HGS_F67QP_WRITE_FIXTURE"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run with the isolated Codex app-server fixture"]
fn native_prestart_writes_the_exact_hook_audit_and_never_repeats_it() {
    assert_eq!(
        std::env::var("HGS_F67QP_ISOLATED_NATIVE").as_deref(),
        Ok("1")
    );
    let temp = tempfile::tempdir().unwrap();
    let root = crate::platform::canonical(temp.path()).unwrap();
    let config = crate::config::Config {
        home: root.to_str().unwrap().to_owned(),
        dir: root.join("config"),
        state: root.join("state"),
        selves: vec![],
        peers: vec![],
        base_peers: vec![],
        peers_from_environment: false,
        machines: Default::default(),
        tab: false,
        tab_colors: String::new(),
    };
    for (member, account, session) in [
        ("lead", "zt-codex", "teams-fixture-lead"),
        ("m1", "zt-codex-member", "teams-fixture-m1-zt-dev"),
        ("revoked", "zt-codex-revoked", "teams-fixture-revoked"),
    ] {
        let launch = uuid::Uuid::new_v4().to_string();
        let home = root.join(account);
        let folder = root.join(member);
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&folder).unwrap();
        let settings = home.join("config.toml");
        std::fs::write(&settings, "[features]\nplugins = false\n").unwrap();
        let start = Start {
            team: "fixture-team",
            member,
            person: "fixture-person",
            machine: "fixture-machine",
            launch: &launch,
            session,
            run: &launch,
            conversation: "",
            folder: folder.to_str().unwrap(),
            base: "",
            home: &home,
        };

        crate::state::install_codex_hooks(&home, "codex").unwrap();
        let prepared = prepare(&home, &folder, None, "").unwrap();
        // The fresh account receives the 11 common events plus Codex Interrupt.
        assert_eq!(prepared.grant().len(), 12);
        assert!(prepared.uncovered().is_empty());
        let grant = prepared.grant().clone();
        drop(prepared);
        if member == "revoked" {
            // Withdraw the authority after native inspection and reservation,
            // immediately before the account write. No retry can spend it.
            let audit = crate::approval_log::open(&config.state.join("approval-audit")).unwrap();
            let status = || {
                audit.query_row(
                    "SELECT status FROM attempts WHERE session=?1",
                    [session],
                    |r| r.get::<_, String>(0),
                )
            };
            let before = std::fs::read(&settings).unwrap();
            assert!(matches!(
                before_start(&config, &start, || matches!(
                    status(),
                    Err(rusqlite::Error::QueryReturnedNoRows)
                )),
                Pretrust::Unknown(_)
            ));
            assert_eq!(status().unwrap(), "unknown");
            assert_eq!(before_start(&config, &start, || true), Pretrust::Repeated);
            assert_eq!(std::fs::read(&settings).unwrap(), before);
            continue;
        }
        assert_eq!(
            before_start(&config, &start, || true),
            Pretrust::Trusted(grant.len())
        );

        let stored = hooks::config(&home).unwrap();
        assert_eq!(stored["hooks"]["state"].as_object().unwrap().len(), 12);
        for (key, hash) in &grant {
            assert_eq!(stored["hooks"]["state"][key]["trusted_hash"], hash.as_str());
        }
        assert_eq!(before_start(&config, &start, || true), Pretrust::Nothing);

        let audit = crate::approval_log::open(&config.state.join("approval-audit")).unwrap();
        let (provider, session, status, detail, raw): (String, String, String, String, String) =
            audit
                .query_row(
                    "SELECT provider,session,status,detail,question FROM attempts WHERE session=?1",
                    [session],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .unwrap();
        assert_eq!(
            (
                provider.as_str(),
                session.as_str(),
                status.as_str(),
                detail.as_str()
            ),
            ("codex", start.session, "approved", SAVED),
        );
        let row: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(row["question"], journal_question(&start, &grant));
        assert_eq!(row["categories"], json!(["team_hook_trust"]));
        assert_eq!(row["answers"], json!([]));
        assert!(row.get("scope").is_none());
        println!(
            "ZERUS_HOOK_TRUST_NATIVE={}",
            json!({"provider": provider, "status": status, "detail": detail, "saved_question": row["question"],
                   "source": row["question"]["source"], "categories": row["categories"], "answers": row["answers"],
                   "scope": null, "trusted_hashes": stored["hooks"]["state"], "member": member, "account": account,
                   "session": session, "launch": launch, "saved_toml": std::fs::read_to_string(settings).unwrap()})
        );
    }
    let audit = crate::approval_log::open(&config.state.join("approval-audit")).unwrap();
    let count: usize = audit
        .query_row("SELECT count(*) FROM attempts", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 3);
}
