//! The single owner of a library's regenerable photo caches (the design
//! note, sections 5.2 and 5.3, PR 5).
//!
//! - **One place:** `.cache/helios/` beside the catalogue
//!   ([`helios_cache::library_cache_dir`]), with the thumbnails in
//!   `thumbs/`, the thumbnails fetched from other nodes in `thumbs/nodes/`
//!   and the originals fetched from other nodes in `originals/`. Nothing
//!   else lives there.
//! - **One owner per library and process:** [`Caches::of`] hands every
//!   reader and writer of a library the same [`Caches`], so the originals'
//!   quota and the pins are shared by the service, its drivers and the
//!   commands.
//! - **It holds the originals' quota** (`library.remote.cache_max`) and
//!   evicts them, least recently used first, never a pinned file (one the
//!   service is serving) nor a `.part` file (a write in progress belongs
//!   to its writer: the lesson of the thumbnail cache's race).
//! - **It moves the caches** of an older layout (`.helios/thumbs`,
//!   `.helios/originals`) into place once ([`migrate`]): file by file (a
//!   shard at a time when it can), so a move cut halfway resumes at the
//!   next start, and a file already in place wins.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use helios_cache::{Pin, Pins};

/// The thumbnails' folder in the library's caches.
pub const THUMBS: &str = "thumbs";
/// The folder, inside [`THUMBS`], of the thumbnails fetched from other
/// nodes.
pub const NODE_THUMBS: &str = "nodes";
/// The folder of the originals fetched from other nodes.
pub const ORIGINALS: &str = "originals";

/// The originals' limit until one is set: 20 GB
/// (`library.remote.cache_max`'s default).
pub const ORIGINALS_LIMIT: u64 = 20_000_000_000;

/// How long a file handed out by the service stays pinned after it was
/// served: a consumer in another process (the desktop) opens it within
/// that time, and each new serve renews it.
pub const SERVED_LEASE: Duration = Duration::from_mins(10);

/// The extension of a write in progress, which only its writer removes.
const PART: &str = "part";

/// The caches of one library.
pub struct Caches {
    root: PathBuf,
    originals_limit: AtomicU64,
    /// How long a served file stays pinned, in milliseconds.
    lease_ms: AtomicU64,
    pins: Pins<PathBuf>,
    /// Files served, each pinned until its instant.
    leases: Mutex<HashMap<PathBuf, Instant>>,
}

/// The owners of this process, by root.
fn owners() -> &'static Mutex<HashMap<PathBuf, Arc<Caches>>> {
    static OWNERS: OnceLock<Mutex<HashMap<PathBuf, Arc<Caches>>>> = OnceLock::new();
    OWNERS.get_or_init(Mutex::default)
}

impl Caches {
    /// The owner of the caches of the library whose catalogue is
    /// `vault_file`, the same for every caller of this process. The first
    /// call moves the caches of the older layout into place ([`migrate`]).
    pub fn of(vault_file: &Path) -> Arc<Self> {
        let file = std::path::absolute(vault_file).unwrap_or_else(|_| vault_file.to_path_buf());
        let root = helios_cache::library_cache_dir(&file);
        let (caches, new) = Self::owned(root);
        if new {
            let library = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let moved = migrate(library, caches.root());
            if moved.any() {
                log::info!(
                    target: "helios::node",
                    "caches moved to {}: {moved}",
                    caches.root().display()
                );
            }
        }
        caches
    }

