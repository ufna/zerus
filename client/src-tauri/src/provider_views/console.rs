//! A single, in-memory connection to an explicitly trusted local operator.
//! Neither provider discovery nor the installed provider registry uses this route.

use super::{forbidden, hex, local, operator_request, valid_provider, FAILED};
use crate::native_text::render;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::{Mutex, Semaphore};
use zerus_client_core::text;

type Result<T> = std::result::Result<T, &'static str>;

static PICKER: Semaphore = Semaphore::const_new(1);
static REQUESTS: Semaphore = Semaphore::const_new(4);
static CURRENT: Mutex<Option<Connection>> = Mutex::const_new(None);

pub(super) fn available() -> bool {
    std::env::var_os("ZERUS_CLIENT_REPLAY").is_none_or(|s| s.is_empty())
}

pub(super) struct Endpoint {
    path: PathBuf,
    directory: File,
    socket: File,
}

impl Endpoint {
    fn pin(folder: &Path) -> io::Result<Self> {
        let path = folder.join("views.sock");
        if !folder.is_absolute()
            || path.to_str().is_none_or(|s| {
                s.len() > 4096
                    || s.chars()
                        .any(|c| forbidden(c) || c == '\u{00ad}' || c != ' ' && c.is_whitespace())
            })
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // Keep both inodes alive from before the trust prompt until disconnect.
        // O_PATH also avoids opening a substituted FIFO or device for I/O.
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(folder)?;
        let socket = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(&path)?;
        let pin = Self {
            path,
            directory,
            socket,
        };
        // SAFETY: geteuid has no arguments or preconditions.
        pin.check(unsafe { libc::geteuid() })?;
        Ok(pin)
    }

    fn check(&self, uid: u32) -> io::Result<()> {
        let folder = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if folder.canonicalize()?.as_os_str() != folder.as_os_str() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        for (file, path, directory) in [
            (&self.directory, folder, true),
            (&self.socket, self.path.as_path(), false),
        ] {
            let held = file.metadata()?;
            let current = path.symlink_metadata()?;
            if (held.dev(), held.ino()) != (current.dev(), current.ino())
                || current.uid() != uid
                || current.mode() & 0o077 != 0
                || if directory {
                    !current.is_dir()
                } else {
                    !current.file_type().is_socket() || current.nlink() != 1
                }
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(())
    }

    pub(super) async fn checked_address(self: &Arc<Self>, uid: u32) -> io::Result<PathBuf> {
        let pin = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            pin.check(uid)?;
            // Linux resolves this magic link directly to the pinned socket,
            // even if its directory entry is swapped during connect(2).
            Ok(PathBuf::from(format!(
                "/proc/self/fd/{}",
                pin.socket.as_raw_fd()
            )))
        })
        .await?
    }
}

fn pick(app: &tauri::AppHandle) -> Result<Option<Endpoint>> {
    let window = crate::main_window(app).ok_or(FAILED)?;
    let Some(folder) = app
        .dialog()
        .file()
        .set_title(render(&text!("Choose the local operator folder")))
        .set_parent(&window)
        .blocking_pick_folder()
    else {
        return Ok(None);
    };
    let pin = Endpoint::pin(&folder.into_path().map_err(|_| FAILED)?).map_err(|_| FAILED)?;
    let body = render(&text!("This operator supplies pages, session groups and notices until you disconnect or quit Zerus. It receives the actions, text and files you submit and can act with your account’s permissions. Connect only if you trust the operator at this address."));
    let accepted = app
        .dialog()
        .message(format!("{body}\n\n{}", pin.path.display()))
        .title(render(&text!("Trust this local operator?")))
        .parent(&window)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            render(&text!("Trust and connect")),
            render(&text!("Cancel")),
        ))
        .blocking_show();
    Ok((accepted && crate::main_window(app).is_some()).then_some(pin))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    providers: Vec<String>,
}

#[derive(Default)]
struct Page {
    id: String,
    offer: Option<String>,
    // Keep the last submitted ticket even if only the renderer lost the
    // terminal reply. A newer unresolved operator action is independent.
    receipt: Option<String>,
    pending: Option<String>,
}

struct Connection {
    id: String,
    endpoint: Arc<Endpoint>,
    pages: Vec<Page>,
}

