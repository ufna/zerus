//! The first Windows grant is a signed, installation-specific operation.
//! Only the matching live passive actor can spend it. No frontend envelope,
//! supplied path, manual rearm or remote command is accepted on this lane.
use super::*;
use crate::desktop::{
    ownership::{self, InitialPassive, Origin},
    store::{Location, Store},
    ui_authority,
    windows_registration::start,
};
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
    },
};
use zerus_client_core::desktop::{
    ownership::Action as OwnerAction,
    ui_requests::Request,
    windows::{image::PinnedImage, process::Original},
    Build,
};

pub(in crate::desktop) const OP: &str = "windows_first_grant";
const REFUSED: &str = "A first grant needs the exact reviewed Windows installation, sign-in and unused passive service.";
const ACTION: Action = Action::GrantBackground;

// This is the Windows consumer's connection preference, not the GUI login
// item. A different configuration or unreadable existing value is a refusal.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
const KEY: &str = r"Software\hgdev\Zerus";
const VALUE: &str = "DesktopServiceConfiguration";

fn selected(configuration: &str) -> Result<bool> {
    let mut buffer = [0u16; 65];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: fixed, nul-terminated subkey and name, bounded UTF-16 output.
    match unsafe {RegGetValueW(HKEY_CURRENT_USER,wide(KEY).as_ptr(),wide(VALUE).as_ptr(),RRF_RT_REG_SZ,
        std::ptr::null_mut(),buffer.as_mut_ptr().cast(),&mut bytes)} {
        ERROR_FILE_NOT_FOUND=>Ok(false),
        ERROR_SUCCESS if bytes==130 && hash(configuration) && wide(configuration)==buffer=>Ok(true),
        _=>bail!("Windows service connection preference unavailable or already set to another configuration.")
    }
}

fn connect(configuration: &str) -> Result<()> {
    ensure!(hash(configuration), REFUSED);
    if !selected(configuration)? {
        let data = wide(configuration);
        let mut handle = std::ptr::null_mut();
        // SAFETY: the target is always this user's fixed Zerus setting.
        // On a fresh Windows profile even the application key may be absent.
        let opened = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(KEY).as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut handle,
                std::ptr::null_mut(),
            )
        };
        ensure!(
            opened == ERROR_SUCCESS,
            "Cannot open the per-user Windows settings."
        );
        // SAFETY: handle was opened above. The buffer includes its final nul.
        let result = unsafe {
            let result = RegSetValueExW(
                handle,
                wide(VALUE).as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            );
            RegCloseKey(handle);
            result
        };
        ensure!(
            result == ERROR_SUCCESS && selected(configuration)?,
            "Windows connection preference not confirmed."
        );
    }
    Ok(())
}

pub(super) struct Installation {
    gui: PinnedImage,
    bundled: PinnedImage,
    passive: InitialPassive,
    origin: Origin,
}

impl Installation {
    pub(super) fn open(
        config: &Config,
        location: &Location,
        scope: &mut Value,
        until: Instant,
    ) -> Result<Self> {
        let policy = receiver::policy(&directory(config, false)?)?;
        let pair = policy
            .first_grant
            .filter(Pair::valid)
            .context("Provision the reviewed Windows app and CLI hashes for the first grant.")?;
        let image =
            std::path::Path::new(&config.home).join("AppData/Local/Programs/Zerus/hgs-tray.exe");
        let gui = PinnedImage::open(&image)?;
        let bundled = PinnedImage::open(&image.with_file_name("hgs.exe"))?;
        let installed = ui_authority::Scope::new(config, location);
        ensure!(
            installed.installed_frontend(&image) == Some(image.as_path())
                && scope["cli"]["sha256"] == pair.cli
                && gui.sha256(256 * 1024 * 1024, until)? == pair.gui
                && bundled.sha256(256 * 1024 * 1024, until)? == pair.cli,
            REFUSED
        );
        let passive = InitialPassive::capture(location)?;
        let session = start::start_scope(config, location)?;
        let original = crate::desktop::windows_registration::signed::first_instance(
            config,
            location,
            &scope["task"],
        )?;
        start::check_console(&session)?;
        scope["grant"] = json!({"journal":passive.journal(),"binding":passive.binding(location)?,
            "installation":pair,"gui_id":format!("{:?}",gui.id()),"bundled_id":format!("{:?}",bundled.id()),
            "original":original,"console":session,"connected_at_startup":selected(&location.configuration)?});
        let origin = Origin::capture(
            &image,
            Build {
                version: pair.version,
                source_commit: pair.commit,
                source_dirty: Some(false),
            },
        )?;
        Ok(Self {
            gui,
            bundled,
            passive,
            origin,
        })
    }
}

