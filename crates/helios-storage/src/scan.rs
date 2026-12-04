//! The background scan (`docs/storage-backup-research.md`, sections 2.2
//! and 2.3): it records the volumes mounted now, links each location to
//! the volume it is on, and says whether its file is present, offline or
//! missing.
//!
//! - **Record**: [`registry::record`] with the volumes detected, the node
//!   and the library folder.
//! - **Relink**: a location on no volume yet is put on the volume holding
//!   its path, with its path inside it. An online volume takes it only
//!   when the file is there (a path under `/` whose disk is unplugged is
//!   not the system disk's); a known offline volume last mounted above it
//!   on this node takes it as is.
//! - **Presence**: a location is offline when its volume is not mounted,
//!   or is a fixed disk of another node; present when its file is there;
//!   missing when its volume is online (or it has none) and the file is
//!   not there.
//! - **Resolve**: on an online volume, the absolute path is the volume's
//!   mount point joined with the path inside it, so a changed mount point
//!   or drive letter loses nothing.
//!
//! A scan has a [`Scope`]: every location (a full pass), the locations
//! of one volume (it came or went), those of a few folders a watch saw
//! change, or those under folders no watch covers.
//!
//! [`Scanner`] runs it on a thread of its own, so that an idle node reads
//! nothing on its own (a NAS that powers off when its disks idle):
//! - a full pass at start, then once a [`Pace::full`] (a day), and on
//!   demand ([`Scanner::poke`]);
//! - a volume plugged in or gone scans that volume only
//!   ([`Scanner::scan_now`] with [`Scope::Volume`], from the node's
//!   volume watch);
//! - the folders holding the photos are watched (inotify on Linux, through
//!   `notify`): a file created, moved or deleted there rescans that folder,
//!   once the events settle ([`Pace::debounce`]), so a burst makes one
//!   scan;
//! - a folder no watch covers (the watch refused, the kernel's limit
//!   reached, a network share whose changes the kernel never hears of) is
//!   rescanned every [`Pace::fallback`] (an hour).
//!
//! Each scan logs its scope and its count at start and end.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use helios_vault::{ImageId, Location, Presence, Store, Vault};
use serde::Serialize;

use crate::{Volume, VolumeId, VolumeKind, Volumes, registry};

/// What one scan did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    /// Volumes known (online and offline).
    pub volumes: usize,
    /// Locations put on a volume in this scan.
    pub relinked: u64,
    /// Locations whose absolute path changed with their volume's mount
    /// point.
    pub moved: u64,
    pub present: u64,
    pub offline: u64,
    pub missing: u64,
    /// Locations looked at: those in the scan's scope.
    pub checked: u64,
    /// The scan's scope, as its log says it.
    pub scope: String,
}

/// Which locations a scan looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every location: a full pass.
    All,
    /// The locations on one volume, or under its mount point when not yet
    /// linked to any: it was plugged in or went.
    Volume { id: VolumeId, mount: PathBuf },
    /// Paths a folder watch saw created, moved or deleted: the locations
    /// in the same folder as one, or under one (a folder moved).
    Paths(BTreeSet<PathBuf>),
    /// The locations under folders no watch covers.
    Under(BTreeSet<PathBuf>),
}

impl Scope {
    /// Whether `location` is in the scope.
    pub fn holds(&self, location: &Location) -> bool {
        let path = &location.path;
        match self {
            Self::All => true,
            Self::Volume { id, mount } => match &location.volume {
                Some(v) => v == id,
                None => path.starts_with(mount),
            },
            Self::Paths(paths) => paths.iter().any(|p| {
                path.starts_with(p) || (path.parent().is_some() && path.parent() == p.parent())
            }),
            Self::Under(roots) => roots.iter().any(|r| path.starts_with(r)),
        }
    }
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::All => write!(f, "every location"),
            Self::Volume { id, .. } => write!(f, "volume {}", id.as_str()),
            Self::Paths(paths) => {
                let folders: BTreeSet<_> = paths.iter().filter_map(|p| p.parent()).collect();
                write!(
                    f,
                    "{} changed paths in {} folders",
                    paths.len(),
                    folders.len()
                )
            }
            Self::Under(roots) => write!(f, "{} unwatched folders", roots.len()),
        }
    }
}

/// Whether `volume`'s files can be read from `node`: it is mounted, and
/// is not a fixed disk belonging to another node.
fn at_hand(volume: &Volume, node: &str) -> bool {
    volume.online()
        && !(volume.kind.is_fixed() && volume.node.as_deref().is_some_and(|n| n != node))
}

/// The volume a location on none belongs to, among `known` (online ones
/// with their mount point, offline ones with their last one on `node`):
/// the deepest mount point above `path`, an online volume first on a tie.
fn owner<'a>(known: &'a [Volume], node: &str, path: &Path) -> Option<(&'a Volume, PathBuf)> {
    known
        .iter()
        .filter_map(|v| {
            let mount = match &v.mount {
                Some(m) => m.clone(),
                None => v
                    .last_seen
                    .as_ref()
                    .filter(|s| s.node == node)?
                    .mount
                    .clone()?,
            };
            path.starts_with(&mount).then_some((v, mount))
        })
        .max_by_key(|(v, m)| (m.components().count(), v.online()))
}

