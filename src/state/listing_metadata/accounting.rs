//! Process-local counts for the certified worker. Only closed sets of labels
//! can reach status or profiling output, even when reading an old status file.
use super::{coverage, repair};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CloneReason {
    FeedBehind,
    KeyLimit,
    Cut,
    Deadline,
    Gap,
    Namespace,
    MissingBase,
    Observation,
    UnsupportedChange,
    SameStamp,
    MixedChanges,
    PayloadLimit,
    Settlement,
    Proof,
    History,
    StageEvent,
    StageBarrier,
    StageDirectory,
    StageCoverage,
    StageVersion,
    Membership,
    IdleCoverage,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CensusReason {
    StreamStart,
    IndexChanged,
    Coverage,
    FeedRestart,
    MissingKeys,
    Settlement,
    Incomplete,
}

// The first reason a native batch could no longer be trusted. A rejected
// batch and the start of its replacement scan can be different steps.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FeedRestart {
    UserDropped,
    KernelDropped,
    MustScan,
    IdsWrapped,
    RootChanged,
    VolumeChanged,
    CallbackLimit,
    InvalidCallback,
    QueueFull,
    Namespace,
    Control,
    DeferredRename,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Started {
    Clone(CloneReason),
    Census(CensusReason),
}

#[cfg(target_os = "macos")]
#[derive(Debug)]
pub(super) struct Recheck {
    pub keys: u64,
    pub roster: bool,
    pub redrain: bool,
    pub admission: bool,
    pub matched: bool,
    pub expired: bool,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PageCounter {
    Keys,
    Initial,
    Redrain,
    Roster,
    Admission,
    Matched,
    Expired,
    Rejected,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Accounting {
    worker_started_at: f64,
    cloned_rows: u64,
    clones: BTreeMap<CloneReason, u64>,
    censuses: BTreeMap<CensusReason, u64>,
    #[serde(default)]
    feed_restarts: BTreeMap<FeedRestart, u64>,
    #[cfg(target_os = "macos")]
    #[serde(default)]
    rechecks: BTreeMap<PageCounter, u64>,
}

impl Accounting {
    pub(super) fn new() -> Self {
        Self {
            worker_started_at: super::now(),
            cloned_rows: 0,
            clones: BTreeMap::new(),
            censuses: BTreeMap::new(),
            feed_restarts: BTreeMap::new(),
            #[cfg(target_os = "macos")]
            rechecks: BTreeMap::new(),
        }
    }

    pub(super) fn record(&mut self, stats: &repair::Stats) {
        #[cfg(target_os = "macos")]
        if let Some(page) = &stats.recheck {
            use PageCounter::*;
            let mut add = |key, n| {
                let count = self.rechecks.entry(key).or_default();
                *count = count.saturating_add(n);
            };
            add(Keys, page.keys);
            add(if page.redrain { Redrain } else { Initial }, 1);
            if page.roster {
                add(Roster, 1);
            }
            if page.admission {
                add(Admission, 1);
            }
            add(
                if page.matched {
                    Matched
                } else if page.expired {
                    Expired
                } else {
                    Rejected
                },
                1,
            );
        }
        self.cloned_rows = self.cloned_rows.saturating_add(stats.cloned_rows as u64);
        if let Some(reason) = stats.feed_restart {
            let count = self.feed_restarts.entry(reason).or_default();
            *count = count.saturating_add(1);
        }
        let count = match stats.started {
            Some(Started::Clone(reason)) => self.clones.entry(reason).or_default(),
            Some(Started::Census(reason)) => self.censuses.entry(reason).or_default(),
            None => return,
        };
        *count = count.saturating_add(1);
    }

    pub(super) fn profile(&self, cut: Option<&coverage::Cut>) {
        let mut sample = serde_json::json!(self);
        sample["cut"] = serde_json::json!(cut);
        eprintln!("ZERUS_LISTING_ACCOUNTING={sample}");
    }
}

#[test]
fn restarts_are_independent_of_scan_starts_and_use_only_known_labels() {
    let mut old = serde_json::json!(Accounting::new());
    old.as_object_mut().unwrap().remove("feed_restarts");
    let mut counts: Accounting = serde_json::from_value(old).unwrap();
    counts.record(&repair::Stats {
        started: Some(Started::Census(CensusReason::StreamStart)),
        feed_restart: Some(FeedRestart::KernelDropped),
        ..Default::default()
    });
    counts.record(&repair::Stats {
        feed_restart: Some(FeedRestart::QueueFull),
        ..Default::default()
    });
    let mut status = serde_json::json!(counts);
    assert_eq!(status["censuses"], serde_json::json!({"stream_start": 1}));
    assert_eq!(
        status["feed_restarts"],
        serde_json::json!({"kernel_dropped": 1, "queue_full": 1})
    );
    status["feed_restarts"]["unexpected"] = 1.into();
    assert!(serde_json::from_value::<Accounting>(status).is_err());
}
