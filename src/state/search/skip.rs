//! A disposable map of complete Codex rows with no public event. Indexed
//! fallback still reads the original file for every possible message. Maps
//! are independent of the query, the FTS cursor and background ingestion.
use super::{string, File, Path, Value};
use crate::state::repositories::directory::Directory;
use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Take};

mod bundle;

const MIN_WINDOW: u64 = 4 << 20;
const MIN_SHARED_WINDOW: u64 = 512 << 10;
const MIN_GAP: u64 = 8 << 10;
const MAX_RANGES: usize = 2048;
const MAP_BYTES: usize = 32 + MAX_RANGES * 16;
// Bump on changes to Codex eligibility or the row decoder. Only non-events
// recorded by that exact decoder can ever be skipped.
const VERSION: &[u8] = b"codex-scan-v2";
pub(super) type Reader = BufReader<Take<File>>;

fn version(file: &File) -> Option<String> {
    let stamp = crate::state::search_index::scan_stamp(file).ok()?;
    // The Windows metadata projection includes creation and last-write
    // times. Skipping entire rows also requires the native change time.
    #[cfg(windows)]
    let stamp = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
        };
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the live file handle and full output buffer outlive the call.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileBasicInfo,
                (&mut info as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
            || info.ChangeTime == 0
        {
            return None;
        }
        format!("{stamp}:{}", info.ChangeTime)
    };
    Some(stamp)
}

#[derive(Default)]
pub(super) struct Cache {
    directory: Option<Directory>,
    probes: usize,
    bundle: Option<bundle::Bundle>,
    pub skipped: u64,
}

impl Cache {
    pub fn open(state: &Path) -> Self {
        let directory = crate::platform::canonical(state)
            .ok()
            .and_then(|path| Directory::open(&path).ok())
            .and_then(|root| root.child("content-search-v1").ok())
            .filter(|dir| dir.private() == Ok(true));
        Self {
            directory,
            ..Self::default()
        }
    }

    pub fn plan(&mut self, file: &File, record: &Value, size: u64, budget: u64) -> Option<Plan> {
        if budget < MIN_SHARED_WINDOW || record["agent"] != "codex" {
            return None;
        }
        let dir = self.directory.as_ref()?;
        let stamp = version(file)?;
        if file.metadata().ok()?.len() != size {
            return None;
        }
        let mut key = Sha256::new();
        key.update(VERSION);
        for field in [
            "name",
            "run_id",
            "conversation_id",
            "archive_id",
            "transcript",
        ] {
            let bytes = string(record, field).as_bytes();
            key.update((bytes.len() as u64).to_le_bytes());
            key.update(bytes);
        }
        // Direct-mapped slots cap the cache at 256 small files across all
        // sessions. Check the full identity inside the checksum on every hit.
        let name = (budget >= MIN_WINDOW && self.probes < 8).then(|| {
            self.probes += 1;
            format!("codex-scan-{:02x}", key.clone().finalize()[0])
        });
        key.update(stamp.as_bytes());
        let ranges = if let Some(name) = &name {
            match dir.read_private_optional(name).ok()? {
                Some(map) => {
                    let mut raw = Vec::new();
                    map.take(MAP_BYTES as u64 + 1).read_to_end(&mut raw).ok()?;
                    decode(&raw, &key, size)
                }
                None => None,
            }
        } else {
            self.bundle
                .get_or_insert_with(|| bundle::Bundle::open(dir))
                .lookup(&key, size)
        }
        .unwrap_or_default();
        Some(Plan {
            name,
            key,
            stamp,
            size,
            ranges,
            next: 0,
            used: false,
            pending: None,
            built: Vec::new(),
        })
    }

    pub fn finish(&mut self, plan: Plan, file: &File) -> bool {
        if version(file).as_ref() != Some(&plan.stamp) {
            // An unassisted scan has the ordinary live-file semantics. A
            // changing version can never vouch for a skipped interval.
            return !plan.used;
        }
        if !plan.ranges.is_empty() {
            return true;
        }
        let name = plan.name.clone();
        let id = plan.key.clone().finalize();
        if let Some(raw) = plan.encode() {
            if let Some(name) = name {
                if let Some(dir) = self.directory.as_ref() {
                    let _ = save(dir, &name, &raw);
                }
            } else if let Some(bundle) = &mut self.bundle {
                bundle.add(id.into(), &raw);
            }
        }
        true
    }

