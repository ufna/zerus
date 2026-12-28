use super::*;
use crate::desktop::teams::{
    launch::Runtime,
    ledger::{Ledger, Row, State, BRANCH},
};
use crate::teams::{ops::tests::TEAM, store::Store};

struct ClearSpawn;
impl Drop for ClearSpawn {
    fn drop(&mut self) {
        child::FIXTURE_SPAWN.with(|slot| slot.borrow_mut().take());
    }
}

/// Keep the real worktree check, final child admission, launch ledger and
/// native observation. Only the admitted child's reply is simulated.
#[test]
fn after_a_lost_launch_reply_restart_binds_only_the_original_and_never_spawns_again() {
    for (crash, changed, replaced) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, false, true),
    ] {
        let mut f = Records::new();
        let state = f.native.config.state.clone();
        let team = f.h.store.team(TEAM).unwrap().unwrap();
        let lead = &team.lead;
        // The start marker names an ID whose session file has not arrived.
        let sid = f.record["session_id"].as_str().unwrap().to_owned();
        std::fs::remove_file(state.join("sessions").join(format!("{sid}.json"))).unwrap();
        let mut branch = Row::new(&team, BRANCH, "first", State::BranchDone);
        branch.branch = Some(BranchPlan::of(&team, f.p.placement.clone()));
        let mut row = Row::new(&team, lead, "first", State::WorktreeVerify);
        row.original = f.p.launch_id.clone();
        row.plan = Some(f.p.clone());
        let mut ledger = Ledger::open(&state).unwrap();
        assert!(ledger.insert(&branch, 1).unwrap());
        assert!(ledger.insert(&row, 1).unwrap());
        drop(ledger);
        let saved = || {
            Ledger::open(&state)
                .unwrap()
                .get(TEAM, lead)
                .unwrap()
                .unwrap()
        };

        let launch = f.p.launch_id.clone();
        let spawned = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = spawned.clone();
        let _clear = ClearSpawn;
        child::FIXTURE_SPAWN.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |_, args, _| {
                assert!(args.windows(2).any(|pair| pair == ["--launch-id", &launch]));
                assert!(!seen.replace(true), "repeated an admitted child");
                Ended::Unknown("team_child_unobserved")
            }));
        });
        let mut runtime = Runtime::open(&state, &team.home, "first").unwrap();
        for expected in [
            State::WorktreeDone,
            State::LaunchIntent,
            State::LaunchUnknown,
        ] {
            runtime
                .tick(&mut f.h.store, &mut f.native, TEAM, 100)
                .unwrap();
            assert_eq!(saved().state, expected);
        }
        assert!(spawned.get());
        drop(runtime);
        if crash {
            // Simulate process loss before the last transaction reached disk.
            // Neither a reply nor its observation deadline survived.
            let mut lost = saved();
            lost.state = State::LaunchIntent;
            lost.problem = None;
            lost.unknown_until = 0;
            Ledger::open(&state).unwrap().save(&mut lost, 101).unwrap();
        }
        let original = saved();
        f.h.store = Store::open(&state).unwrap();
        let mut replacement = Runtime::open(&state, &team.home, "second").unwrap();
        replacement
            .tick(&mut f.h.store, &mut f.native, TEAM, 200)
            .unwrap();
        if crash {
            let recovered = saved();
            assert_eq!(recovered.state, State::LaunchUnknown);
            assert_eq!(recovered.unknown_until, 200 + 5 * 60_000);
            drop(replacement);
            replacement = Runtime::open(&state, &team.home, "third").unwrap();
            replacement
                .tick(&mut f.h.store, &mut f.native, TEAM, 201)
                .unwrap();
        }
        let waiting = saved();
        assert_eq!(waiting.state, State::LaunchUnknown);
        assert_eq!(
            waiting.unknown_until,
            if crash {
                300_200
            } else {
                original.unknown_until
            }
        );
        assert!(waiting.retry_at > 200 && waiting.retry_at < waiting.unknown_until);
        assert!(f
            .h
            .store
            .member(TEAM, lead)
            .unwrap()
            .unwrap()
            .session
            .is_none());

        // A label fallback with the right launch, account and checkout
        // must not substitute a different session for the allocated one.
        if changed {
            use sha2::{Digest, Sha256};
            use std::os::unix::fs::PermissionsExt;
            let label = "claude/example/original";
            let path = state.join(format!("{:x}.json", Sha256::digest(label.as_bytes())));
            let mut foreign = f.record.clone();
            foreign.as_object_mut().unwrap().remove("layout");
            foreign["name"] = json!(label);
            foreign["session_id"] = json!(uuid::Uuid::new_v4().to_string());
            std::fs::write(&path, foreign.to_string()).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        } else {
            f.write();
            if replaced {
                substitute(&f.p.placement);
            }
        }
        replacement
            .tick(&mut f.h.store, &mut f.native, TEAM, waiting.retry_at)
            .unwrap();
        let result = saved();
        assert_eq!(result.original, original.original);
        assert_eq!(result.plan, original.plan);
        let member = f.h.store.member(TEAM, lead).unwrap().unwrap();
        let handle = f.h.store.member_handle(TEAM, lead).unwrap();
        if changed || replaced {
            assert_eq!(result.state, State::Blocked);
            assert_eq!(result.problem.unwrap().code, code::DELIVERY_UNCERTAIN);
            assert!(result.observed.is_none() && member.session.is_none() && handle.is_none());
        } else {
            assert_eq!(result.state, State::Bound);
            assert_eq!(
                member.session.unwrap().session_id,
                format!("launch_id:{}", f.p.launch_id)
            );
            let handle = handle.unwrap();
            assert_eq!(handle.launch, f.p.launch_id);
            assert_eq!(handle.session_id, sid);
            assert_eq!(f.record["run_id"], result.observed.unwrap().run_id);
            assert!(f.h.store.cards(TEAM, 1, None).unwrap().rows.is_empty());
        }
    }
}

