//! Model servers - LLM inference on this computer or the LAN.
//!
//! A model server is any computer that serves an OpenAI- or Anthropic-
//! compatible API. The configuration is local to this computer (`model-servers.json`
//! in the private config folder), never committed and never shared; the API key
//! lives in the same private file. Control commands are argv templates: they are
//! run with an argv list, never through a shell, locally or over hgs's own SSH
//! transport. Without them a server is read only: its models come from
//! `GET /v1/models`.
#[path = "model_servers/up_run.rs"]
mod up_run;
use crate::{
    cli::{Error, Result},
    config::Config,
    platform,
    state::storage,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

/// The private per-computer file: servers and their keys, never committed.
const FILE: &str = "model-servers.json";
const MAX_FILE: u64 = 256 * 1024;
const STATUS_SECS: u64 = 20;
const LOGS_SECS: u64 = 20;
const UP_SECS: u64 = 120;
const MAX_OUTPUT: usize = 256 * 1024;
const MAX_MODELS: usize = 500;
const MAX_LINES: usize = 2000;
const MAX_MODEL_CHARS: usize = 200;
const MAX_KEY: usize = 8192;
const MIN_CONTEXT: u64 = 4096;
const MAX_CONTEXT: u64 = 10_000_000;
/// How long a Claude launch waits for the server's model list (its /model picker).
const PICKER_SECS: u64 = 5;

/// One configured server. The key is never shown by `list`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Server {
    pub name: String,
    pub base_url: String,
    /// openai or anthropic: the API the server speaks.
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// One of this computer's Machines, or an SSH alias; empty means this computer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ssh: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub status: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub up: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub down: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<String>,
    /// The time limit of a detached up: 30 minutes when unset.
    #[serde(skip_serializing_if = "is_zero")]
    pub up_minutes: u32,
    /// each model's context window in tokens, as the
    /// server runs it. A session on that model tells its agent the window, so
    /// it compacts at the server's limit instead of an assumed one.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub contexts: std::collections::BTreeMap<String, u64>,
    /// empty (the v1 contract) or `model-catalog/2`,
    /// whose catalog gives each service's variants, live context and API names.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub protocol: String,
    /// model-catalog/2 through the SSH transport: an argv printing the catalog.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub catalog: Vec<String>,
    /// model-catalog/2 through HTTP: the catalog API root and its private key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<CatalogApi>,
    /// Selects a service's variant: an argv with `{model}` and `{variant}`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variant: Vec<String>,
}

/// The management API of a model-catalog/2 server (`GET /v1/catalog`, model actions).
/// The key stays in the private file, as the API key does.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CatalogApi {
    pub base_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
}

/// The catalog protocol this hgs reads.
pub(crate) const CATALOG_PROTOCOL: &str = "model-catalog/2";

#[derive(Default, Deserialize, Serialize)]
struct Store {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    servers: Vec<Server>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn path(config: &Config) -> std::path::PathBuf {
    config.dir.join(FILE)
}

pub(super) fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(std::io::Error::other("Expected a regular file"));
    }
    platform::no_follow(std::fs::OpenOptions::new().read(true)).open(path)
}

pub(super) fn read_json(path: &Path, private: bool) -> Option<Value> {
    let file = open_regular(path).ok()?;
    if private && !platform::verify_private_file(&file).ok()? {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// The configured servers; a missing file is no server at all.
pub(crate) fn load(config: &Config) -> Result<Vec<Server>> {
    load_file(&path(config))
}

fn load_file(path: &Path) -> Result<Vec<Server>> {
    let opened = open_regular(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(Error::new(1, "Cannot read the model servers configuration")),
    };
    if !crate::platform::verify_private_file(&file).unwrap_or(false) {
        return Err(Error::new(
            1,
            "The model servers configuration must be private to this user",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::new(1, "Cannot read the model servers configuration"))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(Error::new(
            1,
            "The model servers configuration is too large",
        ));
    }
    let store: Store = serde_json::from_slice(&bytes)
        .map_err(|_| Error::new(1, "Invalid model servers configuration"))?;
    if store.version != 1 || store.servers.len() > 64 {
        return Err(Error::new(
            1,
            "Expected model servers version 1 with up to 64 servers",
        ));
    }
    let mut servers = Vec::new();
    for server in store.servers {
        if servers.iter().any(|old: &Server| old.name == server.name) {
            return Err(Error::new(1, "Duplicate model server name"));
        }
        servers.push(checked(server)?);
    }
    Ok(servers)
}

// The native child resolves credentials itself. The expected root may only
// narrow a launch and must match the same configuration read as the key.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const EXPECT_ROOT: &str = "HGS_EXPECT_MODEL_SERVER_ROOT_V1";

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn direct_available(
    pin: &zerus_client_core::model_servers::DirectServer,
    agent: &str,
) -> bool {
    if std::env::var("HGS_MODEL_SERVERS_PREVIEW").as_deref() != Ok("1") {
        return false;
    }
    let Some(home) = platform::home() else {
        return false;
    };
    let path = crate::config::config_dir(&home).join(FILE);
    load_file(&path).is_ok_and(|servers| {
        servers.iter().any(|server| {
            pin.matches(
                agent,
                &server.name,
                &server.base_url,
                &server.kind,
                &server.protocol,
            ) && pin.root == root(server)
        })
    })
}

/// Writes the servers to the private file; the key stays only there. Settings >
/// Model servers writes the configuration this way (`save --json`).
pub(crate) fn save(config: &Config, servers: &[Server]) -> Result<()> {
    for server in servers {
        checked(server.clone())?;
    }
    std::fs::create_dir_all(&config.dir)
        .map_err(|_| Error::new(1, "Cannot create the configuration folder"))?;
    platform::private_dir(&config.dir).map_err(|error| Error::new(1, error.to_string()))?;
    let store = Store {
        version: 1,
        servers: servers.to_vec(),
    };
    let text =
        serde_json::to_string_pretty(&store).map_err(|error| Error::new(1, error.to_string()))?;
    if text.len() as u64 > MAX_FILE {
        return Err(Error::new(
            1,
            "The model servers configuration is too large",
        ));
    }
    storage::atomic_private(&path(config), &text).map_err(|error| Error::new(1, error.to_string()))
}

/// A name for a server, a model or an SSH alias: no spaces, quotes or shell
/// syntax. A model may name a provider (`provider/model`).
fn safe_name(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_.:/@+".contains(ch))
}

/// A server name or an SSH alias: no spaces, colons or shell syntax.
fn safe_word(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch))
}

/// One model name as a server or a user may write it (no spaces, quotes or
/// shell syntax), bounded.
pub(crate) fn checked_model(value: &str) -> Result<String> {
    let value = value.trim();
    if !safe_name(value, MAX_MODEL_CHARS)
        || value.starts_with(['-', '/'])
        || value.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(Error::new(
            1,
            "A model name uses letters, digits and -_.:/@+ only, without a leading -",
        ));
    }
    Ok(value.to_owned())
}

/// `http://` or `https://` followed by `HOST[:PORT][/path]`, no credentials and
/// no query.
pub(super) fn checked_base_url(value: &str) -> bool {
    if value.len() > 2000
        || !value.starts_with("http://") && !value.starts_with("https://")
        || value.contains(['?', '#', '@', '\\', '%'])
        || !value.is_ascii()
    {
        return false;
    }
    let Ok(url) = value.parse::<http::Uri>() else {
        return false;
    };
    let Some(authority) = url.authority() else {
        return false;
    };
    let host = authority.host();
    let port = &authority.as_str()[host.len()..];
    !host.is_empty()
        && (port.is_empty() || port.starts_with(':') && url.port_u16().is_some_and(|p| p > 0))
        && !url.path().split('/').any(|part| matches!(part, "." | ".."))
}

