//! Windows effects for an already admitted single setup action. The scope
//! is a comparison value only. No path, command or SID is taken from it.
use super::Action;
use crate::{
    config::Config,
    desktop::{
        notifications::windows::registration as alerts, store::Location,
        windows_registration as tasks,
    },
    host, platform,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    os::windows::io::BorrowedHandle,
    time::{Duration, Instant},
};
use zerus_client_core::desktop::windows::image::PinnedImage;

const CHANGED: &str = "Windows setup changed. Review the current state again.";
const UNCONFIRMED: &str = "Windows setup result unconfirmed. Inspect the current registration.";

pub(super) fn image_scope(image: &PinnedImage, deadline: Instant) -> Result<Value> {
    let (volume, index) = image.id();
    let path = image.path().to_str().context("Invalid Windows CLI path")?;
    let digest = image.sha256(256 * 1024 * 1024, deadline)?;
    Ok(json!({"path":path,"sha256":digest,"identity":format!("{volume:016x}:{index:032x}")}))
}

fn task_scope(status: &Value, configuration: &str, sid: &str) -> Result<Value> {
    let registered = status["registered"].as_bool().context(CHANGED)?;
    let mode = |v: &Value| matches!(v.as_str(), Some("passive" | "background"));
    ensure!(
        status["schema"] == 1
            && status["operation"] == "status"
            && status["configuration"] == configuration
            && status["task_name"] == format!("hgs-desktop-{sid}")
            && status["changed"] == false
            && status.get("pending_transition").is_some_and(Value::is_null)
            && status.get("first_choice_lost").is_some_and(Value::is_null)
            && status.get("selected_mode").is_some_and(|v| if registered {
                mode(v)
            } else {
                v.is_null()
            })
            && status
                .get("running_mode")
                .is_some_and(|v| v.is_null() || (registered && mode(v))),
        CHANGED
    );
    Ok(json!({
        "name":status["task_name"],"registered":registered,"state":status["task_state"],
        "selected_mode":status["selected_mode"],"running_mode":status["running_mode"],
        "service_epoch":status["service_epoch"],"service_generation":status["service_generation"],
    }))
}

fn task(config: &Config, location: &Location, sid: &str) -> Result<Value> {
    let status = tasks::command(config, location, "status")?;
    task_scope(&status, &location.configuration, sid)
}

fn notifications(config: &Config, location: &Location) -> Result<bool> {
    let status = alerts::command(config, "status", None)?;
    ensure!(
        status["schema"] == 1
            && status["abi"] == alerts::MARKER
            && status["configuration"] == location.configuration
            && status["operation"] == "status"
            && status["changed"] == false
            && status["started"] == false
            && status["stopped"] == false
            && status["previous_image"].is_null(),
        CHANGED
    );
    status["registered"].as_bool().context(CHANGED)
}

/// Only the candidate executable itself can be checked. All facts are local
/// observations, with no supplied paths, manager effects or setup reservation.
pub(super) fn check_service_update(config: &Config) -> Result<Value> {
    ensure!(
        host::token::Token::of_thread()?.is_none()
            && std::env::var_os("HGS_EXECUTABLE").is_none_or(|value| value.is_empty()),
        CHANGED
    );
    let location = Location::new(config)?;
    location.check_existing()?;
    let folders = platform::FolderOwnership::inspect(config, &location.configuration)?;
    ensure!(folders.status()?["folders"] == json!([]), CHANGED);
    let directory = super::directory(config, false)?;
    let policy = super::receiver::policy(&directory)?;
    ensure!(
        Some(&policy.target) == crate::swarm::existing_local_node_id(config).as_ref(),
        CHANGED
    );
    // SAFETY: this process's pseudo handle is valid for its lifetime.
    let process = unsafe {
        BorrowedHandle::borrow_raw(windows_sys::Win32::System::Threading::GetCurrentProcess())
    };
    let cli = PinnedImage::for_process(&process)?;
    let until = Instant::now() + Duration::from_secs(10);
    let candidate = image_scope(&cli, until)?;
    ensure!(
        policy.allows(Action::RefreshService)
            && candidate["sha256"].as_str() == policy.refresh_service_cli.as_deref(),
        "The controller policy does not pin this replacement CLI."
    );
    let layout = host::staging::Layout::new(&config.home, &config.dir);
    let stable = PinnedImage::open(&layout.cli)?;
    let installed = image_scope(&stable, until)?;
    ensure!(
        candidate["sha256"] != installed["sha256"],
        "This CLI is already staged."
    );
    let sid = host::token::user_sid()?;
    let before = task(config, &location, &sid)?;
    let alerts = notifications(config, &location)?;
    ensure!(
        before["registered"] == true
            && before["state"] == 4
            && before["selected_mode"] == "background"
            && before["running_mode"] == "background",
        "Expected an existing running background service."
    );
    tasks::signed::preflight(
        config,
        &location,
        candidate["identity"]
            .as_str()
            .context(CHANGED)?
            .replace(':', ""),
    )?;
    cli.revalidate()?;
    stable.revalidate()?;
    ensure!(
        task(config, &location, &sid)? == before
            && notifications(config, &location)? == alerts
            && super::receiver::policy(&directory)? == policy,
        CHANGED
    );
    Ok(json!({"schema":1,"read_only":true,"machine":policy.target,
        "configuration":location.configuration,"service_epoch":before["service_epoch"],
        "notifications":alerts,"controller_sha256":super::digest(&policy)?,
        "installed_sha256":installed["sha256"],"replacement_sha256":candidate["sha256"]}))
}

