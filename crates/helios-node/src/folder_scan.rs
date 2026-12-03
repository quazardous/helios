//! The declared folders' scan (`helios-node --config`, `[[folders]]`): a
//! headless node walks the folders its config says it reaches and imports
//! what is new or changed there, on its own, with no window.
//!
//! - **When**: once at start, then every [`ScanTerms::every`] (`[scan]
//!   every`, 6 h by default; `off`: never on a schedule), and when asked
//!   (`library.scan.now`). A power-aware node defers the scheduled
//!   scan while no client is connected ([`Scanner::deferring`],
//!   `helios_node_core::power_aware`): the scan at start, the asked
//!   ones and the watched paths still run at once.
//! - **Watched** ([`ScanTerms::watch`], on by default): the folders are
//!   watched (inotify, recursively, through `notify`); the paths touched
//!   are scanned alone, all together, once none was touched for
//!   [`Scanner::settle`] (pass 1 and pass 2 over those files only). The schedule stays the
//!   fallback: a watch that cannot start (too many watches) is logged and
//!   left, and a watch that lost events asks for a full scan.
//! - **Two passes.** The first only lists and stats: a file the vault
//!   already holds at that path, with the same size and modification time,
//!   is known and never read again; so is a file of the folder's **known
//!   sightings** ([`KNOWN`]) with the same size and modification time: an
//!   exact duplicate the import skipped, or the source of a copy, each
//!   with its hash and the photo it is (as long as the library holds
//!   that photo). A file modified in the last
//!   [`Scanner::settle`] (still being written) is looked at again alone
//!   once it settles, by any scan (the one at start included). The
//!   rest is imported by the library's import ([`helios_library::import`]):
//!   hashed (BLAKE3), an exact duplicate of a photo in the library skipped,
//!   near-duplicate signals measured.
//! - **Throttled.** The hashing pass runs on [`ScanTerms::workers`] threads
//!   (1 by default), each at a lower scheduling priority on Linux (nice
//!   [`NICE`]): a first scan of a large archive does not starve the
//!   machine. Files are dealt to the workers by size, so two copies of
//!   the same content always meet in the same worker and the second is a
//!   duplicate of the first.
//! - **In place.** A folder imported `in-place` is recorded where its
//!   files are ([`Placement::Reference`]): no copy, no sidecar, no marker
//!   is written under it; what Helios derives from a photo lives in the
//!   vault and the node's cache.
//!   A folder imported `copy` is copied into the library folder; it is
//!   still only read.
//! - **One record** in the import history per scan and folder: the
//!   workers' reports are summed before it is written.
//! - **Seen**: the scan is a job on the node's jobs (kind `scan`, its
//!   progress on the bus), its counts kept for `library.scan.status` and
//!   published at its end ([`Scanned`], `helios.library.scanned`).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use helios_core::Event;
use helios_core::jobs::{Progress, Start};
use helios_library::import::{Options, Placement, Report};
use helios_node_core::commands::{CommandSpec, object};
use helios_vault::ImageId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::node_config::{Folder, FolderImport, ScanTerms};
use crate::vault_node::{Importer, SOURCE};

/// The kind of the scan's job.
pub const KIND: &str = "scan";

/// `library.scan.now`: a scan of the declared folders, now.
pub const NOW: &str = "library.scan.now";

/// `library.scan.status`: the last scan's counts, and the one running.
pub const STATUS: &str = "library.scan.status";

/// The niceness the hashing workers run at (Linux).
pub const NICE: i32 = 10;

/// How long a file must have stood still to be imported, by default.
pub const SETTLE: Duration = Duration::from_secs(30);

/// The library documents (`library/scan/known`) of the files a scan read
/// and found to be a photo the library holds elsewhere: one document per
/// declared folder (its path the key), [`Known`].
pub const KNOWN: &str = "scan/known";

/// One file a scan read that is not a place of the library's: an exact
/// duplicate it skipped, or the source of a copy. Known by its stat until
/// its size or modification time changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownFile {
    pub size: u64,
    /// Modification time, in seconds since the epoch.
    pub modified: u64,
    /// Its content hash (BLAKE3, hex).
    pub hash: String,
    /// The photo it is (hex), held by the library.
    pub of: String,
}

