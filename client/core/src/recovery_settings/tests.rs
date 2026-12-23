// Mirrors tray/tests/test_sessionswindow.cpp sharedRecoverySyncCatchesUpOfflinePeer
// and recoverySettingsValidateAndSaveForSelectedMachine.
use super::*;

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn latest() -> Map<String, Value> {
    map(json!({
        "version": 3, "revision": 4, "writer": "local-writer", "enabled": false, "service": true,
        "network": true, "rate_limit": true, "session_limit": true, "session_limit_mode": "interval",
        "delays": [15, 30, -1], "schedules": {"network": [5, 0], "session_limit": [600, 0]},
    }))
}

fn envelope(policy: &Map<String, Value>) -> Map<String, Value> {
    map(json!({"order": [policy["revision"], policy["writer"]], "policy": policy}))
}

/// This computer's card: it runs agents unless `local_sessions` says not.
fn card(local_sessions: Option<bool>) -> MachineMeta {
    MachineMeta {
        local_sessions,
        ..MachineMeta::default()
    }
}

/// A sync whose computer is known, as after the fleet's first listing.
fn known(stored: &str) -> RecoverySync {
    let mut sync = RecoverySync::new(stored);
    assert!(tick(&mut sync, Some(&card(None)), None, false).is_empty());
    sync
}

fn read_local(sync: &mut RecoverySync) {
    let get = calls(&sync.refresh()).remove(0);
    assert!(get.host.is_empty());
    assert_eq!(get.op, Op::Get);
    sync.answered(get.id, Ok(envelope(&latest())));
}

fn calls(effects: &[Effect]) -> Vec<Call> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Call(call) => Some(call.clone()),
            Effect::Persist(_) => None,
        })
        .collect()
}

/// Answers every call: `get` with the machine's policy, `sync` taking the
/// incoming one when newer, as hgs does; an offline machine fails.
struct Machines {
    policies: BTreeMap<String, Map<String, Value>>,
    offline: Vec<String>,
    persisted: Vec<String>,
}

impl Machines {
    fn run(&mut self, sync: &mut RecoverySync, mut effects: Vec<Effect>) {
        while let Some(effect) = effects.pop() {
            let call = match effect {
                Effect::Call(call) => call,
                Effect::Persist(text) => {
                    self.persisted.push(text);
                    continue;
                }
            };
            let reply = if self.offline.contains(&call.host) {
                Err("ssh: connect to host mac port 22: Connection refused".to_owned())
            } else {
                let current = self.policies[&call.host].clone();
                if call.op == Op::Sync
                    && compare(&envelope(&call.data), &envelope(&current)) == Ordering::Greater
                {
                    self.policies.insert(call.host.clone(), call.data.clone());
                }
                Ok(envelope(&self.policies[&call.host]))
            };
            effects.extend(sync.answered(call.id, reply));
        }
    }
}

#[test]
fn an_offline_peer_catches_up_and_a_newer_peer_wins() {
    let mut older = latest();
    older.insert("revision".into(), json!(2));
    older.insert("writer".into(), json!("peer"));
    let mut machines = Machines {
        policies: [(String::new(), latest()), ("mac".to_owned(), older)]
            .into_iter()
            .collect(),
        offline: vec!["mac".into()],
        persisted: Vec::new(),
    };
    let mut sync = known("");
    let effects = sync.set_peers(vec!["mac".into()]);
    assert_eq!(calls(&effects).len(), 2);
    machines.run(&mut sync, effects);
    assert!(!sync.busy());
    assert_eq!(sync.envelope()["policy"], json!(latest()));
    assert_eq!(sync.counts(), [1, 2]);
    let form = form(sync.envelope()).unwrap();
    assert_eq!(form.session_limit_mode, "interval");
    assert_eq!(form.delays["session_limit"], "600, 0");
    assert_eq!(machines.persisted.len(), 1);

    machines.offline.clear();
    let effects = sync.refresh();
    machines.run(&mut sync, effects);
    assert_eq!(machines.policies["mac"], latest());
    assert_eq!(sync.status(), "2 of 2 computers synced");

    let mut newer = latest();
    newer.insert("revision".into(), json!(5));
    newer.insert("writer".into(), json!("remote-writer"));
    newer.insert("service".into(), json!(false));
    machines.policies.insert("mac".into(), newer.clone());
    let effects = sync.refresh();
    machines.run(&mut sync, effects);
    assert_eq!(machines.policies[""], newer);

    let stale = envelope(&latest());
    assert!(sync.save(latest(), &stale).is_empty());
    assert!(sync.error().contains("another Zerus"));
}

