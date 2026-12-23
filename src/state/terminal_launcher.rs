//! Optional display attribution for plain tmux launches. tmux forks the
//! program from its server, losing the client's process ancestry. Correlate
//! one completed shell tool call with the original pane, never with a name
//! alone. This is not a managed parent link or input/termination authority.
use super::*;
use rusqlite::Connection;
use std::collections::VecDeque;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_PROBES: usize = 8;
const CACHE_SIZE: usize = 256;
const CALL_SECONDS: f64 = 10.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Launcher {
    session: String,
    run: String,
}

struct Cached {
    root: PathBuf,
    id: String,
    name: String,
    launcher: Option<Launcher>,
    expires: Option<Instant>,
}

/// Repeated watch probes must not reopen Activity or spawn another tmux
/// client for every row. Negative observations expire to admit a late PostToolUse.
pub(super) fn enrich(rows: &mut [Value]) {
    static CACHE: OnceLock<Mutex<VecDeque<Cached>>> = OnceLock::new();
    let Ok(mut cache) = CACHE.get_or_init(Default::default).try_lock() else {
        return;
    };
    let root = root();
    let db = OnceLock::new();
    let mut probes = 0;
    let now = Instant::now();
    let until = now + Duration::from_millis(120);
    cache.retain(|entry| entry.expires.is_none_or(|expires| now < expires));
    for row in rows {
        let discovery = &row["discovered_terminal"];
        let id = string(discovery, "id");
        let name = string(row, "name");
        if id.is_empty() || !discovery["launcher"].is_null() || name.is_empty() {
            continue;
        }
        let cached = cache
            .iter()
            .find(|item| item.id == id && item.root == root && item.name == name);
        let launcher = if let Some(item) = cached {
            item.launcher.clone()
        } else {
            if probes >= MAX_PROBES || Instant::now() >= until {
                continue;
            }
            probes += 1;
            let Some(db) = db.get_or_init(watch_source::journal) else {
                break;
            };
            let Some(created) = row["created"].as_u64() else {
                continue;
            };
            let Ok(calls) = candidates(db, created, name) else {
                continue;
            };
            let launcher = if calls.is_empty() {
                None
            } else {
                let Some(pane) = original_pane(id, name, until) else {
                    continue;
                };
                confirmed(&calls, &pane)
            };
            let retry = if super::now() < created as f64 + CALL_SECONDS + 1.0 {
                1
            } else {
                60
            };
            if cache.len() == CACHE_SIZE {
                cache.pop_front();
            }
            cache.push_back(Cached {
                root: root.clone(),
                id: id.into(),
                name: name.into(),
                expires: launcher.is_none().then(|| now + Duration::from_secs(retry)),
                launcher: launcher.clone(),
            });
            launcher
        };
        if let Some(parent) = launcher {
            row["discovered_terminal"]["launcher"] = json!(parent.session);
            row["discovered_terminal"]["launcher_run"] = json!(parent.run);
        }
    }
}

struct Pane {
    folder: String,
    command: Vec<String>,
}

