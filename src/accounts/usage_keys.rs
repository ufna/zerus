//! The private store of usage keys and the source table that names each once.
use super::*;
use std::io::{IsTerminal, Read};

/// One usage key source: what it is called, the one host its key is sent to,
/// how its replies are read, and which native agent providers spend its plan.
pub(crate) struct Source {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) vendor: &'static str,
    pub(super) host: &'static str,
    pub(super) parser: fn(&[u8]) -> Option<Value>,
    pub(super) refusal: fn(&[u8]) -> Option<String>,
    pub(super) providers: &'static [&'static str],
}

// Each source once, in the order a listing shows them. The request itself
// stays in `zai_usage::{http_from, url, get}`; the two function columns are
// the readers a row's replies go through, and what a second row supplies.
static SOURCES: [Source; 1] = [Source {
    id: zai_usage::SOURCE,
    name: "Z.ai GLM Coding Plan",
    vendor: "Z.ai",
    host: "https://api.z.ai",
    parser: zai_usage::parse,
    refusal: zai_usage::refusal,
    providers: &["zai-coding-plan"],
}];

// The source the table names `id`, or None for any other id.
pub(super) fn source(id: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|source| source.id == id)
}

// The error an id outside the table answers, naming the sources there are.
fn unknown_source() -> Error {
    Error::new(
        1,
        format!(
            "Choose a usage key source: {}.",
            SOURCES
                .iter()
                .map(|source| source.id)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
}

// A saved usage key. The label is the name the person gave it; it stands in
// for the key wherever the interface names one.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedKey {
    pub api_key: String,
    #[serde(default)]
    pub label: String,
}

// The file of source `id`: under the configuration directory and in no
// profile home, so account export and copy never include a key.
fn path(config: &Config, id: &str) -> PathBuf {
    config
        .dir
        .join("keys")
        .join("usage")
        .join(format!("{id}.json"))
}

// The key saved for a source, or None when the source is not in the table, no
// file is saved, the file is not a private regular file linked once of at most
// 8 KiB, or its key is not usable.
pub(super) fn get(config: &Config, id: &str) -> Option<SavedKey> {
    source(id)?;
    let saved: SavedKey = deepseek::read_private(&path(config, id), 8192)?;
    zai_usage::usable(&saved.api_key).then_some(saved)
}

// Saves the key of a source in place of the saved one, in a private directory
// tree of its own. A source outside the table is refused.
pub(super) fn set(config: &Config, id: &str, key: &SavedKey) -> Result<()> {
    source(id).ok_or_else(unknown_source)?;
    private_dir(&config.dir.join("keys"))?;
    private_dir(&config.dir.join("keys").join("usage"))?;
    deepseek::write_private(&path(config, id), key)
}

// Saves a source's key for a test in another module, which cannot name
// `SavedKey`: through the store's own `set`.
#[cfg(test)]
pub(crate) fn set_for_test(config: &Config, id: &str, key: &str, label: &str) -> Result<()> {
    set(
        config,
        id,
        &SavedKey {
            api_key: key.to_owned(),
            label: label.to_owned(),
        },
    )
}

// Removes the key of a source and answers whether a file was there: a key
// that is already gone is not an error. A source outside the table is refused
// before any path is built from its id.
pub(super) fn remove(config: &Config, id: &str) -> Result<bool> {
    source(id).ok_or_else(unknown_source)?;
    match fs::remove_file(path(config, id)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

// One row per source, in table order, from the store and the shared cache
// only: no request is made. A row names a saved key by its label and its
// marker, the latter whether or not `usage` holds a snapshot, and never
// prints the key.
pub(super) fn rows(config: &Config) -> Vec<Value> {
    SOURCES
        .iter()
        .map(|source| {
            let saved = get(config, source.id);
            let mut row = json!({
                "id": source.id,
                "name": source.name,
                "host": source.host,
                "key_saved": saved.is_some(),
                "usage": null,
            });
            if let Some(key) = saved {
                row["label"] = json!(key.label);
                row["usage_binding"] = zai_usage::marker(&key.api_key);
                row["usage"] = zai_usage::cached(&config.dir, &key.api_key)
                    .map(|snapshot| zai_usage::public(&snapshot, &key.api_key))
                    .unwrap_or(Value::Null);
            }
            row
        })
        .collect()
}

// Whether any source of the table has a key saved on this computer.
pub(crate) fn any_saved(config: &Config) -> bool {
    SOURCES
        .iter()
        .any(|source| get(config, source.id).is_some())
}

// The source that sessions of `provider` spend, once its key is saved here:
// a provider of another host, or a plan without a key, binds nothing.
pub(crate) fn bound_source(config: &Config, provider: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|source| source.providers.contains(&provider))
        .filter(|source| get(config, source.id).is_some())
        .map(|source| source.id)
}

// The most a usage key request holds: the limit of the key file it becomes.
const MAX_REQUEST: usize = 8192;

// The request of `usage-key set`: the key and its label, as the store keeps
// them. A terminal is no private pipe, and a body past the store's own limit
// is no request at all. The body has exactly the saved shape, so nothing is
// written that the store could not read back.
fn read_request(terminal: bool, bytes: &[u8]) -> Result<(String, String)> {
    if terminal || bytes.len() > MAX_REQUEST {
        return Err(Error::new(
            1,
            "Usage key input requires a private JSON pipe.",
        ));
    }
    let key: SavedKey =
        serde_json::from_slice(bytes).map_err(|_| Error::new(1, "Invalid usage key request."))?;
    if !zai_usage::usable(&key.api_key) {
        return Err(Error::new(
            1,
            "Enter a non-empty API key without spaces or line breaks.",
        ));
    }
    // Checked before it is trimmed: a label of spaces is no name.
    if !key.label.is_empty() {
        validate_label(&key.label)?;
    }
    Ok((key.api_key, key.label.trim().to_owned()))
}

// What the one request of `verify` answered. `Reply` is not `Clone` and keeps
// its detail by value, so only the variant is kept: the detail is read from
// the snapshot that `get` returns.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    NotAsked,
    Usage,
    RateLimited,
    Refused,
    Unavailable,
}

fn rate_limit_sentence() -> String {
    "Z.ai is rate limiting usage requests. Wait a minute, then try again.".to_owned()
}

// The sentence for a key the service refused: its reason as the snapshot
// stored it, trimmed and without its final period. An empty reason names none.
fn refusal_sentence(snapshot: &Value) -> String {
    let detail = snapshot["detail"].as_str().unwrap_or("").trim();
    let detail = detail.strip_suffix('.').unwrap_or(detail);
    if detail.is_empty() {
        "Z.ai did not report a GLM Coding Plan for this key.".to_owned()
    } else {
        format!("Z.ai refused the key: {detail}.")
    }
}

/// Whether `key` has a plan: `Ok` with the key's snapshot only when the shared
/// cache holds fresh usage for the key or the one request to `url` returns
/// usage. The reply is read through the readers of `row`. Each `Err` is the
/// sentence the command prints.
pub(super) fn verify(
    config: &Config,
    url: &str,
    key: &str,
    row: &'static Source,
) -> std::result::Result<Value, String> {
    let seen = std::cell::Cell::new(Seen::NotAsked);
    let snapshot = zai_usage::get(&config.dir, key, &Value::Null, inspection::now, || {
        let reply = zai_usage::http_from(url, key, row.parser, row.refusal);
        seen.set(match &reply {
            zai_usage::Reply::Usage(_) => Seen::Usage,
            zai_usage::Reply::RateLimited(_) => Seen::RateLimited,
            zai_usage::Reply::Refused(_) => Seen::Refused,
            zai_usage::Reply::Unavailable => Seen::Unavailable,
        });
        reply
    })
    .map_err(|error| error.message)?;
    match seen.get() {
        Seen::Usage => Ok(snapshot),
        Seen::RateLimited => Err(rate_limit_sentence()),
        Seen::Refused => Err(refusal_sentence(&snapshot)),
        Seen::Unavailable => Err(
            "Z.ai did not answer. Check this computer's connection and try again.".to_owned(),
        ),
        // The cache answered: it holds what the last request said. A refusal
        // stores its detail as a string, empty when the service gave no reason
        // or its text carried the key; an unknown outcome leaves it null.
        Seen::NotAsked => match snapshot["status"].as_str() {
            Some("ok") => Ok(snapshot),
            Some("rate_limited") => Err(rate_limit_sentence()),
            _ if snapshot["detail"].is_string() => Err(refusal_sentence(&snapshot)),
            _ => Err(
                "Z.ai did not answer the last request for this key. Wait a few minutes, then try again."
                    .to_owned(),
            ),
        },
    }
}

// `usage-key set` for the table row `dispatch` validated: the request, the
// catalog revision, one question to Z.ai, and only then the store. A step
// that refuses leaves the saved key as it was.
fn save(
    config: &Config,
    args: &[String],
    url: &str,
    terminal: bool,
    bytes: &[u8],
    row: &'static Source,
) -> Result<Value> {
    let (key, label) = read_request(terminal, bytes)?;
    let _lock = locked(config)?;
    check_revision(&read(config)?, args)?;
    verify(config, url, &key, row).map_err(|reason| Error::new(1, reason))?;
    set(
        config,
        row.id,
        &SavedKey {
            api_key: key,
            label,
        },
    )
    .map_err(|_| Error::new(1, "The usage key could not be saved."))?;
    list(config)
}

// `usage-key rm`: the catalog revision, then the store. A key that is already
// gone is no error: the listing shows what the person wanted. A dry run
// removes nothing and answers the same listing.
fn remove_key(
    config: &Config,
    args: &[String],
    dry: bool,
    source: &'static Source,
) -> Result<Value> {
    let _lock = locked(config)?;
    check_revision(&read(config)?, args)?;
    if !dry {
        remove(config, source.id)?;
    }
    list(config)
}

/// `account usage-key set|rm SOURCE`, with the dry run the account dispatch
/// read off the arguments. Both print the account listing.
pub(super) fn dispatch(config: &Config, args: &[String], dry: bool) -> Result<Value> {
    let row = source(args.get(2).map(String::as_str).unwrap_or("")).ok_or_else(unknown_source)?;
    match args.get(1).map(String::as_str) {
        Some("set") if !dry && args.iter().any(|arg| arg == "--json") => {
            // Nothing is read from a terminal, which is no pipe. One byte past
            // the limit tells an oversized request from one at it.
            let terminal = std::io::stdin().is_terminal();
            let mut bytes = Vec::new();
            if !terminal {
                std::io::stdin()
                    .take(MAX_REQUEST as u64 + 1)
                    .read_to_end(&mut bytes)?;
            }
            save(config, args, &zai_usage::url(), terminal, &bytes, row)
        }
        Some("rm") => remove_key(config, args, dry, row),
        _ => Err(Error::new(
            1,
            "Use account usage-key set zai --json with a key on stdin, or account usage-key rm zai --revision R.",
        )),
    }
}

/// `account inspect --usage-key ID`: the saved key's usage through the shared
/// cache. `--refresh` changes nothing: there is no per-account entry to skip,
/// and the cache keeps its intervals.
pub(super) fn inspect(config: &Config, id: &str) -> Result<Value> {
    let row = source(id).ok_or_else(unknown_source)?;
    let key = get(config, id)
        .ok_or_else(|| Error::new(1, format!("No {} key is saved on this computer.", row.name)))?;
    let snapshot = zai_usage::get(
        &config.dir,
        &key.api_key,
        &Value::Null,
        inspection::now,
        || zai_usage::http_from(&zai_usage::url(), &key.api_key, row.parser, row.refusal),
    )?;
    let mut reply = json!({"id":row.id,"kind":"subscription","name":row.name,"source":row.vendor});
    if let Some(fields) = zai_usage::public(&snapshot, &key.api_key).as_object() {
        for (field, value) in fields {
            reply[field] = value.clone();
        }
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::net::TcpListener;

    const KEY: &str = "synthetic-zai-key";
    const USAGE_REPLY: &str = r#"{"code":200,"success":true,"data":{"level":"max","limits":[
 {"type":"CREDIT_LIMIT","unit":3,"number":5,"usage":28000,"currentValue":11941,"percentage":42}]}}"#;
    /// The same JSON as `CREDIT_REPLY` in delivery 1's `zai_usage` tests.
    const CREDIT_REPLY: &str = r#"{"code":200,"msg":"Operation successful","data":{"limits":[
 {"type":"CREDIT_LIMIT","unit":3,"number":5,"usage":28000,"currentValue":11941,"remaining":16058,"percentage":42,"nextResetTime":1796953417169},
 {"type":"CREDIT_LIMIT","unit":6,"number":1,"usage":140000,"currentValue":11941,"remaining":128058,"percentage":8,"nextResetTime":1797445989997}],"level":"max"},"success":true}"#;
    /// Another key's reply: another tier and other numbers than `USAGE_REPLY`.
    /// Read by a Unix-only test only.
    #[cfg(unix)]
    const REPLACED_REPLY: &str = r#"{"code":200,"success":true,"data":{"level":"pro","limits":[
 {"type":"CREDIT_LIMIT","unit":3,"number":5,"usage":1000,"currentValue":250,"percentage":25}]}}"#;

    fn config(root: &Path) -> Config {
        Config {
            home: root.to_string_lossy().into(),
            dir: root.join("config"),
            state: root.join("state"),
            selves: vec!["fixture".into()],
            peers: vec![],
            base_peers: vec![],
            peers_from_environment: false,
            machines: Default::default(),
            tab: false,
            tab_colors: String::new(),
        }
    }

    fn saved(label: &str) -> SavedKey {
        SavedKey {
            api_key: KEY.into(),
            label: label.into(),
        }
    }

    // Every file below `root`, by its path relative to `root`, in order.
    fn files(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.push(path.strip_prefix(root).unwrap().to_path_buf());
                }
            }
        }
        found.sort();
        found
    }

    /// The loopback stand-in of delivery 1's `http` test: serves `replies` in
    /// order and asserts each request carries `key` without `Bearer`.
    #[cfg(unix)]
    fn stand_in(
        key: &'static str,
        replies: &'static [(&'static str, &'static str, &'static str)],
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/api/monitor/usage/quota/limit",
            server.local_addr().unwrap()
        );
        let worker = std::thread::spawn(move || {
            for (status, headers, body) in replies {
                let (mut stream, _) = server.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0u8; 1];
                    if stream.read_exact(&mut byte).is_err() {
                        break;
                    }
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap();
                assert!(
                    request.starts_with("GET /api/monitor/usage/quota/limit "),
                    "{request}"
                );
                assert!(
                    request.contains(&format!("Authorization: {key}\r\n")),
                    "{request}"
                );
                assert!(!request.contains("Bearer"), "{request}");
                write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (url, worker)
    }

    /// A loopback stand-in that answers one request with a 200 reply holding
    /// `body`, and leaves its listener open for the caller: a second request
    /// would be accepted there, not refused.
    #[cfg(unix)]
    fn answer_once(body: String) -> (std::sync::Arc<TcpListener>, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let server = std::sync::Arc::new(TcpListener::bind("127.0.0.1:0").unwrap());
        let listener = server.clone();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8; 1];
                if stream.read_exact(&mut byte).is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (server, worker)
    }

    // The usage endpoint's address on a loopback listener.
    #[cfg(unix)]
    fn url_of(server: &TcpListener) -> String {
        format!(
            "http://{}/api/monitor/usage/quota/limit",
            server.local_addr().unwrap()
        )
    }

    fn body(key: &str) -> Vec<u8> {
        format!(r#"{{"api_key":"{key}","label":"Work"}}"#).into_bytes()
    }

    fn set_args() -> Vec<String> {
        ["usage-key", "set", "zai", "--json"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn words(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn set_refuses_a_terminal_a_malformed_request_a_bad_key_a_bad_label_and_a_stale_revision() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let dead = "http://127.0.0.1:9";
        assert_eq!(
            save(
                &config,
                &set_args(),
                dead,
                true,
                &body("k"),
                source("zai").unwrap()
            )
            .unwrap_err()
            .message,
            "Usage key input requires a private JSON pipe."
        );
        // Each refused request answers the sentence of its own refusal. The
        // code alone would not tell them apart: a request that slipped past its
        // check would go to `dead` and fail there with code 1 as well.
        let oversized = vec![b' '; 8193];
        let label_sentence = validate_label(" ").unwrap_err().message;
        for (bytes, sentence) in [
            (&b""[..], "Invalid usage key request."),
            (&b"[]"[..], "Invalid usage key request."),
            (
                &br#"{"api_key":5,"label":""}"#[..],
                "Invalid usage key request.",
            ),
            (
                &br#"{"api_key":"k","label":"x","other":1}"#[..],
                "Invalid usage key request.",
            ),
            (
                &br#"{"api_key":"bad key","label":""}"#[..],
                "Enter a non-empty API key without spaces or line breaks.",
            ),
            // A label is refused in the words of every account label.
            (
                &br#"{"api_key":"k","label":" "}"#[..],
                label_sentence.as_str(),
            ),
            (
                oversized.as_slice(),
                "Usage key input requires a private JSON pipe.",
            ),
        ] {
            let error = save(
                &config,
                &set_args(),
                dead,
                false,
                bytes,
                source("zai").unwrap(),
            )
            .unwrap_err();
            assert_eq!(
                error.message,
                sentence,
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert_eq!(
            read_request(false, br#"{"api_key":"k","label":" Work "}"#).unwrap(),
            ("k".into(), "Work".into())
        );
        assert_eq!(
            read_request(false, br#"{"api_key":"k"}"#).unwrap(),
            ("k".into(), String::new())
        );
        let mut stale = set_args();
        stale.extend(["--revision".to_owned(), "stale".to_owned()]);
        let error = save(
            &config,
            &stale,
            dead,
            false,
            &body("k"),
            source("zai").unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            error.message,
            "Accounts changed on this machine. Refresh before saving."
        );
        assert!(
            !config.dir.join("keys").exists(),
            "a refused request leaves no file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn set_rm_and_inspect_print_no_key() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (url, worker) = stand_in(KEY, &[("200 OK", "", USAGE_REPLY)]);
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let listed = save(
            &config,
            &set_args(),
            &url,
            false,
            &body(KEY),
            source("zai").unwrap(),
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(listed["subscriptions"][0]["key_saved"], true);
        assert_eq!(
            listed["subscriptions"][0]["usage"]["identity"]["plan"],
            "GLM Coding Plan Max"
        );
        let reply = inspect(&config, "zai").unwrap();
        let mut full =
            json!({"id":"zai","kind":"subscription","name":"Z.ai GLM Coding Plan","source":"Z.ai"});
        full.as_object_mut().unwrap().extend(
            zai_usage::cached(&config.dir, KEY)
                .map(|s| zai_usage::public(&s, KEY))
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(reply, full);
        let removed = remove_key(
            &config,
            &["usage-key".into(), "rm".into(), "zai".into()],
            false,
            source("zai").unwrap(),
        )
        .unwrap();
        assert_eq!(removed["subscriptions"][0]["key_saved"], false);
        for printed in [listed.to_string(), reply.to_string(), removed.to_string()] {
            assert!(!printed.contains(KEY), "{printed}");
        }
        assert_eq!(
            inspect(&config, "zai").unwrap_err().message,
            "No Z.ai GLM Coding Plan key is saved on this computer."
        );
        assert_eq!(rows(&config).len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_key_without_a_plan_is_refused_with_zai_s_reason_and_leaves_no_file() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (url, worker) = stand_in(
            KEY,
            &[(
                "200 OK",
                "",
                r#"{"code":500,"msg":"The user has no coding plan","success":false}"#,
            )],
        );
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let error = save(
            &config,
            &set_args(),
            &url,
            false,
            &body(KEY),
            source("zai").unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            error.message,
            "Z.ai refused the key: The user has no coding plan."
        );
        worker.join().unwrap();
        assert!(!config.dir.join("keys").exists());
        assert_eq!(rows(&config)[0]["key_saved"], false);
    }

    // Ruling D2-P26: the cache keeps a refusal for a minute, and says so.
    #[cfg(unix)]
    #[test]
    fn a_refusal_the_cache_holds_is_answered_as_that_refusal_without_a_second_request() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // The listener outlives the worker: a second request would be seen below.
        let refusal = r#"{"code":500,"msg":"The user has no coding plan","success":false}"#;
        let (server, worker) = answer_once(refusal.to_owned());
        let url = url_of(&server);
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let row = source("zai").unwrap();
        let refused = "Z.ai refused the key: The user has no coding plan.";
        assert_eq!(
            save(&config, &set_args(), &url, false, &body(KEY), row)
                .unwrap_err()
                .message,
            refused
        );
        // The same key again within the minute, under another label: the cache
        // answers, as the refusal it holds.
        let again = format!(r#"{{"api_key":"{KEY}","label":"Again"}}"#);
        assert_eq!(
            save(&config, &set_args(), &url, false, again.as_bytes(), row)
                .unwrap_err()
                .message,
            refused
        );
        worker.join().unwrap();
        server.set_nonblocking(true).unwrap();
        assert!(
            matches!(server.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "one request only"
        );
        assert_eq!(rows(&config)[0]["key_saved"], false);
    }

    // Ruling D2-P28: the cache tells a refusal without a reason from no answer.
    #[cfg(unix)]
    #[test]
    fn a_refusal_without_a_reason_is_answered_the_same_from_the_cache() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // A refusal whose body names no reason stores its detail as an empty string.
        let (url, worker) = stand_in(KEY, &[("200 OK", "", r#"{"code":500,"success":false}"#)]);
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let row = source("zai").unwrap();
        let no_reason = "Z.ai did not report a GLM Coding Plan for this key.";
        assert_eq!(
            save(&config, &set_args(), &url, false, &body(KEY), row)
                .unwrap_err()
                .message,
            no_reason
        );
        // Within the minute the cache holds that refusal, and answers the same.
        assert_eq!(
            save(&config, &set_args(), &url, false, &body(KEY), row)
                .unwrap_err()
                .message,
            no_reason
        );
        worker.join().unwrap();
        assert_eq!(rows(&config)[0]["key_saved"], false);
    }

    #[cfg(unix)]
    #[test]
    fn an_unanswered_request_is_answered_as_unknown_from_the_cache() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let row = source("zai").unwrap();
        // An address nothing listens on: the outcome of the request is unknown,
        // and the cache keeps no detail for it.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let down = format!(
            "http://{}/api/monitor/usage/quota/limit",
            closed.local_addr().unwrap()
        );
        drop(closed);
        assert_eq!(
            save(
                &config,
                &set_args(),
                &down,
                false,
                &body("unanswered-key"),
                row
            )
            .unwrap_err()
            .message,
            "Z.ai did not answer. Check this computer's connection and try again."
        );
        assert_eq!(
            save(&config, &set_args(), &down, false, &body("unanswered-key"), row)
                .unwrap_err()
                .message,
            "Z.ai did not answer the last request for this key. Wait a few minutes, then try again."
        );
        assert!(!config.dir.join("keys").exists());
    }

    // A refusal whose message carries the key is the one place where server text
    // could reach a command's output: the reason is dropped with it.
    #[cfg(unix)]
    #[test]
    fn a_refusal_that_echoes_the_key_answers_no_reason_and_holds_no_key() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let echoed =
            format!(r#"{{"code":500,"msg":"The key {KEY} was rejected","success":false}}"#);
        assert!(echoed.contains(KEY), "the reply must carry the key");
        let (server, worker) = answer_once(echoed);
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let error = save(
            &config,
            &set_args(),
            &url_of(&server),
            false,
            &body(KEY),
            source("zai").unwrap(),
        )
        .unwrap_err();
        worker.join().unwrap();
        assert_eq!(
            error.message,
            "Z.ai did not report a GLM Coding Plan for this key."
        );
        assert!(!error.message.contains(KEY));
        assert!(!config.dir.join("keys").exists());
        let cache = fs::read_to_string(config.dir.join("account-status/zai-usage.json")).unwrap();
        assert!(!cache.contains(KEY));
        assert!(!cache.contains("was rejected"));
    }

    // Review Focus 2, through `save`: the row shows the replaced key's own usage.
    #[cfg(unix)]
    #[test]
    fn a_replaced_key_shows_its_own_windows_and_fingerprint_never_the_previous_keys() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // Key A is saved, and the cache holds fresh windows for it.
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        set(
            &config,
            "zai",
            &SavedKey {
                api_key: "key-a".into(),
                label: "Old".into(),
            },
        )
        .unwrap();
        zai_usage::get(&config.dir, "key-a", &Value::Null, inspection::now, || {
            zai_usage::Reply::Usage(zai_usage::parse(USAGE_REPLY.as_bytes()).unwrap())
        })
        .unwrap();
        let fingerprint_a = zai_usage::fingerprint("key-a");
        let a = &fingerprint_a[..16];
        assert_eq!(rows(&config)[0]["usage"]["usage_binding"]["credential"], a);
        // Key B, which the cache has never read: the stand-in answers it once.
        let (url, worker) = stand_in("key-b", &[("200 OK", "", REPLACED_REPLY)]);
        let listed = save(
            &config,
            &set_args(),
            &url,
            false,
            &body("key-b"),
            source("zai").unwrap(),
        )
        .unwrap();
        worker.join().unwrap();
        let usage = &listed["subscriptions"][0]["usage"];
        assert_eq!(
            usage["usage_binding"]["credential"],
            &zai_usage::fingerprint("key-b")[..16]
        );
        assert_eq!(usage["identity"]["plan"], "GLM Coding Plan Pro");
        assert_eq!(usage["windows"].as_array().unwrap().len(), 1);
        assert_eq!(usage["windows"][0]["used_percent"].as_f64(), Some(25.0));
        assert_eq!(listed["subscriptions"][0]["label"], "Work");
        let printed = listed.to_string();
        assert!(!printed.contains(a), "the previous key's fingerprint");
        assert!(!printed.contains("key-a") && !printed.contains("key-b"));
        assert_eq!(get(&config, "zai").unwrap().api_key, "key-b");
    }

    // The command's own gating, from the arguments alone: nothing here reads
    // stdin.
    #[test]
    fn dispatch_refuses_an_unknown_source_and_a_set_without_json_or_as_a_dry_run() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let usage = "Use account usage-key set zai --json with a key on stdin, or account usage-key rm zai --revision R.";
        for args in [
            words(&["usage-key"]),
            words(&["usage-key", "set", "other", "--json"]),
            words(&["usage-key", "rm", "other"]),
        ] {
            assert_eq!(
                dispatch(&config, &args, false).unwrap_err().message,
                "Choose a usage key source: zai.",
                "{args:?}"
            );
        }
        assert_eq!(
            dispatch(&config, &words(&["usage-key", "set", "zai"]), false)
                .unwrap_err()
                .message,
            usage
        );
        assert_eq!(
            dispatch(&config, &words(&["usage-key", "replace", "zai"]), false)
                .unwrap_err()
                .message,
            usage
        );
        // A dry run, as the account dispatch passes it on, is no `set`.
        assert_eq!(
            dispatch(
                &config,
                &words(&["usage-key", "set", "zai", "--json"]),
                true
            )
            .unwrap_err()
            .message,
            usage
        );
        assert!(!config.dir.join("keys").exists());
    }

    // The account dispatch reads `--dry-run` off the arguments for the command.
    #[cfg(unix)]
    #[test]
    fn a_dry_run_set_is_refused_through_the_account_dispatch() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let error = crate::accounts::dispatch(
            &config,
            &words(&["usage-key", "set", "zai", "--json", "--dry-run"]),
            false,
        )
        .unwrap_err();
        assert_eq!(
            error.message,
            "Use account usage-key set zai --json with a key on stdin, or account usage-key rm zai --revision R."
        );
    }

    #[test]
    fn the_listing_carries_one_subscription_row_and_a_provider_listing_none() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let full = crate::accounts::listing(&config, None).unwrap();
        assert_eq!(full["subscriptions"].as_array().unwrap().len(), 1);
        assert_eq!(full["subscriptions"][0]["id"], "zai");
        let scoped = crate::accounts::listing(&config, Some("codex")).unwrap();
        assert_eq!(scoped["subscriptions"], json!([]));
    }

    #[cfg(unix)]
    #[test]
    fn the_account_usage_text_names_the_usage_key_commands() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let usage = crate::accounts::dispatch(&config, &words(&["bogus"]), false)
            .unwrap_err()
            .message;
        assert!(
            usage.contains("usage-key set zai --json | usage-key rm zai --revision R"),
            "{usage}"
        );
    }

    // Review Focus 1.
    #[cfg(unix)]
    #[test]
    fn a_key_zai_does_not_answer_for_leaves_the_saved_key_untouched() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        set(&config, "zai", &saved("Old")).unwrap();
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let down = format!(
            "http://{}/api/monitor/usage/quota/limit",
            closed.local_addr().unwrap()
        );
        drop(closed);
        assert_eq!(
            save(
                &config,
                &set_args(),
                &down,
                false,
                &body("another-key"),
                source("zai").unwrap()
            )
            .unwrap_err()
            .message,
            "Z.ai did not answer. Check this computer's connection and try again."
        );
        // Another key: the first key's reservation would answer from the cache, without a request.
        let (url, worker) = stand_in(
            "third-key",
            &[(
                "429 Too Many Requests",
                "Retry-After: 100\r\n",
                r#"{"code":1302,"success":false}"#,
            )],
        );
        assert_eq!(
            save(
                &config,
                &set_args(),
                &url,
                false,
                &body("third-key"),
                source("zai").unwrap()
            )
            .unwrap_err()
            .message,
            "Z.ai is rate limiting usage requests. Wait a minute, then try again."
        );
        worker.join().unwrap();
        assert_eq!(get(&config, "zai").unwrap().label, "Old");
        assert_eq!(rows(&config)[0]["label"], "Old");
    }

    #[cfg(unix)]
    #[test]
    fn a_key_the_cache_already_read_is_saved_without_a_second_request() {
        let _lock = crate::accounts::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let url = format!(
            "http://{}/api/monitor/usage/quota/limit",
            server.local_addr().unwrap()
        );
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        // A Claude account's inspection read this key a minute ago (delivery 1).
        zai_usage::get(&config.dir, KEY, &Value::Null, inspection::now, || {
            zai_usage::Reply::Usage(zai_usage::parse(USAGE_REPLY.as_bytes()).unwrap())
        })
        .unwrap();
        assert_eq!(
            save(
                &config,
                &set_args(),
                &url,
                false,
                &body(KEY),
                source("zai").unwrap()
            )
            .unwrap()["subscriptions"][0]["key_saved"],
            true
        );
        assert_eq!(inspect(&config, "zai").unwrap()["status"], "ok");
        assert!(
            matches!(server.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "the snapshot is shared"
        );
    }

    #[test]
    fn the_table_names_each_source_once_and_maps_one_opencode_provider() {
        assert_eq!(SOURCES.iter().map(|s| s.id).collect::<Vec<_>>(), ["zai"]);
        assert_eq!(source("zai").unwrap().name, "Z.ai GLM Coding Plan");
        assert_eq!(source("zai").unwrap().vendor, "Z.ai");
        let row = source("zai").unwrap();
        assert_eq!(row.host, "https://api.z.ai");
        // The row names the reply reader delivery 1 tests, and the host its request goes to.
        let parsed = (row.parser)(CREDIT_REPLY.as_bytes()).unwrap();
        assert_eq!(Some(parsed), zai_usage::parse(CREDIT_REPLY.as_bytes()));
        assert_eq!(
            (row.refusal)(br#"{"code":500,"msg":"no coding plan","success":false}"#).as_deref(),
            Some("no coding plan")
        );
        assert_eq!(
            zai_usage::url(),
            format!("{}/api/monitor/usage/quota/limit", row.host)
        );
        assert!(source("other").is_none());
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        assert!(!any_saved(&config));
        assert_eq!(
            bound_source(&config, "zai-coding-plan"),
            None,
            "no key, no binding"
        );
        set(&config, "zai", &saved("")).unwrap();
        assert!(any_saved(&config));
        assert_eq!(bound_source(&config, "zai-coding-plan"), Some("zai"));
        assert_eq!(bound_source(&config, "openai"), None);
        // An id outside the table is no source, whatever file stands in its
        // place: it reads as no key, and nothing is saved under it.
        fs::copy(
            config.dir.join("keys/usage/zai.json"),
            config.dir.join("keys/usage/other.json"),
        )
        .unwrap();
        assert!(get(&config, "other").is_none());
        assert_eq!(
            set(&config, "other", &saved("")).unwrap_err().message,
            "Choose a usage key source: zai."
        );
    }

    #[test]
    fn set_writes_a_private_file_and_rm_leaves_no_key_in_the_store_or_the_listing() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let without = rows(&config);
        assert_eq!(without.len(), 1);
        assert_eq!(
            without[0],
            json!({"id":"zai","name":"Z.ai GLM Coding Plan","host":"https://api.z.ai","key_saved":false,"usage":null})
        );
        set(&config, "zai", &saved("Work")).unwrap();
        let file = config.dir.join("keys/usage/zai.json");
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!(r#"{{"api_key":"{KEY}","label":"Work"}}"#)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(config.dir.join("keys/usage"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        let row = &rows(&config)[0];
        assert_eq!(
            (row["key_saved"].clone(), row["label"].clone()),
            (json!(true), json!("Work"))
        );
        assert!(
            row["usage"].is_null(),
            "no snapshot in the cache, and no request"
        );
        assert!(!row.to_string().contains(KEY));
        assert_eq!(get(&config, "zai").unwrap().label, "Work");
        assert!(remove(&config, "zai").unwrap());
        assert!(!remove(&config, "zai").unwrap(), "already gone");
        assert!(!file.exists());
        let row = &rows(&config)[0];
        assert_eq!(row["key_saved"], false);
        assert!(row.get("label").is_none());
        // An id outside the table is refused before any path is built, so the
        // file it would name outside the store stays. The root then holds
        // only what this test created.
        let outside = config.dir.join("keys/elsewhere.json");
        fs::write(&outside, "not a key").unwrap();
        assert_eq!(
            remove(&config, "../elsewhere").unwrap_err().message,
            "Choose a usage key source: zai."
        );
        assert_eq!(
            files(root.path()),
            [outside.strip_prefix(root.path()).unwrap().to_path_buf()]
        );
    }

    #[test]
    fn the_listing_shares_the_cached_snapshot_and_prints_no_key() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        set(&config, "zai", &saved("Work")).unwrap();
        zai_usage::get(
            &config.dir,
            KEY,
            &Value::Null,
            || 100,
            || zai_usage::Reply::Usage(zai_usage::parse(USAGE_REPLY.as_bytes()).unwrap()),
        )
        .unwrap();
        let row = &rows(&config)[0];
        assert_eq!(row["usage"]["status"], "ok");
        assert_eq!(row["usage"]["identity"]["plan"], "GLM Coding Plan Max");
        assert_eq!(row["usage"]["windows"].as_array().unwrap().len(), 1);
        assert_eq!(row["usage"]["checked_at"], 100);
        assert_eq!(
            row["usage"]["usage_binding"]["credential"],
            &zai_usage::fingerprint(KEY)[..16]
        );
        assert!(
            row["usage"].get("plan").is_none(),
            "the public shape carries identity, not plan"
        );
        assert!(!row.to_string().contains(KEY));
    }

    // Ruling D2-P32: a saved key's row names the key by its marker from the
    // moment it is saved, whether or not the cache holds a snapshot. So a
    // replaced key's row drops the previous windows before the new key's first
    // read, and a row without a key names no key.
    #[test]
    fn a_saved_key_s_row_carries_its_marker_with_or_without_a_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        assert!(
            rows(&config)[0].get("usage_binding").is_none(),
            "no key saved, no marker"
        );
        // Saved, and not read yet.
        set(&config, "zai", &saved("Work")).unwrap();
        let row = &rows(&config)[0];
        assert_eq!(row["usage_binding"], zai_usage::marker(KEY));
        assert!(row["usage"].is_null(), "no snapshot in the cache");
        assert!(!row.to_string().contains(KEY));
        zai_usage::get(&config.dir, KEY, &Value::Null, inspection::now, || {
            zai_usage::Reply::Usage(zai_usage::parse(USAGE_REPLY.as_bytes()).unwrap())
        })
        .unwrap();
        // Read: the same marker, on the snapshot as well.
        let row = &rows(&config)[0];
        assert_eq!(row["usage_binding"], zai_usage::marker(KEY));
        assert_eq!(row["usage"]["usage_binding"], row["usage_binding"]);
        // Replaced by a key the cache has not read: the new key's marker at
        // once, and no snapshot until that read.
        set(
            &config,
            "zai",
            &SavedKey {
                api_key: "key-b".into(),
                label: "New".into(),
            },
        )
        .unwrap();
        let row = &rows(&config)[0];
        assert_eq!(row["usage_binding"], zai_usage::marker("key-b"));
        assert!(row["usage"].is_null());
        assert!(
            !row.to_string().contains(KEY) && !row.to_string().contains("key-b"),
            "{row}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_a_special_file_a_public_file_or_an_oversized_file_is_no_key() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        set(&config, "zai", &saved("Work")).unwrap();
        let file = config.dir.join("keys/usage/zai.json");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(get(&config, "zai").is_none(), "a public file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        // The same file, private again, is the key: only its mode refused it.
        assert!(get(&config, "zai").is_some(), "a private file is the key");
        let twin = config.dir.join("keys/usage/zai.copy");
        fs::hard_link(&file, &twin).unwrap();
        assert!(
            get(&config, "zai").is_none(),
            "a second link to the same inode"
        );
        fs::remove_file(&twin).unwrap();
        fs::rename(&file, &twin).unwrap();
        std::os::unix::fs::symlink(&twin, &file).unwrap();
        assert!(get(&config, "zai").is_none(), "a symbolic link");
        fs::remove_file(&file).unwrap();
        let name = std::ffi::CString::new(file.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr().cast(), 0o600) }, 0);
        assert!(
            get(&config, "zai").is_none(),
            "a special file, read without blocking"
        );
        fs::remove_file(&file).unwrap();
        // Valid JSON with a usable key, padded with spaces: under the limit it
        // is the key, so only the limit refuses the larger document.
        let document =
            |padding: usize| format!(r#"{{"api_key":"{KEY}","label":""}}{}"#, " ".repeat(padding));
        fs::write(&file, document(8000)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            get(&config, "zai").is_some(),
            "the same document under 8 KiB is the key"
        );
        fs::write(&file, document(8200)).unwrap();
        assert!(get(&config, "zai").is_none(), "over 8 KiB");
        for body in [
            r#"{"api_key":"k","label":"","other":1}"#,
            "{not json",
            r#"{"api_key":"bad key","label":""}"#,
        ] {
            fs::write(&file, body).unwrap();
            assert!(get(&config, "zai").is_none(), "{body}");
        }
        assert_eq!(rows(&config)[0]["key_saved"], false);
    }
}
