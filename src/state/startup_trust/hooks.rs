//! Bounded Codex app-server inventory and version-checked trust writes.
//! The caller selects the allowed hooks. This code never answers a native
//! review panel or writes the preview's project trust to the account.
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// The bound of the app server's output.
const LIMIT: u64 = 4 << 20;
/// The bound of one app-server session.
const DEADLINE: Duration = Duration::from_secs(20);
/// The bound of the account's configuration read for the comparison.
const CONFIG_LIMIT: u64 = 1 << 20;

/// Zerus's own Codex hook entry: the matcher group this installation writes
/// for each Codex event, in the account's `hooks.json`.
struct Expected {
    hooks_json: PathBuf,
    command: String,
    timeout: u64,
    /// The events in Codex's own spelling (`sessionStart`).
    events: Vec<String>,
    /// The exact matcher group, every field Codex hashes.
    group: Value,
}

impl Expected {
    /// This installation's entry for the account at `home`.
    fn current(home: &Path) -> Result<Self, String> {
        let (command, timeout, events) = crate::state::codex_hook_definition()?;
        Ok(Self {
            hooks_json: canonical(&home.join("hooks.json")),
            command,
            timeout,
            events: events.iter().map(|event| camel(event)).collect(),
            group: crate::state::codex_hook_group()?,
        })
    }
}