/// A declared folder's known sightings, by absolute path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    #[serde(default)]
    pub files: BTreeMap<PathBuf, KnownFile>,
}

/// Whether `id` is a scan command.
pub fn handles(id: &str) -> bool {
    id == NOW || id == STATUS
}

/// The scan's commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new(
            NOW,
            "Scan the node's declared folders now and import what is new",
            "Library",
        )
        .params(object(&[])),
        CommandSpec::new(
            STATUS,
            "The declared folders' scan: the last one's counts, the one running",
            "Library",
        )
        .params(object(&[]))
        .read_only(),
    ]
}

/// What a scan found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    /// Declared folders walked.
    pub folders: u64,
    /// Folders that could not be listed (missing, unreadable).
    pub unreadable: u64,
    /// Image files seen.
    pub seen: u64,
    /// Known already, unchanged: not read.
    pub known: u64,
    /// Modified too recently: left for the next scan.
    pub settling: u64,
    /// New or changed: given to the import.
    pub candidates: u64,
    /// New in the library, or a new place of a photo it had.
    pub imported: u64,
    /// Read, and found to be what the library holds there.
    pub unchanged: u64,
    /// Exact duplicates of a photo the library holds: left out.
    pub duplicates: u64,
    pub failed: u64,
    /// Files the second pass read and hashed.
    pub hashed: u64,
    /// The files and folders that failed, each with its reason: the
    /// first [`FAILURES_KEPT`] of the scan.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<Failure>,
}

/// How many failures a scan's counts keep, with their reasons.
pub const FAILURES_KEPT: usize = 100;

/// A file or a folder a scan could not read or import, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub path: String,
    pub reason: String,
}

impl Counts {
    /// Keeps a failure's reason, up to [`FAILURES_KEPT`] (the count
    /// itself is the caller's).
    fn keep_failure(&mut self, path: &std::path::Path, reason: impl Into<String>) {
        if self.failures.len() < FAILURES_KEPT {
            self.failures.push(Failure {
                path: path.display().to_string(),
                reason: reason.into(),
            });
        }
    }

    /// Counts one file the import went through, from its line (`status`:
    /// `added`, `located`, `unchanged`, `skipped`, `asked`, `failed`), as
    /// the import reports it file by file: what `current` shows while a
    /// folder's import runs. The folder's summed report replaces these
    /// once its import ends.
    pub fn tally(&mut self, line: &Value) {
        let status = line["status"].as_str().unwrap_or_default();
        if status == "cancelled" || status.is_empty() {
            return;
        }
        self.hashed += 1;
        match status {
            "added" | "located" => self.imported += 1,
            "unchanged" => self.unchanged += 1,
            "skipped" | "asked" => self.duplicates += 1,
            "failed" => self.failed += 1,
            _ => {}
        }
    }
}

/// The scan's state, for `library.scan.status`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub running: bool,
    /// Scans ended since the node started.
    pub scans: u64,
    /// The scan running, as far as it went: the listing's counts
    /// (`seen`, `known`, `settling`, `candidates`) once each folder is
    /// listed, the import's (`hashed`, `imported`, `unchanged`,
    /// `duplicates`, `failed`) file by file as the import goes.
    pub current: Option<Counts>,
    /// The last scan ended.
    pub last: Option<Counts>,
    /// When it ended, seconds since the epoch.
    pub last_ended: Option<u64>,
    pub folders: Vec<String>,
    /// Between two scheduled scans; `None`: no schedule (`every = "off"`).
    pub every_s: Option<u64>,
    pub workers: usize,
    /// Whether the folders are watched now (asked for, and started).
    pub watching: bool,
}

/// A scan ended: its counts.
#[derive(Clone, Debug, Serialize)]
pub struct Scanned<'a> {
    pub counts: &'a Counts,
    pub cancelled: bool,
}

impl Event for Scanned<'_> {
    const KIND: &'static str = "helios.library.scanned";
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Lowers the calling thread's scheduling priority (Linux: a thread's
/// niceness is its own). Elsewhere, nothing.
fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        let tid = rustix::thread::gettid();
        if let Err(e) = rustix::process::setpriority_process(Some(tid), NICE) {
            log::debug!(target: "helios::node", "folder scan: nice {NICE}: {e}");
        }
    }
}

