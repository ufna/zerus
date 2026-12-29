//! Local resident services. The webview can identify a proposal, but only
//! native code can construct the reviewed request sent to the installed CLI.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::num::NonZeroU16;
use std::path::Path;
use std::time::Duration;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::Semaphore;
use zerus_client_core::{
    actions::{Exit, Invocation},
    run::run_isolated_limited,
    text,
};

mod comparison;
#[cfg(target_os = "linux")]
mod export;
mod snapshot;
use comparison::Comparison;

static WORK: Semaphore = Semaphore::const_new(1);
const UNAVAILABLE: &str = "unavailable";
const SEARCH_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
// Four bounded service views can each include a launch plan and a receipt.
const MAX_REPLY: usize = 160 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Request {
    List {},
    Act {
        pin: Pin,
        id: u32,
    },
    Reject {
        pin: Pin,
    },
    Revoke {
        pin: Pin,
    },
    Approve {
        pin: Pin,
        token: String,
    },
    Snapshot {
        #[serde(deserialize_with = "object")]
        pin: Pin,
        token: String,
    },
    Compare {
        #[serde(deserialize_with = "object")]
        pin: Pin,
        token: String,
    },
    #[cfg(target_os = "linux")]
    Export {
        #[serde(deserialize_with = "object")]
        pin: Pin,
        token: String,
    },
    Start {
        pin: Pin,
        token: String,
    },
    Interrupt {
        #[serde(deserialize_with = "object")]
        pin: Pin,
        token: String,
    },
    Follow {
        pin: Pin,
        token: String,
    },
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    generation: String,
    revision: u64,
}

fn uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok_and(|id| !id.is_nil() && id.to_string() == s)
}

impl Pin {
    fn valid(&self) -> bool {
        uuid(&self.generation) && (1..(1 << 53)).contains(&self.revision)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    entries: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    sha256: String,
    pin: Pin,
    enabled: bool,
    #[serde(deserialize_with = "object")]
    target: Target,
    status: String,
    #[serde(
        default,
        deserialize_with = "present_object",
        skip_serializing_if = "Option::is_none"
    )]
    secondary: Option<Observation>,
    #[serde(
        default,
        deserialize_with = "present_watch",
        skip_serializing_if = "Option::is_none"
    )]
    watch: Option<Vec<Observation>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    reply: Option<bool>,
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    snapshot: bool,
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    compare: bool,
    #[serde(
        rename = "replyCode",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    reply_code: Option<NonZeroU16>,
    page: Surface,
    tab: Surface,
    #[serde(deserialize_with = "nullable_object")]
    pending: Option<Proposal>,
    admitted: bool,
    #[serde(deserialize_with = "nullable_object")]
    last: Option<Receipt>,
    #[serde(
        default,
        deserialize_with = "present_object",
        skip_serializing_if = "Option::is_none"
    )]
    follow: Option<Follow>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "lowercase", deny_unknown_fields)]
enum Follow {
    Waiting {
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        message: bool,
    },
    Ready {
        #[serde(deserialize_with = "object")]
        target: Target,
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        message: bool,
    },
    Active {
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        message: bool,
        #[serde(
            default,
            deserialize_with = "present_object",
            skip_serializing_if = "Option::is_none"
        )]
        creation: Option<Receipt>,
    },
}

// Omission preserves observation-only access. No other spelling can change
// the scope of a native confirmation.
fn only_true<'de, D: serde::Deserializer<'de>>(value: D) -> std::result::Result<bool, D::Error> {
    if bool::deserialize(value)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("expected true"))
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Target {
    name: String,
    session_id: String,
    run_id: String,
    conversation_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    #[serde(deserialize_with = "object")]
    target: Target,
    status: String,
}

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Recipient {
    Primary,
    Secondary,
}

// Only a string can select a destination. In particular, do not accept a
// tagged JSON object, an index or a null standing in for a missing selector.
fn recipient<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<Recipient>, D::Error> {
    match String::deserialize(value)?.as_str() {
        "primary" => Ok(Some(Recipient::Primary)),
        "secondary" => Ok(Some(Recipient::Secondary)),
        _ => Err(serde::de::Error::custom("invalid recipient")),
    }
}

fn present_watch<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<Vec<Observation>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Named(#[serde(deserialize_with = "object")] Observation);
    let rows = Vec::<Named>::deserialize(value)?;
    if !(1..=3).contains(&rows.len()) {
        return Err(serde::de::Error::custom("invalid observation count"));
    }
    Ok(Some(rows.into_iter().map(|row| row.0).collect()))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    text: String,
    token: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    compare: Option<NonZeroU16>,
    #[serde(
        default,
        deserialize_with = "recipient",
        skip_serializing_if = "Option::is_none"
    )]
    recipient: Option<Recipient>,
    #[serde(
        default,
        deserialize_with = "present_object",
        skip_serializing_if = "Option::is_none"
    )]
    start: Option<Start>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    interrupt: Option<String>,
}

