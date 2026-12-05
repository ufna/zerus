//! Admission for a complete Watch catalog assembled across short read transactions.
use super::*;

pub(crate) struct WatchCut {
    cut: coverage::Cut,
    writes: i64,
}

pub(crate) struct WatchWalk {
    original: WatchCut,
    pub(super) reader: pages::Reader,
    witnesses: std::cell::RefCell<listing::SourceWitnesses>,
}

impl WatchWalk {
    pub(crate) fn start(root: &Path) -> anyhow::Result<Self> {
        let store = WatchCut::read(
            root,
            None,
            #[cfg(test)]
            Some(("initial", None)),
        )?;
        let original = WatchCut::admit(&store, None)?;
        Ok(Self {
            original,
            reader: pages::Reader::open_watch(store),
            witnesses: Default::default(),
        })
    }

    pub(super) fn page(&self, cursor: Option<&pages::Cursor>, limit: usize) -> anyhow::Result<pages::Page> {
        self.reader.cut_page(&self.original.cut, cursor, limit)
    }

    pub(super) fn resume_after(&self, source: &str) -> pages::Cursor {
        pages::Cursor::after_cut(&self.original.cut, source)
    }

    pub(super) fn retain_witnesses(&self, witnesses: listing::SourceWitnesses) -> anyhow::Result<()> {
        self.witnesses.borrow_mut().extend(witnesses)
    }

    pub(crate) fn finish(self, root: &Path) -> anyhow::Result<WatchCut> {
        const STALE: &str = "Watch listing changed before publication";
        check_disable_marker(root)?;
        #[cfg(test)]
        pause("final", Some(self.original.revision()))?;
        check_disable_marker(root)?;
        self.witnesses.borrow().verify(&self.reader, Instant::now() + Duration::from_secs(10))?;
        let original = &self.original.cut;
        let store = WatchCut::read(
            root,
            Some(original.database),
            #[cfg(test)]
            None,
        )?;
        let Some(current) = store.ready_certified_cut(None, Some(original))? else {
            return Err(PublicationPending::Listing(STALE).into());
        };
        check_disable_marker(root)?;
        if !current.follows_within(original, 1)
            || current.generation == original.generation
                && current.high_water > original.high_water.saturating_add(1)
        {
            return Err(PublicationPending::Listing(STALE).into());
        }
        Ok(self.original)
    }
}

pub(crate) enum SavedChange {
    Unchanged,
    Regular,
    Rebuild,
    Replace(SavedReplacement),
}

pub(crate) struct SavedReplacement {
    pub(crate) cut: WatchCut,
    pub(crate) source: String,
    pub(crate) row: Value,
    stamp: String,
}

impl SavedReplacement {
    pub(crate) fn verify(&self, root: &Path) -> anyhow::Result<()> {
        let store = self.cut.reopen(root)?;
        if store.source_stamp(&Key(self.source.clone()))?.as_deref() != Some(&self.stamp) {
            return Err(pending());
        }
        check_disable_marker(root)?;
        store.verify()
    }
}

#[derive(Debug)]
pub(crate) struct WatchIndexDisabled;

impl std::fmt::Display for WatchIndexDisabled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The Watch listing index was disabled")
    }
}

impl std::error::Error for WatchIndexDisabled {}

impl WatchIndexDisabled {
    pub(crate) fn observed(root: &Path) -> bool {
        check_disable_marker(root).is_err_and(|error| error.is::<Self>())
    }
}

