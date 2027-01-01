use super::*;
use std::{fs, future::Future, os::unix::fs::PermissionsExt, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
};

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

// Use an unrelated SDK example with no session access. Exercise the real
// transport and guest in the opt-in Linux sandbox suite.
#[tokio::test]
async fn sandbox_gateway_accepts_a_page_command_and_recovers_the_receipt() {
    if std::env::var("ZERUS_TEST_DESKTOP_PROVIDER").as_deref() != Ok("1") {
        return;
    }
    use sha2::{Digest, Sha256};
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};
    let lab = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/extensions/provider_lab");
    let program = lab.join("tide.py").canonicalize().unwrap();
    let digest = format!("{:x}", Sha256::digest(fs::read(&program).unwrap()));
    let root = tempfile::tempdir().unwrap();
    mode(root.path(), 0o700);
    let dir = root.path().canonicalize().unwrap();
    let mut child = tokio::process::Command::new("/usr/bin/python3")
        .current_dir(lab)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["-ESB", "gateway.py", "--socket"])
        .arg(dir.join("views.sock"))
        .args(["--provider", "sea.tide"])
        .arg(program)
        .arg(digest)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let ready = tokio::time::timeout(Duration::from_secs(12), lines.next_line())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.as_deref(), Some("ready"));
    let mut conn = Connection::attach(Endpoint::pin(&dir).unwrap())
        .await
        .unwrap();
    assert_eq!(conn.description()["providers"], json!(["sea.tide"]));
    let mut req = json!({"op":"view","surface":"page","selection":null,"provider":"sea.tide"});
    let response = conn.exchange(req.clone()).await.unwrap();
    req["op"] = json!("command");
    req["token"] = response["token"].clone();
    req["id"] = json!("probe");
    req["value"] = json!("1");
    let outcome = json!({"status":"applied"});
    assert_eq!(conn.exchange(req.clone()).await.unwrap(), outcome);
    assert!(conn.exchange(req.clone()).await.is_err());
    req["op"] = json!("outcome");
    req.as_object_mut().unwrap().remove("id");
    req.as_object_mut().unwrap().remove("value");
    assert_eq!(conn.exchange(req).await.unwrap(), outcome);
    child.kill().await.unwrap();
}

fn endpoint() -> (TempDir, UnixListener, Endpoint) {
    let dir = tempfile::tempdir().unwrap();
    mode(dir.path(), 0o700);
    let socket = dir.path().join("views.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    mode(&socket, 0o600);
    let pin = Endpoint::pin(dir.path()).unwrap();
    (dir, listener, pin)
}

async fn serve<T>(
    listener: &UnixListener,
    client: impl Future<Output = Result<T>>,
    expected: Value,
    response: &[u8],
) -> Result<T> {
    let server = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut data = vec![0; socket.read_u32().await.unwrap() as usize];
        socket.read_exact(&mut data).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), expected);
        if !response.is_empty() {
            socket.write_u32(response.len() as u32).await.unwrap();
            socket.write_all(response).await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(client, server).0
    })
    .await
    .unwrap()
}

#[test]
fn private_socket_and_original_directory_are_both_required() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("private");
    let old = tmp.path().join("old");
    let path = folder.join("views.sock");
    fs::create_dir(&folder).unwrap();
    mode(&folder, 0o700);
    fs::write(&path, b"").unwrap();
    assert!(Endpoint::pin(&folder).is_err());
    fs::remove_file(&path).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    mode(&path, 0o600);
    let pin = Endpoint::pin(&folder).unwrap();
    let uid = pin.socket.metadata().unwrap().uid();
    assert!(pin.check(uid.wrapping_add(1)).is_err());
    mode(&path, 0o640);
    assert!(pin.check(uid).is_err());
    mode(&path, 0o600);
    mode(&folder, 0o750);
    assert!(pin.check(uid).is_err());
    mode(&folder, 0o700);
    fs::rename(&folder, &old).unwrap();
    std::os::unix::fs::symlink(&old, &folder).unwrap();
    assert!(pin.check(uid).is_err());
    assert!(Endpoint::pin(&folder).is_err());
    fs::remove_file(&folder).unwrap();
    fs::create_dir(&folder).unwrap();
    mode(&folder, 0o700);
    fs::rename(old.join("views.sock"), &path).unwrap();
    assert!(pin.check(uid).is_err());
    fs::rename(&path, old.join("views.sock")).unwrap();
    std::os::unix::fs::symlink(old.join("views.sock"), &path).unwrap();
    assert!(Endpoint::pin(&folder).is_err());
}

#[tokio::test]
async fn strictly_bounded_inventory_and_replaced_socket() {
    for bad in [
        r#"{"providers":[]}"#,
        r#"[["a.b"]]"#,
        r#"{"providers":["a.b","a.b"]}"#,
        r#"{"providers":["a.b","c.d","e.f","g.h","i.j"]}"#,
        r#"{"providers":["a.B"]}"#,
        r#"{"providers":[1]}"#,
        r#"{"providers":["a.b"],"providers":["c.d"]}"#,
        r#"{"providers":["a.b"],"other":false}"#,
    ] {
        let (_dir, listener, pin) = endpoint();
        let result = serve(
            &listener,
            Connection::attach(pin),
            json!({"op":"list"}),
            bad.as_bytes(),
        )
        .await;
        assert!(matches!(result, Err(FAILED)));
    }
    let (_dir, _original, pin) = endpoint();
    let path = pin.path.clone();
    fs::remove_file(&path).unwrap();
    let replacement = UnixListener::bind(&path).unwrap();
    mode(&path, 0o600);
    assert!(matches!(Connection::attach(pin).await, Err(FAILED)));
    assert!(
        tokio::time::timeout(Duration::from_millis(30), replacement.accept())
            .await
            .is_err()
    );
}