// Missing means a legacy send. A present null cannot change the operation.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(value).map(Some)
}

fn present_object<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<T>, D::Error> {
    object(value).map(Some)
}

// Pending proposals and receipts use explicit null when absent.
fn nullable_object<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<T>, D::Error> {
    #[derive(Deserialize)]
    #[serde(transparent, bound(deserialize = "T: Deserialize<'de>"))]
    struct Named<T>(#[serde(deserialize_with = "object")] T);
    Option::<Named<T>>::deserialize(value).map(|item| item.map(|named| named.0))
}

// Serde also accepts positional arrays for structs. Require named fields for
// trusted launch and follow details and preserve duplicate-key rejection.
fn object<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<T, D::Error> {
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            map: M,
        ) -> std::result::Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    value.deserialize_map(Object(std::marker::PhantomData))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Start {
    folder: String,
    account: String,
    tag: String,
    // Keep the CLI's exact u64 values in native code. They cannot make a
    // lossless round trip through JavaScript numbers.
    #[serde(skip_serializing, deserialize_with = "object")]
    directory: Directory,
    #[serde(
        default,
        deserialize_with = "present_object",
        skip_serializing_if = "Option::is_none"
    )]
    worktree: Option<Worktree>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Worktree {
    folder: String,
    branch: String,
    base: String,
    // The renderer displays the checkout plan, never the Git metadata
    // location or the native identities used to admit creation.
    #[serde(skip_serializing)]
    common: String,
    #[serde(skip_serializing, deserialize_with = "object")]
    common_directory: Directory,
    #[serde(skip_serializing, deserialize_with = "object")]
    parent_directory: Directory,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WorktreeReceipt {
    folder: String,
    branch: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Directory {
    device: u64,
    inode: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    birth: Option<(i64, u32)>,
}

impl Directory {
    fn valid(&self) -> bool {
        self.birth.is_none_or(|(_, nanos)| nanos < 1_000_000_000)
    }
}

fn absolute_folder(path: &str) -> bool {
    label(path, 1024)
        && path.starts_with('/')
        && (path == "/"
            || path[1..]
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..")))
}

// Both the launch plan and its receipt must use the generated sibling.
// The receipt no longer carries the source path.
fn worktree_source<'a>(folder: &'a str, branch: &str, token: &str) -> Option<&'a str> {
    if branch != format!("work-{}", token.get(..8)?) || !absolute_folder(folder) {
        return None;
    }
    let source = folder.strip_suffix(&format!("-{branch}"))?;
    (source != "/" && absolute_folder(source)).then_some(source)
}

impl Start {
    fn valid(&self, token: &str) -> bool {
        absolute_folder(&self.folder)
            && label(&self.account, 128)
            && !self.account.starts_with('-')
            && self.tag == format!("service-{token}")
            && self.directory.valid()
            && self.worktree.as_ref().is_none_or(|tree| {
                worktree_source(&tree.folder, &tree.branch, token) == Some(self.folder.as_str())
                    && matches!(tree.base.len(), 40 | 64)
                    && tree
                        .base
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                    && !tree.base.bytes().all(|c| c == b'0')
                    && absolute_folder(&tree.common)
                    && tree.common_directory.valid()
                    && tree.parent_directory.valid()
            })
    }

    fn reviewed(&self) -> Value {
        let mut plan = json!(self);
        plan["directory"] = json!(self.directory);
        if let Some(tree) = &self.worktree {
            plan["worktree"]["common"] = json!(tree.common);
            plan["worktree"]["commonDirectory"] = json!(tree.common_directory);
            plan["worktree"]["parentDirectory"] = json!(tree.parent_directory);
        }
        plan
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    token: String,
    outcome: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    compare: Option<NonZeroU16>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    comparison: Option<Comparison>,
    #[serde(
        rename = "snapshotSha256",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    snapshot_sha256: Option<String>,
    #[serde(
        default,
        deserialize_with = "recipient",
        skip_serializing_if = "Option::is_none"
    )]
    recipient: Option<Recipient>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    start: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    session: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_object",
        skip_serializing_if = "Option::is_none"
    )]
    worktree: Option<WorktreeReceipt>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    interrupt: Option<String>,
}

// Keep the exact decimal string for review and submission. Only the local
// clock label needs conversion to whole seconds.
fn turn_time(marker: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if marker.len() > 22
        || marker
            .split_once('.')
            .is_some_and(|(_, digits)| digits.len() > 9)
    {
        return None;
    }
    let seconds = marker.parse::<f64>().ok()?;
    if !(0.0..253_402_300_800.0).contains(&seconds)
        || seconds == 0.0
        || seconds.to_string() != marker
    {
        return None;
    }
    chrono::DateTime::from_timestamp(seconds as i64, 0)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    title: String,
    rows: Vec<Row>,
    actions: Vec<Action>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    label: String,
    value: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    id: u32,
    label: String,
}

