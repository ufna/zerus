//! Recognize two passive file readers. Arbitrary auth commands, including
//! other Python programs, are opaque. Never run one for account discovery.
use super::{Config, Digest, Path, Sha256, Value};
use crate::state::repositories::directory::Directory;
use std::io::Read;

const KEY_BYTES: usize = 16 << 10;
const SETTINGS_BYTES: usize = 1 << 20;

pub(super) fn identity(
    config: &Config,
    home: &Path,
    endpoint: &str,
    command: &str,
    args: &toml_edit::Array,
) -> Option<String> {
    let source = Path::new(args.get(args.len().checked_sub(1)?)?.as_str()?);
    if !source.is_absolute()
        || source.as_os_str() != source.parent()?.join(source.file_name()?).as_os_str()
    {
        return None;
    }
    let text = match (command, args.len()) {
        ("/bin/cat" | "/usr/bin/cat", 1) if source.parent()? == home => {
            let leaf = source.file_name()?.to_str()?;
            if leaf != "api-key" && !leaf.ends_with("-api-key") {
                return None;
            }
            read_private(source, KEY_BYTES)?
        }
        ("/usr/bin/python3", 3)
            if args.get(0)?.as_str()? == "-c" && settings_reader(args.get(1)?.as_str()?) =>
        {
            // The referenced settings must belong to a registered sibling
            // Claude profile, never an arbitrary path named by a program.
            let sibling = source.parent()?;
            if sibling.parent()? != home.parent()? || source.file_name()? != "settings.json" {
                return None;
            }
            let id = sibling.file_name()?.to_str()?;
            let (profile, expected, native) = super::super::lookup(config, id).ok()?;
            if native || expected != sibling || profile.provider != "claude" {
                return None;
            }
            let settings: Value =
                serde_json::from_str(&read_private(source, SETTINGS_BYTES)?).ok()?;
            settings["env"]["ANTHROPIC_AUTH_TOKEN"].as_str()?.to_owned()
        }
        _ => return None,
    };
    let key = text.trim();
    if key.is_empty()
        || key.len() > KEY_BYTES
        || key.chars().any(char::is_whitespace)
        || key.chars().any(char::is_control)
    {
        return None;
    }
    // Same provider URL and key, independent of host, local profile ID,
    // command, file path or model selection. No secret leaves this scope.
    let mut digest = Sha256::new();
    digest.update(b"zerus-codex-api-key-v1\0");
    digest.update(endpoint.trim_end_matches('/').as_bytes());
    digest.update(b"\0");
    digest.update(key.as_bytes());
    Some(format!("api-key:{:x}", digest.finalize()))
}

fn read_private(path: &Path, limit: usize) -> Option<String> {
    let directory = Directory::open(path.parent()?).ok()?;
    let file = directory
        .read_private_optional(path.file_name()?.to_str()?)
        .ok()??;
    let mut text = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut text).ok()?;
    directory.verify().ok()?;
    (text.len() <= limit).then_some(text)
}

// Match the complete known reader, including the absence of additional
// statements. A different program can return a different key from the same
// settings file. Its arguments alone cannot establish identity.
fn settings_reader(program: &str) -> bool {
    let mut lines = program.lines().filter(|line| !line.is_empty());
    let prefix = [
        "import json",
        "import sys",
        "from pathlib import Path",
        "settings = json.loads(Path(sys.argv[1]).read_text())",
        r#"key = settings["env"]["ANTHROPIC_AUTH_TOKEN"].strip()"#,
        r#"if not key or "\n" in key or "\r" in key:"#,
    ];
    prefix.into_iter().all(|line| lines.next() == Some(line))
        && lines.next().is_some_and(|line| {
            line.strip_prefix("    raise SystemExit(")
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(|s| serde_json::from_str::<String>(s).is_ok())
        })
        && lines.next() == Some("print(key)")
        && lines.next().is_none()
}
