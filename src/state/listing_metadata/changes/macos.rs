use super::*;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ffi::{c_char, c_void, CStr, CString, OsStr},
    fs, io,
    os::unix::ffi::OsStrExt,
    sync::{Arc, Condvar, Mutex},
};

const PATH_BYTES: usize = 4096;
// A single native callback can fill a whole worker step. Buffer several
// such pages without raising the previous worst-case path byte budget.
const QUEUE_EVENTS: usize = 4096;
const QUEUE_PATH_BYTES: usize = 256 * PATH_BYTES;
const WAKE_EVENTS: usize = 128;
const SINGLE_QUIET: Duration = Duration::from_millis(32);
const QUIET: Duration = Duration::from_millis(70);
const BURST: Duration = Duration::from_millis(320);
// A busy event daemon can take several seconds to return even a single
// marker. Do not start a second stream and discard a completed scan in
// that interval. No individual writer or reader waits for this deadline.
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(8);
const SCAN_POLL: Duration = Duration::from_millis(160);
const CREATE_NO_DEFER: u32 = 0x2;
const CREATE_FILE_EVENTS: u32 = 0x10;
const CREATE_WATCH_ROOT: u32 = 0x4;
const EVENT_MUST_SCAN: u32 = 0x1;
const EVENT_USER_DROPPED: u32 = 0x2;
const EVENT_KERNEL_DROPPED: u32 = 0x4;
const EVENT_IDS_WRAPPED: u32 = 0x8;
const EVENT_ROOT_CHANGED: u32 = 0x20;
const EVENT_MOUNT: u32 = 0x40;
const EVENT_UNMOUNT: u32 = 0x80;
const EVENT_CREATED: u32 = 0x100;
const EVENT_REMOVED: u32 = 0x200;
const EVENT_RENAMED: u32 = 0x800;

const EVENT_IS_DIR: u32 = 0x20000;
const EVENT_LOSS: u32 = EVENT_MUST_SCAN
    | EVENT_USER_DROPPED
    | EVENT_KERNEL_DROPPED
    | EVENT_IDS_WRAPPED
    | EVENT_ROOT_CHANGED
    | EVENT_MOUNT
    | EVENT_UNMOUNT;

fn loss_reason(flags: u32) -> FeedRestart {
    // MustScanSubDirs can accompany a more specific loss flag.
    if flags & EVENT_KERNEL_DROPPED != 0 {
        FeedRestart::KernelDropped
    } else if flags & EVENT_USER_DROPPED != 0 {
        FeedRestart::UserDropped
    } else if flags & EVENT_IDS_WRAPPED != 0 {
        FeedRestart::IdsWrapped
    } else if flags & EVENT_ROOT_CHANGED != 0 {
        FeedRestart::RootChanged
    } else if flags & (EVENT_MOUNT | EVENT_UNMOUNT) != 0 {
        FeedRestart::VolumeChanged
    } else {
        FeedRestart::MustScan
    }
}

// A run of different bindings can include PostToolUse followed by Stop
// for each agent. Allow one extra window measured from the first key.
// Neither repeated keys nor a busy stream can keep moving the limit.
enum BindingWait {
    Idle,
    Single(Key, Instant),
    Fixed(Instant),
}

impl BindingWait {
    fn observe(&mut self, key: Key, now: Instant) -> Instant {
        let limit = match self {
            Self::Idle => {
                let deadline = now + BURST;
                *self = Self::Single(key, deadline);
                deadline
            }
            Self::Single(first, deadline) if key != *first && now < *deadline => {
                let deadline = *deadline + BURST;
                *self = Self::Fixed(deadline);
                deadline
            }
            Self::Single(_, deadline) | Self::Fixed(deadline) => *deadline,
        };
        // A single binding can publish in time for Watch's first retry.
        // A second binding and a continuation still get the wider window.
        let quiet = if matches!(self, Self::Single(..)) { SINGLE_QUIET } else { QUIET };
        limit.min(now + quiet)
    }
}

