//! Unlike an original window permit, this admission is made in one selected
//! CLI under a verified local person turn or a scoped controller signature.
//! Only the fixed owner-action entry can present its one IPC request.
use super::super::owner_action::{self, Submission};
use super::*;
use zerus_client_core::desktop::ownership::Action;

// A macOS LaunchAgent runs the signed bundle companion. The installed
// shell hgs is a different executable selected by that LaunchAgent. Pin it
// before listening and do not accept a replacement from the same path.
#[cfg(target_os = "macos")]
static RUNNER: std::sync::OnceLock<Option<platform::FileIdentity>> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub(in crate::desktop) fn pin_runner() {
    use std::os::unix::fs::MetadataExt;
    RUNNER.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("HGS_EXECUTABLE")?);
        let info = std::fs::symlink_metadata(&path).ok()?;
        if !path.is_absolute()
            || !info.is_file()
            || info.uid() != unsafe { libc::geteuid() }
            || info.nlink() != 1
            || info.mode() & 0o022 != 0
            || !platform::executable(&path)
        {
            return None;
        }
        Some(platform::FileIdentity {
            device: info.dev(),
            inode: info.ino(),
            modified: info.mtime(),
            modified_nanos: info.mtime_nsec(),
        })
    });
}

fn selected_cli(identity: platform::FileIdentity, own: platform::FileIdentity) -> bool {
    #[cfg(target_os = "macos")]
    if RUNNER.get() == Some(&Some(identity)) {
        return true;
    }
    identity == own
}

// Read-only compatibility hint for review before a controller spends its
// one reservation. The actual IPC peer is still authenticated independently.
fn runner_id(id: platform::FileIdentity) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(id.device.to_le_bytes());
    hash.update(id.inode.to_le_bytes());
    hash.update(id.modified.to_le_bytes());
    hash.update(id.modified_nanos.to_le_bytes());
    hex::encode(hash.finalize())
}

pub(in crate::desktop) fn describe_runners(status: &mut Value) {
    static IMAGES: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    status["owner_action_images"] = IMAGES
        .get_or_init(|| {
            let images = platform::image_identity().into_iter();
            #[cfg(target_os = "macos")]
            let images = images.chain(RUNNER.get().copied().flatten());
            serde_json::json!(images.map(runner_id).collect::<Vec<_>>())
        })
        .clone();
}

fn compatible(status: &Value, id: platform::FileIdentity) -> bool {
    let installation = &status["cli_installation"];
    if status.get("executable_upgrade").is_some()
        || matches!(
            installation["disk"].as_str(),
            Some("replaced" | "unavailable")
        )
    {
        return false;
    }
    if let Some(images) = status.get("owner_action_images") {
        let expected = runner_id(id);
        return images.as_array().is_some_and(|ids| {
            (1..=2).contains(&ids.len()) && ids.iter().any(|v| v.as_str() == Some(&expected))
        });
    }
    // Older services report their source but have no runner identity list.
    installation["source"] == env!("ZERUS_CLI_REVISION")
        && installation["version"] == env!("CARGO_PKG_VERSION")
}

pub(in crate::desktop) fn check_installation(status: &Value) -> Result<()> {
    let id = platform::image_identity().context("Owner command image unavailable")?;
    ensure!(
        compatible(status, id),
        "The desktop service and installed CLI are out of sync. Finish the update and review the setting again."
    );
    Ok(())
}

pub(in crate::desktop) struct Image {
    original: Option<(Process, super::super::ownership::Origin, String)>,
}
impl Image {
    pub(in crate::desktop) fn scope(&self) -> Result<Value> {
        Ok(match &self.original {
            None => Value::Null,
            Some((_, origin, instance)) => serde_json::json!({"origin":origin,"instance":instance}),
        })
    }
}

pub(in crate::desktop) fn image(scope: &Scope, request: &Request) -> Result<Image> {
    if !matches!(
        request,
        Request::DesktopOwnership {
            action: Action::Rearm,
            ..
        } | Request::MaintenanceConfigure {
            update: Some(_),
            ..
        }
    ) {
        return Ok(Image { original: None });
    }
    let until = Instant::now() + WAIT;
    let (pid, hello) = zerus_client_core::desktop::probe_service_image_at(
        &owner::instance_path(),
        &uuid::Uuid::new_v4().to_string(),
        &scope.configuration,
    )
    .context("Open the installed Service-mode Zerus application on the selected computer")?;
    let frontend = Process::read(pid)?;
    let path = Path::new(&frontend.executable);
    ensure!(scope.selected_frontend(path), "Unrecognized desktop image");
    check_ancestry(pid, until)?;
    if let Request::MaintenanceConfigure {
        update: Some(update),
        ..
    } = request
    {
        ensure!(
            update.gui.bundle_id == hello.application
                && update.gui.app_version == hello.build.version
                && Some(update.gui.dev_number) == dev_number(&hello.build.version)
                && update.gui.source_commit == hello.build.source_commit
                && platform::file_identity(Path::new(&update.gui.executable))
                    .is_some_and(|id| Some(id) == platform::file_identity(path)),
            "Maintenance image changed"
        );
    }
    let origin = super::super::ownership::Origin::capture(path, hello.build)?;
    ensure!(
        frontend.current() && Instant::now() < until,
        "Desktop changed"
    );
    Ok(Image {
        original: Some((frontend, origin, hello.instance_epoch)),
    })
}

