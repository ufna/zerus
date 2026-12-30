//! Pinned identity facts for one local launch. A label is only a route.
//! A matching launch or run identifies the record.
use super::unix::*;
use super::{LaunchObservation, LaunchRecord};
use std::{path::Path, time::Instant};

/// Configuration may name the state directory through an ancestor alias
/// (notably macOS /var). Resolve only that trusted root before the existing
/// bounded, pinned no-follow walk. No descendant or record leaf is resolved.
pub(super) fn configured_root(state: &Path, deadline: Instant) -> Checked<PathBuf> {
    valid_path(state)?;
    if Instant::now() >= deadline {
        return Err(Fault);
    }
    let root = match crate::platform::canonical(state) {
        Ok(root) => root,
        // Preserve the existing bounded absence checks for a missing root.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => state.to_owned(),
        Err(_) => return Err(Fault),
    };
    valid_path(&root)?;
    if Instant::now() >= deadline {
        return Err(Fault);
    }
    Ok(root)
}

pub(super) struct Reads<'a> {
    counts: &'a mut Counts,
    bytes: ByteBudget,
    files: Vec<(Root, String, Option<Image>)>,
    absent: Vec<PathBuf>,
}
impl<'a> Reads<'a> {
    pub(super) fn new(counts: &'a mut Counts) -> Self {
        Self {
            counts,
            bytes: ByteBudget::new(),
            files: vec![],
            absent: vec![],
        }
    }
    pub(super) fn read(&mut self, path: &Path, cap: usize) -> Checked<Option<Value>> {
        valid_path(path)?;
        let parent = path.parent().ok_or(Fault)?;
        if path_stamp(parent, self.counts)?.is_none() {
            self.absent.push(parent.into());
            return Ok(None);
        }
        let root = Root::pin(parent, self.counts)?;
        let leaf = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Fault)?
            .to_owned();
        let image = capture(&root, &leaf, cap, &mut self.bytes, self.counts)?;
        let value = image.as_ref().map(json).transpose()?;
        self.files.push((root, leaf, image));
        Ok(value)
    }
    pub(super) fn finish(&mut self) -> Checked<()> {
        let mut bytes = ByteBudget::new();
        for (root, leaf, image) in &self.files {
            recheck(root, leaf, image.as_ref(), &mut bytes, self.counts)?;
            root.finish(self.counts)?;
        }
        for path in &self.absent {
            if path_stamp(path, self.counts)?.is_some() {
                return Err(Fault);
            }
        }
        Ok(())
    }
    pub(super) fn label(&mut self, state: &Path, label: &str) -> Checked<Option<Value>> {
        if !name(label) {
            return Err(Fault);
        }
        let leaf = format!("{:x}.json", Sha256::digest(label.as_bytes()));
        if let Some(agent @ ("dsh" | "opencode")) = label.split('/').next() {
            return self.read(&state.join(agent).join("bindings").join(&leaf), RAW);
        }
        let route = self.read(&state.join("name_routes").join(&leaf), SMALL)?;
        let path = if route.is_some() {
            state.join("bindings").join(&leaf)
        } else {
            state.join(&leaf)
        };
        self.read(&path, RAW)
    }
    fn by_id(&mut self, state: &Path, id: &str, agent: &str) -> Checked<Option<Value>> {
        if !canonical(id) {
            return Err(Fault);
        }
        let folder = if matches!(agent, "dsh" | "opencode") {
            state.join(agent).join("sessions")
        } else {
            state.join("sessions")
        };
        if let Some(v) = self.read(&folder.join(format!("{id}.json")), RAW)? {
            if v["session_id"] != id || v["layout"] != "id" {
                return Err(Fault);
            }
            return Ok(Some(v));
        }
        let Some(index) = self.read(&state.join("ids").join(format!("{id}.json")), SMALL)? else {
            return Ok(None);
        };
        let value = self.label(state, text(&index, "name")?)?;
        if value.as_ref().is_some_and(|v| v["session_id"] != id) {
            return Err(Fault);
        }
        Ok(value)
    }
}
pub(super) fn mismatch(field: &str) -> LaunchObservation {
    LaunchObservation::Mismatch {
        field: field.into(),
    }
}

/// Every route must agree with the original allocation. A rename may
/// change the label but cannot change the provider or session.
fn record(value: &Value, start: &Start<'_>) -> Checked<LaunchObservation> {
    if text(value, "launch_id")? != start.launch_id {
        return Ok(mismatch("launch_id"));
    }
    if start.session_id.is_some_and(|id| value["session_id"] != id) {
        return Ok(mismatch("session_id"));
    }
    let record = launch_record(value)?;
    if record.agent != start.agent || record.name.split('/').next() != Some(start.agent) {
        return Ok(mismatch("agent"));
    }
    Ok(LaunchObservation::Record(record))
}

