//! An opt-in service for disposable, already initialized profiles. This is
//! a build qualification boundary, not a way to register a reduced service.
use super::{cli, Config, Hello, Location, ABI, STARTUP_REFUSED};
use super::{handoff, store, StartupRefused};
use crate::platform;
use anyhow::{ensure, Context, Result};
use std::{path::Path, sync::Arc};

pub(super) struct Lease {
    pub owner: Arc<platform::FileLock>,
    pub handoff: store::HandoffLock,
    _notifications: Option<platform::FileLock>,
}

impl Lease {
    pub fn acquire(location: &Location, registered: bool, background: bool) -> Result<Self> {
        ensure!(!registered && !background, "qualification must be passive");
        let owner = Arc::new(
            location
                .existing_lock()?
                .context("missing service owner lock")?,
        );
        let handoff = location.handoff_lock()?;
        ensure!(
            handoff::marker(location, &handoff)?
                .is_none_or(|m| m.phase == zerus_desktop_migration::Phase::Revoked),
            "existing handoff needs its original service"
        );
        let notifications = location.notification_host_exclusion()?;
        Ok(Self {
            owner,
            handoff,
            _notifications: notifications,
        })
    }
}

pub(super) fn run(config: &Config) -> cli::Result<i32> {
    let checked = || -> Result<Location> {
        let home = Path::new(&config.home);
        let tmp = Path::new("/tmp").canonicalize()?;
        ensure!(
            home.parent() == Some(tmp.as_path())
                && home
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.starts_with("zerus-handoff-"))
                && config.dir == home.join("config")
                && config.state == home.join("state")
                && config.peers.is_empty()
                && config.machines.is_empty(),
            "expected isolated desktop qualification profile"
        );
        let root = config.state.join("desktop");
        for path in [home, &config.dir, &config.state, &root] {
            ensure!(path.canonicalize()? == path, "unexpected profile link");
            let info = path.metadata()?;
            use std::os::unix::fs::MetadataExt;
            ensure!(
                info.is_dir()
                    && info.uid() == unsafe { libc::geteuid() }
                    && info.mode() & 0o077 == 0,
                "expected private qualification directory"
            );
        }
        let location = Location::new(config)?;
        ensure!(location.root == root, "unexpected qualification store");
        location.check_existing()?;
        Ok(location)
    };
    checked()
        .context(StartupRefused)
        .and_then(|location| super::serve(config, location, false, false))
        .context("desktop qualification refused")
        .map_err(|error| {
            cli::Error::new(
                if error.is::<StartupRefused>() {
                    STARTUP_REFUSED
                } else {
                    1
                },
                format!("{error:#}"),
            )
        })?;
    Ok(0)
}

// Reject before delegating the socket to any importer, publisher, worker
// or authenticated frontend. Only an unadorned ping can carry a request.
pub(super) fn admit(hello: &Hello, configuration: &str) -> Result<()> {
    ensure!(
        hello.abi == ABI && hello.configuration == configuration,
        "wrong desktop scope"
    );
    let allowed = match (hello.op.as_str(), &hello.request) {
        ("watch" | "status", None) => true,
        ("request", Some(value)) => {
            value.as_object().is_some_and(|v| v.len() == 2)
                && value["op"] == "ping"
                && value["request_id"]
                    .as_str()
                    .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s))
        }
        _ => false,
    };
    ensure!(allowed, "unsupported qualification request");
    Ok(())
}