// The service protocol uses single-line, bounded labels. In particular,
// neither a session name nor a proposal can inject new dialog fields.
fn label(s: &str, limit: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= limit
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn package_id(id: &str) -> bool {
    id.len() <= 80
        && id.contains('.')
        && !matches!(id.split('.').next(), Some("studio" | "zerus" | "review"))
        && id.split('.').all(|part| {
            (1..=40).contains(&part.len())
                && part.as_bytes()[0].is_ascii_lowercase()
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}

fn session_name(name: &str) -> bool {
    label(name, 256)
        && !name.contains('\\')
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

impl Target {
    fn valid(&self) -> bool {
        session_name(&self.name)
            && uuid(&self.session_id)
            && uuid(&self.run_id)
            && uuid(&self.conversation_id)
    }
}

impl Receipt {
    fn valid(&self) -> bool {
        uuid(&self.token)
            && matches!(self.outcome.as_str(), "accepted" | "refused" | "unknown")
            && self.start != Some(false)
            && self.compare.is_some() == self.comparison.is_some()
            && (self.compare.is_none() || self.snapshot_sha256.is_some())
            && self.snapshot_sha256.as_deref().is_none_or(|digest| {
                self.start.is_none()
                    && self.interrupt.is_none()
                    && self.outcome == "accepted"
                    && sha256(digest)
            })
            && self
                .interrupt
                .as_deref()
                .is_none_or(|marker| self.start.is_none() && turn_time(marker).is_some())
            && self.session.as_ref().is_none_or(|name| {
                self.start == Some(true)
                    && self.outcome == "accepted"
                    && name.starts_with("codex/")
                    && session_name(name)
            })
            && self.worktree.as_ref().is_none_or(|tree| {
                self.start == Some(true)
                    && matches!(
                        (self.outcome.as_str(), &self.session),
                        ("accepted", Some(_)) | ("unknown", None)
                    )
                    && worktree_source(&tree.folder, &tree.branch, &self.token).is_some()
            })
    }
}

impl Follow {
    fn valid(&self, entry: &Entry) -> bool {
        let Some(last) = &entry.last else {
            return false;
        };
        // Only a switched installation with the separate message grant can
        // have a proposal. Settlement moves the original launch receipt to
        // creation and consumes that opportunity, even after a refusal.
        let launch = match self {
            Self::Active {
                message: true,
                creation: None,
            } => {
                if entry
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.start.is_some() || p.token == last.token)
                {
                    return false;
                }
                last
            }
            Self::Active {
                message: true,
                creation: Some(created),
            } => {
                if entry.pending.is_some()
                    || entry.admitted
                    || !created.valid()
                    || created.recipient.is_some()
                    || last.start.is_some()
                    || last.token == created.token
                {
                    return false;
                }
                created
            }
            Self::Active {
                creation: Some(_), ..
            } => return false,
            _ if entry.pending.is_some() || entry.admitted => return false,
            _ => last,
        };
        let Some(name) = &launch.session else {
            return false;
        };
        let source = &entry.target;
        // A disabled service can retain a spent grant's launch receipt as
        // history. It cannot advertise an active or pending permission.
        (entry.enabled
            || matches!(
                self,
                Self::Active {
                    creation: Some(_),
                    ..
                }
            ))
            && source.name.starts_with("codex/")
            && launch.start == Some(true)
            && launch.outcome == "accepted"
            && zerus_client_core::desktop::creation_launch::session_name(name)
            && name.ends_with(&format!("/service-{}", launch.token))
            && match self {
                Self::Waiting { .. } => name != &source.name,
                Self::Ready { target, .. } => {
                    target.valid()
                        && name == &target.name
                        && target.name != source.name
                        && target.session_id != source.session_id
                        && target.run_id != source.run_id
                        && target.conversation_id != source.conversation_id
                }
                Self::Active { .. } => name == &source.name,
            }
    }
}

fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

impl Entry {
    // While a dialog is open, a status sample can advance the pin. A fresh
    // pin is valid only for the same installation, grants and destinations.
    fn refresh<'a>(&self, list: &'a Reply) -> Result<&'a Entry> {
        list.entries
            .iter()
            .find(|e| {
                e.enabled
                    && e.pin.generation == self.pin.generation
                    && e.pin.revision >= self.pin.revision
                    && e.id == self.id
                    && e.sha256 == self.sha256
                    && e.target == self.target
                    && e.secondary_target() == self.secondary_target()
                    && e.reply == self.reply
                    && e.snapshot == self.snapshot
                    && e.compare == self.compare
                    && e.watch_targets().eq(self.watch_targets())
            })
            .ok_or("stale")
    }

    fn valid_reply(&self) -> bool {
        let dual = self.secondary.is_some();
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.recipient.is_some() != dual)
            || self
                .last
                .as_ref()
                .is_some_and(|r| r.recipient.is_some() != dual)
        {
            return false;
        }
        let Some(granted) = self.reply else {
            return !dual && !self.snapshot && self.reply_code.is_none();
        };
        granted
            && self.follow.is_none()
            && self.target.name.starts_with("codex/")
            && self.pending.as_ref().is_none_or(|p| {
                p.start.is_none()
                    && p.interrupt.is_none()
                    && p.text
                        .strip_suffix(&format!(
                            " Reply using hgs extension resident reply {} CODE",
                            p.token
                        ))
                        .is_some_and(|body| label(body, 400) && body.trim() == body)
            })
            && self
                .last
                .as_ref()
                .is_none_or(|r| r.start.is_none() && r.interrupt.is_none())
            && (self.reply_code.is_none()
                || self.last.as_ref().is_some_and(|r| r.outcome == "accepted"))
    }

    fn watch_targets(&self) -> impl Iterator<Item = &Target> {
        self.watch.iter().flatten().map(|item| &item.target)
    }

    fn secondary_target(&self) -> Option<&Target> {
        self.secondary.as_ref().map(|item| &item.target)
    }

    // Display the actual destination first. Preserve primary/secondary
    // order on the wire, where the CLI rechecks both identities and the slot.
    fn review_targets(&self, sending: bool) -> (&Target, Option<&Target>) {
        match (
            self.secondary_target(),
            self.pending.as_ref().and_then(|p| p.recipient),
        ) {
            (Some(second), Some(Recipient::Secondary)) if sending => (second, Some(&self.target)),
            (second, _) => (&self.target, second),
        }
    }

    fn valid_scope(&self) -> bool {
        if self.secondary.is_none() && self.watch.is_none() {
            return true;
        }
        if self.follow.is_some()
            || (self.secondary.is_some() && self.watch.as_ref().is_some_and(|w| w.len() > 2))
            || self
                .pending
                .as_ref()
                .is_some_and(|p| p.start.is_some() || p.interrupt.is_some())
            || self
                .last
                .as_ref()
                .is_some_and(|r| r.start.is_some() || r.interrupt.is_some())
        {
            return false;
        }
        let mut others = self.secondary.iter().chain(self.watch.iter().flatten());
        let mut seen = Vec::<&Target>::new();
        std::iter::once(&self.target)
            .chain(others.clone().map(|item| &item.target))
            .all(|target| {
                if !target.name.starts_with("codex/")
                    || !target.valid()
                    || seen.iter().any(|other| {
                        target.name == other.name
                            || target.session_id == other.session_id
                            || target.run_id == other.run_id
                            || target.conversation_id == other.conversation_id
                    })
                {
                    return false;
                }
                seen.push(target);
                true
            })
            && others.all(|item| match self.status.as_str() {
                "waiting" | "paused" | "fault" => item.status == self.status,
                _ => matches!(item.status.as_str(), "idle" | "busy" | "offline"),
            })
    }

    fn valid(&self) -> bool {
        let target = &self.target;
        let mut actions = std::collections::BTreeSet::new();
        self.pin.valid()
            && package_id(&self.id)
            && sha256(&self.sha256)
            && target.valid()
            && matches!(
                self.status.as_str(),
                "waiting" | "idle" | "busy" | "offline" | "paused" | "fault"
            )
            && (self.enabled || (self.status == "fault" && self.pending.is_none()))
            && (!self.admitted || self.pending.is_some())
            && self.pending.as_ref().is_none_or(|p| {
                uuid(&p.token)
                    && label(&p.text, 512)
                    && p.interrupt.as_deref().is_none_or(|marker| {
                        p.start.is_none()
                            && self.follow.is_none()
                            && target.name.starts_with("codex/")
                            && turn_time(marker).is_some()
                    })
                    && p.start.as_ref().is_none_or(|start| {
                        target.name.starts_with("codex/") && start.valid(&p.token)
                    })
            })
            && self.last.as_ref().is_none_or(|r| {
                r.valid()
                    && (r.snapshot_sha256.is_none() || self.snapshot)
                    && (r.interrupt.is_none()
                        || (self.follow.is_none() && target.name.starts_with("codex/")))
            })
            && self.follow.as_ref().is_none_or(|follow| follow.valid(self))
            && self.valid_reply()
            && self.valid_comparison()
            && self.valid_scope()
            && [&self.page, &self.tab].into_iter().all(|s| {
                label(&s.title, 80)
                    && s.rows.len() <= 12
                    && s.actions.len() <= 4
                    && s.rows
                        .iter()
                        .all(|r| label(&r.label, 80) && label(&r.value, 160))
                    && s.actions
                        .iter()
                        .all(|a| a.id != 0 && actions.insert(a.id) && label(&a.label, 80))
            })
    }
}