/// Plain HTTP with a key is local-only. Require a literal loopback address
/// so a DNS change cannot move a credential to an untrusted destination.
fn check_key_transport(base: &str, key: &str) -> Result<()> {
    if key.is_empty() || base.starts_with("https://") {
        return Ok(());
    }
    let local = base
        .parse::<http::Uri>()
        .ok()
        .and_then(|url| {
            url.host()?
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .is_some_and(|ip| ip.is_loopback());
    if !local {
        return Err(Error::new(
            1,
            "An API key requires HTTPS or a loopback IP address",
        ));
    }
    Ok(())
}

/// The server root: the configured base without its trailing `/v1` or slash, so
/// both spellings (with and without `/v1`) name the same server and every
/// consumer derives its own URL from it.
pub(crate) fn root(server: &Server) -> String {
    let base = server.base_url.trim_end_matches('/');
    match base.strip_suffix("/v1") {
        Some(root) => root.trim_end_matches('/').to_owned(),
        None => base.to_owned(),
    }
}

/// The API's model list: `root/v1/models`.
pub(crate) fn models_url(server: &Server) -> String {
    format!("{}/v1/models", root(server))
}

/// The base an OpenAI-compatible client needs: `root/v1`.
pub(crate) fn openai_base(server: &Server) -> String {
    format!("{}/v1", root(server))
}

/// The base an Anthropic client needs: the root (Claude Code appends
/// `/v1/messages` itself).
pub(crate) fn anthropic_base(server: &Server) -> String {
    root(server)
}

/// Validates one server: its name, API, SSH alias, key, model names and argv
/// templates (argv lists, never shell lines; `{model}`/`{server}` only). The
/// API URL is stored as its root, so a later edit cannot pair `/v1` twice.
pub(crate) fn checked(server: Server) -> Result<Server> {
    if !safe_word(&server.name, 64) || server.name.starts_with(['-', '.']) {
        return Err(Error::new(
            1,
            "A server name uses letters, digits and -_. only",
        ));
    }
    if !checked_base_url(&server.base_url) {
        return Err(Error::new(1, "The API URL must be http:// or https://HOST[:PORT][/path], without credentials or a query"));
    }
    if !matches!(server.kind.as_str(), "openai" | "anthropic") {
        return Err(Error::new(1, "A server kind is openai or anthropic"));
    }
    if !server.ssh.is_empty() && (!safe_word(&server.ssh, 255) || server.ssh.starts_with('-')) {
        return Err(Error::new(
            1,
            "The SSH host is one of this computer's Machines or an SSH alias",
        ));
    }
    check_key_transport(&server.base_url, &server.key)?;
    if server.key.chars().count() > MAX_KEY || server.key.chars().any(char::is_control) {
        return Err(Error::new(
            1,
            "The API key is at most 8192 characters without control characters",
        ));
    }
    for (field, argv) in [
        ("status", &server.status),
        ("up", &server.up),
        ("down", &server.down),
        ("logs", &server.logs),
        ("catalog", &server.catalog),
        ("variant", &server.variant),
    ] {
        if argv.first().is_some_and(|program| {
            program.trim().is_empty() || program.contains(['{', '}']) || program.starts_with('-')
        }) {
            return Err(Error::new(
                1,
                format!("The {field} command needs a fixed executable"),
            ));
        }
        if argv.len() > 64
            || argv
                .iter()
                .any(|arg| arg.len() > 2000 || arg.chars().any(|ch| ch.is_control()))
        {
            return Err(Error::new(
                1,
                format!("The {field} command is an argv list of at most 64 arguments"),
            ));
        }
        if argv
            .iter()
            .any(|arg| arg.contains('{') || arg.contains('}'))
        {
            for arg in argv {
                let mut rest = arg.as_str();
                while let Some(at) = rest.find('{') {
                    let tail = &rest[at + 1..];
                    let Some(end) = tail.find('}') else {
                        return Err(Error::new(
                            1,
                            format!("The {field} command has an unclosed placeholder"),
                        ));
                    };
                    let placeholder = &tail[..end];
                    if !(matches!(placeholder, "model" | "server")
                        || (field == "variant" && placeholder == "variant"))
                    {
                        return Err(Error::new(
                            1,
                            if field == "variant" {
                                "The variant command names a placeholder other than {model}, {variant} or {server}".to_owned()
                            } else {
                                format!("The {field} command names a placeholder other than {{model}} or {{server}}")
                            },
                        ));
                    }
                    rest = &tail[end + 1..];
                }
            }
        }
        if !argv.is_empty()
            && !argv.iter().any(|arg| arg.contains("{model}"))
            && matches!(field, "up" | "down" | "logs" | "variant")
        {
            return Err(Error::new(
                1,
                format!("The {field} command names the model with {{model}}"),
            ));
        }
        if field == "variant"
            && !argv.is_empty()
            && !argv.iter().any(|arg| arg.contains("{variant}"))
        {
            return Err(Error::new(
                1,
                "The variant command names the variant with {variant}",
            ));
        }
    }
    if !server.protocol.is_empty() && server.protocol != CATALOG_PROTOCOL {
        return Err(Error::new(
            1,
            format!("The protocol is {CATALOG_PROTOCOL}, or empty for the plain status contract"),
        ));
    }
    let api = match server.api {
        Some(api) => {
            if !checked_base_url(&api.base_url) {
                return Err(Error::new(1, "The catalog API URL must be http:// or https://HOST[:PORT][/path], without credentials or a query"));
            }
            check_key_transport(&api.base_url, &api.key)?;
            if api.key.chars().count() > MAX_KEY || api.key.chars().any(char::is_control) {
                return Err(Error::new(
                    1,
                    "The catalog API key is at most 8192 characters without control characters",
                ));
            }
            Some(CatalogApi {
                base_url: api.base_url.trim_end_matches('/').to_owned(),
                key: api.key,
            })
        }
        None => None,
    };
    if server.protocol.is_empty()
        && (api.is_some() || !server.catalog.is_empty() || !server.variant.is_empty())
    {
        return Err(Error::new(
            1,
            format!("catalog, api and variant need protocol {CATALOG_PROTOCOL}"),
        ));
    }
    if server.protocol == CATALOG_PROTOCOL && api.is_none() && server.catalog.is_empty() {
        return Err(Error::new(
            1,
            format!(
                "A {CATALOG_PROTOCOL} server reads its catalog with a catalog command or an api"
            ),
        ));
    }
    let server = Server { api, ..server };
    if server.contexts.len() > MAX_MODELS {
        return Err(Error::new(1, "At most 500 model context windows"));
    }
    for (model, tokens) in &server.contexts {
        checked_model(model).map_err(|_| {
            Error::new(
                1,
                format!("The context window of {model} names no valid model"),
            )
        })?;
        if !(MIN_CONTEXT..=MAX_CONTEXT).contains(tokens) {
            return Err(Error::new(
                1,
                format!("The context window of {model} is 4096 to 10000000 tokens"),
            ));
        }
    }
    let minutes = if server.up_minutes == 0 {
        30
    } else {
        server.up_minutes
    };
    if !(1..=240).contains(&minutes) {
        return Err(Error::new(1, "The up time limit is 1 to 240 minutes"));
    }
    let base_url = root(&server);
    Ok(Server {
        up_minutes: minutes,
        base_url,
        ..server
    })
}

/// The public row: the key is never included, only whether one is set.
pub(crate) fn public(server: &Server) -> Value {
    json!({
        "name": server.name,
        "base_url": server.base_url,
        "kind": server.kind,
        "ssh": server.ssh,
        "key": !server.key.is_empty(),
        "command": {
            "status": !server.status.is_empty(),
            "up": !server.up.is_empty(),
            "down": !server.down.is_empty(),
            "logs": !server.logs.is_empty(),
        },
        "up_minutes": server.up_minutes,
        // the argv templates Settings displays; never the key.
        "argv": {"status": server.status, "up": server.up, "down": server.down, "logs": server.logs,
            "catalog": server.catalog, "variant": server.variant},
        "contexts": server.contexts,
        "protocol": server.protocol,
        // The catalog API's root and whether its key is set; never the key.
        "api": server.api.as_ref().map(|api| json!({"base_url": api.base_url, "key": !api.key.is_empty()})),
        "variant": !server.variant.is_empty() || server.api.is_some(),
    })
}

/// one server as Settings sends it. `was` is its previous name; a
/// request without `key` keeps the key stored under `was`, `"key": null`
/// removes it. Every error names the server and the field.
fn requested(mut entry: Value, stored: &[Server]) -> Result<(Server, String)> {
    let Some(object) = entry.as_object_mut() else {
        return Err(Error::new(1, "Each model server is a JSON object"));
    };
    let label = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("(unnamed)")
        .to_owned();
    let was = match object.remove("was") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(was)) => was,
        Some(_) => {
            return Err(Error::new(
                1,
                format!("Server {label}: was is the server's previous name"),
            ))
        }
    };
    let keep_key = !object.contains_key("key");
    let key = match object.remove("key") {
        None => stored
            .iter()
            .find(|server| !was.is_empty() && server.name == was)
            .map(|server| server.key.clone())
            .unwrap_or_default(),
        Some(Value::Null) => String::new(),
        Some(Value::String(key)) => key,
        Some(_) => {
            return Err(Error::new(
                1,
                format!("Server {label}: key is a string, or null to remove it"),
            ))
        }
    };
    // The catalog API key follows the API key's rule: absent keeps the key
    // stored under `was` while its API root is unchanged, null removes it.
    let previous_api = stored
        .iter()
        .find(|server| !was.is_empty() && server.name == was)
        .and_then(|server| server.api.clone());
    if let Some(api) = entry.get_mut("api").and_then(Value::as_object_mut) {
        match api.get("key") {
            None => {
                let root = api
                    .get("base_url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_owned();
                if let Some(previous) = previous_api.filter(|previous| previous.base_url == root) {
                    api.insert("key".into(), Value::String(previous.key));
                }
            }
            Some(Value::Null) => {
                api.remove("key");
            }
            Some(Value::String(_)) => {}
            Some(_) => {
                return Err(Error::new(
                    1,
                    format!("Server {label}: api.key is a string, or null to remove it"),
                ))
            }
        }
    }
    let mut server: Server = serde_json::from_value(entry)
        .map_err(|_| Error::new(1, format!("Server {label}: invalid field or value")))?;
    if !keep_key
        || stored
            .iter()
            .any(|old| old.name == was && old.base_url == root(&server) && old.kind == server.kind)
    {
        server.key = key;
    }
    let server = checked(server)
        .map_err(|error| Error::new(1, format!("Server {label}: {}", error.message)))?;
    Ok((server, was))
}

/// `hgs model-server save --json` - Settings replaces the whole
/// list; only you change it (the commands run on the server).
pub(crate) fn save_request(config: &Config, input: &Value) -> Result<Value> {
    super::owner_request(input, "the model servers").map_err(|error| Error::new(1, error))?;
    let _guard = storage::lock(Some(&config.dir.join(".model-servers.lock")))
        .map_err(|e| Error::new(1, e))?;
    let stored = load(config)?;
    if let Some(expected) = input.get("expected") {
        if *expected != json!(stored.iter().map(public).collect::<Vec<_>>()) {
            return Err(Error::new(
                1,
                "Model server settings changed. Reload before saving.",
            ));
        }
    }
    let entries = input["servers"]
        .as_array()
        .ok_or_else(|| Error::new(1, "The request carries \"servers\": a list"))?;
    if entries.len() > 64 {
        return Err(Error::new(1, "At most 64 model servers"));
    }
    let mut servers: Vec<Server> = Vec::new();
    for entry in entries {
        let (server, _) = requested(entry.clone(), &stored)?;
        if servers.iter().any(|other| other.name == server.name) {
            return Err(Error::new(
                1,
                format!(
                    "Server {}: name is already used by another server",
                    server.name
                ),
            ));
        }
        servers.push(server);
    }
    save(config, &servers)?;
    Ok(json!({"status": "saved", "servers": servers.iter().map(public).collect::<Vec<_>>()}))
}

/// `hgs model-server test --json` - status once for one server as
/// Settings shows it, without changing the saved configuration. A changed base URL
/// never reuses the stored key. A test can only send it to the same root and kind.
pub(crate) fn test_request(
    config: &Config,
    input: &Value,
) -> Result<std::result::Result<Value, Failure>> {
    let stored = load(config)?;
    let server = test_server(input, &stored)?;
    Ok(status(config, &server))
}

/// The server a `test` request names: without an explicit key, the stored key
/// is kept only while the root and kind are unchanged.
fn test_server(input: &Value, stored: &[Server]) -> Result<Server> {
    let (server, was) = requested(input.clone(), stored)?;
    if !server.status.is_empty() || !server.catalog.is_empty() || server.api.is_some() {
        let saved = stored.iter().find(|row| row.name == was);
        if saved != Some(&server) {
            return Err(Error::new(
                1,
                "Only a saved server can run a status command or read its catalog",
            ));
        }
    }
    Ok(server)
}

/// Substitutes `{model}` and `{server}` in every argument; the values are
/// validated names, so the argv reaches the server as an argv, never a shell.
pub(super) fn filled(argv: &[String], model: &str, server: &str) -> Vec<String> {
    argv.iter()
        .map(|arg| arg.replace("{model}", model).replace("{server}", server))
        .collect()
}

/// How a command or a request failed. The kinds are distinct and nothing here
/// retries.
#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    Unreachable(String),
    Refused(String),
    TimedOut(String),
    Unauthorized(String),
}

impl Failure {
    fn kind(&self) -> &'static str {
        match self {
            Self::Unreachable(_) => "unreachable",
            Self::Refused(_) => "refused",
            Self::TimedOut(_) => "timed_out",
            Self::Unauthorized(_) => "unauthorized",
        }
    }
    fn detail(&self) -> &str {
        match self {
            Self::Unreachable(detail)
            | Self::Refused(detail)
            | Self::TimedOut(detail)
            | Self::Unauthorized(detail) => detail,
        }
    }
    pub(crate) fn value(&self) -> Value {
        json!({"status": "error", "error": self.kind(), "detail": self.detail()})
    }
}

#[derive(Clone)]
pub(crate) struct Run {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

#[cfg(test)]
type FakeCommand = Box<dyn Fn(&Server, &[String], Duration) -> std::result::Result<Run, Failure>>;

#[cfg(test)]
thread_local! {
    static FAKE: std::cell::RefCell<Option<FakeCommand>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_fake_command(fake: Option<FakeCommand>) {
    FAKE.with(|slot| *slot.borrow_mut() = fake);
}

fn execute(
    mut command: Command,
    timeout: Duration,
    ssh: bool,
) -> std::result::Result<Run, Failure> {
    command.stdin(Stdio::null());
    for key in crate::accounts::AUTH_ENV {
        command.env_remove(key);
    }
    command.env_remove("HGS_MODEL_SERVER_KEY");
    match platform::run_bounded(
        &mut command,
        [MAX_OUTPUT; 2],
        std::time::Instant::now() + timeout,
        &|| false,
    ) {
        Ok((status, stdout, stderr)) => {
            let stdout: String = String::from_utf8_lossy(&stdout)
                .chars()
                .take(MAX_OUTPUT)
                .collect();
            let stderr: String = String::from_utf8_lossy(&stderr)
                .chars()
                .take(2000)
                .collect();
            Ok(Run {
                code: status.code(),
                stdout,
                stderr,
            })
        }
        Err(platform::RunError::Stopped) => {
            let where_ = if ssh { "over SSH" } else { "on this computer" };
            Err(Failure::TimedOut(format!(
                "The command did not finish in {} s {where_}",
                timeout.as_secs()
            )))
        }
        Err(platform::RunError::TooLarge) => Err(Failure::Refused(
            "The command wrote more output than allowed".into(),
        )),
        Err(platform::RunError::Spawn(error)) | Err(platform::RunError::Io(error)) => {
            if ssh {
                Err(Failure::Unreachable(format!("SSH did not start: {error}")))
            } else {
                Err(Failure::Refused(format!(
                    "The command did not start: {error}"
                )))
            }
        }
        Err(platform::RunError::Failed) | Err(platform::RunError::Unsupported) => {
            Err(Failure::Refused("The command could not run".into()))
        }
    }
}

/// The ssh command that runs one argv on the server, with BatchMode and the
/// peer's login-shell quoting. No argument passes through a local shell, and
/// `-n` keeps the client from reading this process's stdin (Windows OpenSSH
/// never sends its end of NUL, so a remote command that reads stdin would wait
/// for the time limit).
fn ssh_argv(config: &Config, server: &Server, argv: &[String]) -> Vec<String> {
    let mut ssh = vec![platform::ssh_program().to_string_lossy().into_owned()];
    ssh.extend(crate::machines::ssh_options(config, &server.ssh));
    ssh.extend([
        "-n".to_owned(),
        "-o".to_owned(),
        "BatchMode=yes".to_owned(),
        "-o".to_owned(),
        "ConnectTimeout=3".to_owned(),
    ]);
    ssh.push(server.ssh.clone());
    ssh.push(platform::remote_join(argv));
    ssh
}

fn check_transport(config: &Config, server: &Server) -> std::result::Result<(), Failure> {
    if !server.ssh.is_empty() {
        if cfg!(windows) {
            return Err(Failure::Refused(
                "SSH model controls need a POSIX client in this preview".into(),
            ));
        }
        if config
            .machines
            .get(&server.ssh)
            .is_some_and(|machine| !machine.enabled)
        {
            return Err(Failure::Refused("The SSH machine is disabled".into()));
        }
    }
    Ok(())
}

/// Runs one control template: an argv locally, or the same argv over hgs's own
/// SSH transport (BatchMode, no shell on this side). A non-zero exit is a
/// refusal; SSH's own 255 is an unreachable host.
pub(super) fn run_template(
    config: &Config,
    server: &Server,
    argv: &[String],
    timeout: Duration,
) -> std::result::Result<Run, Failure> {
    if argv.is_empty() {
        return Err(Failure::Refused("The command is empty".into()));
    }
    #[cfg(test)]
    if let Some(fake) = FAKE.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|fake| fake(server, argv, timeout))
    }) {
        return fake;
    }
    check_transport(config, server)?;
    let ssh = !server.ssh.is_empty();
    let command = if ssh {
        let argv = ssh_argv(config, server, argv);
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]);
        command.env("GIT_TERMINAL_PROMPT", "0");
        command
    } else {
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]);
        command
    };
    let run = execute(command, timeout, ssh)?;
    if run.code == Some(0) {
        return Ok(run);
    }
    let detail = first_line(&run.stderr)
        .or_else(|| first_line(&run.stdout))
        .unwrap_or_else(|| {
            format!(
                "The command failed ({})",
                run.code
                    .map_or_else(|| "no exit code".into(), |code| code.to_string())
            )
        });
    if ssh && run.code == Some(255) {
        return Err(Failure::Unreachable(detail));
    }
    Err(Failure::Refused(detail))
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(300).collect())
}