/// Scans the declared folders into the node's vault.
pub struct Scanner {
    importer: Importer,
    folders: Vec<Folder>,
    terms: ScanTerms,
    /// How long a file must have stood still to be imported.
    pub settle: Duration,
    status: Mutex<Status>,
    stop: Arc<AtomicBool>,
    /// Whether the scheduled scan may run when due (a power-aware node
    /// defers it); none: always.
    may_run: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Scanner {
    pub fn new(importer: Importer, folders: Vec<Folder>, terms: ScanTerms) -> Self {
        let status = Status {
            folders: folders
                .iter()
                .map(|f| f.path.display().to_string())
                .collect(),
            every_s: terms.every.map(|e| e.as_secs()),
            workers: terms.workers,
            ..Status::default()
        };
        Self {
            importer,
            folders,
            terms,
            settle: SETTLE,
            status: Mutex::new(status),
            stop: Arc::new(AtomicBool::new(false)),
            may_run: None,
        }
    }

    /// The scheduled scan runs when due only if `may_run` says yes;
    /// otherwise it waits for the next period, or for a scan asked
    /// ([`FolderScans::scan_now`], a power-aware batch). The scan at
    /// start and the watched paths always run.
    #[must_use]
    pub fn deferring(mut self, may_run: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.may_run = Some(Box::new(may_run));
        self
    }

    /// The scan's state now.
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// A folder's known sightings ([`KNOWN`]).
    fn known(&self, folder: &Folder) -> Known {
        let key = folder.path.display().to_string();
        match self.importer.vault().library_document(KNOWN, &key) {
            Ok(Some(doc)) => serde_json::from_value(doc).unwrap_or_default(),
            Ok(None) => Known::default(),
            Err(e) => {
                log::warn!(target: "helios::node", "folder scan: known sightings of {key}: {e}");
                Known::default()
            }
        }
    }

    fn keep_known(&self, folder: &Folder, known: &Known) {
        let key = folder.path.display().to_string();
        let doc = serde_json::to_value(known).ok();
        let doc = doc.filter(|_| !known.files.is_empty());
        if let Err(e) = self
            .importer
            .vault()
            .set_library_document(KNOWN, &key, doc.as_ref())
        {
            log::warn!(target: "helios::node", "folder scan: known sightings of {key}: {e}");
        }
    }

    /// The first pass over one folder (or, given `only`, over those of
    /// its files): its files new or changed, by stat alone. The files
    /// still settling go to `settling`.
    fn listed(
        &self,
        folder: &Folder,
        only: Option<&[PathBuf]>,
        known: &Known,
        counts: &mut Counts,
        settling: &mut Vec<PathBuf>,
    ) -> Vec<Candidate> {
        let files = match only {
            None => match helios_connect::local::files_of(&folder.path) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("helios-node: folder scan: {}: {e}", folder.path.display());
                    counts.unreadable += 1;
                    counts.keep_failure(&folder.path, e.clone());
                    return Vec::new();
                }
            },
            // A path touched: a file, or a folder moved in; gone, nothing.
            Some(paths) => {
                let mut files: Vec<PathBuf> = paths
                    .iter()
                    .filter(|p| p.exists())
                    .flat_map(|p| helios_connect::local::files_of(p).unwrap_or_default())
                    .collect();
                files.sort();
                files.dedup();
                files
            }
        };
        let vault = self.importer.vault();
        let fresh = SystemTime::now()
            .checked_sub(self.settle)
            .unwrap_or(UNIX_EPOCH);
        let mut out = Vec::new();
        for path in files {
            counts.seen += 1;
            let meta = match std::fs::metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    counts.failed += 1;
                    counts.keep_failure(&path, e.to_string());
                    continue;
                }
            };
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            if !self.settle.is_zero() && mtime > fresh {
                counts.settling += 1;
                settling.push(path);
                continue;
            }
            let size = meta.len();
            let modified = mtime.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let placed = vault.at_path(&path).ok().flatten().is_some_and(|(id, l)| {
                l.present()
                    && l.size == size
                    && l.modified == modified
                    && vault.holds(&id).unwrap_or(false)
            });
            let sighted = !placed
                && known.files.get(&path).is_some_and(|k| {
                    k.size == size
                        && k.modified == modified
                        && ImageId::from_hex(&k.of)
                            .is_ok_and(|of| vault.holds(&of).unwrap_or(false))
                });
            if placed || sighted {
                counts.known += 1;
            } else {
                out.push(Candidate {
                    path,
                    size,
                    modified,
                });
            }
        }
        out
    }

    /// One scan of every declared folder: listed, then what is new or
    /// changed imported. Blocks until it ends.
    pub fn scan(&self) -> Counts {
        self.run(None).0
    }

    /// A scan of `paths` alone (touched under the declared folders: files,
    /// or folders moved in): both passes over those files only. Blocks
    /// until it ends; the files still settling are returned with the
    /// counts.
    pub fn scan_paths(&self, paths: &[PathBuf]) -> (Counts, Vec<PathBuf>) {
        self.run(Some(paths))
    }

    fn run(&self, only: Option<&[PathBuf]>) -> (Counts, Vec<PathBuf>) {
        let id = format!("scan-{}", NEXT.fetch_add(1, Ordering::SeqCst));
        let job = self
            .importer
            .jobs()
            .start(Start::new(&id, "Scan the declared folders", KIND));
        {
            let mut s = lock(&self.status);
            s.running = true;
            s.current = Some(Counts::default());
        }
        let mut counts = Counts::default();
        let mut settling = Vec::new();
        let set = |c: &Counts| lock(&self.status).current = Some(c.clone());
        for folder in &self.folders {
            if self.stopped() {
                break;
            }
            // The touched paths under this folder.
            let mine: Option<Vec<PathBuf>> = only.map(|paths| {
                paths
                    .iter()
                    .filter(|p| p.starts_with(&folder.path))
                    .cloned()
                    .collect()
            });
            if mine.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            counts.folders += 1;
            let mut known = self.known(folder);
            let before = known.clone();
            let found = self.listed(folder, mine.as_deref(), &known, &mut counts, &mut settling);
            if only.is_none() {
                // A full listing: the sightings of files gone are dropped.
                if let Ok(files) = helios_connect::local::files_of(&folder.path) {
                    let here: std::collections::HashSet<PathBuf> = files.into_iter().collect();
                    known.files.retain(|p, _| here.contains(p));
                }
            }
            counts.candidates += found.len() as u64;
            set(&counts);
            job.progress(
                Progress::new()
                    .counts(counts.folders, self.folders.len() as u64)
                    .item(&folder.path.display().to_string())
                    .step("list"),
            );
            let had = !found.is_empty();
            if had {
                self.import(folder, found, &mut known, &mut counts);
            }
            if known != before {
                self.keep_known(folder, &known);
            }
            if !had {
                continue;
            }
            set(&counts);
            job.progress(
                Progress::new()
                    .counts(counts.folders, self.folders.len() as u64)
                    .skipped(counts.duplicates)
                    .failed(counts.failed)
                    .step("import"),
            );
        }
        let cancelled = self.stopped();
        job.log(format!(
            "{} folders, {} files seen, {} known, {} settling, {} hashed, {} imported, {} unchanged, {} duplicates, {} failed",
            counts.folders,
            counts.seen,
            counts.known,
            counts.settling,
            counts.hashed,
            counts.imported,
            counts.unchanged,
            counts.duplicates,
            counts.failed
        ));
        if cancelled {
            job.cancelled();
        } else {
            job.finished();
        }
        {
            let mut s = lock(&self.status);
            s.running = false;
            s.current = None;
            s.scans += 1;
            s.last = Some(counts.clone());
            s.last_ended = Some(now());
        }
        self.importer.bus().publish(
            SOURCE,
            None,
            &Scanned {
                counts: &counts,
                cancelled,
            },
        );
        (counts, settling)
    }

    /// The second pass: `found` hashed and imported by the workers, each
    /// at a lower priority, the files dealt by size; their reports summed
    /// and recorded once. What the import read and left out (an exact
    /// duplicate) or copied goes to `known`.
    fn import(
        &self,
        folder: &Folder,
        found: Vec<Candidate>,
        known: &mut Known,
        counts: &mut Counts,
    ) {
        // A worker's report, each file's path, content and outcome, and
        // the files that failed with their reasons.
        type Part = (
            Result<Report, String>,
            Vec<(PathBuf, String, String)>,
            Vec<(PathBuf, String)>,
        );
        let workers = self.terms.workers.max(1);
        let mut shares: Vec<Vec<PathBuf>> = vec![Vec::new(); workers];
        let mut stats: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        // Two files of one content have one size: one worker sees both.
        let mut by_size: HashMap<u64, usize> = HashMap::new();
        for c in found {
            let next = by_size.len() % workers;
            let w = *by_size.entry(c.size).or_insert(next);
            stats.insert(c.path.clone(), (c.size, c.modified));
            shares[w].push(c.path);
        }
        let mut options = Options {
            cancel: Some(self.stop.clone()),
            origin: Some(format!("scan:{}", folder.path.display())),
            ..Options::default()
        };
        let copying = folder.import == FolderImport::Copy;
        if copying {
            options.placement = Placement::Copy { into: None };
        }
        let parts: Vec<Part> = std::thread::scope(|scope| {
            let handles: Vec<_> = shares
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(|share| {
                    let (importer, options) = (&self.importer, &options);
                    std::thread::Builder::new()
                        .name("helios-folder-scan".into())
                        .spawn_scoped(scope, move || {
                            lower_priority();
                            // Each file's path, content and outcome.
                            let mut lines = Vec::new();
                            let mut failed = Vec::new();
                            let report = importer.import_part(&share, options, &mut |line| {
                                // Counted as it goes, for `library.scan.status`.
                                if let Some(current) = lock(&self.status).current.as_mut() {
                                    current.tally(line);
                                }
                                if line["status"] == "failed" {
                                    failed.push((
                                        PathBuf::from(line["path"].as_str().unwrap_or_default()),
                                        line["error"].as_str().unwrap_or("failed").to_string(),
                                    ));
                                }
                                if let (Some(path), Some(id), Some(status)) = (
                                    line["path"].as_str(),
                                    line["id"].as_str(),
                                    line["status"].as_str(),
                                ) {
                                    lines.push((PathBuf::from(path), id.into(), status.into()));
                                }
                            });
                            (report, lines, failed)
                        })
                        .expect("a thread for the folder scan")
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        (Err("a scan worker panicked".into()), Vec::new(), Vec::new())
                    })
                })
                .collect()
        });
        let mut merged: Option<Report> = None;
        let mut error = None;
        let mut lines = Vec::new();
        for (report, part, failed) in parts {
            lines.extend(part);
            for (path, reason) in failed {
                counts.keep_failure(&path, reason);
            }
            match report {
                Ok(r) => match &mut merged {
                    Some(m) => m.absorb(r),
                    None => merged = Some(r),
                },
                Err(e) => {
                    eprintln!("helios-node: folder scan: {}: {e}", folder.path.display());
                    counts.failed += 1;
                    counts.keep_failure(&folder.path, e.clone());
                    error.get_or_insert(e);
                }
            }
        }
        let sources = [folder.path.clone()];
        if let Some(r) = &mut merged {
            counts.hashed += r.files;
            counts.imported += r.added + r.located;
            counts.unchanged += r.unchanged;
            counts.duplicates += r.skipped + r.asked;
            counts.failed += r.failed;
            self.importer.imported_in_parts(&sources, &options, Ok(r));
        } else {
            let e = error.unwrap_or_else(|| "nothing imported".into());
            self.importer.imported_in_parts(&sources, &options, Err(&e));
        }
        let vault = self.importer.vault();
        for (path, id, status) in lines {
            let Some(&(size, modified)) = stats.get(&path) else {
                continue;
            };
            // Read, and not a place of the library's: a duplicate left
            // out, or the source of a copy.
            let sighted = match status.as_str() {
                "skipped" | "asked" => true,
                "added" | "located" | "unchanged" => copying,
                _ => false,
            };
            let held = ImageId::from_hex(&id).is_ok_and(|of| vault.holds(&of).unwrap_or(false));
            if sighted && held {
                known.files.insert(
                    path,
                    KnownFile {
                        size,
                        modified,
                        hash: id.clone(),
                        of: id,
                    },
                );
            } else {
                known.files.remove(&path);
            }
        }
    }
}