fn reply(bytes: &[u8]) -> Result<Reply> {
    let list: Reply = serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?;
    let mut generations = std::collections::BTreeSet::new();
    if list.entries.len() > 4
        || !list
            .entries
            .iter()
            .all(|e| e.valid() && generations.insert(&e.pin.generation))
    {
        return Err(UNAVAILABLE);
    }
    Ok(list)
}

#[derive(Clone, Copy)]
enum Review<'a> {
    Revoke,
    Send(&'a str),
    Snapshot(&'a str, &'a zerus_client_core::send::snapshot::Document),
    Compare(comparison::Check<'a>),
    #[cfg(target_os = "linux")]
    Export(export::CopyReview<'a>),
    Start(&'a Start, &'a str),
    Interrupt {
        marker: &'a str,
        since: chrono::DateTime<chrono::Utc>,
        reason: &'a str,
    },
    Follow(&'a Target),
}

fn execute_with_pickers(
    request: Request,
    mut exchange: impl FnMut(Value) -> Result<Reply>,
    pick: impl FnOnce() -> Result<snapshot::Selection>,
    #[cfg(target_os = "linux")] pick_folder: impl FnOnce() -> Result<std::path::PathBuf>,
    confirm: impl FnOnce(&Entry, Review<'_>) -> Result<bool>,
) -> Result<Reply> {
    let (pin, requested) = match request {
        Request::List {} => return exchange(json!({"op":"list"})),
        Request::Act { pin, id } if pin.valid() && id != 0 => {
            return exchange(json!({"op":"act","pin":pin,"id":id}));
        }
        Request::Reject { pin } if pin.valid() => {
            return exchange(json!({"op":"reject","pin":pin}))
        }
        Request::Revoke { pin } if pin.valid() => (pin, None),
        Request::Approve { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "approve")))
        }
        Request::Snapshot { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "snapshot")))
        }
        Request::Compare { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "compare")))
        }
        #[cfg(target_os = "linux")]
        Request::Export { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "export")))
        }
        Request::Start { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "start")))
        }
        Request::Interrupt { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "interrupt")))
        }
        Request::Follow { pin, token } if pin.valid() && uuid(&token) => {
            (pin, Some((token, "follow")))
        }
        _ => return Err("invalid"),
    };

    let list = exchange(json!({"op":"list"}))?;
    let entry = list
        .entries
        .iter()
        .find(|e| e.enabled && e.pin == pin)
        .ok_or("stale")?;
    let Some((token, op)) = requested else {
        if !confirm(entry, Review::Revoke)? {
            return Err("cancelled");
        }
        // Revocation covers the installation. A timer may have advanced
        // its revision while the dialog was open. Re-read only that same
        // installation and destination, then attempt one compare-and-set.
        let current = exchange(json!({"op":"list"}))?;
        let same = entry.refresh(&current)?;
        return exchange(json!({"op":"revoke","pin":same.pin}));
    };
    if op == "compare" {
        return comparison::execute(entry, &token, exchange, pick, confirm);
    }
    #[cfg(target_os = "linux")]
    if op == "export" {
        return export::execute(entry, &token, exchange, pick_folder, confirm);
    }
    if op == "follow" {
        // Only a validated Ready entry has both identities. The original
        // session need not be idle: no action is sent to either session.
        let Some(Follow::Ready {
            target: created,
            message,
        }) = &entry.follow
        else {
            return Err("stale");
        };
        let last = entry.last.as_ref().ok_or("stale")?;
        if last.token != token || !matches!(entry.status.as_str(), "idle" | "busy" | "offline") {
            return Err("stale");
        }
        if !confirm(entry, Review::Follow(created))? {
            return Err("cancelled");
        }
        let mut review = json!({
            "id":entry.id,"sha256":entry.sha256,"target":entry.target,
            "token":last.token,"created":created
        });
        if *message {
            review["message"] = json!(true);
        }
        return exchange(json!({"op":"follow","pin":entry.pin,"review":review}));
    }
    let proposal = entry
        .pending
        .as_ref()
        .filter(|p| {
            p.token == token
                && !entry.admitted
                && entry
                    .last
                    .as_ref()
                    .is_none_or(|last| last.token != p.token && last.outcome != "unknown")
        })
        .ok_or("stale")?;
    if proposal.text.trim() != proposal.text
        || zerus_client_core::send::is_terminal_command(&proposal.text)
    {
        return Err("invalid");
    }
    let mut selection = None;
    let wire;
    let action = match (
        op,
        entry.status.as_str(),
        &proposal.start,
        proposal.interrupt.as_deref(),
    ) {
        ("start", "idle", Some(start), None) => Review::Start(start, &proposal.text),
        ("approve" | "snapshot", "idle", None, None)
            if entry
                .secondary
                .as_ref()
                .is_none_or(|item| item.status == "idle")
                && entry
                    .watch
                    .iter()
                    .flatten()
                    .all(|item| matches!(item.status.as_str(), "idle" | "busy")) =>
        {
            if op == "snapshot" {
                if !entry.snapshot {
                    return Err("stale");
                }
                let selected = pick()?;
                let document = selected.document()?;
                let (_, doc) = selection.insert((selected, document));
                wire = doc.message(&proposal.text).ok_or("document")?;
                Review::Snapshot(&wire, doc)
            } else if proposal.compare.is_none() {
                Review::Send(&proposal.text)
            } else {
                return Err("stale");
            }
        }
        ("interrupt", "busy", None, Some(marker)) => Review::Interrupt {
            marker,
            since: turn_time(marker).ok_or("invalid")?,
            reason: &proposal.text,
        },
        _ => return Err("stale"),
    };
    if !confirm(entry, action)? {
        return Err("cancelled");
    }
    // The CLI rechecks every field against the live proposal before admission.
    // Never reconstruct this review from the renderer or retry on uncertainty.
    let mut review = json!({
        "id":entry.id,"sha256":entry.sha256,"target":entry.target,
        "token":proposal.token,"text":proposal.text,
    });
    if let Some(start) = &proposal.start {
        review["start"] = start.reviewed();
    }
    if let Some(marker) = &proposal.interrupt {
        review["interrupt"] = json!(marker);
    }
    if let Some(target) = entry.secondary_target() {
        review["secondary"] = json!(target);
        review["recipient"] = json!(proposal.recipient.ok_or("stale")?);
    }
    if entry.watch.is_some() {
        review["watch"] = json!(entry.watch_targets().collect::<Vec<_>>());
    }
    if entry.reply == Some(true) {
        review["reply"] = json!(true);
    }
    if let Some(code) = proposal.compare {
        review["compare"] = json!(code);
    }
    let mut command = json!({"op":op,"pin":entry.pin,"review":review});
    if let Some((selected, document)) = selection {
        selected.recheck()?;
        command["document"] = json!(document);
    }
    exchange(command)
}

