//! Desktop providers, a configured development operator, or a separately trusted console.
//! The webview never supplies a path, executable, session identity or native action.
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

const FAILED: &str = "provider unavailable";
const DOCUMENT_BYTES: u64 = 65_536;
#[cfg(unix)]
const FRAME_BYTES: usize = 4096;

#[cfg(target_os = "linux")]
mod console;

pub(super) fn forbidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
            '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn hex(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn valid_provider(s: &str) -> bool {
    s.len() <= 64
        && s.split_once('.')
            .is_some_and(|(a, b)| identifier(a) && identifier(b))
}

fn valid(request: &Value) -> bool {
    let Some(fields) = request.as_object() else {
        return false;
    };
    let Some(op) = request["op"].as_str() else {
        return false;
    };
    if op == "list" {
        return fields.len() == 1;
    }
    if !request["provider"].as_str().is_some_and(valid_provider) {
        return false;
    }
    if op == "groups" {
        return fields.len() == 2;
    }
    if !fields.contains_key("selection")
        || !match request["surface"].as_str() {
            Some("page") => request["selection"].is_null(),
            Some("tab") => request["selection"]
                .as_str()
                .is_some_and(|s| hex(s.strip_prefix("member.").unwrap_or(s))),
            _ => false,
        }
    {
        return false;
    }
    match op {
        "view" => fields.len() == 4,
        "outcome" => fields.len() == 5 && request["token"].as_str().is_some_and(hex),
        "command" => {
            if !request["token"].as_str().is_some_and(hex)
                || !request["id"]
                    .as_str()
                    .is_some_and(|s| identifier(&s.replace('.', "-")))
            {
                return false;
            }
            // This renderer hint can only size the IPC envelope. The operator
            // checks the actual limit on the exact, freshly rendered action.
            if let Some(size) = fields.get("documentMax") {
                let Some(limit @ 1..=DOCUMENT_BYTES) = size.as_u64() else {
                    return false;
                };
                return fields.len() == 8
                    && request["surface"] == "page"
                    && request["value"].as_str().is_some_and(|s| {
                        !s.is_empty()
                            && s.len() <= limit as usize
                            && !s
                                .chars()
                                .any(|c| !matches!(c, '\r' | '\n' | '\t') && forbidden(c))
                    });
            }
            let limit = match fields.get("editMax") {
                None => 96,
                Some(n) => match n.as_u64() {
                    Some(n @ 1..=480) if fields.contains_key("value") => n as usize,
                    _ => return false,
                },
            };
            fields.len() == 6 && !fields.contains_key("value")
                || fields.len() == 7 + usize::from(fields.contains_key("editMax"))
                    && request["value"].as_str().is_some_and(|s| {
                        !s.is_empty()
                            && s.len() <= limit * 4
                            && s.trim() == s
                            && s.chars().count() <= limit
                            && !s.chars().any(forbidden)
                    })
        }
        _ => false,
    }
}

#[cfg(unix)]
mod local {
    use super::*;
    use std::{
        io,
        os::unix::fs::{FileTypeExt, MetadataExt},
        path::PathBuf,
        time::Duration,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::UnixStream,
        sync::Semaphore,
    };

    static SLOTS: Semaphore = Semaphore::const_new(4);

    enum Address {
        Development(PathBuf),
        #[cfg(target_os = "linux")]
        Console(std::sync::Arc<console::Endpoint>),
    }