fn camel(event: &str) -> String {
    let mut chars = event.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

fn pascal(event: &str) -> String {
    let mut chars = event.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(crate) fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// One app-server session of the selected account in its launch folder.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Value>,
    reader: Option<std::thread::JoinHandle<()>>,
    next: u64,
    deadline: Instant,
}

impl Session {
    fn open(home: &Path, folder: &Path, preview: Option<&Path>) -> Result<Self, String> {
        let unavailable = |why: &str| format!("Codex's hook inventory is unavailable: {why}");
        let mut cmd = crate::platform::agent_command(&["codex".to_owned()])
            .map_err(|_| unavailable("Codex was not found"))?;
        cmd.args(["app-server", "--listen", "stdio://"])
            .env("CODEX_HOME", home)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(root) = preview {
            // Codex omits project hooks from hooks/list until it trusts
            // the project. Preview the post-consent inventory in this
            // short-lived app server only. Never write projects or pass
            // this flag to the interactive agent. An inline TOML table
            // keeps dots in the quoted path out of Codex's key parser.
            let path = root.to_str().ok_or("Invalid project path")?;
            let key = serde_json::to_string(path).map_err(|e| e.to_string())?;
            cmd.arg("-c")
                .arg(format!(r#"projects={{{key}={{trust_level="trusted"}}}}"#));
        }
        let mut child = crate::platform::spawn_group(&mut cmd)
            .map_err(|_| unavailable("Codex did not start"))?;
        let (tx, rx) = mpsc::channel();
        let out = child
            .stdout
            .take()
            .ok_or_else(|| unavailable("no output"))?;
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(out.take(LIMIT))
                .lines()
                .map_while(Result::ok)
            {
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    if tx.send(value).is_err() {
                        break;
                    }
                }
            }
        });
        let stdin = child.stdin.take();
        let mut session = Self {
            child,
            stdin,
            rx,
            reader: Some(reader),
            next: 1,
            deadline: Instant::now() + DEADLINE,
        };
        session.request(
            "initialize",
            json!({"clientInfo":{"name":"hgs_zerus","title":"HGS Zerus","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
        )?;
        session.notify("initialized")?;
        Ok(session)
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or("Codex's app server closed its input")?;
        writeln!(stdin, "{}", json!({ "method": method }))
            .map_err(|_| "Codex's app server closed its input".to_owned())
    }

    /// One request and its own answer, within the session's bound.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or("Codex's app server closed its input")?;
        writeln!(
            stdin,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )
        .map_err(|_| "Codex's app server closed its input".to_owned())?;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("Codex did not answer {method} in time"));
            }
            match self.rx.recv_timeout(left.min(Duration::from_millis(200))) {
                Ok(v) if v["id"] == id => {
                    return match v.get("result") {
                        Some(result) => Ok(result.clone()),
                        None => Err(format!(
                            "Codex refused {method}: {}",
                            v["error"]["message"].as_str().unwrap_or("no reason")
                        )),
                    };
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.child.try_wait().ok().flatten().is_some() {
                        return Err(format!(
                            "Codex's app server ended before it answered {method}"
                        ));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!(
                        "Codex's app server ended before it answered {method}"
                    ))
                }
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        crate::platform::kill_process_group(&mut self.child);
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Exact pending keys and hashes. The caller must reserve the grant and
/// recheck its delegation before consuming it with `write`.
pub(crate) struct Prepared {
    session: Session,
    home: PathBuf,
    folder: PathBuf,
    /// The user configuration's version Codex reported, for the write.
    version: String,
    /// The user configuration as it was, for the comparison.
    before: Value,
    grant: Grant,
    uncovered: Vec<String>,
}

/// Pending Codex hooks, each key with its current hash.
pub(crate) type Grant = Vec<(String, String)>;

/// Match only this installation's account hooks and project files
/// independently verified by the caller. Missing or incomplete inventories
/// refuse the entire operation.
pub(crate) fn prepare(
    home: &Path,
    folder: &Path,
    mut project: impl FnMut(&Path) -> Result<bool, String>,
) -> Result<Prepared, String> {
    prepare_with(home, folder, None, |hooks, expected, account| {
        classify(hooks, expected, account, &mut project)
    })
}

/// Inspect the account and project command hooks Codex would list after
/// folder trust. The preview affects only this temporary app server.
pub(crate) fn prepare_commands(home: &Path, folder: &Path) -> Result<Prepared, String> {
    let root = folder
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(folder);
    prepare_with(home, folder, Some(root), |hooks, _, _| {
        command_inventory(hooks)
    })
}

fn prepare_with(
    home: &Path,
    folder: &Path,
    preview: Option<&Path>,
    select: impl FnOnce(&[Value], &Expected, &Value) -> Result<(Grant, Vec<String>), String>,
) -> Result<Prepared, String> {
    let expected = Expected::current(home)?;
    let mut session = Session::open(home, folder, preview)?;
    // The account's file Codex hashed is the one compared: the same before
    // and after Codex lists it.
    let account = read_bounded(&expected.hooks_json)?;
    let answer = session.request("hooks/list", json!({ "cwds": [folder] }))?;
    if read_bounded(&expected.hooks_json)? != account {
        return Err("The account's hooks.json changed while Codex listed it".into());
    }
    let (hooks, warnings) = listed(&answer, folder)?;
    benign(&warnings, &expected)?;
    let account: Value = if account.is_empty() {
        json!({})
    } else {
        serde_json::from_str(&account).map_err(|_| "The account's hooks.json cannot be parsed")?
    };
    let (grant, uncovered) = select(&hooks, &expected, &account)?;
    let read = session.request("config/read", json!({ "includeLayers": true }))?;
    let version = user_version(&read)?;
    let before = config(home)?;
    Ok(Prepared {
        session,
        home: home.to_owned(),
        folder: folder.to_owned(),
        version,
        before,
        grant,
        uncovered,
    })
}

impl Prepared {
    pub(crate) fn grant(&self) -> &Grant {
        &self.grant
    }

    pub(crate) fn uncovered(&self) -> &[String] {
        &self.uncovered
    }

    /// Records trust for exactly the granted keys and hashes through Codex's
    /// own configuration write, then verifies it. `Ok(true)` only when the
    /// configuration changed in exactly those entries and Codex lists each as
    /// trusted at its hash.
    pub(crate) fn write(mut self) -> Result<bool, String> {
        if self.grant.is_empty() {
            return Ok(true);
        }
        let value: serde_json::Map<String, Value> = self
            .grant
            .iter()
            .map(|(key, hash)| (key.clone(), json!({ "trusted_hash": hash })))
            .collect();
        self.session.request(
            "config/batchWrite",
            json!({"edits":[{"keyPath":"hooks.state","value":value,"mergeStrategy":"upsert"}],
                "expectedVersion":self.version,"reloadUserConfig":false}),
        )?;
        let after = config(&self.home)?;
        if !unchanged_except(&self.before, &after, &self.grant) {
            return Ok(false);
        }
        let answer = self
            .session
            .request("hooks/list", json!({ "cwds": [self.folder] }))?;
        let (hooks, _) = listed(&answer, &self.folder)?;
        Ok(self.grant.iter().all(|(key, hash)| {
            hooks.iter().any(|hook| {
                hook["key"] == key.as_str()
                    && hook["currentHash"] == hash.as_str()
                    && hook["trustStatus"] == "trusted"
            })
        }))
    }
}

fn read_bounded(path: &Path) -> Result<String, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(_) => return Err(format!("{} cannot be read", path.display())),
    };
    let mut text = String::new();
    file.take(CONFIG_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| format!("{} cannot be read", path.display()))?;
    if text.len() as u64 > CONFIG_LIMIT {
        return Err(format!("{} exceeds its bound", path.display()));
    }
    Ok(text)
}

/// The user configuration's version in Codex's `config/read` answer.
fn user_version(read: &Value) -> Result<String, String> {
    read["layers"]
        .as_array()
        .and_then(|layers| {
            layers
                .iter()
                .find(|layer| layer["name"]["type"] == "user")
                .and_then(|layer| layer["version"].as_str())
        })
        .map(str::to_owned)
        .ok_or_else(|| "Codex's configuration has no user layer version".into())
}

/// The account's `config.toml` as a value, an absent file as an empty table.
pub(crate) fn config(home: &Path) -> Result<Value, String> {
    toml_json(&read_bounded(&home.join("config.toml"))?)
}

/// A TOML document as a JSON value, to compare two readings of it whatever
/// its formatting.
fn toml_json(text: &str) -> Result<Value, String> {
    let document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "Codex's configuration cannot be parsed".to_owned())?;
    Ok(table(document.as_table()))
}