/// One scan made on `node` at `now` (seconds since the epoch) with the
/// volumes `scanned` mounted now; `library` is the library folder.
pub fn scan<S: Store>(
    vault: &Vault<S>,
    scanned: &[Volume],
    node: &str,
    now: u64,
    library: Option<&Path>,
) -> Result<ScanReport, String> {
    scan_in(vault, scanned, node, now, library, &Scope::All)
}

/// Every local location the scan follows: the Library's photos with their
/// other files, and those of photos in its trash or purged.
fn followed<S: Store>(vault: &Vault<S>) -> Result<Vec<(ImageId, Location)>, String> {
    // The Library's photos with their other files (a pair's JPEG).
    let mut all = vault.all_locations()?;
    all.extend(crate::strategy::photo_files_locations(vault)?);
    // The photos out of the Library whose files still matter: those in
    // its trash (their room), and those purged, whose files a volume
    // unplugged during the purge kept (`helios_library::photo_trash::
    // purge_found` deletes them once found again).
    let mut seen: std::collections::HashSet<ImageId> = all.iter().map(|(id, _)| *id).collect();
    for ns in ["trashed", "purged"] {
        for (hex, _) in vault.library_documents(ns)? {
            let Ok(id) = ImageId::from_hex(&hex) else {
                continue;
            };
            if seen.insert(id) {
                all.extend(vault.locations(&id)?.into_iter().map(|l| (id, l)));
            }
        }
    }
    // A file on another node: its presence follows the node's link
    // (`helios_node_core::shared::follow_link`), not this machine's disks.
    all.retain(|(_, l)| !l.is_remote());
    Ok(all)
}

/// One scan of the locations in `scope`, as [`scan`] does every one.
pub fn scan_in<S: Store>(
    vault: &Vault<S>,
    scanned: &[Volume],
    node: &str,
    now: u64,
    library: Option<&Path>,
    scope: &Scope,
) -> Result<ScanReport, String> {
    let known = registry::record(vault, scanned, node, now, library)?;
    let mut report = ScanReport {
        volumes: known.len(),
        scope: scope.to_string(),
        ..ScanReport::default()
    };
    let mut updates = Vec::new();
    for (id, old) in followed(vault)? {
        if !scope.holds(&old) {
            continue;
        }
        report.checked += 1;
        let mut location = old.clone();
        if location.volume.is_none()
            && let Some((volume, mount)) = owner(&known, node, &location.path)
            && (!volume.online() || location.path.is_file())
            && let Ok(rel) = location.path.strip_prefix(&mount)
        {
            location.volume = Some(volume.id.clone());
            location.rel_path = Some(rel.to_path_buf());
            report.relinked += 1;
        }
        let volume = location
            .volume
            .as_ref()
            .map(|id| known.iter().find(|v| &v.id == id));
        location.presence = match volume {
            // Its volume is mounted here: the path resolves through its
            // mount point now.
            Some(Some(v)) if at_hand(v, node) => {
                if let (Some(mount), Some(rel)) = (&v.mount, &location.rel_path) {
                    location.path = mount.join(rel);
                }
                if location.path.is_file() {
                    Presence::Present
                } else {
                    Presence::Missing
                }
            }
            // Unplugged, another node's disk, or a volume the registry
            // no longer has: not at hand, not known to be gone.
            Some(_) => Presence::Offline,
            None if location.path.is_file() => Presence::Present,
            None => Presence::Missing,
        };
        if location.path != old.path {
            report.moved += 1;
        }
        match location.presence {
            Presence::Present => report.present += 1,
            Presence::Offline => report.offline += 1,
            Presence::Missing => report.missing += 1,
        }
        if location != old {
            if location.presence == Presence::Present && old.presence != Presence::Present {
                location.last_verified = now;
            }
            updates.push((id, old.path, location));
        }
    }
    vault.update_locations(&updates)?;
    Ok(report)
}

/// The folders worth watching: those holding a present location on a
/// volume mounted here, nested ones folded into the one above them. Each
/// says whether a watch can hear its changes: a network share's cannot
/// (the kernel hears only its own writes there).
fn roots<S: Store>(vault: &Vault<S>, mounted: &[Volume]) -> Vec<(PathBuf, bool)> {
    let Ok(all) = followed(vault) else {
        return Vec::new();
    };
    let mut folders: Vec<(PathBuf, bool)> = all
        .iter()
        .filter(|(_, l)| l.presence == Presence::Present)
        .filter_map(|(_, l)| {
            let share = l.volume.as_ref().is_some_and(|id| {
                mounted
                    .iter()
                    .any(|v| &v.id == id && v.kind == VolumeKind::Share)
            });
            Some((l.path.parent()?.to_path_buf(), !share))
        })
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_iter()
        .collect();
    folders.sort();
    let mut kept: Vec<(PathBuf, bool)> = Vec::new();
    for (folder, hears) in folders {
        match kept.last_mut() {
            Some((above, above_hears)) if folder.starts_with(&*above) => {
                *above_hears &= hears;
            }
            _ => kept.push((folder, hears)),
        }
    }
    kept
}