    async fn development(checked: PathBuf, uid: u32) -> io::Result<PathBuf> {
        tokio::task::spawn_blocking(move || {
            let root = checked.parent().ok_or(io::ErrorKind::InvalidInput)?;
            let dir = root.symlink_metadata()?;
            let endpoint = checked.symlink_metadata()?;
            if !checked.is_absolute()
                || !dir.is_dir()
                || dir.uid() != uid
                || dir.mode() & 0o077 != 0
                || !endpoint.file_type().is_socket()
                || endpoint.uid() != uid
            {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(checked)
        })
        .await?
    }

    async fn exchange<T: serde::de::DeserializeOwned>(
        address: Address,
        data: Vec<u8>,
    ) -> io::Result<T> {
        // SAFETY: geteuid has no arguments or preconditions.
        let uid = unsafe { libc::geteuid() };
        let path = match &address {
            Address::Development(path) => development(path.clone(), uid).await?,
            #[cfg(target_os = "linux")]
            Address::Console(endpoint) => endpoint.checked_address(uid).await?,
        };
        let mut socket = UnixStream::connect(path).await?;
        if socket.peer_cred()?.uid() != uid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(target_os = "linux")]
        if let Address::Console(endpoint) = &address {
            endpoint.checked_address(uid).await?;
        }
        socket.write_u32(data.len() as u32).await?;
        socket.write_all(&data).await?;
        let size = socket.read_u32().await?;
        if !(1..=65536).contains(&size) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; size as usize];
        socket.read_exact(&mut body).await?;
        // Serde also accepts positional arrays for derived structs. Every
        // console response, including the typed inventory, must be an object.
        #[cfg(target_os = "linux")]
        if matches!(address, Address::Console(_))
            && body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{')
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(serde_json::from_slice(&body)?)
    }

    pub(super) async fn call(path: PathBuf, request: Value) -> Result<Value, &'static str> {
        framed(Address::Development(path), request).await
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn pinned<T: serde::de::DeserializeOwned>(
        endpoint: std::sync::Arc<console::Endpoint>,
        request: Value,
    ) -> Result<T, &'static str> {
        framed(Address::Console(endpoint), request).await
    }

    async fn framed<T: serde::de::DeserializeOwned>(
        address: Address,
        request: Value,
    ) -> Result<T, &'static str> {
        let _slot = SLOTS.try_acquire().map_err(|_| FAILED)?;
        // A member command has two additional read-only roster checks.
        // Allow five seconds per callback plus two for the exchange.
        let timeout = if request["op"] == "command"
            && request["selection"]
                .as_str()
                .is_some_and(|s| s.starts_with("member."))
        {
            22
        } else {
            12
        };
        let data = serde_json::to_vec(&request).map_err(|_| FAILED)?;
        // Quotes, backslashes and the three permitted whitespace controls
        // at most double the document's UTF-8 length on the JSON wire.
        let bound = if request["op"] == "command" && request["document"].is_string() {
            FRAME_BYTES + 2 * DOCUMENT_BYTES as usize
        } else {
            FRAME_BYTES
        };
        if data.len() > bound {
            return Err(FAILED);
        }
        tokio::time::timeout(Duration::from_secs(timeout), exchange(address, data))
            .await
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)
    }

    #[tokio::test]
    async fn only_document_commands_get_the_larger_request_frame() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let text = "\r\n\t\"".repeat(16384);
        let command = operator_request(json!({
            "op":"command", "provider":"org.item", "surface":"page", "selection":null,
            "token":"1".repeat(32), "id":"load", "value":text, "documentMax":65536,
        }))
        .unwrap();
        let server = tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let length = client.read_u32().await.unwrap() as usize;
            assert!((131072..=135168).contains(&length));
            let mut buf = vec![0; length];
            client.read_exact(&mut buf).await.unwrap();
            let received: Value = serde_json::from_slice(&buf).unwrap();
            assert_eq!(received["document"], text);
            assert!(received.get("value").is_none());
            assert!(received.get("documentMax").is_none());
            client.write_u32(2).await.unwrap();
            client.write_all(b"{}").await.unwrap();
        });
        assert_eq!(call(path.clone(), command).await.unwrap(), json!({}));
        server.await.unwrap();
        assert!(call(path, json!({"op":"command","value":"a".repeat(4097)}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn private_framed_socket_and_response_bound() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let list = json!({"op":"list"});
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(call(path.clone(), list.clone()).await.is_err());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let server = tokio::spawn(async move {
            for length in [2, 65537] {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut buf = vec![0; client.read_u32().await.unwrap() as usize];
                client.read_exact(&mut buf).await.unwrap();
                assert_eq!(buf, br#"{"op":"list"}"#);
                client.write_u32(length).await.unwrap();
                if length == 2 {
                    client.write_all(b"{}").await.unwrap();
                }
            }
        });
        assert_eq!(call(path.clone(), list.clone()).await.unwrap(), json!({}));
        assert!(call(path, list).await.is_err());
        server.await.unwrap();
    }
}

fn operator_request(mut request: Value) -> Result<Value, &'static str> {
    if !valid(&request) {
        return Err(FAILED);
    }
    let fields = request.as_object_mut().ok_or(FAILED)?;
    fields.remove("editMax");
    if fields.remove("documentMax").is_some() {
        // Keep document input distinct from an ordinary text action even
        // when a short file would fit in the text field.
        let text = fields.remove("value").ok_or(FAILED)?;
        fields.insert("document".into(), text);
    }
    Ok(request)
}

#[tauri::command]
pub async fn provider_views(app: tauri::AppHandle, request: Value) -> Result<Value, &'static str> {
    let request = operator_request(request)?;
    #[cfg(unix)]
    if let Some(path) = std::env::var_os("ZERUS_PROVIDER_V1_SOCKET") {
        return local::call(path.into(), request).await;
    }
    crate::local_provider::display(&app, request)
        .await
        .map_err(|_| FAILED)
}