pub(super) struct Live {
    caller: Process,
    image_id: platform::FileIdentity,
    frontend: Option<Process>,
    expires_ms: i64,
    until: Instant,
}
impl Live {
    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            Instant::now() < self.until
                && chrono::Utc::now().timestamp_millis() < self.expires_ms
                && self.caller.current()
                && platform::file_identity(Path::new(&self.caller.executable))
                    == Some(self.image_id)
                && self.frontend.as_ref().is_none_or(Process::current),
            "Owner action expired"
        );
        Ok(())
    }
}

pub(in crate::desktop) struct Ticket {
    pub(in crate::desktop) submission: Submission,
    pub(in crate::desktop) image: Image,
    caller: Process,
    image_id: platform::FileIdentity,
    until: Instant,
}

fn entry(args: &[String], remote: bool, machine: &str, review: &str) -> bool {
    if remote {
        args == [
            "--expect-machine",
            machine,
            "desktop",
            "owner-action",
            "accept",
            "--json",
        ]
    } else {
        args == [
            "desktop",
            "owner-action",
            "apply",
            "--review",
            review,
            "--json",
        ]
    }
}

pub(in crate::desktop) fn authenticate(scope: &Scope, pid: u32, value: &Value) -> Result<Ticket> {
    let until = Instant::now() + WAIT;
    let submission: Submission = serde_json::from_value(value.clone())?;
    submission.check()?;
    let request = owner_action::parse(&submission.request)?;
    let caller = Process::read(pid)?;
    let own = platform::image_identity().context("Service image unavailable")?;
    let image_id = platform::file_identity(Path::new(&caller.executable))
        .context("Missing owner-action relay")?;
    ensure!(
        pid == submission.pid
            && caller.identity.birth == submission.birth
            && selected_cli(image_id, own)
            && caller.arguments()?.get(1..).is_some_and(|args| entry(
                args,
                submission.remote,
                &submission.machine,
                &submission.review
            )),
        "Wrong owner-action relay"
    );
    let config = Config::load()?;
    submission.verify_admission(&config, &request)?;
    let image = image(scope, &request)?;
    ensure!(
        caller.current() && Instant::now() < until,
        "Owner action expired"
    );
    Ok(Ticket {
        submission,
        image,
        caller,
        image_id,
        until,
    })
}
impl Ticket {
    pub(in crate::desktop) fn consume(self) -> Result<Validated> {
        self.submission.check()?;
        let request = owner_action::parse(&self.submission.request)?;
        let mut metadata = Metadata::default();
        let frontend = self.image.original.map(|(process, origin, _)| {
            metadata.ownership = Some(origin);
            process
        });
        let live = Live {
            caller: self.caller,
            image_id: self.image_id,
            frontend,
            expires_ms: self.submission.expires_ms,
            until: self.until,
        };
        live.check()?;
        Ok(Validated(
            request,
            Freshness::Person(Box::new(live)),
            metadata,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_detects_a_replaced_runner_even_when_the_version_matches() {
        let cli = platform::FileIdentity {
            device: 1,
            inode: 2,
            modified: 3,
            modified_nanos: 4,
        };
        let helper = platform::FileIdentity { inode: 10, ..cli };
        let replacement = platform::FileIdentity {
            modified_nanos: 5,
            ..cli
        };
        let mut status = serde_json::json!({"cli_installation":{
            "disk":"current", "source":env!("ZERUS_CLI_REVISION"), "version":env!("CARGO_PKG_VERSION")}});
        assert!(compatible(&status, cli));
        status["cli_installation"]["source"] = "previous".into();
        assert!(!compatible(&status, cli));
        status["owner_action_images"] = serde_json::json!([runner_id(helper), runner_id(cli)]);
        assert!(compatible(&status, helper));
        assert!(compatible(&status, cli));
        assert!(!compatible(&status, replacement));
        status["cli_installation"]["disk"] = "replaced".into();
        assert!(!compatible(&status, cli));
        status["cli_installation"]["disk"] = "current".into();
        status["executable_upgrade"] = serde_json::json!({"new_admission":false});
        assert!(!compatible(&status, cli));
        assert!(!compatible(
            &serde_json::json!({"owner_action_images":[]}),
            cli
        ));
    }
    #[test]
    fn only_the_original_owner_command_may_submit() {
        let local = [
            "desktop",
            "owner-action",
            "apply",
            "--review",
            "digest",
            "--json",
        ]
        .map(str::to_owned);
        let remote = [
            "--expect-machine",
            "machine",
            "desktop",
            "owner-action",
            "accept",
            "--json",
        ]
        .map(str::to_owned);
        assert!(entry(&local, false, "machine", "digest"));
        assert!(entry(&remote, true, "machine", "digest"));
        assert!(!entry(&remote, false, "machine", "digest"));
        assert!(!entry(&remote, true, "other", "digest"));
        assert!(!entry(&local, false, "machine", "changed"));
        for verb in ["request", "frontend-request", "owner-action"] {
            assert!(!entry(
                &["desktop", verb, "--json"].map(str::to_owned),
                false,
                "machine",
                "digest"
            ));
        }
    }
}
