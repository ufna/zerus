//! No interpreter state is shared between requests. The parent grants only
//! one approved module access to one pair of synthetic outcome counts.
use crate::{worker, Failure, Outcomes, Result, CAPABILITY, CHILD, MAX_MODULE, READY};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

const WALL: Duration = Duration::from_secs(1);
static SLOT: Mutex<()> = Mutex::new(());

pub struct Grant<'a> {
    approved: &'a [u8],
    revoked: Arc<AtomicBool>,
}

impl<'a> Grant<'a> {
    pub fn new(permission: &str, module: &'a [u8]) -> Result<Self> {
        if permission != CAPABILITY {
            return Err(Failure::Denied);
        }
        if !(8..=MAX_MODULE).contains(&module.len()) {
            return Err(Failure::Input);
        }
        Ok(Self {
            approved: module,
            revoked: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn revocation(&self) -> Arc<AtomicBool> {
        self.revoked.clone()
    }

    fn check(&self, module: &[u8], cancel: &AtomicBool, deadline: Instant) -> Result<()> {
        if self.revoked.load(Ordering::Acquire) || self.approved != module {
            return Err(Failure::Denied);
        }
        if cancel.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Failure::Timeout);
        }
        Ok(())
    }
}

// Scope cleanup covers errors during startup, cancellation and parent unwinds.
struct Running<'a>(Option<&'a mut Child>);

impl<'a> Running<'a> {
    fn new(child: &'a mut Child) -> Self {
        Self(Some(child))
    }

    fn poll(&mut self) -> Result<Option<ExitStatus>> {
        // Keep signal authority only when the child is still waitable and
        // running. ECHILD or any other uncertain outcome disarms cleanup.
        let child = self.0.take().ok_or(Failure::Worker)?;
        let status = child.try_wait().map_err(|_| Failure::Worker)?;
        if status.is_none() {
            self.0 = Some(child);
        }
        Ok(status)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if !matches!(self.poll(), Ok(None)) {
            return;
        }
        if let Some(child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn run(
    module: &[u8],
    grant: &Grant<'_>,
    cancel: &AtomicBool,
    read: impl FnOnce() -> Outcomes,
) -> Result<Option<u16>> {
    let deadline = Instant::now() + WALL;
    let check = || grant.check(module, cancel, deadline);
    check()?;
    let _slot = SLOT.try_lock().map_err(|_| Failure::Busy)?;
    let (parent, child) = UnixStream::pair().map_err(|_| Failure::Worker)?;
    parent.set_nonblocking(true).map_err(|_| Failure::Worker)?;
    let input = child.try_clone().map_err(|_| Failure::Worker)?;
    let mut process = Command::new(std::env::current_exe().map_err(|_| Failure::Worker)?)
        .arg(CHILD)
        .env_clear()
        .process_group(0)
        .current_dir("/")
        .stdin(Stdio::from(OwnedFd::from(input)))
        .stdout(Stdio::from(OwnedFd::from(child)))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::Worker)?;
    exchange(Running::new(&mut process), parent, module, check, read)
}

fn exchange(
    mut worker: Running<'_>,
    mut socket: UnixStream,
    module: &[u8],
    check: impl Fn() -> Result<()>,
    read: impl FnOnce() -> Outcomes,
) -> Result<Option<u16>> {
    // Fail closed on backpressure. Neither write can block the watchdog.
    check()?;
    socket
        .write_all(&(module.len() as u16).to_le_bytes())
        .and_then(|_| socket.write_all(module))
        .map_err(|_| Failure::Worker)?;
    let mut read_once = Some(read);
    let mut sent = None;
    let mut reply = [0; 6]; // ready + i32 + one excess byte
    let mut len = 0;
    loop {
        check()?;
        match socket.read(&mut reply[len..]) {
            Ok(0) => {
                if let Some(status) = worker.poll()? {
                    check()?;
                    if !status.success() {
                        return Err(worker::failure(status.code()));
                    }
                    let [READY, a, b, c, d] = reply[..len] else {
                        return Err(Failure::Output);
                    };
                    let counts: Outcomes = sent.ok_or(Failure::Output)?;
                    return counts.result(i32::from_le_bytes([a, b, c, d]));
                }
            }
            Ok(n) => {
                len += n;
                if len == reply.len() {
                    return Err(Failure::Output);
                }
                if let Some(read) = read_once.take() {
                    if reply[..len] != [READY] {
                        return Err(Failure::Output);
                    }
                    check()?;
                    let counts = read().checked()?;
                    check()?;
                    socket
                        .write_all(&counts.encode())
                        .map_err(|_| Failure::Worker)?;
                    sent = Some(counts);
                }
                continue;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => (),
            Err(_) => return Err(Failure::Worker),
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