pub(super) struct Review {
    pub(super) grant: Option<super::grant::Installation>,
    pub(super) scope: Value,
    location: Location,
    sid: String,
    cli: PinnedImage,
    stable: Option<PinnedImage>,
    ownership: platform::FolderOwnership,
}

impl Review {
    pub(super) fn open(config: &Config, action: Action) -> Result<Self> {
        ensure!(
            host::token::Token::of_thread()?.is_none(),
            "Windows setup cannot impersonate another user"
        );
        let location = Location::new(config)?;
        let sid = host::token::user_sid()?;
        ensure!(
            !matches!(sid.as_str(), "S-1-5-18" | "S-1-5-19" | "S-1-5-20")
                && !sid.starts_with("S-1-5-80-"),
            "Windows setup requires a user profile"
        );
        // This verifies HOME, config and state against the actual token
        // profile, including when there are no folders left to repair.
        let ownership = platform::FolderOwnership::inspect(config, &location.configuration)?;
        let report = ownership.status()?;
        let missing_owner = !report["folders"].as_array().context(CHANGED)?.is_empty();
        ensure!(missing_owner == (action == Action::RepairFolders), CHANGED);

        // SAFETY: this process's pseudo handle is valid for its lifetime.
        let process = unsafe {
            BorrowedHandle::borrow_raw(windows_sys::Win32::System::Threading::GetCurrentProcess())
        };
        let cli = PinnedImage::for_process(&process)?;
        let until = Instant::now() + Duration::from_secs(10);
        let mut scope = json!({
            "schema":1,"configuration":location.configuration,"sid":sid,"action":action,
            "cli":image_scope(&cli, until)?,"stable":null,
            "folders":report["folders"],"review":report["review"],"task":null,"notifications":null,
        });
        let mut grant = None;
        let stable = if action == Action::RepairFolders {
            // A legacy profile can block even a read of service status.
            None
        } else {
            location.check_existing()?;
            ensure!(
                std::env::var_os("HGS_EXECUTABLE").is_none_or(|value| value.is_empty()),
                "A custom CLI cannot be used for Windows setup"
            );
            let layout = host::staging::Layout::new(&config.home, &config.dir);
            let stable = PinnedImage::open(&layout.cli)?;
            scope["stable"] = image_scope(&stable, until)?;
            ensure!(
                scope["cli"]["sha256"] == scope["stable"]["sha256"],
                "The installed Windows CLI differs from the selected CLI"
            );
            scope["task"] = task(config, &location, &sid)?;
            scope["notifications"] = notifications(config, &location)?.into();
            if action == Action::StartService {
                ensure!(
                    scope["task"]["registered"] == true
                        && scope["task"]["selected_mode"] == "passive"
                        && scope["task"]["state"] == 3
                        && scope["task"]["running_mode"].is_null(),
                    CHANGED
                );
                scope["start"] = tasks::start::start_scope(config, &location)?;
            } else if action == Action::RefreshService {
                ensure!(
                    cli.id() == stable.id()
                        && scope["cli"] == scope["stable"]
                        && scope["task"]["registered"] == true
                        && scope["task"]["selected_mode"] == "background"
                        && scope["task"]["running_mode"] == "background"
                        && scope["task"]["state"] == 4,
                    "Refresh requires the staged CLI and an existing background service."
                );
                scope["service"] = tasks::signed::review_refresh(
                    config,
                    &location,
                    tasks::signed::Refresh::Service,
                )?;
                ensure!(
                    super::service_target(&scope, scope["stable"]["sha256"].as_str()),
                    CHANGED
                );
            } else if matches!(
                action,
                Action::EnableBackground | Action::GrantBackground | Action::RefreshPassive
            ) {
                ensure!(
                    scope["task"]["registered"] == true
                        && scope["task"]["selected_mode"] == "passive"
                        && scope["task"]["state"] == 4
                        && scope["task"]["running_mode"] == "passive"
                        && scope["task"]["service_epoch"]
                            .as_str()
                            .is_some_and(super::uuid)
                        && scope["task"]["service_generation"].is_u64(),
                    "Background mode requires a registered and running passive service"
                );
                match action {
                    Action::EnableBackground => {
                        scope["background"] = tasks::signed::review(config, &location)?
                    }
                    Action::RefreshPassive => {
                        scope["passive"] = tasks::signed::review_refresh(
                            config,
                            &location,
                            tasks::signed::Refresh::Passive,
                        )?
                    }
                    Action::GrantBackground => {
                        ensure!(
                            scope["notifications"] == true && cli.id() == stable.id(),
                            "First grant requires the staged CLI and notification registration."
                        );
                        grant = Some(super::grant::Installation::open(
                            config, &location, &mut scope, until,
                        )?);
                    }
                    _ => unreachable!(),
                }
            } else if action == Action::InstallService {
                ensure!(scope["task"]["registered"] == false, CHANGED);
                tasks::check_missing(config, &location)?;
            } else {
                ensure!(
                    scope["task"]["registered"] == true && scope["notifications"] == false,
                    CHANGED
                );
            }
            Some(stable)
        };
        ensure!(
            serde_json::to_vec(&scope)?.len() <= 8192,
            "Windows setup review too large"
        );
        Ok(Self {
            grant,
            scope,
            location,
            sid,
            cli,
            stable,
            ownership,
        })
    }
}