/// Says a folder's watch is refused ([`Pace::refusing`]).
type Refuse = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
/// Says whether the daily full pass may run now ([`Pace::deferring`]).
type MayRun = Arc<dyn Fn() -> bool + Send + Sync>;

/// How often the [`Scanner`] scans on its own, and how it watches.
#[derive(Clone)]
pub struct Pace {
    /// Between two full passes (a day).
    pub full: Duration,
    /// Between two scans of the folders no watch covers (an hour).
    pub fallback: Duration,
    /// How long a watched folder stays quiet before it is rescanned: a
    /// burst of changes makes one scan.
    pub debounce: Duration,
    /// Whether the folders holding the photos are watched.
    pub watch: bool,
    /// Refuses the watch of a folder, as the kernel would (a test's
    /// injected failure).
    refuse: Option<Refuse>,
    /// Whether the daily full pass may run when due (a power-aware node
    /// defers it); none: always.
    may_run: Option<MayRun>,
}

impl Default for Pace {
    /// A full pass a day, the folders watched, the others an hour.
    fn default() -> Self {
        Self {
            full: Duration::from_hours(24),
            fallback: Duration::from_hours(1),
            debounce: Duration::from_secs(3),
            watch: true,
            refuse: None,
            may_run: None,
        }
    }
}

impl Pace {
    /// A full pass every `full`, nothing watched (a test, a tool).
    pub fn every(full: Duration) -> Self {
        Self {
            full,
            watch: false,
            ..Self::default()
        }
    }

    /// The folders `refuse` says yes to cannot be watched: they fall back
    /// to the hourly scan (a test's injected failure).
    #[must_use]
    pub fn refusing(mut self, refuse: impl Fn(&Path) -> bool + Send + Sync + 'static) -> Self {
        self.refuse = Some(Arc::new(refuse));
        self
    }

    /// The daily full pass runs when due only if `may_run` says yes;
    /// otherwise it is skipped until the next day, or until a full pass
    /// is asked for ([`Scanner::poke`], [`ScanNow`]). The first pass, at
    /// start, and the scans of volume events and watched folders always
    /// run.
    #[must_use]
    pub fn deferring(mut self, may_run: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.may_run = Some(Arc::new(may_run));
        self
    }
}

/// One scan, as the scanner runs it: its outcome told to `done`.
type ScanOnce = Box<dyn FnMut(&Scope) + Send>;
/// The folders worth watching, as [`roots`] finds them.
type Roots = Box<dyn Fn() -> Vec<(PathBuf, bool)> + Send>;

/// What the scanner's thread is asked to do.
#[derive(Default)]
struct Asked {
    /// A full pass.
    full: bool,
    /// The folders watched found again (after a scan elsewhere).
    refresh: bool,
    /// Paths the watch saw change, and when the last one did.
    touched: BTreeSet<PathBuf>,
    last_touch: Option<Instant>,
    stop: bool,
    /// The folders watched, and those no watch covers.
    watched: usize,
    unwatched: usize,
}

type Wake = Arc<(Mutex<Asked>, Condvar)>;

fn asked(wake: &Wake) -> MutexGuard<'_, Asked> {
    wake.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is due on the scanner's thread.
enum Due {
    Scan(Scope),
    Refresh,
    Stop,
}

/// The scan on a thread of its own; dropping it stops the thread after
/// the scan running, if any. A scan asked for inside a caller's work
/// ([`Scanner::scan_now`]) runs on the caller's thread, one scan at a
/// time with the thread's.
pub struct Scanner {
    wake: Wake,
    once: Arc<Mutex<ScanOnce>>,
}