/// The server's status: the control command when configured, else the API's
/// model list. A command may print the Zerus JSON contract or `NAME: STATE`
/// lines with an optional memory line; other lines are kept raw.
pub(crate) fn status(config: &Config, server: &Server) -> std::result::Result<Value, Failure> {
    if super::model_catalog::is_catalog(server) {
        return super::model_catalog::status(config, server);
    }
    let value = if server.status.is_empty() {
        let models = api_models(config, server)?;
        json!({"server": server.name, "source": "api", "models": models, "memory": Value::Null, "raw": []})
    } else {
        let argv = filled(&server.status, "", &server.name);
        let run = run_template(config, server, &argv, Duration::from_secs(STATUS_SECS))?;
        let parsed = parse_status(&run.stdout);
        json!({"server": server.name, "source": "command", "models": parsed.models, "memory": parsed.memory, "raw": parsed.raw})
    };
    Ok(value)
}

#[derive(Default)]
struct Parsed {
    models: Vec<Value>,
    memory: Value,
    raw: Vec<String>,
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .trim_end_matches(|ch: char| ch.is_ascii_alphabetic())
        .parse::<f64>()
        .ok()
}

/// `NAME: STATE` splits at the last `": "` (or, without one, the last `':'`),
/// so a model name carrying a tag (`coder-a:q4: running`) stays whole and Down
/// targets exactly that model.
fn split_state(line: &str) -> Option<(&str, &str)> {
    match line.rsplit_once(": ") {
        Some(pair) => Some(pair),
        None => line.rsplit_once(':'),
    }
}

/// A model's optional `since`: seconds since the epoch, or an RFC 3339 time;
/// anything else is left out.
fn since(value: &Value) -> Option<Value> {
    match value {
        Value::Number(number) => number
            .as_f64()
            .filter(|seconds| *seconds > 0.0 && seconds.is_finite())
            .map(|seconds| json!(seconds)),
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(|time| json!(time.timestamp() as f64)),
        _ => None,
    }
}

fn parse_status(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            if let Some(models) = value["models"].as_array() {
                for model in models.iter().take(MAX_MODELS) {
                    let Some(name) = model["name"]
                        .as_str()
                        .filter(|name| checked_model(name).is_ok())
                    else {
                        continue;
                    };
                    let state = model["state"]
                        .as_str()
                        .unwrap_or("unknown")
                        .to_ascii_lowercase();
                    let mut row = json!({"name": name, "state": state});
                    // when the state began, if the command says so.
                    if let Some(since) = since(&model["since"]) {
                        row["since"] = since;
                    }
                    parsed.models.push(row);
                }
                if let Some(memory) = value["memory"].as_object() {
                    if let (Some(free), Some(total)) = (
                        memory.get("free").and_then(Value::as_f64),
                        memory.get("total").and_then(Value::as_f64),
                    ) {
                        parsed.memory = json!({"free": free, "total": total});
                    }
                }
                return parsed;
            }
        }
    }
    for line in text.lines().take(MAX_LINES) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        // A server's own tool may answer in Russian ("Свободно памяти: 43.6 ГиБ
        // из 121.6"): free first, then total, as in English.
        let memory = ["memory", "free memory", "ram", "свободно памяти", "память"]
            .iter()
            .any(|prefix| lower.starts_with(prefix));
        if parsed.memory.is_null() && memory {
            let numbers: Vec<f64> = trimmed
                .split(|ch: char| !ch.is_ascii_digit() && ch != '.' && ch != '-')
                .filter(|part| !part.is_empty())
                .filter_map(number)
                .collect();
            if numbers.len() >= 2 {
                parsed.memory = json!({"free": numbers[0], "total": numbers[1]});
                continue;
            }
        }
        if let Some((name, state)) = split_state(trimmed) {
            let (name, state) = (name.trim(), state.trim());
            if checked_model(name).is_ok()
                && parsed.models.len() < MAX_MODELS
                && !state.is_empty()
                && state.split_whitespace().count() <= 3
            {
                parsed
                    .models
                    .push(json!({"name": name, "state": state.to_ascii_lowercase()}));
                continue;
            }
        }
        parsed.raw.push(line.to_owned());
    }
    parsed
}

/// Query the inference endpoint with its own credentials.
fn api_models(config: &Config, server: &Server) -> std::result::Result<Vec<Value>, Failure> {
    Ok(api_models_within(config, server, http_timeout())?
        .into_iter()
        .map(|mut model| {
            model["state"] = json!("available");
            model
        })
        .collect())
}

/// The status read's time limit; tests shorten it.
fn http_timeout() -> Duration {
    #[cfg(test)]
    if let Some(timeout) = TEST_TIMEOUT.with(std::cell::Cell::get) {
        return timeout;
    }
    Duration::from_secs(STATUS_SECS)
}

#[cfg(test)]
thread_local! {
    static TEST_TIMEOUT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_http_timeout(timeout: Option<Duration>) {
    TEST_TIMEOUT.with(|slot| slot.set(timeout));
}

/// Check decoded JSON strings as well as raw bytes. An endpoint could echo
/// the secret with JSON escapes in a log, model name or cached catalog.
fn echoes_key(text: &str, key: &str) -> bool {
    fn contains(value: &Value, key: &str) -> bool {
        match value {
            Value::String(s) => s.contains(key),
            Value::Array(values) => values.iter().any(|value| contains(value, key)),
            Value::Object(map) => map
                .iter()
                .any(|(name, value)| name.contains(key) || contains(value, key)),
            _ => false,
        }
    }
    !key.is_empty()
        && (text.contains(key)
            || serde_json::from_str::<Value>(text).is_ok_and(|v| contains(&v, key)))
}

/// One bounded request. Never follow a redirect or forward a key via a proxy.
/// Keep the response body and the authorization header out of diagnostics.
pub(super) fn http_send(
    method: &str,
    url: &str,
    server: &Server,
    timeout: Duration,
    body: Option<&str>,
) -> std::result::Result<(u16, String), Failure> {
    use ureq::tls::{RootCerts, TlsConfig};
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent();
    let mut request = http::Request::builder()
        .uri(url)
        .method(method)
        .header("accept", "application/json");
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    if !server.key.is_empty() {
        let (header, value) = if server.kind == "anthropic" {
            request = request.header("anthropic-version", "2023-06-01");
            ("x-api-key", server.key.clone())
        } else {
            ("authorization", format!("Bearer {}", server.key))
        };
        let mut secret = http::HeaderValue::from_str(&value)
            .map_err(|_| Failure::Refused("Invalid API key".into()))?;
        secret.set_sensitive(true);
        request = request.header(header, secret);
    }
    let request = request
        .body(body.unwrap_or_default().as_bytes())
        .map_err(|_| Failure::Refused("Invalid model server request".into()))?;
    let map_error = |error| match error {
        ureq::Error::Timeout(_) => Failure::TimedOut("Model server request timed out".into()),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
            Failure::Unreachable("Cannot reach the model server".into())
        }
        _ => Failure::Refused("Model server request failed".into()),
    };
    let mut response = agent.run(request).map_err(map_error)?;
    let code = response.status().as_u16();
    if !(200..300).contains(&code) {
        return Err(match code {
            401 | 403 => {
                Failure::Unauthorized(format!("The server refused the API key (HTTP {code})"))
            }
            502 => Failure::Unreachable("The model server is unavailable (HTTP 502)".into()),
            _ => Failure::Refused(format!("The server answered HTTP {code}")),
        });
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_OUTPUT as u64)
        .read_to_vec()
        .map_err(map_error)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| Failure::Refused("Invalid response encoding".into()))?;
    if echoes_key(&text, &server.key) {
        return Err(Failure::Refused(
            "The server returned its API credential".into(),
        ));
    }
    Ok((code, text))
}

/// The receipt of `up`: it runs the template now, or starts it as a detached
/// hgs run with the server's time limit.
pub(crate) fn up(
    config: &Config,
    server: &Server,
    model: &str,
    detach: bool,
) -> std::result::Result<Value, Failure> {
    let model = checked_model(model).map_err(|error| Failure::Refused(error.message))?;
    if server.up.is_empty() {
        if let Some(api) = server
            .api
            .as_ref()
            .filter(|_| super::model_catalog::is_catalog(server))
        {
            return super::model_catalog::api_up(config, server, api, &model);
        }
        return Err(Failure::Refused(format!(
            "{} has no up command; it is read only",
            server.name
        )));
    }
    check_transport(config, server)?;
    let argv = filled(&server.up, &model, &server.name);
    if detach {
        let request = uuid::Uuid::new_v4().to_string();
        let label = format!("up {} {model}", server.name);
        let argv = detached_argv(config, server, &argv);
        up_run::start(&request, &label, &argv, u64::from(server.up_minutes))
            .map_err(Failure::Refused)?;
        return Ok(
            json!({"status":"started","server":server.name,"model":model,"request_id":request,
            "timeout_minutes":server.up_minutes}),
        );
    }
    let run = run_template(config, server, &argv, Duration::from_secs(UP_SECS))?;
    Ok(json!({"status":"ran","server":server.name,"model":model,"exit":run.code}))
}

/// The argv of a detached up: the template itself locally, or hgs's ssh command
/// with the argv quoted for the peer. The runner starts it as an argv, so
/// the local program receives individual arguments.
fn detached_argv(config: &Config, server: &Server, argv: &[String]) -> Vec<String> {
    if server.ssh.is_empty() {
        argv.to_vec()
    } else {
        ssh_argv(config, server, argv)
    }
}

/// a detached up's outcome, read by its receipt's `request_id`: the run's
/// record while it runs and once it ended (exit, time limit, the last lines of
/// its output). Only a detached up's own run is read, never another run.
pub(crate) fn up_result(id: &str) -> std::result::Result<Value, Failure> {
    let unknown = || Failure::Refused(format!("No detached up with request_id {id}"));
    if uuid::Uuid::parse_str(id)
        .map(|parsed| parsed.hyphenated().to_string() != id)
        .unwrap_or(true)
    {
        return Err(unknown());
    }
    let record = up_run::record(id).ok_or_else(unknown)?;
    let label = record["label"].as_str().unwrap_or_default();
    if !label.starts_with("up ") || record["version"] != 1 {
        return Err(unknown());
    }
    let mut words = label.splitn(3, ' ').skip(1);
    let (server, model) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    let tail = record["tail"].as_str().unwrap_or_default();
    let tail: String = tail
        .chars()
        .rev()
        .take(UP_TAIL_CHARS)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok(
        json!({"request_id":id,"server":server,"model":model,"status":record["status"],"exit":record["exit"],
        "timed_out":record["timed_out"].as_bool().unwrap_or(false),"error":record["error"],"tail":tail,
        "started":record["started"],"ended":record["ended"],"timeout_secs":record["timeout_secs"]}),
    )
}

