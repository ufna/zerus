use super::*;
use std::sync::{Arc, Mutex};

fn reply(code: i32, stdout: Vec<u8>) -> Exit {
    Exit::Code {
        code,
        stdout,
        stderr: String::new(),
    }
}

#[test]
fn the_parent_accepts_only_the_requested_endpoint_and_readable_format() {
    for (sample, expected) in [
        (SampleFormat::F32, cpal::SampleFormat::F32),
        (SampleFormat::I16, cpal::SampleFormat::I16),
        (SampleFormat::I32, cpal::SampleFormat::I32),
        (SampleFormat::U8, cpal::SampleFormat::U8),
    ] {
        let mut format = InputFormat {
            sample_rate: 48000,
            channels: 2,
            sample_format: sample,
        };
        let encode = |f| reply(0, serde_json::to_vec(&("a", f)).unwrap());
        let (config, raw) = decoded("a", encode(format)).unwrap();
        assert_eq!(
            (config.channels, config.sample_rate, raw),
            (2, 48000, expected)
        );
        assert_eq!(decoded("b", encode(format)), Err(MISSING));
        format.sample_rate = 0;
        assert_eq!(decoded("a", encode(format)), Err(BAD_FORMAT));
        format.sample_rate = 16_000;
        format.channels = 33;
        assert_eq!(decoded("a", encode(format)), Err(BAD_FORMAT));
    }
}

#[test]
fn failure_and_a_malformed_reply_never_select_a_fallback_device() {
    assert_eq!(decoded("a", reply(0, vec![])), Err(INVALID));
    assert_eq!(decoded("a", reply(2, vec![])), Err(ACCESS));
    assert_eq!(decoded("a", reply(3, vec![])), Err(MISSING));
    assert_eq!(decoded("a", reply(4, vec![])), Err(BAD_FORMAT));
    assert_eq!(decoded("a", Exit::TimedOut), Err(TIMEOUT));
}

#[test]
fn expired_or_cancelled_discovery_does_not_launch_a_child() {
    let mut request = Request {
        until: Instant::now() + Duration::from_secs(8),
        closed: AtomicBool::new(false),
        cancelled: Arc::new(AtomicBool::new(true)),
    };
    let never = Path::new("not-a-program");
    assert_eq!(query(never, "a", &request), Err(TIMEOUT));
    request.cancelled.store(false, Ordering::Release);
    request.until = Instant::now();
    assert_eq!(query(never, "a", &request), Err(TIMEOUT));
}

// Exercise the same admission and process runner on a private PC. The
// terminal error below is a test sentinel. No stream is ever constructed.
#[test]
#[ignore = "requires a private Windows desktop and the matching media-enabled app"]
fn consecutive_format_checks_release_the_device_without_recording() {
    static DEVICE: Mutex<()> = Mutex::new(());
    let app = std::path::PathBuf::from(std::env::var_os("ZERUS_TEST_FORMAT_APP").unwrap());
    assert!(app.is_absolute() && app.is_file());
    let devices = crate::microphones();
    assert!(!devices.is_empty());
    // A responsive input can finish before cancellation. A stalled helper
    // must release the caller without waiting for the format deadline.
    let request = Request {
        until: Instant::now() + Duration::from_secs(8),
        closed: AtomicBool::new(false),
        cancelled: Arc::new(AtomicBool::new(false)),
    };
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| query(&app, &devices[0].id, &request));
        std::thread::sleep(Duration::from_secs(1));
        let finished = pending.is_finished();
        let start = Instant::now();
        request.cancelled.store(true, Ordering::Release);
        let result = pending.join().unwrap();
        println!(
            "finished before cancel {finished}, joined in {} ms",
            start.elapsed().as_millis()
        );
        assert_ne!(result, Err(TIMEOUT));
        assert!(start.elapsed() < Duration::from_secs(3));
    });
    let mut targets = devices.iter().take(2).collect::<Vec<_>>();
    targets.push(&devices[0]);
    for (index, device) in targets.into_iter().enumerate() {
        let program = app.clone();
        let id = device.id.clone();
        let (send, received) = std::sync::mpsc::channel();
        let started = Instant::now();
        let result = super::super::acquire::<()>(
            &DEVICE,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(8),
            move |request, _| {
                send.send(query(&program, &id, request)).unwrap();
                Err(INVALID)
            },
        );
        assert_eq!(result.err(), Some(INVALID));
        let answer = received.try_recv().unwrap();
        let outcome = match answer {
            Ok(_) => "available",
            Err(TIMEOUT) => "timeout",
            Err(ACCESS) => "permission denied",
            Err(BAD_FORMAT) => "unsupported",
            _ => panic!("missing device or invalid format response"),
        };
        println!(
            "input {index} {outcome} after {} ms",
            started.elapsed().as_millis()
        );
        assert!(DEVICE.try_lock().is_ok());
    }
}
