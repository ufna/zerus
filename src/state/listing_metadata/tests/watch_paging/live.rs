use super::*;
use process_index::{pins, Birth, Process};

fn live(fixture: &Fixture, name: &str) -> Value {
    let path = fixture.binding(name);
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["pid"] = json!(42);
    record["process_start"] = json!("child-start");
    record["supervisor"] = json!({"pid":41,"start":"parent-start"});
    record["pane"] = json!("%1");
    record["phase"] = json!("idle");
    let pin = pins::Pin::capture(
        &record,
        "original-boot",
        Process {
            pid: 42,
            birth: Birth::Linux(100),
        },
        Process {
            pid: 41,
            birth: Birth::Linux(90),
        },
        41,
    )
    .unwrap();
    record[pins::FIELD] = json!(pin);
    storage::atomic(&path, &record.to_string()).unwrap();
    record
}

fn write(fixture: &Fixture, record: &Value) {
    let path = fixture.binding(record["name"].as_str().unwrap());
    write_at(&fixture.state, &path, record, |publication| {
        storage::atomic_observed(&path, &record.to_string(), publication)
    })
    .unwrap();
}

fn launch(fixture: &mut Fixture) -> Value {
    let name = fixture.add(fixture.names.len());
    let mut row = live(fixture, &name);
    row["launch_id"] = json!(uuid::Uuid::new_v4());
    row["startup_kind"] = json!("new");
    row["run_identity_version"] = json!(1);
    let folder = launches::folder_in(&fixture.state);
    fs::create_dir_all(&folder).unwrap();
    let receipt = json!({
        "initial_run_id":row["run_id"], "launch_id":row["launch_id"],
        "session_id":row["session_id"], "name":name,
    });
    let path = folder.join(format!("{}.json", string(&row, "launch_id")));
    storage::atomic(&path, &receipt.to_string()).unwrap();
    row
}

fn unconfirmed(row: &Value) -> Value {
    let mut starting = row.clone();
    starting["conversation_id"] = Value::Null;
    starting["phase"] = json!("unknown");
    starting["activity"] = json!("unknown");
    starting
}

fn await_launch(fixture: &mut Fixture, starting: &Value) {
    write(fixture, starting);
    fixture.stage_next_point();
    let step = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
    assert!(step.continuing && !step.complete && step.started.is_none());
}

#[test]
fn slow_launch_keeps_absence_then_unknown_history_without_projecting_a_live_or_saved_row() {
    let mut fixture = Fixture::new(0);
    fixture.publish(0);
    let cut = fixture.reader().active_cut().unwrap().unwrap();
    let mut row = launch(&mut fixture);
    let starting = unconfirmed(&row);
    await_launch(&mut fixture, &starting);
    let pending = fixture.publish_point(&cut);
    let reader = fixture.reader();
    let old = pages::Cursor::after_cut(&cut, "");
    assert!(reader.page_limit(Some(&old), 1).unwrap().rows.is_empty());
    let page = reader.page_limit(None, 1).unwrap();
    let record = &page.rows[0].1["record"];
    assert_eq!(record["phase"], "unknown");
    assert_eq!(record["_listing"]["live_public"], false);
    assert!(!watch_source::original_launch(&launches::folder_in(&fixture.state),
        uuid::Uuid::parse_str(string(record, "session_id")).unwrap(), record));
    drop(reader);
    let applied = WatchCut::observe(&fixture.state).unwrap();
    let walking = WatchWalk::start(&fixture.state, WatchAdmission::Initial).unwrap();
    row["conversation_state"] = json!("active");
    row["active_tools"] = json!({});
    row["subagents"] = json!({});
    row["main_done"] = json!(true);
    write(&fixture, &row);
    fixture.publish_point(&pending);
    assert!(matches!(applied.saved_change(&fixture.state).unwrap(), watch::SavedChange::Rebuild));
    let Err(error) = walking.finish(&fixture.state) else { panic!("pre-conversation walk accepted") };
    assert!(publication_pending(&error));
    let reader = fixture.reader();
    let prior = reader.page_limit(Some(&pages::Cursor::after_cut(&pending, "")), 1).unwrap();
    assert_eq!(prior.rows[0].1["record"]["phase"], "unknown");
    let ready = reader.page_limit(None, 1).unwrap();
    assert_eq!(ready.rows[0].1["record"]["conversation_id"], row["conversation_id"]);
}