/// The last characters of a detached up's output that `up-result` returns.
const UP_TAIL_CHARS: usize = 1000;

/// this computer's live sessions that run on a server, with their model,
/// so Down can say whose sessions stop getting answers. Only live sessions are
/// read: their bindings, one each.
pub(crate) fn server_sessions(
    config: &Config,
    server: &Server,
) -> std::result::Result<Value, Failure> {
    let records = live_records()?;
    // model-catalog/2: a session uses a service by any of its API names, and
    // an account whose own gateway is this catalog's counts too.
    if super::model_catalog::is_catalog(server) {
        if let Some((_, catalog)) = super::model_catalog::cached(config, server) {
            return Ok(
                json!({"server":server.name,"sessions":super::model_catalog::sessions_using(server, &catalog, records.into_iter())?}),
            );
        }
    }
    Ok(json!({"server":server.name,"sessions":sessions_using(&server.name, records.into_iter())}))
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_EMPTY_LIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This computer's live session records (name, binding), bounded.
pub(super) fn live_records() -> std::result::Result<Vec<(String, Value)>, Failure> {
    #[cfg(test)]
    if TEST_EMPTY_LIVE.with(std::cell::Cell::get) {
        return Ok(Vec::new());
    }
    let live = storage::live().map_err(Failure::Refused)?;
    let until = std::time::Instant::now() + Duration::from_secs(3);
    if live.len() > MAX_LIVE_SESSIONS {
        return Err(Failure::Refused(
            "Too many live sessions for a complete check".into(),
        ));
    }
    let mut result = Vec::new();
    for (terminal, panes) in &live {
        if std::time::Instant::now() >= until {
            return Err(Failure::TimedOut("Session check timed out".into()));
        }
        if !panes
            .iter()
            .any(|(_, dead, run)| dead == "0" && !run.is_empty())
            || !matches!(terminal.split('/').next(), Some("codex" | "claude"))
        {
            continue;
        }
        let current = |record: &Value| {
            storage::terminal_name(record) == terminal && storage::matches(record, Some(panes))
        };
        let mut record = if let Some(record) =
            storage::read_label_bounded(terminal, storage::ID_RECORD_BYTES)
                .ok()
                .filter(current)
        {
            record
        } else {
            // A terminal can retain the original label or have an ID suffix.
            // Query its exact launch ID, never scan the saved session directory.
            let incomplete = || Failure::Refused("A live session could not be verified".into());
            let id = super::backend::current()
                .session_variable(terminal, "HGS_SESSION_ID")
                .map_err(Failure::Refused)?
                .ok_or_else(incomplete)?;
            let path = storage::id_record_path(&id).ok_or_else(incomplete)?;
            let bytes = super::labels::read_file(&path, storage::ID_RECORD_BYTES)
                .ok()
                .flatten()
                .ok_or_else(incomplete)?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| incomplete())?;
            let record = storage::verify_metadata_at(&path, super::string(&value, "name"), &bytes)
                .map_err(Failure::Refused)?;
            if !current(&record) {
                return Err(incomplete());
            }
            record
        };
        let name = super::string(&record, "name").to_owned();
        if let Some(object) = record.as_object_mut() {
            object.retain(|key, _| matches!(key.as_str(), "model_server" | "agent_home" | "agent"));
        }
        if record.to_string().len() > 8192 {
            return Err(Failure::Refused("Invalid model server binding".into()));
        }
        result.push((name, record));
    }
    Ok(result)
}

/// The sessions among `records` (name, binding) whose binding names `server`.
fn sessions_using(server: &str, records: impl Iterator<Item = (String, Value)>) -> Vec<Value> {
    records
        .filter(|(_, record)| record["model_server"]["server"].as_str() == Some(server))
        .map(|(name, record)| json!({"name":name,"model":record["model_server"]["model"].as_str().unwrap_or_default()}))
        .collect()
}

/// The live sessions `sessions` reads at most.
const MAX_LIVE_SESSIONS: usize = 2000;

/// `down` asks first: a server may be shared, so it runs only with `--yes`
/// (the receipt says what it would do).
pub(crate) fn down(
    config: &Config,
    server: &Server,
    model: &str,
    yes: bool,
) -> std::result::Result<Value, Failure> {
    let model = checked_model(model).map_err(|error| Failure::Refused(error.message))?;
    let catalog = super::model_catalog::is_catalog(server);
    let api = server
        .api
        .as_ref()
        .filter(|_| catalog && server.down.is_empty());
    if server.down.is_empty() && api.is_none() {
        return Err(Failure::Refused(format!(
            "{} has no down command; it is read only",
            server.name
        )));
    }
    if !yes {
        let mut receipt = json!({"status":"confirm","server":server.name,"model":model,
            "note":format!("Down stops a model on {}; it may be shared. Pass --yes to run the down command.", server.name)});
        if catalog {
            receipt["sessions"] =
                json!(super::model_catalog::down_sessions(config, server, &model)?);
        }
        return Ok(receipt);
    }
    if let Some(api) = api {
        return super::model_catalog::api_down(config, server, api, &model);
    }
    let argv = filled(&server.down, &model, &server.name);
    let run = run_template(config, server, &argv, Duration::from_secs(UP_SECS))?;
    Ok(json!({"status":"ran","server":server.name,"model":model,"exit":run.code}))
}

/// `logs` is bounded: at most `lines` lines and a fixed output and time bound.
pub(crate) fn logs(
    config: &Config,
    server: &Server,
    model: Option<&str>,
    lines: usize,
) -> std::result::Result<Value, Failure> {
    let model = match model {
        Some(model) => checked_model(model).map_err(|error| Failure::Refused(error.message))?,
        None => String::new(),
    };
    let lines = lines.clamp(1, MAX_LINES);
    let text = if server.logs.is_empty() {
        match server
            .api
            .as_ref()
            .filter(|_| super::model_catalog::is_catalog(server) && !model.is_empty())
        {
            Some(api) => super::model_catalog::api_logs(config, api, &model, lines)?,
            None => {
                return Err(Failure::Refused(format!(
                    "{} has no logs command",
                    server.name
                )))
            }
        }
    } else {
        let argv = filled(&server.logs, &model, &server.name);
        run_template(config, server, &argv, Duration::from_secs(LOGS_SECS))?.stdout
    };
    let collected: Vec<String> = text.lines().map(str::to_owned).collect();
    let truncated = collected.len() > lines;
    let taken: Vec<String> = collected
        .into_iter()
        .rev()
        .take(lines)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok(
        json!({"status":"ran","server":server.name,"model":model,"lines":taken,"truncated":truncated}),
    )
}

/// Only non-secret values cross launcher and terminal boundaries.
#[derive(Debug)]
pub(crate) struct SessionSettings {
    pub env: Vec<String>,
    pub args: Vec<String>,
    pub root: String,
}

impl SessionSettings {
    pub fn environment(&self, server: &str, model: &str) -> Vec<String> {
        let mut env = self.env.clone();
        env.extend([
            format!("HGS_MODEL_SERVER={server}"),
            format!("HGS_MODEL_SERVER_MODEL={model}"),
            format!("HGS_MODEL_SERVER_ROOT={}", self.root),
        ]);
        env
    }
}

/// The provider id a session uses for its server, safe for an agent's config
/// key: `hgs-<server>`, lowercased, letters/digits/- only.
fn provider_id(server: &Server) -> String {
    format!(
        "hgs-{}",
        server
            .name
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            })
            .collect::<String>()
    )
}

/// A Codex `-c` inline table value: quoted strings with `"` and `\` escaped.
fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
pub(crate) fn session_settings(
    config: &Config,
    server_name: &str,
    agent: &str,
    model: &str,
) -> Result<SessionSettings> {
    launch_settings(config, server_name, agent, model, false)
}

pub(crate) fn launch_settings(
    config: &Config,
    server_name: &str,
    agent: &str,
    model: &str,
    dry: bool,
) -> Result<SessionSettings> {
    let server = load(config)?
        .into_iter()
        .find(|server| server.name == server_name)
        .ok_or_else(|| Error::new(1, format!("Unknown model server {server_name}")))?;
    let model = checked_model(model)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(expected) = std::env::var_os(EXPECT_ROOT) {
        std::env::remove_var(EXPECT_ROOT);
        let pin = zerus_client_core::model_servers::DirectServer {
            name: server_name.into(),
            root: expected.into_string().unwrap_or_default(),
        };
        if !pin.valid(&model)
            || !pin.matches(
                agent,
                &server.name,
                &server.base_url,
                &server.kind,
                &server.protocol,
            )
            || pin.root != root(&server)
        {
            return Err(Error::new(1, "The selected model server has changed"));
        }
    }
    let mut settings = SessionSettings {
        env: Vec::new(),
        args: Vec::new(),
        root: root(&server),
    };
    // The catalog selects an API name and window. The owner pins the root.
    let resolved =
        if super::model_catalog::is_catalog(&server) && matches!(agent, "claude" | "codex") {
            if dry {
                let (at, catalog) = super::model_catalog::cached(config, &server)
                    .ok_or_else(|| Error::new(1, "Read the catalog before previewing a launch"))?;
                Some(super::model_catalog::resolve_in(
                    &server,
                    &catalog,
                    agent,
                    &model,
                    Some(at),
                )?)
            } else {
                super::model_catalog::resolve(config, &server, agent, &model)?
            }
        } else {
            None
        };
    let model = resolved
        .as_ref()
        .map_or(model, |resolved| resolved.api_model.clone());
    let context = match &resolved {
        Some(resolved) => resolved.context,
        None => server.contexts.get(&model).copied(),
    };
    if let Some(resolved) = &resolved {
        settings
            .env
            .push(format!("HGS_MODEL_SERVER_SERVICE={}", resolved.service));
        settings
            .env
            .push(format!("HGS_MODEL_SERVER_API_MODEL={}", resolved.api_model));
        if !resolved.variant.is_empty() {
            settings
                .env
                .push(format!("HGS_MODEL_SERVER_VARIANT={}", resolved.variant));
        }
    }
    if let Some(tokens) = context {
        settings
            .env
            .push(format!("HGS_MODEL_SERVER_CONTEXT={tokens}"));
    }
    match agent {
        "claude" => {
            if resolved.is_none() && server.kind != "anthropic" {
                return Err(Error::new(
                    1,
                    "Claude Code needs an Anthropic-compatible server",
                ));
            }
            let base = resolved.as_ref().map_or_else(
                || anthropic_base(&server),
                |resolved| resolved.base_url.clone(),
            );
            settings.env.push(format!("ANTHROPIC_BASE_URL={base}"));
            for slot in [
                "ANTHROPIC_MODEL",
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                "ANTHROPIC_SMALL_FAST_MODEL",
            ] {
                settings.env.push(format!("{slot}={model}"));
            }
            settings
                .env
                .push("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1".into());
            settings.env.push("API_TIMEOUT_MS=1800000".into());
            // Claude Code assumes 200k for a model it does not know; the
            // server's own window replaces that (CLAUDE_CODE_MAX_CONTEXT_TOKENS
            // applies to an ID without claude- and [1m]).
            if let Some(tokens) = context {
                settings
                    .env
                    .push(format!("CLAUDE_CODE_MAX_CONTEXT_TOKENS={tokens}"));
            }
            // Its gateway discovery keeps only claude/anthropic IDs, so /model
            // would offer this one model: the server's list goes to a settings
            // file of this launch (the global configuration stays as it is).
            if !dry {
                if let Some(path) = picker_settings(config, &server, &model) {
                    settings
                        .args
                        .extend(["--settings".to_owned(), path.to_string_lossy().into_owned()]);
                }
            }
        }
        "codex" => {
            if resolved.is_none() && server.kind != "openai" {
                return Err(Error::new(1, "Codex needs an OpenAI-compatible server"));
            }
            // Current Codex uses the Responses API. Avoid an extra agent launch.
            let provider = provider_id(&server);
            let wire = "responses";
            let table = format!(
                "{{name={},base_url={},env_key=\"HGS_MODEL_SERVER_KEY\",wire_api=\"{wire}\"}}",
                toml_string(&server.name),
                toml_string(&resolved.as_ref().map_or_else(
                    || openai_base(&server),
                    |resolved| resolved.base_url.clone()
                )),
            );
            settings.args.extend([
                "-c".to_owned(),
                format!("model_providers.{provider}={table}"),
                "-c".to_owned(),
                format!("model_provider={provider}"),
                "--model".to_owned(),
                model.clone(),
            ]);
            if let Some(tokens) = context {
                settings
                    .args
                    .extend(["-c".to_owned(), format!("model_context_window={tokens}")]);
            }
        }
        "opencode" => {
            return Err(Error::new(
                1,
                "OpenCode is not offered for a model server; start Codex or Claude Code",
            ));
        }
        other => {
            return Err(Error::new(
                1,
                format!("A model server session starts claude or codex, not {other}"),
            ))
        }
    }
    Ok(settings)
}