    /// The owner of the caches in `root` (tests and tools), the same for
    /// every caller of this process. Nothing is moved.
    pub fn at(root: &Path) -> Arc<Self> {
        Self::owned(std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf())).0
    }

    /// The owner of `root`, and whether it was made now.
    fn owned(root: PathBuf) -> (Arc<Self>, bool) {
        let mut owners = owners().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(caches) = owners.get(&root) {
            return (caches.clone(), false);
        }
        let caches = Arc::new(Self {
            root: root.clone(),
            originals_limit: AtomicU64::new(ORIGINALS_LIMIT),
            lease_ms: AtomicU64::new(u64::try_from(SERVED_LEASE.as_millis()).unwrap_or(u64::MAX)),
            pins: Pins::new(),
            leases: Mutex::default(),
        });
        owners.insert(root, caches.clone());
        (caches, true)
    }

    /// The folder of the library's caches: `.cache/helios`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The thumbnails' folder (`helios_thumbs::ThumbCache`).
    pub fn thumbs(&self) -> PathBuf {
        self.root.join(THUMBS)
    }

    /// The folder of the thumbnails fetched from other nodes.
    pub fn node_thumbs(&self) -> PathBuf {
        self.thumbs().join(NODE_THUMBS)
    }

    /// The folder of the originals fetched from other nodes.
    pub fn originals(&self) -> PathBuf {
        self.root.join(ORIGINALS)
    }

    /// Makes folder `dir` of the caches, and tags the caches' folder as a
    /// cache (`CACHEDIR.TAG`) for backup tools and the image map, which
    /// skip it: a fetched original is never seen as a photo to import.
    ///
    /// # Errors
    /// The folder cannot be made.
    pub fn make(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tag = self.root.join("CACHEDIR.TAG");
        if !tag.exists() {
            let _ = std::fs::write(&tag, helios_cache::CACHEDIR_TAG);
        }
        Ok(())
    }

    /// The thumbnail fetched from another node for photo `photo` (hex).
    #[expect(
        clippy::disallowed_methods,
        reason = "photo access: a driver: the layer's cache owner names the node thumbnails' files"
    )]
    pub fn node_thumb(&self, photo: &str) -> PathBuf {
        crate::shared::remote_thumb(&self.node_thumbs(), photo)
    }

    /// The large thumbnail (1024 px) rendered by another node for photo
    /// `photo` (hex), beside the small ones fetched: `<photo>.1024.jpg`.
    pub fn node_thumb_large(&self, photo: &str) -> PathBuf {
        self.node_thumbs().join(format!("{photo}.1024.jpg"))
    }

    /// The cached original of photo `id` (hex), named as its original
    /// `name` (its extension kept, for the readers that go by it).
    pub fn original(&self, id: &str, name: &Path) -> PathBuf {
        match name.extension() {
            Some(ext) => self
                .originals()
                .join(format!("{id}.{}", ext.to_string_lossy())),
            None => self.originals().join(id),
        }
    }

    /// The originals' limit, in bytes.
    pub fn originals_limit(&self) -> u64 {
        self.originals_limit.load(Ordering::Relaxed)
    }

    /// Sets the originals' limit (`library.remote.cache_max`), at least
    /// one byte; the next fetch's eviction keeps to it.
    pub fn set_originals_limit(&self, bytes: u64) {
        self.originals_limit.store(bytes.max(1), Ordering::Relaxed);
    }

    /// Pins `file` until the guard drops: no eviction removes it.
    #[must_use = "the file is unpinned when the guard drops"]
    pub fn pin(&self, file: &Path) -> Pin<PathBuf> {
        self.pins.pin(file.to_path_buf())
    }

    /// Pins `file`, handed out by the service, for [`SERVED_LEASE`] from
    /// now: its reader may be another process, which holds no guard.
    pub fn served(&self, file: &Path) {
        let lease = Duration::from_millis(self.lease_ms.load(Ordering::Relaxed));
        self.leases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(file.to_path_buf(), Instant::now() + lease);
    }

    /// Sets how long a file served from now on stays pinned (tests and
    /// tools; [`SERVED_LEASE`] by default).
    pub fn set_served_lease(&self, lease: Duration) {
        self.lease_ms.store(
            u64::try_from(lease.as_millis()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }

    /// Whether `file` is pinned (a guard, or a lease still running).
    pub fn is_pinned(&self, file: &Path) -> bool {
        if self.pins.is_pinned(&file.to_path_buf()) {
            return true;
        }
        let mut leases = self.leases.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        leases.retain(|_, until| *until > now);
        leases.contains_key(file)
    }

    /// Removes the originals used least recently until they hold at most
    /// the limit, never a pinned file nor a write in progress (`.part`):
    /// what was removed, in bytes.
    pub fn evict_originals(&self) -> u64 {
        let Ok(dir) = std::fs::read_dir(self.originals()) else {
            return 0;
        };
        let limit = self.originals_limit();
        let mut files: Vec<(SystemTime, u64, PathBuf)> = dir
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                meta.is_file()
                    .then(|| (meta.modified().unwrap_or(UNIX_EPOCH), meta.len(), e.path()))
            })
            .collect();
        // Writes in progress count against the limit, but only their
        // writer removes them.
        let mut held: u64 = files.iter().map(|f| f.1).sum();
        files.retain(|(_, _, path)| !is_part(path));
        files.sort();
        let mut removed = 0;
        for (_, size, path) in files {
            if held <= limit {
                break;
            }
            if self.is_pinned(&path) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                held -= size;
                removed += size;
            }
        }
        removed
    }
}