pub(super) fn submit(config: &Config, envelope: &Envelope, scope: &Value) -> Result<Value> {
    let location = Location::new(config)?;
    let result = crate::desktop::exchange(&location, OP, Some(serde_json::to_value(envelope)?))?
        .context(REFUSED)?;
    ensure!(
        result["completed"] == true
            && result["review"] == envelope.claim.review
            && confirmed_grant(&result["result"]["detail"], &envelope.claim.request, scope),
        REFUSED
    );
    let status = crate::desktop::status(&location)?;
    ensure!(
        status["desktop_ownership"] == result["result"]["detail"]["current"]
            && status["lifecycle"]["epoch"] == scope["task"]["service_epoch"]
            && status["lifecycle"]["generation"] == scope["task"]["service_generation"]
            && selected(&location.configuration)?,
        REFUSED
    );
    Ok(result)
}

pub(in crate::desktop) const CHECK: &str = "windows_first_grant_check";

// Review tests the same peer and profile proofs before reserving any action.
// It accepts only a comparison digest, never an envelope or command.
pub(super) fn check_actor(config: &Config, machine: &str, scope: &Value) -> Result<()> {
    let location = Location::new(config)?;
    let digest = scope_digest(machine, ACTION, scope)?;
    let reply =
        crate::desktop::exchange(&location, CHECK, Some(json!(digest)))?.context(REFUSED)?;
    match reply["code"].as_str() {
        Some("peer") => bail!("The passive service cannot verify the setup client."),
        Some("installation") => {
            bail!("The passive service cannot verify its installation or original task.")
        }
        Some("profile") => bail!("The passive service cannot read its own deployment policy."),
        Some("scope") => bail!("Service and setup client observed different scopes."),
        _ => {}
    }
    ensure!(
        reply["review"] == digest && reply["pid"] == scope["grant"]["original"]["instance"]["pid"],
        "Passive service did not verify the installed pair and sign-in for this review."
    );
    Ok(())
}

pub(in crate::desktop) fn preview(
    location: &ui_authority::Scope,
    pid: u32,
    input: &Value,
) -> Result<Value> {
    let digest = input.as_str().filter(|s| hash(s)).context(REFUSED)?;
    let config = location.setup_config.as_ref().context(REFUSED)?;
    let machine = crate::swarm::existing_local_node_id(config).context(REFUSED)?;
    if let Err(error) = inspect(location, pid, &machine, digest) {
        let code = match error.to_string().as_str() {
            "peer" => "peer",
            "installation" => "installation",
            _ => "scope",
        };
        return Ok(json!({"code":code}));
    }
    Ok(json!({"review":digest,"pid":std::process::id()}))
}

fn inspect(
    location: &ui_authority::Scope,
    pid: u32,
    machine: &str,
    digest: &str,
) -> Result<(Original, PinnedImage, native::Review)> {
    let config = location.setup_config.as_ref().context(REFUSED)?;
    let client = Original::open(pid).context("peer")?;
    ensure!(client.own && client.current(), REFUSED);
    let cli = PinnedImage::for_process(&client.handle()).context("peer")?;
    let image =
        PinnedImage::open(&crate::host::staging::Layout::new(&config.home, &config.dir).cli)?;
    ensure!(image.id() == cli.id(), REFUSED);
    let review = native::Review::open(config, ACTION).context("installation")?;
    ensure!(
        review.scope["configuration"] == location.configuration
            && review.scope["cli"]["identity"]
                == format!("{:016x}:{:032x}", cli.id().0, cli.id().1)
            && scope_digest(machine, ACTION, &review.scope)? == digest
            && review.scope["grant"]["original"]["instance"]["pid"] == std::process::id()
            && review.scope["grant"]["console"]["session"]
                == crate::host::token::windows_session()?,
        REFUSED
    );
    Ok((client, cli, review))
}