pub(super) fn launch_record(value: &Value) -> Checked<LaunchRecord> {
    if value["rename_shadow"] == true {
        return Err(Fault);
    }
    let get = |key: &str, max: usize| -> Checked<String> {
        let s = match value.get(key) {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s,
            _ => return Err(Fault),
        };
        if s.len() > max || s.chars().any(char::is_control) {
            return Err(Fault);
        }
        Ok(s.into())
    };
    let label = get("name", 512)?;
    if !name(&label) {
        return Err(Fault);
    }
    let agent = get("agent", 32)?;
    if !matches!(
        agent.as_str(),
        "claude" | "codex" | "kimi" | "dsh" | "opencode"
    ) {
        return Err(Fault);
    }
    let account = get("account_id", 256)?;
    Ok(LaunchRecord {
        launch_id: get("launch_id", 256)?,
        name: label,
        agent: agent.clone(),
        session_id: get("session_id", 256)?,
        run_id: get("run_id", 256)?,
        conversation_id: get("conversation_id", 2048)?,
        cwd: get("cwd", 4096)?,
        #[cfg(feature = "bundled-workflows")]
        provider: None,
        account: if account.is_empty() {
            format!("native-{agent}")
        } else {
            account
        },
    })
}
fn selected_launch(
    state: &Path,
    launch: &str,
    r: &mut Reads<'_>,
    initial: bool,
) -> Checked<LaunchObservation> {
    let start = r.read(
        &state.join("launches").join(format!("{launch}.json")),
        SMALL,
    )?;
    let end = r.read(
        &state.join("launches").join(format!("{launch}.end.json")),
        SMALL,
    )?;
    let original = start.as_ref().map(start_identity).transpose()?;
    if original.as_ref().is_some_and(|s| s.launch_id != launch) {
        return Ok(mismatch("launch_id"));
    }
    if let Some(end) = end {
        if end["launch_id"] != launch {
            return Ok(mismatch("launch_id"));
        }
        // The supervisor can exit before it has a name. A named end
        // identifies the original launch label, even after a rename.
        if !end["name"].is_null() {
            let label = text(&end, "name")?;
            if !name(label) {
                return Err(Fault);
            }
            if original.as_ref().is_some_and(|s| s.label != label) {
                return Ok(mismatch("name"));
            }
        }
        let (code, _) = completed_end(&end)?;
        return Ok(LaunchObservation::Ended { code });
    }
    let allocated_run = start.as_ref().and_then(|v| v["initial_run_id"].as_str());
    let Some(start) = original else {
        return Ok(LaunchObservation::Absent { legacy: true });
    };
    let check_record = |value: &Value| {
        if initial
            && (start.session_id.is_none()
                || !allocated_run.is_some_and(|id| canonical(id) && value["run_id"] == id)
                || value["startup_kind"] != "new")
        {
            return Ok(mismatch("initial_run_id"));
        }
        record(value, &start)
    };
    let (label, agent) = (start.label, start.agent);
    if let Some(id) = start.session_id {
        if let Some(v) = r.by_id(state, id, agent)? {
            return check_record(&v);
        }
    }
    let mut candidate = r.label(state, label)?;
    for _ in 0..3 {
        let Some(v) = &candidate else { break };
        if v["launch_id"] != launch || v["rename_shadow"] != true {
            return check_record(v);
        }
        let target = text(v, "rename_target")?.to_owned();
        candidate = r.label(state, &target)?;
    }
    if candidate.is_some() {
        return Err(Fault);
    }
    let leaf = format!("{:x}.json", Sha256::digest(label.as_bytes()));
    if let Some(index) = r.read(&state.join("labels").join(leaf), SMALL)? {
        if index["label"] != label {
            return Err(Fault);
        }
        let ids = index["ids"]
            .as_array()
            .filter(|ids| ids.len() <= 8)
            .ok_or(Fault)?;
        let mut found = None;
        for id in ids {
            if let Some(v) = r.by_id(state, id.as_str().ok_or(Fault)?, agent)? {
                if v["launch_id"] == launch {
                    if found.is_some() {
                        return Err(Fault);
                    }
                    found = Some(v);
                }
            }
        }
        if let Some(v) = found {
            return check_record(&v);
        }
    }
    Ok(LaunchObservation::Absent {
        legacy: start.session_id.is_none(),
    })
}

pub(super) fn observe_run(
    state: &Path,
    launch: &str,
    deadline: Instant,
    initial: bool,
) -> LaunchObservation {
    if !canonical(launch) {
        return LaunchObservation::Unavailable;
    }
    let Ok(state) = configured_root(state, deadline) else {
        return LaunchObservation::Unavailable;
    };
    let mut counts = Counts {
        deadline: Some(deadline),
        ..Counts::default()
    };
    let mut r = Reads::new(&mut counts);
    let result = selected_launch(&state, launch, &mut r, initial)
        .and_then(|result| r.finish().map(|()| result));
    if Instant::now() >= deadline {
        return LaunchObservation::Unavailable;
    }
    result.unwrap_or(LaunchObservation::Unavailable)
}