fn substitute(p: &Placement) {
    let path = Path::new(&p.destination);
    let original = path.with_extension("prior");
    std::fs::rename(path, &original).unwrap();
    std::fs::create_dir(path).unwrap();
    std::fs::copy(original.join(".git"), path.join(".git")).unwrap();
}

#[test]
fn an_edit_cannot_recertify_a_replacement_with_the_same_git_entry_and_legacy_receipt() {
    let mut f = Records::new();
    let state = &f.native.config.state.clone();
    let tree = f.native.verify_worktree(&f.p).unwrap();
    let mut ledger = Ledger::open(state).unwrap();
    assert!(observation::hold(&f.native.config, &f.p, &tree, true).is_err());
    assert!(ledger.record_checkout(&f.p, &tree).unwrap());
    let pins = observation::hold(&f.native.config, &f.p, &tree, true).unwrap();
    let mut next = f.p.clone();
    next.launch_id = uuid::Uuid::new_v4().to_string();
    std::fs::write(Path::new(&tree.path).join("edit"), "hello").unwrap();
    assert!(pins.iter().all(Pin::current));
    assert!(ledger.record_reuse(&next, &tree, &f.p.launch_id).unwrap());
    substitute(&next.placement);
    assert!(!pins.iter().all(Pin::current));
    // The test fixture intentionally has a pre-directory-ID receipt.
    assert_eq!(f.native.verify_worktree(&next).unwrap(), tree);
    assert!(
        matches!(f.native.launch(&next, &tree, "never"), Effect::Refused(p) if p.code == code::DELIVERY_UNCERTAIN)
    );
    next.launch_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        ledger
            .record_reuse(&next, &tree, &f.p.launch_id)
            .unwrap_err()
            .code,
        code::DELIVERY_UNCERTAIN
    );
    assert!(ledger
        .checkout(&next.team, &next.member, &next.launch_id)
        .unwrap()
        .is_none());
}

#[test]
fn the_original_branch_is_required_at_spawn_but_members_can_work_on_other_branches() {
    let f = Records::new();
    let state = &f.native.config.state;
    let (tree, owner) = observation::owned(&f.native.config, &f.p.placement).unwrap();
    Ledger::open(state)
        .unwrap()
        .record_checkout(&f.p, &tree)
        .unwrap();
    let pins = observation::hold(&f.native.config, &f.p, &tree, true).unwrap();
    let head = Path::new(owner["metadata"].as_str().unwrap()).join("HEAD");
    std::fs::write(head, "ref: refs/heads/different\n").unwrap();
    assert!(!pins.iter().all(Pin::current));
    assert!(Pin::checkout(state, &owner, Some(&f.p.placement.branch)).is_err());
    assert!(Pin::checkout(state, &owner, None).is_ok());
}