fn dialog_body(entry: &Entry, review: Review<'_>) -> String {
    use crate::native_text::render;
    if let Review::Compare(check) = review {
        return check.body(entry).replace('%', "%%");
    }
    let sending = matches!(review, Review::Send(_) | Review::Snapshot(..));
    let source = if matches!(review, Review::Start(..) | Review::Follow(_)) {
        text!("Source session")
    } else if (entry.watch.is_some() || entry.reply.is_some()) && sending {
        text!("Recipient")
    } else {
        text!("Session")
    };
    let mut lines = vec![
        render(&text!("On this computer")),
        format!("{}: {}", render(&text!("Package")), entry.id),
        format!("SHA-256: {}", entry.sha256),
    ];
    let target_lines = |title: String, target: &Target| {
        [
            String::new(),
            format!("{}: {}", title, target.name),
            format!("{}: {}", render(&text!("Session ID")), target.session_id),
            format!("{}: {}", render(&text!("Run ID")), target.run_id),
            format!(
                "{}: {}",
                render(&text!("Conversation")),
                target.conversation_id
            ),
        ]
    };
    let (selected, other) = entry.review_targets(sending);
    lines.extend(target_lines(render(&source), selected));
    if let Some(other) = other {
        let label = if sending {
            text!("Other session (no message)")
        } else {
            text!("Second session")
        };
        lines.extend(target_lines(render(&label), other));
    }
    if entry.watch.is_some() {
        lines.extend([String::new(), render(&text!("Status only"))]);
        lines.extend(entry.watch_targets().map(|target| target.name.clone()));
    }
    match review {
        Review::Follow(created) => {
            lines.extend(target_lines(render(&text!("New session")), created));
            lines.extend([
                String::new(),
                if matches!(entry.follow, Some(Follow::Ready { message: true, .. })) {
                    render(&text!("The extension will see only the new session’s status. It can propose one message to that session. Sending requires your separate approval. It cannot start more sessions."))
                } else {
                    render(&text!("Only the new session’s status will be shared. The extension cannot send messages, control sessions or start more sessions."))
                },
                render(&text!("Neither session will be stopped. This change cannot be undone.")),
            ]);
        }
        Review::Start(start, purpose) => {
            lines.push(String::new());
            if let Some(tree) = &start.worktree {
                lines.extend([
                    format!("{}: {}", render(&text!("Source folder")), start.folder),
                    format!("{}: {}", render(&text!("New worktree")), tree.folder),
                    format!("{}: {}", render(&text!("Branch")), tree.branch),
                    format!("{}: {}", render(&text!("Base commit")), tree.base),
                ]);
            } else {
                lines.push(format!(
                    "{}: {}",
                    render(&text!("Working folder")),
                    start.folder
                ));
            }
            lines.extend([
                format!("{}: {}", render(&text!("Account")), start.account),
                format!("{}: {}", render(&text!("Session tag")), start.tag),
                String::new(),
                render(&text!("Codex will start an empty local session with default settings. The purpose below will not be sent.")),
            ]);
            if start.worktree.is_some() {
                lines.extend([
                    render(&text!("Only committed files will be checked out. Uncommitted changes stay in the source folder.")),
                    render(&text!("Git may run checkout hooks and filters configured for this repository.")),
                    render(&text!("If the session fails to start, the folder and branch may remain. Revoking access will not remove them.")),
                    render(&text!("Starting the session does not grant the extension access to it.")),
                ]);
            } else {
                lines.push(render(&text!("Both sessions can change the same files. This does not grant the extension access to the new session.")));
            }
            lines.extend([
                String::new(),
                render(&text!("Purpose from the extension")),
                purpose.to_owned(),
            ]);
        }
        Review::Send(message) | Review::Snapshot(message, _) => {
            if entry.reply == Some(true) {
                lines.extend([String::new(), render(&text!("The recipient can return one numeric code to this extension. No conversation text is shared."))]);
            }
            if let Some(note) = entry.comparison_note() {
                lines.push(note);
            }
            lines.extend([String::new(), render(&text!("Message")), message.to_owned()]);
        }
        Review::Interrupt {
            marker,
            since,
            reason,
        } => {
            let local = since.with_timezone(&chrono::Local);
            let fraction = marker.find('.').map_or("", |start| &marker[start..]);
            lines.extend([
                format!("{}: {}{fraction} {}", render(&text!("Turn started")), local.format("%Y-%m-%d %H:%M:%S"), local.format("%:z")),
                String::new(),
                render(&text!("Zerus will ask Codex to interrupt only this turn. The session stays open. Background work may continue.")),
                render(&text!("This reason will not be sent to Codex.")),
                String::new(),
                render(&text!("Reason from the extension")),
                reason.to_owned(),
            ]);
        }
        Review::Revoke | Review::Compare(_) => {}
        #[cfg(target_os = "linux")]
        Review::Export(copy) => return copy.body(entry),
    }
    // The GTK text view takes literal text. Only rfd passes it as a format string.
    let body = lines.join("\n");
    if matches!(review, Review::Snapshot(..)) {
        body
    } else {
        body.replace('%', "%%")
    }
}

