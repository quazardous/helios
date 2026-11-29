//! The declared folders' scan (`helios-node --config`, `[[folders]]`): a
//! headless node walks the folders its config says it reaches and imports
//! what is new or changed there, on its own, with no window.
//!
//! - **When**: once at start, then every [`ScanTerms::every`] (`[scan]
//!   every`, 6 h by default), and when asked (`library.scan.now`).
//! - **Two passes.** The first only lists and stats: a file the vault
//!   already holds at that path, with the same size and modification time,
//!   is known and never read again. A file modified in the last
//!   [`Scanner::settle`] (still being written) waits for the next scan. The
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
//! - **Seen**: the scan is a job on the node's jobs (kind `scan`, its
//!   progress on the bus), its counts kept for `library.scan.status` and
//!   published at its end ([`Scanned`], `helios.library.scanned`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use helios_core::Event;
use helios_core::jobs::{Progress, Start};
use helios_library::import::{Options, Placement};
use helios_node_core::commands::{CommandSpec, object};
use serde::Serialize;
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
}

/// The scan's state, for `library.scan.status`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub running: bool,
    /// Scans ended since the node started.
    pub scans: u64,
    /// The scan running, as far as it went.
    pub current: Option<Counts>,
    /// The last scan ended.
    pub last: Option<Counts>,
    /// When it ended, seconds since the epoch.
    pub last_ended: Option<u64>,
    pub folders: Vec<String>,
    pub every_s: u64,
    pub workers: usize,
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
}

impl Scanner {
    pub fn new(importer: Importer, folders: Vec<Folder>, terms: ScanTerms) -> Self {
        let status = Status {
            folders: folders
                .iter()
                .map(|f| f.path.display().to_string())
                .collect(),
            every_s: terms.every.as_secs(),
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
        }
    }

    /// The scan's state now.
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// The first pass over one folder: its files new or changed, by stat
    /// alone.
    fn listed(&self, folder: &Folder, counts: &mut Counts) -> Vec<(PathBuf, u64)> {
        let files = match helios_connect::local::files_of(&folder.path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("helios-node: folder scan: {}: {e}", folder.path.display());
                counts.unreadable += 1;
                return Vec::new();
            }
        };
        let vault = self.importer.vault();
        let fresh = SystemTime::now()
            .checked_sub(self.settle)
            .unwrap_or(UNIX_EPOCH);
        let mut out = Vec::new();
        for path in files {
            counts.seen += 1;
            let Ok(meta) = std::fs::metadata(&path) else {
                counts.failed += 1;
                continue;
            };
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            if !self.settle.is_zero() && mtime > fresh {
                counts.settling += 1;
                continue;
            }
            let modified = mtime.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let known = vault.at_path(&path).ok().flatten().is_some_and(|(id, l)| {
                l.present()
                    && l.size == meta.len()
                    && l.modified == modified
                    && vault.holds(&id).unwrap_or(false)
            });
            if known {
                counts.known += 1;
            } else {
                out.push((path, meta.len()));
            }
        }
        out
    }

    /// One scan of every declared folder: listed, then what is new or
    /// changed imported. Blocks until it ends.
    pub fn scan(&self) -> Counts {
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
        let set = |c: &Counts| lock(&self.status).current = Some(c.clone());
        for folder in &self.folders {
            if self.stopped() {
                break;
            }
            counts.folders += 1;
            let found = self.listed(folder, &mut counts);
            counts.candidates += found.len() as u64;
            set(&counts);
            job.progress(
                Progress::new()
                    .counts(counts.folders, self.folders.len() as u64)
                    .item(&folder.path.display().to_string())
                    .step("list"),
            );
            if found.is_empty() {
                continue;
            }
            self.import(folder, found, &mut counts);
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
            "{} folders, {} files seen, {} known, {} settling, {} imported, {} unchanged, {} duplicates, {} failed",
            counts.folders,
            counts.seen,
            counts.known,
            counts.settling,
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
        counts
    }

    /// The second pass: `found` hashed and imported by the workers, each
    /// at a lower priority, the files dealt by size.
    fn import(&self, folder: &Folder, found: Vec<(PathBuf, u64)>, counts: &mut Counts) {
        let workers = self.terms.workers.max(1);
        let mut shares: Vec<Vec<PathBuf>> = vec![Vec::new(); workers];
        // Two files of one content have one size: one worker sees both.
        let mut by_size: HashMap<u64, usize> = HashMap::new();
        for (path, size) in found {
            let next = by_size.len() % workers;
            let w = *by_size.entry(size).or_insert(next);
            shares[w].push(path);
        }
        let mut options = Options {
            cancel: Some(self.stop.clone()),
            origin: Some(format!("scan:{}", folder.path.display())),
            ..Options::default()
        };
        if folder.import == FolderImport::Copy {
            options.placement = Placement::Copy { into: None };
        }
        let reports: Vec<Result<helios_library::import::Report, String>> =
            std::thread::scope(|scope| {
                let handles: Vec<_> = shares
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(|share| {
                        let (importer, options) = (&self.importer, &options);
                        std::thread::Builder::new()
                            .name("helios-folder-scan".into())
                            .spawn_scoped(scope, move || {
                                lower_priority();
                                importer.import(&share, options, &mut |_| {})
                            })
                            .expect("a thread for the folder scan")
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join()
                            .unwrap_or_else(|_| Err("a scan worker panicked".into()))
                    })
                    .collect()
            });
        for report in reports {
            match report {
                Ok(r) => {
                    counts.imported += r.added + r.located;
                    counts.unchanged += r.unchanged;
                    counts.duplicates += r.skipped + r.asked;
                    counts.failed += r.failed;
                }
                Err(e) => {
                    eprintln!("helios-node: folder scan: {}: {e}", folder.path.display());
                    counts.failed += 1;
                }
            }
        }
    }
}

/// The declared folders' scans the node runs on a thread of their own,
/// until stopped. A handle: the control endpoint keeps one.
#[derive(Clone)]
pub struct FolderScans {
    scanner: Arc<Scanner>,
    /// A scan asked for, and the thread's wake-up.
    asked: Arc<(Mutex<bool>, Condvar)>,
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl FolderScans {
    /// Starts scanning: now, then every `terms.every`, and when asked.
    pub fn start(scanner: Scanner) -> Self {
        let scanner = Arc::new(scanner);
        let asked = Arc::new((Mutex::new(true), Condvar::new()));
        let (s, a) = (scanner.clone(), asked.clone());
        let thread = std::thread::Builder::new()
            .name("helios-folder-scans".into())
            .spawn(move || {
                let (flag, wake) = &*a;
                loop {
                    {
                        let mut due = lock(flag);
                        if !*due {
                            due = wake
                                .wait_timeout_while(due, s.terms.every, |d| !*d && !s.stopped())
                                .unwrap_or_else(PoisonError::into_inner)
                                .0;
                        }
                        *due = false;
                    }
                    if s.stopped() {
                        break;
                    }
                    s.scan();
                }
            })
            .map_err(|e| eprintln!("helios-node: no thread for the folder scans: {e}"))
            .ok();
        Self {
            scanner,
            asked,
            thread: Arc::new(Mutex::new(thread)),
        }
    }

    /// Asks for a scan now: at once when none runs, else right after the
    /// one running. Whether one was running.
    pub fn scan_now(&self) -> bool {
        let running = self.scanner.status().running;
        *lock(&self.asked.0) = true;
        self.asked.1.notify_all();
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
        drop(lock(&self.asked.0));
        self.asked.1.notify_all();
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }
}