/// Marks a cached file used now: the last the eviction takes.
pub fn touch(file: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(file) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Whether `path` is a write in progress (`*.part`).
fn is_part(path: &Path) -> bool {
    path.extension().is_some_and(|x| x == PART)
}

/// What a move of the older layout's caches did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Migrated {
    /// Files (or whole shards' files) moved into place.
    pub moved: usize,
    /// Files already in place (moved by another process, or written since):
    /// the old copy removed, the one in place kept.
    pub replaced: usize,
    /// Writes in progress (`.part`) left where they are, for their writer.
    pub parts: usize,
    /// Files that could not be moved, left for the next start.
    pub failed: usize,
}

impl Migrated {
    /// Whether it did or found anything.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

impl std::fmt::Display for Migrated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} moved, {} already in place, {} writes in progress left, {} failed",
            self.moved, self.replaced, self.parts, self.failed
        )
    }
}

/// Moves the caches of the older layout of the library in folder
/// `library` (`.helios/thumbs`, with `nodes/`, and `.helios/originals`)
/// into `root` (`.cache/helios`). Safe to run again and to cut halfway:
/// each file is renamed on its own (a whole shard when its place is
/// free), a file already in place wins, a write in progress (`.part`) is
/// left for its writer, and an empty old folder is removed. Across disks
/// a file is copied, then renamed into place, then removed.
pub fn migrate(library: &Path, root: &Path) -> Migrated {
    let mut done = Migrated::default();
    let old = library.join(helios_inspect::discovery::DIR);
    move_tree(&old.join(THUMBS), &root.join(THUMBS), &mut done);
    move_tree(&old.join(ORIGINALS), &root.join(ORIGINALS), &mut done);
    done
}

/// Where [`migrate`] put the file recorded at `path` under the older
/// layout (`<library>/.helios/thumbs/…` or `.helios/originals/…`):
/// the same file under the library's `.cache/helios`. `None` for a path
/// outside the older caches.
///
/// The paths recorded before the move (a published thumbnail's, in the
/// shared documents) still name the old place; their readers look here
/// when it is gone, so a node keeps serving what it moved.
pub fn moved(path: &Path) -> Option<PathBuf> {
    let old = path
        .ancestors()
        .find(|a| a.file_name() == Some(helios_inspect::discovery::DIR.as_ref()))?;
    let rest = path.strip_prefix(old).ok()?;
    let kind = rest.components().next()?.as_os_str();
    if kind != THUMBS && kind != ORIGINALS {
        return None;
    }
    let library = old.parent()?;
    let root = helios_cache::library_cache_dir(&library.join("library"));
    Some(root.join(rest))
}

/// Moves the files of `from` into `to`, recursively (see [`migrate`]).
fn move_tree(from: &Path, to: &Path, done: &mut Migrated) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(to) {
        log::warn!(target: "helios::node", "caches: {}: {e}", to.display());
        done.failed += 1;
        return;
    }
    for entry in entries.flatten() {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            // A whole folder in one rename when its place is free and it
            // holds no write in progress; else file by file.
            if !dst.exists() && !holds_part(&src) {
                match std::fs::rename(&src, &dst) {
                    Ok(()) => {
                        done.moved += count_files(&dst);
                        continue;
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(_) => {}
                }
            }
            move_tree(&src, &dst, done);
        } else if is_part(&src) {
            done.parts += 1;
        } else if dst.exists() {
            if std::fs::remove_file(&src).is_ok() {
                done.replaced += 1;
            }
        } else {
            move_file(&src, &dst, done);
        }
    }
    // Empty now (unless a write in progress stays): gone.
    let _ = std::fs::remove_dir(from);
}