// The stream is recursive. Keep unrelated journal and cache traffic
// out of the bounded queue. Never filter loss or the delivery marker.
fn auxiliary(root: &Path, path: &Path, flags: u32) -> bool {
    if flags & EVENT_LOSS != 0 {
        return false;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    relative
        .strip_prefix("listing-metadata")
        .is_ok_and(|rel| rel != Path::new(Directory::LISTING_BARRIER))
        || relative.starts_with("process-index")
        || relative.starts_with(crate::presence::DIRECTORY)
        // A page of saved rows can publish hundreds of derived transcript
        // results. They are never binding sources or control directories.
        || relative.starts_with("scan-cache")
        // The native stream is recursive. These stores have their own
        // readers and cannot contain a listing source or delivery marker.
        || matches!(
            relative.iter().next().and_then(OsStr::to_str),
            Some("content-search-v1" | "replica" | "telemetry" | "analytics")
        )
        || matches!(
            relative.to_str(),
            Some(
                "events.sqlite3"
                    | "events.sqlite3-wal"
                    | "events.sqlite3-shm"
                    | "events.sqlite3-journal"
            )
        )
}

#[derive(Debug)]
struct RawEvent {
    id: u64,
    path: PathBuf,
    flags: u32,
}

#[derive(Default)]
struct State {
    root: PathBuf,
    events: VecDeque<RawEvent>,
    queued_bytes: usize,
    delivered: Arc<Condvar>,
    restart: Option<FeedRestart>,
}

impl State {
    fn push(&mut self, event: RawEvent) -> bool {
        if self.restart.is_some() {
            return false;
        }
        let bytes = event.path.as_os_str().len();
        if self.events.len() >= QUEUE_EVENTS || bytes > QUEUE_PATH_BYTES - self.queued_bytes {
            self.restart = Some(FeedRestart::QueueFull);
            return false;
        }
        self.queued_bytes += bytes;
        self.events.push_back(event);
        true
    }

    fn pop(&mut self) -> Option<RawEvent> {
        let event = self.events.pop_front()?;
        self.queued_bytes -= event.path.as_os_str().len();
        Some(event)
    }
}

#[repr(C)]
struct StreamContext {
    version: isize,
    info: *mut c_void,
    retain: *mut c_void,
    release: *mut c_void,
    copy_description: *mut c_void,
}

#[link(name = "CoreServices", kind = "framework")]
#[allow(non_snake_case)]
unsafe extern "C" {
    fn FSEventStreamCreate(
        allocator: *const c_void,
        callback: extern "C" fn(
            *mut c_void,
            *mut c_void,
            usize,
            *const *const c_char,
            *const u32,
            *const u64,
        ),
        context: *mut StreamContext,
        paths: *const c_void,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> *mut c_void;
    fn FSEventStreamSetDispatchQueue(stream: *mut c_void, queue: *mut c_void);
    fn FSEventStreamStart(stream: *mut c_void) -> u8;
    fn FSEventStreamFlushSync(stream: *mut c_void);
    fn FSEventStreamGetLatestEventId(stream: *mut c_void) -> u64;
    fn FSEventStreamStop(stream: *mut c_void);
    fn FSEventStreamInvalidate(stream: *mut c_void);
    fn FSEventStreamRelease(stream: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
#[allow(non_snake_case, non_upper_case_globals)]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        value: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFArrayCreateMutable(
        allocator: *const c_void,
        capacity: isize,
        callbacks: *const c_void,
    ) -> *mut c_void;
    fn CFArrayAppendValue(array: *mut c_void, value: *const c_void);
    fn CFRelease(value: *const c_void);
    static kCFTypeArrayCallBacks: c_void;
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *mut c_void) -> *mut c_void;
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(object: *mut c_void);
}

struct OwnedCF(*const c_void);
impl Drop for OwnedCF {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn unavailable(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("Session display change coverage is unavailable: {error}")
}

extern "C" fn deliver(
    _stream: *mut c_void,
    info: *mut c_void,
    count: usize,
    paths: *const *const c_char,
    flags: *const u32,
    ids: *const u64,
) {
    if count == 0 {
        return;
    }
    // SAFETY: Changes holds this allocation until the serial queue drains after invalidation.
    let state = unsafe { &*info.cast::<Mutex<State>>() };
    let mut state = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.restart.is_some() {
        return;
    }
    if count > 4096 {
        state.restart = Some(FeedRestart::CallbackLimit);
        state.delivered.notify_one();
        return;
    }
    if paths.is_null() || flags.is_null() || ids.is_null() {
        state.restart = Some(FeedRestart::InvalidCallback);
        state.delivered.notify_one();
        return;
    }
    let before = state.events.len();
    // SAFETY: without UseCFTypes the callback borrows three arrays of count elements.
    let paths = unsafe { std::slice::from_raw_parts(paths, count) };
    let flags = unsafe { std::slice::from_raw_parts(flags, count) };
    let ids = unsafe { std::slice::from_raw_parts(ids, count) };
    for ((path, flags), id) in paths.iter().zip(flags).zip(ids) {
        if path.is_null() {
            state.restart = Some(FeedRestart::InvalidCallback);
            break;
        }
        let path = unsafe { CStr::from_ptr(*path) };
        let bytes = path.to_bytes();
        if bytes.len() > PATH_BYTES {
            state.restart = Some(FeedRestart::InvalidCallback);
            break;
        }
        let path = Path::new(OsStr::from_bytes(bytes));
        if auxiliary(&state.root, path, *flags) {
            continue;
        }
        if !state.push(RawEvent {
            id: *id,
            path: path.to_owned(),
            flags: *flags,
        }) {
            break;
        }
    }
    // Ignored database traffic need not wake the worker. A restart
    // always does, even when the rejected callback queued nothing.
    if state.restart.is_some() || state.events.len() != before {
        state.delivered.notify_one();
    }
}

pub(in crate::state::listing_metadata) struct Changes {
    stream: *mut c_void,
    queue: *mut c_void,
    started: bool,
    state: Arc<Mutex<State>>,
    root: PathBuf,
    namespaces: BTreeSet<PathBuf>,
    existing_namespaces: BTreeMap<PathBuf, Directory>,
    marker: PathBuf,
    pending: BTreeSet<PathBuf>,
    after: u64,
    barrier_started: Option<Instant>,
    barrier_dirs: Option<String>,
    dirty: bool,
}

impl Changes {
    // Allow tests that require a particular staging interleaving to
    // observe the real marker even on a busy host.
    #[cfg(test)]
    pub const TEST_DELIVERY: Duration = DELIVERY_TIMEOUT;

    pub fn new(root: &Path) -> anyhow::Result<Option<Self>> {
        let mut namespaces = BTreeSet::new();
        namespaces.insert(root.to_path_buf());
        for folder in storage::BINDING_DIRS
            .into_iter()
            .chain(["renames", "name_routes", "labels"])
        {
            let mut path = root.to_path_buf();
            for part in Path::new(folder).components() {
                path.push(part);
                namespaces.insert(path.clone());
            }
        }
        anyhow::ensure!(
            namespaces.len() <= 16,
            "Display watch namespace exceeds its bound"
        );
        let mut existing = Vec::new();
        let mut existing_namespaces = BTreeMap::new();
        for path in &namespaces {
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(unavailable(error)),
                Ok(metadata) => anyhow::ensure!(
                    metadata.is_dir() && !metadata.file_type().is_symlink(),
                    "Unverified display watch namespace"
                ),
            }
            existing_namespaces.insert(path.clone(), checked(Directory::open(path))?);
            existing.push(CString::new(path.as_os_str().as_bytes())?);
        }
        let array =
            OwnedCF(unsafe { CFArrayCreateMutable(std::ptr::null(), 0, &kCFTypeArrayCallBacks) });
        if array.0.is_null() {
            return Err(unavailable("cannot allocate the native path array"));
        }
        for path in existing {
            let value = OwnedCF(unsafe {
                CFStringCreateWithCString(std::ptr::null(), path.as_ptr(), 0x08000100)
            });
            if value.0.is_null() {
                return Err(unavailable("cannot allocate a native watch path"));
            }
            unsafe { CFArrayAppendValue(array.0.cast_mut(), value.0) };
        }
        let state = Arc::new(Mutex::new(State {
            root: root.into(),
            ..State::default()
        }));
        let mut context = StreamContext {
            version: 0,
            info: Arc::as_ptr(&state).cast_mut().cast(),
            retain: std::ptr::null_mut(),
            release: std::ptr::null_mut(),
            copy_description: std::ptr::null_mut(),
        };
        let stream = unsafe {
            FSEventStreamCreate(
                std::ptr::null(),
                deliver,
                &mut context,
                array.0,
                u64::MAX,
                0.005,
                CREATE_FILE_EVENTS | CREATE_WATCH_ROOT | CREATE_NO_DEFER,
            )
        };
        if stream.is_null() {
            return Err(unavailable("cannot create the native directory stream"));
        }
        let queue = unsafe {
            dispatch_queue_create(c"zerus.listing.qualify".as_ptr(), std::ptr::null_mut())
        };
        if queue.is_null() {
            unsafe { FSEventStreamRelease(stream) };
            return Err(unavailable("cannot create the native callback queue"));
        }
        unsafe { FSEventStreamSetDispatchQueue(stream, queue) };
        let marker = root.join("listing-metadata").join(Directory::LISTING_BARRIER);
        let mut changes = Self {
            stream,
            queue,
            started: false,
            state,
            root: root.to_path_buf(),
            namespaces,
            existing_namespaces,
            marker,
            pending: BTreeSet::new(),
            after: 0,
            barrier_started: None,
            barrier_dirs: None,
            dirty: true,
        };
        if unsafe { FSEventStreamStart(stream) } == 0 {
            return Err(unavailable("cannot start the native directory stream"));
        }
        changes.started = true;
        Ok(Some(changes))
    }

    // A scheduling hint only. Even a single queued event must reach drain,
    // including controls and loss flags that have no binding key.
    pub fn quiet(&self) -> bool {
        !self.dirty && self.barrier_started.is_none() && self.pending.is_empty()
            && self.state.lock().is_ok_and(|state| state.restart.is_none() && state.events.is_empty())
    }

    /// Let consecutive hooks settle without contending for their writer
    /// gate. This is only a wakeup hint. Leave every event for drain.
    pub fn wait_for_activity(&self) {
        self.wait_for_bindings(Duration::from_millis(200), None, false);
    }

    // A receipt isn't a binding. Don't debounce any concurrent feed work.
    pub fn receipt_wait_interrupted(&self, timeout: Duration) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let delivered = Arc::clone(&state.delivered);
        let (state, _) = delivered.wait_timeout_while(state, timeout, |s| {
            s.restart.is_none() && s.events.is_empty()
        }).unwrap_or_else(|e| e.into_inner());
        state.restart.is_some() || !state.events.is_empty()
    }

    // Called after committing the scan cursor and releasing the writer.
    // Only the next bounded drain may consume an event or establish a cut.
    pub fn wait_for_scan_delivery(&self) {
        let Some(started) = self.barrier_started else { return };
        if !self.pending.contains(&self.marker) {
            return;
        }
        let remaining = DELIVERY_TIMEOUT.saturating_sub(started.elapsed());
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let delivered = Arc::clone(&state.delivered);
        drop(delivered.wait_timeout_while(state, remaining.min(SCAN_POLL), |s| {
            s.restart.is_none() && s.events.is_empty()
        }));
    }

    pub fn finish_burst(&self, stage_timeout: bool) {
        // The worker has already seen several distinct bindings.
        // Use the ordinary quiet interval immediately and stop within
        // one idle poll even if more writes keep arriving.
        self.wait_for_bindings(QUIET, Some(Instant::now() + Duration::from_millis(200)), stage_timeout);
    }

    // Keep an outstanding marker's original deadline. A page may also
    // have consumed its marker before the worker rechecked the files.
    pub fn wait_for_rechecked_page(&mut self, idle: Option<&IdlePublication>) -> anyhow::Result<()> {
        if self.barrier_started.is_none() {
            self.start_barrier()?;
        }
        self.wait_for_membership_marker(idle);
        Ok(())
    }

    // A heartbeat can touch the binding directory while every binding is
    // unchanged. Let the original marker catch up outside the writer gate.
    // Reserve one poll for the single redrain. Only drain proves delivery.
    pub fn wait_for_membership_marker(&self, idle: Option<&IdlePublication>) {
        let Some(started) = self.barrier_started else { return };
        if !self.pending.contains(&self.marker) {
            return;
        }
        // A large roster can itself take longer to check than the Watch
        // idle interval. Give the original marker the same absolute deadline
        // as a scan, even then. No poll restarts that clock.
        let stop = started + DELIVERY_TIMEOUT - Duration::from_millis(200);
        let poll = SCAN_POLL;
        let mut until = started + poll;
        let mut checked = 0;
        loop {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let delivered = Arc::clone(&state.delivered);
            let remaining = until.saturating_duration_since(Instant::now());
            let (state, result) = delivered.wait_timeout_while(state, remaining, |s| {
                if s.restart.is_some() || s.events.len() >= WAKE_EVENTS {
                    return false;
                }
                for event in s.events.range(checked..) {
                    if event.flags & EVENT_LOSS != 0 || self.restart_reason(event).is_some()
                        || (event.path == self.marker && event.id > self.after)
                        || Key::at(&self.root, &event.path).is_some()
                    {
                        return false;
                    }
                }
                checked = s.events.len();
                true
            }).unwrap_or_else(|e| e.into_inner());
            drop(state);
            if !result.timed_out() || Instant::now() >= stop {
                return;
            }
            // A writer can beat its FSEvents callback. Poll the same
            // bounded publication inputs as the idle worker without
            // holding the queue mutex or consuming any queued event.
            let Some(initial) = idle else { return };
            if !IdlePublication::observe(&self.root, Instant::now())
                .is_some_and(|now| now.same_inputs(initial))
            {
                return;
            }
            until = stop.min(Instant::now() + poll);
        }
    }

    fn wait_for_bindings(&self, first: Duration, stop: Option<Instant>, stage_timeout: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let delivered = Arc::clone(&state.delivered);
        let mut until = Instant::now() + first;
        if let Some(deadline) = stop {
            until = until.min(deadline);
        }
        let mut wait = stop.map_or(BindingWait::Idle, BindingWait::Fixed);
        let mut wake_on_marker = stage_timeout && self.pending.contains(&self.marker);
        let mut checked = 0;
        loop {
            if state.restart.is_some() || state.events.len() >= WAKE_EVENTS {
                return;
            }
            let now = Instant::now();
            let mut saw_marker = false;
            for event in state.events.range(checked..) {
                if event.flags & EVENT_LOSS != 0 || self.restart_reason(event).is_some() {
                    return;
                }
                if let Some(key) = Key::at(&self.root, &event.path) {
                    wake_on_marker = false;
                    until = wait.observe(key, now);
                } else if wake_on_marker && event.path == self.marker && event.id > self.after {
                    saw_marker = true;
                }
            }
            // The marker can arrive twice, alongside our own certificate
            // writes. Only a binding needs another quiet interval. Leave
            // all events in the queue for the actual delivery check.
            if wake_on_marker && saw_marker {
                return;
            }
            checked = state.events.len();
            if now >= until {
                return;
            }
            (state, _) = delivered.wait_timeout(state, until - now)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    fn start_barrier(&mut self) -> anyhow::Result<()> {
        unsafe { FSEventStreamFlushSync(self.stream) };
        let latest = unsafe { FSEventStreamGetLatestEventId(self.stream) };
        self.after = if latest == u64::MAX { 0 } else { latest };
        #[cfg(test)]
        eprintln!("native listing barrier sampled after={}", self.after);
        self.pending.clear();
        // FSEvents orders this entire stream. A fence in the private
        // index directory leaves every source membership stamp untouched.
        for directory in self.existing_namespaces.values() {
            checked(directory.verify_listing())?;
        }
        let root = &self.existing_namespaces[&self.root];
        let index = checked(root.ensure_listing_metadata_child("listing-metadata"))?;
        // A callback through this marker cannot cover a directory change
        // that happened after we sent it, even if the queue is now empty.
        self.barrier_dirs = Some(repair::directory_stamps(root, true)?);
        checked(index.signal_listing_barrier())?;
        checked(index.verify_listing())?;
        self.pending.insert(self.marker.clone());
        self.barrier_started = Some(Instant::now());
        Ok(())
    }

    /// A clone or census must not adopt a newer directory witness while
    /// a binding from that directory is still on its way. Ask the next
    /// bounded drain for a new marker and leave this scan unpublished.
    pub fn covers_directories(&mut self, dirs: &str) -> bool {
        if self.barrier_started.is_none() && self.barrier_dirs.as_deref() != Some(dirs) {
            self.dirty = true;
        }
        !self.dirty && self.barrier_started.is_none()
    }

    /// Deliver through a fresh sentinel before relying on an empty
    /// queue. Flush alone does not establish a cut. The ordinary drain
    /// must still observe the matching marker and reject loss or restart.
    pub fn point_barrier(&mut self, limit: usize, until: Instant) -> anyhow::Result<Batch> {
        if self.barrier_started.is_none() {
            self.start_barrier()?;
        }
        unsafe { FSEventStreamFlushSync(self.stream) };
        // Flush can return before the sentinel reaches this stream.
        // Wait only inside the remaining proof budget. A timeout is
        // never evidence of delivery. Only drain may set caught_up.
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let delivered = Arc::clone(&state.delivered);
        let after = self.after;
        let marker = &self.marker;
        let remaining = until.saturating_duration_since(Instant::now());
        drop(delivered.wait_timeout_while(state, remaining, |state| {
            state.restart.is_none()
                && state.events.len() < limit
                && !state
                    .events
                    .iter()
                    .any(|e| e.id > after && e.path == *marker)
        }));
        self.drain(limit)
    }

    fn restart_reason(&self, event: &RawEvent) -> Option<FeedRestart> {
        let control = event.path.strip_prefix(&self.root).is_ok_and(|relative| {
            ["renames", "name_routes", "labels"]
                .iter()
                .any(|path| relative.starts_with(path))
        });
        let existing_creation = event.flags & EVENT_CREATED != 0
            && event.flags & (EVENT_REMOVED | EVENT_RENAMED) == 0
            && self.existing_namespaces.contains_key(&event.path);
        if control {
            return Some(FeedRestart::Control);
        }
        (event.flags & EVENT_IS_DIR != 0
            && event.flags & (EVENT_CREATED | EVENT_REMOVED | EVENT_RENAMED) != 0
            && self.namespaces.contains(&event.path)
            && !existing_creation)
            .then_some(FeedRestart::Namespace)
    }

    pub fn drain(&mut self, limit: usize) -> anyhow::Result<Batch> {
        let mut batch = Batch::default();
        let mut keys = BTreeSet::new();
        while batch.entries < limit {
            let event = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(reason) = state.restart {
                    #[cfg(test)]
                    eprintln!(
                        "native listing feed restart with {} queued events",
                        state.events.len()
                    );
                    batch.restart_for(reason);
                    break;
                }
                let Some(event) = state.pop() else {
                    break;
                };
                event
            };
            #[cfg(test)]
            eprintln!(
                "native listing event: id={} flags={:#x} path={}",
                event.id,
                event.flags,
                event.path.display()
            );
            batch.entries += 1;
            if event.flags & EVENT_LOSS != 0 {
                batch.restart_for(loss_reason(event.flags));
                break;
            }
            if self.marker == event.path {
                if event.id > self.after {
                    self.pending.remove(&event.path);
                }
                #[cfg(test)]
                eprintln!(
                    "native listing barrier sentinel id={} after={} pending={}",
                    event.id,
                    self.after,
                    self.pending.len()
                );
                continue;
            }
            if let Some(reason) = self.restart_reason(&event) {
                batch.rename = event.path.starts_with(self.root.join("renames"));
                batch.restart_for(reason);
                break;
            }
            if let Some(key) = Key::at(&self.root, &event.path) {
                self.dirty = true;
                keys.insert(key.0);
            }
        }
        batch.keys = keys.into_iter().map(Key).collect();
        if batch.restart {
            return Ok(batch);
        }
        let queue_empty = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(reason) = state.restart {
                batch.restart_for(reason);
                return Ok(batch);
            }
            state.events.is_empty()
        };
        if let Some(started) = self.barrier_started {
            if self.pending.is_empty() && queue_empty {
                self.barrier_started = None;
                self.dirty = false;
                batch.caught_up = true;
            } else if started.elapsed() > DELIVERY_TIMEOUT {
                return Err(unavailable("the native delivery barrier timed out"));
            }
        } else if self.dirty && queue_empty {
            self.start_barrier()?;
        } else if !self.dirty && queue_empty {
            batch.caught_up = true;
        }
        Ok(batch)
    }

    #[cfg(test)]
    fn inject(&self, flags: u32) {
        self.inject_at(&self.root, flags);
    }

    #[cfg(test)]
    pub(in crate::state::listing_metadata) fn inject_at(&self, path: &Path, flags: u32) {
        self.injector(path, flags)();
    }

    #[cfg(test)]
    pub(in crate::state::listing_metadata) fn injector(
        &self, path: &Path, flags: u32,
    ) -> impl FnOnce() + Send + 'static {
        let queue = Arc::clone(&self.state);
        let path = path.to_owned();
        move || {
            let mut state = queue.lock().unwrap();
            state.push(RawEvent { id: 0, path, flags });
        }
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        extern "C" fn drained(_: *mut c_void) {}
        // SAFETY: this object is never dropped on its own callback queue. Invalidation
        // prevents further scheduling. Finish any in-flight delivery before releasing
        // the stream or the context pointer it borrows, including failed starts.
        unsafe {
            if self.started {
                FSEventStreamStop(self.stream);
            }
            FSEventStreamInvalidate(self.stream);
            dispatch_sync_f(self.queue, std::ptr::null_mut(), drained);
            FSEventStreamRelease(self.stream);
            dispatch_release(self.queue);
        }
    }
}

#[cfg(test)]
mod tests;