#[test]
fn slow_launch_rejects_unproven_start_and_conflicting_first_event() {
    for case in ["unpinned", "approval", "missing", "pin", "duplicate", "moved", "history", "mixed"] {
        let mut fixture = Fixture::new(1);
        fixture.publish(0);
        let cut = fixture.reader().active_cut().unwrap().unwrap();
        let first = fixture.names.first().unwrap().clone();
        let mut row = launch(&mut fixture);
        let mut starting = unconfirmed(&row);
        if case == "unpinned" { starting[pins::FIELD] = Value::Null; }
        if case == "approval" { starting["pending_approval"] = json!({}); }
        await_launch(&mut fixture, &starting);
        if !matches!(case, "unpinned" | "approval") {
            fixture.publish_point(&cut);
            match case {
                "missing" => fs::remove_file(launches::folder_in(&fixture.state)
                    .join(format!("{}.json", string(&row, "launch_id")))).unwrap(),
                "pin" => row[pins::FIELD]["boot"] = json!("another-boot"),
                "duplicate" => {
                    let other: Value = serde_json::from_slice(&fs::read(fixture.binding(&first)).unwrap()).unwrap();
                    row["conversation_id"] = other["conversation_id"].clone();
                }
                "moved" => row["pane"] = json!("%9"),
                "mixed" => fixture.replace_prompt(&first, "concurrent edit"),
                _ => (),
            }
            write(&fixture, &row);
            if case == "history" {
                let writer = Store::open(&fixture.state).unwrap();
                writer.db.execute("DELETE FROM source_changes", []).unwrap();
            }
        }
        fixture.stage_next_point();
        let step = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
        assert!(matches!(step.started, Some(accounting::Started::Clone(_))), "{case}: {step:?}");
    }
}

#[test]
fn launch_coalesces_startup_and_keeps_the_exact_predecessor_until_the_first_update() {
    let mut fixture = Fixture::new(8);
    fixture.publish(0);
    let cut = fixture.reader().active_cut().unwrap().unwrap();
    let applied = WatchCut::observe(&fixture.state).unwrap();
    let walking = WatchWalk::start(&fixture.state, WatchAdmission::Initial).unwrap();
    let names = fixture.names.clone();
    let mut row = launch(&mut fixture);
    let mut starting = row.clone();
    starting["conversation_id"] = json!("");
    starting["phase"] = json!("unknown");
    starting["activity"] = json!("unknown");
    write(&fixture, &starting);
    fixture.stage_next_point();
    let first = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
    assert!(first.continuing && !first.complete && first.started.is_none());
    assert_eq!(fixture.reader().active_cut().unwrap().unwrap(), cut);
    write(&fixture, &starting);
    write(&fixture, &row);
    let added = fixture.publish_point(&cut);
    assert!(matches!(applied.saved_change(&fixture.state).unwrap(), watch::SavedChange::Rebuild));
    let Err(error) = walking.finish(&fixture.state) else { panic!("pre-insertion walk was accepted") };
    assert!(publication_pending(&error));

    let reader = fixture.reader();
    let old = pages::Cursor::after_cut(&cut, "");
    let mut cursor = Some(old.clone());
    let mut seen = BTreeSet::new();
    while let Some(after) = cursor {
        let page = reader.page_limit(Some(&after), 1).unwrap();
        assert_eq!(page.rows.len(), 1);
        assert!(!page.fresh);
        assert!(seen.insert(string(&page.rows[0].1["record"], "name").to_owned()));
        cursor = page.next;
    }
    assert_eq!(seen, names);
    let page = reader.page_limit(None, 128).unwrap();
    assert!(page.fresh);
    assert_eq!(page.rows.len(), names.len() + 1);
    let value = page.rows.iter().find(|(_, v)| v["record"]["name"] == row["name"]).unwrap();
    for field in ["session_id", "launch_id", "run_id", "conversation_id"] {
        assert_eq!(value.1["record"][field], row[field]);
    }
    drop(reader);
    row["phase"] = json!("working");
    row["activity"] = json!("busy");
    write(&fixture, &row);
    fixture.publish_point(&added);
    let reader = fixture.reader();
    assert!(reader.page_limit(Some(&old), 1).is_err());
    let prior = reader.page_limit(Some(&pages::Cursor::after_cut(&added, "")), 128).unwrap();
    assert!(prior.rows.iter().any(|(_, v)| v["record"]["name"] == row["name"]
        && v["record"]["activity"] == "idle"));
}