/// A file the first pass found new or changed.
struct Candidate {
    path: PathBuf,
    size: u64,
    modified: u64,
}

/// What wakes the scans' thread: a scan asked for, paths touched (each
/// with when it was last touched).
#[derive(Default)]
struct Wake {
    asked: bool,
    touched: HashMap<PathBuf, Instant>,
}

/// What the scans' thread does next.
enum Next {
    Full,
    Paths(Vec<PathBuf>),
    Stop,
}

/// The declared folders' scans the node runs on a thread of their own,
/// until stopped. A handle: the control endpoint keeps one.
#[derive(Clone)]
pub struct FolderScans {
    scanner: Arc<Scanner>,
    /// A scan asked for, paths touched, and the thread's wake-up.
    wake: Arc<(Mutex<Wake>, Condvar)>,
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
}

/// Watches `folders` recursively, each event's paths to `wake`; a watch
/// that lost events asks for a full scan. `None` (logged) when it cannot
/// start: the schedule is then the only fallback.
fn watch(
    folders: &[Folder],
    wake: &Arc<(Mutex<Wake>, Condvar)>,
) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher as _};
    let w = wake.clone();
    let handler = move |event: notify::Result<notify::Event>| {
        let (state, cond) = &*w;
        let mut state = lock(state);
        match event {
            Ok(e) if e.need_rescan() => state.asked = true,
            Ok(e) => {
                if e.kind.is_access() {
                    return;
                }
                let now = Instant::now();
                for path in e.paths {
                    state.touched.insert(path, now);
                }
            }
            Err(e) => {
                log::warn!(target: "helios::node", "folder watch: {e}: a full scan instead");
                state.asked = true;
            }
        }
        cond.notify_all();
    };
    let mut watcher = match notify::recommended_watcher(handler) {
        Ok(w) => w,
        Err(e) => {
            log::warn!(target: "helios::node", "folder watch: cannot start ({e}): scheduled scans only");
            eprintln!("helios-node: folder watch: cannot start ({e}): scheduled scans only");
            return None;
        }
    };
    for folder in folders {
        if let Err(e) = watcher.watch(&folder.path, RecursiveMode::Recursive) {
            log::warn!(
                target: "helios::node",
                "folder watch: {}: {e}: scheduled scans only",
                folder.path.display()
            );
            eprintln!(
                "helios-node: folder watch: {}: {e}: scheduled scans only",
                folder.path.display()
            );
            return None;
        }
    }
    Some(watcher)
}