async fn attach(listener: &UnixListener, pin: Endpoint) -> String {
    let conn = serve(
        listener,
        Connection::attach(pin),
        json!({"op":"list"}),
        br#"{"providers":["org.one","org.two"]}"#,
    )
    .await
    .unwrap();
    let id = conn.id.clone();
    assert!(hex(&id));
    assert_eq!(
        conn.description(),
        json!({"connection":id,"providers":["org.one","org.two"]})
    );
    *CURRENT.lock().await = Some(conn);
    id
}

#[tokio::test]
async fn page_commands_and_receipts_are_bound_to_the_attached_operator() {
    let (dir, listener, pin) = endpoint();
    let first = attach(&listener, pin).await;
    let page = json!({"op":"view","provider":"org.one","surface":"page","selection":null});
    let groups = json!({"op":"groups","provider":"org.one"});
    let token = "1".repeat(32);
    let mut command = json!({"op":"command","provider":"org.one","surface":"page","selection":null,
                            "id":"import","token":token,"value":"notes\n","documentMax":128});
    let outcome = json!({"op":"outcome","provider":"org.one","surface":"page","selection":null,"token":token});
    for invalid in [
        json!({"op":"list"}),
        json!({"op":"groups","provider":"org.other"}),
        json!({"op":"groups","provider":"org.one","selection":token}),
        json!({"op":"groups","provider":"org.one","surface":"page"}),
        json!({"op":"view","provider":"org.other","surface":"page","selection":null}),
        json!({"op":"view","provider":"org.one","surface":"tab","selection":token}),
        json!({"op":"view","provider":"org.one","surface":"page","selection":null,"path":"other"}),
        command.clone(),
        outcome.clone(),
    ] {
        assert_eq!(views(&first, invalid).await, Err(FAILED));
    }
    let snapshot = json!({"token":token,"view":{}});
    let reply = serve(
        &listener,
        views(&first, page.clone()),
        page.clone(),
        snapshot.to_string().as_bytes(),
    )
    .await
    .unwrap();
    assert_eq!(reply, snapshot);
    command["provider"] = json!("org.two");
    assert_eq!(views(&first, command.clone()).await, Err(FAILED));
    command["provider"] = json!("org.one");
    let second = attach(&listener, Endpoint::pin(dir.path()).unwrap()).await;
    assert_ne!(first, second);
    assert_eq!(disconnect(&first).await, Err(FAILED));
    assert_eq!(views(&first, groups.clone()).await, Err(FAILED));
    assert_eq!(views(&first, command.clone()).await, Err(FAILED));
    assert_eq!(views(&second, command.clone()).await, Err(FAILED));
    serve(
        &listener,
        views(&second, page.clone()),
        page.clone(),
        snapshot.to_string().as_bytes(),
    )
    .await
    .unwrap();
    // Polling an attached page must preserve its current command offer.
    let projection =
        json!({"generation":uuid::Uuid::new_v4().to_string(),"groups":[],"notices":["Pending"]});
    let bytes = serde_json::to_vec(&projection).unwrap();
    let poll = || {
        serve(
            &listener,
            views(&second, groups.clone()),
            groups.clone(),
            &bytes,
        )
    };
    assert_eq!(poll().await.unwrap(), projection);
    let expected = json!({"op":"command","provider":"org.one","surface":"page","selection":null,
                          "id":"import","token":token,"document":"notes\n"});
    // A reply lost after a document was sent can only be checked.
    assert_eq!(
        serve(&listener, views(&second, command.clone()), expected, b"").await,
        Err(FAILED)
    );
    assert_eq!(views(&second, command.clone()).await, Err(FAILED));
    assert_eq!(poll().await.unwrap(), projection);
    // Another client can finish the original command and leave a newer
    // unresolved request. A refresh must not replace our own receipt.
    let newer = json!({"token":"4".repeat(32),"view":{},
        "unresolved":{"surface":"page","selection":null,"token":"5".repeat(32)}});
    serve(
        &listener,
        views(&second, page.clone()),
        page.clone(),
        newer.to_string().as_bytes(),
    )
    .await
    .unwrap();
    command["token"] = newer["token"].clone();
    assert_eq!(views(&second, command).await, Err(FAILED));
    let reply = serve(
        &listener,
        views(&second, outcome.clone()),
        outcome.clone(),
        br#"{"status":"applied"}"#,
    )
    .await
    .unwrap();
    assert_eq!(reply, json!({"status":"applied"}));
    disconnect(&second).await.unwrap();
    assert_eq!(views(&second, groups.clone()).await, Err(FAILED));
    assert_eq!(views(&second, page.clone()).await, Err(FAILED));
    let third = attach(&listener, Endpoint::pin(dir.path()).unwrap()).await;
    assert_eq!(views(&third, outcome.clone()).await, Err(FAILED));
    let mut pending = json!({"token":"2".repeat(32),"view":{},
        "unresolved":{"surface":"tab","selection":"3".repeat(32),"token":token}});
    serve(
        &listener,
        views(&third, page.clone()),
        page.clone(),
        pending.to_string().as_bytes(),
    )
    .await
    .unwrap();
    assert_eq!(views(&third, outcome.clone()).await, Err(FAILED));
    pending["unresolved"] = json!({"surface":"page","selection":null,"token":token});
    serve(
        &listener,
        views(&third, page.clone()),
        page,
        pending.to_string().as_bytes(),
    )
    .await
    .unwrap();
    serve(
        &listener,
        views(&third, outcome.clone()),
        outcome,
        br#"{"status":"refused"}"#,
    )
    .await
    .unwrap();
    disconnect(&third).await.unwrap();
}