fn confirm(app: &tauri::AppHandle, entry: &Entry, review: Review<'_>) -> Result<bool> {
    use crate::native_text::render;
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let (title, button) = match review {
        Review::Follow(_) => (
            text!("Switch status updates to the new session"),
            text!("Switch session"),
        ),
        Review::Start(start, _) => (
            text!("Start a new Codex session"),
            if start.worktree.is_some() {
                text!("Create worktree and start")
            } else {
                text!("Start session")
            },
        ),
        Review::Send(_) => (text!("Send message"), text!("Send")),
        Review::Snapshot(_, doc) => {
            return snapshot::confirm(app, entry, doc, dialog_body(entry, review))
        }
        #[cfg(target_os = "linux")]
        Review::Export(copy) => return snapshot::confirm_export(app, entry, copy),
        Review::Compare(check) if check.matches => (
            text!("Share the reply with the extension?"),
            text!("Share reply"),
        ),
        Review::Compare(_) => (text!("Report a difference?"), text!("Report difference")),
        Review::Interrupt { .. } => (text!("Interrupt this turn?"), text!("Interrupt turn")),
        Review::Revoke => (text!("Revoke"), text!("Revoke")),
    };
    let accepted = app
        .dialog()
        .message(dialog_body(entry, review))
        .title(render(&title))
        .parent(&window)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            render(&button),
            render(&text!("Cancel")),
        ))
        .blocking_show();
    Ok(accepted && crate::main_window(app).is_some())
}