#[test]
fn a_launch_into_an_empty_generation_requires_explicit_absence_history() {
    let mut fixture = Fixture::new(0);
    fixture.publish(0);
    let cut = fixture.reader().active_cut().unwrap().unwrap();
    let row = launch(&mut fixture);
    write(&fixture, &row);
    fixture.publish_point(&cut);
    let old = pages::Cursor::after_cut(&cut, "");
    let page = fixture.reader().page_limit(Some(&old), 1).unwrap();
    assert!(page.rows.is_empty() && page.next.is_none() && !page.fresh);
    let writer = Store::open_index(&fixture.state, store::Index::Certified).unwrap();
    // Older readers compare the first source to the literal overlay
    // before reading any page. Their Watch takes Rebuild on changed writes.
    let legacy: (bool, i64) = writer.db.query_row(
        "SELECT v.source=c.overlay,m.writes FROM point_cuts c,point_versions v,meta m WHERE c.position=1",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(legacy, (false, 1));
    for sql in ["UPDATE point_versions SET seed='broken'", "DELETE FROM point_versions"] {
        assert_eq!(writer.db.execute(sql, []).unwrap(), 1);
        assert!(fixture.reader().page_limit(Some(&old), 1).is_err());
    }
}

#[test]
fn launches_charge_the_ordinary_listing_roster_limit_and_renew_the_active_proof() {
    let mut fixture = Fixture::new(1);
    fixture.publish(0);
    let reader = pages::Reader::open_unpaged(&fixture.state).unwrap();
    let original = reader.admit(None).unwrap();
    let mut cut = original.clone();
    for step in 1..=point::PROOF_ROWS + 1 {
        let row = launch(&mut fixture);
        write(&fixture, &row);
        cut = fixture.publish_point(&cut);
        if step == 3 {
            reader.verify_end(&original).unwrap();
        }
        if step == 4 {
            let error = reader.verify_end(&original).unwrap_err();
            assert!(publication_pending(&error));
        }
    }
    assert_eq!(cut.high_water, original.high_water + point::PROOF_ROWS + 1);
    assert_eq!(fixture.reader().page_limit(None, 128).unwrap().rows.len(), fixture.names.len());
}

#[test]
fn late_launch_receipt_gets_one_fresh_admission_without_discarding_other_writes() {
    for case in ["arrived", "absent", "changed", "another"] {
        let mut fixture = Fixture::new(1);
        fixture.publish(0);
        let cut = fixture.reader().active_cut().unwrap().unwrap();
        let first = fixture.names.first().unwrap().clone();
        let row = launch(&mut fixture);
        let path = launches::folder_in(&fixture.state).join(format!("{}.json", string(&row, "launch_id")));
        let receipt = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        write(&fixture, &row);
        fixture.stage_next_point();
        let step = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
        assert!(step.continuing && !step.complete && step.started.is_none());
        assert_eq!(fixture.reader().active_cut().unwrap().unwrap(), cut);
        if case != "absent" {
            storage::atomic(&path, &receipt).unwrap();
        }
        if case == "arrived" {
            fixture.publish_point(&cut);
            continue;
        }
        if case == "changed" {
            let mut changed = row.clone();
            changed["launch_id"] = json!(uuid::Uuid::new_v4());
            write(&fixture, &changed);
        }
        if case == "another" {
            fixture.replace_prompt(&first, "concurrent edit");
        }
        fixture.stage_next_point();
        let step = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
        assert!(matches!(step.started, Some(accounting::Started::Clone(_))), "{case}: {step:?}");
    }
}

#[test]
fn launch_without_complete_identity_membership_or_writer_proof_reconciles() {
    for case in ["pin", "receipt", "duplicate", "tombstone", "unsettled", "journal", "projection", "seed", "mixed"] {
        let mut fixture = Fixture::new(3);
        let (generation, _) = fixture.publish(0);
        let first = fixture.names.first().unwrap().clone();
        let mut row = launch(&mut fixture);
        let path = fixture.binding(string(&row, "name"));
        let key = Key::at(&fixture.state, &path).unwrap();
        match case {
            "pin" => row[pins::FIELD] = Value::Null,
            "receipt" => {
                let path = launches::folder_in(&fixture.state).join(format!("{}.json", string(&row, "launch_id")));
                let mut receipt: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                receipt["initial_run_id"] = json!(uuid::Uuid::new_v4());
                storage::atomic(&path, &receipt.to_string()).unwrap();
            }
            "duplicate" => {
                let old: Value = serde_json::from_slice(&fs::read(fixture.binding(&first)).unwrap()).unwrap();
                row["conversation_id"] = old["conversation_id"].clone();
            }
            "tombstone" => {
                let writer = Store::open_index(&fixture.state, store::Index::Certified).unwrap();
                writer.db.execute("INSERT INTO sources(source,revision,tombstone) VALUES(?1,1,1)", [&key.0]).unwrap();
            }
            "mixed" => fixture.replace_prompt(&first, "separate change"),
            _ => (),
        }
        if case == "unsettled" {
            storage::atomic(&path, &row.to_string()).unwrap();
        } else {
            write(&fixture, &row);
        }
        let damage = match case {
            "journal" => Some("DELETE FROM source_changes"),
            "projection" => Some("UPDATE sources SET seed=NULL"),
            "seed" => Some("UPDATE source_changes SET seed=NULL"),
            _ => None,
        };
        if let Some(sql) = damage {
            let writer = Store::open(&fixture.state).unwrap();
            assert_eq!(writer.db.execute(sql, []).unwrap(), 1);
        }
        fixture.stage_next_point();
        let step = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work).unwrap();
        assert!(matches!(step.started, Some(accounting::Started::Clone(_))), "{case}: {step:?}");
        assert!(step.published_cut.is_none_or(|cut| cut.generation > generation));
    }
}

