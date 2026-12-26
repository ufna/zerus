//! A single refresh can only contact the fixed loopback test mirror.
//! No DNS, environment proxy settings, URL resolution, redirects or retries.
use crate::{Error, Result};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEADERS: usize = 8192;
const MAX_REQUESTS: u8 = 32;
const MAX_BYTES: usize = 2 << 20;
pub(crate) const MAX_METADATA: usize = 32 << 10;
const TIMEOUT: Duration = Duration::from_secs(1);

pub(crate) struct Session {
    endpoint: SocketAddrV4,
    deadline: Instant,
    remaining: usize,
    requests: u8,
}

fn left(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|t| !t.is_zero())
        .ok_or(Error::Unavailable)
}

fn receive(socket: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Result<usize> {
    socket
        .set_read_timeout(Some(left(deadline)?))
        .map_err(|_| Error::Unavailable)?;
    let count = socket.read(buf).map_err(|_| Error::Unavailable)?;
    left(deadline)?;
    Ok(count)
}

fn allowed(path: &str) -> bool {
    if path == "/metadata/timestamp.json" {
        return true;
    }
    if let Some((version, role)) = path
        .strip_prefix("/metadata/")
        .and_then(|s| s.split_once('.'))
    {
        return matches!(
            role,
            "root.json" | "snapshot.json" | "targets.json" | "orbit.json"
        ) && version.len() <= 10
            && !version.starts_with('0')
            && version.bytes().all(|b| b.is_ascii_digit())
            && version.parse::<u32>().is_ok();
    }
    path.strip_prefix("/targets/orbit/")
        .and_then(|s| s.strip_suffix(".catalog.json"))
        .is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

impl Session {
    pub(crate) fn new(port: u16) -> Result<Self> {
        if port < 1024 {
            return Err(Error::Unavailable);
        }
        Ok(Self {
            endpoint: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            deadline: Instant::now() + Duration::from_secs(10),
            remaining: MAX_BYTES,
            requests: MAX_REQUESTS,
        })
    }

    pub(crate) fn get(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        if !allowed(path) {
            return Err(Error::Metadata);
        }
        self.requests = self.requests.checked_sub(1).ok_or(Error::Limits)?;
        let deadline = self.deadline.min(Instant::now() + TIMEOUT);
        let mut socket = TcpStream::connect_timeout(&self.endpoint.into(), left(deadline)?)
            .map_err(|_| Error::Unavailable)?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.endpoint
        );
        let mut pending = request.as_bytes();
        while !pending.is_empty() {
            socket
                .set_write_timeout(Some(left(deadline)?))
                .map_err(|_| Error::Unavailable)?;
            let sent = socket.write(pending).map_err(|_| Error::Unavailable)?;
            if sent == 0 {
                return Err(Error::Unavailable);
            }
            pending = &pending[sent..];
        }

        let mut buf = [0; MAX_HEADERS];
        let mut size = 0;
        let (start, length) = loop {
            if size == buf.len() {
                return Err(Error::Limits);
            }
            let n = receive(&mut socket, &mut buf[size..], deadline)?;
            if n == 0 {
                return Err(Error::Download);
            }
            size += n;
            let mut headers = [httparse::EMPTY_HEADER; 32];
            let mut response = httparse::Response::new(&mut headers);
            if let httparse::Status::Complete(start) =
                response.parse(&buf[..size]).map_err(|_| Error::Download)?
            {
                match response.code {
                    Some(404) => return Ok(None),
                    Some(200) => (),
                    _ => return Err(Error::Download),
                }
                let mut length = None;
                for h in response.headers {
                    if h.name.eq_ignore_ascii_case("transfer-encoding")
                        || h.name.eq_ignore_ascii_case("content-encoding")
                    {
                        return Err(Error::Download);
                    }
                    if h.name.eq_ignore_ascii_case("content-length") {
                        if length.is_some() || !h.value.iter().all(u8::is_ascii_digit) {
                            return Err(Error::Download);
                        }
                        length = std::str::from_utf8(h.value)
                            .ok()
                            .and_then(|v| v.parse::<usize>().ok());
                        if length.is_none() {
                            return Err(Error::Download);
                        }
                    }
                }
                break (start, length.ok_or(Error::Download)?);
            }
        };
        if length == 0 || size - start > length {
            return Err(Error::Download);
        }
        if length > limit || length > self.remaining {
            return Err(Error::Limits);
        }
        self.remaining -= length;
        let mut result = vec![0; length];
        let mut offset = size - start;
        result[..offset].copy_from_slice(&buf[start..size]);
        while offset < length {
            let n = receive(&mut socket, &mut result[offset..], deadline)?;
            if n == 0 {
                return Err(Error::Download);
            }
            offset += n;
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