fn send_allowed(app: &tauri::AppHandle, program: &Path) -> bool {
    use tauri::Manager;
    if crate::desktop_service::mode() {
        return app
            .try_state::<crate::commands::AppState>()
            .and_then(|state| state.desktop_service())
            .is_some_and(|service| service.resident_send_allowed(program));
    }
    // In native mode the startup proof pins the selected helper. Only the
    // CLI can establish that this proposal still has a live background host.
    app.try_state::<crate::desktop_ownership::NativeReady>()
        .is_some_and(|ready| ready.helper().ok() == Some(program))
}

fn guarded_confirmation(
    review: Review<'_>,
    allowed: impl Fn() -> bool,
    dialog: impl FnOnce() -> Result<bool>,
) -> Result<bool> {
    // Recovering, disconnected and read-only clients can still revoke access.
    let requires_host = !matches!(review, Review::Revoke);
    if requires_host && !allowed() {
        return Err("stale");
    }
    let accepted = dialog()?;
    if accepted && requires_host && !allowed() {
        return Err("stale");
    }
    Ok(accepted)
}

fn environment(get: impl Fn(&str) -> Option<OsString>) -> Result<Vec<(&'static str, String)>> {
    if ["HGS_SESSION", "HGS_SESSION_ID", "HGS_RUN_ID", "HGS_AGENT"]
        .iter()
        .any(|key| get(key).is_some())
        || ["ZERUS_CLIENT_REPLAY", "ZERUS_CLIENT_HGS"]
            .iter()
            .any(|key| get(key).is_some_and(|s| !s.is_empty()))
    {
        return Err(UNAVAILABLE);
    }
    let mut env = vec![("PATH", SEARCH_PATH.to_owned())];
    for key in [
        "HOME",
        "HGS_CONFIG_DIR",
        "HGS_STATE_DIR",
        "XDG_STATE_HOME",
        "TMUX_TMPDIR",
    ] {
        match get(key) {
            Some(path) if Path::new(&path).is_absolute() => {
                env.push((key, path.into_string().map_err(|_| UNAVAILABLE)?))
            }
            None if key != "HOME" => {}
            _ => return Err(UNAVAILABLE),
        }
    }
    Ok(env)
}

