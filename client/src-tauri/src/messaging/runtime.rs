//! One bounded queue per built-in messenger. Only enabled extensions own a
//! worker, a store lock and credentials. Disabled queues sleep until notified.
use super::{
    claim, telegram::Telegram, topics::Launch, Host, Messenger, Request, Result, Worker,
    UNAVAILABLE,
};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use zerus_client_core::settings::Settings;

#[derive(Default, Clone)]
pub struct Messaging(Vec<Arc<Endpoint>>);

struct Endpoint {
    id: &'static str,
    revision: Arc<AtomicU64>,
    tx: mpsc::SyncSender<Message>,
    requests: Arc<tokio::sync::Semaphore>,
}

enum Message {
    Created(u64, Launch),
    Reload,
    Request(u64, Request, tokio::sync::OwnedSemaphorePermit),
}

const REQUESTS: usize = 8;

impl Endpoint {
    fn new(id: &'static str) -> (Self, mpsc::Receiver<Message>) {
        // Keep one FIFO so unlink/disable cannot be overtaken by a launch.
        // Renderer probes must never take the slots reserved for creations.
        let (tx, rx) = mpsc::sync_channel(REQUESTS + super::LIMIT);
        (
            Self {
                id,
                revision: Arc::default(),
                tx,
                requests: Arc::new(tokio::sync::Semaphore::new(REQUESTS)),
            },
            rx,
        )
    }
}

// Invalidating a generation also stops a poll that was already in flight
// from dispatching its results after a quick off/on.
#[derive(Clone, Default)]
pub(super) struct Activation {
    revision: Arc<AtomicU64>,
    version: u64,
}

impl Activation {
    pub(super) fn capture(revision: &Arc<AtomicU64>) -> Self {
        Self {
            revision: revision.clone(),
            version: revision.load(Ordering::Acquire),
        }
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.revision.load(Ordering::Acquire) == self.version {
            Ok(())
        } else {
            Err(UNAVAILABLE)
        }
    }
}

pub fn start(
    changed: impl Fn() + Send + Sync + 'static,
    dir: &Path,
    pump: crate::pump::Pump,
    actions: crate::actions::Actions,
    settings: Settings,
    replay: bool,
) -> Messaging {
    let mut registry = Messaging::default();
    if !replay {
        let host = Host { pump, actions };
        registry.register::<Telegram>(Arc::new(changed), dir, &host, &settings);
    }
    registry
}

// Only absence inherits auto-export. An explicit opt-out, stale provider
// or malformed override must never fall back to publishing in a group.
#[derive(Debug, PartialEq)]
enum LaunchRoute<'a> {
    Inherit,
    Skip,
    Private(&'a str),
}

fn launch_route<'a>(choice: Option<&'a serde_json::Value>, provider: &str) -> LaunchRoute<'a> {
    let Some(choice) = choice else {
        return LaunchRoute::Inherit;
    };
    if choice["provider"] == provider && choice["mode"] == "private" {
        if let Some(key) = choice["account"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 128)
        {
            return LaunchRoute::Private(key);
        }
    }
    LaunchRoute::Skip
}

impl Messaging {
    pub(crate) fn created(
        &self,
        app: &tauri::AppHandle,
        computer: &str,
        launch: &str,
        project: &str,
        created: i64,
        choice: Option<&serde_json::Value>,
    ) {
        if launch.is_empty() || project.is_empty() || created <= 0 {
            return;
        }
        for e in &self.0 {
            let private_account = match launch_route(choice, e.id) {
                LaunchRoute::Inherit => None,
                LaunchRoute::Skip => continue,
                LaunchRoute::Private(key) => Some(key.to_owned()),
            };
            let version = e.revision.load(Ordering::Acquire);
            if e.tx
                .try_send(Message::Created(
                    version,
                    Launch {
                        private_account,
                        changed: {
                            use tauri::Emitter;
                            let app = app.clone();
                            Arc::new(move || {
                                let _ = app.emit("external-chat-export", ());
                            })
                        },
                        computer: computer.into(),
                        launch: launch.into(),
                        project: project.into(),
                        created,
                        retry: None,
                        expires: Instant::now() + Duration::from_secs(120),
                    },
                ))
                .is_err()
            {
                eprintln!("{}: automatic export queue unavailable", e.id);
            }
        }
    }

    pub(super) fn request(&self, provider: &str, request: Request) -> Result<()> {
        let endpoint = self
            .0
            .iter()
            .find(|e| e.id == provider)
            .ok_or(UNAVAILABLE)?;
        let version = endpoint.revision.load(Ordering::Acquire);
        let permit = endpoint
            .requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| UNAVAILABLE)?;
        endpoint
            .tx
            .try_send(Message::Request(version, request, permit))
            .map_err(|_| UNAVAILABLE)
    }

    fn register<A: Messenger>(
        &mut self,
        changed: Arc<dyn Fn() + Send + Sync>,
        dir: &Path,
        host: &Host,
        settings: &Settings,
    ) {
        let key = format!("extensions/{}", A::ID);
        let path = dir.join(A::FILE);
        let (endpoint, rx) = Endpoint::new(A::ID);
        let endpoint = Arc::new(endpoint);
        let revision = endpoint.revision.clone();
        let weak = Arc::downgrade(&endpoint);
        let watch = key.clone();
        settings.subscribe(Box::new(move |name, _, _| {
            if name == watch {
                if let Some(e) = weak.upgrade() {
                    e.revision.fetch_add(1, Ordering::AcqRel);
                    // A full queue already guarantees the worker will wake up.
                    let _ = e.tx.try_send(Message::Reload);
                }
            }
        }));
        let settings = settings.clone();
        let host = host.clone();
        let thread = std::thread::Builder::new()
            .name(A::ID.into())
            .spawn(move || {
                serve(&revision, rx, |activation| {
                    if !settings.readable() || !settings.flag(&key) {
                        return Err(UNAVAILABLE);
                    }
                    activation.check()?;
                    let lock = claim(&path)?;
                    let mut worker = Worker::<A>::new(path.clone(), host.clone(), activation)?;
                    worker.settings_changed = Some(changed.clone());
                    Ok((worker, lock))
                });
            });
        if thread.is_ok() {
            self.0.push(endpoint);
        }
    }
}