/// The settings file a Claude launch on `server` passes with `--settings`: its
/// /model picker lists the server's models, the session's own first, and only
/// them (the cloud models answer nothing behind this server). Named by its
/// content, so launches with the same list share one file. None when the list
/// cannot be read within PICKER_SECS: the session still starts on its model.
pub(crate) fn picker_settings(config: &Config, server: &Server, model: &str) -> Option<PathBuf> {
    let started = std::time::Instant::now();
    // model-catalog/2: only anthropic-wire API names, with their live window.
    let catalog_names = if super::model_catalog::is_catalog(server) {
        Some(super::model_catalog::picker_names(config, server)?)
    } else {
        None
    };
    let windows: std::collections::BTreeMap<String, u64> = catalog_names
        .iter()
        .flatten()
        .filter_map(|(name, tokens)| tokens.map(|tokens| (name.clone(), tokens)))
        .collect();
    let mut names: Vec<String> = match catalog_names {
        Some(names) => names
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| checked_model(name).is_ok())
            .collect(),
        None => api_models_within(config, server, Duration::from_secs(PICKER_SECS))
            .ok()?
            .iter()
            .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
            .filter(|name| checked_model(name).is_ok())
            .collect(),
    };
    if started.elapsed() > Duration::from_secs(PICKER_SECS) {
        return None;
    }
    // The session's model first; an account launch names none.
    if !model.is_empty() {
        names.retain(|name| name != model);
        names.insert(0, model.to_owned());
    }
    if names.is_empty() {
        return None;
    }
    let options: Vec<Value> = names
        .iter()
        .map(|name| {
            let mut row =
                json!({"model": name, "description": format!("{} model server", server.name)});
            if let Some(tokens) = server.contexts.get(name).or_else(|| windows.get(name)) {
                row["description"] = json!(format!(
                    "{} model server, {}k context",
                    server.name,
                    tokens / 1000
                ));
            }
            row
        })
        .collect();
    let text =
        json!({"modelPicker": {"options": options, "replaceBuiltInOptions": true}}).to_string();
    let digest = {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(text.as_bytes());
        hash.iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let dir = config.state.join("model-servers");
    platform::private_dir(&dir).ok()?;
    let path = dir.join(format!("picker-{digest}.json"));
    storage::atomic_private(&path, &text).ok()?;
    Some(path)
}

/// `api_models` with its own time bound, for a launch that must not wait long.
fn api_models_within(
    _config: &Config,
    server: &Server,
    timeout: Duration,
) -> std::result::Result<Vec<Value>, Failure> {
    let url = models_url(server);
    let (_, body) = http_send("GET", &url, server, timeout.min(http_timeout()), None)?;
    let value: Value = serde_json::from_str(&body)
        .map_err(|_| Failure::Refused("The model list is not JSON".into()))?;
    let data = value["data"]
        .as_array()
        .or_else(|| value["models"].as_array())
        .ok_or_else(|| Failure::Refused("The model list has no data array".into()))?;
    Ok(data
        .iter()
        .take(MAX_MODELS)
        .filter_map(|model| model["id"].as_str().or_else(|| model["name"].as_str()))
        .filter(|name| checked_model(name).is_ok())
        .map(|name| json!({"name": name}))
        .collect())
}

/// Refresh generated flags, keeping the native conversation selector.
pub(super) fn resume_settings(
    config: &Config,
    binding: &Value,
    agent: &str,
    argv: &mut Vec<String>,
    dry: bool,
) -> Result<Vec<String>> {
    let name = binding["server"].as_str().unwrap_or_default();
    let model = binding["model"].as_str().unwrap_or_default();
    let settings = launch_settings(config, name, agent, model, dry)?;
    if binding["root"].as_str() != Some(&settings.root) {
        return Err(Error::new(
            1,
            "The model server address changed. Start a new session.",
        ));
    }
    let mut retained = Vec::new();
    let mut words = argv.iter().peekable();
    while let Some(word) = words.next() {
        let generated = match (agent, word.as_str()) {
            ("claude", "--settings") | ("codex", "--model" | "-m") => true,
            ("codex", "-c" | "--config") => words.peek().is_some_and(|v| {
                [
                    "model_providers.",
                    "model_provider=",
                    "model_context_window=",
                    "model=",
                ]
                .iter()
                .any(|prefix| v.starts_with(prefix))
            }),
            _ => false,
        };
        if generated {
            words.next();
        } else {
            retained.push(word.clone());
        }
    }
    retained.extend(settings.args.iter().cloned());
    *argv = retained;
    Ok(settings.environment(name, model))
}

/// Load credentials only at the native spawn boundary. The terminal, login
/// shell and supervisor never receive them in their own environment.
pub(super) fn prepare_child(
    command: &mut Command,
    record: &Value,
) -> std::result::Result<(), String> {
    let Some(binding) = record.get("model_server") else {
        return Ok(());
    };
    let config = Config::load().map_err(|error| error.message)?;
    bind_child(&config, command, binding, super::string(record, "agent"))
}

fn bind_child(
    config: &Config,
    command: &mut Command,
    binding: &Value,
    agent: &str,
) -> std::result::Result<(), String> {
    let server = load(config)
        .map_err(|e| e.message)?
        .into_iter()
        .find(|row| binding["server"] == row.name && binding["root"] == row.base_url)
        .ok_or("Model server changed before launch")?;
    // The configuration may have changed between preparing the native
    // arguments and starting the agent, even at the same address.
    let catalog = super::model_catalog::is_catalog(&server);
    if catalog != binding["api_model"].is_string()
        || (!catalog
            && !matches!(
                (agent, server.kind.as_str()),
                ("codex", "openai") | ("claude", "anthropic")
            ))
    {
        return Err("Model server changed before launch".into());
    }
    let key = if server.key.is_empty() {
        "local"
    } else {
        &server.key
    };
    for var in crate::accounts::AUTH_ENV {
        command.env_remove(var);
    }
    for var in [
        "HGS_MODEL_SERVER",
        "HGS_MODEL_SERVER_ROOT",
        "HGS_MODEL_SERVER_MODEL",
        "HGS_MODEL_SERVER_KEY",
        "HGS_MODEL_SERVER_SERVICE",
        "HGS_MODEL_SERVER_API_MODEL",
        "HGS_MODEL_SERVER_CONTEXT",
        "HGS_MODEL_SERVER_VARIANT",
    ] {
        command.env_remove(var);
    }
    match agent {
        "codex" => {
            command.env("HGS_MODEL_SERVER_KEY", key);
        }
        "claude" => {
            command
                .env("ANTHROPIC_AUTH_TOKEN", key)
                .env("ANTHROPIC_BASE_URL", anthropic_base(&server));
            let model = binding["api_model"]
                .as_str()
                .or_else(|| binding["model"].as_str())
                .ok_or("Missing model")?;
            command.env("ANTHROPIC_MODEL", model);
        }
        _ => return Err("Unsupported model server agent".into()),
    }
    Ok(())
}

pub(crate) fn dispatch(config: &Config, args: &[String]) -> Result<i32> {
    let command = args.first().map(String::as_str).unwrap_or("list");
    let servers = load(config)?;
    match command {
        "" | "list" => {
            let rows: Vec<Value> = servers.iter().map(public).collect();
            if args.iter().any(|arg| arg == "--json") {
                println!("{}", json!({"servers": rows}));
            } else if rows.is_empty() {
                println!("No model servers on this computer.");
            } else {
                for row in rows {
                    let control = ["status", "up", "down", "logs"].into_iter().filter(|key| row["command"][*key] == true).collect::<Vec<_>>().join(",");
                    println!("{}\t{}\t{}{}{}", row["name"].as_str().unwrap_or_default(), row["base_url"].as_str().unwrap_or_default(), row["kind"].as_str().unwrap_or_default(),
                        if row["ssh"].as_str().unwrap_or_default().is_empty() { String::new() } else { format!(" via {}", row["ssh"].as_str().unwrap_or_default()) },
                        if control.is_empty() { String::new() } else { format!(" [{control}]") });
                }
            }
            Ok(0)
        }
        "__up-run" => Ok(args.get(1).map_or(1, |id| up_run::run(id))),
        "up-result" => {
            let id = args.get(1).filter(|arg| !arg.starts_with('-')).ok_or_else(|| Error::new(2, "hgs model-server up-result REQUEST_ID --json"))?;
            match up_result(id) {
                Ok(value) => { println!("{value}"); Ok(0) }
                Err(failure) => fail(&failure),
            }
        }
        "variant" => {
            let usage = || Error::new(2, "hgs model-server variant SERVER MODEL VARIANT [--restart] [--yes] [--detach]");
            let positional: Vec<&String> = args.iter().skip(1).filter(|arg| !arg.starts_with('-')).collect();
            let [name, model, variant] = positional.as_slice() else { return Err(usage()) };
            let server = servers.iter().find(|server| &server.name == *name).ok_or_else(|| Error::new(1, format!("Unknown model server {name}")))?;
            let has = |flag: &str| args.iter().any(|arg| arg == flag);
            match super::model_catalog::variant(config, server, model, variant, has("--restart"), has("--yes"), has("--detach")) {
                Ok(value) => { println!("{value}"); Ok(0) }
                Err(failure) => fail(&failure),
            }
        }
        "status" | "up" | "down" | "logs" | "sessions" => {
            let name = args.get(1).filter(|arg| !arg.starts_with('-')).ok_or_else(|| Error::new(2, format!("hgs model-server {command} SERVER {}", if command == "status" { "" } else { "MODEL" })))?;
            let server = servers.iter().find(|server| &server.name == name).ok_or_else(|| Error::new(1, format!("Unknown model server {name}")))?;
            if super::model_catalog::is_catalog(server) && matches!(command, "up" | "down" | "logs") {
                if let Err(failure)=super::model_catalog::check_action(config,server,args.get(2).map(String::as_str).unwrap_or_default(),command) {
                    return fail(&failure);
                }
            }
            let json_out = args.iter().any(|arg| arg == "--json");
            let flag = |name: &str| args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1)).map(String::as_str);
            match command {
                "sessions" => match server_sessions(config, server) {
                    Ok(value) => { println!("{value}"); Ok(0) }
                    Err(failure) => fail(&failure),
                },
                "status" => match status(config, server) {
                    Ok(value) => {
                        if json_out { println!("{value}"); } else { print_status(&value); }
                        Ok(0)
                    }
                    Err(failure) => fail(&failure),
                },
                "up" => {
                    let model = args.get(2).filter(|arg| !arg.starts_with('-')).ok_or_else(|| Error::new(2, "hgs model-server up SERVER MODEL"))?;
                    match up(config, server, model, args.iter().any(|arg| arg == "--detach")) {
                        Ok(value) => { println!("{value}"); Ok(0) }
                        Err(failure) => fail(&failure),
                    }
                }
                "down" => {
                    let model = args.get(2).filter(|arg| !arg.starts_with('-')).ok_or_else(|| Error::new(2, "hgs model-server down SERVER MODEL [--yes]"))?;
                    let yes = args.iter().any(|arg| arg == "--yes");
                    match down(config, server, model, yes) {
                        Ok(value) => { println!("{value}"); Ok(0) }
                        Err(failure) => fail(&failure),
                    }
                }
                _ => {
                    let model = args.get(2).filter(|arg| !arg.starts_with('-'));
                    let lines = flag("--lines").and_then(|lines| lines.parse::<usize>().ok()).unwrap_or(200);
                    match logs(config, server, model.map(String::as_str), lines) {
                        Ok(value) => { println!("{value}"); Ok(0) }
                        Err(failure) => fail(&failure),
                    }
                }
            }
        }
        "save" | "test" => {
            let mut bytes = Vec::new();
            std::io::stdin().take(3*MAX_FILE + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > 3*MAX_FILE { return Err(Error::new(1,"Model server request is too large")) }
            let input: Value = serde_json::from_slice(super::without_bom(&bytes)).map_err(|_| Error::new(1,"Invalid model server request"))?;
            if command == "save" {
                println!("{}", save_request(config, &input)?);
                return Ok(0);
            }
            match test_request(config, &input)? {
                Ok(value) => {
                    println!("{value}");
                    Ok(0)
                }
                Err(failure) => fail(&failure),
            }
        }
        "set" => {
            let _ = servers;
            Err(Error::new(1, "The model servers are configured in Settings > Model servers; the file is model-servers.json in the private config folder"))
        }
        other => Err(Error::new(2, format!("Unknown model-server command {other}; use list, status, up, up-result, sessions, down, variant, logs, save or test"))),
    }
}