impl FolderScans {
    /// Starts scanning: now, then every `terms.every`, when asked, and,
    /// watched, the paths touched once they settle.
    pub fn start(scanner: Scanner) -> Self {
        let scanner = Arc::new(scanner);
        let wake = Arc::new((
            Mutex::new(Wake {
                asked: true,
                ..Wake::default()
            }),
            Condvar::new(),
        ));
        let (s, w) = (scanner.clone(), wake.clone());
        let thread = std::thread::Builder::new()
            .name("helios-folder-scans".into())
            .spawn(move || {
                let watcher = if s.terms.watch {
                    watch(&s.folders, &w)
                } else {
                    None
                };
                lock(&s.status).watching = watcher.is_some();
                let every = s.terms.every;
                let mut next_full: Option<Instant> = None;
                loop {
                    match next(&s, &w, &mut next_full) {
                        Next::Stop => break,
                        Next::Full => {
                            let (_, settling) = s.run(None);
                            next_full = every.map(|e| Instant::now() + e);
                            // Still being written (a file dropped just
                            // before the node started, or during the
                            // scan): looked at again once they settle,
                            // not at the next full scan hours later.
                            settle_later(&w.0, settling);
                        }
                        Next::Paths(paths) => {
                            let (_, settling) = s.scan_paths(&paths);
                            settle_later(&w.0, settling);
                        }
                    }
                }
                drop(watcher);
            })
            .map_err(|e| eprintln!("helios-node: no thread for the folder scans: {e}"))
            .ok();
        Self {
            scanner,
            wake,
            thread: Arc::new(Mutex::new(thread)),
        }
    }

