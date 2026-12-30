//! An opt-in service for disposable, already initialized profiles. This is
//! a build qualification boundary, not a way to register a reduced service.
use super::{cli, Config, Hello, Location, ABI, STARTUP_REFUSED};
use super::{fleet, handoff, presence_admission, presence_worker, store, StartupRefused};
use crate::platform;
use anyhow::{ensure, Context, Result};
use std::{path::Path, sync::Arc};

pub(super) struct Lease {
    pub owner: Arc<platform::FileLock>,
    pub handoff: store::HandoffLock,
    pub presence: Option<presence_admission::Guard>,
    _notifications: Option<platform::FileLock>,
}

impl Lease {
    pub fn acquire(location: &Location, registered: bool, background: bool) -> Result<Self> {
        ensure!(!registered, "qualification cannot be registered");
        let owner = Arc::new(
            location
                .existing_lock()?
                .context("missing service owner lock")?,
        );
        let handoff = location.handoff_lock()?;
        let marker = handoff::marker(location, &handoff)?;
        ensure!(
            marker
                .is_none_or(|m| !background && m.phase == zerus_desktop_migration::Phase::Revoked),
            "existing handoff needs its original service"
        );
        let notifications = location.notification_host_exclusion()?;
        Ok(Self {
            owner,
            handoff,
            _notifications: notifications,
            presence: background
                .then(|| presence_admission::fence(location))
                .transpose()?,
        })
    }
}

pub(super) fn run(config: &Config, background: bool) -> cli::Result<i32> {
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
        if background {
            // Use the ordinary watch source's unindexed path so the source
            // does not launch a detached listing indexer.
            let index = config.state.join("listing-metadata");
            ensure!(
                index.canonicalize()? == index
                    && platform::verify_private(&index, platform::Private::Directory)?
                    && handoff::read_private(&index.join("disabled"), 2)? == b"1\n",
                "qualification requires the private listing index disabled"
            );
            for (name, dir) in [
                ("TMUX_TMPDIR", "tmux"),
                ("TMPDIR", "tmp"),
                ("XDG_RUNTIME_DIR", "tmp"),
            ] {
                let path = home.join(dir);
                ensure!(
                    std::env::var_os(name).as_deref() == Some(path.as_os_str())
                        && path.canonicalize()? == path
                        && platform::verify_private(&path, platform::Private::Directory)?,
                    "expected private qualification {name}"
                );
            }
            #[cfg(target_os = "linux")]
            ensure!(
                [
                    "WAYLAND_SOCKET",
                    "WAYLAND_DISPLAY",
                    "DISPLAY",
                    "XDG_SESSION_TYPE"
                ]
                .iter()
                .all(|key| std::env::var_os(key).is_none())
                    && std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()
                        == Some(format!("unix:path={}", home.join("tmp/no-bus").display())),
                "qualification requires an isolated presence sampler"
            );
            ensure!(
                std::env::var_os("TMUX").is_none()
                    && std::env::var_os("TMUX_PANE").is_none()
                    && std::env::var("HGS_PEERS").as_deref() == Ok(""),
                "expected isolated local fleet"
            );
        }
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
        .and_then(|location| super::serve(config, location, background, false))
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

// A qualification source inherits only the disposable profile. The production
// supervisor still owns its child, reader, ingress permits, and physical join.
pub(super) fn spawn_local(
    command: &mut std::process::Command,
) -> std::io::Result<std::process::Child> {
    let home = std::env::var_os("HOME")
        .ok_or_else(|| std::io::Error::other("missing qualification home"))?;
    let home = Path::new(&home);
    command
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("HGS_CONFIG_DIR", home.join("config"))
        .env("HGS_STATE_DIR", home.join("state"))
        .env("HGS_PEERS", "")
        .env("TMUX_TMPDIR", home.join("tmux"))
        .env("TMPDIR", home.join("tmp"))
        .env("XDG_RUNTIME_DIR", home.join("tmp"))
        .env("PATH", "/dev/null")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", home.join("tmp/no-bus").display()),
        );
    platform::spawn_service_child(command)
}

// This owner observes local fleet connectivity and holds the production
// presence writer. It has no effect, workflow or catalog database writer.
pub(super) struct Background {
    fleet: fleet::Runtime,
    packets_read: u64,
    presence: presence_worker::Runtime,
}

impl Background {
    pub fn start(
        location: &Location,
        epoch: &str,
        wake: zerus_client_core::source::CatalogWake,
        fence: presence_admission::Guard,
    ) -> Result<Self> {
        let presence = presence_worker::Runtime::start_fenced(location, fence)?;
        Ok(Self {
            fleet: fleet::Runtime::qualification(epoch, wake)?,
            presence,
            packets_read: 0,
        })
    }

    pub fn poll(&mut self) -> bool {
        for _ in 0..16 {
            if self.fleet.poll().is_none() {
                return false;
            }
            self.packets_read = self.packets_read.saturating_add(1);
        }
        true
    }

    pub fn decorate(&self, value: &mut serde_json::Value) {
        self.fleet.decorate(value);
        let presence = self.presence.status();
        value["ownership"] = "background_service".into();
        value["writers_enabled"] = presence["writer_active"].clone();
        value["components"]["presence"] = presence["code"].clone();
        value["lifecycle"]["background"]["presence"] = presence;
        value["qualification"]["local_packets_read"] = self.packets_read.into();
    }

    pub fn drain(&mut self) -> Result<bool> {
        self.presence.request_stop();
        // Preserve the serving owner through every fleet join, including when
        // joining the presence worker will report a panic.
        if !self.fleet.stop() {
            return Ok(false);
        }
        self.presence.stop()
    }
}
