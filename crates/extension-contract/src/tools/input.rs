//! Local files only. Keep input bytes, file names and OS diagnostics out of errors.
use serde::Serialize;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use zerus_extension_contract::Error;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Usage,
    Io,
    /// Only the manifest checker accepts a digest pin.
    #[allow(dead_code)]
    DigestMismatch,
    #[serde(untagged)]
    Contract(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Contract(error)
    }
}

type Result<T> = std::result::Result<T, Failure>;

pub fn read(input: impl Read, limit: usize) -> Result<String> {
    let mut bytes = Vec::new();
    input
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Io)?;
    if bytes.len() > limit {
        return Err(Error::Limit.into());
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid.into())
}

pub fn file(path: &OsStr, limit: usize) -> Result<String> {
    let raw = path.as_encoded_bytes();
    if raw.is_empty()
        || raw.starts_with(b"-")
        || matches!(raw, [b'/' | b'\\', b'/' | b'\\', ..])
        || raw.windows(3).any(|s| s == b"://")
    {
        return Err(Failure::Usage);
    }
    // Avoid waiting on named pipes. Streaming input must be explicit.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(Failure::Io);
    }
    read(File::open(path).map_err(|_| Failure::Io)?, limit)
}