pub(in crate::desktop) struct Ticket {
    machine: String,
    envelope: Envelope,
    client: Original,
    cli: PinnedImage,
    pair: Installation,
    scope: Value,
    directory: Directory,
}

impl Ticket {
    /// Called off the actor thread. Reconstruct the entire signed review
    /// from this service's configuration, including registration and epoch.
    pub(in crate::desktop) fn authenticate(
        location: &ui_authority::Scope,
        pid: u32,
        value: &Value,
    ) -> Result<Self> {
        let config = location.setup_config.as_ref().context(REFUSED)?;
        let envelope: Envelope = serde_json::from_value(value.clone())?;
        let machine = crate::swarm::existing_local_node_id(config).context(REFUSED)?;
        let directory = directory(config, false)?;
        receiver::verify(
            &receiver::policy(&directory)?,
            &envelope,
            &machine,
            ACTION,
            &envelope.claim.review,
            chrono::Utc::now().timestamp_millis(),
        )?;
        let (client, cli, review) = inspect(location, pid, &machine, &envelope.claim.review)?;
        Ok(Self {
            machine,
            envelope,
            client,
            cli,
            pair: review.grant.context(REFUSED)?,
            scope: review.scope,
            directory,
        })
    }

    pub(in crate::desktop) fn apply(
        self,
        config: &Config,
        location: &Location,
        store: &mut Store,
        status: &Value,
    ) -> Result<Value> {
        ensure!(first_actor(status, &self.scope), REFUSED);
        self.pair.passive.check(location)?;
        receiver::execute(
            &self.directory,
            &self.machine,
            ACTION,
            &self.scope,
            &self.envelope,
            || chrono::Utc::now().timestamp_millis(),
            |check| {
                let permit = Permit {
                    ticket: &self,
                    config,
                    check,
                };
                permit.check()?;
                let receipt = ownership::first_grant(
                    location,
                    store,
                    status["lifecycle"]["epoch"].as_str().context(REFUSED)?,
                    permit,
                )?;
                ensure!(receipt.service_granted() && receipt.revision == 1, REFUSED);
                Permit {
                    ticket: &self,
                    config,
                    check,
                }
                .check()?;
                connect(&location.configuration)?;
                let mut detail = serde_json::to_value(receipt)?;
                detail["connected_at_startup"] = true.into();
                ensure!(
                    confirmed_grant(&detail, &self.envelope.claim.request, &self.scope),
                    REFUSED
                );
                Ok(
                    json!({"schema":1,"action":ACTION,"configuration":location.configuration,
                    "changed":true,"started":false,"stopped":false,"detail":detail}),
                )
            },
        )
    }
}

/// Cannot be deserialized, cloned or used with another request.
pub(in crate::desktop) struct Permit<'a> {
    ticket: &'a Ticket,
    config: &'a Config,
    check: &'a dyn Fn() -> Result<()>,
}
impl Permit<'_> {
    pub(in crate::desktop) fn command(&self) -> Result<(Request, Origin)> {
        self.check()?;
        Ok((
            Request::DesktopOwnership {
                request_id: self.ticket.envelope.claim.request.clone(),
                action: OwnerAction::Grant,
                journal: Some(self.ticket.pair.passive.journal().into()),
                revision: 0,
            },
            self.ticket.pair.origin.clone(),
        ))
    }
    pub(in crate::desktop) fn check(&self) -> Result<()> {
        let t = self.ticket;
        ensure!(
            t.client.own
                && t.client.current()
                && t.pair.origin.current()
                && crate::swarm::existing_local_node_id(self.config).context(REFUSED)? == t.machine
                && crate::host::token::user_sid()? == t.scope["sid"]
                && selected(t.scope["configuration"].as_str().context(REFUSED)?)?
                    == t.scope["grant"]["connected_at_startup"],
            REFUSED
        );
        ensure!(
            t.scope["grant"]["console"]["session"] == crate::host::token::windows_session()?
                && t.scope["grant"]["original"]["instance"]["pid"] == std::process::id(),
            REFUSED
        );
        t.cli.revalidate()?;
        t.cli.matches_process(&t.client.handle())?;
        t.pair.gui.revalidate()?;
        t.pair.bundled.revalidate()?;
        start::check_console(&t.scope["grant"]["console"])?;
        (self.check)()
    }
}