fn invocation(request: &Value) -> Result<Invocation> {
    let bytes = serde_json::to_vec(request).map_err(|_| "invalid")?;
    if bytes.len() > 8192 {
        return Err("invalid");
    }
    let seconds = match request["op"].as_str() {
        // A managed checkout may take 315s before the 75s launch window.
        Some("start") if request["review"]["start"]["worktree"].is_object() => 420,
        Some("start") => 100,
        _ => 12,
    };
    Ok(Invocation {
        args: vec!["extension".into(), "resident".into()],
        stdin: Some(bytes),
        timeout: Duration::from_secs(seconds),
        request_id: None,
    })
}

fn exchange(program: &Path, env: &[(&str, &str)], request: Value) -> Result<Reply> {
    let failure = if matches!(
        request["op"].as_str(),
        Some("approve" | "snapshot" | "compare" | "export" | "start" | "follow" | "interrupt")
    ) {
        "unknown"
    } else {
        UNAVAILABLE
    };
    match run_isolated_limited(program, &invocation(&request)?, env, MAX_REPLY) {
        Ok(Exit::Code {
            code: 0,
            stdout,
            stderr,
        }) if stderr.is_empty() => reply(&stdout).map_err(|_| failure),
        #[cfg(target_os = "linux")]
        Ok(exit) if request["op"] == "export" => Err(export::failure(exit)),
        Ok(Exit::Code { code, stderr, .. }) if code != 0 => {
            let error: Value = serde_json::from_str(&stderr).unwrap_or_default();
            Err(match error["error"].as_str() {
                Some("busy") => "busy",
                Some("stale" | "target" | "pending" | "review" | "command" | "revoked") => "stale",
                Some("invalid" | "input" | "size") => "invalid",
                Some("unknown") => "unknown",
                _ => failure,
            })
        }
        _ => Err(failure),
    }
}

#[tauri::command]
pub(crate) async fn extension_resident(
    app: tauri::AppHandle,
    window: tauri::Webview,
    identity: tauri::State<'_, crate::identity::Identity>,
    request: Request,
) -> Result<Reply> {
    if !cfg!(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )) || !identity.is_switch()
        || window.label() != crate::MAIN_WINDOW
    {
        return Err(UNAVAILABLE);
    }
    let guard = WORK.try_acquire().map_err(|_| "busy")?;
    let env = environment(|key| std::env::var_os(key))?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let env: Vec<_> = env
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let home = env
            .iter()
            .find(|(key, _)| *key == "HOME")
            .ok_or(UNAVAILABLE)?
            .1;
        // Match the Linux preview's desktop admission. No PATH lookup or
        // fallback to another installation between reading and confirming.
        let program = Path::new(home).join(".local/bin/hgs");
        let comparing = matches!(request, Request::Compare { .. });
        execute_with_pickers(
            request,
            |req| {
                // Both operations refresh their pin after consent. Connectivity
                // may have changed during that last read.
                if matches!(req["op"].as_str(), Some("compare" | "export"))
                    && !send_allowed(&app, &program)
                {
                    return Err("stale");
                }
                exchange(&program, &env, req)
            },
            || {
                if !send_allowed(&app, &program) {
                    return Err("stale");
                }
                snapshot::pick(&app, comparing)
            },
            #[cfg(target_os = "linux")]
            || {
                if !send_allowed(&app, &program) {
                    return Err("stale");
                }
                export::pick_folder(&app)
            },
            |entry, review| {
                guarded_confirmation(
                    review,
                    || send_allowed(&app, &program),
                    || confirm(&app, entry, review),
                )
            },
        )
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[cfg(test)]
mod tests;