    /// Asks for a scan now: at once when none runs, else right after the
    /// one running. Whether one was running.
    pub fn scan_now(&self) -> bool {
        let running = self.scanner.status().running;
        lock(&self.wake.0).asked = true;
        self.wake.1.notify_all();
        running
    }

    pub fn status(&self) -> Status {
        self.scanner.status()
    }

    /// A scan command's answer.
    pub fn run(&self, id: &str) -> Result<Value, String> {
        match id {
            NOW => {
                let running = self.scan_now();
                Ok(json!({ "asked": true, "after_running": running }))
            }
            STATUS => serde_json::to_value(self.status()).map_err(|e| e.to_string()),
            other => Err(format!("no scan command `{other}`")),
        }
    }

    /// Stops the scans: an import under way is cancelled before its next
    /// file. Waits for it.
    pub fn stop(&self) {
        self.scanner.stop.store(true, Ordering::SeqCst);
        // Under the lock: the thread is waiting, or will see the stop.
        drop(lock(&self.wake.0));
        self.wake.1.notify_all();
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }
}

/// The files a scan found still being written, looked at again alone once
/// they settle: with the watch on or off, and whatever the schedule.
fn settle_later(wake: &Mutex<Wake>, settling: Vec<PathBuf>) {
    if settling.is_empty() {
        return;
    }
    let now = Instant::now();
    let mut state = lock(wake);
    for p in settling {
        state.touched.insert(p, now);
    }
}

