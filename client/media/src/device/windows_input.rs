//! WASAPI can stall inside GetMixFormat, before cpal creates a stream.
//! Keep the device and its teardown on one thread. Only the format crosses
//! back to the recorder. A stalled driver cannot keep a composer or another
//! driver thread alive for every retry.
use super::{Failure, InputFormat, NOT_OPENED};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod format;
#[cfg(windows)]
pub use format::windows_microphone_entry;

type Error = (Failure, &'static str);
const TIMEOUT: Error = (
    Failure::Other,
    "Windows did not respond. Check your microphone in Sound settings and try again.",
);
const BUSY: Error = (
    Failure::Other,
    "Windows is still handling the previous microphone request. Try again shortly.",
);

struct Request {
    cancelled: Arc<AtomicBool>,
    closed: AtomicBool,
    until: Instant,
}

impl Request {
    fn closed(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || self.closed.load(Ordering::Acquire)
    }

    fn check(&self) -> Result<(), Error> {
        if self.closed() || Instant::now() >= self.until {
            Err(TIMEOUT)
        } else {
            Ok(())
        }
    }
}

pub(crate) struct Stream {
    request: Arc<Request>,
    release: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
    closing_budget: Duration,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.request.closed.store(true, Ordering::Release);
        let _ = self.release.send(());
        // Keep normal stop-and-drain ordering without waiting forever for
        // a driver that stopped responding. No callbacks after close.
        let _ = self.done.recv_timeout(self.closing_budget);
    }
}

#[cfg(windows)]
pub(crate) fn open(
    id: &str,
    cancelled: Arc<AtomicBool>,
    mut bytes: impl FnMut(Vec<u8>) + Send + 'static,
    mut failed: impl FnMut() + Send + 'static,
) -> Result<(Stream, InputFormat), Error> {
    use cpal::traits::StreamTrait;
    static DEVICE: Mutex<()> = Mutex::new(());
    let id = id.to_owned();
    acquire(
        &DEVICE,
        cancelled,
        Duration::from_secs(8),
        move |request, first| {
            let audio = request.clone();
            let error = request.clone();
            let mut first_data = Some(first.clone());
            let selected = format::select(&id, request)?;
            request.check()?;
            let (stream, format) = super::prepare(
                selected,
                move |data| {
                    if !audio.closed() && !data.is_empty() {
                        bytes(data);
                        if let Some(ready) = first_data.take() {
                            let _ = ready.try_send(Ok(()));
                        }
                    }
                },
                move || {
                    if !error.closed() {
                        let _ = first.try_send(Err((Failure::Other, crate::FAILED)));
                        failed();
                    }
                },
            )?;
            request.check()?;
            stream.play().map_err(|error| super::opening(&error))?;
            Ok((stream, format))
        },
    )
}

fn acquire<T>(
    device: &'static Mutex<()>,
    cancelled: Arc<AtomicBool>,
    budget: Duration,
    open: impl FnOnce(
            &Arc<Request>,
            mpsc::SyncSender<Result<(), Error>>,
        ) -> Result<(T, InputFormat), Error>
        + Send
        + 'static,
) -> Result<(Stream, InputFormat), Error> {
    let request = Arc::new(Request {
        cancelled,
        closed: AtomicBool::new(false),
        until: Instant::now() + budget,
    });
    let worker = request.clone();
    let (ready, result) = mpsc::channel();
    let (first, data) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::channel();
    let (finish, done) = mpsc::channel();
    let unavailable = (Failure::Other, NOT_OPENED);
    std::thread::Builder::new()
        .name("wasapi-input".into())
        .spawn(move || {
            let _finish = finish;
            let Ok(lease) = device.try_lock() else {
                let _ = ready.send(Err(BUSY));
                return;
            };
            match worker.check().and_then(|_| open(&worker, first)) {
                Ok((_stream, format)) => {
                    if ready.send(Ok(format)).is_ok() {
                        let _ = wait.recv();
                    }
                }
                Err(error) => {
                    drop(lease);
                    let _ = ready.send(Err(error));
                }
            }
        })
        .map_err(|_| unavailable)?;
    let mut stream = Stream {
        request,
        release,
        done,
        closing_budget: Duration::ZERO,
    };
    let format = stream.wait(&result)?;
    // play() only queues the start command. Do not claim to be recording
    // until the first callback actually supplied samples.
    stream.wait(&data)?;
    stream.closing_budget = Duration::from_secs(1);
    Ok((stream, format))
}