impl Scanner {
    /// Starts scanning `volumes` into `vault` as `node`, at the [`Pace`]
    /// `pace`. `library` gives the library folder at each scan; `done`
    /// hears each scan's outcome.
    pub fn start<S: Store + 'static>(
        vault: Arc<Vault<S>>,
        volumes: Arc<dyn Volumes>,
        node: String,
        library: impl Fn() -> Option<PathBuf> + Send + 'static,
        pace: Pace,
        done: impl Fn(Result<ScanReport, String>) + Send + 'static,
    ) -> Self {
        let scanning = vault.clone();
        let mounted = volumes.clone();
        let once: ScanOnce = Box::new(move |scope| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let folder = library();
            let started = Instant::now();
            log::info!("volumes: scanning {scope}");
            let outcome = scan_in(
                &scanning,
                &volumes.volumes(),
                &node,
                now,
                folder.as_deref(),
                scope,
            );
            match &outcome {
                Ok(r) => log::info!(
                    "volumes: scanned {scope}: {} locations checked ({} present, {} offline, {} missing) in {} ms",
                    r.checked,
                    r.present,
                    r.offline,
                    r.missing,
                    started.elapsed().as_millis()
                ),
                Err(e) => log::warn!("volumes: the scan of {scope} failed: {e}"),
            }
            done(outcome);
        });
        let roots: Roots = Box::new(move || roots(&vault, &mounted.volumes()));
        let once = Arc::new(Mutex::new(once));
        let wake: Wake = Arc::default();
        let run = once.clone();
        let woken = wake.clone();
        let spawned = std::thread::Builder::new()
            .name("helios-volume-scan".into())
            .spawn(move || Self::run(&run, &roots, &woken, &pace));
        if let Err(e) = spawned {
            log::warn!("volumes: no thread to scan them: {e}");
        }
        Self { wake, once }
    }

    /// The scanner's thread: a full pass now, then whatever comes due.
    fn run(once: &Mutex<ScanOnce>, roots: &Roots, wake: &Wake, pace: &Pace) {
        let mut watch = FolderWatch::start(pace, wake);
        let mut next_full = Instant::now();
        let mut first = true;
        let mut next_fallback = Instant::now() + pace.fallback;
        loop {
            let due = {
                let mut a = asked(wake);
                loop {
                    let now = Instant::now();
                    if a.stop {
                        break Due::Stop;
                    }
                    if !a.full
                        && !first
                        && now >= next_full
                        && pace.may_run.as_ref().is_some_and(|may| !may())
                    {
                        // Deferred: asked for again, or due tomorrow.
                        next_full = now + pace.full;
                        continue;
                    }
                    if a.full || now >= next_full {
                        a.full = false;
                        first = false;
                        a.touched.clear();
                        a.last_touch = None;
                        next_full = now + pace.full;
                        next_fallback = now + pace.fallback;
                        break Due::Scan(Scope::All);
                    }
                    if let Some(last) = a.last_touch
                        && now >= last + pace.debounce
                    {
                        a.last_touch = None;
                        break Due::Scan(Scope::Paths(std::mem::take(&mut a.touched)));
                    }
                    if !watch.unwatched.is_empty() && now >= next_fallback {
                        next_fallback = now + pace.fallback;
                        break Due::Scan(Scope::Under(watch.unwatched.clone()));
                    }
                    if a.refresh {
                        a.refresh = false;
                        break Due::Refresh;
                    }
                    let mut until = next_full;
                    if let Some(last) = a.last_touch {
                        until = until.min(last + pace.debounce);
                    }
                    if !watch.unwatched.is_empty() {
                        until = until.min(next_fallback);
                    }
                    let wait = until.saturating_duration_since(now);
                    a = wake
                        .1
                        .wait_timeout(a, wait)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            };
            match due {
                Due::Stop => break,
                Due::Scan(scope) => {
                    (once.lock().unwrap_or_else(PoisonError::into_inner))(&scope);
                    if scope == Scope::All {
                        watch.refresh(&roots(), wake);
                    }
                }
                Due::Refresh => watch.refresh(&roots(), wake),
            }
        }
    }

    /// Asks for a full pass soon (on demand: a "Rescan").
    pub fn poke(&self) {
        asked(&self.wake).full = true;
        self.wake.1.notify_all();
    }

    /// Scans `scope` now, on the calling thread, once a scan under way on
    /// the scanner's thread ended: when it returns, the locations are as
    /// this scan found them (a volume plugged in or gone, before whoever
    /// acts on it reads them). The folders watched follow.
    pub fn scan_now(&self, scope: &Scope) {
        (self.once.lock().unwrap_or_else(PoisonError::into_inner))(scope);
        asked(&self.wake).refresh = true;
        self.wake.1.notify_all();
    }

    /// How many folders are watched, and how many no watch covers (they
    /// are scanned every [`Pace::fallback`]).
    pub fn watching(&self) -> (usize, usize) {
        let a = asked(&self.wake);
        (a.watched, a.unwatched)
    }

    /// What runs a scan on the caller's thread, as [`Scanner::scan_now`],
    /// for as long as this scanner lives (a power-aware node's batch).
    pub fn scan_now_handle(&self) -> ScanNow {
        ScanNow {
            wake: Arc::downgrade(&self.wake),
            once: Arc::downgrade(&self.once),
        }
    }
}

/// Runs a scan on the caller's thread while its [`Scanner`] lives
/// ([`Scanner::scan_now_handle`]).
#[derive(Clone)]
pub struct ScanNow {
    wake: std::sync::Weak<(Mutex<Asked>, Condvar)>,
    once: std::sync::Weak<Mutex<ScanOnce>>,
}

impl ScanNow {
    /// Scans `scope` now, as [`Scanner::scan_now`]: whether it ran (not
    /// once the scanner is gone).
    pub fn scan(&self, scope: &Scope) -> bool {
        let (Some(once), Some(wake)) = (self.once.upgrade(), self.wake.upgrade()) else {
            return false;
        };
        (once.lock().unwrap_or_else(PoisonError::into_inner))(scope);
        if scope == &Scope::All {
            asked(&wake).refresh = true;
            wake.1.notify_all();
        }
        true
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        asked(&self.wake).stop = true;
        self.wake.1.notify_all();
    }
}

