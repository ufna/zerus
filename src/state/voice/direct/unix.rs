//! Process-bound display and private request sockets on Linux and macOS.
use super::*;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};

pub(super) type Terminal = UnixListener;
pub(super) type Client = UnixStream;
pub(super) type Display = UnixStream;
pub(super) struct Control {
    socket: UnixListener,
    pub directory: tempfile::TempDir,
}

pub(super) fn bind(_: &str) -> Result<(Terminal, Control)> {
    let directory = tempfile::Builder::new()
        .prefix("zerus-voice-")
        .tempdir_in("/tmp")
        .map_err(err)?;
    let dir = directory.path();
    let socket = dir.join("tui");
    let listener = UnixListener::bind(&socket).map_err(err)?;
    let control = UnixListener::bind(dir.join("control")).map_err(err)?;
    Ok((
        listener,
        Control {
            socket: control,
            directory,
        },
    ))
}

pub(super) fn terminal(listener: &Terminal, argv: &[String]) -> Result<Command> {
    let address = listener.local_addr().map_err(err)?;
    let socket = address.as_pathname().ok_or("Missing terminal socket")?;
    let mut args = vec![
        argv[0].clone(),
        "--remote".into(),
        format!("unix://{}", socket.display()),
    ];
    args.extend_from_slice(&argv[1..]);
    crate::platform::agent_command(&args).map_err(err)
}

pub(super) fn contact(record: &Value) -> Result<Client> {
    let owner = &record["codex_voice"];
    let dir = Path::new(string(owner, "dir"));
    if dir.parent() != Some(Path::new("/tmp"))
        || !dir
            .file_name()
            .and_then(|p| p.to_str())
            .is_some_and(|p| p.starts_with("zerus-voice-"))
    {
        return Err("Invalid voice endpoint".into());
    }
    UnixStream::connect(dir.join("control")).map_err(err)
}

fn readable(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}
fn poll(fds: &mut [libc::pollfd], ms: i32) -> Result<()> {
    // SAFETY: the array remains exclusively borrowed for the synchronous poll.
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) } < 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(err(e));
        }
    }
    Ok(())
}
fn peer(stream: &UnixStream) -> Option<u32> {
    #[cfg(target_os = "linux")]
    let (level, key, mut cred) = (
        libc::SOL_SOCKET,
        libc::SO_PEERCRED,
        libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        },
    );
    #[cfg(target_os = "macos")]
    let (level, key, mut cred) = (libc::SOL_LOCAL, libc::LOCAL_PEERPID, 0 as libc::pid_t);
    let mut size = std::mem::size_of_val(&cred) as libc::socklen_t;
    // SAFETY: getsockopt receives the platform's credential buffer and its exact length.
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            level,
            key,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut size,
        )
    } != 0
        || size as usize != std::mem::size_of_val(&cred)
    {
        return None;
    }
    #[cfg(target_os = "linux")]
    let cred = cred.pid;
    u32::try_from(cred).ok()
}
pub(super) fn connect(
    listener: UnixListener,
    tui: &mut Child,
    server: &mut Child,
) -> Result<WebSocket<UnixStream>> {
    let start = Instant::now();
    loop {
        let mut fds = [readable(listener.as_raw_fd())];
        poll(&mut fds, 150)?;
        if tui.try_wait().map_err(err)?.is_some()
            || server.try_wait().map_err(err)?.is_some()
            || start.elapsed() > Duration::from_secs(30)
        {
            return Err("Codex voice terminal startup failed".into());
        }
        if fds[0].revents == 0 {
            continue;
        }
        let (s, _) = listener.accept().map_err(err)?;
        if peer(&s) != Some(tui.id()) {
            continue;
        }
        s.set_read_timeout(Some(Duration::from_secs(4)))
            .map_err(err)?;
        s.set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(err)?;
        let socket = tungstenite::accept(s).map_err(|_| "Codex TUI handshake failed")?;
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(2)))
            .map_err(err)?;
        return Ok(socket);
    }
}

pub(super) fn wait(
    reader: &ChildStdout,
    ws: &Display,
    control: &mut Control,
) -> Result<(bool, bool, Option<Client>)> {
    let mut fds = [
        readable(reader.as_raw_fd()),
        readable(ws.as_raw_fd()),
        readable(control.socket.as_raw_fd()),
    ];
    poll(&mut fds, 500)?;
    let server = fds[0].revents != 0;
    let terminal = fds[1].revents != 0;
    let command = if !server && !terminal && fds[2].revents != 0 {
        Some(control.socket.accept().map_err(err)?.0)
    } else {
        None
    };
    Ok((server, terminal, command))
}
