//! Bounded native process environment reads for callers that verify process identity.
#[cfg(any(target_os = "macos", test))]
use anyhow::Context;
use anyhow::{ensure, Result};
#[cfg(target_os = "linux")]
use std::{fs::File, io::Read};

#[cfg(target_os = "linux")]
pub(super) fn read(pid: u32) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(format!("/proc/{pid}/environ"))?
        .take((1 << 20) + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1 << 20, "executor environment unavailable");
    Ok(bytes)
}

#[cfg(target_os = "macos")]
pub(super) fn read(pid: u32) -> Result<Vec<u8>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut bytes = vec![0u8; 1 << 20];
    let mut size = bytes.len();
    let code = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    ensure!(
        code == 0 && (4..=bytes.len()).contains(&size),
        "executor environment unavailable"
    );
    bytes.truncate(size);
    procargs_environment(&bytes)
}

#[cfg(any(target_os = "macos", test))]
fn procargs_environment(bytes: &[u8]) -> Result<Vec<u8>> {
    let count = bytes.get(..4).context("executor environment unavailable")?;
    let argc = i32::from_ne_bytes(count.try_into()?);
    ensure!((1..=4096).contains(&argc), "executor argv unavailable");
    let mut rest = &bytes[4..];
    rest = &rest[rest
        .iter()
        .position(|b| *b == 0)
        .context("executor executable unavailable")?
        + 1..];
    while rest.first() == Some(&0) {
        rest = &rest[1..];
    }
    for _ in 0..argc {
        rest = &rest[rest
            .iter()
            .position(|b| *b == 0)
            .context("executor argv unavailable")?
            + 1..];
    }
    // As in the caller proof, a NUL-only tail is withheld, not a readable
    // empty environment (which still contains the kernel's own strings).
    ensure!(
        rest.iter().any(|byte| *byte != 0),
        "executor environment unavailable"
    );
    Ok(rest.to_vec())
}

#[cfg(test)]
mod procargs_tests;