/// A file of Helios's own, whose changes move no photo: under a `.helios`
/// folder (a volume's marker, a library's), or a database's journal.
fn own_file(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == ".helios")
        || path.file_name().is_some_and(|n| {
            let n = n.to_string_lossy();
            n.ends_with("-journal") || n.ends_with("-wal") || n.ends_with("-shm")
        })
}

/// The folders holding the photos, watched: their changes told to the
/// scanner's thread.
struct FolderWatch {
    /// Whether folders are watched at all ([`Pace::watch`]).
    enabled: bool,
    fallback: Duration,
    watcher: Option<notify::RecommendedWatcher>,
    refuse: Option<Refuse>,
    watched: BTreeSet<PathBuf>,
    unwatched: BTreeSet<PathBuf>,
}

impl FolderWatch {
    fn start(pace: &Pace, wake: &Wake) -> Self {
        let watcher = pace.watch.then(|| Self::watcher(wake)).flatten();
        Self {
            enabled: pace.watch,
            fallback: pace.fallback,
            watcher,
            refuse: pace.refuse.clone(),
            watched: BTreeSet::new(),
            unwatched: BTreeSet::new(),
        }
    }

    fn watcher(wake: &Wake) -> Option<notify::RecommendedWatcher> {
        use notify::EventKind;
        use notify::event::ModifyKind;
        let w = wake.clone();
        let handler = move |event: notify::Result<notify::Event>| {
            let mut a = asked(&w);
            match event {
                Ok(e) if e.need_rescan() => a.full = true,
                Ok(e) => {
                    // Only what moves a file: created, renamed, deleted.
                    if !matches!(
                        e.kind,
                        EventKind::Create(_)
                            | EventKind::Remove(_)
                            | EventKind::Modify(ModifyKind::Name(_))
                    ) {
                        return;
                    }
                    let before = a.touched.len();
                    a.touched
                        .extend(e.paths.into_iter().filter(|p| !own_file(p)));
                    if a.touched.len() == before {
                        return;
                    }
                    a.last_touch = Some(Instant::now());
                }
                Err(e) => {
                    log::warn!("volumes: folder watch: {e}: a full pass instead");
                    a.full = true;
                }
            }
            w.1.notify_all();
        };
        match notify::recommended_watcher(handler) {
            Ok(w) => Some(w),
            Err(e) => {
                log::warn!("volumes: no folder watch ({e}): the photo folders are scanned hourly");
                None
            }
        }
    }