fn fail(failure: &Failure) -> Result<i32> {
    println!("{}", failure.value());
    Ok(1)
}

fn print_status(value: &Value) {
    for model in value["models"].as_array().into_iter().flatten() {
        println!(
            "{}: {}",
            model["name"].as_str().unwrap_or_default(),
            model["state"].as_str().unwrap_or_default()
        );
    }
    if value["memory"].is_object() {
        println!(
            "memory: {}/{}",
            value["memory"]["free"], value["memory"]["total"]
        );
    }
    for line in value["raw"].as_array().into_iter().flatten() {
        println!("{}", line.as_str().unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener};

    fn config(dir: &std::path::Path) -> Config {
        Config {
            home: dir.display().to_string(),
            dir: dir.to_path_buf(),
            state: dir.join("state"),
            selves: Vec::new(),
            peers: Vec::new(),
            base_peers: Vec::new(),
            peers_from_environment: false,
            machines: std::collections::BTreeMap::new(),
            tab: false,
            tab_colors: String::new(),
        }
    }

    fn server() -> Server {
        checked(Server {
            name: "lab".into(),
            base_url: "http://127.0.0.1:8080".into(),
            kind: "openai".into(),
            key: "sk-test".into(),
            ssh: String::new(),
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn credentials_require_encrypted_transport_and_are_blocked_in_echoes() {
        let mut row = server();
        row.base_url = "http://192.0.2.1:8080".into();
        assert!(checked(row.clone()).is_err());
        row.key.clear();
        assert!(checked(row.clone()).is_ok());
        row.protocol = CATALOG_PROTOCOL.into();
        row.api = Some(CatalogApi {
            base_url: "http://example.invalid".into(),
            key: "xyz".into(),
        });
        assert!(checked(row).is_err());
        assert!(check_key_transport("http://[::1]:8000", "xyz").is_ok());
        assert!(check_key_transport("http://127.0.0.1.invalid", "xyz").is_err());
        assert!(echoes_key(r#"{"log":"xyz"}"#, "xyz"));
        assert!(echoes_key(r#"{"log":["x\u0079z"]}"#, "xyz"));
        assert!(echoes_key(r#"{"x\u0079z":0}"#, "xyz"));
        assert!(!echoes_key(r#"{"log":"safe"}"#, "xyz"));
    }

    /// Settings saves the whole list through `save --json`: a
    /// server without `key` keeps the one stored under its previous name,
    /// `null` removes it, errors name the server and field, nothing returns a
    /// key, and only you save it.
    #[test]
    fn settings_refuse_stale_writes_and_never_move_keys_or_execute_unsaved_commands() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        super::super::with_test_state_root(dir.path(), || {
            save(&config, &[server()]).unwrap();
            assert!(
                save_request(&config, &json!({"by":"human","servers":[],"expected":[]})).is_err()
            );
            let mut row = json!({"name":"lab","was":"lab","kind":"openai","base_url":"https://other.invalid"});
            row["status"] = json!(["never-run"]);
            assert!(test_server(&row, &load(&config).unwrap()).is_err());
            row["status"] = json!([]);
            save_request(&config, &json!({"by":"human","servers":[row]})).unwrap();
            assert!(load(&config).unwrap()[0].key.is_empty());
            for url in [
                "http://server:0",
                "http://server:65536",
                "https://host/aa\rbb",
                "http://x/../y",
            ] {
                assert!(!checked_base_url(url), "{url}");
            }
            assert!(checked_model("../other").is_err());
            assert!(checked_model("/other").is_err());
        });
    }

    #[test]
    fn settings_save_keeps_or_removes_the_key_and_never_returns_it() {
        let dir = tempfile::tempdir().unwrap();
        // The test process may run inside an agent session; save is the owner's.
        crate::state::with_test_state_root(dir.path(), || {
            let config = config(dir.path());
            save(&config, &[server()]).unwrap();
            let human = |servers: Value| json!({"by": "human", "servers": servers});
            // Renamed, its key kept through `was`; a second one added without a key.
            let saved = save_request(&config, &human(json!([
                {"was": "lab", "name": "lab-a", "base_url": "http://127.0.0.1:8080", "kind": "openai",
                 "status": ["serve", "status"], "down": ["serve", "down", "{model}"]},
                {"name": "gate", "base_url": "https://gate.example/v1", "kind": "anthropic"}
            ]))).unwrap();
            assert_eq!(saved["status"], "saved");
            assert!(!saved.to_string().contains("sk-test"), "{saved}");
            assert_eq!(saved["servers"][0]["key"], true);
            assert_eq!(
                saved["servers"][0]["argv"]["down"],
                json!(["serve", "down", "{model}"])
            );
            let found = load(&config).unwrap();
            assert_eq!(
                (found[0].name.as_str(), found[0].key.as_str()),
                ("lab-a", "sk-test")
            );
            assert_eq!(
                (found[1].name.as_str(), found[1].key.as_str()),
                ("gate", "")
            );
            // A new key replaces it; null removes it.
            save_request(&config, &human(json!([{"was": "lab-a", "name": "lab-a", "base_url": "http://127.0.0.1:8080", "kind": "openai", "key": "sk-new"}]))).unwrap();
            assert_eq!(load(&config).unwrap()[0].key, "sk-new");
            save_request(&config, &human(json!([{"was": "lab-a", "name": "lab-a", "base_url": "http://127.0.0.1:8080", "kind": "openai", "key": null}]))).unwrap();
            assert_eq!(load(&config).unwrap()[0].key, "");
            // Errors name the server and the field; nothing is written.
            let refused =
                |servers: Value| save_request(&config, &human(servers)).unwrap_err().message;
            let error = refused(json!([{"name": "bad", "base_url": "ftp://x", "kind": "openai"}]));
            assert!(error.starts_with("Server bad: The API URL"), "{error}");
            let error = refused(
                json!([{"name": "bad", "base_url": "http://x", "kind": "openai", "colour": "red"}]),
            );
            assert!(error.starts_with("Server bad: invalid field"), "{error}");
            let error = refused(
                json!([{"name": "x", "base_url": "http://x", "kind": "openai"}, {"name": "x", "base_url": "http://y", "kind": "openai"}]),
            );
            assert!(error.contains("Server x: name is already used"), "{error}");
            let error = refused(
                json!([{"name": "x", "base_url": "http://x", "kind": "openai", "up": ["serve", "up"]}]),
            );
            assert!(error.starts_with("Server x: The up command"), "{error}");
            assert_eq!(load(&config).unwrap().len(), 1);
            // Only you: no "by":"human", nothing saved.
            let error = save_request(&config, &json!({"servers": []}))
                .unwrap_err()
                .message;
            assert!(error.contains("by"), "{error}");
            assert_eq!(load(&config).unwrap().len(), 1);
        });
    }

    /// `test --json` reads status once for an unsaved server;
    /// the stored key of `was` is used only while the root stays the same, so a
    /// test can never send it to another listener, and nothing is written.
    #[test]
    fn settings_test_never_reuses_the_key_for_another_root() {
        fn answer(
            port: u16,
        ) -> (
            std::sync::Arc<std::sync::Mutex<String>>,
            std::thread::JoinHandle<()>,
        ) {
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let heard = seen.clone();
            let handle = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 4096];
                let read = stream.read(&mut buffer).unwrap();
                *heard.lock().unwrap() = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let body = r#"{"data":[{"id":"small"},{"id":"large"}]}"#;
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            (seen, handle)
        }
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        // A stored server on a root of its own, with its key.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = listener.local_addr().unwrap().port();
        drop(listener);
        let mut stored = server();
        stored.base_url = format!("http://127.0.0.1:{root}");
        save(&config, &[stored.clone()]).unwrap();
        let before = std::fs::read(path(&config)).unwrap();
        // The same root keeps the stored key.
        let (seen, handle) = answer(root);
        let value = test_request(&config, &json!({"was": "lab", "name": "lab-edit", "base_url": format!("http://127.0.0.1:{root}"), "kind": "openai"}))
            .unwrap()
            .unwrap();
        handle.join().unwrap();
        assert_eq!(value["source"], "api");
        assert_eq!(value["models"].as_array().unwrap().len(), 2);
        assert!(
            seen.lock().unwrap().contains("Bearer sk-test"),
            "the stored key of `was` is used for the same root"
        );
        // Another root gets no key at all.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let other_root = listener.local_addr().unwrap().port();
        drop(listener);
        let (seen, handle) = answer(other_root);
        let value = test_request(&config, &json!({"was": "lab", "name": "lab-edit", "base_url": format!("http://127.0.0.1:{other_root}"), "kind": "openai"}))
            .unwrap()
            .unwrap();
        handle.join().unwrap();
        assert_eq!(value["source"], "api");
        assert!(
            !seen
                .lock()
                .unwrap()
                .to_ascii_lowercase()
                .contains("authorization"),
            "another root never sees the stored key"
        );
        assert_eq!(
            std::fs::read(path(&config)).unwrap(),
            before,
            "a test writes nothing"
        );
        // A refused field is an error, not a status.
        assert!(test_request(
            &config,
            &json!({"name": "x", "base_url": "nope", "kind": "openai"})
        )
        .unwrap_err()
        .message
        .starts_with("Server x:"));
    }

    #[test]
    fn servers_come_from_the_private_file_and_list_hides_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        assert!(
            load(&config).unwrap().is_empty(),
            "a missing configuration lists none"
        );
        save(&config, &[server()]).unwrap();
        let found = load(&config).unwrap();
        assert_eq!(found, [server()]);
        let row = public(&found[0]);
        assert_eq!(row["name"], "lab");
        assert_eq!(row["key"], true, "list says a key is set");
        assert!(
            !row.to_string().contains("sk-test"),
            "the key is never shown: {row}"
        );
        #[cfg(windows)]
        assert!(platform::verify_private(&path(&config), platform::Private::File).unwrap());
        // https is accepted and saved: many LAN gateways serve TLS only.
        let mut https = server();
        https.base_url = "https://192.0.2.10:8443/api".into();
        assert_eq!(checked(https.clone()).unwrap(), https);
        save(&config, &[https.clone()]).unwrap();
        assert_eq!(load(&config).unwrap(), [https]);
        save(&config, &[server()]).unwrap();
        // Invalid fields are refused before anything is written.
        let broken = |change: &dyn Fn(&mut Server)| {
            let mut server = server();
            change(&mut server);
            checked(server).unwrap_err().to_string()
        };
        assert!(broken(&|s| s.name = "a b".into()).contains("server name"));
        assert!(broken(&|s| s.base_url = "ftp://lab".into()).contains("http://"));
        assert!(broken(&|s| s.base_url = "https://user:key@lab".into()).contains("http://"));
        assert!(broken(&|s| s.kind = "grpc".into()).contains("openai or anthropic"));
        assert!(broken(&|s| s.ssh = "-oProxyCommand".into()).contains("SSH host"));
        assert!(broken(&|s| s.up = vec!["serve".into(), "up".into()]).contains("{model}"));
        assert!(broken(&|s| s.up = vec!["serve".into(), "{host}".into()]).contains("placeholder"));
    }

    #[test]
    fn redirects_and_reflected_credentials_do_not_leave_the_client() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let location = target.local_addr().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut server = server();
        server.base_url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut size = 0;
            while !request[..size].ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut request[size..]).unwrap();
                assert!(read > 0, "missing or oversized HTTP request headers");
                size += read;
            }
            assert!(request[..size].starts_with(b"GET /v1/models "));
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: http://{location}/next\r\nConnection: close\r\n\r\nsk-test").unwrap();
        });
        let error = status(&config, &server).unwrap_err();
        handle.join().unwrap();
        assert!(!error.detail().contains("sk-test"));
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn a_status_command_runs_with_argv_and_reads_the_contract_or_the_lines() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        server.ssh = "labhost".into();
        server.status = vec!["serve".into(), "status".into()];
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = seen.clone();
        set_fake_command(Some(Box::new(
            move |server: &Server, argv: &[String], _| {
                record
                    .borrow_mut()
                    .push((server.name.clone(), server.ssh.clone(), argv.to_vec()));
                Ok(Run { code: Some(0), stdout: r#"{"models":[{"name":"small","state":"RUNNING"}],"memory":{"free":12.5,"total":64}}"#.into(), stderr: String::new() })
            },
        )));
        let value = status(&config, &server).unwrap();
        assert_eq!(value["source"], "command");
        assert_eq!(value["models"], json!([{"name":"small","state":"running"}]));
        assert_eq!(value["memory"], json!({"free":12.5,"total":64.0}));
        assert_eq!(
            *seen.borrow(),
            [(
                "lab".to_owned(),
                "labhost".to_owned(),
                vec!["serve".to_owned(), "status".to_owned()]
            )]
        );
        // The command reaches the server over hgs's SSH transport: BatchMode,
        // the host, and the argv as one quoted remote command.
        let ssh = ssh_argv(&config, &server, &["serve".to_owned(), "status".to_owned()]);
        assert!(ssh.iter().any(|arg| arg == "BatchMode=yes"), "{ssh:?}");
        assert!(
            ssh.iter().any(|arg| arg == "-n"),
            "the client reads no stdin: {ssh:?}"
        );
        assert!(ssh.contains(&"labhost".to_owned()), "{ssh:?}");
        assert_eq!(ssh.last().unwrap(), "serve status", "{ssh:?}");
        // The line format, an unknown line kept raw, a memory line, and a model
        // name with tags (N7: split at the last ": ").
        set_fake_command(Some(Box::new(|_: &Server, _: &[String], _| {
            Ok(Run {
                code: Some(0),
                stdout: "small: ready\ncoder-a:q4: running\nqueue depth 3\nmemory: 8/32 GB\n"
                    .into(),
                stderr: String::new(),
            })
        })));
        let value = status(&config, &server).unwrap();
        assert_eq!(
            value["models"],
            json!([{"name":"small","state":"ready"},{"name":"coder-a:q4","state":"running"}])
        );
        assert_eq!(value["memory"], json!({"free":8.0,"total":32.0}));
        assert_eq!(value["raw"], json!(["queue depth 3"]));
        // A Russian memory line reads the same.
        set_fake_command(Some(Box::new(|_: &Server, _: &[String], _| {
            Ok(Run {
                code: Some(0),
                stdout: "small: выключена\nСвободно памяти: 43.6 ГиБ из 121.6\n".into(),
                stderr: String::new(),
            })
        })));
        let value = status(&config, &server).unwrap();
        assert_eq!(value["memory"], json!({"free":43.6,"total":121.6}));
        assert_eq!(
            value["models"],
            json!([{"name":"small","state":"выключена"}])
        );
        // A refusal and an unreachable host are distinct.
        set_fake_command(Some(Box::new(|_: &Server, _: &[String], _| {
            Err(Failure::Refused("no such model".into()))
        })));
        assert_eq!(status(&config, &server).unwrap_err().kind(), "refused");
        set_fake_command(Some(Box::new(|_: &Server, _: &[String], _| {
            Err(Failure::Unreachable("ssh: connect refused".into()))
        })));
        assert_eq!(status(&config, &server).unwrap_err().kind(), "unreachable");
        set_fake_command(None);
    }

    #[test]
    fn a_read_only_server_lists_its_models_over_http() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"data\":[{\"id\":\"small\"},{\"id\":\"big\"}]}").unwrap();
        });
        let mut server = server();
        server.base_url = format!("http://127.0.0.1:{port}");
        let value = status(&config, &server).unwrap();
        handle.join().unwrap();
        assert_eq!(value["source"], "api");
        assert_eq!(
            value["models"],
            json!([{"name":"small","state":"available"},{"name":"big","state":"available"}])
        );
    }

    #[test]
    fn http_failures_are_distinct_and_never_retried() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        // Unauthorized.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
        });
        let mut server = server();
        server.base_url = format!("http://127.0.0.1:{port}");
        assert_eq!(status(&config, &server).unwrap_err().kind(), "unauthorized");
        handle.join().unwrap();
        // Refused (HTTP 500).
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nboom")
                .unwrap();
        });
        server.base_url = format!("http://127.0.0.1:{port}");
        assert_eq!(status(&config, &server).unwrap_err().kind(), "refused");
        handle.join().unwrap();
        // Timed out: the port is open but never answers.
        set_http_timeout(Some(Duration::from_millis(300)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_secs(2));
        });
        server.base_url = format!("http://127.0.0.1:{port}");
        let failure = status(&config, &server).unwrap_err();
        assert_eq!(failure.kind(), "timed_out");
        handle.join().unwrap();
        set_http_timeout(None);
        // Unreachable: a port nothing listens on.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        server.base_url = format!("http://127.0.0.1:{port}");
        assert_eq!(status(&config, &server).unwrap_err().kind(), "unreachable");
    }

    #[test]
    fn up_down_and_logs_are_bounded_and_ask_first() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        server.up = vec![
            "serve".into(),
            "up".into(),
            "--name".into(),
            "{model}".into(),
        ];
        server.down = vec!["serve".into(), "down".into(), "{model}".into()];
        server.logs = vec!["serve".into(), "logs".into(), "{model}".into()];
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Vec<String>>::new()));
        let record = seen.clone();
        set_fake_command(Some(Box::new(move |_: &Server, argv: &[String], _| {
            record.borrow_mut().push(argv.to_vec());
            Ok(Run {
                code: Some(0),
                stdout: (0..100)
                    .map(|n| format!("line {n}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
                stderr: String::new(),
            })
        })));
        // A model name with shell syntax never reaches the command.
        assert!(
            up(&config, &server, "small; rm -rf /", false)
                .unwrap_err()
                .kind()
                == "refused"
        );
        let started = up(&config, &server, "small", false).unwrap();
        assert_eq!(
            (started["status"].as_str(), started["model"].as_str()),
            (Some("ran"), Some("small"))
        );
        assert_eq!(seen.borrow()[0], ["serve", "up", "--name", "small"]);
        // down asks first and says so, and only --yes runs it.
        let asked = down(&config, &server, "small", false).unwrap();
        assert_eq!(asked["status"], "confirm");
        assert!(asked["note"].as_str().unwrap().contains("shared"));
        assert_eq!(seen.borrow().len(), 1, "nothing ran on the question");
        let ran = down(&config, &server, "small", true).unwrap();
        assert_eq!(
            (ran["status"].as_str(), seen.borrow().len()),
            (Some("ran"), 2)
        );
        // logs keeps the last lines only, and says it was truncated.
        let logs_value = logs(&config, &server, Some("small"), 3).unwrap();
        assert_eq!(
            logs_value["lines"],
            json!(["line 97", "line 98", "line 99"])
        );
        assert_eq!(logs_value["truncated"], true);
        set_fake_command(None);
    }

    #[test]
    fn a_detached_up_runs_with_the_time_limit() {
        let dir = tempfile::tempdir().unwrap();
        crate::state::with_test_state_root(dir.path(), || {
            let config = config(&dir.path().join("config"));
            std::fs::create_dir_all(&config.dir).unwrap();
            let mut server = server();
            server.up = vec!["serve".into(), "up".into(), "{model}".into()];
            server.up_minutes = 7;
            if server.up[0] == "serve" {
                server.up[0] = dir.path().join("missing-command").display().to_string();
            }
            up_run::INLINE_RUNNER.with(|flag| flag.set(true));
            let started = up(&config, &server, "small", true).unwrap();
            assert_eq!(started["status"], "started");
            assert_eq!(started["timeout_minutes"], 7);
            let id = started["request_id"].as_str().unwrap();
            assert!(uuid::Uuid::parse_str(id).is_ok(), "{id}");
            let record = up_run::record(id).unwrap();
            assert_eq!(record["label"], "up lab small");
            assert_eq!(record["timeout_secs"], 7 * 60);
            up_run::INLINE_RUNNER.with(|flag| flag.set(false));
        });
    }

    #[test]
    fn a_detached_ups_outcome_is_read_by_its_request_id_and_only_its_own() {
        let dir = tempfile::tempdir().unwrap();
        crate::state::with_test_state_root(dir.path(), || {
            let config = config(&dir.path().join("config"));
            std::fs::create_dir_all(&config.dir).unwrap();
            let mut server = server();
            #[cfg(windows)]
            let failing = vec![
                "cmd.exe".to_owned(),
                "/C".to_owned(),
                "echo loading {model} failed& exit 3".to_owned(),
            ];
            #[cfg(not(windows))]
            let failing = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "echo loading {model} failed; exit 3".to_owned(),
            ];
            server.up = failing;
            if server.up[0] == "serve" {
                server.up[0] = dir.path().join("missing-command").display().to_string();
            }
            up_run::INLINE_RUNNER.with(|flag| flag.set(true));
            let started = up(&config, &server, "small", true).unwrap();
            up_run::INLINE_RUNNER.with(|flag| flag.set(false));
            let id = started["request_id"].as_str().unwrap();
            // The run's real outcome, not only that it started.
            let done = up_result(id).unwrap();
            assert_eq!(
                (done["status"].as_str(), done["exit"].as_i64()),
                (Some("ran"), Some(3)),
                "{done}"
            );
            assert_eq!(
                (done["server"].as_str(), done["model"].as_str()),
                (Some("lab"), Some("small"))
            );
            assert!(
                done["tail"]
                    .as_str()
                    .unwrap()
                    .contains("loading small failed"),
                "{done}"
            );
            assert_eq!(done["timed_out"], false);
            // An unknown id, a malformed one and another kind of run are refused alike.
            for other in ["55555555-5555-4555-8555-555555555555", "../builds", ""] {
                assert!(
                    matches!(up_result(other), Err(Failure::Refused(_))),
                    "{other}"
                );
            }
        });
    }

    #[test]
    fn a_status_keeps_a_models_since_when_it_is_a_time() {
        let parsed = parse_status(
            r#"{"models":[{"name":"a","state":"running","since":1761800000},
            {"name":"b","state":"running","since":"2026-10-30T09:12:00+04:00"},
            {"name":"c","state":"loading","since":"after lunch"},{"name":"d","state":"stopped","since":-5}]}"#,
        );
        assert_eq!(
            json!(parsed.models),
            json!([
            {"name":"a","state":"running","since":1761800000.0},
            {"name":"b","state":"running","since":1793337120.0},
            {"name":"c","state":"loading"},{"name":"d","state":"stopped"}])
        );
    }

    #[test]
    fn sessions_on_a_server_are_named_with_their_model() {
        let records = vec![
            (
                "codex/orbit/a".to_owned(),
                json!({"agent":"codex","model_server":{"server":"lab","model":"coder-a"}}),
            ),
            ("claude/orbit/b".to_owned(), json!({"agent":"claude"})),
            (
                "codex/orbit/c".to_owned(),
                json!({"agent":"codex","model_server":{"server":"other","model":"coder-a"}}),
            ),
            (
                "codex/orbit/d".to_owned(),
                json!({"agent":"codex","model_server":{"server":"lab","model":"chat-general"}}),
            ),
        ];
        assert_eq!(
            json!(sessions_using("lab", records.into_iter())),
            json!([
            {"name":"codex/orbit/a","model":"coder-a"},{"name":"codex/orbit/d","model":"chat-general"}])
        );
    }

    #[test]
    fn both_base_url_spellings_derive_the_same_urls() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        server.base_url = "http://127.0.0.1:8080/v1".into();
        let with_v1 = checked(server.clone()).unwrap();
        assert_eq!(
            with_v1.base_url, "http://127.0.0.1:8080",
            "the root is stored, not /v1"
        );
        assert_eq!(models_url(&with_v1), "http://127.0.0.1:8080/v1/models");
        assert_eq!(openai_base(&with_v1), "http://127.0.0.1:8080/v1");
        assert_eq!(
            anthropic_base(&with_v1),
            "http://127.0.0.1:8080",
            "Claude Code appends /v1/messages"
        );
        save(&config, &[with_v1]).unwrap();
        // A root spelling derives the same URLs and the same session settings.
        let mut root = server;
        root.base_url = "http://127.0.0.1:8080".into();
        let root = checked(root).unwrap();
        assert_eq!(models_url(&root), models_url(&load(&config).unwrap()[0]));
        let codex = session_settings(&config, "lab", "codex", "small").unwrap();
        assert!(
            codex.args[1].contains("base_url=\"http://127.0.0.1:8080/v1\""),
            "{:?}",
            codex.args
        );
        assert!(!codex.args[1].contains("/v1/v1"), "{:?}", codex.args);
        let mut anthropic = load(&config).unwrap()[0].clone();
        anthropic.kind = "anthropic".into();
        save(&config, &[anthropic]).unwrap();
        let claude = launch_settings(&config, "lab", "claude", "small", true).unwrap();
        assert!(
            claude
                .env
                .iter()
                .any(|line| line == "ANTHROPIC_BASE_URL=http://127.0.0.1:8080"),
            "{:?}",
            claude.env
        );
    }

    /// a Claude session on a gateway offered one model in
    /// /model and assumed a 200k window. The server's models fill the picker of
    /// that launch, and a model's configured window reaches the agent.
    #[test]
    fn a_claude_launch_lists_the_servers_models_and_each_agent_gets_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let body = r#"{"data":[{"id":"coder"},{"id":"small"},{"id":"-rf"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let mut server = server();
        server.kind = "anthropic".into();
        server.base_url = format!("http://127.0.0.1:{port}");
        server.contexts.insert("small".into(), 131072);
        save(&config, &[checked(server.clone()).unwrap()]).unwrap();
        let claude = session_settings(&config, "lab", "claude", "small").unwrap();
        handle.join().unwrap();
        assert!(
            claude
                .env
                .contains(&"CLAUDE_CODE_MAX_CONTEXT_TOKENS=131072".to_owned()),
            "{:?}",
            claude.env
        );
        assert_eq!(claude.args[0], "--settings", "{:?}", claude.args);
        let picker: Value =
            serde_json::from_str(&std::fs::read_to_string(&claude.args[1]).unwrap()).unwrap();
        let models: Vec<&str> = picker["modelPicker"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["model"].as_str().unwrap())
            .collect();
        assert_eq!(
            models,
            ["small", "coder"],
            "the session's model first; a dash name is never offered"
        );
        assert_eq!(picker["modelPicker"]["replaceBuiltInOptions"], true);
        // Codex takes the window as its own setting; a model without one sets nothing.
        let mut codex_server = server.clone();
        codex_server.kind = "openai".into();
        save(&config, &[checked(codex_server).unwrap()]).unwrap();
        let codex = session_settings(&config, "lab", "codex", "small").unwrap();
        assert!(
            codex
                .args
                .windows(2)
                .any(|pair| pair == ["-c", "model_context_window=131072"]),
            "{:?}",
            codex.args
        );
        assert!(!session_settings(&config, "lab", "codex", "coder")
            .unwrap()
            .args
            .iter()
            .any(|arg| arg.contains("model_context_window")));
        // An unreachable list leaves only the picker out: the session still starts.
        set_http_timeout(Some(Duration::from_millis(300)));
        let mut gone = server.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        gone.base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        drop(listener);
        save(&config, &[checked(gone).unwrap()]).unwrap();
        let claude = session_settings(&config, "lab", "claude", "small").unwrap();
        set_http_timeout(None);
        assert!(
            !claude.args.iter().any(|arg| arg == "--settings"),
            "{:?}",
            claude.args
        );
        // A window outside the bounds, or for no valid model, is refused.
        let mut bad = server.clone();
        bad.contexts.insert("small".into(), 12);
        assert!(checked(bad)
            .unwrap_err()
            .message
            .contains("4096 to 10000000"));
        let mut bad = server;
        bad.contexts.insert("-rf".into(), 131072);
        assert!(checked(bad).is_err());
    }

    #[test]
    fn model_names_with_colons_are_kept_whole_and_dash_names_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        // N7: the last ": " separates the state, so a tag stays in the name.
        let parsed = parse_status("coder-a:q4: running\n-rf: running\ncoder: stopped\n");
        assert_eq!(
            json!(parsed.models),
            json!([{"name":"coder-a:q4","state":"running"},{"name":"coder","state":"stopped"}])
        );
        assert_eq!(
            parsed.raw,
            vec!["-rf: running".to_owned()],
            "a leading dash is offered by no model list"
        );
        // L3: a leading '-' is refused and never offered.
        assert!(checked_model("-rf").is_err());
        assert!(checked_model("coder-a:q4").is_ok());
        let mut server = server();
        server.down = vec!["serve".into(), "down".into(), "{model}".into()];
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Vec<String>>::new()));
        let record = seen.clone();
        set_fake_command(Some(Box::new(move |_: &Server, argv: &[String], _| {
            record.borrow_mut().push(argv.to_vec());
            Ok(Run {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            })
        })));
        down(&config, &server, "coder-a:q4", true).unwrap();
        assert_eq!(
            seen.borrow()[0],
            ["serve", "down", "coder-a:q4"],
            "Down targets the tagged model exactly"
        );
        assert!(down(&config, &server, "-rf", true).is_err());
        assert_eq!(
            seen.borrow().len(),
            1,
            "the leading dash never reaches a template"
        );
        set_fake_command(None);
    }

    #[test]
    fn ssh_commands_use_hgs_transport_and_refuse_a_disabled_machine() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        std::fs::create_dir_all(&config.dir).unwrap();
        let mut server = server();
        server.ssh = "labhost".into();
        server.status = vec!["serve".into(), "status".into()];
        let ssh = ssh_argv(&config, &server, &["serve".to_owned(), "status".to_owned()]);
        assert!(ssh.iter().any(|arg| arg == "-n"), "no stdin: {ssh:?}");
        assert!(ssh.iter().any(|arg| arg == "BatchMode=yes"));
        let mut config = config;
        config.machines.insert(
            server.ssh.clone(),
            crate::machines::Connection {
                enabled: false,
                ..Default::default()
            },
        );
        assert!(check_transport(&config, &server).is_err());
    }

    #[test]
    fn a_detached_up_starts_an_argv_and_an_ssh_argv_without_a_shell_line() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        server.up = vec!["serve".into(), "up".into(), "{model}".into()];
        server.up_minutes = 7;
        // Local: the template's argv itself.
        assert_eq!(
            detached_argv(
                &config,
                &server,
                &["serve".into(), "up".into(), "small".into()]
            ),
            ["serve", "up", "small"]
        );
        // Over SSH: hgs's ssh argv, one argument per element, no shell line.
        let mut remote = server.clone();
        remote.ssh = "labhost".into();
        let argv = detached_argv(
            &config,
            &remote,
            &["serve".into(), "up".into(), "small".into()],
        );
        assert!(
            argv.iter().any(|arg| arg == "-n") && argv.contains(&"labhost".to_owned()),
            "{argv:?}"
        );
        assert_eq!(
            argv.last().unwrap(),
            "serve up small",
            "the remote argv is one quoted word"
        );
        crate::state::with_test_state_root(dir.path(), || {
            std::fs::create_dir_all(&config.dir).unwrap();
            if server.up[0] == "serve" {
                server.up[0] = dir.path().join("missing-command").display().to_string();
            }
            up_run::INLINE_RUNNER.with(|flag| flag.set(true));
            let started = up(&config, &server, "small", true).unwrap();
            assert_eq!(started["status"], "started");
            let id = started["request_id"].as_str().unwrap();
            let record = up_run::record(id).unwrap();
            assert_eq!(record["status"], "ran");
            assert_ne!(up_run::run(id), 0, "a receipt cannot replay a launch");
            assert_eq!(record["timeout_secs"], 7 * 60);
            up_run::INLINE_RUNNER.with(|flag| flag.set(false));
        });
    }

    #[test]
    fn a_direct_launch_rechecks_the_protocol_before_binding_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut row = server();
        let mut binding = json!({"server":"lab","model":"small","root":row.base_url});
        let mut command = Command::new("codex");
        row.kind = "anthropic".into();
        save(&config, &[row.clone()]).unwrap();
        assert!(bind_child(&config, &mut command, &binding, "codex").is_err());
        row.kind = "openai".into();
        row.protocol = CATALOG_PROTOCOL.into();
        row.catalog = vec!["list".into()];
        save(&config, &[row.clone()]).unwrap();
        assert!(bind_child(&config, &mut command, &binding, "codex").is_err());
        assert_eq!(command.get_envs().count(), 0);
        binding["api_model"] = json!("resolved");
        assert!(bind_child(&config, &mut command, &binding, "codex").is_ok());
        save(&config, &[server()]).unwrap();
        assert!(bind_child(&config, &mut command, &binding, "codex").is_err());
    }

    #[test]
    fn a_resume_reapplies_the_provider_and_refuses_a_rebound_server() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        save(&config, &[server.clone()]).unwrap();
        let binding = json!({"server":"lab","model":"small","root":server.base_url});
        let mut argv = vec!["codex".to_string(), "resume".into(), "id".into()];
        argv.extend(
            session_settings(&config, "lab", "codex", "small")
                .unwrap()
                .args,
        );
        let mut command = Command::new("codex");
        bind_child(&config, &mut command, &binding, "codex").unwrap();
        assert!(command
            .get_envs()
            .any(|(k, v)| k == "HGS_MODEL_SERVER_KEY" && v == Some("sk-test".as_ref())));
        server.contexts.insert("small".into(), 131072);
        save(&config, &[server.clone()]).unwrap();
        resume_settings(&config, &binding, "codex", &mut argv, false).unwrap();
        assert_eq!(&argv[..3], ["codex", "resume", "id"]);
        assert_eq!(argv.iter().filter(|v| *v == "--model").count(), 1);
        assert!(argv.contains(&"model_context_window=131072".to_string()));
        assert!(!argv.join(" ").contains("sk-test"));
        server.base_url = "https://other.invalid".into();
        save(&config, &[server]).unwrap();
        assert!(resume_settings(&config, &binding, "codex", &mut argv, false).is_err());
        assert!(bind_child(&config, &mut command, &binding, "codex").is_err());
        save(&config, &[]).unwrap();
        assert!(resume_settings(&config, &binding, "codex", &mut argv, false).is_err());
    }

    #[test]
    fn a_session_gets_its_own_provider_settings_and_writes_no_global_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let mut server = server();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        server.base_url = format!("http://127.0.0.1:{port}");
        server.kind = "openai".into();
        save(&config, &[server.clone()]).unwrap();
        let before = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        // Codex: a session-scoped custom provider, never its built-in OpenAI
        // provider or the ChatGPT login (N6). The key travels as the provider's
        // env_key, kept off every command line (N3).
        let codex = session_settings(&config, "lab", "codex", "small").unwrap();
        assert!(
            codex.env.is_empty(),
            "no global OpenAI variables: {:?}",
            codex.env
        );
        assert!(!format!("{codex:?}").contains("sk-test"));
        assert_eq!(codex.args[0], "-c");
        assert!(
            codex.args[1].starts_with(&format!(
                "model_providers.hgs-lab={{name=\"lab\",base_url=\"http://127.0.0.1:{port}/v1\""
            )),
            "{:?}",
            codex.args
        );
        assert!(codex.args[1].contains("env_key=\"HGS_MODEL_SERVER_KEY\""));
        assert!(codex.args[1].contains("wire_api=\"responses\""));
        assert_eq!(
            &codex.args[2..],
            ["-c", "model_provider=hgs-lab", "--model", "small"]
        );
        // N1: OpenCode has no per-session provider; it is not offered.
        let error = session_settings(&config, "lab", "opencode", "small")
            .unwrap_err()
            .to_string();
        assert!(error.contains("OpenCode is not offered"), "{error}");
        // Anthropic-compatible settings for Claude Code: the root, and the
        // token only in the secret set.
        let mut anthropic = server.clone();
        anthropic.kind = "anthropic".into();
        save(&config, &[anthropic]).unwrap();
        let claude = launch_settings(&config, "lab", "claude", "small", true).unwrap();
        assert!(
            claude
                .env
                .iter()
                .any(|line| line == &format!("ANTHROPIC_BASE_URL=http://127.0.0.1:{port}")),
            "{:?}",
            claude.env
        );
        assert!(!format!("{claude:?}").contains("sk-test"));
        assert!(claude
            .env
            .iter()
            .any(|line| line == "ANTHROPIC_MODEL=small"));
        assert!(claude.args.is_empty());
        // The agents' kinds must match the server's.
        assert!(session_settings(&config, "lab", "codex", "small")
            .unwrap_err()
            .to_string()
            .contains("OpenAI"));
        let after = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(
            before, after,
            "only the configuration file exists: no global agent settings"
        );
    }
}