/// Waits for the scans' next work: a scan asked for, the schedule's
/// (`next_full`), or the touched paths that settled.
fn next(s: &Scanner, w: &(Mutex<Wake>, Condvar), next_full: &mut Option<Instant>) -> Next {
    let (state, cond) = w;
    let mut state = lock(state);
    loop {
        if s.stopped() {
            return Next::Stop;
        }
        let now = Instant::now();
        if !state.asked
            && next_full.is_some_and(|t| now >= t)
            && s.may_run.as_ref().is_some_and(|may| !may())
        {
            // Deferred: asked for again (the batch), or the next period.
            *next_full = s.terms.every.map(|e| now + e);
            continue;
        }
        if state.asked || next_full.is_some_and(|t| now >= t) {
            state.asked = false;
            state.touched.clear();
            return Next::Full;
        }
        // One debounce over everything touched: the paths are scanned
        // together once none was touched for the settle window. A folder
        // moved in and the files written into it right after are scanned
        // once, not the folder first while its files still settle.
        let latest = state.touched.values().max().copied();
        if latest.is_some_and(|t| now.duration_since(t) >= s.settle) {
            let ripe: Vec<PathBuf> = state.touched.drain().map(|(p, _)| p).collect();
            return Next::Paths(ripe);
        }
        let settled = latest.map(|t| t + s.settle);
        let deadline = match (*next_full, settled) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        state = match deadline {
            Some(d) => {
                cond.wait_timeout(state, d.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => cond.wait(state).unwrap_or_else(PoisonError::into_inner),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_counts_follow_the_import_file_by_file() {
        let mut c = Counts::default();
        for status in [
            "added",
            "located",
            "unchanged",
            "skipped",
            "asked",
            "failed",
            "cancelled",
        ] {
            c.tally(&json!({ "path": "/p/a.jpg", "status": status }));
        }
        c.tally(&json!({ "path": "/p/b.jpg" }));
        assert_eq!(
            (c.hashed, c.imported, c.unchanged, c.duplicates, c.failed),
            (6, 2, 1, 2, 1),
            "a cancelled file or a line without a status is not counted"
        );
    }

    #[test]
    fn a_scan_keeps_the_first_failures_with_their_reasons() {
        let mut c = Counts::default();
        for i in 0..FAILURES_KEPT + 5 {
            c.keep_failure(std::path::Path::new(&format!("/p/{i}.jpg")), "unreadable");
        }
        assert_eq!(c.failures.len(), FAILURES_KEPT);
        assert_eq!(
            c.failures[0],
            Failure {
                path: "/p/0.jpg".into(),
                reason: "unreadable".into()
            }
        );
        let shown = serde_json::to_value(Counts::default()).unwrap();
        assert!(shown.get("failures").is_none(), "no failure, no list");
    }
}
