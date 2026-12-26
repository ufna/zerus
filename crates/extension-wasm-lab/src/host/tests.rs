use super::*;
use std::os::unix::process::ExitStatusExt;

const SAMPLE: &[u8] = b"reviewed";

fn unexpected() -> Outcomes {
    panic!("outcome source must not be read")
}

fn synthetic_child(seconds: &str) -> Child {
    Command::new("/bin/sleep")
        .arg(seconds)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn sockets() -> (UnixStream, UnixStream) {
    let (parent, peer) = UnixStream::pair().unwrap();
    parent.set_nonblocking(true).unwrap();
    peer.set_read_timeout(Some(WALL)).unwrap();
    (parent, peer)
}

#[test]
fn mismatched_revoked_cancelled_and_busy_requests_never_read_counts() {
    let grant = Grant::new(CAPABILITY, SAMPLE).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(
        run(b"replaced", &grant, &cancel, unexpected),
        Err(Failure::Denied)
    );
    {
        let _busy = SLOT.lock().unwrap();
        assert_eq!(run(SAMPLE, &grant, &cancel, unexpected), Err(Failure::Busy));
    }
    cancel.store(true, Ordering::Release);
    assert_eq!(
        run(SAMPLE, &grant, &cancel, unexpected),
        Err(Failure::Cancelled)
    );
    cancel.store(false, Ordering::Release);
    grant.revocation().store(true, Ordering::Release);
    assert_eq!(
        run(SAMPLE, &grant, &cancel, unexpected),
        Err(Failure::Denied)
    );
}

#[test]
fn silent_child_is_killed_and_reaped_on_deadline_or_cancellation() {
    for cancel in [false, true] {
        let grant = Grant::new(CAPABILITY, SAMPLE).unwrap();
        let flag = AtomicBool::new(false);
        let (parent, mut peer) = sockets();
        let mut child = synthetic_child("5");
        let deadline = Instant::now()
            + if cancel {
                WALL
            } else {
                Duration::from_millis(30)
            };
        let result = std::thread::scope(|scope| {
            if cancel {
                let flag = &flag;
                scope.spawn(move || {
                    // Interrupt an in-flight call only after the parent started sending.
                    peer.read_exact(&mut [0; SAMPLE.len() + 2]).unwrap();
                    flag.store(true, Ordering::Release);
                });
            }
            exchange(
                Running::new(&mut child),
                parent,
                SAMPLE,
                || grant.check(SAMPLE, &flag, deadline),
                unexpected,
            )
        });
        assert_eq!(
            result,
            Err(if cancel {
                Failure::Cancelled
            } else {
                Failure::Timeout
            })
        );
        assert_eq!(
            child.try_wait().unwrap().unwrap().signal(),
            Some(signal_hook::consts::SIGKILL)
        );
    }
}

#[test]
fn revocation_during_the_read_withholds_the_packet() {
    let grant = Grant::new(CAPABILITY, SAMPLE).unwrap();
    let cancel = AtomicBool::new(false);
    let deadline = Instant::now() + WALL;
    let (parent, mut peer) = sockets();
    peer.write_all(&[READY]).unwrap();
    let mut child = synthetic_child("5");
    let result = exchange(
        Running::new(&mut child),
        parent,
        SAMPLE,
        || grant.check(SAMPLE, &cancel, deadline),
        || {
            grant.revocation().store(true, Ordering::Release);
            Outcomes {
                finished: 5,
                failed: 1,
            }
        },
    );
    assert_eq!(result, Err(Failure::Denied));
    let mut received = Vec::new();
    peer.read_to_end(&mut received).unwrap();
    assert_eq!(received.len(), SAMPLE.len() + 2);
    assert_eq!(&received[2..], SAMPLE);
    assert!(child.try_wait().unwrap().is_some());
}

#[test]
fn a_crash_discards_even_a_full_reply_and_the_next_child_still_works() {
    for (crash, bytes, expected) in [
        (true, &[1, 0, 0, 0][..], Err(Failure::Worker)),
        (false, &[1, 0][..], Err(Failure::Output)),
        (false, &[1, 0, 0, 0, 0][..], Err(Failure::Output)),
        (false, &[1, 0, 0, 0][..], Ok(Some(1))),
    ] {
        let (parent, mut peer) = sockets();
        let mut child = synthetic_child(if crash { "5" } else { "0" });
        if crash {
            child.kill().unwrap();
        }
        let reply = std::thread::spawn(move || {
            peer.read_exact(&mut [0; SAMPLE.len() + 2]).unwrap();
            peer.write_all(&[READY]).unwrap();
            let mut args = [0; 4];
            peer.read_exact(&mut args).unwrap();
            assert_eq!(args, [255, 0, 1, 0]);
            peer.write_all(bytes).unwrap();
        });
        let deadline = Instant::now() + WALL;
        let result = exchange(
            Running::new(&mut child),
            parent,
            SAMPLE,
            || {
                (Instant::now() < deadline)
                    .then_some(())
                    .ok_or(Failure::Timeout)
            },
            || Outcomes {
                finished: 255,
                failed: 1,
            },
        );
        reply.join().unwrap();
        assert_eq!(result, expected);
        assert!(child.try_wait().unwrap().is_some());
    }
}

#[test]
fn counts_cannot_overflow_the_window_and_zero_requires_no_value() {
    for (finished, failed) in [(255, 2), (0, 257), (u16::MAX, u16::MAX)] {
        assert!(matches!(
            Outcomes { finished, failed }.checked(),
            Err(Failure::Input)
        ));
    }
    let empty = Outcomes {
        finished: 0,
        failed: 0,
    };
    assert_eq!(empty.result(-1), Ok(None));
    assert_eq!(empty.result(0), Err(Failure::Output));
}