#[tauri::command]
pub async fn provider_console_connect(
    app: tauri::AppHandle,
) -> Result<Option<Value>, &'static str> {
    #[cfg(target_os = "linux")]
    if console::available() {
        return console::connect(app).await;
    }
    let _ = app;
    Err(FAILED)
}

#[tauri::command]
pub async fn provider_console_views(
    connection: String,
    request: Value,
) -> Result<Value, &'static str> {
    #[cfg(target_os = "linux")]
    if console::available() {
        return console::views(&connection, request).await;
    }
    let _ = (connection, request);
    Err(FAILED)
}

#[tauri::command]
pub async fn provider_console_disconnect(connection: String) -> Result<(), &'static str> {
    #[cfg(target_os = "linux")]
    if console::available() {
        return console::disconnect(&connection).await;
    }
    let _ = connection;
    Err(FAILED)
}

#[test]
fn document_transport_preserves_utf8_and_rejects_mixed_inputs() {
    let text = "🍎".repeat(16384);
    let command = json!({"op":"command","provider":"org.item","surface":"page","selection":null,
        "token":"1".repeat(32),"id":"apply","value":text,"documentMax":65536});
    let data = operator_request(command.clone()).unwrap();
    assert_eq!(data["document"], text);
    assert!(!valid(&data));
    for (name, value) in [
        ("editMax", json!(480)),
        ("source", json!("plan.json")),
        ("documentMax", json!(65535)),
        ("documentMax", json!(65537)),
        ("documentMax", json!("65536")),
        ("documentMax", json!(0)),
        ("value", json!("")),
        ("value", json!("a\u{0}b")),
        ("value", json!("\u{FEFF}{}")),
        ("value", json!("a\u{2066}b")),
    ] {
        let mut bad = command.clone();
        bad[name] = value;
        assert!(operator_request(bad).is_err());
    }
    let mut tab = command;
    tab["surface"] = json!("tab");
    tab["selection"] = json!("0".repeat(32));
    assert!(!valid(&tab));
}