    /// Watches `roots` (each recursively), unwatches the folders no
    /// longer among them; a folder that cannot be watched joins the
    /// hourly scan, logged once with the count.
    fn refresh(&mut self, roots: &[(PathBuf, bool)], wake: &Wake) {
        use notify::{RecursiveMode, Watcher as _};
        if !self.enabled {
            return;
        }
        let wanted: BTreeSet<&PathBuf> = roots.iter().map(|(p, _)| p).collect();
        let gone: Vec<PathBuf> = self
            .watched
            .iter()
            .filter(|p| !wanted.contains(p))
            .cloned()
            .collect();
        for path in gone {
            if let Some(w) = &mut self.watcher {
                let _ = w.unwatch(&path);
            }
            self.watched.remove(&path);
        }
        self.unwatched.retain(|p| wanted.contains(p));
        let mut failed: Vec<String> = Vec::new();
        for (root, hears) in roots {
            if self.watched.contains(root) || self.unwatched.contains(root) {
                continue;
            }
            let outcome = if !hears {
                Err("a network share".to_string())
            } else if self.refuse.as_ref().is_some_and(|r| r(root)) {
                Err("refused".to_string())
            } else if let Some(w) = &mut self.watcher {
                w.watch(root, RecursiveMode::Recursive)
                    .map_err(|e| e.to_string())
            } else {
                Err("no folder watch".to_string())
            };
            match outcome {
                Ok(()) => {
                    self.watched.insert(root.clone());
                }
                Err(e) => {
                    failed.push(format!("{}: {e}", root.display()));
                    self.unwatched.insert(root.clone());
                }
            }
        }
        if let Some(first) = failed.first() {
            log::warn!(
                "volumes: {} photo folders cannot be watched (first: {first}); they are scanned every {} min",
                failed.len(),
                self.fallback.as_secs() / 60
            );
        }
        let mut a = asked(wake);
        a.watched = self.watched.len();
        a.unwatched = self.unwatched.len();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;

    use helios_vault::{ImageId, Location, MemoryStore};

    use super::*;
    use crate::{Identity, VolumeId, VolumeKind, detect};

    fn scratch(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "helios-storage-scan-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn disk(id: &str, mount: &Path, kind: VolumeKind, node: &str) -> Volume {
        Volume {
            id: VolumeId(id.into()),
            identified_by: Identity::Uuid,
            kind,
            mount: Some(mount.to_path_buf()),
            node: kind.is_fixed().then(|| node.into()),
            ..detect::weak(id, Some(1_000))
        }
    }

    fn write(path: &Path, seed: u8) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![seed; 2_000]).unwrap();
    }

    fn only(vault: &Vault<MemoryStore>) -> (ImageId, Location) {
        let mut all = vault.all_locations().unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    /// An external disk: relinked, then unplugged (offline, and repair
    /// leaves it alone), then plugged in on another mount point (present
    /// at its new path), then its file deleted (missing).
    #[test]
    fn an_external_disk_goes_offline_moves_and_loses_a_file() {
        let dir = scratch("external");
        let first = dir.join("run/media/u/Backup");
        write(&first.join("2024/a.raf"), 1);
        let vault = Vault::new(MemoryStore::default());
        vault.import(&first, 10).unwrap();
        let (_, before) = only(&vault);
        assert_eq!(
            (before.volume.as_ref(), before.rel_path.as_ref()),
            (None, None)
        );

        // Relinked to the deepest volume: the disk, not the root above it.
        let root = disk("uuid:root", &dir, VolumeKind::Internal, "studio");
        let mut backup = disk("uuid:backup", &first, VolumeKind::External, "studio");
        let report = scan(&vault, &[root.clone(), backup.clone()], "studio", 20, None).unwrap();
        assert_eq!((report.relinked, report.present), (1, 1));
        let (id, linked) = only(&vault);
        assert_eq!(linked.volume, Some(VolumeId("uuid:backup".into())));
        assert_eq!(linked.rel_path.as_deref(), Some(Path::new("2024/a.raf")));
        assert_eq!(linked.presence, Presence::Present);

        // Unplugged: offline, and repair neither marks it missing nor
        // removes it.
        let report = scan(&vault, std::slice::from_ref(&root), "studio", 30, None).unwrap();
        assert_eq!((report.offline, report.missing), (1, 0));
        assert_eq!(only(&vault).1.presence, Presence::Offline);
        std::fs::rename(&first, dir.join("unplugged")).unwrap();
        let repaired = vault.repair(&[dir.as_path()], 35).unwrap();
        assert_eq!((repaired.lost, repaired.missing), (0, 0));
        assert_eq!(only(&vault).1.presence, Presence::Offline);

        // Plugged in again, mounted elsewhere (a new drive letter): the
        // path resolves through the new mount point.
        let second = dir.join("media/Backup");
        std::fs::create_dir_all(second.parent().unwrap()).unwrap();
        std::fs::rename(dir.join("unplugged"), &second).unwrap();
        backup.mount = Some(second.clone());
        let report = scan(&vault, &[root.clone(), backup.clone()], "studio", 40, None).unwrap();
        assert_eq!((report.moved, report.present), (1, 1));
        let (again, moved) = only(&vault);
        assert_eq!(again, id);
        assert_eq!(moved.path, second.join("2024/a.raf"));
        assert_eq!(moved.presence, Presence::Present);
        assert_eq!(moved.rel_path, linked.rel_path);

        // Its volume online, the file deleted: missing.
        std::fs::remove_file(second.join("2024/a.raf")).unwrap();
        scan(&vault, &[root, backup], "studio", 50, None).unwrap();
        assert_eq!(only(&vault).1.presence, Presence::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The studio's internal disk, seen from the laptop sharing the
    /// vault: offline, whether the laptop does not see it or a scan
    /// reports it with its own node.
    #[test]
    fn a_fixed_disk_of_another_node_is_offline() {
        let dir = scratch("fixed");
        let photos = dir.join("mnt/photos");
        write(&photos.join("b.nef"), 2);
        let vault = Vault::new(MemoryStore::default());
        vault.import(&photos, 10).unwrap();
        let internal = disk("uuid:photos", &photos, VolumeKind::Internal, "studio");
        scan(&vault, std::slice::from_ref(&internal), "studio", 20, None).unwrap();
        assert_eq!(only(&vault).1.presence, Presence::Present);

        let laptop = scan(&vault, &[], "laptop", 30, None).unwrap();
        assert_eq!((laptop.offline, laptop.missing), (1, 0));
        assert_eq!(only(&vault).1.presence, Presence::Offline);
        // Even listed with the studio as its node, the file there (a
        // shared folder of the same path, say) is not read from the
        // laptop.
        scan(&vault, std::slice::from_ref(&internal), "laptop", 40, None).unwrap();
        assert_eq!(only(&vault).1.presence, Presence::Offline);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A location left from before volumes, on a disk unplugged now but
    /// known with its last mount point: linked to that disk, offline,
    /// never the root's missing file.
    #[test]
    fn an_old_location_on_an_unplugged_known_disk_is_offline() {
        let dir = scratch("legacy");
        let card = dir.join("media/Card");
        write(&card.join("c.raf"), 3);
        let vault = Vault::new(MemoryStore::default());
        vault.import(&card, 10).unwrap();
        let root = disk("uuid:root", &dir, VolumeKind::Internal, "studio");
        let removable = disk("uuid:card", &card, VolumeKind::Removable, "studio");
        // The registry sees the card once (a scan of phase 1, say),
        // before any location is linked.
        registry::record(&vault, &[root.clone(), removable], "studio", 15, None).unwrap();
        std::fs::remove_dir_all(&card).unwrap();
        let report = scan(&vault, &[root], "studio", 20, None).unwrap();
        assert_eq!((report.relinked, report.offline), (1, 1));
        let (_, location) = only(&vault);
        assert_eq!(location.volume, Some(VolumeId("uuid:card".into())));
        assert_eq!(location.presence, Presence::Offline);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_scanner_scans_at_start_and_when_poked() {
        let dir = scratch("thread");
        write(&dir.join("d.raf"), 4);
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        vault.import(&dir, 10).unwrap();
        let volumes: Arc<dyn Volumes> =
            Arc::new(vec![disk("uuid:d", &dir, VolumeKind::External, "studio")]);
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::start(
            vault.clone(),
            volumes,
            "studio".into(),
            || None,
            Pace::every(Duration::from_hours(1)),
            move |r| {
                let _ = tx.send(r);
            },
        );
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!((first.relinked, first.present), (1, 1));
        scanner.poke();
        let second = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!((second.relinked, second.present), (0, 1));
        drop(scanner);
        assert_eq!(only(&vault).1.volume, Some(VolumeId("uuid:d".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scanner on `dir` (one external disk), its reports heard on the
    /// receiver.
    fn watched(
        dir: &Path,
        pace: Pace,
    ) -> (Arc<Vault<MemoryStore>>, Scanner, mpsc::Receiver<ScanReport>) {
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        vault.import(dir, 10).unwrap();
        let volumes: Arc<dyn Volumes> =
            Arc::new(vec![disk("uuid:w", dir, VolumeKind::External, "studio")]);
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::start(
            vault.clone(),
            volumes,
            "studio".into(),
            || None,
            pace,
            move |r| {
                let _ = tx.send(r.unwrap());
            },
        );
        (vault, scanner, rx)
    }

    /// Waits up to 10 s for `cond`.
    fn until(what: &str, cond: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < deadline, "{what}: not in 10 s");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The next report, within 10 s.
    fn next(rx: &mpsc::Receiver<ScanReport>) -> ScanReport {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("a scan in 10 s")
    }

    /// The presence of the location at `path`.
    fn presence(vault: &Vault<MemoryStore>, path: &Path) -> Option<Presence> {
        vault
            .all_locations()
            .unwrap()
            .into_iter()
            .find(|(_, l)| l.path == path)
            .map(|(_, l)| l.presence)
    }

    /// The full pass a day, folders watched, changes settling fast: what
    /// the watch tests run at.
    fn quick() -> Pace {
        Pace {
            debounce: Duration::from_millis(200),
            ..Pace::default()
        }
    }

    /// A file deleted, moved away, moved back and created again in a
    /// watched folder: its location follows each time, with no timer
    /// (the full pass is a day away), each scan of that folder only.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn a_watched_folder_change_rescans_that_folder() {
        let dir = scratch("watch");
        let photo = dir.join("2024/e.raf");
        write(&photo, 5);
        write(&dir.join("2025/f.raf"), 6);
        let (vault, scanner, rx) = watched(&dir, quick());
        assert_eq!(next(&rx).scope, Scope::All.to_string());
        until("the folders watched", || scanner.watching() == (2, 0));

        let deleted = photo.with_extension("bak");
        std::fs::rename(&photo, &deleted).unwrap();
        let moved = next(&rx);
        assert_ne!(moved.scope, Scope::All.to_string());
        assert_eq!(
            (moved.checked, moved.missing),
            (1, 1),
            "2024 only: {moved:?}"
        );
        assert_eq!(presence(&vault, &photo), Some(Presence::Missing));

        std::fs::rename(&deleted, &photo).unwrap();
        assert_eq!(next(&rx).present, 1);
        assert_eq!(presence(&vault, &photo), Some(Presence::Present));

        std::fs::remove_file(&photo).unwrap();
        assert_eq!(next(&rx).missing, 1);
        assert_eq!(presence(&vault, &photo), Some(Presence::Missing));

        write(&photo, 5);
        assert_eq!(next(&rx).present, 1);
        assert_eq!(presence(&vault, &photo), Some(Presence::Present));
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A burst of files written in a watched folder makes one scan, once
    /// the folder is quiet.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn a_burst_of_changes_makes_one_scan() {
        let dir = scratch("burst");
        write(&dir.join("g.raf"), 7);
        let pace = Pace {
            debounce: Duration::from_millis(500),
            ..Pace::default()
        };
        let (_vault, scanner, rx) = watched(&dir, pace);
        next(&rx);
        until("the folder watched", || scanner.watching() == (1, 0));
        for i in 0..100 {
            std::fs::write(dir.join(format!("copy-{i}.jpg")), [i]).unwrap();
        }
        let burst = next(&rx);
        assert_eq!(burst.checked, 1, "the folder's one location: {burst:?}");
        assert!(
            rx.recv_timeout(Duration::from_secs(1)).is_err(),
            "one scan for the burst"
        );
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder whose watch is refused (the kernel's limit, say) is
    /// rescanned at the fallback pace, logged, and still follows a file
    /// deleted there.
    #[test]
    fn a_refused_watch_falls_back_to_the_hourly_scan() {
        let dir = scratch("refused");
        let photo = dir.join("h.raf");
        write(&photo, 8);
        let pace = Pace {
            fallback: Duration::from_millis(300),
            ..quick()
        }
        .refusing(|_| true);
        let (vault, scanner, rx) = watched(&dir, pace);
        assert_eq!(next(&rx).scope, Scope::All.to_string());
        until("the folder not watched", || scanner.watching() == (0, 1));
        std::fs::remove_file(&photo).unwrap();
        let fallback = next(&rx);
        assert_eq!(fallback.scope, "1 unwatched folders");
        until("the deleted file missing", || {
            presence(&vault, &photo) == Some(Presence::Missing)
        });
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A volume plugged in scans its own locations, not the other
    /// volume's.
    #[test]
    fn a_volume_event_scans_that_volume_only() {
        let dir = scratch("volume");
        let (a, b) = (dir.join("a"), dir.join("b"));
        write(&a.join("i.raf"), 9);
        write(&b.join("j.raf"), 10);
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        vault.import(&a, 10).unwrap();
        vault.import(&b, 10).unwrap();
        let volumes: Arc<dyn Volumes> = Arc::new(vec![
            disk("uuid:a", &a, VolumeKind::External, "studio"),
            disk("uuid:b", &b, VolumeKind::External, "studio"),
        ]);
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::start(
            vault.clone(),
            volumes,
            "studio".into(),
            || None,
            Pace::every(Duration::from_hours(1)),
            move |r| {
                let _ = tx.send(r.unwrap());
            },
        );
        assert_eq!(next(&rx).checked, 2);
        std::fs::remove_file(a.join("i.raf")).unwrap();
        std::fs::remove_file(b.join("j.raf")).unwrap();
        scanner.scan_now(&Scope::Volume {
            id: VolumeId("uuid:a".into()),
            mount: a.clone(),
        });
        let scoped = next(&rx);
        assert_eq!((scoped.checked, scoped.missing), (1, 1), "{scoped:?}");
        assert_eq!(scoped.scope, "volume uuid:a");
        assert_eq!(presence(&vault, &a.join("i.raf")), Some(Presence::Missing));
        assert_eq!(presence(&vault, &b.join("j.raf")), Some(Presence::Present));
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An idle node, its folders watched, makes no scan after the first
    /// pass: nothing changes, the fallback has no folder, the full pass
    /// is a day away. (Minutes made short: the watch's debounce and the
    /// test's idle second stand for them.)
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn an_idle_node_makes_no_scan() {
        let dir = scratch("idle");
        write(&dir.join("k.raf"), 11);
        let pace = Pace {
            debounce: Duration::from_millis(20),
            fallback: Duration::from_millis(50),
            ..Pace::default()
        };
        let (_vault, scanner, rx) = watched(&dir, pace);
        next(&rx);
        until("the folder watched", || scanner.watching() == (1, 0));
        assert!(
            rx.recv_timeout(Duration::from_millis(1_500)).is_err(),
            "no scan while idle"
        );
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A power-aware node: the full pass due while no client is
    /// connected is deferred (the first one at start still runs), and
    /// runs once the batch asks it, on the caller's thread; a watched
    /// folder's change still scans at once.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn a_deferred_full_pass_waits_for_the_batch_and_changes_still_scan() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let dir = scratch("deferred");
        write(&dir.join("2024/m.raf"), 12);
        let allowed = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(AtomicUsize::new(0));
        let (may, count) = (allowed.clone(), asked.clone());
        let pace = Pace {
            full: Duration::from_millis(50),
            debounce: Duration::from_millis(100),
            ..Pace::default()
        }
        .deferring(move || {
            count.fetch_add(1, Ordering::SeqCst);
            may.load(Ordering::SeqCst)
        });
        let (_vault, scanner, rx) = watched(&dir, pace);
        assert_eq!(
            next(&rx).scope,
            Scope::All.to_string(),
            "the first pass runs"
        );
        until("the full pass asked and deferred twice", || {
            asked.load(Ordering::SeqCst) >= 2
        });
        until("the folder watched", || scanner.watching() == (1, 0));
        // Urgent: a change in a watched folder scans at once.
        write(&dir.join("2024/n.raf"), 13);
        let changed = next(&rx);
        assert_ne!(changed.scope, Scope::All.to_string(), "{changed:?}");
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "no full pass while deferred"
        );
        // The batch: the full pass on this thread, once.
        let handle = scanner.scan_now_handle();
        assert!(handle.scan(&Scope::All));
        assert_eq!(next(&rx).scope, Scope::All.to_string());
        // Allowed again (a client connected): due passes run.
        allowed.store(true, Ordering::SeqCst);
        assert_eq!(next(&rx).scope, Scope::All.to_string());
        drop(scanner);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