/// Moves file `src` to `dst`: a rename, else (across disks) a copy then a
/// rename into place, then the old copy removed.
fn move_file(src: &Path, dst: &Path, done: &mut Migrated) {
    match std::fs::rename(src, dst) {
        Ok(()) => done.moved += 1,
        // Moved by another process meanwhile.
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => {
            // The copy's own write in progress: its writer (a later run of
            // this move) replaces it.
            let part = dst.with_extension(format!(
                "{}migrate.{PART}",
                dst.extension()
                    .map(|x| format!("{}.", x.to_string_lossy()))
                    .unwrap_or_default()
            ));
            let copied = std::fs::copy(src, &part)
                .and_then(|_| std::fs::rename(&part, dst))
                .and_then(|()| std::fs::remove_file(src));
            match copied {
                Ok(()) => done.moved += 1,
                Err(e) => {
                    let _ = std::fs::remove_file(&part);
                    log::warn!(target: "helios::node", "caches: cannot move {}: {e}", src.display());
                    done.failed += 1;
                }
            }
        }
    }
}

/// Whether folder `dir` holds a write in progress, at any depth.
fn holds_part(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                holds_part(&path)
            } else {
                is_part(&path)
            }
        })
}

/// How many files folder `dir` holds, at any depth.
fn count_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                count_files(&e.path())
            } else {
                1
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("helios-photo-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A library with the older layout's caches: two thumbnail shards, a
    /// node thumbnail, a node thumbnail being fetched, two originals and
    /// one being fetched.
    fn old_layout(library: &Path) {
        let old = library.join(".helios");
        write(&old.join("thumbs/CACHEDIR.TAG"), b"tag");
        write(&old.join("thumbs/ab/ab12.preview.256.jpg"), b"t1");
        write(&old.join("thumbs/ab/ab12.preview.1024.jpg"), b"t2");
        write(&old.join("thumbs/cd/cd34.preview.256.jpg"), b"t3");
        write(&old.join("thumbs/nodes/ef56.jpg"), b"n1");
        write(&old.join("thumbs/nodes/9999.part"), b"n2");
        write(&old.join("originals/ab12.cr3"), b"o1");
        write(&old.join("originals/cd34.nef"), b"o2");
        write(&old.join("originals/ef56.part"), b"o3");
        // What is not a cache stays.
        write(&old.join("library.node.log"), b"log");
    }

    #[test]
    fn the_move_puts_every_cache_in_place_and_leaves_writes_in_progress() {
        let library = folder("fresh");
        old_layout(&library);
        let root = library.join(".cache/helios");
        let done = migrate(&library, &root);
        assert_eq!(
            done,
            Migrated {
                moved: 7,
                replaced: 0,
                parts: 2,
                failed: 0
            }
        );
        assert_eq!(
            std::fs::read(root.join("thumbs/ab/ab12.preview.1024.jpg")).unwrap(),
            b"t2"
        );
        assert_eq!(
            std::fs::read(root.join("thumbs/nodes/ef56.jpg")).unwrap(),
            b"n1"
        );
        assert_eq!(
            std::fs::read(root.join("originals/cd34.nef")).unwrap(),
            b"o2"
        );
        let old = library.join(".helios");
        assert!(old.join("thumbs/nodes/9999.part").is_file());
        assert!(old.join("originals/ef56.part").is_file());
        assert!(!old.join("thumbs/ab").exists() && !old.join("thumbs/cd").exists());
        assert!(old.join("library.node.log").is_file());

        // Run again: nothing left to move, the writes in progress still
        // theirs.
        let again = migrate(&library, &root);
        assert_eq!((again.moved, again.replaced, again.parts), (0, 0, 2));
        // Their writers end: the folders go at the next run.
        std::fs::remove_file(old.join("thumbs/nodes/9999.part")).unwrap();
        std::fs::remove_file(old.join("originals/ef56.part")).unwrap();
        assert!(!migrate(&library, &root).any());
        assert!(!old.join("thumbs").exists() && !old.join("originals").exists());
        assert!(old.join("library.node.log").is_file());
    }

    #[test]
    fn a_move_cut_halfway_resumes_and_keeps_what_is_in_place() {
        let library = folder("half");
        old_layout(&library);
        let root = library.join(".cache/helios");
        // Cut halfway: one shard moved, one original moved, and a newer
        // thumbnail written in place since by a process on the new layout.
        let old = library.join(".helios");
        std::fs::create_dir_all(root.join("thumbs")).unwrap();
        std::fs::rename(old.join("thumbs/cd"), root.join("thumbs/cd")).unwrap();
        std::fs::create_dir_all(root.join("originals")).unwrap();
        std::fs::rename(
            old.join("originals/ab12.cr3"),
            root.join("originals/ab12.cr3"),
        )
        .unwrap();
        write(&root.join("thumbs/ab/ab12.preview.256.jpg"), b"newer");

        let done = migrate(&library, &root);
        assert_eq!(done.failed, 0);
        // The 256 px thumbnail was in place already; the rest moves.
        assert_eq!((done.moved, done.replaced, done.parts), (4, 1, 2));
        assert_eq!(
            std::fs::read(root.join("thumbs/ab/ab12.preview.256.jpg")).unwrap(),
            b"newer"
        );
        assert_eq!(
            std::fs::read(root.join("thumbs/ab/ab12.preview.1024.jpg")).unwrap(),
            b"t2"
        );
        assert_eq!(
            std::fs::read(root.join("thumbs/cd/cd34.preview.256.jpg")).unwrap(),
            b"t3"
        );
        assert_eq!(
            std::fs::read(root.join("originals/ab12.cr3")).unwrap(),
            b"o1"
        );
        assert_eq!(
            std::fs::read(root.join("originals/cd34.nef")).unwrap(),
            b"o2"
        );
    }

    #[test]
    fn a_library_without_caches_moves_nothing_and_makes_nothing() {
        let library = folder("none");
        let root = library.join(".cache/helios");
        assert!(!migrate(&library, &root).any());
        assert!(!root.exists(), "no cache folder made for nothing");
        // A `.helios` with no cache in it: untouched.
        write(&library.join(".helios/library.node.log"), b"log");
        assert!(!migrate(&library, &root).any());
        assert!(library.join(".helios/library.node.log").is_file());
    }

    #[test]
    fn the_owner_is_one_per_library_and_finds_the_new_place() {
        let library = folder("owner");
        old_layout(&library);
        let file = library.join("library.db");
        let caches = Caches::of(&file);
        assert!(Arc::ptr_eq(&caches, &Caches::of(&file)));
        assert_eq!(caches.root(), library.join(".cache/helios"));
        assert_eq!(
            caches.node_thumbs(),
            library.join(".cache/helios/thumbs/nodes")
        );
        assert!(
            caches.node_thumb("ef56").is_file(),
            "moved at the first call"
        );
        caches.make(&caches.originals()).unwrap();
        assert!(caches.root().join("CACHEDIR.TAG").is_file());
        assert_eq!(
            caches.original("ab12", Path::new("DCIM/a.CR3")),
            library.join(".cache/helios/originals/ab12.CR3")
        );
        caches.set_originals_limit(5);
        assert_eq!(Caches::at(caches.root()).originals_limit(), 5);
    }

    #[test]
    fn eviction_spares_pinned_files_and_writes_in_progress() {
        let root = folder("evict");
        let caches = Caches::at(&root);
        let dir = caches.originals();
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(1_000 + s);
        let put = |name: &str, age: u64| {
            let path = dir.join(name);
            write(&path, b"0123456789");
            std::fs::File::options()
                .append(true)
                .open(&path)
                .unwrap()
                .set_modified(at(age))
                .unwrap();
            path
        };
        // Oldest first: a write in progress, a pinned file, a served one,
        // then two plain ones.
        let part = put("aa.part", 0);
        let pinned = put("bb.cr3", 1);
        let served = put("cc.cr3", 2);
        let old = put("dd.cr3", 3);
        let new = put("ee.cr3", 4);
        caches.set_originals_limit(25);
        let pin = caches.pin(&pinned);
        caches.served(&served);
        // 50 bytes held, 25 allowed: the two plain ones would have to go,
        // the newest kept as long as the limit allows.
        let removed = caches.evict_originals();
        assert_eq!(removed, 20);
        assert!(part.is_file() && pinned.is_file() && served.is_file());
        assert!(!old.is_file() && !new.is_file());
        // Unpinned: the pinned file goes next.
        drop(pin);
        put("ff.cr3", 5);
        caches.set_originals_limit(30);
        assert_eq!(caches.evict_originals(), 10);
        assert!(!pinned.is_file() && part.is_file() && served.is_file());
    }
}