pub(super) fn review(config: &Config, action: Action) -> Result<Value> {
    Ok(Review::open(config, action)?.scope)
}

pub(super) fn apply(
    config: &Config,
    action: Action,
    expected: &Value,
    request: &str,
    overall: Option<Instant>,
    recheck: impl Fn() -> Result<()>,
) -> Result<Value> {
    let Review {
        scope,
        location,
        sid,
        cli,
        stable,
        mut ownership,
        grant: _,
    } = Review::open(config, action)?;
    ensure!(&scope == expected, CHANGED);
    let check = || {
        ensure!(
            host::token::Token::of_thread()?.is_none() && host::token::user_sid()? == sid,
            CHANGED
        );
        cli.revalidate()?;
        if let Some(selected) = &stable {
            selected.revalidate()?;
            location.check_existing()?;
        }
        recheck()
    };
    let mut detail = Value::Null;
    match action {
        Action::RepairFolders => {
            // The folder plan retains its handles and calls back before
            // every owner change. It verifies each ACL and owner afterwards.
            ownership.apply(scope["review"].as_str().context(CHANGED)?, check)?;
            drop(ownership);
            location.check_existing()?;
            let after = platform::FolderOwnership::inspect(config, &location.configuration)?;
            ensure!(after.status()?["folders"] == json!([]), UNCONFIRMED);
        }
        Action::InstallService => {
            tasks::install_missing(config, &location, || {
                ensure!(
                    scope["task"] == task(config, &location, &sid)?
                        && scope["notifications"] == notifications(config, &location)?,
                    CHANGED
                );
                check()
            })?;
            let after = task(config, &location, &sid)?;
            ensure!(
                after["registered"] == true
                    && after["selected_mode"] == "passive"
                    && after["running_mode"].is_null()
                    && scope["notifications"] == notifications(config, &location)?,
                UNCONFIRMED
            );
        }
        Action::InstallNotifications => {
            alerts::install_missing(config, || {
                ensure!(task(config, &location, &sid)? == scope["task"], CHANGED);
                check()
            })?;
            ensure!(
                notifications(config, &location)?
                    && task(config, &location, &sid)? == scope["task"],
                UNCONFIRMED
            );
        }
        Action::StartService => {
            detail = tasks::start::start_registered(config, &location, &scope["start"], check)?;
            let after = task(config, &location, &sid)?;
            ensure!(
                after["registered"] == true
                    && after["selected_mode"] == "passive"
                    && after["running_mode"] == "passive"
                    && after["service_epoch"] == detail["epoch"]
                    && after["service_generation"] == detail["generation"]
                    && super::started_instance(&detail, &scope)
                    && scope["notifications"] == notifications(config, &location)?,
                UNCONFIRMED
            );
        }
        Action::GrantBackground => {
            anyhow::bail!("Only the passive service can admit a first grant")
        }
        Action::RefreshPassive | Action::RefreshService => {
            use tasks::signed::Refresh;
            let (kind, mode, id) = if action == Action::RefreshService {
                (
                    Refresh::Service,
                    "background",
                    super::service_refresh_id(request),
                )
            } else {
                (
                    Refresh::Passive,
                    "passive",
                    super::passive_refresh_id(request),
                )
            };
            detail = tasks::signed::refresh_signed(
                kind,
                config,
                &location,
                &scope,
                &id,
                &check,
                overall.context(CHANGED)?,
            )?;
            let after = task(config, &location, &sid)?;
            let ready = &detail["receipt"]["ready"];
            ensure!(
                (match kind {
                    Refresh::Service => super::settled_service(&detail, request, &scope),
                    Refresh::Passive => super::settled_refresh(&detail, request, &scope),
                }) && after["registered"] == true
                    && after["selected_mode"] == mode
                    && after["running_mode"] == mode
                    && after["service_epoch"] == ready["instance"]["epoch"]
                    && after["service_generation"] == ready["generation"]
                    && scope["notifications"] == notifications(config, &location)?,
                UNCONFIRMED
            );
        }
        Action::EnableBackground => {
            detail = tasks::signed::enable(config, &location, &scope, request, &check)?;
            let after = task(config, &location, &sid)?;
            ensure!(
                after["registered"] == true
                    && after["selected_mode"] == "background"
                    && after["running_mode"] == "background"
                    && scope["notifications"] == notifications(config, &location)?,
                UNCONFIRMED
            );
            detail["service_epoch"] = after["service_epoch"].clone();
            detail["service_generation"] = after["service_generation"].clone();
            let status = crate::desktop::status(&location)?;
            detail["effective_mode"] = super::observed_mode(&status, &scope, &detail)?.clone();
            ensure!(super::settled_choice(&detail, request, &scope), UNCONFIRMED);
        }
    }
    let mut result = json!({"schema":1,"action":action,"configuration":location.configuration,
        "changed":true,"started":matches!(action,Action::StartService|Action::EnableBackground|Action::RefreshPassive|Action::RefreshService),
        "stopped":matches!(action,Action::EnableBackground|Action::RefreshPassive|Action::RefreshService)});
    if !detail.is_null() {
        result["detail"] = detail;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_task_must_be_explicit_and_uncontested() {
        let sid = "S-1-5-21-1001";
        let config = "a".repeat(64);
        let mut status = json!({
            "schema":1,"operation":"status","configuration":config,"task_name":format!("hgs-desktop-{sid}"),
            "registered":false,"changed":false,"selected_mode":null,"running_mode":null,
            "pending_transition":null,"first_choice_lost":null,
        });
        let check = |value: &Value| task_scope(value, &config, sid);
        assert_eq!(check(&status).unwrap()["registered"], false);
        for key in [
            "registered",
            "pending_transition",
            "first_choice_lost",
            "selected_mode",
            "running_mode",
        ] {
            let mut incomplete = status.clone();
            incomplete.as_object_mut().unwrap().remove(key);
            assert!(check(&incomplete).is_err());
        }
        for (key, value) in [
            ("operation", json!("install")),
            ("task_name", json!("hgs-desktop-S-1-5-21-1002")),
            ("configuration", json!("b".repeat(64))),
            ("changed", json!(true)),
            ("pending_transition", json!({})),
            ("first_choice_lost", json!("unknown")),
            ("running_mode", json!("passive")),
            ("selected_mode", json!("background")),
        ] {
            let mut changed = status.clone();
            changed[key] = value;
            assert!(check(&changed).is_err());
        }
        status["registered"] = true.into();
        assert!(check(&status).is_err());
        status["selected_mode"] = "background".into();
        let original = check(&status).unwrap();
        status["selected_mode"] = "passive".into();
        assert_ne!(original, check(&status).unwrap());
    }
}