#[test]
fn a_failed_launch_commit_leaves_no_membership_or_absence_evidence() {
    let mut fixture = Fixture::new(1);
    fixture.publish(0);
    let original = fixture.reader().active_cut().unwrap().unwrap();
    let row = launch(&mut fixture);
    write(&fixture, &row);
    fixture.stage_next_point();
    fixture.work.as_mut().unwrap().before_point_commit =
        Some(Box::new(|| anyhow::bail!("Abort launch publication")));
    let error = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work)
        .unwrap_err();
    assert!(error.to_string().contains("Abort launch publication"));
    let reader = fixture.reader();
    assert_eq!(reader.active_cut().unwrap().unwrap(), original);
    assert!(!reader.covers(&original));
    let kept: (i64, i64, i64, i64) = reader.db.query_row(
        "SELECT writes,(SELECT count(*) FROM point_versions),(SELECT count(*) FROM sources),
            (SELECT count(*) FROM snapshots) FROM meta WHERE id=1",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).unwrap();
    assert_eq!(kept, (0, 0, 1, 1));
}

#[test]
fn a_second_binding_after_staging_a_launch_must_join_the_reconciliation() {
    let mut fixture = Fixture::new(2);
    let (generation, _) = fixture.publish(0);
    let row = launch(&mut fixture);
    write(&fixture, &row);
    let late = "codex/example/late";
    let path = fixture.binding(late);
    fixture.stage_next_point();
    fixture.work.as_mut().unwrap().before_point_commit = Some(Box::new(move || {
        let value = json!({"version":1,"name":late,"agent":"codex","phase":"interrupted",
            "conversation_id":uuid::Uuid::new_v4(),"activity":"idle"});
        checked(storage::atomic(&path, &value.to_string()))
    }));
    let (published, _) = fixture.publish(generation);
    assert!(published > generation);
    let reader = fixture.reader();
    assert_eq!(reader.membership_writes().unwrap(), 0);
    let page = reader.page_limit(None, 128).unwrap();
    assert_eq!(page.rows.len(), 4);
    assert!(page.rows.iter().any(|(_, v)| v["record"]["name"] == late));
    assert!(page.rows.iter().any(|(_, v)| v["record"]["name"] == row["name"]));
}

#[test]
fn live_changes_require_the_same_public_session_and_process() {
    let mut fixture = Fixture::new(0);
    for agent in ["codex", "claude"] {
        let name = fixture.add_agent(1, agent);
        let original = live(&fixture, &name);
        let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
        let old = Seed::encode(&key, &original).unwrap();
        let mut active = original.clone();
        active["activity"] = json!("busy");
        active["phase"] = json!("working");
        active["last_event_at"] = json!(12);
        let eligible = |record: &Value| {
            matches!(
                repair::point_change(&key, &old, &Seed::encode(&key, record).unwrap()).unwrap(),
                Some(repair::PointChange::Live)
            )
        };
        assert!(eligible(&active));
        active["phase"] = json!("tool");
        active["active_tools"] = json!({"a":{"name":"Read","detail":"fixture","started":12}});
        assert!(eligible(&active));
        // A public tool update never makes a simultaneous approval,
        // child transition or change of identity eligible.
        for (field, value) in [
            ("pid", json!(53)),
            ("pane", json!("%5")),
            ("process_start", json!("reused")),
            ("run_id", json!("new-run")),
            ("conversation_id", json!("new-conversation")),
            ("pending_approval", json!({"id":"request"})),
            ("pending_questions", json!({"q":{"id":"question"}})),
            ("subagents", json!({"other":{"state":"working"}})),
            ("reply_id", json!("reply")),
            ("rename_shadow", json!(true)),
            ("state", json!("paused")),
            ("model", json!("other")),
            ("error", json!("failure")),
        ] {
            let mut other = active.clone();
            other[field] = value;
            assert!(!eligible(&other), "{agent} {field}");
        }
        active[pins::FIELD]["child"]["birth"] = json!({"Linux": 101});
        assert!(!eligible(&active));
        active.as_object_mut().unwrap().remove(pins::FIELD);
        assert!(!eligible(&active));
    }
}

#[test]
fn overlapping_live_hooks_publish_one_revision_per_row_and_use_the_regular_watch_path() {
    check_live_batches(2, 18);
    // Two consecutive 20-key bursts exceed the 32-entry active proof.
    check_live_batches(20, 3);
}