fn serve<A: Messenger>(
    revision: &Arc<AtomicU64>,
    rx: mpsc::Receiver<Message>,
    activate: impl Fn(Activation) -> Result<(Worker<A>, std::fs::File)>,
) {
    loop {
        let activation = Activation::capture(revision);
        let mut active = activate(activation.clone());
        let mut next = Instant::now();
        // A settings change drops the pending pairing, credentials and lock
        // before opening the next generation, even on rapid reactivation.
        while activation.check().is_ok() {
            let wait = active.as_mut().ok().and_then(|(w, _)| w.advance(&mut next));
            let message = match wait {
                Some(delay) => match rx.recv_timeout(delay) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                },
                None => match rx.recv() {
                    Ok(message) => message,
                    Err(_) => return,
                },
            };
            if let Message::Created(sent, launch) = message {
                if let Ok((w, _)) = &mut active {
                    if sent == activation.version && activation.check().is_ok() {
                        w.enqueue(launch);
                    }
                }
                continue;
            }
            if let Message::Request(sent, (cmd, session, reply), permit) = message {
                drop(permit);
                let result = match &mut active {
                    Ok((w, _)) if sent == activation.version && activation.check().is_ok() => {
                        w.handle(cmd, session)
                    }
                    Err(error) => Err(*error),
                    _ => Err(UNAVAILABLE),
                };
                let _ = reply.send(result);
            }
        }
    }
}

impl<A: Messenger> Worker<A> {
    fn advance(&mut self, next: &mut Instant) -> Option<Duration> {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.expires <= Instant::now())
        {
            self.cancel();
        }
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.expires <= Instant::now())
        {
            self.picker = None;
            self.clear_idle_poll_error();
        }
        if !self.launches.is_empty() && self.api.is_some() && Instant::now() >= *next {
            self.advance_launch();
        }
        if !self.polling() {
            if self.launches.is_empty() || self.api.is_none() {
                return None;
            }
            // Frequent status requests must not keep pushing the first
            // launch's readiness check 400 ms into the future.
            let now = Instant::now();
            if now >= *next {
                *next = now + Duration::from_millis(400);
            }
            return Some(next.saturating_duration_since(now));
        }
        if self.typing.is_none() && self.store.links.iter().any(|link| !link.paused) {
            self.typing = super::typing::Watch::start(
                self.api.as_ref()?,
                &self.host,
                &self.activation,
                &self.store.links,
            );
        }
        if Instant::now() >= *next {
            // One bounded setup operation per poll. Pairing and ordinary
            // message delivery remain available during profile sync.
            self.advance_profile();
            self.poll_error = self.tick().err();
            self.clear_idle_poll_error();
            *next = Instant::now()
                + if self.poll_error.is_some() {
                    Duration::from_secs(5)
                } else {
                    Duration::from_millis(100)
                };
        }
        Some(next.saturating_duration_since(Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_route_can_inherit_group_export() {
        use serde_json::json;
        assert_eq!(launch_route(None, "demo"), LaunchRoute::Inherit);
        for v in [
            json!(null),
            json!({"mode":"off"}),
            json!({"provider":"demo","mode":"private"}),
            json!({"provider":"other","mode":"private","account":"a"}),
        ] {
            assert_eq!(launch_route(Some(&v), "demo"), LaunchRoute::Skip);
        }
        let choice = json!({"provider":"demo","mode":"private","account":"a"});
        assert_eq!(
            launch_route(Some(&choice), "demo"),
            LaunchRoute::Private("a")
        );
    }

    #[test]
    fn status_requests_cannot_crowd_out_new_sessions_or_reorder_commands() {
        let (endpoint, rx) = Endpoint::new("test");
        let messaging = Messaging(vec![Arc::new(endpoint)]);
        let status = || {
            (
                super::super::Command::Status,
                None,
                tokio::sync::oneshot::channel().0,
            )
        };
        for _ in 0..REQUESTS {
            messaging.request("test", status()).unwrap();
        }
        assert!(messaging.request("test", status()).is_err());
        for n in 0..super::super::LIMIT {
            let launch = Launch {
                private_account: None,
                changed: Arc::new(|| {}),
                computer: String::new(),
                launch: n.to_string(),
                project: "design".into(),
                created: 1,
                retry: None,
                expires: Instant::now() + Duration::from_secs(120),
            };
            assert!(messaging.0[0]
                .tx
                .try_send(Message::Created(0, launch))
                .is_ok());
        }
        for _ in 0..REQUESTS {
            assert!(matches!(rx.try_recv(), Ok(Message::Request(..))));
        }
        messaging.request("test", status()).unwrap();
        for n in 0..super::super::LIMIT {
            assert!(
                matches!(rx.try_recv(),Ok(Message::Created(0, launch)) if launch.launch == n.to_string())
            );
        }
    }
}