    pub fn publish(&mut self) {
        if let (Some(dir), Some(bundle)) = (&self.directory, self.bundle.take()) {
            bundle.publish(dir);
        }
    }
}

fn decode(raw: &[u8], key: &Sha256, size: u64) -> Option<Vec<(u64, u64)>> {
    if raw.len() <= 32 || raw.len() > MAP_BYTES || !raw.len().is_multiple_of(16) {
        return None;
    }
    let (body, checksum) = raw.split_at(raw.len() - 32);
    if &key.clone().chain_update(body).finalize()[..] != checksum {
        return None;
    }
    let mut ranges = Vec::with_capacity(body.len() / 16);
    let mut last = 0;
    for row in body.as_chunks::<16>().0 {
        let start = u64::from_le_bytes(row[..8].try_into().ok()?);
        let end = u64::from_le_bytes(row[8..].try_into().ok()?);
        if start < last || end > size || end.checked_sub(start)? < MIN_GAP {
            return None;
        }
        ranges.push((start, end));
        last = end;
    }
    Some(ranges)
}

pub(super) struct Plan {
    name: Option<String>,
    key: Sha256,
    stamp: String,
    size: u64,
    ranges: Vec<(u64, u64)>,
    next: usize,
    used: bool,
    pending: Option<(u64, u64)>,
    built: Vec<(u64, u64)>,
}

impl Plan {
    pub fn warm(&self) -> bool {
        !self.ranges.is_empty()
    }

    pub fn position(&self, reader: &Reader) -> u64 {
        self.size - reader.get_ref().limit() - reader.buffer().len() as u64
    }

    // Only called on a line boundary. The tail window may start inside a
    // previously validated gap. The partial first row was already discarded.
    pub fn skip(&mut self, reader: &mut Reader) -> io::Result<u64> {
        let pos = self.position(reader);
        while let Some(&(start, end)) = self.ranges.get(self.next) {
            if pos < start {
                break;
            }
            self.next += 1;
            if end <= pos {
                continue;
            }
            let distance = end - pos;
            let buffered = distance.min(reader.buffer().len() as u64);
            reader.consume(buffered as usize);
            let seek = distance - buffered;
            if seek > 0 {
                let input = reader.get_mut();
                let left = input
                    .limit()
                    .checked_sub(seek)
                    .ok_or(io::ErrorKind::InvalidData)?;
                input.get_mut().seek(SeekFrom::Current(seek as i64))?;
                input.set_limit(left);
            }
            self.used = true;
            return Ok(distance);
        }
        Ok(0)
    }

    pub fn ignore(&mut self, start: u64, reader: &Reader) {
        if self.warm() || self.built.len() == MAX_RANGES {
            return;
        }
        let end = self.position(reader);
        if let Some((_, previous)) = &mut self.pending {
            if *previous == start {
                *previous = end;
                return;
            }
        }
        self.flush();
        self.pending = Some((start, end));
    }

    fn flush(&mut self) {
        if let Some((start, end)) = self.pending.take() {
            if end - start >= MIN_GAP && self.built.len() < MAX_RANGES {
                self.built.push((start, end));
            }
        }
    }

    fn encode(mut self) -> Option<Vec<u8>> {
        self.flush();
        if self.built.is_empty() {
            return None;
        }
        let mut raw = Vec::with_capacity(self.built.len() * 16 + 32);
        for (start, end) in self.built {
            raw.extend_from_slice(&start.to_le_bytes());
            raw.extend_from_slice(&end.to_le_bytes());
        }
        let digest = self.key.chain_update(&raw).finalize();
        raw.extend_from_slice(&digest);
        Some(raw)
    }
}