fn check_live_batches(count: usize, steps: usize) {
    let mut fixture = Fixture::new(count + 2);
    let mut rows: Vec<_> = fixture
        .names
        .iter()
        .take(count)
        .map(|name| live(&fixture, name))
        .collect();
    fixture.publish(0);
    let mut original = fixture.reader().active_cut().unwrap().unwrap();
    let first = WatchCut::observe(&fixture.state).unwrap();
    for step in 0..steps {
        let applied = WatchCut::observe(&fixture.state).unwrap();
        for row in &mut rows {
            row["last_event_at"] = json!(step);
            write(&fixture, row);
            let (phase, activity) = if step % 2 == 0 {
                ("working", "busy")
            } else {
                ("idle", "idle")
            };
            row["phase"] = json!(phase);
            row["activity"] = json!(activity);
            if step % 4 == 2 {
                row["phase"] = json!("tool");
                row["active_tools"] = json!({
                    "first":{"name":"Read","detail":"fixture","started":step},
                    "second":{"name":"Search","started":step}
                });
            } else {
                row["active_tools"] = json!({});
            }
            write(&fixture, row);
        }
        fixture.stage_next_point();
        let stats =
            repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work)
                .unwrap();
        assert_eq!((stats.cloned_rows, stats.rows), (0, count));
        let cut = stats.published_cut.unwrap();
        assert_eq!(cut.generation, original.generation);
        assert_eq!(cut.high_water, original.high_water + count as i64);
        assert!(matches!(
            applied.saved_change(&fixture.state).unwrap(),
            watch::SavedChange::Regular
        ));
        let reader = fixture.reader();
        assert!(reader.covers(&cut));
        assert!(matches!(
            first
                .saved_change_since(&fixture.state, cut.high_water)
                .unwrap(),
            watch::SavedChange::Unchanged
        ));
        if step > 0 {
            assert!(matches!(
                first
                    .saved_change_since(&fixture.state, original.high_water)
                    .unwrap(),
                watch::SavedChange::Regular
            ));
        }
        let previous = reader
            .page_limit(Some(&pages::Cursor::after_cut(&original, "")), 128)
            .unwrap();
        assert_eq!(previous.rows.len(), count + 2);
        let before = if step % 2 == 0 { "idle" } else { "busy" };
        assert_eq!(
            previous
                .rows
                .iter()
                .filter(|(_, row)| row["record"]["activity"] == before
                    && row["record"]["_listing"]["live_public"] == true)
                .count(),
            count
        );
        for row in &rows {
            let key = Key::at(
                &fixture.state,
                &fixture.binding(row["name"].as_str().unwrap()),
            )
            .unwrap();
            let seed: String = reader
                .db
                .query_row(
                    "SELECT seed FROM snapshots WHERE generation=?1 AND source=?2",
                    params![cut.generation, key.0],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(seed, Seed::encode(&key, row).unwrap());
        }
        original = cut;
    }
}

#[test]
fn split_live_bursts_can_renew_across_multiple_committed_drains() {
    let mut fixture = Fixture::new(20);
    let mut rows: Vec<_> = fixture
        .names
        .iter()
        .map(|name| live(&fixture, name))
        .collect();
    fixture.publish(0);
    let original = fixture.reader().active_cut().unwrap().unwrap();
    let mut through = original.high_water;
    for step in 0..6 {
        let chunks: &[usize] = if step % 2 == 0 { &[8, 9, 3] } else { &[10, 10] };
        let mut start = 0;
        for &count in chunks {
            for row in &mut rows[start..start + count] {
                row["updated"] = json!(step);
                write(&fixture, row);
            }
            fixture.stage_next_point();
            let stats =
                repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work)
                    .unwrap();
            assert_eq!(stats.cloned_rows, 0);
            let cut = stats.published_cut.unwrap();
            through += count as i64;
            assert_eq!(
                (cut.generation, cut.high_water),
                (original.generation, through)
            );
            let reader = fixture.reader();
            assert!(reader.covers(&cut));
            let base: i64 = reader
                .db
                .query_row("SELECT base_revision FROM point_frontier", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert!((1..=point::PROOF_ROWS).contains(&(through - base)));
            start += count;
        }
    }
}

#[test]
fn a_failed_live_renewal_retains_the_original_proof_and_drops_the_resident_witness() {
    let mut fixture = Fixture::new(20);
    let mut rows: Vec<_> = fixture
        .names
        .iter()
        .map(|name| live(&fixture, name))
        .collect();
    fixture.publish(0);
    let base = fixture.reader().active_cut().unwrap().unwrap();
    for row in &mut rows {
        row["updated"] = json!(1);
        write(&fixture, row);
    }
    fixture.stage_next_point();
    let first = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work)
        .unwrap()
        .published_cut
        .unwrap();
    assert_eq!(first.generation, base.generation);
    for row in &mut rows {
        row["updated"] = json!(2);
        write(&fixture, row);
    }
    fixture.stage_next_point();
    fixture.work.as_mut().unwrap().before_point_commit =
        Some(Box::new(|| anyhow::bail!("Abort live renewal")));
    let error = repair::background_for(&fixture.state, store::Index::Certified, &mut fixture.work)
        .unwrap_err();
    assert!(error.to_string().contains("Abort live renewal"));
    assert!(fixture.work.is_none());
    let reader = fixture.reader();
    assert_eq!(reader.active_cut().unwrap().unwrap(), first);
    assert_eq!(
        reader
            .db
            .query_row("SELECT base_revision FROM point_frontier", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        base.high_water
    );
    point::verify_active_rows(&reader, &first).unwrap();
}