#[test]
fn extended_input_has_a_bounded_transport_and_no_limit_on_the_operator_wire() {
    let mut command = json!({"op":"command","provider":"org.item","surface":"page","selection":null,
        "token":"1".repeat(32),"id":"apply","value":"🌊".repeat(480)});
    assert!(!valid(&command));
    let expected = command.clone();
    command["editMax"] = json!(480);
    assert_eq!(operator_request(command.clone()).unwrap(), expected);
    for bad in [
        json!(481),
        json!(479),
        json!(0),
        json!(true),
        json!("480"),
        Value::Null,
    ] {
        command["editMax"] = bad;
        assert!(!valid(&command));
    }
    command["editMax"] = json!(480);
    for bad in [
        "🌊".repeat(481),
        "".into(),
        "x\ny".into(),
        " x".into(),
        "x\u{202e}".into(),
    ] {
        command["value"] = json!(bad);
        assert!(!valid(&command));
    }
    command.as_object_mut().unwrap().remove("value");
    assert!(!valid(&command));
    command.as_object_mut().unwrap().remove("editMax");
    command["value"] = json!("x".repeat(97));
    assert!(!valid(&command));
}

#[test]
fn accepts_only_bounded_display_requests() {
    let mut tab = json!({"op":"command","provider":"org.item","surface":"tab","selection":"0".repeat(32),"token":"1".repeat(32),"id":"apply","value":"Edit"});
    assert!(valid(&tab));
    for field in [
        "op",
        "provider",
        "surface",
        "selection",
        "token",
        "id",
        "value",
    ] {
        let mut invalid = tab.clone();
        invalid[field] = json!("?\n");
        assert!(!valid(&invalid));
    }
    tab["path"] = json!("fixture");
    assert!(!valid(&tab));
    assert!(!valid(&json!({"op":"list","command":"run"})));
    assert!(valid(
        &json!({"op":"view","provider":"org.item","surface":"page","selection":null})
    ));
}

#[test]
fn member_selections_are_only_for_tabs() {
    let selection = format!("member.{}", "a".repeat(32));
    let mut tab = json!({"op":"view","provider":"org.item","surface":"tab","selection":selection});
    assert!(valid(&tab));
    for bad in [
        "member.".into(),
        format!("member.{selection}"),
        format!("{selection}0"),
        selection.to_uppercase(),
        "member.00000000-0000-0000-0000-000000000001".into(),
    ] {
        tab["selection"] = json!(bad);
        assert!(!valid(&tab));
    }
    tab["selection"] = json!(selection);
    tab["surface"] = json!("page");
    assert!(!valid(&tab));
    tab["surface"] = json!("tab");
    tab["op"] = json!("outcome");
    tab["token"] = json!(selection);
    assert!(!valid(&tab));
    tab["token"] = json!("0".repeat(32));
    assert!(valid(&tab));
    tab["op"] = json!("command");
    tab["id"] = json!("edit");
    assert!(valid(&tab));
    tab["member"] = json!("1".repeat(32));
    assert!(!valid(&tab));
}

#[test]
fn groups_accepts_only_a_provider_name() {
    let request = json!({"op":"groups","provider":"org.item"});
    assert!(!valid(
        &json!({"op":"groups","provider":"org.item","notices":"1"})
    ));
    assert!(valid(&request));
    assert!(!valid(&json!({"op":"groups"})));
    for provider in [
        "",
        "item",
        "org.",
        ".item",
        "Org.item",
        "a.b.c",
        "org.item\n",
    ] {
        assert!(!valid(&json!({"op":"groups","provider":provider})));
    }
    assert!(valid(
        &json!({"op":"groups","provider":format!("a.{}", "b".repeat(62))})
    ));
    assert!(!valid(
        &json!({"op":"groups","provider":format!("a.{}", "b".repeat(63))})
    ));
    for field in [
        "surface",
        "selection",
        "token",
        "handle",
        "id",
        "machine",
        "path",
    ] {
        let mut extra = request.clone();
        extra[field] = Value::Null;
        assert!(!valid(&extra));
    }
    assert!(!valid(
        &json!({"op":"groups","provider":"org.item","surface":"page","selection":null})
    ));
}