// Never block a query on another publisher or the FTS writer.
fn save(dir: &Directory, name: &str, raw: &[u8]) -> Option<()> {
    let lock = dir.open_private_lock("codex-scan.lock").ok()?;
    lock.try_lock_exclusive().ok()?;
    dir.replace_file(name, raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, io::Write};

    fn fixture() -> (tempfile::TempDir, Cache, Value, File) {
        let home = tempfile::tempdir().unwrap();
        let root = Directory::open(&crate::platform::canonical(home.path()).unwrap()).unwrap();
        root.ensure_child("content-search-v1").unwrap();
        let path = home.path().join("input");
        let mut file = fs::File::create_new(&path).unwrap();
        file.set_len(MIN_WINDOW).unwrap();
        file.seek(SeekFrom::Start(MIN_WINDOW - 5)).unwrap();
        file.write_all(b"last\n").unwrap();
        let record = json!({"agent":"codex","name":"codex/example/test","run_id":"run","conversation_id":"first","transcript":path});
        let cache = Cache::open(home.path());
        (home, cache, record, file)
    }

    #[test]
    fn shifted_tail_inside_a_span_preserves_the_next_line_and_budget() {
        let (_home, mut cache, record, mut file) = fixture();
        let mut plan = cache.plan(&file, &record, MIN_WINDOW, MIN_WINDOW).unwrap();
        plan.ranges = vec![(0, MIN_GAP), (MIN_GAP + 1, MIN_WINDOW - 5)];
        for capacity in [128, 16384] {
            plan.next = 0;
            let at = MIN_WINDOW - 10000;
            file.seek(SeekFrom::Start(at)).unwrap();
            let mut reader = BufReader::with_capacity(capacity, file.take(10000));
            reader.fill_buf().unwrap();
            assert_eq!(plan.skip(&mut reader).unwrap(), 9995);
            assert_eq!(plan.position(&reader), MIN_WINDOW - 5);
            let mut last = String::new();
            reader.read_to_string(&mut last).unwrap();
            assert_eq!(last, "last\n");
            assert_eq!(plan.position(&reader), MIN_WINDOW);
            file = reader.into_inner().into_inner();
        }
    }

    #[test]
    fn a_map_is_specific_to_one_binding_and_one_version() {
        let (_home, mut cache, mut record, file) = fixture();
        let mut plan = cache.plan(&file, &record, MIN_WINDOW, MIN_WINDOW).unwrap();
        plan.built.push((0, MIN_WINDOW - 5));
        assert!(cache.finish(plan, &file));
        let mut saved = cache.plan(&file, &record, MIN_WINDOW, MIN_WINDOW).unwrap();
        assert!(saved.warm());
        record["conversation_id"] = json!("second");
        assert!(!cache
            .plan(&file, &record, MIN_WINDOW, MIN_WINDOW)
            .unwrap()
            .warm());
        let mut reader = BufReader::new(file.take(MIN_WINDOW));
        assert_eq!(saved.skip(&mut reader).unwrap(), MIN_WINDOW - 5);
        let file = reader.into_inner().into_inner();
        file.set_len(MIN_WINDOW + 1).unwrap();
        assert!(!cache.finish(saved, &file));
    }

    #[test]
    fn ninth_large_window_uses_the_shared_map_and_tiny_reads_do_not_probe() {
        let (home, mut cache, record, file) = fixture();
        assert!(cache
            .plan(&file, &record, MIN_WINDOW, MIN_SHARED_WINDOW - 1)
            .is_none());
        assert!(cache.bundle.is_none());
        for _ in 0..8 {
            assert!(cache
                .plan(&file, &record, MIN_WINDOW, MIN_WINDOW)
                .unwrap()
                .name
                .is_some());
        }
        let mut plan = cache.plan(&file, &record, MIN_WINDOW, MIN_WINDOW).unwrap();
        assert!(plan.name.is_none());
        plan.built.push((0, MIN_WINDOW - 5));
        assert!(cache.finish(plan, &file));
        cache.publish();
        let mut fresh = Cache::open(home.path());
        let mut warm = fresh
            .plan(&file, &record, MIN_WINDOW, MIN_SHARED_WINDOW)
            .unwrap();
        assert!(warm.warm());
        let mut reader = BufReader::new(file.take(MIN_WINDOW));
        assert_eq!(warm.skip(&mut reader).unwrap(), MIN_WINDOW - 5);
        let file = reader.into_inner().into_inner();
        file.set_len(MIN_WINDOW + 1).unwrap();
        assert!(!fresh.finish(warm, &file));
    }

    #[test]
    fn malformed_or_unbounded_maps_are_cache_misses() {
        let key = Sha256::new();
        for ranges in [
            vec![(0u64, MIN_GAP - 1)],
            vec![(0, MIN_WINDOW + 1)],
            vec![(5, MIN_WINDOW), (0, MIN_GAP)],
            vec![(10000, 9999)],
            vec![(0, MIN_GAP); MAX_RANGES + 1],
        ] {
            let mut bytes = Vec::new();
            for (start, end) in ranges {
                bytes.extend_from_slice(&start.to_le_bytes());
                bytes.extend_from_slice(&end.to_le_bytes());
            }
            let checksum = key.clone().chain_update(&bytes).finalize();
            bytes.extend_from_slice(&checksum);
            assert!(decode(&bytes, &key, MIN_WINDOW).is_none());
        }
    }
}