#[test]
fn an_incomplete_or_unrelated_shared_burst_cannot_certify_a_point() {
    for damage in [
        "DELETE FROM source_changes WHERE revision=1",
        "UPDATE source_changes SET source='unrelated' WHERE revision=1",
        "UPDATE source_changes SET tombstone=1 WHERE revision=1",
        "UPDATE source_changes SET stamp='obsolete' WHERE revision=2",
        "UPDATE source_change_state SET floor=1",
        "UPDATE meta SET revision=revision+1",
        "UPDATE meta SET writes=writes+1",
    ] {
        let mut fixture = Fixture::new(1);
        let name = fixture.names.first().unwrap().clone();
        let mut record = live(&fixture, &name);
        fixture.publish(0);
        let cut = fixture.reader().active_cut().unwrap().unwrap();
        for step in 1..=2 {
            record["updated"] = json!(step);
            write(&fixture, &record);
        }
        let shared = Store::open(&fixture.state).unwrap();
        let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
        let stamp = shared.source_stamp(&key).unwrap().unwrap();
        let stamps = BTreeMap::from([(key.0.as_str(), stamp.as_str())]);
        let reader = fixture.reader();
        assert!(reader.point_fence(&cut, &stamps, None).unwrap().is_some());
        assert_eq!(shared.db.execute(damage, []).unwrap(), 1);
        assert!(
            reader.point_fence(&cut, &stamps, None).unwrap().is_none(),
            "{damage}"
        );
    }
}

#[test]
fn live_stamp_budget_is_independent_of_the_display_row_limit() {
    let mut fixture = Fixture::new(1);
    let mut record = live(&fixture, fixture.names.first().unwrap());
    fixture.publish(0);
    let cut = fixture.reader().active_cut().unwrap().unwrap();
    let key = Key::at(
        &fixture.state,
        &fixture.binding(record["name"].as_str().unwrap()),
    )
    .unwrap();
    for step in 1..=65 {
        record["updated"] = json!(step);
        write(&fixture, &record);
        if step >= 64 {
            let reader = fixture.reader();
            let stamp = reader.source_stamp(&key).unwrap().unwrap();
            let stamps = BTreeMap::from([(key.0.as_str(), stamp.as_str())]);
            assert_eq!(
                reader.point_fence(&cut, &stamps, None).unwrap().is_some(),
                step == 64
            );
        }
    }
}

#[test]
fn a_legacy_certificate_still_allows_reads_but_cannot_anchor_a_burst() {
    let mut fixture = Fixture::new(1);
    let mut record = live(&fixture, fixture.names.first().unwrap());
    fixture.publish(0);
    let cut = fixture.reader().active_cut().unwrap().unwrap();
    let certificate = fixture.certificate();
    let mut witness: Value = serde_json::from_slice(&fs::read(&certificate).unwrap()).unwrap();
    assert!(witness
        .as_object_mut()
        .unwrap()
        .remove("shared_revision")
        .is_some());
    storage::atomic(&certificate, &witness.to_string()).unwrap();
    assert!(fixture.reader().covers(&cut));
    for step in 1..=2 {
        record["updated"] = json!(step);
        write(&fixture, &record);
    }
    let reader = fixture.reader();
    let key = Key::at(
        &fixture.state,
        &fixture.binding(record["name"].as_str().unwrap()),
    )
    .unwrap();
    let stamp = reader.source_stamp(&key).unwrap().unwrap();
    let stamps = BTreeMap::from([(key.0.as_str(), stamp.as_str())]);
    assert!(reader.point_fence(&cut, &stamps, None).unwrap().is_none());
}

