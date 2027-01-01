//! The Sessions list's grouping for the webview: each row's project and
//! rank, and the ordered project headers, sent only when they change
//! (`Batch.groups`, `Batch.grouping`). The Tauri pump feeds it every row
//! change and the hub the presented organization. Qt: SessionsWindowRows.cpp
//! 289-338 (headers and members), SessionOrganization.cpp:87-90 (groupFor)
//! and 114-131 (orderedMembers).
use super::edit::Intent;
use super::layout::Layout;
use super::runs::Runs;
use super::{
    default_project, project_id, projects, sessions, INBOX, INBOX_COLOR, INBOX_NAME, MAX_PROJECTS,
};
use crate::{Change, ComputerId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// The most renames kept for the hub, which takes them only while edits are
/// accepted ([`Grouping::take_renames`]): as many as the layout remembers
/// members. The oldest go first.
pub const MAX_RENAMES: usize = super::layout::MAX_MEMBERS;

/// Bound the extra order index independently of the size of the catalog.
pub const WINDOW_KEYS: usize = 8192;

/// One row's place: its project and its rank inside it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupOut {
    pub computer: ComputerId,
    pub key: String,
    pub group: String,
    pub rank: u64,
    /// The archive read whose reply owns this placement. Live rows omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_request: Option<u64>,
}

/// One checked archive placement identity, without session content. The caller
/// supplies its page key and the computer's machine identity, as for live rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchivedRow {
    pub computer: ComputerId,
    pub key: String,
    pub machine: String,
    pub archive_id: String,
    pub run_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HeaderOut {
    pub id: String,
    pub name: String,
    /// The project's colour; None uses the palette slot.
    pub color: Option<String>,
    pub accessible: bool,
    pub collapsed: bool,
    pub is_default: bool,
    pub palette: usize,
}

/// Whether edits can run, and the catalog's status line (from `sync::Controller`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncView {
    pub ready: bool,
    /// Why edits cannot run, for the disabled entries.
    pub reason: Option<String>,
    pub busy: bool,
    pub status: String,
    pub status_error: bool,
    pub conflicts: usize,
    /// A one-time warning the hub raises, such as saved project changes it
    /// could not apply; cleared once a catalog state is adopted. Absent from
    /// the JSON when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// Presentation-only status: the saved local layout was refused and is
    /// retained. This carries no service writer/drain authority.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub layout_save_paused: bool,
}

impl Default for SyncView {
    fn default() -> Self {
        Self {
            ready: false,
            reason: Some(super::STARTING.into()),
            busy: false,
            status: String::new(),
            status_error: false,
            conflicts: 0,
            notice: None,
            layout_save_paused: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupingOut {
    /// A catalog is presented; before it, the list shows no headers.
    pub loaded: bool,
    pub default_project: String,
    pub headers: Vec<HeaderOut>,
    #[serde(flatten)]
    pub sync: SyncView,
}

#[derive(Debug)]
struct Slot {
    member: String,
    /// Only live, non-archived rows remember a run's project.
    run: Option<String>,
    title: String,
    group: String,
    rank: u64,
    /// Arrival order; a placement of many rows keeps it.
    seq: u64,
    /// Last window that received this row, including before projects loaded.
    shown: u64,
}

#[derive(Debug)]
struct ArchiveSlot {
    row: ArchivedRow,
    group: String,
    rank: u64,
    dirty: bool,
}

#[derive(Debug)]
struct ArchivePage {
    /// The shown page, including while an empty next reply raises Archive changed.
    request: u64,
    answered: u64,
    rows: Vec<ArchiveSlot>,
}

type At = (ComputerId, String);

#[derive(Debug)]
struct Discovered {
    id: String,
    folder: String,
    launcher: Option<At>,
}

#[derive(Debug)]
pub struct Grouping {
    pub(crate) layout: Layout,
    runs: Runs,
    loaded: bool,
    revision: Option<u64>,
    /// id, name, colour, accessible.
    projects: Vec<(String, String, Option<String>, bool)>,
    listed: HashMap<String, usize>,
    default: String,
    membership: Arc<BTreeMap<String, String>>,
    rows: HashMap<At, Slot>,
    discovered: HashMap<At, Discovered>,
    folder_projects: HashMap<String, HashMap<String, Option<String>>>,
    /// Only the last produced page's identities, at most 50 per configured computer.
    archives: BTreeMap<ComputerId, ArchivePage>,
    archive_reset_through: u64,
    dirty: BTreeSet<At>,
    /// Zero keeps the unpaged observer contract. Advancing this stamp
    /// starts a new empty window without walking the mirror.
    window: u64,
    sent: Option<GroupingOut>,
    sync: SyncView,
    /// Renames for the hub ([`Grouping::take_renames`]), at most [`MAX_RENAMES`].
    renames: VecDeque<(String, String)>,
    next_seq: u64,
    headers_dirty: bool,
    /// The layout size after the last prune from `observe`.
    prune_floor: usize,
}

impl Default for Grouping {
    fn default() -> Self {
        Self::new(Layout::default())
    }
}

/// Sort sessions by name (SessionsWindow.cpp:2603-2608): titles case-folded,
/// then as written, then by member. Qt compares with localeAwareCompare,
/// which has no equivalent here.
pub fn by_name(mut rows: Vec<(String, String)>) -> Vec<String> {
    rows.sort_by_cached_key(|(member, title)| {
        (title.to_lowercase(), title.clone(), member.clone())
    });
    rows.into_iter().map(|(member, _)| member).collect()
}

impl Grouping {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            runs: Runs::default(),
            loaded: false,
            revision: None,
            projects: Vec::new(),
            listed: HashMap::new(),
            default: INBOX.into(),
            membership: Arc::default(),
            rows: HashMap::new(),
            discovered: HashMap::new(),
            folder_projects: HashMap::new(),
            archives: BTreeMap::new(),
            archive_reset_through: 0,
            dirty: BTreeSet::new(),
            window: 0,
            sent: None,
            sync: SyncView::default(),
            renames: VecDeque::new(),
            next_seq: 0,
            headers_dirty: true,
            prune_floor: 0,
        }
    }

    /// Resolve a live row through the same placement used by the desktop list.
    pub fn row_project(&self, computer: &ComputerId, key: &str) -> Option<(String, String)> {
        let project = &self.rows.get(&(computer.clone(), key.to_owned()))?.group;
        Some((project.clone(), self.project_name(project)?))
    }

    pub fn project_name(&self, id: &str) -> Option<String> {
        self.projects
            .iter()
            .find(|(key, _, _, accessible)| key == id && *accessible)
            .map(|(_, name, ..)| name.clone())
    }

    /// The current project of an identity, including one whose live row left.
    pub fn group_for(&self, member: &str) -> String {
        self.membership
            .get(member)
            .filter(|project| self.listed.contains_key(project.as_str()))
            .cloned()
            .unwrap_or_else(|| self.default.clone())
    }

    // Never write a guess into the shared organization. Explicit membership
    // wins even for Inbox. A shared folder with several owners is ambiguous.
    fn inferred_project(&self, at: &At, member: &str) -> Option<String> {
        let terminal = self.discovered.get(at)?;
        if self.membership.contains_key(member) {
            return None;
        }
        let (machine, _) = member.split_once('\n')?;
        if let Some(parent) = terminal.launcher.as_ref().and_then(|at| self.rows.get(at)) {
            if parent.member.split_once('\n')?.0 == machine {
                return Some(self.group_for(&parent.member));
            }
        }
        let folders = self.folder_projects.get(machine)?;
        let mut path = terminal.folder.as_str();
        // tmux paths are Unix paths even when the viewer runs on Windows.
        while !path.is_empty() {
            if let Some(project) = folders.get(path) {
                return project.clone();
            }
            path = path.rsplit_once('/')?.0;
        }
        None
    }

    fn place(
        &mut self,
        at: At,
        member: String,
        run: Option<String>,
        title: String,
        seq: u64,
    ) -> bool {
        let group = self
            .inferred_project(&at, &member)
            .unwrap_or_else(|| self.group_for(&member));
        // Qt's run_groups is distinct from the rename token map. Unchanged
        // observations do not refresh the written age (SessionOrganization.cpp:239-243).
        let mut run_changed = false;
        if let Some((machine, run)) = member
            .split_once('\n')
            .and_then(|(machine, _)| run.as_deref().map(|run| (machine, run)))
        {
            let project = self
                .membership
                .get(&member)
                .map(String::as_str)
                .filter(|project| self.listed.contains_key(*project));
            if self.layout.run_project(machine, run) != project {
                run_changed = self.layout.remember_run(machine, run, project);
            }
        }
        let rank = self.layout.rank(&group, &member);
        let prior = self.rows.get(&at);
        let shown = prior.map_or(0, |slot| slot.shown);
        if shown == self.window && prior.is_none_or(|slot| slot.group != group || slot.rank != rank)
        {
            self.dirty.insert(at.clone());
        }
        self.rows.insert(
            at,
            Slot {
                member,
                run,
                title,
                group,
                rank,
                seq,
                shown,
            },
        );
        run_changed
    }

    fn upsert(&mut self, computer: &ComputerId, key: &str, row: &crate::ViewRow) {
        let run = row
            .run_id
            .as_ref()
            .filter(|run| !run.is_empty() && row.state != "archived" && row.archive_id.is_none())
            .cloned();
        if let Some(d) = &row.discovered_terminal {
            let at = (computer.clone(), key.to_owned());
            let launcher = d
                .launcher_run
                .as_ref()
                .map(|run| (computer.clone(), format!("run:{run}")));
            // Do not move an existing terminal when its shell changes directory.
            if self
                .discovered
                .get(&at)
                .is_none_or(|old| old.id != d.id || old.folder.is_empty())
            {
                let folder = [&row.cwd_canonical, &row.cwd, &row.git_root]
                    .into_iter()
                    .find(|path| path.starts_with('/') && path.len() <= 4096)
                    .cloned()
                    .unwrap_or_default();
                self.discovered.insert(
                    at,
                    Discovered {
                        id: d.id.clone(),
                        folder,
                        launcher,
                    },
                );
            } else if let Some(old) = self.discovered.get_mut(&at) {
                // The creating tool may finish after the first tmux listing.
                // Keep the original folder and a previously observed launcher.
                if old.launcher.is_none() {
                    old.launcher = launcher;
                }
            }
        } else if !self.discovered.is_empty() {
            self.discovered.remove(&(computer.clone(), key.to_owned()));
        }
        self.upsert_with_run(computer, key, &row.machine, &row.name, &row.title, run);
    }

    fn upsert_with_run(
        &mut self,
        computer: &ComputerId,
        key: &str,
        machine: &str,
        name: &str,
        title: &str,
        run: Option<String>,
    ) {
        let at = (computer.clone(), key.to_owned());
        let member = super::member(machine, name);
        let slot = self.rows.get(&at);
        let seq = slot.map(|slot| slot.seq);
        let remembered = key
            .strip_prefix("run:")
            .and_then(|run| self.runs.observe(machine, run, name));
        // Durable tokens can be evicted while the row is still visible.
        // The live slot also covers saved sessions keyed by session ID.
        let previous = remembered.or_else(|| {
            let slot = slot?;
            if slot.member == member
                || machine.is_empty()
                || name.is_empty()
                || machine.contains('\n')
                || name.contains('\n')
                || slot.member.split_once('\n')?.0 != machine
                || slot.run != run
            {
                return None;
            }
            let same_run = key
                .strip_prefix("run:")
                .is_some_and(|id| !id.is_empty() && Some(id) == run.as_deref());
            let same_session = run.is_none()
                && key
                    .strip_prefix("id:")
                    .is_some_and(crate::creation::canonical_uuid);
            (same_run || same_session).then(|| slot.member.clone())
        });
        if let Some(old) = previous {
            self.renamed(old, &member);
        }
        let seq = seq.unwrap_or_else(|| {
            self.next_seq += 1;
            self.next_seq
        });
        if self.loaded {
            if self.place(at, member, run, title.to_owned(), seq) {
                // A run write can evict another computer's oldest remembered run.
                self.reposition_archives();
            }
        } else {
            // Before the first catalog the row is only recorded: no placement,
            // no rank, no group. A rename above has already moved the layout's
            // place, but cannot move membership (none is known yet); the hub's
            // Renamed intent settles it once edits are accepted.
            let shown = self.rows.get(&at).map_or(0, |slot| slot.shown);
            self.rows.insert(
                at,
                Slot {
                    member,
                    run,
                    title: title.to_owned(),
                    group: String::new(),
                    rank: 0,
                    seq,
                    shown,
                },
            );
        }
    }

    fn renamed(&mut self, old: String, member: &str) {
        self.layout.rename(&old, member);
        self.runs.rename(&old, member);
        let explicit = self.membership.contains_key(&old);
        if explicit {
            let membership = Arc::make_mut(&mut self.membership);
            if let Some(project) = membership.remove(&old) {
                membership.insert(member.to_owned(), project);
            }
        }
        // Only the hub can prove that the absence of an old member is
        // authoritative rather than the effect of its own unsaved draft.
        // Even fallback renames wait for that check before tokens advance.
        if self.renames.len() >= MAX_RENAMES {
            self.renames.pop_front();
        }
        self.renames.push_back((old, member.to_owned()));
    }

    /// Startup runs off the main thread and may follow the first row batch.
    pub fn replace_runs(&mut self, mut runs: Runs) {
        runs.merge_missing(&self.runs);
        self.runs = runs;
        let mut slots: Vec<_> = self
            .rows
            .iter()
            .map(|(at, slot)| {
                (
                    slot.seq,
                    at.clone(),
                    slot.member.clone(),
                    slot.run.clone(),
                    slot.title.clone(),
                )
            })
            .collect();
        slots.sort_unstable_by_key(|slot| slot.0);
        for (_, at, member, run, title) in slots {
            if let Some((machine, name)) = member.split_once('\n') {
                self.upsert_with_run(&at.0, &at.1, machine, name, &title, run);
            }
        }
    }

    pub fn take_runs(&mut self) -> Option<super::runs::Snapshot> {
        self.runs.take_dirty()
    }

    /// Projects-only copy. Never used by shared edits or session placement.
    pub fn local_windows_projects(
        &self,
        organization: &Value,
        node: &str,
    ) -> Result<Value, &'static str> {
        self.layout
            .overlay_local_windows_folders(organization, node)
    }