fn table(table: &dyn toml_edit::TableLike) -> Value {
    Value::Object(
        table
            .iter()
            .map(|(key, item)| (key.to_owned(), item_json(item)))
            .collect(),
    )
}

fn item_json(item: &toml_edit::Item) -> Value {
    match item {
        toml_edit::Item::None => Value::Null,
        toml_edit::Item::Value(value) => value_json(value),
        toml_edit::Item::Table(t) => table(t),
        toml_edit::Item::ArrayOfTables(array) => {
            Value::Array(array.iter().map(|t| table(t)).collect())
        }
    }
}

fn value_json(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::String(s) => json!(s.value()),
        toml_edit::Value::Integer(i) => json!(i.value()),
        toml_edit::Value::Float(f) => json!(f.value().to_string()),
        toml_edit::Value::Boolean(b) => json!(b.value()),
        toml_edit::Value::Datetime(d) => json!(d.value().to_string()),
        toml_edit::Value::Array(array) => Value::Array(array.iter().map(value_json).collect()),
        toml_edit::Value::InlineTable(t) => table(t),
    }
}

/// Whether `after` is `before` with only the granted keys' `trusted_hash`
/// set to their hashes: every other value, including the rest of each granted
/// key's own entry, is unchanged.
fn unchanged_except(before: &Value, after: &Value, grant: &Grant) -> bool {
    if !grant
        .iter()
        .all(|(key, hash)| after["hooks"]["state"][key.as_str()]["trusted_hash"] == hash.as_str())
    {
        return false;
    }
    let strip = |config: &Value| {
        let mut config = config.clone();
        if let Some(state) = config
            .get_mut("hooks")
            .and_then(|hooks| hooks.get_mut("state"))
            .and_then(Value::as_object_mut)
        {
            for (key, _) in grant {
                if let Some(entry) = state.get_mut(key).and_then(Value::as_object_mut) {
                    entry.remove("trusted_hash");
                    if entry.is_empty() {
                        state.remove(key);
                    }
                }
            }
        }
        if let Some(hooks) = config.get_mut("hooks").and_then(Value::as_object_mut) {
            if hooks
                .get("state")
                .and_then(Value::as_object)
                .is_some_and(|s| s.is_empty())
            {
                hooks.remove("state");
            }
        }
        if let Some(root) = config.as_object_mut() {
            if root
                .get("hooks")
                .and_then(Value::as_object)
                .is_some_and(|h| h.is_empty())
            {
                root.remove("hooks");
            }
        }
        config
    };
    strip(before) == strip(after)
}