#[test]
fn the_form_loads_qts_defaults_and_saves_the_base_policy_with_the_changes() {
    let base = map(
        json!({"order": [7, "writer"], "policy": {"version": 2, "revision": 7, "writer": "writer",
        "enabled": false, "enabled_at": 0, "service": true, "network": true, "rate_limit": true,
        "delays": [15, 30, 60, 300]}}),
    );
    let mut form = form(&base).unwrap();
    assert!(!form.enabled);
    assert_eq!(form.delays["network"], "15, 30, 60, 300, -1");
    assert!(form.rules["session_limit"]);
    assert_eq!(form.session_limit_mode, "reset");
    assert_eq!(form.delays["session_limit"], "300, 0");

    for mode in ["reset", "interval"] {
        form.enabled = true;
        form.session_limit_mode = mode.into();
        if mode == "interval" {
            form.delays.insert("session_limit".into(), "600, 0".into());
        }
        form.delays.insert("network".into(), "0".into());
        assert!(policy(&base, &form)
            .unwrap_err()
            .starts_with("Use 1–16 values"));
        form.delays.insert("network".into(), "5, 20, 0".into());
        let saved = policy(&base, &form).unwrap();
        assert_eq!(saved["enabled"], true);
        assert_eq!(saved["revision"], 7);
        assert_eq!(saved["writer"], "writer");
        assert_eq!(saved["enabled_at"], 0);
        assert_eq!(saved["version"], 3);
        assert_eq!(saved["session_limit"], true);
        assert_eq!(saved["session_limit_mode"], mode);
        let session = if mode == "interval" { 600 } else { 300 };
        assert_eq!(saved["schedules"]["session_limit"], json!([session, 0]));
        assert_eq!(saved["schedules"]["network"], json!([5, 20, 0]));
        assert_eq!(saved["schedules"]["service"], json!([15, 30, 60, 300, -1]));
    }
}

#[test]
fn delays_follow_qts_rule() {
    let valid = |text: &str| delays(text).is_some();
    assert!(valid("15, 30, 60, 300, -1"));
    assert!(valid("300, 0"));
    assert!(valid("86400"));
    assert!(valid(" +5 ,7"));
    assert!(!valid("0"));
    assert!(!valid("-1, 5"));
    assert!(!valid("15, 0, 30"));
    assert!(!valid("86401"));
    assert!(!valid("15,"));
    assert!(!valid(""));
    assert!(!valid("x"));
    assert!(!valid(&vec!["5"; 17].join(", ")));
    assert!(valid(&vec!["5"; 16].join(", ")));
}

#[test]
fn a_save_goes_to_one_reachable_machine_and_reports_its_failure() {
    let mut sync = known(&Value::Object(envelope(&latest())).to_string());
    read_local(&mut sync);
    assert_eq!(sync.envelope()["order"], json!([4, "local-writer"]));
    let base = sync.envelope().clone();
    let effects = sync.save(latest(), &base);
    let call = calls(&effects).remove(0);
    assert_eq!((call.host.as_str(), call.op), ("", Op::Set));
    assert!(!sync.can_save());
    assert!(sync.save(latest(), &base).is_empty());
    assert_eq!(sync.error(), "A save is already in progress.");
    sync.answered(
        call.id,
        Err("Recovery settings changed on this machine; reload them".into()),
    );
    assert_eq!(
        sync.error(),
        "Recovery settings changed on this machine; reload them"
    );

    // A control-only computer saves to a reachable peer, and without one cannot.
    let mut control = RecoverySync::new(&Value::Object(envelope(&latest())).to_string());
    let effects = tick(&mut control, Some(&card(Some(false))), None, true);
    assert!(effects.is_empty());
    assert_eq!(
        control.status(),
        "Add a remote machine in Machines to configure automatic recovery; this computer runs no agents."
    );
    control.set_local_sessions_offered(true);
    assert!(control
        .status()
        .starts_with("To configure automatic recovery, enable local sessions"));
    assert!(control.save(latest(), &base).is_empty());
    assert_eq!(
        control.error(),
        "Connect one computer that runs agents to save changes."
    );
    let effects = control.set_peers(vec!["mac".into(), String::new(), "mac".into()]);
    let read = calls(&effects);
    assert_eq!(read.len(), 1);
    control.answered(read[0].id, Ok(envelope(&latest())));
    assert_eq!(control.status(), "1 of 1 computers synced");
    let call = calls(&control.save(latest(), &base)).remove(0);
    assert_eq!((call.host.as_str(), call.op), ("mac", Op::Set));
}