    pub fn edit_local_windows_folder(
        &mut self,
        catalog: &Value,
        node: &str,
        project: &str,
        change: &super::folder_edit::Change,
    ) -> Result<(), String> {
        self.layout
            .edit_local_windows_folder(catalog, node, project, Some(node), change)
    }

    /// A rename is recoverable (durable draft), or its old member was absent.
    pub fn acknowledge_rename(&mut self, from: &str, to: &str) {
        self.runs.acknowledge_rename(from, to);
    }

    /// A row change from the pump.
    pub fn observe(&mut self, change: &Change) {
        match change {
            Change::Upsert { computer, key, row } => self.upsert(computer, key, row),
            Change::Remove { computer, key, .. } => {
                let at = (computer.clone(), key.clone());
                self.rows.remove(&at);
                self.discovered.remove(&at);
                self.dirty.remove(&at);
            }
            Change::Replace { computer, rows } => {
                let keep: HashSet<&str> = rows.iter().map(|(key, _)| key.as_str()).collect();
                self.rows
                    .retain(|(owner, key), _| owner != computer || keep.contains(key.as_str()));
                self.dirty
                    .retain(|(owner, key)| owner != computer || keep.contains(key.as_str()));
                self.discovered
                    .retain(|(owner, key), _| owner != computer || keep.contains(key.as_str()));
                // Resolve launchers regardless of tmux listing order.
                for (key, row) in rows {
                    if row.discovered_terminal.is_none() {
                        self.upsert(computer, key, row);
                    }
                }
                for (key, row) in rows {
                    if row.discovered_terminal.is_some() {
                        self.upsert(computer, key, row);
                    }
                }
            }
            Change::Computer {
                computer,
                status: crate::ComputerStatus::Ended,
            } => {
                self.archives.remove(computer);
            }
            _ => {}
        }
        if self.loaded
            && self.layout.len() > super::layout::MAX_MEMBERS.max(self.prune_floor) + 1024
        {
            self.prune_layout();
            self.prune_floor = self.layout.len();
        }
    }

    fn prune_layout(&mut self) {
        self.prune_layout_with(&HashSet::new());
    }

    fn prune_layout_with(&mut self, page: &HashSet<String>) {
        let listed: HashSet<String> = self.rows.values().map(|slot| slot.member.clone()).collect();
        let retained: HashSet<_> = self
            .archives
            .values()
            .flat_map(|page| page.rows.iter())
            .map(|slot| super::archive_member(&slot.row.machine, &slot.row.archive_id))
            .collect();
        let membership = Arc::clone(&self.membership);
        self.layout.prune(|member| {
            listed.contains(member)
                || membership.contains_key(member)
                || page.contains(member)
                || retained.contains(member)
        });
    }

    /// Place one archive page: explicit archive membership, then the run's
    /// last project if it still exists, then the default (Qt observe,
    /// SessionOrganization.cpp:223-247). A page adds no live rows or stream
    /// changes. The normal archive reader rejects oversized pages; this
    /// boundary also caps work at [`crate::reads::ARCHIVE_PAGE_ROWS`].
    pub fn place_archived(&mut self, rows: &[ArchivedRow]) -> Vec<GroupOut> {
        self.place_archive_rows(rows.iter())
    }

