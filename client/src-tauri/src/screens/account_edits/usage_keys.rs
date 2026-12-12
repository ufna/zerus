//! Usage-plan key edits on the existing catalog writer: one `subscriptions` row
//! of `account ls`, guarded as every account edit is.
use super::*;
use zerus_client_core::account_actions::setup::{usage_key_marker, Host};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageKeyAction {
    Add,
    Replace,
    Remove,
}
pub(super) struct Plan {
    action: UsageKeyAction,
    host: Host,
    id: String,
    machine: String,
    /// The credential of the saved key's marker the row carried when the
    /// dialog opened; None when the row had no key (ruling D2-P43).
    binding: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct UsageKeyView {
    handle: String,
    action: UsageKeyAction,
    id: String,
    name: String,
    label: String,
    machine: String,
}
#[derive(Deserialize)]
pub struct UsageKeyRequest {
    handle: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    api_key: String,
}
#[derive(Debug, Serialize)]
pub struct UsageKeyResult {
    notices: Vec<Text>,
}

impl Screens {
    fn usage_key_open(
        &self,
        pump: &crate::pump::Pump,
        subscription: &str,
        action: UsageKeyAction,
    ) -> Result<UsageKeyView, String> {
        if !self.0.allowed {
            return Err(REPLAY_NEEDS_HGS.into());
        }
        let _busy = {
            let mut state = self
                .0
                .edits
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if state.busy {
                return Err(account_actions::UPDATING.into());
            }
            state.busy = true;
            Busy(&self.0.edits)
        };
        let view = self.accounts(false);
        let row = view
            .subscriptions
            .iter()
            .find(|s| s.key == subscription)
            .ok_or(account_actions::CHANGED)?;
        if !row.online {
            return Err(format!("{} is offline.", row.machine));
        }
        // The action is the one the row offered when the person chose it: a
        // Replace or a Remove needs a saved key, an Add a row without one.
        if row.key_saved != (action != UsageKeyAction::Add) {
            return Err(account_actions::CHANGED.into());
        }
        let machine_id = pump
            .machine(&row.host)
            .and_then(|m| m.machine_id)
            .ok_or(account_actions::CHANGED)?;
        let (host, binding) = {
            let hub = self.current();
            let catalog = hub
                .accounts
                .catalogs
                .get(&row.host)
                .and_then(|s| s.data.as_ref())
                .ok_or(account_actions::CHANGED)?;
            let host = Host::capture(row.host.clone(), machine_id, catalog)?;
            let binding = usage_key_marker(&row.host, catalog, &row.id)?;
            // The catalog can refresh between reading the view and pinning the key.
            if binding.is_some() != row.key_saved {
                return Err(account_actions::CHANGED.into());
            }
            (host, binding)
        };
        let handle = uuid::Uuid::new_v4().to_string();
        let shown = UsageKeyView {
            handle: handle.clone(),
            action,
            id: row.id.clone(),
            name: row.name.clone(),
            label: row.label.clone(),
            machine: row.machine.clone(),
        };
        let mut state = self
            .0
            .edits
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while state.usage_keys.len() >= 8 {
            state.usage_keys.pop_front();
        }
        state.usage_keys.push_back((
            handle,
            Plan {
                action,
                host,
                id: row.id.clone(),
                machine: row.machine.clone(),
                binding,
            },
        ));
        Ok(shown)
    }
    fn usage_key_apply(
        &self,
        pump: &crate::pump::Pump,
        request: UsageKeyRequest,
    ) -> Result<UsageKeyResult, String> {
        let plan = {
            let mut state = self
                .0
                .edits
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if state.busy {
                return Err(account_actions::UPDATING.into());
            }
            let i = state
                .usage_keys
                .iter()
                .position(|(h, _)| h == &request.handle)
                .ok_or(account_actions::CHANGED)?;
            let (_, plan) = state.usage_keys.remove(i).ok_or(account_actions::CHANGED)?;
            state.busy = true;
            plan
        };
        // The handle is consumed before any effect: no exit, retry or
        // reopened webview can dispatch this plan a second time.
        let _busy = Busy(&self.0.edits);
        if !setup::same_machine(pump, &plan.host) {
            return Err(account_actions::CHANGED.into());
        }
        self.catalog_begin(&plan.host.computer, |catalog| {
            plan.host.verify(catalog)?;
            // The core's builder checks the row this action needs, with an
            // empty key and label: nothing of the request is read here.
            match plan.action {
                UsageKeyAction::Remove => {
                    plan.host
                        .remove_usage_key_call(catalog, &plan.id, plan.binding.as_deref())
                }
                UsageKeyAction::Add | UsageKeyAction::Replace => {
                    plan.host
                        .usage_key_call(catalog, &plan.id, "", "", plan.binding.as_deref())
                }
            }
            .map(|_| ())
        })?;
        let execute = || {
            let (catalog, notice) = match plan.action {
                UsageKeyAction::Remove => (
                    plan.host
                        .remove_usage_key(&self.0.hgs, &plan.id, plan.binding.as_deref())?,
                    zerus_client_core::text!(
                        "Z.ai Coding Plan key removed from %1.",
                        Arg::Verbatim(plan.machine.clone())
                    ),
                ),
                UsageKeyAction::Add | UsageKeyAction::Replace => (
                    plan.host.set_usage_key(
                        &self.0.hgs,
                        &plan.id,
                        request.label.trim(),
                        request.api_key.trim(),
                        plan.binding.as_deref(),
                    )?,
                    zerus_client_core::text!(
                        "Z.ai Coding Plan key saved on %1.",
                        Arg::Verbatim(plan.machine.clone())
                    ),
                ),
            };
            Ok((
                catalog,
                UsageKeyResult {
                    notices: vec![notice],
                },
            ))
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(execute))
            .unwrap_or_else(|_| Err(READ_FAILED.into()));
        self.edit_finish(
            &plan.host.computer,
            result
                .as_ref()
                .map(|(v, _)| v.clone())
                .map_err(Clone::clone),
        );
        result.map(|(_, view)| view)
    }
    fn usage_key_close(&self, handle: String) {
        self.0
            .edits
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .usage_keys
            .retain(|(key, _)| key != &handle);
    }
}
#[cfg(feature = "live")]
#[tauri::command(async)]
pub fn account_usage_key_open(
    state: State<'_, Screens>,
    source: State<'_, crate::commands::AppState>,
    subscription: String,
    action: UsageKeyAction,
) -> Result<UsageKeyView, String> {
    state.usage_key_open(&source.pump(), &subscription, action)
}
#[cfg(feature = "live")]
#[tauri::command(async)]
pub fn account_usage_key_apply(
    state: State<'_, Screens>,
    source: State<'_, crate::commands::AppState>,
    request: UsageKeyRequest,
) -> Result<UsageKeyResult, String> {
    state.usage_key_apply(&source.pump(), request)
}
#[tauri::command]
pub fn account_usage_key_close(state: State<'_, Screens>, handle: String) {
    state.usage_key_close(handle);
}
#[cfg(not(feature = "live"))]
#[tauri::command]
pub fn account_usage_key_open() -> Result<UsageKeyView, String> {
    Err(REPLAY_NEEDS_HGS.into())
}
#[cfg(not(feature = "live"))]
#[tauri::command]
pub fn account_usage_key_apply() -> Result<UsageKeyResult, String> {
    Err(REPLAY_NEEDS_HGS.into())
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;
    #[cfg(unix)]
    struct Scratch(PathBuf);
    #[cfg(unix)]
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn fake_hgs() -> (Scratch, PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let scratch = Scratch(
            std::env::temp_dir().join(format!("zerus-usage-key-{}-{stamp}", std::process::id())),
        );
        std::fs::create_dir(&scratch.0).unwrap();
        let hgs = scratch.0.join("hgs");
        // The fake reads beside the link. A symlink avoids writing an
        // executable while another test can fork.
        std::os::unix::fs::symlink(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/support/fake_hgs_account_edits.py"),
            &hgs,
        )
        .unwrap();
        (scratch, hgs)
    }

    fn request(handle: String, label: &str, api_key: &str) -> UsageKeyRequest {
        UsageKeyRequest {
            handle,
            label: label.into(),
            api_key: api_key.into(),
        }
    }
    /// The listing's `zai` row, without a key or with one. A saved row carries
    /// its marker at the top level, as the CLI prints it (D2-P32).
    fn with_subscriptions(catalog: &mut Value, saved: bool) {
        catalog["subscriptions"] = serde_json::json!([{"id":"zai","name":"Z.ai GLM Coding Plan","host":"https://api.z.ai","key_saved":saved,"label":if saved {"Work"} else {""},"usage":null}]);
        if saved {
            catalog["subscriptions"][0]["usage_binding"] =
                serde_json::json!({"source":"zai","credential":"0123456789abcdef"});
        }
    }
    fn put(screens: &Screens, computer: &ComputerId, catalog: Value) {
        screens
            .lock()
            .accounts
            .catalogs
            .get_mut(computer)
            .unwrap()
            .data = Some(catalog);
    }

    #[test]
    fn usage_key_edits_follow_the_row_and_share_the_admission() {
        let (screens, pump, binding) = fixture();
        let computer = binding.computer.clone();
        let mut catalog = screens.lock().accounts.catalogs[&computer]
            .data
            .clone()
            .unwrap();
        with_subscriptions(&mut catalog, false);
        put(&screens, &computer, catalog.clone());
        assert_eq!(
            screens
                .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Remove)
                .unwrap_err(),
            account_actions::CHANGED,
            "Review Focus 5: nothing to remove"
        );
        let opened = screens
            .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
            .unwrap();
        assert_eq!(
            (
                opened.action,
                opened.label.as_str(),
                opened.machine.as_str()
            ),
            (UsageKeyAction::Add, "", "workstation")
        );
        with_subscriptions(&mut catalog, true);
        put(&screens, &computer, catalog.clone());
        // Meanwhile a key was saved from the terminal: the row has a key and
        // the revision is still r1, so only the closure's row check refuses.
        assert_eq!(
            screens
                .usage_key_apply(&pump, request(opened.handle, "", "fixture-secret"))
                .unwrap_err(),
            account_actions::CHANGED
        );
        let opened = screens
            .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Replace)
            .unwrap();
        // The key was replaced from a terminal in between: the row still has
        // one and the revision did not move, so only its marker tells (D2-P43).
        catalog["subscriptions"][0]["usage_binding"]["credential"] =
            serde_json::json!("fedcba9876543210");
        put(&screens, &computer, catalog);
        assert_eq!(
            screens
                .usage_key_apply(&pump, request(opened.handle, "Work", "fixture-secret"))
                .unwrap_err(),
            account_actions::CHANGED
        );
        assert!(!screens.0.edits.0.lock().unwrap().busy);
        screens.0.edits.0.lock().unwrap().busy = true;
        assert!(
            screens
                .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
                .is_err(),
            "one admission with every other edit"
        );
    }

    #[test]
    fn the_plan_queue_keeps_the_last_eight_plans() {
        let (screens, pump, binding) = fixture();
        let mut catalog = screens.lock().accounts.catalogs[&binding.computer]
            .data
            .clone()
            .unwrap();
        with_subscriptions(&mut catalog, false);
        put(&screens, &binding.computer, catalog);

        let handles: Vec<_> = (0..9)
            .map(|_| {
                screens
                    .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
                    .unwrap()
                    .handle
            })
            .collect();
        {
            let state = screens.0.edits.0.lock().unwrap();
            let queued: Vec<_> = state.usage_keys.iter().map(|(handle, _)| handle).collect();
            assert_eq!(queued, handles[1..].iter().collect::<Vec<_>>());
        }
        assert_eq!(
            screens
                .usage_key_apply(&pump, request(handles[0].clone(), "", "fixture-secret"))
                .unwrap_err(),
            account_actions::CHANGED,
            "an evicted handle cannot be applied"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_closed_or_foreign_handle_never_starts_a_child() {
        let (scratch, hgs) = fake_hgs();
        let (screens, pump, binding) = super::super::tests::fixture_at(hgs);
        let mut catalog = screens.lock().accounts.catalogs[&binding.computer]
            .data
            .clone()
            .unwrap();
        with_subscriptions(&mut catalog, false);
        put(&screens, &binding.computer, catalog.clone());
        std::fs::write(scratch.0.join("catalog.json"), catalog.to_string()).unwrap();

        let opened = screens
            .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
            .unwrap();
        screens.usage_key_close(opened.handle.clone());
        assert_eq!(
            screens
                .usage_key_apply(&pump, request(opened.handle, "", "fixture-secret"))
                .unwrap_err(),
            account_actions::CHANGED,
            "a closed handle is refused"
        );
        screens
            .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
            .unwrap();
        assert_eq!(
            screens
                .usage_key_apply(&pump, request("other".into(), "", "fixture-secret"))
                .unwrap_err(),
            account_actions::CHANGED,
            "a foreign handle cannot apply the queued plan"
        );
        assert!(
            !scratch.0.join("calls.jsonl").exists(),
            "no child runs for a closed or foreign handle"
        );
    }

    #[test]
    fn an_older_hgs_is_named_at_apply() {
        let (screens, pump, binding) = fixture();
        let older = screens.lock().accounts.catalogs[&binding.computer]
            .data
            .clone()
            .unwrap();
        let mut catalog = older.clone();
        with_subscriptions(&mut catalog, false);
        put(&screens, &binding.computer, catalog);
        let opened = screens
            .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
            .unwrap();
        put(&screens, &binding.computer, older);
        assert_eq!(
            screens
                .usage_key_apply(&pump, request(opened.handle, "", "fixture-secret"))
                .unwrap_err(),
            "Update hgs on this machine to manage usage keys."
        );
        assert!(!screens.0.edits.0.lock().unwrap().busy);
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_key_leaves_the_row_as_it_was() {
        let (scratch, hgs) = fake_hgs();
        let (screens, pump, binding) = super::super::tests::fixture_at(hgs);
        let mut catalog = screens.lock().accounts.catalogs[&binding.computer]
            .data
            .clone()
            .unwrap();
        with_subscriptions(&mut catalog, false);
        put(&screens, &binding.computer, catalog.clone());
        std::fs::write(scratch.0.join("catalog.json"), catalog.to_string()).unwrap();
        let refuses = scratch.0.join("usage-key-refuses");
        std::fs::write(&refuses, b"").unwrap();

        let add = || {
            let opened = screens
                .usage_key_open(&pump, "\u{1f}zai", UsageKeyAction::Add)
                .unwrap();
            screens.usage_key_apply(&pump, request(opened.handle, "Work", "fixture-secret"))
        };
        let err = add().unwrap_err();
        assert!(err.contains("GLM Coding Plan"), "{err}");
        assert!(!screens.0.edits.0.lock().unwrap().busy);
        let view = screens.accounts(false);
        assert!(!view.subscriptions[0].key_saved);
        assert!(view.subscriptions[0].label.is_empty());
        let log = std::fs::read_to_string(scratch.0.join("calls.jsonl")).unwrap();
        let calls: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(&calls[0].as_array().unwrap()[2..], ["account", "ls"]);
        assert_eq!(
            &calls[1].as_array().unwrap()[2..],
            [
                "account",
                "usage-key",
                "set",
                "zai",
                "--json",
                "--revision",
                "r1"
            ]
        );
        assert!(!log.contains("fixture-secret"));

        std::fs::remove_file(refuses).unwrap();
        add().unwrap();
        let view = screens.accounts(false);
        assert!(view.subscriptions[0].key_saved);
        assert_eq!(view.subscriptions[0].label, "Work");
    }

    #[cfg(unix)]
    #[test]
    fn add_replace_and_remove_call_hgs_once_with_the_key_on_stdin_only() {
        let (scratch, hgs) = fake_hgs();
        let (screens, pump, binding) = super::super::tests::fixture_at(hgs);
        let computer = binding.computer.clone();
        let mut catalog = screens.lock().accounts.catalogs[&computer]
            .data
            .clone()
            .unwrap();
        with_subscriptions(&mut catalog, false);
        put(&screens, &computer, catalog.clone());
        std::fs::write(scratch.0.join("catalog.json"), catalog.to_string()).unwrap();
        let open = |action| screens.usage_key_open(&pump, "\u{1f}zai", action).unwrap();
        let add = open(UsageKeyAction::Add);
        let result = screens
            .usage_key_apply(&pump, request(add.handle.clone(), "Work", "fixture-secret"))
            .unwrap();
        assert_eq!(
            result.notices[0].source,
            "Z.ai Coding Plan key saved on %1."
        );
        assert!(
            screens
                .usage_key_apply(&pump, request(add.handle, "", "fixture-secret"))
                .is_err(),
            "the handle is consumed once"
        );
        let replace = open(UsageKeyAction::Replace);
        screens
            .usage_key_apply(&pump, request(replace.handle.clone(), "", "fixture-secret"))
            .unwrap();
        // The row still has its key, so the row check would pass: only the
        // consumed handle can refuse.
        assert!(
            screens
                .usage_key_apply(&pump, request(replace.handle, "", "fixture-secret"))
                .is_err(),
            "the Replace handle is consumed once"
        );
        let remove = open(UsageKeyAction::Remove);
        let result = screens
            .usage_key_apply(&pump, request(remove.handle.clone(), "", ""))
            .unwrap();
        assert_eq!(
            result.notices[0].source,
            "Z.ai Coding Plan key removed from %1."
        );
        assert!(
            !screens
                .0
                .edits
                .0
                .lock()
                .unwrap()
                .usage_keys
                .iter()
                .any(|(handle, _)| handle == &remove.handle),
            "the successful Remove leaves no plan queued under its handle"
        );
        assert!(
            screens
                .usage_key_apply(&pump, request(remove.handle, "", ""))
                .is_err(),
            "the Remove handle is consumed once"
        );
        // The fake logs each whole argv as a JSON array. This computer's argv
        // carries no `@alias`, so `account` is the third word.
        let calls: Vec<Value> = std::fs::read_to_string(scratch.0.join("calls.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let tail = |at: usize| calls[at].as_array().unwrap()[2..].to_vec();
        assert_eq!(
            calls.len(),
            6,
            "one fresh read before each edit, and nothing else"
        );
        assert_eq!(
            tail(1),
            [
                "account",
                "usage-key",
                "set",
                "zai",
                "--json",
                "--revision",
                "r1"
            ]
        );
        assert_eq!(
            tail(3),
            [
                "account",
                "usage-key",
                "set",
                "zai",
                "--json",
                "--revision",
                "r1"
            ]
        );
        assert_eq!(
            tail(5),
            ["account", "usage-key", "rm", "zai", "--revision", "r1"]
        );
        assert!(!calls
            .iter()
            .any(|call| call.to_string().contains("fixture-secret")));
        assert!(!screens.accounts(false).subscriptions[0].key_saved);
    }
}