impl Stream {
    fn wait<T>(&self, receiver: &mpsc::Receiver<Result<T, Error>>) -> Result<T, Error> {
        loop {
            self.request.check()?;
            let remaining = self.request.until.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining.min(crate::LEVEL_INTERVAL)) {
                Ok(result) => {
                    self.request.check()?;
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err((Failure::Other, NOT_OPENED))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use zerus_client_core::voice::SampleFormat;

    const FORMAT: InputFormat = InputFormat {
        sample_rate: 16_000,
        channels: 1,
        sample_format: SampleFormat::I16,
    };
    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(250);

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn stalled_format_lookup_times_out_and_never_plays_after_recovery() {
        static DEVICE: Mutex<()> = Mutex::new(());
        let (resume, stall) = mpsc::channel();
        let (late, check) = mpsc::channel();
        let result = acquire(&DEVICE, flag(), SHORT, move |request, _| {
            stall.recv_timeout(LONG).unwrap();
            late.send(request.check()).unwrap();
            Ok(((), FORMAT))
        });
        assert_eq!(result.err(), Some(TIMEOUT));
        assert_eq!(
            acquire::<()>(&DEVICE, flag(), LONG, |_, _| panic!("another device open")).err(),
            Some(BUSY)
        );
        resume.send(()).unwrap();
        assert_eq!(check.recv_timeout(LONG).unwrap(), Err(TIMEOUT));
        drop(DEVICE.lock().unwrap());
        // Even a !Send stream stays on the owning thread.
        let (stream, format) = acquire(&DEVICE, flag(), LONG, |_, first| {
            first.send(Ok(())).unwrap();
            Ok((Rc::new(()), FORMAT))
        })
        .unwrap();
        assert_eq!(format.sample_rate, FORMAT.sample_rate);
        drop(stream);
        assert!(DEVICE.try_lock().is_ok());
    }

    #[test]
    fn cancel_during_open_returns_before_the_driver_and_prevents_start() {
        static DEVICE: Mutex<()> = Mutex::new(());
        let cancel = flag();
        let (resume, stall) = mpsc::channel();
        let (late, check) = mpsc::channel();
        let result = acquire(&DEVICE, cancel.clone(), LONG, move |request, _| {
            cancel.store(true, Ordering::Release);
            stall.recv_timeout(LONG).unwrap();
            late.send(request.check()).unwrap();
            Ok(((), FORMAT))
        });
        assert_eq!(result.err(), Some(TIMEOUT));
        resume.send(()).unwrap();
        assert_eq!(check.recv_timeout(LONG).unwrap(), Err(TIMEOUT));
    }

    #[test]
    fn play_without_a_callback_never_reports_a_recording() {
        static DEVICE: Mutex<()> = Mutex::new(());
        let result = acquire(&DEVICE, flag(), SHORT, |_, first| Ok((first, FORMAT)));
        assert_eq!(result.err(), Some(TIMEOUT));
    }

    #[test]
    fn permission_and_callback_errors_survive_the_hand_off() {
        static DEVICE: Mutex<()> = Mutex::new(());
        let denied = (Failure::PermissionDenied, crate::DENIED);
        assert_eq!(
            acquire::<()>(&DEVICE, flag(), LONG, move |_, _| Err(denied)).err(),
            Some(denied)
        );
        drop(DEVICE.lock().unwrap());
        let failure = (Failure::Other, crate::FAILED);
        let result = acquire(&DEVICE, flag(), LONG, move |_, first| {
            first.send(Err(failure)).unwrap();
            Ok(((), FORMAT))
        });
        assert_eq!(result.err(), Some(failure));
    }

    #[test]
    fn stuck_release_closes_the_callback_gate_and_keeps_exclusive_access() {
        static DEVICE: Mutex<()> = Mutex::new(());
        struct Stuck(mpsc::Receiver<()>);
        impl Drop for Stuck {
            fn drop(&mut self) {
                self.0.recv_timeout(LONG).unwrap();
            }
        }
        let (resume, stall) = mpsc::channel();
        let (mut stream, _) = acquire(&DEVICE, flag(), LONG, move |_, first| {
            first.send(Ok(())).unwrap();
            Ok((Stuck(stall), FORMAT))
        })
        .unwrap();
        let callback = stream.request.clone();
        stream.closing_budget = SHORT;
        drop(stream);
        assert!(callback.closed());
        assert!(DEVICE.try_lock().is_err());
        resume.send(()).unwrap();
        drop(DEVICE.lock().unwrap());
    }
}