#[test]
fn an_older_hgs_is_named_and_a_stored_policy_must_be_whole() {
    let mut sync = known(r#"{"order": [1], "policy": {}}"#);
    assert!(sync.envelope().is_empty());
    assert!(form(sync.envelope()).is_none());
    let call = calls(&sync.refresh()).remove(0);
    sync.answered(call.id, Ok(map(json!({"enabled": true}))));
    assert_eq!(sync.counts(), [0, 1]);
    assert!(!sync.can_save());
}

#[test]
fn calls_and_answers_read_as_hgs_client_reads_them() {
    let call = Call {
        id: 1,
        host: "mac".into(),
        op: Op::Sync,
        data: latest(),
    };
    let invocation = invocation(&call);
    assert_eq!(invocation.args, ["@mac", "recovery", "sync"]);
    assert_eq!(invocation.timeout, Duration::from_secs(25));
    let sent: Value = serde_json::from_slice(invocation.stdin.as_ref().unwrap()).unwrap();
    assert_eq!(sent, json!(latest()));
    let local = invocation_of(Op::Get);
    assert_eq!(local.args, ["recovery", "get"]);
    assert_eq!(local.timeout, Duration::from_secs(10));
    assert!(local.stdin.is_none());

    assert_eq!(
        answer(Exit::TimedOut).unwrap_err(),
        "Recovery request timed out. Reload its state before trying again."
    );
    assert_eq!(
        answer(Exit::Code {
            code: 1,
            stdout: Vec::new(),
            stderr: "  ".into()
        })
        .unwrap_err(),
        "Could not update recovery. Reload its state."
    );
    assert_eq!(
        answer(Exit::Code {
            code: 1,
            stdout: Vec::new(),
            stderr: " reload them \n".into()
        })
        .unwrap_err(),
        "reload them"
    );
    assert_eq!(
        answer(Exit::Code {
            code: 0,
            stdout: b"[1]".to_vec(),
            stderr: String::new()
        })
        .unwrap_err(),
        "Invalid recovery response"
    );
    assert_eq!(
        answer(Exit::Code {
            code: 0,
            stdout: br#"{"order":[1,"w"],"policy":{}}"#.to_vec(),
            stderr: String::new()
        })
        .unwrap()["order"],
        json!([1, "w"])
    );
}

fn invocation_of(op: Op) -> Invocation {
    invocation(&Call {
        id: 1,
        host: String::new(),
        op,
        data: Map::new(),
    })
}

#[test]
fn nothing_is_read_or_written_before_this_computer_is_known() {
    // The seeded policy is newer than anything a console holds.
    let stored = Value::Object(envelope(&latest())).to_string();
    let mut sync = RecoverySync::new(&stored);
    assert!(sync.refresh().is_empty());
    assert!(sync.save(latest(), &envelope(&latest())).is_empty());
    assert!(tick(&mut sync, None, Some(vec!["mac".into()]), true).is_empty());
    // A control console: its first known tick reads only the peers, and
    // never syncs to itself (Qt's controlOnlyComputerKeepsRecoveryOnRemoteMachines).
    let effects = tick(
        &mut sync,
        Some(&card(Some(false))),
        Some(vec!["mac".into()]),
        true,
    );
    let read = calls(&effects);
    assert_eq!(
        read.iter()
            .map(|call| call.host.as_str())
            .collect::<Vec<_>>(),
        ["mac"]
    );
    let mut older = latest();
    older.insert("revision".into(), json!(1));
    let next = sync.answered(read[0].id, Ok(envelope(&older)));
    let synced = calls(&next);
    assert_eq!(
        synced
            .iter()
            .map(|call| (call.host.as_str(), call.op))
            .collect::<Vec<_>>(),
        [("mac", Op::Sync)]
    );
    assert!(calls(&tick(
        &mut sync,
        Some(&card(Some(false))),
        Some(vec!["mac".into()]),
        true
    ))
    .iter()
    .all(|call| !call.host.is_empty()));
}

#[test]
fn the_page_offers_nothing_before_this_computer_is_known() {
    let stored = Value::Object(envelope(&latest())).to_string();
    let sync = RecoverySync::new(&stored);
    assert!(!sync.known());
    assert!(!sync.has_machines());
    assert!(!sync.can_save());
    assert_eq!(sync.status(), "");
    let mut sync = known(&stored);
    assert!(sync.has_machines());
    assert!(
        !sync.can_save(),
        "a historical cache alone is not a write target"
    );
    read_local(&mut sync);
    assert!(sync.can_save());
}

#[test]
fn a_card_that_never_comes_is_assumed_to_keep_local_sessions() {
    // No hgs, or a watch that keeps failing: after the wait the service goes
    // by Qt's default and reads this computer.
    let mut sync = RecoverySync::new("");
    let before = assumed_card(None, CARD_WAIT - Duration::from_secs(1), false);
    assert!(before.is_none());
    assert!(tick(&mut sync, before.as_ref(), None, true).is_empty());
    let after = assumed_card(None, CARD_WAIT, false);
    let read = calls(&tick(&mut sync, after.as_ref(), None, true));
    assert_eq!(
        read.iter()
            .map(|call| (call.host.as_str(), call.op))
            .collect::<Vec<_>>(),
        [("", Op::Get)]
    );
    // A card that arrives is always the one used, and one that came and
    // went (the fleet stopping) is never replaced by the assumption.
    let console = card(Some(false));
    assert_eq!(
        assumed_card(Some(console.clone()), CARD_WAIT, true),
        Some(console)
    );
    assert_eq!(assumed_card(None, CARD_WAIT * 10, true), None);
}

#[test]
fn a_console_alone_names_machines_as_qt_does() {
    let mut sync = RecoverySync::new("");
    tick(&mut sync, Some(&card(Some(false))), Some(Vec::new()), true);
    // Qt's controlOnlyComputerAloneExplainsRecovery: no session host offered.
    assert_eq!(
        sync.status(),
        "Add a remote machine in Machines to configure automatic recovery; this computer runs no agents."
    );
    let windows = MachineMeta {
        local_sessions: Some(false),
        platform: Some("windows".into()),
        local_host: Some(crate::machine::LocalHost {
            state: Some("stopped".into()),
            ..Default::default()
        }),
        ..MachineMeta::default()
    };
    tick(&mut sync, Some(&windows), Some(Vec::new()), true);
    assert!(sync
        .status()
        .starts_with("To configure automatic recovery, enable local sessions"));
}

#[test]
fn a_host_whose_read_failed_is_not_synced_and_equal_orders_are_left() {
    let mut sync = known("");
    let effects = sync.set_peers(vec!["mac".into(), "pc".into()]);
    let mut older = latest();
    older.insert("revision".into(), json!(1));
    for call in calls(&effects) {
        let copy = match call.host.as_str() {
            "mac" => older.clone(),
            _ => latest(),
        };
        sync.answered(call.id, Ok(envelope(&copy)));
    }
    // mac held an older copy and was synced once; now its read fails.
    let effects = sync.refresh();
    let mut followups = Vec::new();
    for call in calls(&effects) {
        let reply = match call.host.as_str() {
            "mac" => {
                Err("Recovery request timed out. Reload its state before trying again.".to_owned())
            }
            _ => Ok(envelope(&latest())),
        };
        followups.extend(calls(&sync.answered(call.id, reply)));
    }
    // No sync to mac (its read failed), none to the hosts at the same order.
    assert!(followups.is_empty(), "{followups:?}");
}

#[test]
fn a_timed_out_save_is_not_sent_again() {
    let mut sync = known(&Value::Object(envelope(&latest())).to_string());
    read_local(&mut sync);
    let base = sync.envelope().clone();
    let set = calls(&sync.save(latest(), &base)).remove(0);
    let after = sync.answered(
        set.id,
        Err("Recovery request timed out. Reload its state before trying again.".into()),
    );
    assert!(calls(&after).iter().all(|call| call.op != Op::Set));
    assert_eq!(
        sync.error(),
        "Recovery request timed out. Reload its state before trying again."
    );
    let read = sync.refresh();
    assert!(calls(&read).iter().all(|call| call.op == Op::Get));
}

#[test]
fn priority_round_trips_independently_of_recovery_enabled() {
    let mut current = latest();
    current.insert(
        "account_priority".into(),
        json!({
            "global":{"codex":{"order":["a","b"],"switch_on_limit":true}},
            "projects":{"p":{"codex":{"order":[],"switch_on_limit":false}}}
        }),
    );
    let base = envelope(&current);
    let mut settings = form(&base).unwrap();
    assert!(!settings.enabled);
    assert_eq!(
        policy(&base, &settings).unwrap()["account_priority"],
        current["account_priority"]
    );
    settings.account_priority = Default::default();
    assert!(!policy(&base, &settings)
        .unwrap()
        .contains_key("account_priority"));
}

#[test]
fn shared_save_preserves_paused_project_routes_and_consent() {
    let mut current = latest();
    current.insert("account_priority".into(),json!({
        "global":{"codex":{"order":["a","claude:b","c"],"switch_on_limit":true,"allow_agent_change":true}},
        "paused_projects":["p"],
        "projects":{"p":{"codex":{"order":["a","kimi:other"],"switch_on_limit":true,"allow_agent_change":true,"mode":"inherit"}}}
    }));
    let base = envelope(&current);
    let mut settings = form(&base).unwrap();
    settings.enabled = true;
    assert_eq!(
        policy(&base, &settings).unwrap()["account_priority"],
        current["account_priority"]
    );
}

#[test]
fn saves_do_not_wait_for_a_large_fleet_and_old_reads_cannot_undo_them() {
    let base = envelope(&latest());
    let mut sync = known(&Value::Object(base.clone()).to_string());
    read_local(&mut sync);
    let mut reads = calls(&sync.set_peers((0..500).map(|i| format!("peer{i:03}")).collect()));
    assert_eq!(reads.len(), 4);
    let stale = reads.remove(0);
    assert_eq!(stale.host, "");
    assert!(sync.busy() && sync.can_save());
    let set = calls(&sync.save(latest(), &base)).remove(0);
    assert_eq!(set.op, Op::Set);
    let mut newer = latest();
    newer.insert("revision".into(), json!(5));
    sync.answered(set.id, Ok(envelope(&newer)));
    sync.answered(stale.id, Ok(base.clone()));
    assert_eq!(sync.saves(), 1);
    assert!(sync.can_save());
    assert_eq!(sync.counts(), [1, 501]);
    let mut copies = 0;
    while let Some(call) = reads.pop() {
        let reply = match call.op {
            Op::Get if call.host[4..].parse::<usize>().unwrap() % 2 == 0 => Err("offline".into()),
            Op::Get => Ok(base.clone()),
            Op::Sync => {
                copies += 1;
                assert_eq!(call.data, newer);
                Ok(envelope(&newer))
            }
            Op::Set => panic!("a save cannot be repeated"),
        };
        reads.extend(calls(&sync.answered(call.id, reply)));
        assert!(reads.len() <= 3);
    }
    assert_eq!(copies, 250);
    assert_eq!(sync.counts(), [251, 501]);
    assert!(sync.status().len() < 60);
    assert!(!sync.busy());
}

#[test]
fn control_console_needs_only_one_reachable_current_peer() {
    let mut sync = RecoverySync::new("");
    let work = tick(
        &mut sync,
        Some(&card(Some(false))),
        Some(vec!["office".into(), "offline".into()]),
        true,
    );
    let host = calls(&work)
        .into_iter()
        .find(|call| call.host == "office")
        .unwrap();
    let base = envelope(&latest());
    sync.answered(host.id, Ok(base.clone()));
    assert!(sync.can_save() && sync.busy());
    let set = calls(&sync.save(latest(), &base)).remove(0);
    assert_eq!((set.host.as_str(), set.op), ("office", Op::Set));
}
