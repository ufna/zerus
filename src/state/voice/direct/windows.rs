//! A single authenticated ConPTY display on loopback. The app server only
//! speaks stdio. The worker addresses this run through a separate local pipe.
use super::*;
use crate::host::{
    pipe::{self, PipeListener, PipeStream},
    token::Identity,
};
use socket2::{Domain, Socket, Type};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, AsRawSocket};
use std::sync::{mpsc, Arc};
use subtle::ConstantTimeEq;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, TCP_TABLE_OWNER_PID_ALL,
    },
    Networking::WinSock::{self as ws, AF_INET},
    System::Pipes::PeekNamedPipe,
};

const TOKEN_ENV: &str = "ZERUS_CODEX_DISPLAY_TOKEN";
pub(super) type Client = PipeStream;
pub(super) type Display = TcpStream;

pub(super) struct Terminal {
    listener: TcpListener,
    token: String,
}

pub(super) struct Control {
    listener: Arc<PipeListener>,
    pending: mpsc::Receiver<Client>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Control {
    fn drop(&mut self) {
        self.listener.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn pipe_name(generation: &str) -> Result<String> {
    let id = uuid::Uuid::parse_str(generation).map_err(err)?;
    if id.is_nil() || id.to_string() != generation {
        return Err("Invalid voice endpoint".into());
    }
    Ok(format!(r"\\.\pipe\zerus-voice-{id}"))
}

impl Control {
    fn bind(generation: &str) -> Result<Self> {
        let listener = Arc::new(
            PipeListener::bind(&pipe_name(generation)?, &Identity::current().map_err(err)?)
                .map_err(err)?,
        );
        let (tx, pending) = mpsc::sync_channel(4);
        let server = Arc::clone(&listener);
        // No other thread can talk to the model. Disconnect excess wakeups,
        // which contain no payload and leave the durable row unchanged.
        let worker = std::thread::Builder::new()
            .name("voice-control".into())
            .spawn(move || {
                while let Ok(client) = server.accept() {
                    if server.is_closed() {
                        break;
                    }
                    let _ = tx.try_send(client);
                }
            })
            .map_err(err)?;
        Ok(Self {
            listener,
            pending,
            worker: Some(worker),
        })
    }
}

pub(super) fn authenticate(client: &Client) -> bool {
    Identity::current().is_ok_and(|user| client.authenticate(&user).is_ok())
}

pub(super) fn contact(record: &Value) -> Result<Client> {
    let name = pipe_name(string(&record["codex_voice"], "generation"))?;
    let client = pipe::connect(&name, Instant::now() + Duration::from_secs(1)).map_err(err)?;
    let owner = &record["supervisor"];
    let pid = client.server_pid().map_err(err)?;
    let birth = string(owner, "start");
    if pid == 0 || owner["pid"] != pid || birth.is_empty() || process_start(pid) != birth {
        return Err("Voice supervisor changed".into());
    }
    Ok(client)
}

fn listen() -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    let enabled = 1i32;
    // SAFETY: socket2 owns this Winsock handle, and the option value is a
    // live four-byte BOOL. Set exclusivity before binding the ephemeral port.
    unsafe {
        if ws::setsockopt(
            socket.as_raw_socket() as _,
            ws::SOL_SOCKET,
            ws::SO_EXCLUSIVEADDRUSE,
            (&enabled as *const i32).cast(),
            size_of::<i32>() as _,
        ) != 0
        {
            return Err(io::Error::from_raw_os_error(ws::WSAGetLastError()));
        }
    }
    socket.bind(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0).into())?;
    socket.listen(4)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

pub(super) fn bind(generation: &str) -> Result<(Terminal, Control)> {
    let listener = listen().map_err(err)?;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    Ok((Terminal { listener, token }, Control::bind(generation)?))
}

pub(super) fn terminal(listener: &Terminal, argv: &[String]) -> Result<Command> {
    let mut args = vec![
        argv[0].clone(),
        "--remote".into(),
        format!("ws://{}", listener.listener.local_addr().map_err(err)?),
        "--remote-auth-token-env".into(),
        TOKEN_ENV.into(),
    ];
    args.extend_from_slice(&argv[1..]);
    let mut cmd = crate::platform::agent_command(&args).map_err(err)?;
    cmd.env(TOKEN_ENV, &listener.token);
    Ok(cmd)
}

// MIB_TCPTABLE_OWNER_PID consists of a DWORD count and rows of six DWORDs.
// Match the client side of the *established* connection. A port alone, a
// server-side row or a listener owned by the display would not identify it.
fn owner(words: &[u32], client: u16, server: u16) -> Option<u32> {
    let (&count, table) = words.split_first()?;
    let rows = table.get(..(count as usize).checked_mul(6)?)?;
    let local = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    let (entries, _) = rows.as_chunks::<6>();
    let mut pids = entries
        .iter()
        .filter(|r| {
            r[0] == MIB_TCP_STATE_ESTAB as u32
                && r[1] == local
                && r[3] == local
                && u16::from_be(r[2] as u16) == client
                && u16::from_be(r[4] as u16) == server
        })
        .map(|r| r[5]);
    let pid = pids.next()?;
    (pid != 0 && pids.next().is_none()).then_some(pid)
}

fn peer(s: &TcpStream) -> Option<u32> {
    let client = s.peer_addr().ok()?;
    let server = s.local_addr().ok()?;
    if client.ip() != Ipv4Addr::LOCALHOST || server.ip() != Ipv4Addr::LOCALHOST {
        return None;
    }
    let mut bytes = 16 * 1024u32;
    for _ in 0..3 {
        if bytes > 8 * 1024 * 1024 {
            return None;
        }
        let mut table = vec![0u32; (bytes as usize).div_ceil(4)];
        // SAFETY: the aligned writable buffer holds the requested byte count.
        // On insufficient space the API returns the size for a bounded retry.
        let rc = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut bytes,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        match rc {
            ERROR_SUCCESS => {
                return owner(
                    table.get(..bytes as usize / 4)?,
                    client.port(),
                    server.port(),
                )
            }
            ERROR_INSUFFICIENT_BUFFER => (),
            _ => return None,
        }
    }
    None
}

fn authorized(req: &Request, expected: &str) -> bool {
    let mut values = req.headers().get_all("authorization").iter();
    values
        .next()
        .is_some_and(|v| bool::from(v.as_bytes().ct_eq(expected.as_bytes())))
        && values.next().is_none()
}

pub(super) fn connect(
    listener: Terminal,
    tui: &mut Child,
    server: &mut Child,
) -> Result<WebSocket<Display>> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline
        && tui.try_wait().map_err(err)?.is_none()
        && server.try_wait().map_err(err)?.is_none()
    {
        let stream = match listener.listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Err(e) => return Err(err(e)),
        };
        // Child retains the original process handle throughout the handshake.
        if peer(&stream) != Some(tui.id()) {
            continue;
        }
        stream.set_nonblocking(false).map_err(err)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .map_err(err)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(err)?;
        stream.set_nodelay(true).map_err(err)?;
        let expected = format!("Bearer {}", listener.token);
        #[allow(clippy::result_large_err)]
        let check = |req: &Request, res: Response| {
            if authorized(req, &expected) {
                Ok(res)
            } else {
                let mut refused = ErrorResponse::new(None);
                *refused.status_mut() = http::StatusCode::FORBIDDEN;
                Err(refused)
            }
        };
        let socket = tungstenite::accept_hdr(stream, check)
            .map_err(|_| "Codex TUI authentication failed")?;
        if tui.try_wait().map_err(err)?.is_some() || peer(socket.get_ref()) != Some(tui.id()) {
            return Err("Codex display changed during startup".into());
        }
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(2)))
            .map_err(err)?;
        return Ok(socket);
    }
    Err("Codex voice terminal startup failed".into())
}