    fn place_archive_rows<'a>(
        &mut self,
        rows: impl Iterator<Item = &'a ArchivedRow>,
    ) -> Vec<GroupOut> {
        let mut page = HashSet::new();
        let out = rows
            .take(crate::reads::ARCHIVE_PAGE_ROWS)
            .map(|row| {
                let (group, rank) = self.archive_place(row);
                page.insert(super::archive_member(&row.machine, &row.archive_id));
                GroupOut {
                    computer: row.computer.clone(),
                    key: row.key.clone(),
                    group,
                    rank,
                    archive_request: None,
                }
            })
            .collect();
        if self.layout.len() > super::layout::MAX_MEMBERS.max(self.prune_floor) + 1024 {
            self.prune_layout_with(&page);
            self.prune_floor = self.layout.len();
        }
        out
    }

    /// Read-only archive membership for bounded search hits; no placement cache.
    pub fn archive_project(&self, row: &ArchivedRow) -> String {
        let member = super::archive_member(&row.machine, &row.archive_id);
        self.membership
            .get(&member)
            .map(String::as_str)
            .filter(|project| self.listed.contains_key(*project))
            .or_else(|| {
                self.layout
                    .run_project(&row.machine, &row.run_id)
                    .filter(|project| self.listed.contains_key(*project))
            })
            .unwrap_or(&self.default)
            .to_owned()
    }

    fn archive_place(&mut self, row: &ArchivedRow) -> (String, u64) {
        let member = super::archive_member(&row.machine, &row.archive_id);
        let project = self.archive_project(row);
        let rank = self.layout.rank(&project, &member);
        (project, rank)
    }

    /// Produce the reply's placement before retaining its identities. The caller
    /// holds the pump lock across both: no delta for this request can exist before
    /// this snapshot. A later edit's delta may beat IPC delivery; the UI merges it
    /// by archive_request after applying that reply (SessionsWindowRows.cpp:266-300).
    /// The caller checks that this computer is still configured and its source current.
    pub fn retain_archive_page(
        &mut self,
        computer: &ComputerId,
        request: u64,
        rows: &[ArchivedRow],
    ) -> Option<Vec<GroupOut>> {
        if request <= self.archive_reset_through
            || self
                .archives
                .get(computer)
                .is_some_and(|page| request <= page.answered)
        {
            return None;
        }
        let rows = rows.iter().filter(|row| &row.computer == computer);
        // ArchiveBrowser.cpp:37 keeps the shown rows on an empty next reply.
        // Their deltas keep the shown request; the answered watermark still
        // rejects a late reply older than this empty answer.
        if rows.clone().next().is_none() {
            if let Some(page) = self
                .archives
                .get_mut(computer)
                .filter(|page| !page.rows.is_empty())
            {
                page.answered = request;
                return Some(Vec::new());
            }
        }
        let mut out = self.place_archive_rows(rows.clone());
        for place in &mut out {
            place.archive_request = Some(request);
        }
        let retained = rows
            .zip(&out)
            .map(|(row, place)| ArchiveSlot {
                row: row.clone(),
                group: place.group.clone(),
                rank: place.rank,
                dirty: false,
            })
            .collect();
        self.archives.insert(
            computer.clone(),
            ArchivePage {
                request,
                answered: request,
                rows: retained,
            },
        );
        Some(out)
    }

    /// Explicit page reset, separate from hiding/cancelling in-flight reads.
    /// The watermark also rejects a pre-reset reply that arrives late.
    pub fn reset_archive_pages(&mut self, through: u64) {
        self.archive_reset_through = self.archive_reset_through.max(through);
        self.archives.retain(|_, page| page.request > through);
    }

    fn reposition_archive_computer(&mut self, computer: &ComputerId) {
        let Some(mut page) = self.archives.remove(computer) else {
            return;
        };
        for slot in &mut page.rows {
            let (group, rank) = self.archive_place(&slot.row);
            if slot.group != group || slot.rank != rank {
                slot.group = group;
                slot.rank = rank;
                slot.dirty = true;
            }
        }
        self.archives.insert(computer.clone(), page);
    }

    fn reposition_archives(&mut self) {
        let computers: Vec<_> = self.archives.keys().cloned().collect();
        for computer in computers {
            self.reposition_archive_computer(&computer);
        }
    }

    /// The organization the list shows; `revision` changes whenever it does.
    pub fn present(
        &mut self,
        organization: &Value,
        membership: Arc<BTreeMap<String, String>>,
        revision: u64,
    ) {
        if self.revision == Some(revision) {
            return;
        }
        self.revision = Some(revision);
        self.loaded = true;
        self.headers_dirty = true;
        let listed_projects: Vec<&Value> = projects(organization)
            .iter()
            .filter(|project| !project_id(project).is_empty())
            .take(MAX_PROJECTS)
            .collect();
        self.projects = listed_projects
            .iter()
            .map(|project| {
                (
                    project_id(project).to_owned(),
                    project["name"].as_str().unwrap_or("").to_owned(),
                    project["color"]
                        .as_str()
                        .filter(|color| !color.is_empty())
                        .map(str::to_owned),
                    project["accessible"].as_bool().unwrap_or(true),
                )
            })
            .collect();
        if self.projects.is_empty() {
            self.projects.push((
                INBOX.into(),
                INBOX_NAME.into(),
                Some(INBOX_COLOR.into()),
                true,
            ));
        }
        self.listed = self
            .projects
            .iter()
            .enumerate()
            .map(|(index, (id, ..))| (id.clone(), index))
            .collect();
        self.default = default_project(organization, self.layout.default_project());
        if !self.listed.contains_key(&self.default) {
            self.default = self.projects[0].0.clone();
        }
        self.membership = membership;
        // Startup tokens may reveal a rename before any organization was
        // presented. Keep its project/rank while the hub writes that intent;
        // a second writer that already removed the old member stays untouched.
        if !self.renames.is_empty() {
            let membership = Arc::make_mut(&mut self.membership);
            for (old, new) in &self.renames {
                if let Some(project) = membership.remove(old) {
                    membership.insert(new.clone(), project);
                }
            }
        }
        self.folder_projects.clear();
        for project in &listed_projects {
            if project["accessible"] != false {
                let id = project_id(project);
                for folder in super::folders(project) {
                    if !folder.path.starts_with('/') {
                        continue;
                    }
                    self.folder_projects
                        .entry(folder.machine)
                        .or_default()
                        .entry(folder.path.trim_end_matches('/').to_owned())
                        .and_modify(|owner| {
                            if owner.as_deref() != Some(id) {
                                *owner = None;
                            }
                        })
                        .or_insert_with(|| Some(id.to_owned()));
                }
            }
            for member in sessions(project) {
                if self.membership.contains_key(member) {
                    self.layout.rank(project_id(project), member);
                }
            }
        }
        if self.layout.len() > super::layout::MAX_MEMBERS {
            self.prune_layout();
            self.prune_floor = self.layout.len();
        }
        let mut slots: Vec<_> = self
            .rows
            .iter()
            .map(|(at, slot)| {
                (
                    slot.seq,
                    at.clone(),
                    slot.member.clone(),
                    slot.run.clone(),
                    slot.title.clone(),
                )
            })
            .collect();
        slots.sort_unstable_by_key(|slot| slot.0);
        for (seq, at, member, run, title) in slots {
            self.place(at, member, run, title, seq);
        }
        self.reposition_archives();
    }

    /// Replaces the saved layout, keeping the observed rows, membership and
    /// what was sent; the rows are placed again against the new layout.
    pub fn replace_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.prune_floor = 0;
        self.headers_dirty = true;
        if self.loaded {
            let mut slots: Vec<_> = self
                .rows
                .iter()
                .map(|(at, slot)| {
                    (
                        slot.seq,
                        at.clone(),
                        slot.member.clone(),
                        slot.run.clone(),
                        slot.title.clone(),
                    )
                })
                .collect();
            slots.sort_unstable_by_key(|slot| slot.0);
            for (seq, at, member, run, title) in slots {
                self.place(at, member, run, title, seq);
            }
        }
        self.reposition_archives();
    }

    pub fn runs_seeded(&self) -> bool {
        self.layout.runs_seeded()
    }

    pub fn presentation_seeded(&self) -> Result<bool, &'static str> {
        self.layout.presentation_seeded()
    }

    pub fn windows_folders_import_layout(
        &self,
    ) -> Result<Option<super::layout::Layout>, &'static str> {
        self.layout
            .windows_folders_import_pending()
            .map(|pending| pending.then(|| self.layout.clone()))
    }

    pub fn seed_windows_folders(
        &mut self,
        seed: super::layout::WindowsFoldersSeed,
        context: &super::layout::WindowsFoldersContext<'_>,
    ) -> Result<bool, &'static str> {
        let changed = self.layout.seed_windows_folders(seed, context)?;
        if changed {
            let layout = std::mem::take(&mut self.layout);
            self.replace_layout(layout);
        }
        Ok(changed)
    }

    pub fn seed_presentation(
        &mut self,
        seed: super::layout::PresentationSeed,
    ) -> Result<(), &'static str> {
        if self.layout.seed_presentation(seed)? {
            if let Some(default) = self
                .layout
                .default_project()
                .filter(|id| self.listed.contains_key(*id))
            {
                self.default = default.into();
            }
            let layout = std::mem::take(&mut self.layout);
            self.replace_layout(layout);
        }
        Ok(())
    }

    /// Merge a seed read on a worker into the current layout, retaining newer
    /// native assignments. Reobserve live rows: implicit assignments made
    /// while the read was pending must remove their old Qt run memory again.
    pub fn seed_runs(&mut self, groups: &serde_json::Map<String, Value>) -> usize {
        if self.layout.runs_seeded() {
            return 0;
        }
        let imported = self.layout.seed_runs(groups);
        let layout = std::mem::take(&mut self.layout);
        self.replace_layout(layout);
        imported
    }

    pub fn set_sync(&mut self, sync: SyncView) {
        // A status publication cannot move a row. Check it against the
        // last sent view without forcing a flush of later pages.
        self.sync = sync;
    }

    /// A device-local default, as Qt's presentation overlay. Existing explicit
    /// assignments stay put; implicit rows follow the selected default.
    pub fn set_default_project(&mut self, project: &str) -> Result<(), String> {
        if !self.loaded
            || !self
                .projects
                .iter()
                .any(|(id, _, _, accessible)| id == project && *accessible)
        {
            return Err(super::edit::GONE.into());
        }
        self.layout.set_default_project(Some(project.into()));
        self.default = project.into();
        let layout = std::mem::take(&mut self.layout);
        self.replace_layout(layout);
        Ok(())
    }

    pub fn set_collapsed(&mut self, project: &str, collapsed: bool) {
        self.layout.set_collapsed(project, collapsed);
        self.headers_dirty = true;
    }

    /// The local side of an edit; the hub presents the edited organization next.
    pub fn edited(&mut self, intent: &Intent) {
        match intent {
            Intent::Move {
                members,
                project,
                before,
            } => self.layout.place(project, members, before.as_deref()),
            Intent::Create { id, members, .. } => self.layout.place(id, members, None),
            Intent::Sort { project, members } => self.layout.sort(project, members),
            Intent::Delete {
                project,
                destination,
                ..
            } => {
                if self.default == *project {
                    self.layout.set_default_project(Some(destination.clone()));
                }
                self.layout.forget(project);
            }
            Intent::Color { .. }
            | Intent::Rename { .. }
            | Intent::Reorder { .. }
            | Intent::Renamed { .. }
            | Intent::AddFolder { .. }
            | Intent::Folder { .. }
            | Intent::FolderStyled { .. } => {}
            Intent::CreateFolder { .. } => {}
        }
        self.revision = None;
        self.headers_dirty = true;
    }

    /// Read a bounded slice of saved order even before the live rows arrive.
    /// Only same-machine names may be sent to a catalog reader.
    pub fn window_names(&self, projects: &[String], machine: &str, offset: usize) -> Vec<String> {
        projects
            .iter()
            .take(64)
            .flat_map(|id| self.layout.ordered_members(id))
            .take(2048)
            .filter_map(|member| member.split_once('\n'))
            .filter(|(host, _)| *host == machine)
            .skip(offset)
            .take(48)
            .map(|(_, name)| name.to_owned())
            .collect()
    }

    /// Walk up the displayed project order, including the end of the
    /// preceding expanded section when a launch is near a header. Limit
    /// both empty header visits and member visits, even on a sparse host.
    fn preceding<'a>(
        &'a self,
        project: &'a str,
        member: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        let start = self.listed.get(project).copied().unwrap_or(0);
        let earlier = self.projects[..start]
            .iter()
            .rev()
            .take(crate::batch::PAGE_TAIL)
            .filter(|(id, ..)| !self.layout.collapsed(id))
            .flat_map(|(id, ..)| {
                self.layout
                    .ordered_members(id)
                    .rev()
                    .map(move |m| (id.as_str(), m))
            });
        self.layout
            .predecessors(project, member)
            .map(move |m| (project, m))
            .chain(earlier)
            .take(crate::batch::PAGE_TAIL)
    }

    /// Same-machine display hints for an early local launch. Limit visits
    /// before filtering so a shared project cannot trigger a roster scan.
    pub fn launch_neighbours(&self, machine: &str, name: &str) -> Vec<String> {
        if machine.is_empty() || machine.contains('\n') || name.is_empty() || name.contains('\n') {
            return Vec::new();
        }
        let member = super::member(machine, name);
        let project = self.group_for(&member);
        let mut names: Vec<_> = self
            .preceding(&project, &member)
            // A saved tail can still contain a former member. Only use
            // another project's slots while its current assignment agrees.
            .filter(|(owner, m)| *owner == project || self.group_for(m) == *owner)
            .filter_map(|(_, m)| m.split_once('\n'))
            .filter(|(host, n)| {
                *host == machine
                    && !n.is_empty()
                    && n.len() <= 1024
                    && !n.chars().any(char::is_control)
            })
            .map(|(_, n)| n.to_owned())
            .collect();
        names.reverse();
        names
    }

    /// A project's listed rows in list order, with their titles.
    pub fn members_of(&self, project: &str) -> Vec<(String, String)> {
        let mut rows: Vec<&Slot> = self
            .rows
            .values()
            .filter(|slot| slot.group == project)
            .collect();
        rows.sort_by_key(|slot| slot.rank);
        rows.into_iter()
            .map(|slot| (slot.member.clone(), slot.title.clone()))
            .collect()
    }

    pub fn default_project(&self) -> &str {
        &self.default
    }

    fn out(&self) -> GroupingOut {
        let headers = if self.loaded {
            self.projects
                .iter()
                .enumerate()
                .map(|(at, (id, name, color, accessible))| HeaderOut {
                    id: id.clone(),
                    name: name.clone(),
                    color: color.clone(),
                    accessible: *accessible,
                    collapsed: self.layout.collapsed(id),
                    is_default: *id == self.default,
                    palette: at % 8,
                })
                .collect()
        } else {
            Vec::new()
        };
        GroupingOut {
            loaded: self.loaded,
            default_project: self.default.clone(),
            headers,
            sync: self.sync.clone(),
        }
    }

    pub fn can_cluster(&self) -> bool {
        self.loaded && self.projects.len() > 1
    }

    /// Pending upserts are stored in key order. Even a single project's
    /// display ranks can be unrelated to those keys.
    pub(crate) fn can_rank_pending(&self, at_page_start: bool) -> bool {
        // A multi-project run also chooses a preferred project from the
        // current viewport. Keep that choice at the start of a page.
        (self.loaded && self.projects.len() == 1) || (at_page_start && self.can_cluster())
    }

    /// Check both page tails against the current layout once per pull.
    /// A project move, reorder or collapse can invalidate earlier hints.
    pub(crate) fn predecessor_filter<'a>(&'a self, target: &'a At) -> impl Fn(&At) -> bool + 'a {
        let row = self.rows.get(target);
        let earlier: Vec<_> = row
            .into_iter()
            .filter(|slot| self.listed.get(&slot.group).is_some_and(|&index| index > 0))
            .flat_map(|slot| {
                self.preceding(&slot.group, &slot.member)
                    .filter(|(project, _)| *project != slot.group)
            })
            .collect();
        move |candidate| {
            if target.0 != candidate.0 {
                return false;
            }
            let (Some(row), Some(other)) = (row, self.rows.get(candidate)) else {
                return false;
            };
            if row.group == other.group {
                return other.rank < row.rank
                    && row.rank - other.rank
                        <= crate::batch::PAGE_TAIL as u64 * super::layout::GAP;
            }
            earlier.contains(&(other.group.as_str(), other.member.as_str()))
        }
    }

    /// Keep a page local to a few projects. Only sort a bounded slice of
    /// existing keys, retain no row payloads and never change actual ranks.
    pub fn cluster<T>(
        &self,
        keys: &mut [T],
        viewport: &[crate::git::RowInterest],
        locate: impl Fn(&T) -> (ComputerId, String),
    ) {
        debug_assert!(keys.len() <= WINDOW_KEYS);
        let preferred = viewport.iter().find_map(|r| {
            self.rows
                .get(&(ComputerId(r.computer.clone()), r.key.clone()))
                .map(|s| s.group.as_str())
        });
        keys.sort_by_cached_key(|key| {
            self.rows
                .get(&locate(key))
                .map_or((true, "", u64::MAX), |slot| {
                    (
                        Some(slot.group.as_str()) != preferred,
                        slot.group.as_str(),
                        slot.rank,
                    )
                })
        });
    }

    /// Record delivery after coalescing, including rows delivered before
    /// the first project snapshot. Unseen rows pick up their latest rank
    /// here, so a revision flushes moves only for rows already shown.
    pub fn project_batch(&mut self, batch: &mut crate::Batch, more: bool) {
        if more && !self.headers_dirty && batch.replaces.is_empty() {
            batch.groups = self.page_groups(&batch.upserts);
            batch.grouping = self.take_headers();
            return;
        }
        for row in batch
            .upserts
            .iter()
            .chain(batch.replaces.iter().flat_map(|r| &r.rows))
        {
            let at = (row.computer.clone(), row.key.clone());
            if let Some(slot) = self.rows.get_mut(&at) {
                if slot.shown != self.window {
                    slot.shown = self.window;
                    if self.loaded {
                        self.dirty.insert(at);
                    }
                }
            }
        }
        (batch.groups, batch.grouping) = self.take();
    }

    /// Direct projection for an ordinary page. New rows need no
    /// intermediate insertion into the set of outstanding moves.
    fn page_groups(&mut self, rows: &[crate::RowOut]) -> Vec<GroupOut> {
        rows.iter()
            .filter_map(|row| {
                let at = (row.computer.clone(), row.key.clone());
                let slot = self.rows.get_mut(&at)?;
                let first = slot.shown != self.window;
                slot.shown = self.window;
                if !(self.dirty.remove(&at) || first && self.loaded) {
                    return None;
                }
                Some(GroupOut {
                    computer: at.0,
                    key: at.1,
                    group: slot.group.clone(),
                    rank: slot.rank,
                    archive_request: None,
                })
            })
            .collect()
    }

    /// What changed since the last take.
    pub fn take(&mut self) -> (Vec<GroupOut>, Option<GroupingOut>) {
        let mut groups: Vec<_> = std::mem::take(&mut self.dirty)
            .into_iter()
            .filter_map(|at| {
                let slot = self.rows.get(&at)?;
                Some(GroupOut {
                    computer: at.0,
                    key: at.1,
                    group: slot.group.clone(),
                    rank: slot.rank,
                    archive_request: None,
                })
            })
            .collect();
        for (computer, page) in &mut self.archives {
            for slot in &mut page.rows {
                if std::mem::take(&mut slot.dirty) {
                    groups.push(GroupOut {
                        computer: computer.clone(),
                        key: slot.row.key.clone(),
                        group: slot.group.clone(),
                        rank: slot.rank,
                        archive_request: Some(page.request),
                    });
                }
            }
        }
        (groups, self.take_headers())
    }

    fn take_headers(&mut self) -> Option<GroupingOut> {
        if !std::mem::take(&mut self.headers_dirty)
            && self
                .sent
                .as_ref()
                .is_some_and(|sent| sent.sync == self.sync)
        {
            return None;
        }
        let out = self.out();
        (self.sent.as_ref() != Some(&out)).then(|| {
            self.sent = Some(out.clone());
            out
        })
    }

    /// Empty renderer. Only mark placements as the corresponding rows
    /// are replayed, never send a catalog of assignments ahead of them.
    pub fn start_window(&mut self) -> impl Sized + use<> {
        self.window += 1;
        self.sent = None;
        self.headers_dirty = true;
        std::mem::take(&mut self.dirty)
    }

    /// A reloaded webview: everything again.
    pub fn resend(&mut self) {
        // Before the first catalog rows have no group yet; present sends them.
        self.dirty = if self.loaded {
            self.rows.keys().cloned().collect()
        } else {
            BTreeSet::new()
        };
        self.sent = None;
        self.headers_dirty = true;
    }

    /// The renames seen since the last call, oldest first.
    pub fn take_renames(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.renames).into()
    }

    pub fn take_layout(&mut self) -> Option<Vec<u8>> {
        self.layout.take_dirty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::members;
    use crate::ViewRow;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn demand_reads_only_the_requested_hosts_saved_project_order() {
        let mut layout = Layout::default();
        for member in ["peer\nz", "other\nx", "peer\na"] {
            layout.rank("p", member);
        }
        let grouping = Grouping::new(layout);
        assert_eq!(grouping.window_names(&["p".into()], "peer", 0), ["z", "a"]);
        assert_eq!(grouping.window_names(&["p".into()], "peer", 1), ["a"]);
        assert!(grouping.window_names(&["p".into()], "none", 0).is_empty());
    }

    fn row(machine: &str, name: &str) -> ViewRow {
        ViewRow {
            machine: machine.into(),
            name: name.into(),
            title: name.rsplit('/').next().unwrap_or(name).into(),
            ..ViewRow::default()
        }
    }

    fn upsert(key: &str, machine: &str, name: &str) -> Change {
        Change::Upsert {
            computer: ComputerId::local(),
            key: key.into(),
            row: row(machine, name),
        }
    }

    fn organization(alpha: &[&str], beta: &[&str]) -> Value {
        json!({"default_project": "ungrouped", "projects": [
            {"id": "alpha", "name": "Alpha", "color": "#3fb950", "sessions": alpha},
            {"id": "beta", "name": "Beta", "color": "", "accessible": false, "sessions": beta},
            {"id": "ungrouped", "name": "Inbox", "color": "#8d9baa", "sessions": []}]})
    }

    fn present(grouping: &mut Grouping, org: &Value, revision: u64) {
        grouping.present(org, Arc::new(members(org)), revision);
    }

    #[test]
    fn terminal_learns_its_launcher_after_the_first_listing_without_relearning_its_folder() {
        let host = ComputerId::local();
        let mut grouping = Grouping::default();
        let mut org = organization(&["host\ncreator"], &[]);
        org["projects"][1]["accessible"] = json!(true);
        org["projects"][1]["folders"] = json!([{"machine":"host","path":"/changed"}]);
        present(&mut grouping, &org, 1);
        grouping.observe(&upsert("run:parent", "host", "creator"));
        let at = (host.clone(), "name:terminal".to_owned());
        let mut terminal = row("host", "terminal");
        terminal.cwd = "/tmp/server".into();
        terminal.discovered_terminal = Some(crate::untracked_shell::Observation {
            id: "22:3:100".into(),
            program: "unknown".into(),
            launcher: None,
            launcher_run: None,
        });
        grouping.upsert(&host, &at.1, &terminal);
        assert_eq!(grouping.rows[&at].group, "ungrouped");
        terminal.cwd = "/changed".into();
        terminal.discovered_terminal.as_mut().unwrap().launcher_run = Some("parent".into());
        grouping.upsert(&host, &at.1, &terminal);
        assert_eq!(grouping.rows[&at].group, "alpha");
        assert_eq!(grouping.discovered[&at].folder, "/tmp/server");
        org["projects"][2]["sessions"] = json!(["host\nterminal"]);
        present(&mut grouping, &org, 2);
        assert_eq!(grouping.rows[&at].group, "ungrouped");
    }

    #[test]
    fn discovered_terminals_use_only_unambiguous_local_evidence() {
        let mut grouping = Grouping::default();
        let mut org = organization(&["host\ncreator"], &[]);
        org["projects"][0]["folders"] = json!([{"machine":"host","path":"/repo/"}]);
        org["projects"][1]["accessible"] = json!(true);
        org["projects"][1]["folders"] = json!([{"machine":"host","path":"/repo/other"}]);
        present(&mut grouping, &org, 1);
        let host = ComputerId::local();
        let at = (host.clone(), "name:terminal".to_owned());
        let mut terminal = row("host", "terminal");
        terminal.cwd = "/repo/src".into();
        terminal.discovered_terminal = Some(crate::untracked_shell::Observation {
            id: "22:3:100".into(),
            program: "unknown".into(),
            launcher: None,
            launcher_run: None,
        });
        grouping.upsert(&host, &at.1, &terminal);
        assert_eq!(grouping.rows[&at].group, "alpha");
        terminal.cwd = "/repo/other".into();
        grouping.upsert(&host, &at.1, &terminal);
        assert_eq!(grouping.rows[&at].group, "alpha");
        terminal.discovered_terminal.as_mut().unwrap().id = "22:4:101".into();
        grouping.upsert(&host, &at.1, &terminal);
        assert_eq!(grouping.rows[&at].group, "beta");
        org["projects"][0]["folders"] = json!([{"machine":"host","path":"/repo/other"}]);
        present(&mut grouping, &org, 2);
        assert_eq!(grouping.rows[&at].group, "ungrouped");
        let d = terminal.discovered_terminal.as_mut().unwrap();
        d.id = "22:5:102".into();
        d.launcher_run = Some("parent".into());
        grouping.observe(&Change::Replace {
            computer: host.clone(),
            rows: vec![
                (at.1.clone(), terminal),
                ("run:parent".into(), row("host", "creator")),
            ],
        });
        assert_eq!(grouping.rows[&at].group, "alpha");
        org["projects"][1]["sessions"] = json!(["host\nterminal"]);
        present(&mut grouping, &org, 3);
        assert_eq!(grouping.rows[&at].group, "beta");
        grouping.observe(&Change::Replace {
            computer: host,
            rows: vec![],
        });
        assert!(grouping.discovered.is_empty());
    }

    #[test]
    fn choosing_a_local_default_moves_only_implicit_rows_and_survives_restart() {
        let mut grouping = Grouping::default();
        let org = organization(&["workstation\nclaude/p/explicit"], &[]);
        for name in ["explicit", "implicit"] {
            grouping.observe(&upsert(name, "workstation", &format!("claude/p/{name}")));
        }
        present(&mut grouping, &org, 1);
        grouping.take();
        assert!(grouping.set_default_project("gone").is_err());
        assert!(
            grouping.set_default_project("beta").is_err(),
            "inaccessible project"
        );
        grouping.set_default_project("alpha").unwrap();
        let (rows, view) = grouping.take();
        assert_eq!(view.unwrap().default_project, "alpha");
        assert!(rows
            .iter()
            .any(|r| r.key == "implicit" && r.group == "alpha"));
        grouping.set_default_project("ungrouped").unwrap();
        let (rows, _) = grouping.take();
        assert!(rows
            .iter()
            .any(|r| r.key == "implicit" && r.group == "ungrouped"));
        assert!(!rows
            .iter()
            .any(|r| r.key == "explicit" && r.group != "alpha"));
        grouping.set_default_project("alpha").unwrap();
        let mut restored = Grouping::new(Layout::from_json(&grouping.take_layout().unwrap()));
        present(&mut restored, &org, 1);
        assert_eq!(restored.default_project(), "alpha");
        assert_eq!(
            org["default_project"], "ungrouped",
            "shared catalog untouched"
        );
    }

    #[test]
    fn a_notice_reaches_the_headers_json_only_while_set() {
        let mut grouping = Grouping::default();
        let (_, out) = grouping.take();
        let json = serde_json::to_value(out.unwrap()).unwrap();
        assert!(json.get("notice").is_none(), "absent when there is none");
        assert!(json.get("layout_save_paused").is_none());
        let legacy: GroupingOut = serde_json::from_value(json).unwrap();
        assert!(!legacy.sync.layout_save_paused);
        grouping.set_sync(SyncView {
            notice: Some("The saved project changes were not applied.".into()),
            layout_save_paused: true,
            ..SyncView::default()
        });
        let (_, out) = grouping.take();
        let json = serde_json::to_value(out.unwrap()).unwrap();
        assert_eq!(
            json["notice"],
            "The saved project changes were not applied."
        );
        assert_eq!(json["layout_save_paused"], true);
        let back: GroupingOut = serde_json::from_value(json).unwrap();
        assert!(back.sync.layout_save_paused);
        assert_eq!(
            back.sync.notice.as_deref(),
            Some("The saved project changes were not applied.")
        );
    }

    fn assigned(groups: &[GroupOut]) -> Vec<(&str, &str)> {
        groups
            .iter()
            .map(|g| (g.key.as_str(), g.group.as_str()))
            .collect()
    }

    #[test]
    fn sync_publications_keep_assignments_with_their_window_pages() {
        let mut grouping = Grouping::default();
        let org = organization(&[], &[]);
        present(&mut grouping, &org, 1);
        let (_, initial) = grouping.take();
        let initial = initial.unwrap();
        let mut pending = crate::Coalescer::new();
        for i in 0..512 {
            let change = upsert(
                &format!("row{i:03}"),
                "workstation",
                &format!("claude/p/s{i}"),
            );
            grouping.observe(&change);
            pending.push(change);
        }
        let busy = SyncView {
            busy: true,
            notice: Some("Sync in progress".into()),
            ..initial.sync.clone()
        };
        let mut seen = HashSet::new();
        for (page, sync) in [&initial.sync, &busy, &busy, &initial.sync]
            .into_iter()
            .enumerate()
        {
            present(&mut grouping, &org, 1);
            grouping.set_sync(sync.clone());
            let (mut batch, more) = pending.take_window(128, &[], &grouping);
            grouping.project_batch(&mut batch, more);
            let (groups, headers) = (batch.groups, batch.grouping);
            assert_eq!(groups.len(), 128);
            let keys: HashSet<_> = batch.upserts.iter().map(|r| &r.key).collect();
            for group in groups {
                assert!(keys.contains(&group.key));
                assert!(seen.insert(group.key));
            }
            assert_eq!(headers.is_some(), matches!(page, 1 | 3));
            if let Some(out) = headers {
                assert_eq!(out.headers, initial.headers);
                assert_eq!(&out.sync, sync);
            }
        }
        assert_eq!(seen.len(), 512);
        assert_eq!(grouping.take(), (vec![], None));
    }

    #[test]
    fn a_future_row_uses_the_latest_project_when_its_page_arrives() {
        let mut grouping = Grouping::default();
        grouping.start_window();
        let mut pending = crate::Coalescer::new();
        present(&mut grouping, &organization(&[], &[]), 1);
        for i in 0..384 {
            let change = upsert(
                &format!("row{i:03}"),
                "workstation",
                &format!("claude/p/s{i}"),
            );
            grouping.observe(&change);
            pending.push(change);
        }
        let mut page = |grouping: &mut Grouping| {
            let (mut batch, more) = pending.take_window(128, &[], grouping);
            grouping.project_batch(&mut batch, more);
            batch
        };
        let first = page(&mut grouping);
        assert_eq!(first.groups.len(), 128);
        assert!(first.groups.iter().all(|g| g.group == INBOX));
        present(
            &mut grouping,
            &organization(
                &["workstation\nclaude/p/s0", "workstation\nclaude/p/s383"],
                &[],
            ),
            2,
        );
        let second = page(&mut grouping);
        assert_eq!(second.groups.len(), 129);
        assert!(second
            .groups
            .iter()
            .any(|g| g.key == "row000" && g.group == "alpha"));
        assert!(!second.groups.iter().any(|g| g.key == "row383"));
        let last = page(&mut grouping);
        assert_eq!(last.groups.len(), 128);
        assert!(last
            .groups
            .iter()
            .any(|g| g.key == "row383" && g.group == "alpha"));
        assert_eq!(grouping.take(), (vec![], None));
    }

    #[test]
    fn a_new_revision_still_flushes_moves_outside_the_window_page() {
        let mut grouping = Grouping::default();
        present(&mut grouping, &organization(&[], &[]), 1);
        grouping.observe(&upsert("earlier", "workstation", "claude/p/old"));
        let (groups, initial) = grouping.take();
        assert_eq!(assigned(&groups), [("earlier", INBOX)]);

        grouping.observe(&upsert("later", "workstation", "claude/p/new"));
        present(
            &mut grouping,
            &organization(&["workstation\nclaude/p/old"], &[]),
            2,
        );
        grouping.set_sync(initial.unwrap().sync);
        // Header values can be equal across an actual membership change.
        let mut batch = crate::Batch::default();
        grouping.project_batch(&mut batch, true);
        let (groups, headers) = (batch.groups, batch.grouping);
        assert_eq!(assigned(&groups), [("earlier", "alpha"), ("later", INBOX)]);
        assert!(headers.is_none());
        assert_eq!(grouping.take(), (vec![], None));
    }

    #[test]
    fn rows_join_their_project_or_the_default_and_are_sent_when_that_changes() {
        let mut grouping = Grouping::new(Layout::default());
        grouping.observe(&upsert(
            "run:1",
            "workstation",
            "claude/sample-project/review",
        ));
        grouping.observe(&upsert("run:2", "workstation", "kimi/docs-site/landing"));
        let (groups, out) = grouping.take();
        assert!(groups.is_empty(), "before the catalog nothing is placed");
        assert!(!out.unwrap().loaded);
        present(
            &mut grouping,
            &organization(&["workstation\nclaude/sample-project/review"], &[]),
            1,
        );
        let (groups, out) = grouping.take();
        assert_eq!(
            assigned(&groups),
            [("run:1", "alpha"), ("run:2", "ungrouped")],
            "the first placement of both rows"
        );
        let out = out.unwrap();
        assert!(out.loaded);
        assert_eq!(
            out.headers
                .iter()
                .map(|h| h.id.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta", "ungrouped"]
        );
        assert_eq!(
            (
                out.headers[1].color.clone(),
                out.headers[1].accessible,
                out.headers[1].palette
            ),
            (None, false, 1)
        );
        assert!(out.headers[2].is_default);
        grouping.observe(&upsert("run:2", "workstation", "kimi/docs-site/landing"));
        assert_eq!(
            grouping.take(),
            (vec![], None),
            "an unchanged row sends nothing"
        );
        grouping.observe(&Change::Remove {
            computer: ComputerId::local(),
            key: "run:2".into(),
            reason: None,
        });
        grouping.observe(&upsert("run:2", "workstation", "kimi/docs-site/landing"));
        assert_eq!(
            assigned(&grouping.take().0),
            [("run:2", "ungrouped")],
            "a returning row is sent again"
        );
    }

    #[test]
    fn a_launch_keeps_its_neighbours_when_the_walk_passes_it_before_the_pull() {
        let mut grouping = Grouping::default();
        let mut pending = crate::Coalescer::new();
        present(&mut grouping, &organization(&[], &[]), 1);
        let mut push = |i: usize, journal: bool| {
            let key = format!("row{i:03}");
            let change = upsert(&key, "workstation", &format!("claude/p/s{i}"));
            grouping.observe(&change);
            pending.hint_catalog_row(&ComputerId::local(), &key, journal);
            pending.push(change);
        };
        for i in 0..800 {
            push(i, i == 500);
        }
        let (first, more) = pending.take_window(128, &[], &grouping);
        assert!(more);
        for (i, entry) in first.upserts[..=24].iter().enumerate() {
            assert_eq!(entry.key, format!("row{}", 500 - i));
        }
        let mut all = first.upserts;
        while !pending.is_empty() {
            all.extend(pending.take_window(128, &[], &grouping).0.upserts);
        }
        assert_eq!(all.len(), 800);
        assert_eq!(
            all.iter().map(|r| &r.key).collect::<HashSet<_>>().len(),
            800
        );
    }

    #[test]
    fn launch_hints_use_the_saved_position_without_extending_or_scanning_the_layout() {
        let mut layout = Layout::default();
        for i in 0..50 {
            layout.rank("ungrouped", &format!("workstation\nclaude/p/s{i}"));
        }
        layout.rank("ungrouped", "peer\nclaude/p/remote");
        layout.rank("ungrouped", "workstation\narchive\nold");
        layout.rank("alpha", "workstation\nclaude/p/elsewhere");
        let mut grouping = Grouping::new(layout);
        present(&mut grouping, &organization(&[], &[]), 1);
        let before = grouping.layout.to_json();
        let names =
            |r: std::ops::Range<usize>| r.map(|i| format!("claude/p/s{i}")).collect::<Vec<_>>();
        assert_eq!(
            grouping.launch_neighbours("workstation", "claude/p/new"),
            names(28..50)
        );
        assert_eq!(
            grouping.launch_neighbours("workstation", "claude/p/s40"),
            names(16..40)
        );
        assert!(grouping
            .launch_neighbours("workstation", "claude/p/s0")
            .is_empty());
        assert!(grouping
            .launch_neighbours("other", "claude/p/new")
            .is_empty());
        assert_eq!(grouping.layout.to_json(), before);
    }

    #[test]
    fn launch_predecessors_cross_only_nearby_expanded_headers_with_one_shared_budget() {
        let mut layout = Layout::default();
        for i in 0..50 {
            layout.rank("alpha", &format!("host\nclaude/p/{i}"));
        }
        layout.rank("alpha", "other\nclaude/p/remote");
        layout.rank("alpha", "host\narchive\nold");
        layout.rank("beta", "host\nclaude/p/b");
        layout.rank("ungrouped", "host\nclaude/p/u");
        let mut grouping = Grouping::new(layout);
        let mut org = organization(&[], &["host\nclaude/p/b"]);
        org["projects"][0]["sessions"] = json!((0..50)
            .map(|i| format!("host\nclaude/p/{i}"))
            .collect::<Vec<_>>());
        present(&mut grouping, &org, 1);
        let names = |start| (start..50).map(|i| format!("claude/p/{i}"));
        let last = "claude/p/u".to_owned();
        let lookup = |g: &Grouping| g.launch_neighbours("host", "claude/p/new");
        assert_eq!(
            lookup(&grouping),
            names(30)
                .chain(["claude/p/b".into(), last.clone()])
                .collect::<Vec<_>>()
        );
        grouping.layout.set_collapsed("beta", true);
        assert_eq!(
            lookup(&grouping),
            names(29).chain([last.clone()]).collect::<Vec<_>>()
        );
        org["projects"].as_array_mut().unwrap().swap(0, 2);
        present(&mut grouping, &org, 2);
        assert_eq!(lookup(&grouping), std::slice::from_ref(&last));

        let mut projects = vec![json!({"id":"alpha"})];
        projects.extend((0..crate::batch::PAGE_TAIL).map(|i| json!({"id":format!("empty{i}")})));
        projects.push(json!({"id":"ungrouped"}));
        present(&mut grouping, &json!({"projects": projects}), 3);
        assert_eq!(lookup(&grouping), [last]);
    }

    #[test]
    fn the_preceding_project_tail_is_rechecked_before_a_split_pull() {
        for collapsed in [false, true] {
            let mut grouping = Grouping::default();
            let org = organization(&["host\nclaude/p/previous"], &[]);
            present(&mut grouping, &org, 1);
            let mut pending = crate::Coalescer::new();
            let mut push = |key: &str, journal| {
                let change = upsert(key, "host", &format!("claude/p/{key}"));
                grouping.observe(&change);
                pending.hint_catalog_row(&ComputerId::local(), key, journal);
                pending.push(change);
            };
            // Fill the queue with unrelated rows ranked after the launch.
            push("launch", false);
            for i in 0..300 {
                push(&format!("base{i}"), false);
            }
            push("launch", true);
            push("previous", false);
            pending.hint_catalog_neighbours(&ComputerId::local(), "launch", &grouping);
            grouping.layout.set_collapsed("alpha", collapsed);
            for i in 300..400 {
                let key = format!("base{i}");
                let change = upsert(&key, "host", &format!("claude/p/{key}"));
                grouping.observe(&change);
                pending.hint_catalog_row(&ComputerId::local(), &key, false);
                pending.push(change);
            }
            let (first, more) = pending.take_window(128, &[], &grouping);
            assert!(more);
            assert_eq!(first.upserts[0].key, "launch");
            assert_eq!(first.upserts[1].key == "previous", !collapsed);
            let mut all = first.upserts;
            while !pending.is_empty() {
                all.extend(pending.take_window(128, &[], &grouping).0.upserts);
            }
            assert_eq!(all.len(), 402);
            assert_eq!(
                all.iter().map(|r| &r.key).collect::<HashSet<_>>().len(),
                402
            );
        }
    }

    #[test]
    fn a_saved_launch_rank_can_have_predecessors_in_a_later_page() {
        let mut layout = Layout::default();
        for i in [799, 500] {
            layout.rank("ungrouped", &format!("workstation\nclaude/p/s{i}"));
        }
        let mut grouping = Grouping::new(layout);
        present(&mut grouping, &organization(&[], &[]), 1);
        let mut pending = crate::Coalescer::new();
        for i in 0..900 {
            let key = format!("row{i:03}");
            let change = upsert(&key, "workstation", &format!("claude/p/s{i}"));
            grouping.observe(&change);
            pending.hint_catalog_row(&ComputerId::local(), &key, i == 500);
            pending.push(change);
            if i == 799 {
                pending.hint_catalog_neighbours(&ComputerId::local(), "row500", &grouping);
            }
        }
        let (first, _) = pending.take_window(128, &[], &grouping);
        assert_eq!(first.upserts[0].key, "row500");
        assert_eq!(first.upserts[1].key, "row799");
        assert!(!first.upserts.iter().any(|r| r.key == "row499"));
    }

    #[test]
    fn a_new_session_brings_the_pending_cards_just_above_it_in_the_same_project() {
        let mut grouping = Grouping::default();
        let mut pending = crate::Coalescer::new();
        present(
            &mut grouping,
            &organization(&["workstation\nclaude/p/s798"], &[]),
            1,
        );
        for i in 0..800 {
            let key = format!("row{i:03}");
            let change = upsert(&key, "workstation", &format!("claude/p/s{i}"));
            grouping.observe(&change);
            pending.hint_catalog_row(&ComputerId::local(), &key, false);
            pending.push(change);
        }
        // The journal can land a pull later than the final baseline page.
        let (first, more) = pending.take_window(128, &[], &grouping);
        assert!(more);
        let change = upsert("tail", "workstation", "claude/p/launched");
        grouping.observe(&change);
        pending.hint_catalog_row(&ComputerId::local(), "tail", true);
        pending.push(change);
        let (second, more) = pending.take_window(128, &[], &grouping);
        assert!(more);
        assert_eq!(second.upserts.len(), 128);
        assert_eq!(second.upserts[0].key, "tail");
        // The ordinary cluster may also include alpha's row798. It must
        // not displace a neighbour in the promoted project prefix.
        assert_eq!(second.upserts[1].key, "row799");
        assert_eq!(second.upserts[2].key, "row797");
        assert!(!second.upserts.iter().any(|r| r.key == "row750"));
        let mut all = first.upserts;
        all.extend(second.upserts);
        while !pending.is_empty() {
            all.extend(pending.take_window(128, &[], &grouping).0.upserts);
        }
        assert_eq!(all.len(), 801);
        assert_eq!(
            all.iter().map(|r| &r.key).collect::<HashSet<_>>().len(),
            801
        );
    }

    #[test]
    fn single_project_backlog_refills_by_rank_in_the_middle_of_a_pull() {
        let mut grouping = Grouping::default();
        assert!(!grouping.can_rank_pending(true));
        assert!(!grouping.can_rank_pending(false));
        let mut org = organization(&[], &[]);
        org["projects"] = json!([org["projects"][2]]);
        present(&mut grouping, &org, 1);
        let mut pending = crate::Coalescer::new();
        let append = |grouping: &mut Grouping, pending: &mut crate::Coalescer, start| {
            for i in start..start + 512 {
                let change = upsert(
                    &format!("row{:04}", 1023 - i),
                    "workstation",
                    &format!("claude/p/s{i}"),
                );
                grouping.observe(&change);
                pending.push(change);
            }
        };
        append(&mut grouping, &mut pending, 0);
        // The first pull is immediate, in key order. The next one sorts
        // 384 keys, leaving 128 ranked keys for the following pull.
        let (first, _) = pending.take_window(128, &[], &grouping);
        assert_eq!(first.upserts[0].key, "row0512");
        let (second, _) = pending.take_window(256, &[], &grouping);
        assert_eq!(second.upserts[0].key, "row1023");
        append(&mut grouping, &mut pending, 512);
        let (third, more) = pending.take_window(256, &[], &grouping);
        assert!(more);
        assert_eq!(third.upserts[0].key, "row0767");
        assert_eq!(third.upserts[127].key, "row0640");
        assert_eq!(third.upserts[128].key, "row0511");
        assert_eq!(third.upserts[255].key, "row0384");
    }

    #[test]
    fn clustered_backlog_prefers_the_active_project_without_losing_updates() {
        let mut grouping = Grouping::default();
        let mut pending = crate::Coalescer::new();
        for i in 0..800 {
            let change = upsert(
                &format!("row{i:03}"),
                "workstation",
                &format!("claude/p/s{i}"),
            );
            grouping.observe(&change);
            pending.push(change);
        }
        present(
            &mut grouping,
            &organization(
                &["workstation\nclaude/p/s750", "workstation\nclaude/p/s740"],
                &[],
            ),
            1,
        );
        assert!(grouping.can_cluster());
        assert!(grouping.can_rank_pending(true));
        assert!(!grouping.can_rank_pending(false));
        let (first, more) = pending.take_window(128, &[], &grouping);
        assert!(more);
        let selected = crate::git::RowInterest {
            computer: String::new(),
            key: "row750".into(),
        };
        let (second, more) = pending.take_window(128, &[selected], &grouping);
        assert!(more);
        assert_eq!(second.upserts[0].key, "row750");
        assert_eq!(second.upserts[1].key, "row740");
        pending.push(upsert("row780", "workstation", "claude/p/new"));
        let mut seen: BTreeSet<_> = first
            .upserts
            .into_iter()
            .chain(second.upserts)
            .map(|r| r.key)
            .collect();
        loop {
            let (batch, more) = pending.take_window(128, &[], &grouping);
            for item in batch.upserts {
                if item.key == "row780" {
                    assert_eq!(item.row.name, "claude/p/new");
                }
                assert!(seen.insert(item.key));
            }
            if !more {
                break;
            }
        }
        assert_eq!(seen.len(), 800);
    }

    #[test]
    fn ranks_keep_the_catalog_order_then_arrivals_and_collapsing_sends_the_headers() {
        let mut grouping = Grouping::new(Layout::default());
        for (key, name) in [
            ("run:1", "claude/p/one"),
            ("run:2", "claude/p/two"),
            ("run:3", "claude/p/three"),
            ("run:4", "claude/p/four"),
            ("run:5", "claude/p/five"),
        ] {
            grouping.observe(&upsert(key, "workstation", name));
        }
        present(
            &mut grouping,
            &organization(
                &["workstation\nclaude/p/three", "workstation\nclaude/p/one"],
                &[],
            ),
            1,
        );
        let (mut groups, _) = grouping.take();
        groups.sort_by_key(|g| g.rank);
        let keys = |project: &str| {
            groups
                .iter()
                .filter(|g| g.group == project)
                .map(|g| g.key.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(keys("alpha"), ["run:3", "run:1"], "the catalog's order");
        assert_eq!(
            keys("ungrouped"),
            ["run:2", "run:4", "run:5"],
            "the rows no project lists stay in the Inbox, in arrival order"
        );
        grouping.set_collapsed("alpha", true);
        let (groups, out) = grouping.take();
        assert!(groups.is_empty());
        assert!(out.unwrap().headers[0].collapsed);
        assert!(grouping.take_layout().is_some());
    }

    #[test]
    fn no_projects_give_qt_s_general_project() {
        let mut grouping = Grouping::new(Layout::default());
        grouping.present(
            &json!({"default_project": "ungrouped", "projects": []}),
            Arc::default(),
            1,
        );
        let out = grouping.take().1.unwrap();
        assert_eq!(out.headers.len(), 1);
        assert_eq!(
            (out.headers[0].id.as_str(), out.headers[0].name.as_str()),
            ("ungrouped", "General")
        );
        assert_eq!(out.default_project, "ungrouped");
    }

    // SessionOrganization::observe, 223-231: a run last seen before exit is
    // still the same session after an unseen rename.
    #[test]
    fn a_persisted_run_follows_an_unseen_rename_once_and_keeps_its_rank() {
        let old = "workstation\nclaude/p/old";
        let new = "workstation\nclaude/p/new";
        let org = organization(&["workstation\nclaude/p/first", old], &[]);
        let mut first = Grouping::default();
        present(&mut first, &org, 1);
        first.observe(&upsert("run:one", "workstation", "claude/p/old"));
        let rank = first.layout.rank("alpha", old);
        let layout = first.take_layout().unwrap();
        let runs = first
            .take_runs()
            .expect("a live run is remembered separately")
            .to_json();
        assert!(first.take_runs().is_none(), "only a change needs saving");

        for rows_first in [false, true] {
            let mut next = Grouping::new(Layout::from_json(&layout));
            if rows_first {
                next.observe(&upsert("run:one", "workstation", "claude/p/new"));
            }
            next.replace_runs(super::super::runs::Runs::from_json(&runs).unwrap());
            present(&mut next, &org, 1);
            next.observe(&upsert("run:one", "workstation", "claude/p/new"));
            assert_eq!(next.take_renames(), [(old.to_owned(), new.to_owned())]);
            assert!(next.take_renames().is_empty());
            let (groups, _) = next.take();
            assert_eq!(groups[0].group, "alpha");
            assert_eq!(groups[0].rank, rank);
            next.observe(&upsert("run:one", "workstation", "claude/p/new"));
            assert!(
                next.take_renames().is_empty(),
                "never migrate the same token twice"
            );
        }
    }

    #[test]
    fn presenting_a_pending_rename_does_not_reintroduce_the_old_rank() {
        let old = "workstation\nclaude/p/old";
        let new = "workstation\nclaude/p/new";
        let mut grouping = Grouping::default();
        grouping.observe(&upsert("run:one", "workstation", "claude/p/old"));
        grouping.observe(&upsert("run:two", "workstation", "claude/p/old"));
        let org = organization(&[old], &[]);
        present(&mut grouping, &org, 1);
        grouping.observe(&upsert("run:one", "workstation", "claude/p/new"));
        // A historical token must not leave an old-name live row that later
        // moves the mistakenly recreated rank into the fallback project.
        grouping.observe(&Change::Remove {
            computer: ComputerId::local(),
            key: "run:two".into(),
            reason: None,
        });
        present(&mut grouping, &org, 2);
        let saved: Value = serde_json::from_slice(&grouping.take_layout().unwrap()).unwrap();
        assert_eq!(saved["order"]["alpha"], serde_json::json!([new]));
        assert_eq!(grouping.take_renames(), [(old.to_owned(), new.to_owned())]);
        // Qt moves every historical run of the old member. The grouping's
        // runs.rename call must also suppress an intent from the second run.
        grouping.observe(&upsert("run:two", "workstation", "claude/p/new"));
        assert!(grouping.take_renames().is_empty());
        grouping.acknowledge_rename(old, new);
        let mut loaded =
            super::super::runs::Runs::from_json(&grouping.take_runs().unwrap().to_json()).unwrap();
        assert_eq!(
            loaded.observe("workstation", "two", "later"),
            Some(new.into())
        );
    }

    #[test]
    fn persisted_runs_exclude_archives_empty_identities_and_other_machines() {
        let mut first = Grouping::default();
        for (key, machine, name) in [
            ("archive:one", "workstation", "archived"),
            ("run:", "workstation", "empty-run"),
            ("run:unknown", "", "unknown-machine"),
            ("run:empty-name", "workstation", ""),
            ("name:plain", "workstation", "plain"),
        ] {
            first.observe(&upsert(key, machine, name));
        }
        assert!(
            first.take_runs().is_none(),
            "only named live runs belong here"
        );
        first.observe(&upsert("run:one", "workstation", "claude/p/old"));
        let bytes = first.take_runs().unwrap().to_json();
        let mut next = Grouping::default();
        next.replace_runs(super::super::runs::Runs::from_json(&bytes).unwrap());
        present(&mut next, &organization(&[], &[]), 1);
        next.observe(&upsert("run:one", "studio", "claude/p/new"));
        next.observe(&upsert("archive:one", "workstation", "claude/p/new"));
        assert!(
            next.take_renames().is_empty(),
            "tokens are machine scoped and live only"
        );
    }

    #[test]
    fn a_layout_toggle_never_dirties_the_run_tokens() {
        let mut grouping = Grouping::default();
        present(&mut grouping, &organization(&[], &[]), 1);
        grouping.observe(&upsert("run:one", "workstation", "claude/p/old"));
        assert!(grouping.take_runs().is_some());
        grouping.take_layout();
        grouping.set_collapsed("alpha", true);
        grouping
            .layout
            .place("alpha", &["workstation\nclaude/p/old".into()], None);
        assert!(grouping.take_layout().is_some());
        assert!(grouping.take_runs().is_none());
    }

    #[test]
    fn visible_identity_preserves_membership_and_rank_even_without_a_saved_token() {
        for key in ["run:live", "id:bf5bb700-588a-414e-8b2f-61252bc85d4d"] {
            let mut grouping = Grouping::default();
            let org = organization(&["workstation\nclaude/p/old"], &[]);
            present(&mut grouping, &org, 1);
            let observe = |grouping: &mut Grouping, name: &str| {
                let mut row = row("workstation", name);
                row.run_id = key.strip_prefix("run:").map(str::to_owned);
                grouping.upsert(&ComputerId::local(), key, &row);
            };
            observe(&mut grouping, "claude/p/old");
            let (before, _) = grouping.take();
            assert_eq!(before[0].group, "alpha");
            grouping.runs = Default::default();
            observe(&mut grouping, "claude/p/new");
            present(&mut grouping, &org, 2);
            assert!(grouping.take().0.is_empty(), "unchanged place for {key}");
            assert_eq!(
                grouping.take_renames(),
                [(
                    "workstation\nclaude/p/old".into(),
                    "workstation\nclaude/p/new".into()
                )]
            );
        }
    }

    #[test]
    fn a_rename_under_the_same_run_is_reported_once_and_keeps_its_place() {
        let mut grouping = Grouping::new(Layout::default());
        present(&mut grouping, &organization(&[], &[]), 1);
        grouping.observe(&upsert("run:0", "workstation", "claude/p/first"));
        grouping.observe(&upsert("run:1", "workstation", "claude/p/old"));
        grouping.observe(&upsert("run:9", "workstation", "claude/p/last"));
        let rank_of =
            |groups: &[GroupOut], key: &str| groups.iter().find(|g| g.key == key).map(|g| g.rank);
        let (before, _) = grouping.take();
        let (first, old, last) = (
            rank_of(&before, "run:0").unwrap(),
            rank_of(&before, "run:1").unwrap(),
            rank_of(&before, "run:9").unwrap(),
        );
        assert!(first < old && old < last);
        grouping.observe(&upsert("name:x", "workstation", "sh/p"));
        grouping.observe(&upsert("run:1", "workstation", "claude/p/new"));
        grouping.observe(&upsert("name:x", "workstation", "sh/q"));
        assert_eq!(
            grouping.take_renames(),
            [(
                "workstation\nclaude/p/old".into(),
                "workstation\nclaude/p/new".into()
            )],
            "the hub checks that the fallback needs no edit before acknowledging"
        );
        let (after, _) = grouping.take();
        assert_eq!(
            rank_of(&after, "run:1"),
            None,
            "the renamed row keeps its place: nothing to send"
        );
        grouping.resend();
        let (all, _) = grouping.take();
        assert_eq!(
            rank_of(&all, "run:1"),
            Some(old),
            "the new member holds the old member's rank"
        );
        assert_eq!(
            grouping
                .layout
                .rank("ungrouped", "workstation\nclaude/p/new"),
            old
        );
        grouping.observe(&upsert("run:2", "", "claude/p/early"));
        grouping.observe(&upsert("run:2", "workstation", "claude/p/early"));
        assert!(
            grouping.take_renames().is_empty(),
            "no machine yet: no rename"
        );
    }

    #[test]
    fn renames_for_the_hub_include_fallbacks_for_the_authoritative_check() {
        let mut grouping = Grouping::new(Layout::default());
        // Before the first catalog no member is known: each rename waits for the hub.
        grouping.observe(&upsert("run:1", "workstation", "claude/p/a"));
        grouping.observe(&upsert("run:1", "workstation", "claude/p/a2"));
        assert_eq!(
            grouping.take_renames(),
            [(
                "workstation\nclaude/p/a".to_owned(),
                "workstation\nclaude/p/a2".to_owned()
            )]
        );
        present(
            &mut grouping,
            &organization(&["workstation\nclaude/p/b"], &[]),
            1,
        );
        grouping.observe(&upsert("run:2", "workstation", "claude/p/b"));
        grouping.observe(&upsert("run:3", "workstation", "claude/p/c"));
        grouping.observe(&upsert("run:2", "workstation", "claude/p/b2"));
        grouping.observe(&upsert("run:3", "workstation", "claude/p/c2"));
        assert_eq!(
            grouping.take_renames(),
            [
                (
                    "workstation\nclaude/p/b".to_owned(),
                    "workstation\nclaude/p/b2".to_owned()
                ),
                (
                    "workstation\nclaude/p/c".to_owned(),
                    "workstation\nclaude/p/c2".to_owned()
                )
            ],
            "the hub decides which rename needs an edit"
        );
    }

    // Never drained while edits are refused (an uninitialized catalog, an
    // ended topic, a stopped worker): the oldest go first.
    #[test]
    fn renames_waiting_for_the_hub_keep_at_most_the_newest_max_renames() {
        let mut grouping = Grouping::new(Layout::default());
        for n in 0..=MAX_RENAMES {
            let key = format!("run:{n}");
            grouping.observe(&upsert(&key, "workstation", &format!("claude/p/{n}")));
            grouping.observe(&upsert(&key, "workstation", &format!("claude/p/{n}-2")));
        }
        let renames = grouping.take_renames();
        assert_eq!(renames.len(), MAX_RENAMES);
        assert_eq!(renames[0].0, "workstation\nclaude/p/1", "the oldest went");
        assert_eq!(
            renames.last().unwrap().1,
            format!("workstation\nclaude/p/{MAX_RENAMES}-2")
        );
    }

    #[test]
    fn edits_reorder_locally_and_delete_moves_the_default() {
        let mut grouping = Grouping::new(Layout::default());
        for (key, name) in [("run:1", "claude/p/b"), ("run:2", "claude/p/a")] {
            grouping.observe(&upsert(key, "workstation", name));
        }
        let org = organization(&[], &[]);
        present(&mut grouping, &org, 1);
        let _ = grouping.take();
        let members = by_name(grouping.members_of("ungrouped"));
        assert_eq!(
            members,
            ["workstation\nclaude/p/a", "workstation\nclaude/p/b"]
        );
        grouping.edited(&Intent::Sort {
            project: "ungrouped".into(),
            members: members.clone(),
        });
        present(&mut grouping, &org, 2);
        let mut groups = grouping.take().0;
        groups.sort_by_key(|g| g.rank);
        assert_eq!(
            groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(),
            ["run:2", "run:1"]
        );
        grouping.edited(&Intent::Delete {
            project: "ungrouped".into(),
            destination: "alpha".into(),
            members: vec![],
        });
        assert_eq!(
            grouping.layout.default_project(),
            Some("alpha"),
            "removeGroup: the receiver becomes the default"
        );
    }

    #[test]
    fn the_saved_order_survives_rows_arriving_before_the_catalog() {
        let (a, b) = ("workstation\nclaude/p/a", "workstation\nclaude/p/b");
        let mut saved = Layout::default();
        saved.place("alpha", &[b.to_owned(), a.to_owned()], None);
        let mut grouping = Grouping::new(saved);
        grouping.observe(&upsert("run:1", "workstation", "claude/p/a"));
        grouping.observe(&upsert("run:2", "workstation", "claude/p/b"));
        let (groups, out) = grouping.take();
        assert!(groups.is_empty());
        assert!(!out.unwrap().loaded);
        present(&mut grouping, &organization(&[a, b], &[]), 1);
        let (mut groups, _) = grouping.take();
        groups.sort_by_key(|g| g.rank);
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.key.as_str(), g.group.as_str()))
                .collect::<Vec<_>>(),
            [("run:2", "alpha"), ("run:1", "alpha")]
        );
        assert_eq!(
            grouping
                .members_of("alpha")
                .iter()
                .map(|m| m.0.as_str())
                .collect::<Vec<_>>(),
            [b, a]
        );
    }

    #[test]
    fn a_rename_inside_a_listed_project_keeps_the_project_and_the_place() {
        let member = |name: &str| format!("workstation\nclaude/p/{name}");
        let mut grouping = Grouping::new(Layout::default());
        for (key, name) in [("run:1", "x"), ("run:2", "old"), ("run:3", "z")] {
            grouping.observe(&upsert(key, "workstation", &format!("claude/p/{name}")));
        }
        let org = organization(&[&member("x"), &member("old"), &member("z")], &[]);
        present(&mut grouping, &org, 1);
        let (before, _) = grouping.take();
        let rank =
            |groups: &[GroupOut], key: &str| groups.iter().find(|g| g.key == key).unwrap().rank;
        let old = rank(&before, "run:2");
        grouping.observe(&upsert("run:2", "workstation", "claude/p/new"));
        let (after, _) = grouping.take();
        assert!(after.is_empty(), "no hop to the default project: {after:?}");
        let members = grouping.members_of("alpha");
        assert_eq!(
            members.iter().map(|m| m.0.clone()).collect::<Vec<_>>(),
            [member("x"), member("new"), member("z")]
        );
        grouping.resend();
        let (all, _) = grouping.take();
        assert_eq!(rank(&all, "run:2"), old);
        assert_eq!(
            all.iter().find(|g| g.key == "run:2").unwrap().group,
            "alpha"
        );
    }

    #[test]
    fn rows_that_move_together_keep_their_arrival_order() {
        let mut grouping = Grouping::new(Layout::default());
        for (key, name) in [("run:c", "c"), ("run:a", "a"), ("run:b", "b")] {
            grouping.observe(&upsert(key, "workstation", &format!("claude/p/{name}")));
        }
        let org = |default: &str| {
            json!({"default_project": default, "projects": [
                {"id": "one", "name": "One", "sessions": []},
                {"id": "two", "name": "Two", "sessions": []}]})
        };
        present(&mut grouping, &org("one"), 1);
        let _ = grouping.take();
        present(&mut grouping, &org("two"), 2);
        let (mut groups, _) = grouping.take();
        groups.sort_by_key(|g| g.rank);
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.key.as_str(), g.group.as_str()))
                .collect::<Vec<_>>(),
            [("run:c", "two"), ("run:a", "two"), ("run:b", "two")]
        );
    }

    #[test]
    fn a_layout_grown_past_the_bound_is_pruned_by_row_changes() {
        let rows = |tag: &str| Change::Replace {
            computer: ComputerId::local(),
            rows: (0..super::super::layout::MAX_MEMBERS / 2 + 600)
                .map(|n| {
                    (
                        format!("run:{tag}{n}"),
                        row("workstation", &format!("claude/{tag}/s{n}")),
                    )
                })
                .collect(),
        };
        let mut grouping = Grouping::new(Layout::default());
        present(&mut grouping, &organization(&[], &[]), 1);
        grouping.observe(&rows("a"));
        grouping.observe(&Change::Replace {
            computer: ComputerId::local(),
            rows: vec![],
        });
        let kept = super::super::layout::MAX_MEMBERS / 2 + 600;
        assert_eq!(
            grouping.layout.len(),
            kept,
            "below the bound: nothing pruned yet"
        );
        grouping.observe(&rows("b"));
        assert_eq!(
            grouping.layout.len(),
            kept,
            "only the observe path can have dropped the first rows"
        );
    }

    #[test]
    fn a_resend_before_the_catalog_sends_no_placeholders() {
        let mut grouping = Grouping::new(Layout::default());
        for n in 0..3 {
            grouping.observe(&upsert(
                &format!("run:{n}"),
                "workstation",
                &format!("claude/p/{n}"),
            ));
        }
        grouping.resend();
        assert!(grouping.take().0.is_empty());
        present(&mut grouping, &organization(&[], &[]), 1);
        let (groups, _) = grouping.take();
        assert_eq!(groups.len(), 3);
        assert!(groups.iter().all(|g| g.group == "ungrouped"));
        assert!(grouping.take().0.is_empty(), "each row once");
    }

    #[test]
    fn a_rename_onto_a_stale_member_takes_the_old_project_and_place() {
        let member = |name: &str| format!("workstation\nclaude/p/{name}");
        let mut grouping = Grouping::new(Layout::default());
        for (key, name) in [("run:1", "x"), ("run:2", "old"), ("run:3", "z")] {
            grouping.observe(&upsert(key, "workstation", &format!("claude/p/{name}")));
        }
        let org = organization(
            &[&member("x"), &member("old"), &member("z")],
            &[&member("new")],
        );
        present(&mut grouping, &org, 1);
        let _ = grouping.take();
        grouping.observe(&upsert("run:2", "workstation", "claude/p/new"));
        assert_eq!(
            grouping
                .members_of("alpha")
                .iter()
                .map(|m| m.0.clone())
                .collect::<Vec<_>>(),
            [member("x"), member("new"), member("z")]
        );
        assert!(grouping.members_of("beta").is_empty());
    }

    #[test]
    fn headers_are_compared_only_after_something_could_change_them() {
        let mut grouping = Grouping::new(Layout::default());
        present(&mut grouping, &organization(&[], &[]), 1);
        assert!(grouping.take().1.is_some());
        grouping.observe(&upsert("run:1", "workstation", "claude/p/a"));
        assert!(grouping.take().1.is_none());
        grouping.set_collapsed("alpha", true);
        assert!(grouping.take().1.is_some());
        grouping.resend();
        assert!(grouping.take().1.is_some());
    }

    #[test]
    fn sort_by_name_folds_case_then_keeps_the_written_form_then_the_member() {
        let rows = vec![
            ("m3".into(), "beta".into()),
            ("m1".into(), "Alpha".into()),
            ("m2".into(), "alpha".into()),
            ("m0".into(), "alpha".into()),
        ];
        assert_eq!(by_name(rows), ["m1", "m0", "m2", "m3"]);
    }

    // Session counts reach tens of thousands: one pass groups them, and a
    // move sends only the row it moved.
    #[test]
    fn twenty_thousand_sessions_group_in_one_pass_and_a_move_sends_one_row() {
        let names: Vec<String> = (0..20_000)
            .map(|n| format!("claude/sample-project/s{n:05}"))
            .collect();
        let mut grouping = Grouping::new(Layout::default());
        let started = Instant::now();
        grouping.observe(&Change::Replace {
            computer: ComputerId::local(),
            rows: names
                .iter()
                .enumerate()
                .map(|(n, name)| (format!("run:{n}"), row("workstation", name)))
                .collect(),
        });
        let catalog = |moved: bool| {
            let mut alpha: Vec<String> = names[..10_000]
                .iter()
                .map(|n| crate::swarm::member("workstation", n))
                .collect();
            let mut beta: Vec<String> = names[10_000..]
                .iter()
                .map(|n| crate::swarm::member("workstation", n))
                .collect();
            if moved {
                beta.push(alpha.remove(0));
            }
            json!({"default_project": "ungrouped", "projects": [
                {"id": "alpha", "name": "Alpha", "sessions": alpha},
                {"id": "beta", "name": "Beta", "sessions": beta},
                {"id": "ungrouped", "name": "Inbox", "sessions": []}]})
        };
        let first = catalog(false);
        present(&mut grouping, &first, 1);
        let (groups, headers) = grouping.take();
        assert_eq!(groups.len(), 20_000);
        assert!(headers.is_some());
        let bytes = serde_json::to_vec(&groups).unwrap().len();
        assert!(bytes < 3 << 20, "{bytes} bytes for 20,000 rows");
        let moved = catalog(true);
        present(&mut grouping, &moved, 2);
        let (groups, headers) = grouping.take();
        assert_eq!(groups.len(), 1, "only the moved row");
        assert_eq!(groups[0].group, "beta");
        assert!(headers.is_none(), "the headers did not change");
        eprintln!(
            "grouping: 20,000 rows, two catalogs in {:?}",
            started.elapsed()
        );
    }

    /// Timing check for the plan's measurement task: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn twenty_thousand_sessions_group_within_five_seconds() {
        let names: Vec<String> = (0..20_000)
            .map(|n| format!("claude/sample-project/s{n:05}"))
            .collect();
        let mut grouping = Grouping::new(Layout::default());
        let started = Instant::now();
        grouping.observe(&Change::Replace {
            computer: ComputerId::local(),
            rows: names
                .iter()
                .enumerate()
                .map(|(n, name)| (format!("run:{n}"), row("workstation", name)))
                .collect(),
        });
        let sessions: Vec<String> = names
            .iter()
            .map(|n| crate::swarm::member("workstation", n))
            .collect();
        let first = json!({"default_project": "ungrouped", "projects": [
            {"id": "alpha", "name": "Alpha", "sessions": &sessions[..10_000]},
            {"id": "beta", "name": "Beta", "sessions": &sessions[10_000..]},
            {"id": "ungrouped", "name": "Inbox", "sessions": []}]});
        present(&mut grouping, &first, 1);
        assert_eq!(grouping.take().0.len(), 20_000);
        let took = started.elapsed();
        eprintln!("grouping: 20,000 rows in {took:?}");
        assert!(
            took < Duration::from_secs(5),
            "one bounded pass per catalog"
        );
    }
}
