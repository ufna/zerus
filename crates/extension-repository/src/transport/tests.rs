use super::*;
use std::net::TcpListener;

const PATH: &str = "/metadata/timestamp.json";

fn exchange(response: &str, limit: usize, budget: usize) -> Result<Option<Vec<u8>>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let endpoint = listener.local_addr().unwrap();
    let mut session = Session::new(endpoint.port()).unwrap();
    session.remaining = budget;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client.set_read_timeout(Some(TIMEOUT)).unwrap();
            let request =
                format!("GET {PATH} HTTP/1.1\r\nHost: {endpoint}\r\nConnection: close\r\n\r\n");
            let mut received = vec![0; request.len()];
            client.read_exact(&mut received).unwrap();
            assert_eq!(received, request.as_bytes());
            client.write_all(response.as_bytes()).unwrap();
        });
        session.get(PATH, limit)
    })
}

#[test]
fn accepts_only_fixed_paths_and_unprivileged_loopback_ports() {
    assert!(matches!(Session::new(1023), Err(Error::Unavailable)));
    for role in ["root", "targets", "snapshot", "orbit"] {
        assert!(allowed(&format!("/metadata/10.{role}.json")));
    }
    assert!(allowed(&format!(
        "/targets/orbit/{}.catalog.json",
        "ab".repeat(32)
    )));
    for path in [
        "http://example.org",
        "/metadata/01.orbit.json",
        "/metadata/.root.json",
        "/metadata/1.custom.json",
        "/metadata/1.root.json\r\nX: bad",
        "/metadata/timestamp.json?extra",
        "/metadata/../targets.json",
        "/targets/orbit/catalog.json",
    ] {
        assert!(!allowed(path));
    }
}

#[test]
fn bounded_http_has_no_redirects_transforms_or_ambiguous_lengths() {
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
    assert_eq!(exchange(ok, 2, 2), Ok(Some(b"{}".to_vec())));
    assert_eq!(exchange("HTTP/1.1 404 Missing\r\n\r\n", 2, 2), Ok(None));
    assert_eq!(exchange(ok, 1, 2), Err(Error::Limits));
    assert_eq!(exchange(ok, 2, 1), Err(Error::Limits));
    for reply in [
        "302 Found\r\nLocation: https://example.org/\r\nContent-Length: 2",
        "200 OK\r\nContent-Length: 2\r\nContent-length: 2",
        "200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked",
        "200 OK\r\nContent-Length: 2\r\nContent-Encoding: gzip",
        "200 OK\r\nContent-Length: +2",
        "200 OK",
        "200 OK\r\nContent-Length: 3",
    ] {
        assert_eq!(
            exchange(&format!("HTTP/1.1 {reply}\r\n\r\n{{}}"), 8, 8),
            Err(Error::Download)
        );
    }
}

#[test]
fn exhausted_budgets_are_checked_before_connect() {
    let mut session = Session::new(1024).unwrap();
    session.deadline = Instant::now();
    assert_eq!(session.get(PATH, 1), Err(Error::Unavailable));
    session.requests = 0;
    assert_eq!(session.get(PATH, 1), Err(Error::Limits));
}
