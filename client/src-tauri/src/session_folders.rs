//! Session folder actions and external terminal connections.
//! Folder availability checks only path syntax. A click verifies the exact
//! inspection and directory. External connections bind the indexed run and use the
//! attach-only CLI guard. Menus and renders never launch a process.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::State;
use zerus_client_core::details::{
    details_invocation, parse_details, parse_subagent_identity, subagent_identity_invocation,
};
use zerus_client_core::{paths, terminal_launch, Target, ViewRow};

use crate::composer::{fetch::Opener, lock};

const UNAVAILABLE: &str = "Session folder is unavailable.";
const CHANGED: &str = "The session state changed. Open its actions again.";

pub struct SessionFolders {
    dir: PathBuf,
    opener: Opener,
    terminal: Arc<Mutex<terminal_launch::Launcher>>,
}

impl SessionFolders {
    pub(crate) fn opener(&self) -> Opener {
        self.opener.clone()
    }

    pub fn new(dir: PathBuf, opener: Opener) -> Self {
        Self {
            dir,
            opener,
            terminal: Arc::new(Mutex::new(terminal_launch::Launcher::new(
                Default::default(),
            ))),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Folder {
    target: Target,
    archive_id: Option<String>,
    agent_id: Option<String>,
    directory: String,
    folder_launch: Option<FolderLaunch>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct FolderLaunch {
    id: String,
    created: i64,
}

impl Folder {
    // A tracked run or archive can have a working directory without a
    // conversation binding. This permits revealing that directory only.
    fn local_record_folder(&self) -> bool {
        self.target.computer.is_empty()
            && (self.target.conversation_id.is_empty() || self.target.run_id.is_empty())
            && match &self.archive_id {
                Some(id) => !id.is_empty(),
                None => !self.target.run_id.is_empty(),
            }
            && self.agent_id.is_none()
            && self.folder_launch.is_none()
    }

    fn permits(&self, kind: Kind) -> bool {
        match kind {
            Kind::Folder => {
                self.target.computer.is_empty() && (self.identified() || self.local_record_folder())
            }
            Kind::Shell => self.identified(),
        }
    }

    fn identified(&self) -> bool {
        let Some(launch) = &self.folder_launch else {
            return !self.target.run_id.is_empty() && !self.target.conversation_id.is_empty();
        };
        self.target.name.starts_with("sh/")
            && self.target.run_id.is_empty()
            && self.target.conversation_id.is_empty()
            && self.agent_id.is_none()
            && self.archive_id.is_none()
            && launch.created > 0
            && zerus_client_core::creation::canonical_uuid(&launch.id)
    }

    fn row(&self, pump: &crate::pump::Pump) -> Option<ViewRow> {
        if self.archive_id.as_deref().is_some_and(|id| !id.is_empty()) {
            // A live namesake cannot provide an archived directory.
            return None;
        }
        if self.local_record_folder() {
            let key = zerus_watch_protocol::key_for(Some(&self.target.run_id), "");
            return pump.row(&self.target.computer, &key);
        }
        match &self.folder_launch {
            Some(launch) => pump.row_for_launch(&self.target.computer, &launch.id),
            None => pump.row_named(&self.target.computer, &self.target.name),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Folder,
    Shell,
}

#[derive(Debug, Serialize)]
pub struct Availability {
    folder: bool,
    shell: bool,
    folder_hint: String,
}

fn absolute(computer: &str, directory: &str) -> bool {
    !directory.is_empty()
        && directory.len() <= 32 * 1024
        && !directory.chars().any(char::is_control)
        && paths::absolute(directory, paths::of(None, computer.is_empty()))
}

fn availability(computer: &str, directory: &str) -> Availability {
    let shell = absolute(computer, directory);
    let folder = computer.is_empty() && shell;
    Availability {
        folder,
        shell,
        folder_hint: if !computer.is_empty() {
            "Available only for sessions on this computer".into()
        } else if folder {
            format!("Open session folder in file manager\n{directory}")
        } else {
            "Session folder is unavailable".into()
        },
    }
}

#[tauri::command]
pub async fn session_folder_status(
    computer: String,
    directory: String,
) -> Result<Availability, String> {
    Ok(availability(&computer, &directory))
}

fn reveal_directory(path: &Path, open: impl FnOnce(&Path) -> bool) -> Result<(), String> {
    use std::io::ErrorKind;
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_dir() => return Err("The session path is not a folder.".into()),
        Ok(_) => {}
        Err(error) => {
            return Err(match error.kind() {
                ErrorKind::NotFound => "The session folder was deleted or moved.",
                ErrorKind::NotADirectory => "The session path is not a folder.",
                ErrorKind::PermissionDenied => "Permission denied for the session folder.",
                _ => "Could not check the session folder.",
            }
            .into())
        }
    }
    if !open(path) {
        return Err("Could not open the session folder in the file manager.".into());
    }
    Ok(())
}

fn current(row: Option<&ViewRow>, folder: &Folder) -> bool {
    if folder.local_record_folder() {
        return row.is_some_and(|row| {
            folder.archive_id.is_none()
                && row.tracked
                && row.name == folder.target.name
                && row.run_id.as_deref() == Some(&folder.target.run_id)
                && row
                    .conversation_id
                    .as_deref()
                    .unwrap_or_default()
                    .is_empty()
        });
    }
    if let Some(launch) = &folder.folder_launch {
        return folder.identified()
            && row.is_some_and(|row| {
                row.name == folder.target.name
                    && row.agent == "sh"
                    && !row.tracked
                    && row.state == "running"
                    && row.launch_id.as_ref() == Some(&launch.id)
                    && row.created == launch.created
                    && row.run_id.is_none()
                    && row.conversation_id.is_none()
            });
    }
    current_target(row, &folder.target)
}

fn current_target(row: Option<&ViewRow>, target: &Target) -> bool {
    row.is_some_and(|row| {
        !target.run_id.is_empty()
            && !target.conversation_id.is_empty()
            && row.name == target.name
            && row.run_id.as_deref() == Some(&target.run_id)
            && row.conversation_id.as_deref() == Some(&target.conversation_id)
    })
}

fn terminal_arguments(
    row: Option<&ViewRow>,
    target: &Target,
    online: bool,
) -> Result<Vec<String>, String> {
    // Startup may precede the first native conversation binding. External
    // attach needs the original live run, unlike inspected folder actions.
    let Some(row) = row.filter(|row| {
        !target.run_id.is_empty()
            && row.name == target.name
            && row.run_id.as_deref() == Some(&target.run_id)
            && (target.conversation_id.is_empty()
                || row.conversation_id.as_deref() == Some(&target.conversation_id))
    }) else {
        return Err(CHANGED.into());
    };
    let facts = zerus_client_core::terminal::TerminalFacts {
        cmd: row.agent.clone(),
        terminal_supported: row.terminal_supported,
        terminal_reported: row.terminal_reported,
        terminal_attach_supported: row.terminal_attach_supported,
        terminal_attach_reported: row.terminal_attach_reported,
        ..Default::default()
    };
    zerus_client_core::terminal::available(
        &facts,
        &serde_json::json!({}),
        &row.state,
        online,
        false,
    )?;
    let mut args = zerus_client_core::shell::open_arguments(&target.computer, &target.name, None);
    // A delayed external terminal can never resume a stopped session or attach
    // to an unrelated replacement that reuses its name.
    args.extend([
        "--existing".into(),
        "--run-id".into(),
        target.run_id.clone(),
    ]);
    Ok(args)
}

fn terminal_arguments_from(
    pump: &crate::pump::Pump,
    target: &Target,
) -> Result<Vec<String>, String> {
    let key = zerus_watch_protocol::key_for(Some(&target.run_id), "");
    terminal_arguments(
        pump.row(&target.computer, &key).as_ref(),
        target,
        pump.online(&target.computer),
    )
}

#[tauri::command]
pub async fn session_terminal_open(
    app: State<'_, crate::commands::AppState>,
    folders: State<'_, SessionFolders>,
    target: Target,
) -> Result<Option<String>, String> {
    if crate::actions::blocked() {
        return Err(crate::actions::REPLAY_NEEDS_HGS.into());
    }
    let pump = app.pump();
    let terminal = Arc::clone(&folders.terminal);
    let dir = folders.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut terminal = lock(&terminal);
        terminal.set_settings(crate::desk::terminal_settings(&dir));
        let args = terminal_arguments_from(&pump, &target)?;
        terminal.open_program(&zerus_client_core::default_hgs().to_string_lossy(), &args)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn inspected_directory(
    folder: &Folder,
    exit: zerus_client_core::Exit,
    fallback: &str,
) -> Option<String> {
    if folder.local_record_folder() {
        // A catalog path alone cannot authorize an open for an unbound run.
        // Require the same tracked session and an explicit current directory.
        #[derive(Deserialize)]
        struct Inspection {
            name: String,
            #[serde(default)]
            tracked: bool,
            archive_id: Option<String>,
            run_id: Option<String>,
            conversation_id: Option<String>,
            cwd: String,
        }
        let zerus_client_core::Exit::Code {
            code: 0, stdout, ..
        } = exit
        else {
            return None;
        };
        let fresh: Inspection = serde_json::from_slice(&stdout).ok()?;
        ((fresh.tracked || folder.archive_id.is_some())
            && fresh.archive_id == folder.archive_id
            && fresh.name == folder.target.name
            && fresh.run_id.as_deref().unwrap_or_default() == folder.target.run_id
            && fresh.conversation_id.as_deref().unwrap_or_default()
                == folder.target.conversation_id)
            .then_some(fresh.cwd)
    } else if let Some(launch) = &folder.folder_launch {
        // Never use the catalog's fallback path for an untracked terminal.
        // The current pane must report the launch and directory together.
        #[derive(Deserialize)]
        struct Inspection {
            name: String,
            tracked: bool,
            folder_launch: FolderLaunch,
            cwd: String,
        }
        let zerus_client_core::Exit::Code {
            code: 0, stdout, ..
        } = exit
        else {
            return None;
        };
        let fresh: Inspection = serde_json::from_slice(&stdout).ok()?;
        (folder.identified()
            && !fresh.tracked
            && fresh.name == folder.target.name
            && fresh.folder_launch == *launch)
            .then_some(fresh.cwd)
    } else if let Some(agent) = &folder.agent_id {
        parse_subagent_identity(&folder.target, agent, exit)?.cwd
    } else {
        Some(
            parse_details(&folder.target, exit)?
                .cwd
                .unwrap_or_else(|| fallback.into()),
        )
    }
}

#[tauri::command]
pub async fn session_folder_open(
    app: State<'_, crate::commands::AppState>,
    folders: State<'_, SessionFolders>,
    input: Folder,
    kind: Kind,
) -> Result<Option<String>, String> {
    if crate::actions::blocked() {
        return Err(crate::actions::REPLAY_NEEDS_HGS.into());
    }
    if !absolute(&input.target.computer, &input.directory) || !input.permits(kind) {
        return Err(UNAVAILABLE.into());
    }
    let pump = app.pump();
    let row = input.row(&pump);
    let archived = input.archive_id.as_ref().is_some_and(|id| !id.is_empty());
    if !archived && !current(row.as_ref(), &input) {
        return Err(CHANGED.into());
    }
    if matches!(kind, Kind::Shell) && !pump.online(&input.target.computer) {
        return Err("Connect to this session's host to open a shell.".into());
    }
    let call = if let Some(agent) = &input.agent_id {
        subagent_identity_invocation(&input.target, input.archive_id.as_deref(), agent)
            .ok_or(UNAVAILABLE)?
    } else {
        details_invocation(&input.target, input.archive_id.as_deref())
    };
    let hgs = zerus_client_core::default_hgs();
    let checked = input.clone();
    let fallback = row.map(|row| row.cwd).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let exit = zerus_client_core::run_limited(&hgs, &call, &[], 4 * 1024 * 1024)
            .map_err(|_| UNAVAILABLE)?;
        let directory = inspected_directory(&checked, exit, &fallback).ok_or(UNAVAILABLE)?;
        if directory != checked.directory {
            return Err(CHANGED.to_owned());
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())??;
    // Recheck after the read, including a run replaced while hgs was answering.
    if !archived && !current(input.row(&pump).as_ref(), &input) {
        return Err(CHANGED.into());
    }
    if matches!(kind, Kind::Shell) && !pump.online(&input.target.computer) {
        return Err("Connect to this session's host to open a shell.".into());
    }
    let opener = folders.opener.clone();
    let dir = folders.dir.clone();
    // Keep the maintained launcher in app state; no second shell/process stack.
    match kind {
        Kind::Folder => tauri::async_runtime::spawn_blocking(move || {
            reveal_directory(Path::new(&input.directory), &*opener.open)?;
            Ok(None)
        })
        .await
        .map_err(|error| error.to_string())?,
        Kind::Shell => {
            let terminal = Arc::clone(&folders.terminal);
            tauri::async_runtime::spawn_blocking(move || {
                let mut terminal = lock(&terminal);
                terminal.set_settings(crate::desk::terminal_settings(&dir));
                terminal.open_folder_shell(
                    &zerus_client_core::default_hgs().to_string_lossy(),
                    &input.target.computer,
                    &input.directory,
                )
            })
            .await
            .map_err(|error| error.to_string())?
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder() -> Folder {
        Folder {
            target: Target {
                computer: "peer".into(),
                name: "codex/sample-project/review".into(),
                run_id: "run-1".into(),
                conversation_id: "conversation-1".into(),
            },
            directory: "/srv/sample-project".into(),
            folder_launch: None,
            archive_id: None,
            agent_id: None,
        }
    }

    fn exit(value: serde_json::Value) -> zerus_client_core::Exit {
        zerus_client_core::Exit::Code {
            code: 0,
            stdout: serde_json::to_vec(&value).unwrap(),
            stderr: String::new(),
        }
    }

    fn terminal_row() -> ViewRow {
        ViewRow {
            name: folder().target.name,
            run_id: Some("run-1".into()),
            conversation_id: Some("conversation-1".into()),
            agent: "codex".into(),
            state: "running".into(),
            terminal_supported: true,
            ..Default::default()
        }
    }

    #[test]
    fn shell_folder_needs_the_same_live_launch_and_fresh_pane_on_its_host() {
        let id = "01020304-2222-4333-8444-555555555555";
        let name = "sh/sample/shell";
        let launch = json!({"id":id, "created":91});
        let mut input: Folder = serde_json::from_value(json!({
            "target":{"computer":"peer", "name":name, "run_id":"", "conversation_id":""},
            "directory":"/srv/project", "folder_launch":launch,
        }))
        .unwrap();
        let row = zerus_client_core::view::row(&json!({
            "cmd":"sh","name":name,"launch_id":id,"created":91,"cwd":"/srv/project"
        }));
        assert!(current(Some(&row), &input));
        let fresh =
            json!({"tracked":false, "name":name, "folder_launch":launch, "cwd":"/srv/project"});
        assert_eq!(
            inspected_directory(&input, exit(fresh.clone()), "").as_deref(),
            Some("/srv/project")
        );
        for field in ["folder_launch", "cwd", "name", "tracked"] {
            let mut older = fresh.clone();
            older.as_object_mut().unwrap().remove(field);
            assert!(inspected_directory(&input, exit(older), "/srv/project").is_none());
        }
        for (pointer, replacement) in [
            (
                "/folder_launch/id",
                json!("01020304-2222-4333-8444-666666666666"),
            ),
            ("/folder_launch/created", json!(90)),
            ("/tracked", json!(true)),
            ("/name", json!("sh/sample/other")),
        ] {
            let mut changed = fresh.clone();
            *changed.pointer_mut(pointer).unwrap() = replacement;
            assert!(inspected_directory(&input, exit(changed), "/srv/project").is_none());
        }
        assert!(!current(None, &input));
        for changed in [
            ViewRow {
                tracked: true,
                ..row.clone()
            },
            ViewRow {
                launch_id: None,
                ..row.clone()
            },
            ViewRow {
                created: 92,
                ..row.clone()
            },
            ViewRow {
                state: "stopped".into(),
                ..row.clone()
            },
            ViewRow {
                run_id: Some("run".into()),
                ..row.clone()
            },
        ] {
            assert!(!current(Some(&changed), &input));
        }
        input.agent_id = Some("child".into());
        assert!(!input.identified());
        input.agent_id = None;
        input.archive_id = Some("archive".into());
        assert!(!input.identified());
        input.archive_id = None;
        input.folder_launch = None;
        assert!(!input.identified());
    }

    #[test]
    fn external_connection_is_pinned_to_an_existing_local_or_remote_run() {
        let row = terminal_row();
        let mut target = folder().target;
        assert_eq!(
            terminal_arguments(Some(&row), &target, true).unwrap(),
            ["@peer", "a", &row.name, "--existing", "--run-id", "run-1"]
        );
        target.computer.clear();
        assert_eq!(
            terminal_arguments(Some(&row), &target, true).unwrap(),
            ["a", &row.name, "--existing", "--run-id", "run-1"]
        );
    }

    #[test]
    fn external_startup_connection_needs_only_its_original_run() {
        let mut target = folder().target;
        target.conversation_id.clear();
        for conversation_id in [None, Some(String::new()), Some("first-binding".into())] {
            let row = ViewRow {
                conversation_id,
                ..terminal_row()
            };
            assert_eq!(
                terminal_arguments(Some(&row), &target, true).unwrap(),
                ["@peer", "a", &row.name, "--existing", "--run-id", "run-1"]
            );
            // A remote folder still requires both IDs.
            assert!(!current_target(Some(&row), &target));
        }
    }

    #[test]
    fn external_startup_connection_keeps_source_and_no_resume_guards() {
        let mut target = folder().target;
        target.conversation_id.clear();
        let row = ViewRow {
            conversation_id: None,
            ..terminal_row()
        };
        assert!(terminal_arguments(None, &target, true).is_err());
        assert!(terminal_arguments(Some(&row), &target, false).is_err());
        for changed in [
            ViewRow {
                run_id: None,
                ..row.clone()
            },
            ViewRow {
                run_id: Some("replacement".into()),
                ..row.clone()
            },
            ViewRow {
                name: "codex/sample-project/renamed".into(),
                ..row.clone()
            },
            ViewRow {
                state: "paused".into(),
                ..row.clone()
            },
            ViewRow {
                state: "stopped".into(),
                ..row.clone()
            },
            ViewRow {
                terminal_supported: false,
                terminal_reported: true,
                ..row.clone()
            },
        ] {
            assert!(terminal_arguments(Some(&changed), &target, true).is_err());
        }
        target.run_id.clear();
        assert!(terminal_arguments(Some(&row), &target, true).is_err());
    }

    #[test]
    fn external_connection_selects_the_exact_indexed_run_when_labels_are_shared() {
        use zerus_client_core::{Change, ComputerId, ComputerStatus};
        let pump = crate::pump::Pump::default();
        let target = folder().target;
        let row = terminal_row();
        pump.push(Change::Replace {
            computer: ComputerId("peer".into()),
            rows: vec![
                ("run:run-1".into(), row.clone()),
                (
                    "run:other".into(),
                    ViewRow {
                        run_id: Some("other".into()),
                        conversation_id: Some("other".into()),
                        ..row
                    },
                ),
            ],
        });
        assert!(terminal_arguments_from(&pump, &target).is_ok());
        pump.push(Change::Remove {
            computer: ComputerId("peer".into()),
            key: "run:run-1".into(),
            reason: None,
        });
        assert_eq!(terminal_arguments_from(&pump, &target), Err(CHANGED.into()));
        pump.push(Change::Upsert {
            computer: ComputerId("peer".into()),
            key: "run:run-1".into(),
            row: terminal_row(),
        });
        pump.push(Change::Computer {
            computer: ComputerId("peer".into()),
            status: ComputerStatus::Ended,
        });
        assert!(terminal_arguments_from(&pump, &target).is_err());
    }

    #[test]
    fn external_connection_refuses_missing_changed_offline_stopped_or_unsupported_targets() {
        let row = terminal_row();
        let target = folder().target;
        assert!(terminal_arguments(None, &target, true).is_err());
        for key in ["name", "run", "conversation"] {
            let mut changed = target.clone();
            match key {
                "name" => changed.name = "codex/sample-project/replacement".into(),
                "run" => changed.run_id = "replacement".into(),
                _ => changed.conversation_id = "replacement".into(),
            }
            assert_eq!(
                terminal_arguments(Some(&row), &changed, true),
                Err(CHANGED.into())
            );
        }
        assert!(terminal_arguments(Some(&row), &target, false).is_err());
        for state in ["paused", "stopped", "archived"] {
            assert!(terminal_arguments(
                Some(&ViewRow {
                    state: state.into(),
                    ..row.clone()
                }),
                &target,
                true
            )
            .is_err());
        }
        for cmd in ["deepseek", "dsh", "opencode"] {
            assert!(terminal_arguments(
                Some(&ViewRow {
                    agent: cmd.into(),
                    terminal_supported: false,
                    ..row.clone()
                }),
                &target,
                true
            )
            .is_err());
        }
        let opencode = ViewRow {
            agent: "opencode".into(),
            terminal_supported: false,
            terminal_attach_supported: true,
            terminal_attach_reported: true,
            ..row
        };
        assert!(terminal_arguments(Some(&opencode), &target, true).is_ok());
    }

    #[test]
    fn peer_shell_never_stats_or_opens_a_local_namesake() {
        let state = availability("peer", "/srv/sample-project");
        assert!(state.shell);
        assert!(!state.folder);
        assert!(!folder().permits(Kind::Folder));
        assert!(folder().permits(Kind::Shell));
        assert_eq!(
            state.folder_hint,
            "Available only for sessions on this computer"
        );
        assert!(!availability("peer", "relative").shell);
        assert!(!availability("peer", "C:/project").shell);
    }

    #[test]
    fn known_paths_stay_clickable_and_report_missing_or_replaced_directories_on_click() {
        let parent = tempfile::tempdir().unwrap();
        let directory = parent.path().join("working folder");
        let path = directory.to_str().unwrap();
        std::fs::create_dir(&directory).unwrap();
        assert!(availability("", path).folder);
        assert!(reveal_directory(&directory, |selected| selected == directory).is_ok());
        assert_eq!(
            reveal_directory(&directory, |_| false).unwrap_err(),
            "Could not open the session folder in the file manager."
        );
        std::fs::remove_dir(&directory).unwrap();
        let state = availability("", path);
        assert!(state.folder && state.shell);
        assert_eq!(
            reveal_directory(&directory, |_| panic!("missing folder")).unwrap_err(),
            "The session folder was deleted or moved."
        );
        assert!(!directory.exists());
        std::fs::write(&directory, b"file").unwrap();
        assert_eq!(
            reveal_directory(&directory, |_| panic!("file")).unwrap_err(),
            "The session path is not a folder."
        );
        assert!(!availability("", "relative").folder);
        assert!(!availability("", "").shell);
    }

    #[test]
    fn a_local_folder_before_conversation_binding_requires_the_same_tracked_run() {
        let mut input = folder();
        input.target.computer.clear();
        input.target.conversation_id.clear();
        let row = ViewRow {
            tracked: true,
            conversation_id: None,
            ..terminal_row()
        };
        assert!(input.permits(Kind::Folder));
        assert!(!input.permits(Kind::Shell));
        assert!(current(Some(&row), &input));
        for other in [
            ViewRow {
                tracked: false,
                ..row.clone()
            },
            ViewRow {
                conversation_id: Some("bound".into()),
                ..row.clone()
            },
            ViewRow {
                run_id: Some("other".into()),
                ..row.clone()
            },
        ] {
            assert!(!current(Some(&other), &input));
        }
        let fresh = json!({"tracked":true,"name":input.target.name,"run_id":"run-1","cwd":"/work","phase":"unknown"});
        assert_eq!(
            inspected_directory(&input, exit(fresh.clone()), "").as_deref(),
            Some("/work")
        );
        for (field, value) in [
            ("run_id", json!("other")),
            ("name", json!("different")),
            ("conversation_id", json!("new")),
            ("tracked", json!(false)),
            ("cwd", json!(null)),
        ] {
            let mut other = fresh.clone();
            other[field] = value;
            assert!(inspected_directory(&input, exit(other), "/work").is_none());
        }
        input.agent_id = Some("child".into());
        assert!(!input.permits(Kind::Folder));
        input.agent_id = None;
        input.target.run_id.clear();
        assert!(!input.permits(Kind::Folder));
        input.archive_id = Some("saved".into());
        assert!(input.permits(Kind::Folder));
        assert!(!input.permits(Kind::Shell));
        assert!(inspected_directory(&input, exit(fresh), "/work").is_none());
        let archived = json!({"name":input.target.name,"archive_id":"saved","cwd":"/saved"});
        assert_eq!(
            inspected_directory(&input, exit(archived), "/live").as_deref(),
            Some("/saved")
        );
    }

    #[test]
    fn fresh_inspection_uses_present_empty_cwd_and_binds_both_ids() {
        let input = folder();
        let value =
            json!({"run_id":"run-1", "conversation_id":"conversation-1", "cwd":"/srv/current"});
        assert_eq!(
            inspected_directory(&input, exit(value.clone()), "/fallback").as_deref(),
            Some("/srv/current")
        );
        for key in ["run_id", "conversation_id"] {
            let mut changed = value.clone();
            changed[key] = json!("replacement");
            assert!(inspected_directory(&input, exit(changed), "/fallback").is_none());
        }
        let mut empty = value.clone();
        empty["cwd"] = json!("");
        assert_eq!(
            inspected_directory(&input, exit(empty), "/fallback").as_deref(),
            Some("")
        );
        let mut absent = value;
        absent.as_object_mut().unwrap().remove("cwd");
        assert_eq!(
            inspected_directory(&input, exit(absent), "/fallback").as_deref(),
            Some("/fallback")
        );
    }

    #[test]
    fn child_folder_is_its_own_exact_inspection_and_never_the_parent_fallback() {
        let mut input = folder();
        input.agent_id = Some("child-1".into());
        let value = json!({"name":input.target.name,"run_id":"run-1", "parent_conversation_id":"conversation-1", "agent_id":"child-1", "conversation_id":"child-conversation", "cwd":"/srv/child"});
        assert_eq!(
            inspected_directory(&input, exit(value.clone()), "/parent").as_deref(),
            Some("/srv/child")
        );
        for key in ["name", "run_id", "parent_conversation_id", "agent_id"] {
            let mut changed = value.clone();
            changed[key] = json!("replacement");
            assert!(inspected_directory(&input, exit(changed), "/parent").is_none());
        }
        let mut absent = value;
        absent.as_object_mut().unwrap().remove("cwd");
        assert!(inspected_directory(&input, exit(absent), "/parent").is_none());
    }
}