#[test]
fn working_children_keep_progress_in_place_across_the_proof_limit() {
    let mut fixture = Fixture::new(85);
    let name = fixture.names.first().unwrap().clone();
    let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
    let mut parent = live(&fixture, &name);
    parent["phase"] = json!("working");
    parent["activity"] = json!("busy");
    let progress = |at: i32| {
        let start = at % 2 == 0;
        json!({
            "state":"working", "announced":true, "started":1, "reply_id":"earlier",
            "current_tool":if start { "Read" } else { "" }, "updated":at, "detail":format!("step {at}"),
            "tracking_evidence":{"source":"hook","kind":if start { "PreToolUse" } else { "PostToolUse" },"at":at},
            "conversation_id":"private-child-id"
        })
    };
    parent["subagents"] = json!({"a":progress(2), "b":progress(2)});
    for i in 0..23 {
        parent["subagents"][format!("finished-{i}")] =
            json!({"state":"finished","detail":"done".repeat(90),"reply_id":"old"});
    }
    write(&fixture, &parent);
    fixture.publish(0);
    let mut cut = fixture.reader().active_cut().unwrap().unwrap();
    for at in 3..39 {
        let seen = WatchCut::observe(&fixture.state).unwrap();
        parent["last_event_at"] = json!(at);
        parent["updated"] = json!(at);
        parent["subagents"]["a"] = progress(at);
        if at % 3 == 0 {
            parent["subagents"]["b"] = progress(at);
        }
        write(&fixture, &parent);
        cut = fixture.publish_point(&cut);
        assert!(matches!(seen.saved_change(&fixture.state).unwrap(), watch::SavedChange::Regular));
        let stored: String = fixture.reader().db.query_row(
            "SELECT seed FROM snapshots WHERE generation=?1 AND source=?2",
            params![cut.generation, key.0], |row| row.get(0),
        ).unwrap();
        assert_eq!(stored, Seed::encode(&key, &parent).unwrap());
        assert!(!stored.contains("private-child-id"));
        let seed = Seed::decode(&key, &stored).unwrap();
        assert_eq!(seed["record"]["_listing"]["live_public"], false);
        assert_eq!(seed["record"]["_listing"]["requires_canonical"], true);
    }
    parent["subagents"]["a"]["state"] = json!("finished");
    parent["subagents"]["a"]["reply_id"] = json!("new");
    write(&fixture, &parent);
    assert!(fixture.publish(cut.generation).0 > cut.generation);
}

#[test]
fn only_forward_tool_hooks_on_the_same_working_children_are_eligible() {
    let mut fixture = Fixture::new(0);
    let name = fixture.add(0);
    let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
    let mut base = live(&fixture, &name);
    base["phase"] = json!("working");
    base["activity"] = json!("busy");
    base["subagents"] = json!({
        "a":{"state":"working","announced":true,"started":1,"updated":2,"current_tool":"Read",
             "tracking_evidence":{"source":"hook","kind":"PreToolUse","at":2},
             "conversation_id":"first","reply_id":"earlier"},
        "b":{"state":"finished","detail":"done","conversation_id":"second"}
    });
    let mut next = base.clone();
    let child = &mut next["subagents"]["a"];
    child["current_tool"] = json!("");
    child["updated"] = json!(3);
    child["detail"] = json!("tool progress");
    child["tracking_evidence"] = json!({"source":"hook","kind":"PostToolUse","at":3});
    let eligible = |before: &Value, after: &Value| {
        let seed = |row| Seed::encode(&key, row).unwrap();
        matches!(repair::point_change(&key, &seed(before), &seed(after)).unwrap(),
            Some(repair::PointChange::Live))
    };
    assert!(eligible(&base, &next));
    assert!(!eligible(&next, &base));
    let mut parent_only = base.clone();
    parent_only["active_tools"] = json!({"id":{"name":"Read"}});
    assert!(eligible(&base, &parent_only));
    for (field, value) in [
        ("reply_id", json!("new")), ("state", json!("finished")),
        ("conversation_id", json!("other")), ("extra_private", json!(1)),
        ("started", json!(1.5)), ("external", json!(true)),
        ("current_tool", json!("still running")), ("detail", json!({"unexpected":1})),
        ("updated", json!(4)), ("completion_source", json!("native")),
        ("attention_id", json!("waiting")), ("display_state", json!("unknown")),
        ("pending_approval", json!({"id":"request"})), ("pending_questions", json!({"q":1})),
        ("tracking_evidence", json!({"kind":"PostToolUse","source":"hook","at":3,"native_id":"other"})),
        ("tracking_evidence", json!({"kind":"PostToolUse","source":"native","at":3})),
        ("tracking_evidence", json!({"kind":"Stop","source":"hook","at":3})),
    ] {
        let mut changed = next.clone();
        changed["subagents"]["a"][field] = value;
        assert!(!eligible(&base, &changed), "{field}");
    }
    for field in ["reply_id", "conversation_id", "detail", "updated"] {
        let mut changed = next.clone();
        changed["subagents"]["b"][field] = json!("changed");
        assert!(!eligible(&base, &changed), "{field}");
    }
    for field in ["pending_approval", "pending_child_approvals", "subagent_groups"] {
        let mut changed = next.clone();
        changed[field] = json!({"a":{}});
        assert!(!eligible(&base, &changed), "{field}");
    }
    let mut same_time = next.clone();
    same_time["subagents"]["a"]["detail"] = json!("changed");
    assert!(!eligible(&next, &same_time));
    next["subagents"]["a"]["tracking_evidence"]["kind"] = json!("Stop");
    assert!(!eligible(&next, &next));
}