fn readable(reader: &ChildStdout) -> Result<bool> {
    let mut n = 0;
    // SAFETY: the supervisor is the sole reader. No payload buffer is used.
    if unsafe {
        PeekNamedPipe(
            reader.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut n,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err("Codex App Server stopped".into());
    }
    Ok(n != 0)
}

pub(super) fn wait(
    reader: &ChildStdout,
    display: &Display,
    control: &mut Control,
) -> Result<(bool, bool, Option<Client>)> {
    let mut fd = ws::WSAPOLLFD {
        fd: display.as_raw_socket() as _,
        events: ws::POLLRDNORM,
        revents: 0,
    };
    let timeout = if readable(reader)? { 0 } else { 30 };
    // SAFETY: one live connected display and a writable one-element array.
    if unsafe { ws::WSAPoll(&mut fd, 1, timeout) } < 0 {
        return Err("Codex display poll failed".into());
    }
    let server = readable(reader)?;
    let terminal = fd.revents != 0;
    let cmd = if !server && !terminal {
        control.pending.try_recv().ok()
    } else {
        None
    };
    Ok((server, terminal, cmd))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use tungstenite::client::IntoClientRequest;

    #[test]
    fn only_a_single_matching_established_client_is_evidence() {
        let local = u32::from_ne_bytes([127, 0, 0, 1]);
        let row = [
            5,
            local,
            100u16.to_be() as u32,
            local,
            200u16.to_be() as u32,
            123,
        ];
        let mut table = vec![1];
        table.extend(row);
        assert_eq!(owner(&table, 100, 200), Some(123));
        assert_eq!(owner(&table, 200, 100), None);
        assert_eq!(owner(&table[..6], 100, 200), None);
        for i in [1, 2, 3, 4, 5, 6] {
            let mut other = table.clone();
            other[i] = 0;
            assert_eq!(owner(&other, 100, 200), None);
        }
        table[0] = 2;
        table.extend(row);
        assert_eq!(owner(&table, 100, 200), None);
    }

    #[test]
    fn loopback_is_exclusive_and_the_client_pid_is_not_the_listener() {
        let server = listen().unwrap();
        let addr = server.local_addr().unwrap();
        assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
        assert!(TcpListener::bind(addr).is_err());
        let client = TcpStream::connect(addr).unwrap();
        let (s, _) = server.accept().unwrap();
        assert_eq!(peer(&s), Some(std::process::id()));
        drop(client);
    }

    #[test]
    fn display_requires_one_exact_launch_token() {
        let mut req = "ws://127.0.0.1/".into_client_request().unwrap();
        let expected = "Bearer synthetic";
        assert!(!authorized(&req, expected));
        req.headers_mut()
            .insert("authorization", "Bearer other".parse().unwrap());
        assert!(!authorized(&req, expected));
        req.headers_mut()
            .insert("authorization", expected.parse().unwrap());
        assert!(authorized(&req, expected));
        req.headers_mut()
            .append("authorization", expected.parse().unwrap());
        assert!(!authorized(&req, expected));
        assert!(!supports_terminal("codex --remote URL"));
        assert!(supports_terminal(
            "codex --remote URL --remote-auth-token-env TOKEN"
        ));
    }

    #[test]
    fn only_the_original_supervisor_can_answer_on_the_local_pipe() {
        let gen = uuid::Uuid::new_v4().to_string();
        let ctl = Control::bind(&gen).unwrap();
        assert!(Control::bind(&gen).is_err());
        let pid = std::process::id();
        let mut target = json!({"codex_voice":{"generation":gen},"supervisor":{"pid":pid,"start":process_start(pid)}});
        let mut client = contact(&target).unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        writeln!(client, "profile").unwrap();
        let server = ctl.pending.recv_timeout(Duration::from_secs(2)).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = String::new();
        BufReader::new(&server).read_line(&mut request).unwrap();
        assert_eq!(request, "profile\n");
        assert!(authenticate(&server));
        target["supervisor"]["start"] = json!("changed");
        assert!(contact(&target).is_err());
        target["supervisor"]["start"] = json!(process_start(pid));
        target["supervisor"]["pid"] = json!(0);
        assert!(contact(&target).is_err());
        assert!(pipe_name("not-a-run").is_err());
    }
}
