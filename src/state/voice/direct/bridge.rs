//! Only one writer talks to App Server. TUI traffic and accepted voice turns
//! are serialized here. The private control socket cannot carry arbitrary RPCs.
use super::transport::{Client, Control, Terminal};
use super::*;
use std::process::ChildStdin;
use tungstenite::Message;

#[derive(Default)]
struct Channel {
    protocol: protocol::Protocol,
    pending: Option<Offer>,
}
impl Channel {
    fn server(&mut self, raw: &str) -> Result<bool> {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return Err("Malformed Codex server response".into());
        };
        self.protocol.observe_server(&value);
        let mut internal = false;
        if let Some(offer) = &mut self.pending {
            internal = value["id"] == offer.rpc && value.get("method").is_none();
            if offer.observe(&value) {
                if let Some(offer) = self.pending.take() {
                    // An unavailable journal leaves the durable offer uncertain.
                    // It must not tear down the person's terminal or replay.
                    let _ = offer.finish();
                }
            }
        }
        Ok(!internal)
    }
    fn control(
        &mut self,
        target: &mut Value,
        mut client: Client,
        writer: &mut ChildStdin,
    ) -> Result<()> {
        client
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(err)?;
        client
            .set_write_timeout(Some(Duration::from_millis(100)))
            .map_err(err)?;
        let mut command = String::new();
        if BufReader::new((&client).take(48))
            .read_line(&mut command)
            .is_err()
        {
            return Ok(());
        }
        #[cfg(windows)]
        if !transport::authenticate(&client) {
            return Ok(());
        }
        let Some(id) = command.strip_suffix('\n') else {
            return Ok(());
        };
        let route = self.protocol.qualified_model().map(|model| {
            let account = target["account_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("native-codex");
            json!({"direct":target["codex_voice"]["generation"],"model":model,"account":account})
        });
        let reply = if let Some(route) = route.filter(rejection::direct_route) {
            if id == "profile" {
                json!({"thread":self.protocol.thread,"route":route,"first_prompt":self.protocol.first_prompt()})
            } else if uuid(&json!(id)) && self.pending.is_none() && self.protocol.ready() {
                target["conversation_id"] = json!(self.protocol.thread);
                if let Ok(Some(offer)) =
                    Offer::reserve(target, &route, id, self.protocol.first_prompt())
                {
                    let request = offer.request();
                    self.pending = Some(offer);
                    self.protocol.offered();
                    writeln!(writer, "{request}").map_err(err)?;
                }
                json!("checked")
            } else {
                json!("busy")
            }
        } else {
            json!("changed")
        };
        let _ = writeln!(client, "{reply}");
        Ok(())
    }
}

pub(super) fn serve(
    listener: Terminal,
    control: &mut Control,
    spawned: &mut supervisor::Spawned,
    tui: &mut Child,
) -> Result<()> {
    let child = &mut spawned.child;
    let mut ws = transport::connect(listener, tui, child)?;
    let writer = child.stdin.as_mut().ok_or("Missing Codex pipe")?;
    let reader = child.stdout.as_mut().ok_or("Missing Codex pipe")?;
    let mut channel = Channel::default();
    let mut buf = [0u8; 65536];
    let mut lines = Vec::new();
    let mut target = spawned.record.clone();
    loop {
        let (server_ready, terminal_ready, command) =
            transport::wait(reader, ws.get_ref(), control)?;
        if server_ready {
            let n = reader.read(&mut buf).map_err(err)?;
            if n == 0 {
                return Err("Codex App Server stopped".into());
            }
            lines.extend_from_slice(&buf[..n]);
            if lines.len() > 64 * 1024 * 1024 {
                return Err("Codex server frame too large".into());
            }
            if let Some(end) = lines.iter().rposition(|b| *b == b'\n') {
                for line in lines[..end]
                    .split(|b| *b == b'\n')
                    .filter(|l| !l.is_empty())
                {
                    let text = std::str::from_utf8(line).map_err(err)?;
                    if channel.server(text)? {
                        ws.send(Message::text(text)).map_err(err)?;
                    }
                }
                lines.drain(..=end);
            }
        }
        if terminal_ready {
            loop {
                match ws.read() {
                    Ok(Message::Text(text)) => {
                        let v: Value = serde_json::from_str(&text).map_err(err)?;
                        channel.protocol.observe_client(&v);
                        writeln!(writer, "{text}").map_err(err)?;
                    }
                    Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed) => {
                        return Ok(())
                    }
                    Ok(Message::Ping(_)) => ws.flush().map_err(err)?,
                    Ok(Message::Pong(_)) => (),
                    Err(tungstenite::Error::Io(e))
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) =>
                    {
                        break
                    }
                    _ => return Err("Codex terminal disconnected".into()),
                }
            }
        }
        if channel
            .pending
            .as_ref()
            .is_some_and(|p| p.started.elapsed() > Duration::from_secs(30))
        {
            channel.pending = None;
        }
        // Drain all terminal traffic and native state events before admitting
        // a competing direct request. No server writer exists outside this loop.
        if let Some(client) =
            command.filter(|_| !server_ready && !terminal_ready && lines.is_empty())
        {
            channel.control(&mut target, client, writer)?;
        }
        if tui.try_wait().map_err(err)?.is_some() {
            return Ok(());
        }
    }
}