#[test]
fn finished_children_keep_parent_activity_in_place_but_require_the_canonical_overlay() {
    let mut fixture = Fixture::new(85);
    let name = fixture.names.first().unwrap().clone();
    let mut parent = live(&fixture, &name);
    let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
    parent["subagents"] = json!({});
    for n in 0..22 {
        parent["subagents"][format!("child-{n}")] = json!({
            "state":"finished", "detail":"done".repeat(220), "conversation_id":"private-child-id"
        });
    }
    write(&fixture, &parent);
    fixture.publish(0);
    let mut cut = fixture.reader().active_cut().unwrap().unwrap();
    for step in 0..4 {
        let seen = WatchCut::observe(&fixture.state).unwrap();
        parent["updated"] = json!(step);
        parent["last_event_at"] = json!(step);
        parent["last_main_progress_at"] = json!(step);
        parent["activity"] = json!("busy");
        if step % 2 == 0 {
            parent["phase"] = json!("tool");
            parent["active_tools"] = json!({"a":{"name":"Read","detail":"fixture","started":step}});
        } else {
            parent["phase"] = json!("working");
            parent["active_tools"] = json!({});
        }
        write(&fixture, &parent);
        cut = fixture.publish_point(&cut);
        assert!(matches!(
            seen.saved_change(&fixture.state).unwrap(),
            watch::SavedChange::Regular
        ));
        let stored: String = fixture
            .reader()
            .db
            .query_row(
                "SELECT seed FROM snapshots WHERE generation=?1 AND source=?2",
                params![cut.generation, key.0],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, Seed::encode(&key, &parent).unwrap());
        assert!(!stored.contains("private-child-id"));
        let seed = Seed::decode(&key, &stored).unwrap();
        assert_eq!(seed["record"]["_listing"]["live_public"], false);
        assert_eq!(seed["record"]["_listing"]["requires_canonical"], true);
    }
    // Even a child field omitted from the compact display must break equivalence.
    parent["subagents"]["child-0"]["conversation_id"] = json!("replacement");
    write(&fixture, &parent);
    assert!(fixture.publish(cut.generation).0 > cut.generation);
}

#[test]
fn parent_points_require_the_same_complete_finished_roster_and_launch() {
    let mut fixture = Fixture::new(0);
    let name = fixture.add(0);
    let mut base = live(&fixture, &name);
    let key = Key::at(&fixture.state, &fixture.binding(&name)).unwrap();
    base["subagents"] = json!({"a":{"state":"finished","conversation_id":"first","detail":"done"}});
    let encode = |row: &Value| Seed::encode(&key, row).unwrap();
    let mut active = base.clone();
    active["phase"] = json!("tool");
    active["activity"] = json!("busy");
    active["active_tools"] = json!({"a":{"name":"Read"}});
    let eligible = |before: &Value, after: &Value| {
        matches!(
            repair::point_change(&key, &encode(before), &encode(after)).unwrap(),
            Some(repair::PointChange::Live)
        )
    };
    assert!(eligible(&base, &active));
    for (field, value) in [
        ("conversation_id", json!("other")),
        ("run_id", json!("other")),
        ("prompt", json!("changed")),
        ("reply_id", json!("new")),
        ("last_message", json!("changed")),
        ("pane", json!("%8")),
        ("subagents", json!({})),
        ("subagent_groups", json!({"team":{}})),
        ("pending_approval", json!({"id":"approval"})),
        ("pending_questions", json!({"q":{}})),
        ("pending_child_approvals", json!({"a":{}})),
        ("terminating", json!({})),
        ("starting", json!(true)),
        ("rename_shadow", json!(true)),
    ] {
        let mut changed = active.clone();
        changed[field] = value;
        assert!(!eligible(&base, &changed), "{field}");
    }
    for (field, value) in [
        ("state", json!("working")),
        ("state", json!("unknown")),
        ("attention_id", json!("request")),
        ("display_state", json!("approval")),
        ("pending_questions", json!({"q":{}})),
        ("detail", json!("x".repeat(17000))),
        ("private", json!("x".repeat(17000))),
    ] {
        let mut before = base.clone();
        let mut after = active.clone();
        before["subagents"]["a"][field] = value.clone();
        after["subagents"]["a"][field] = value;
        assert!(!eligible(&before, &after), "{field}");
    }
    for value in [&mut active, &mut base] {
        value.as_object_mut().unwrap().remove(pins::FIELD);
    }
    assert!(!eligible(&base, &active));
}
