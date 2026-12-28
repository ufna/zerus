//! A new desktop launch may reuse the title of a terminal session. Its
//! technical address remains unique even for readers that select by name.
//! Never reinterpret a requested resume, fork or switch as a new session.
use super::*;
use repositories::directory::Directory;

const DIR: &str = "session-addresses";
const REPEAT: &str = "This launch has already been requested. Check its result in Sessions.";

pub(crate) fn unused(launch: &str) -> Result<()> {
    if !zerus_client_core::creation::canonical_uuid(launch) {
        return Err("Invalid launch ID".into());
    }
    let root = root();
    for path in [
        root.join(DIR).join(launch),
        root.join("launches").join(format!("{launch}.json")),
        root.join("launches").join(format!("{launch}.end.json")),
    ] {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => return Err(REPEAT.into()),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

/// A collision changes only this launch's prospective address. Even a stopped
/// holder keeps its account, terminal binding and native input namespace.
pub(crate) fn resolve(
    requested: &str,
    launch: &str,
    allocation: &Allocation,
    occupied: bool,
) -> Result<Option<String>> {
    unused(launch)?;
    if !occupied {
        return Ok(None);
    }
    let _guard = lock(None)?;
    let holder = storage::read_selected_metadata(requested).map_err(|_| {
        "Cannot verify the session using this name. Check Sessions before starting another."
    })?;
    if string(&holder, "launch_id") == launch {
        return Err(REPEAT.into());
    }
    if string(&holder, "run_id").is_empty() || !storage::binding_agent(&holder) {
        return Err("Cannot verify the session using this name.".into());
    }
    let address = zerus_client_core::creation::addressed_name(requested, allocation.session())
        .ok_or("Choose a shorter session name to distinguish this session.")?;
    if labels::terminal_taken(&address)? {
        return Err("Cannot reserve a separate session address.".into());
    }
    Ok(Some(address))
}

/// A repeated request must never mint another address, including after a
/// crash or a rename. Reserve before the native launch. An unknown outcome
/// cannot authorize deleting this small durable receipt.
pub(crate) fn reserve(launch: &str, allocation: &Allocation, address: &str) -> Result<()> {
    let _guard = lock(None)?;
    unused(launch)?;
    if labels::terminal_taken(address)? {
        return Err("The new session address is already in use.".into());
    }
    let path = crate::platform::canonical(root()).map_err(|e| e.to_string())?;
    let addresses = Directory::open(&path)?.ensure_child(DIR)?;
    if !addresses.private()? {
        return Err("Expected a private session address directory.".into());
    }
    addresses.write_new(launch, allocation.session().as_bytes())
}