/// The entries of `answer`, Codex's `hooks/list` result, for `folder`, and
/// its warnings. A result with an error, for another folder, or without its
/// lists is not an inventory.
fn listed(answer: &Value, folder: &Path) -> Result<(Vec<Value>, Vec<String>), String> {
    let data = answer["data"]
        .as_array()
        .or_else(|| answer["result"]["data"].as_array())
        .ok_or("Codex's hook inventory has no result")?;
    if data.len() != 1
        || canonical(Path::new(data[0]["cwd"].as_str().unwrap_or(""))) != canonical(folder)
    {
        return Err("Codex's hook inventory names another folder".into());
    }
    let entry = &data[0];
    let errors = entry["errors"]
        .as_array()
        .ok_or("Codex's hook inventory is incomplete")?;
    if let Some(first) = errors.first() {
        let text = first["message"].as_str().unwrap_or("");
        return Err(format!(
            "Codex's hook inventory has an error: {}",
            text.chars().take(200).collect::<String>()
        ));
    }
    let warnings = entry["warnings"]
        .as_array()
        .ok_or("Codex's hook inventory is incomplete")?
        .iter()
        .map(|warning| warning.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()
        .ok_or("Codex's hook inventory is incomplete")?;
    let hooks = entry["hooks"]
        .as_array()
        .cloned()
        .ok_or("Codex's hook inventory lists no hooks")?;
    Ok((hooks, warnings))
}

/// Codex 0.170.0 caps SessionEnd and Interrupt hook timeouts at three seconds
/// (`normalize_command_hook`) and warns that it did; Zerus writes fifteen for
/// every event, so its own `hooks.json` always gets those two warnings, with
/// the hooks still loaded. Any other warning, such as a hook Codex skipped,
/// means the inventory is not complete.
fn benign(warnings: &[String], expected: &Expected) -> Result<(), String> {
    for warning in warnings {
        let clamped = ["SessionEnd", "Interrupt"].iter().any(|event| {
            warning
                .strip_prefix(&format!("clamping {event} hook timeout to {CLAMP}s in "))
                .is_some_and(|path| canonical(Path::new(path)) == expected.hooks_json)
        });
        if !clamped {
            return Err(format!(
                "Codex's hook inventory has a warning: {}",
                warning.chars().take(200).collect::<String>()
            ));
        }
    }
    Ok(())
}

/// Codex's cap of SessionEnd and Interrupt hook timeouts, in seconds.
const CLAMP: u64 = 3;

/// The timeout Codex lists for Zerus's own entry of `event`: what Zerus
/// writes, as Codex normalizes it.
fn timeout(event: &str, written: u64) -> u64 {
    if matches!(event, "sessionEnd" | "interrupt") {
        written.clamp(1, CLAMP)
    } else {
        written.max(1)
    }
}

/// The pending entries Codex lists as untrusted or modified: the covered
/// ones, each Zerus's own entry in `account` (the account's `hooks.json`) or a
/// project hook verified by the caller, with Codex's key and current hash;
/// and the others, named.
fn classify(
    hooks: &[Value],
    expected: &Expected,
    account: &Value,
    project: &mut dyn FnMut(&Path) -> Result<bool, String>,
) -> Result<(Grant, Vec<String>), String> {
    pending(hooks, |hook| {
        Ok(plain(hook)
            && match hook["source"].as_str() {
                Some("user") => zerus(hook, expected, account),
                Some("project") => project(Path::new(hook["sourcePath"].as_str().unwrap_or("")))?,
                _ => false,
            })
    })
}

fn command_inventory(hooks: &[Value]) -> Result<(Grant, Vec<String>), String> {
    pending(hooks, |hook| {
        Ok(plain(hook)
            && matches!(hook["source"].as_str(), Some("user" | "project"))
            && hook["sourcePath"]
                .as_str()
                .is_some_and(|p| Path::new(p).is_absolute()))
    })
}

fn pending(
    hooks: &[Value],
    mut covered: impl FnMut(&Value) -> Result<bool, String>,
) -> Result<(Grant, Vec<String>), String> {
    let mut grant = Vec::new();
    let mut other = Vec::new();
    for hook in hooks {
        let status = hook["trustStatus"].as_str().unwrap_or("");
        if !matches!(status, "untrusted" | "modified") {
            continue;
        }
        let key = hook["key"].as_str().filter(|key| !key.is_empty());
        let hash = hook["currentHash"].as_str().filter(|hash| !hash.is_empty());
        let (Some(key), Some(hash)) = (key, hash) else {
            return Err("Codex's hook inventory lists a hook without its key or hash".into());
        };
        if covered(hook)? {
            grant.push((key.to_owned(), hash.to_owned()));
        } else {
            other.push(describe(hook));
        }
    }
    Ok((grant, other))
}

/// An ordinary command hook: no plugin, not managed by policy, no context
/// limit of its own.
fn plain(hook: &Value) -> bool {
    hook["handlerType"] == "command"
        && hook["pluginId"].is_null()
        && hook["isManaged"] == false
        && hook["environmentId"].is_null()
}

/// Zerus's own entry, exactly as this installation writes it: Codex's listing
/// agrees, and the matcher group Codex read it from in the account's
/// `hooks.json` is this installation's group, every field Codex hashes.
fn zerus(hook: &Value, expected: &Expected, account: &Value) -> bool {
    let event = hook["eventName"].as_str().unwrap_or("");
    let listed = canonical(Path::new(hook["sourcePath"].as_str().unwrap_or("")))
        == expected.hooks_json
        && hook["command"] == expected.command.as_str()
        && hook["async"] != true
        && hook["timeoutSec"] == timeout(event, expected.timeout)
        && hook["matcher"].is_null()
        && hook["statusMessage"].is_null()
        && hook["additionalContextLimit"].is_null()
        && expected.events.iter().any(|e| e == event);
    // The key is `<path>:<event>:<group>:<handler>`; Zerus writes one handler
    // per group.
    let key = hook["key"].as_str().unwrap_or("");
    let mut parts = key.rsplitn(3, ':');
    let (handler, group) = (parts.next(), parts.next());
    let group = match (handler, group.and_then(|g| g.parse::<usize>().ok())) {
        (Some("0"), Some(group)) => group,
        _ => return false,
    };
    listed && account["hooks"][pascal(event)][group] == expected.group
}

fn describe(hook: &Value) -> String {
    let text = |key: &str| hook[key].as_str().unwrap_or("").to_owned();
    let command = text("command").chars().take(80).collect::<String>();
    format!(
        "{} {} {} ({command})",
        text("source"),
        text("sourcePath"),
        text("eventName")
    )
}

/// The keys and hashes as one value for the journal and its identity.
pub(crate) fn grant_json(grant: &Grant) -> Value {
    Value::Array(
        grant
            .iter()
            .map(|(key, hash)| json!({ "key": key, "hash": hash }))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
