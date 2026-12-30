//! One explicit, finite invocation owns the report. The worker lease is held
//! across pages, the control lock only during status and checkpoint changes.
//! Neither lock is a session lock. A lost lease never triggers another run.
use super::*;
use crate::platform::FileLock;
use crate::state::repositories::directory::Directory;
use fs2::FileExt;
use uuid::Uuid;

mod view;

const FOLDER: &str = "activity-summary-v1";
const FILE: &str = "current.json";
const PACKAGE_FILE: &str = "package.json";
const PACKAGE_LEASE: &str = "package.lock";
const DESKTOP_SLOTS: u8 = 16;
const CAPACITY: u64 = 4096;
const MAX_PAGES: u32 = 64;
const BUDGET: Duration = Duration::from_secs(5);
const BAD: &str = "Invalid Activity summary job request";
const STORE: &str = "Cannot verify the private Activity summary job";
const BUSY: &str = "Activity summary job is busy";
const STALE: &str = "Activity summary job changed. Inspect the current job";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    schema: u32,
    name: Option<String>,
    session_id: Option<String>,
    // Legacy callers may send null. A pinned desktop view must omit
    // both fields entirely so it cannot also select a CLI job or budget.
    #[serde(default, deserialize_with = "present_value")]
    job_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "present_value")]
    max_pages: Option<Option<u32>>,
    #[serde(default, deserialize_with = "view::parse")]
    view: Option<view::View>,
    #[serde(default, rename = "package_json", deserialize_with = "parse_package")]
    package: Option<Projection>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    Requested,
    Budget,
    Busy,
    Interrupted,
    SourceUnavailable,
    SourceChanged,
    RetentionGap,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(
    tag = "status",
    content = "reason",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Phase {
    Running,
    Pausing,
    Paused(Reason),
    Invalid(Reason),
    Complete,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    schema: u32,
    job_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt: Option<Uuid>,
    selection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package_digest: Option<String>,
    phase: Phase,
    pages: u64,
    totals: Counts,
    checkpoint: Option<Checkpoint>,
}

impl Job {
    fn output(&self, package: Option<&Projection>) -> Value {
        let mut reply = self.totals.output(self.package_digest.as_deref(), package);
        reply["job_id"] = json!(self.job_id);
        reply["pages"] = json!(self.pages);
        let phase = json!(self.phase);
        reply["status"] = phase["status"].clone();
        reply["reason"] = phase["reason"].clone();
        reply
    }

    fn valid(&self) -> bool {
        let c = &self.totals;
        let sum = c
            .by_kind
            .values()
            .chain([&c.malformed, &c.oversized, &c.excluded])
            .try_fold(0_u64, |total, n| total.checked_add(*n));
        let valid_schema = match (self.schema, &self.package_digest) {
            (1, None) => c.excluded == 0 && self.attempt.is_none(),
            (2, Some(digest)) => {
                digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
            }
            _ => false,
        };
        valid_schema
            && self.selection.len() == 64
            && self.selection.bytes().all(|b| b.is_ascii_hexdigit())
            && sum == Some(c.rows)
            && c.rows <= i64::MAX as u64
            && c.rows <= self.pages.saturating_mul(MAX_ROWS as u64)
            && match self.phase {
                Phase::Invalid(_) => self.pages == 0 && c.rows == 0 && self.checkpoint.is_none(),
                Phase::Complete => self.pages > 0 && self.checkpoint.is_none(),
                _ => {
                    self.pages > 0
                        && self.pages <= c.rows
                        && self.checkpoint.as_ref().is_some_and(|p| {
                            p.after >= c.rows as i64
                                && p.after < p.next
                                && p.next <= p.through
                                && p.stamp.len() == 64
                        })
                }
            }
    }

    fn advance(&mut self, page: Counts, next: Option<Checkpoint>, last: bool) {
        // Journal positions are positive i64s and a verified prefix has at
        // most one event per position. u64 leaves room for another full page.
        self.pages += 1;
        self.totals.merge(page);
        self.phase = if next.is_none() {
            Phase::Complete
        } else if last {
            Phase::Paused(Reason::Budget)
        } else {
            Phase::Running
        };
        self.checkpoint = next;
    }

    fn interrupted(&mut self, error: &str) {
        self.phase = match error {
            PAUSED => Phase::Paused(Reason::Busy),
            CHANGED | GAP => {
                self.checkpoint = None;
                self.totals = Counts::default();
                self.pages = 0;
                Phase::Invalid(if error == GAP {
                    Reason::RetentionGap
                } else {
                    Reason::SourceChanged
                })
            }
            _ => Phase::Paused(Reason::SourceUnavailable),
        };
    }
}

// The owner, never the caller, chooses a numbered file under control.lock.
// Both legacy CLI files and all desktop slots share a single worker budget.
struct Store {
    directory: Directory,
    schema: u32,
    slot: Option<u8>,
}

impl Store {
    fn open(create: bool, schema: u32) -> Result<Self> {
        let state = Directory::open(&crate::platform::canonical(root()).map_err(|_| STORE)?)
            .map_err(|_| STORE)?;
        #[cfg(unix)]
        if !state.owner_controls_entries().map_err(|_| STORE)? {
            return Err(STORE.into());
        }
        let directory = if create {
            state.ensure_child(FOLDER)
        } else {
            state.child(FOLDER)
        }
        .map_err(|_| STORE)?;
        if !directory.private().map_err(|_| STORE)? {
            return Err(STORE.into());
        }
        Ok(Self {
            directory,
            schema,
            slot: None,
        })
    }

    fn file(&self) -> String {
        match self.slot {
            Some(slot) => format!("report-{slot}.json"),
            None if self.schema == 2 => PACKAGE_FILE.into(),
            None => FILE.into(),
        }
    }

    // At most 16 private 4 KiB records plus the legacy file. Preserve an
    // original pinned report in place, but never offer an unrelated legacy
    // file for replacement. No timestamps, directory listings or job IDs
    // supplied by the renderer determine which report it may resume.
    fn select_report(&mut self, request: &Request) -> Result<Option<Job>> {
        let mut free = None;
        let mut replacement = (u8::MAX, 0);
        for slot in 0..DESKTOP_SLOTS {
            self.slot = Some(slot);
            match self.load()? {
                Some(job) if view::owns(request, &job) => return Ok(Some(job)),
                None => {
                    free.get_or_insert(slot);
                }
                Some(job) => {
                    // Prefer a settled copy when all slots are in use. The
                    // normal "other" review token and explicit replacement
                    // still apply. A live worker is never displaced.
                    let priority = match job.phase {
                        Phase::Invalid(_) | Phase::Complete => 0,
                        Phase::Paused(_) => 1,
                        _ => 2,
                    };
                    replacement = replacement.min((priority, slot));
                }
            }
        }
        self.slot = None;
        if let Some(job) = self.load()?.filter(|job| view::owns(request, job)) {
            return Ok(Some(job));
        }
        if let Some(slot) = free {
            self.slot = Some(slot);
            return Ok(None);
        }
        self.slot = Some(replacement.1);
        self.load()
    }

    // An interrupted record must not look live while an unrelated worker
    // is advancing a different slot. Only inspect this bounded set when
    // worker.lock is busy and the saved record still says it is running.
    fn running(&self) -> Result<bool> {
        let held = |name: &str| -> Result<bool> {
            Ok(exists(&root().join(FOLDER).join(name))? && self.lock(name)?.is_none())
        };
        if !held(PACKAGE_LEASE)? {
            return Ok(self.schema == 1);
        }
        if self.schema != 2 {
            return Ok(false);
        }
        if let Some(slot) = self.slot {
            return held(&format!("report-{slot}.lock"));
        }
        for slot in 0..DESKTOP_SLOTS {
            if held(&format!("report-{slot}.lock"))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn lock(&self, name: &str) -> Result<Option<FileLock>> {
        let file = self.directory.open_private_lock(name).map_err(|_| STORE)?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(FileLock::held(file))),
            Err(e) if crate::platform::lock_contended(&e) => Ok(None),
            Err(_) => Err(STORE.into()),
        }
    }

    fn control(&self) -> Result<FileLock> {
        let end = Instant::now() + Duration::from_millis(50);
        loop {
            if let Some(lock) = self.lock("control.lock")? {
                return Ok(lock);
            }
            if Instant::now() >= end {
                return Err(BUSY.into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn load(&self) -> Result<Option<Job>> {
        let Some(file) = self
            .directory
            .read_private_optional(&self.file())
            .map_err(|_| STORE)?
        else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(CAPACITY + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| STORE)?;
        if bytes.len() as u64 > CAPACITY {
            return Err(STORE.into());
        }
        let job: Job = serde_json::from_slice(&bytes).map_err(|_| STORE)?;
        if job.schema != self.schema || !job.valid() {
            return Err(STORE.into());
        }
        Ok(Some(job))
    }

    fn save(&self, job: &Job) -> Result<()> {
        let bytes = serde_json::to_vec(job).map_err(|_| STORE)?;
        if bytes.len() as u64 > CAPACITY
            || job.schema != self.schema
            || !job.valid()
            || !self.directory.private().map_err(|_| STORE)?
        {
            return Err(STORE.into());
        }
        self.directory
            .replace_file(&self.file(), &bytes)
            .map_err(|_| STORE.into())
    }

    // Only the lease holder may advance the checkpoint. A pause can arrive
    // during the yield or the database read. Discard any work since the last
    // durable checkpoint in either case.
    fn paused(&self, job: &mut Job) -> Result<bool> {
        let current = self.load()?.ok_or(STALE)?;
        if current.job_id != job.job_id
            || current.attempt != job.attempt
            || current.pages != job.pages
        {
            return Err(STALE.into());
        }
        match current.phase {
            Phase::Running => Ok(false),
            Phase::Pausing => {
                job.phase = Phase::Paused(Reason::Requested);
                job.attempt = None;
                self.save(job)?;
                Ok(true)
            }
            _ => Err(STALE.into()),
        }
    }
}

fn idle(schema: u32) -> Value {
    json!({"schema":schema,"scope":"retained_activity","status":"idle"})
}

fn parse(bytes: &[u8]) -> Result<Input> {
    local_sessions()?;
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return Err(BAD.into());
    }
    serde_json::from_slice(bytes).map_err(|_| BAD.into())
}

pub(crate) fn activity_summary_job(verb: &str, bytes: &[u8]) -> crate::cli::Result<Value> {
    let input = parse(bytes).map_err(|e| crate::cli::Error::new(1, e))?;
    let desktop = input.view.is_some();
    execute(verb, input).map_err(|e| {
        let code = match e.as_str() {
            BUSY | PAUSED if desktop => 75,
            STALE | CHANGED if desktop => 76,
            _ => 1,
        };
        crate::cli::Error::new(code, e)
    })
}

fn execute(verb: &str, input: Input) -> Result<Value> {
    let limit = input.max_pages.flatten().unwrap_or(32);
    let job_id = input.job_id.flatten();
    let control_only =
        input.name.is_none() && input.session_id.is_none() && input.max_pages.flatten().is_none();
    let view = input.view;
    let valid = if let Some(view) = &view {
        view.valid(verb)
            && input.schema == 2
            && input.name.is_some()
            && input.session_id.is_some()
            && input.job_id.is_none()
            && input.max_pages.is_none()
            && input.package.is_some()
    } else {
        match verb {
            "inspect" => control_only && job_id.is_none(),
            "pause" => control_only && job_id.is_some(),
            "start" => input.name.is_some(),
            "resume" => input.name.is_some() && job_id.is_some(),
            _ => false,
        }
    };
    if !valid
        || !(1..=2).contains(&input.schema)
        || !(1..=MAX_PAGES).contains(&limit)
        || (input.package.is_some() && (input.schema == 1 || (verb == "pause" && view.is_none())))
    {
        return Err(BAD.into());
    }
    let request = Request {
        schema: input.schema,
        name: input.name.unwrap_or_default(),
        session_id: input.session_id,
        run_id: view.as_ref().map(|v| v.run_id.clone()),
        conversation_id: view.as_ref().map(|v| v.conversation_id.clone()),
        max_pages: None,
        checkpoint: None,
        package: input.package,
    };
    if !control_only {
        validate(&request)?;
    }
    if verb == "inspect" && !exists(&root().join(FOLDER))? {
        return if view.is_some() {
            view::output(&request, None)
        } else {
            Ok(idle(input.schema))
        };
    }
    if view.is_some() {
        binding(&request)?;
    }
    let mut store = Store::open(verb == "start", input.schema)?;
    let control = store.control()?;
    let owner = store.lock("worker.lock")?;
    let mut current = if view.as_ref().is_some_and(|v| v.independent) {
        store.select_report(&request)?
    } else {
        store.load()?
    };
    let package = request.package.as_ref();
    let digest = package.map(Projection::digest);
    if let Some(job) = current.as_mut() {
        if view.is_none()
            && verb != "start"
            && digest.is_some()
            && job.package_digest.as_deref() != digest
        {
            return Err(STALE.into());
        }
        if matches!(job.phase, Phase::Running | Phase::Pausing) {
            let running = owner.is_none() && store.running()?;
            if !running {
                job.phase = Phase::Paused(Reason::Interrupted);
                job.attempt = None;
            }
        }
    }
    if let Some(view) = &view {
        if let Some(expected) = &view.expected {
            view::admit(verb, &request, expected, current.as_ref())?;
        } else {
            // A status probe must release its liveness lock before another
            // caller enters the critical section, including during rebinding.
            drop(owner);
            drop(control);
            return view::output(&request, current.as_ref());
        }
    }
    if verb == "inspect" {
        return Ok(current
            .as_ref()
            .map_or_else(|| idle(input.schema), |job| job.output(package)));
    }
    if job_id.is_some() && job_id != current.as_ref().map(|j| j.job_id) {
        return Err(STALE.into());
    }
    if verb == "pause" {
        let mut job = current.ok_or(STALE)?;
        if matches!(job.phase, Phase::Running) {
            job.phase = Phase::Pausing;
            store.save(&job)?;
        }
        drop(owner);
        drop(control);
        return if view.is_some() {
            view::output(&request, Some(&job))
        } else {
            Ok(job.output(None))
        };
    }

    let worker = owner.ok_or(BUSY)?;
    let package_worker = if input.schema == 2 {
        Some(store.lock(PACKAGE_LEASE)?.ok_or(BUSY)?)
    } else {
        None
    };
    let slot_worker = match store.slot {
        Some(slot) => Some(store.lock(&format!("report-{slot}.lock"))?.ok_or(BUSY)?),
        None => None,
    };
    let selection = view::selection(&request);
    let attempt = view.is_some().then(Uuid::new_v4);
    let job = if verb == "resume" {
        let mut job = current.ok_or(STALE)?;
        if job.selection != selection || !matches!(job.phase, Phase::Paused(_)) {
            return Err(STALE.into());
        }
        job.phase = Phase::Running;
        job.attempt = attempt;
        store.save(&job)?;
        job
    } else {
        if let Some(old) = current.filter(|j| matches!(j.phase, Phase::Paused(_))) {
            if view.is_none() && job_id.is_none() {
                return Err("Supply the paused job_id to replace its saved counts".into());
            }
            store.save(&old)?;
        }
        Job {
            schema: input.schema,
            job_id: Uuid::new_v4(),
            attempt,
            selection,
            package_digest: digest.map(str::to_owned),
            phase: Phase::Running,
            pages: 0,
            totals: Counts::default(),
            checkpoint: None,
        }
    };
    drop(control);
    let mut request = request;
    let job = run(&store, &mut request, job, limit)?;
    drop(slot_worker);
    drop(package_worker);
    drop(worker);
    if view.is_some() {
        view::output(&request, Some(&job))
    } else {
        Ok(job.output(request.package.as_ref()))
    }
}

fn run(store: &Store, request: &mut Request, mut job: Job, limit: u32) -> Result<Job> {
    let until = Instant::now() + BUDGET;
    for index in 1..=limit {
        if index > 1 {
            std::thread::sleep(YIELD);
            let _guard = store.control()?;
            if store.paused(&mut job)? {
                break;
            }
            if Instant::now() >= until {
                job.phase = Phase::Paused(Reason::Budget);
                job.attempt = None;
                store.save(&job)?;
                break;
            }
        }
        request.checkpoint = job.checkpoint.take();
        let page = read_page(request, until.min(Instant::now() + WINDOW));
        job.checkpoint = request.checkpoint.take();
        let _guard = store.control()?;
        if job.pages > 0 && store.paused(&mut job)? {
            break;
        }
        match page {
            Ok((counts, next)) => {
                job.advance(counts, next, index == limit || Instant::now() >= until)
            }
            // Don't replace a previous report until a verified page exists.
            Err(error) if job.pages == 0 => return Err(error),
            Err(error) => job.interrupted(&error),
        }
        // Keep settled reports compatible with the original on-disk schema.
        if !matches!(job.phase, Phase::Running) {
            job.attempt = None;
        }
        store.save(&job)?;
        if !matches!(job.phase, Phase::Running) {
            break;
        }
    }
    Ok(job)
}