pub(super) fn check_disable_marker(root: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(root.join("listing-metadata/disabled")) {
        Ok(_) => Err(WatchIndexDisabled.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn pending() -> anyhow::Error {
    PublicationPending::Listing("Watch listing coverage is still settling").into()
}

pub(super) fn require_bound_store<T>(result: anyhow::Result<T>) -> anyhow::Result<T> {
    match result {
        // Missing or empty is normal only before the walk binds a store.
        Err(error) if error.is::<PublicationPending>() => {
            anyhow::bail!("The bound Watch listing store became unavailable: {error}");
        }
        result => result,
    }
}

impl WatchCut {
    /// Resolve exactly one committed replacement from the cut Watch applied.
    /// The active proof authenticates the log and the retained predecessor
    /// binds the earlier seed independently of the polling cursor.
    pub(crate) fn saved_change(&self, root: &Path) -> anyhow::Result<SavedChange> {
        #[cfg(test)]
        pause("point-open", Some(self.revision()))?;
        let store = Self::read(
            root,
            Some(self.cut.database),
            #[cfg(test)]
            None,
        )?;
        let cut = Self::admit(&store, None)?;
        if cut.cut == self.cut && cut.writes == self.writes {
            return Ok(SavedChange::Unchanged);
        }
        if cut.cut.epoch == self.cut.epoch && cut.cut.generation > self.cut.generation {
            return Ok(SavedChange::Regular);
        }
        if cut.cut.epoch != self.cut.epoch || cut.cut.generation != self.cut.generation
            || self.revision().checked_add(1) != Some(cut.revision())
            || cut.writes != self.writes || !point::published(&store, &cut.cut)?
        {
            return Ok(SavedChange::Rebuild);
        }
        let old = point::predecessor(&store, &cut.cut.epoch, cut.cut.generation, self.revision(), cut.revision())?;
        let key = Key(old.source);
        key.validate()?;
        let (seed, stamp): (String, String) = store.db.query_row(
            "SELECT seed,stamp FROM source_changes WHERE revision=?1 AND source=?2
             AND tombstone=0 AND length(CAST(seed AS BLOB))<=262144
             AND length(CAST(stamp AS BLOB))<=1024",
            params![cut.revision(), key.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if !repair::saved_prompt_change(&key, &old.seed, &seed)? {
            return Ok(SavedChange::Rebuild);
        }
        if store.source_stamp(&key)?.as_deref() != Some(&stamp) {
            return Err(pending());
        }
        let record = Seed::decode(&key, &seed)?;
        let row = listing::project_saved_point(&record["record"])?;
        store.verify()?;
        Ok(SavedChange::Replace(SavedReplacement { cut, source: key.0, row, stamp }))
    }

    #[cfg(test)]
    pub(crate) fn observe(root: &Path) -> anyhow::Result<Self> {
        Ok(WatchWalk::start(root)?.original)
    }

    pub(crate) fn revision(&self) -> i64 {
        self.cut.high_water
    }

    pub(crate) fn profile(&self) -> impl serde::Serialize + '_ {
        &self.cut
    }

    pub(super) fn reopen(&self, root: &Path) -> anyhow::Result<Store> {
        self.reopen_at(
            root,
            #[cfg(test)]
            None,
        )
    }

    fn reopen_at(
        &self,
        root: &Path,
        #[cfg(test)] gate: Option<(&str, Option<i64>)>,
    ) -> anyhow::Result<Store> {
        let store = Self::read(
            root,
            Some(self.cut.database),
            #[cfg(test)]
            gate,
        )?;
        Self::admit(&store, Some(self))?;
        Ok(store)
    }

    fn read(
        root: &Path,
        object: Option<(u64, u64)>,
        #[cfg(test)] gate: Option<(&str, Option<i64>)>,
    ) -> anyhow::Result<Store> {
        check_disable_marker(root)?;
        let open = || -> anyhow::Result<Store> {
            #[cfg(test)]
            if let Some((point, revision)) = gate {
                pause(point, revision)?;
            }
            Store::read_watch_index(root, object)
        };
        let store = open();
        // Disable may also win between the marker check and the SQLite open.
        check_disable_marker(root)?;
        if object.is_some() {
            require_bound_store(store)
        } else {
            store
        }
    }

    fn admit(store: &Store, original: Option<&Self>) -> anyhow::Result<Self> {
        let (epoch, generation, writes, revision, ready): (String, i64, i64, i64, bool) =
            store.db.query_row(
                "SELECT epoch,generation,writes,revision,ready FROM meta WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
        if let Some(original) = original {
            anyhow::ensure!(
                epoch == original.cut.epoch,
                "Watch listing store epoch changed"
            );
            anyhow::ensure!(
                generation >= original.cut.generation,
                "Watch listing generation moved backwards"
            );
        }
        if generation == 0 && !ready {
            return Err(pending());
        }
        anyhow::ensure!(generation > 0, "Invalid active Watch listing generation");
        let cut = store.active_cut()?.ok_or_else(|| {
            anyhow::anyhow!("The advertised Watch listing generation is missing or incomplete")
        })?;
        anyhow::ensure!(
            revision >= cut.high_water,
            "Watch listing revision moved backwards"
        );
        if let Some(original) = original {
            anyhow::ensure!(
                cut.high_water >= original.revision(),
                "Watch listing cut moved backwards"
            );
        }
        if let Some(original) = original.filter(|original| generation == original.cut.generation) {
            anyhow::ensure!(cut == original.cut || point::published(store, &cut)?,
                "Watch listing generation cut changed");
        }
        let (dirs, gap): (String, String) = store.db.query_row(
            "SELECT dirs,gap FROM generations WHERE generation=?1",
            [generation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let covered = || -> anyhow::Result<bool> {
            Ok(ready
                && revision == cut.high_water
                && require_bound_store(repair::directories_match(store, &dirs))?
                && require_bound_store(repair::gap_stamp(store))? == gap
                && store.covers_watch(&cut)?)
        };
        let covered = covered();
        check_disable_marker(&store.root.path)?;
        require_bound_store(store.verify())?;
        if !covered? {
            return Err(pending());
        }
        if let Some(original) = original {
            // A certified successor invalidates the whole walk, even if the
            // old generation could still serve a public listing cursor.
            if cut != original.cut || writes != original.writes {
                return Err(pending());
            }
        }
        Ok(Self { cut, writes })
    }
}

#[cfg(test)]
pub(crate) fn pause(point: &str, revision: Option<i64>) -> anyhow::Result<()> {
    let (Some(directory), Ok(selected)) = (
        std::env::var_os("ZERUS_WATCH_PAGING_FIXTURE"),
        std::env::var("ZERUS_WATCH_PAGING_PAUSE"),
    ) else {
        return Ok(());
    };
    if selected != point {
        return Ok(());
    }
    let directory = PathBuf::from(directory);
    let armed = directory.join("armed");
    if !armed.exists() {
        return Ok(());
    }
    let minimum = std::fs::read_to_string(armed)?;
    if !minimum.is_empty() {
        let minimum = minimum.parse::<i64>()?;
        if revision.is_none_or(|revision| revision < minimum) {
            return Ok(());
        }
    }
    let entered = directory.join(format!("{point}-entered"));
    if entered.exists() {
        return Ok(());
    }
    checked(storage::atomic(
        &entered,
        &revision.map_or_else(String::new, |value| value.to_string()),
    ))?;
    let release = directory.join(format!("{point}-release"));
    let until = Instant::now() + Duration::from_secs(20);
    while !release.exists() {
        anyhow::ensure!(
            Instant::now() < until,
            "Watch paging fixture did not release {point}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let injected = match std::fs::read_to_string(release)?.as_str() {
        "busy" => rusqlite::ffi::SQLITE_BUSY,
        "locked" => rusqlite::ffi::SQLITE_LOCKED,
        "" => return Ok(()),
        _ => anyhow::bail!("Invalid Watch paging fixture release"),
    };
    Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(injected), None).into())
}