// Query only a candidate, by immutable session number. Keep start commands
// private to this process and out of the listing, cache and diagnostics.
fn original_pane(id: &str, name: &str, until: Instant) -> Option<Pane> {
    let number = id.split(':').nth(1)?.parse::<u64>().ok()?;
    let mut cmd = Command::new("tmux");
    cmd.args(["display-message", "-p", "-t", &format!("${number}:"),
        "#{pid}\t#{session_id}\t#{session_created}\t#{session_name}\t#{session_windows}\t#{window_panes}\t#{pane_start_path}\t#{pane_start_command}"]);
    let (status, out, _) =
        crate::platform::run_bounded(&mut cmd, [8192, 1024], until, &|| false).ok()?;
    let line = std::str::from_utf8(&out).ok()?.strip_suffix('\n')?;
    if !status.success() || line.contains(['\n', '\r']) {
        return None;
    }
    let fields = line.split('\t').collect::<Vec<_>>();
    let [pid, session, created, same, "1", "1", folder, command] = fields.as_slice() else {
        return None;
    };
    if *same != name || format!("{pid}:{}:{created}", session.strip_prefix('$')?) != id {
        return None;
    }
    Some(Pane {
        folder: (*folder).into(),
        command: shell_words::split(command).ok()?,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Launch {
    folder: Option<String>,
    command: Vec<String>,
}

fn launch(line: &str, name: &str) -> Option<Launch> {
    let mut words = shell_words::split(line).ok()?.into_iter().peekable();
    if !matches!(
        words.next()?.as_str(),
        "tmux" | "/usr/bin/tmux" | "/opt/homebrew/bin/tmux"
    ) || !matches!(words.next()?.as_str(), "new-session" | "new")
    {
        return None;
    }
    let mut session = None;
    let mut folder = None;
    while words.peek().is_some_and(|arg| arg.starts_with('-')) {
        let arg = words.next()?;
        if arg == "--" {
            break;
        }
        let mut flags = arg.strip_prefix('-')?.chars();
        while let Some(flag) = flags.next() {
            match flag {
                'd' | 'P' => continue,
                's' | 'c' | 'n' | 'x' | 'y' | 'F' => {
                    let value = if flags.as_str().is_empty() {
                        words.next()?
                    } else {
                        flags.as_str().into()
                    };
                    match flag {
                        's' if session.is_none() => session = Some(value),
                        'c' if folder.is_none() && value.starts_with('/') => folder = Some(value),
                        's' | 'c' => return None,
                        _ => {}
                    }
                    break;
                }
                // In particular -A can attach to an existing session.
                _ => return None,
            }
        }
    }
    let command = words.collect::<Vec<_>>();
    (session.as_deref() == Some(name) && (folder.is_some() || !command.is_empty()))
        .then_some(Launch { folder, command })
}

struct Candidate {
    parent: Launcher,
    launch: Launch,
}

fn confirmed(calls: &[Candidate], pane: &Pane) -> Option<Launcher> {
    let mut matches = calls.iter().filter(|call| {
        call.launch
            .folder
            .as_deref()
            .is_none_or(|folder| folder == pane.folder)
            && call.launch.command == pane.command
    });
    let parent = &matches.next()?.parent;
    matches.next().is_none().then(|| parent.clone())
}

// Seek by primary key near creation, then read one bounded page. Journal time
// can move backwards (e.g. imported notices). A seek is only a hint, never
// proof. Recheck both timestamps and the exact matched call in that page.
fn candidates(db: &Connection, created: u64, name: &str) -> rusqlite::Result<Vec<Candidate>> {
    db.busy_timeout(Duration::ZERO)?;
    let tx = db.unchecked_transaction()?;
    let (mut lo, mut hi): (i64, i64) = tx.query_row(
        "SELECT coalesce((SELECT seq FROM events ORDER BY seq LIMIT 1),0),
                coalesce((SELECT seq FROM events ORDER BY seq DESC LIMIT 1),0)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let second = created as f64;
    let mut seek = tx.prepare_cached(
        "SELECT json_extract(payload,'$.at') FROM events WHERE seq >= ?1 ORDER BY seq LIMIT 1",
    )?;
    while lo < hi {
        let mid = lo + hi.saturating_sub(lo) / 2;
        let at: f64 = seek.query_row([mid], |row| row.get(0))?;
        if at < second {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let mut page = tx.prepare_cached(
        "SELECT name,payload FROM events WHERE seq BETWEEN ?1 AND ?2
          AND length(CAST(payload AS BLOB)) <= 8192 AND instr(payload,'tmux ') > 0 ORDER BY seq",
    )?;
    let mut rows = page.query([lo.saturating_sub(64), lo.saturating_add(63)])?;
    let mut starts = Vec::new();
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let owner: String = row.get(0)?;
        let Some(session) = owner
            .strip_prefix("session:")
            .filter(|s| session_id::canonical(s))
        else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(&row.get::<_, String>(1)?) else {
            continue;
        };
        let run = string(&event, "run_id");
        let process = string(&event, "process_id");
        let detail = string(&event, "detail");
        let Some(at) = event["at"].as_f64() else {
            continue;
        };
        if !session_id::canonical(run)
            || process.is_empty()
            || event["tool"] != "Bash"
            || !string(&event, "agent_id").is_empty()
            || !detail.contains(name)
            || detail.contains("<<")
            || detail.ends_with('…')
        {
            continue;
        }
        let parent = Launcher {
            session: session.to_owned(),
            run: run.to_owned(),
        };
        match string(&event, "type") {
            "PreToolUse" if at < second + 1.0 && at >= second - CALL_SECONDS => {
                starts.push((parent, process.to_owned(), detail.to_owned(), at));
            }
            "PostToolUse" if at >= second => {
                if let Some(pos) = starts.iter().position(|(p, job, text, start)| {
                    *p == parent
                        && job == process
                        && text == detail
                        && *start <= at
                        && at - start <= CALL_SECONDS
                }) {
                    starts.swap_remove(pos);
                    for line in detail.lines() {
                        // Reject incomplete multi-line quotes, including a
                        // command shown as an example inside a string.
                        if shell_words::split(line).is_err() {
                            break;
                        }
                        if let Some(launch) = launch(line, name) {
                            found.push(Candidate {
                                parent: parent.clone(),
                                launch,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SESSION: &str = "11111111-1111-4111-8111-111111111111";
    const RUN: &str = "22222222-2222-4222-8222-222222222222";
    const SCRIPT: &str = "set -e\ntmux new-session -d -s demo -c '/tmp/static server' \"node server.js\"\ntmux new -ds other 'sleep 20'";

    fn journal() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE events(seq INTEGER PRIMARY KEY, name TEXT, payload TEXT);")
            .unwrap();
        db
    }
    fn event(db: &Connection, kind: &str, at: f64, job: &str, text: &str) {
        let data = json!({"at":at,"tool":"Bash","agent_id":"","process_id":job,"type":kind,"run_id":RUN,"detail":text});
        db.execute(
            "INSERT INTO events(name,payload) VALUES (?,?)",
            [format!("session:{SESSION}"), data.to_string()],
        )
        .unwrap();
    }
    fn pane() -> Pane {
        Pane {
            folder: "/tmp/static server".into(),
            command: vec!["node server.js".into()],
        }
    }

    #[test]
    fn only_a_completed_launch_with_matching_initial_pane_counts() {
        let db = journal();
        event(&db, "PreToolUse", 123.45, "job", SCRIPT);
        event(&db, "PostToolUse", 124.5, "different", SCRIPT);
        assert!(candidates(&db, 123, "demo").unwrap().is_empty());
        event(&db, "PostToolUse", 124.6, "job", SCRIPT);
        let calls = candidates(&db, 123, "demo").unwrap();
        assert_eq!(
            confirmed(&calls, &pane()),
            Some(Launcher {
                session: SESSION.into(),
                run: RUN.into()
            })
        );
        assert!(confirmed(
            &calls,
            &Pane {
                folder: "/other".into(),
                ..pane()
            }
        )
        .is_none());
        assert!(confirmed(
            &calls,
            &Pane {
                command: vec!["sleep 20".into()],
                ..pane()
            }
        )
        .is_none());
        assert!(candidates(&db, 125, "demo").unwrap().is_empty());
        assert!(candidates(&db, 122, "demo").unwrap().is_empty());
        assert!(candidates(&db, 123, "demo-copy").unwrap().is_empty());
        assert_eq!(candidates(&db, 123, "other").unwrap().len(), 1);
    }

    #[test]
    fn examples_attaches_custom_servers_and_ambiguous_evidence_stay_unassigned() {
        for text in [
            "echo tmux new-session -s demo 'sleep 20'",
            "tmux new-session -Ad -s demo 'sleep 20'",
            "tmux -L different new-session -s demo 'sleep 20'",
            "tmux new -s demo",
            "tmux new -s demo -t another",
            "tmux new -s demo -c '$PWD'",
            "tmux new -s demo -s other 'sleep 20'",
            "cat <<EOF\ntmux new-session -s demo 'sleep 20'\nEOF",
            "echo 'example\ntmux new-session -s demo sleep 20\n'",
        ] {
            let db = journal();
            event(&db, "PreToolUse", 123.45, "job", text);
            event(&db, "PostToolUse", 124.0, "job", text);
            assert!(candidates(&db, 123, "demo").unwrap().is_empty(), "{text}");
        }
        let db = journal();
        for job in ["a", "b"] {
            event(&db, "PreToolUse", 123.45, job, SCRIPT);
            event(&db, "PostToolUse", 124.0, job, SCRIPT);
        }
        assert!(confirmed(&candidates(&db, 123, "demo").unwrap(), &pane()).is_none());
    }

    #[test]
    fn seeks_across_retained_activity_without_relying_on_the_recent_tail() {
        let db = journal();
        for n in 0..400 {
            event(&db, "PreToolUse", n as f64, "pre", "true");
            if n == 200 {
                event(&db, "PreToolUse", 200.2, "launch", SCRIPT);
                event(&db, "PostToolUse", 200.7, "launch", SCRIPT);
            }
        }
        assert_eq!(candidates(&db, 200, "demo").unwrap().len(), 1);
        assert!(candidates(&db, 399, "demo").unwrap().is_empty());
    }
}