impl Connection {
    async fn attach(endpoint: Endpoint) -> Result<Self> {
        let endpoint = Arc::new(endpoint);
        let Inventory { providers } = local::pinned(endpoint.clone(), json!({"op":"list"})).await?;
        if !(1..=4).contains(&providers.len())
            || providers
                .iter()
                .enumerate()
                .any(|(i, id)| !valid_provider(id) || providers[..i].contains(id))
        {
            return Err(FAILED);
        }
        Ok(Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            endpoint,
            pages: providers
                .into_iter()
                .map(|id| Page {
                    id,
                    ..Page::default()
                })
                .collect(),
        })
    }

    fn description(&self) -> Value {
        let providers: Vec<_> = self.pages.iter().map(|page| &page.id).collect();
        json!({"connection":self.id,"providers":providers})
    }

    async fn exchange(&mut self, request: Value) -> Result<Value> {
        let request = operator_request(request)?;
        let id = request["provider"].as_str().ok_or(FAILED)?;
        let page = self.pages.iter_mut().find(|p| p.id == id).ok_or(FAILED)?;
        // A projection takes only a discovered ID. It can neither issue a
        // page offer nor replace an outstanding receipt.
        if request["op"] == "groups" {
            return local::pinned(self.endpoint.clone(), request).await;
        }
        if request["surface"] != "page" {
            return Err(FAILED);
        }
        match request["op"].as_str() {
            Some("view") => {
                page.offer = None;
                let reply: Value = local::pinned(self.endpoint.clone(), request).await?;
                let token = reply["token"].as_str().filter(|s| hex(s)).ok_or(FAILED)?;
                let pending = reply.get("unresolved");
                if !reply["view"].is_object()
                    || reply.as_object().ok_or(FAILED)?.len() != 2 + usize::from(pending.is_some())
                {
                    return Err(FAILED);
                }
                if let Some(item) = pending {
                    let mut lookup = item.as_object().ok_or(FAILED)?.clone();
                    if lookup.len() != 3 {
                        return Err(FAILED);
                    }
                    lookup.insert("op".into(), json!("outcome"));
                    lookup.insert("provider".into(), json!(page.id));
                    let old = item["token"].as_str().ok_or(FAILED)?;
                    if !super::valid(&Value::Object(lookup)) || old == token {
                        return Err(FAILED);
                    }
                    // A previous tab action can block this provider. The page
                    // can explain that condition but cannot settle the tab.
                    if item["surface"] == "page" && page.pending.is_none() {
                        page.pending = Some(old.to_owned());
                    }
                } else if page.pending.is_none() {
                    page.offer = Some(token.to_owned());
                }
                return Ok(reply);
            }
            Some("command")
                if page.pending.is_none() && page.offer.as_deref() == request["token"].as_str() =>
            {
                // Consume before I/O. A lost reply permits an outcome lookup only.
                page.receipt = page.offer.take();
                page.pending.clone_from(&page.receipt);
            }
            Some("outcome")
                if page.receipt.as_deref() == request["token"].as_str()
                    || page.pending.as_deref() == request["token"].as_str() => {}
            _ => return Err(FAILED),
        }
        let checking = page.pending.as_deref() == request["token"].as_str();
        let reply: Value = local::pinned(self.endpoint.clone(), request).await?;
        if reply.as_object().ok_or(FAILED)?.len() != 1
            || !matches!(
                reply["status"].as_str(),
                Some("applied" | "stale" | "refused" | "unknown")
            )
        {
            return Err(FAILED);
        }
        if checking && reply["status"] != "unknown" {
            page.receipt = page.pending.take();
        }
        Ok(reply)
    }
}

pub(super) async fn connect(app: tauri::AppHandle) -> Result<Option<Value>> {
    let _picker = PICKER.try_acquire().map_err(|_| FAILED)?;
    let Some(endpoint) = tokio::task::spawn_blocking(move || pick(&app))
        .await
        .map_err(|_| FAILED)??
    else {
        return Ok(None);
    };
    // Keep an existing attachment intact on cancellation or any failed probe.
    let connection = Connection::attach(endpoint).await?;
    let description = connection.description();
    *CURRENT.lock().await = Some(connection);
    Ok(Some(description))
}

fn current<'a>(slot: &'a mut Option<Connection>, id: &str) -> Result<&'a mut Connection> {
    slot.as_mut().filter(|c| c.id == id).ok_or(FAILED)
}

pub(super) async fn views(id: &str, request: Value) -> Result<Value> {
    let _slot = REQUESTS.try_acquire().map_err(|_| FAILED)?;
    // Serialize the entire bounded exchange with disconnect and replacement.
    // No old request can begin writing once a new handle has been returned.
    let mut slot = CURRENT.lock().await;
    current(&mut slot, id)?.exchange(request).await
}

pub(super) async fn disconnect(id: &str) -> Result<()> {
    let mut slot = CURRENT.lock().await;
    current(&mut slot, id)?;
    *slot = None;
    Ok(())
}

#[cfg(test)]
mod tests;
