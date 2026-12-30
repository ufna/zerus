//! Some WASAPI drivers block indefinitely in GetMixFormat. Probe only the
//! pinned input format in a disposable copy of this executable. No capture
//! stream or audio is ever opened in that process.
use super::{Error, Request, TIMEOUT};
use crate::device::{find_input, readable, select_input, InputConfig};
use crate::{Failure, DENIED, NOT_OPENED, UNAVAILABLE, UNSUPPORTED};
use cpal::traits::DeviceTrait;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zerus_client_core::actions::{Exit, Invocation};
use zerus_client_core::run::run_cancellable;
use zerus_client_core::voice::{InputFormat, SampleFormat};

const ROLE: &str = "--windows-microphone-format";
const LIMIT: usize = 1024;
const INVALID: Error = (Failure::Other, NOT_OPENED);
const MISSING: Error = (Failure::Other, UNAVAILABLE);
const BAD_FORMAT: Error = (Failure::Other, UNSUPPORTED);
const ACCESS: Error = (Failure::PermissionDenied, DENIED);
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Call from the desktop executable before GUI startup. A library embedder
/// that does not dispatch this role must never relaunch its own executable.
pub fn windows_microphone_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == ROLE) {
        if args.next().is_some() {
            return Some(1);
        }
        // Also bound the child if its parent exits unexpectedly.
        if std::thread::Builder::new()
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(10));
                std::process::exit(5);
            })
            .is_err()
        {
            return Some(1);
        }
        return Some(match probe() {
            Ok(()) => 0,
            Err(ACCESS) => 2,
            Err(MISSING) => 3,
            Err(BAD_FORMAT) => 4,
            Err(_) => 1,
        });
    }
    ENABLED.store(true, Ordering::Release);
    None
}

fn probe() -> Result<(), Error> {
    let mut id = String::new();
    std::io::stdin()
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut id)
        .map_err(|_| INVALID)?;
    if id.is_empty() || id.len() > LIMIT {
        return Err(INVALID);
    }
    let (device, (config, raw)) = select_input(&id)?;
    let actual = device.id().map_err(|_| MISSING)?.to_string();
    if actual != id {
        return Err(MISSING);
    }
    let format = InputFormat {
        channels: config.channels,
        sample_rate: config.sample_rate,
        sample_format: readable(raw).ok_or(BAD_FORMAT)?,
    };
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &(actual, format)).map_err(|_| INVALID)?;
    stdout.flush().map_err(|_| INVALID)
}

fn decoded(id: &str, exit: Exit) -> Result<InputConfig, Error> {
    let bytes = match exit {
        Exit::Code {
            code: 0, stdout, ..
        } => stdout,
        Exit::Code { code: 2, .. } => return Err(ACCESS),
        Exit::Code { code: 3, .. } => return Err(MISSING),
        Exit::Code { code: 4, .. } => return Err(BAD_FORMAT),
        Exit::TimedOut | Exit::Code { code: 5, .. } => return Err(TIMEOUT),
        _ => return Err(INVALID),
    };
    let (actual, format): (String, InputFormat) =
        serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if id != actual {
        return Err(MISSING);
    }
    if !(1..=32).contains(&format.channels) || !(8_000..=192_000).contains(&format.sample_rate) {
        return Err(BAD_FORMAT);
    }
    let raw = match format.sample_format {
        SampleFormat::I16 => cpal::SampleFormat::I16,
        SampleFormat::I32 => cpal::SampleFormat::I32,
        SampleFormat::U8 => cpal::SampleFormat::U8,
        SampleFormat::F32 => cpal::SampleFormat::F32,
    };
    Ok((
        cpal::StreamConfig {
            channels: format.channels,
            sample_rate: format.sample_rate,
            buffer_size: cpal::BufferSize::Default,
        },
        raw,
    ))
}

pub(super) fn select(id: &str, request: &Request) -> Result<(cpal::Device, InputConfig), Error> {
    if !ENABLED.load(Ordering::Acquire) {
        return select_input(id);
    }
    let program = std::env::current_exe().map_err(|_| INVALID)?;
    let device = find_input(id)?;
    let pinned = device.id().map_err(|_| MISSING)?.to_string();
    let config = query(&program, &pinned, request)?;
    Ok((device, config))
}

fn query(program: &Path, id: &str, request: &Request) -> Result<InputConfig, Error> {
    if id.is_empty() || id.len() > LIMIT {
        return Err(INVALID);
    }
    request.check()?;
    // The runner starts its timer after process creation. Leave room for
    // a cold launch, child retirement and the first samples within 8 s.
    let timeout = request
        .until
        .saturating_duration_since(Instant::now())
        .checked_sub(Duration::from_secs(2))
        .ok_or(TIMEOUT)?
        .min(Duration::from_secs(4));
    let inv = Invocation {
        args: vec![ROLE.into()],
        stdin: Some(id.as_bytes().to_vec()),
        timeout,
        request_id: None,
    };
    let exit =
        run_cancellable(program, &inv, &[], LIMIT * 2, &request.cancelled).map_err(|_| INVALID)?;
    request.check()?;
    decoded(id, exit)
}

#[cfg(test)]
mod tests;
