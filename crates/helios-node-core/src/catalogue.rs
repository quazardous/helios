//! Catalogue snapshots on every node, the headless one included
//! (`docs/design/network-backup.md`, "What a lost node loses"): a lone
//! node's safety net, and a point-in-time restore.
//!
//! - **Taken** here: a verified copy of the vault database
//!   (`helios_vault_sqlite::snapshot`), beside the catalogue, on a
//!   schedule ([`EVERY_HOURS`]), before a migration (the vault does it) or
//!   by hand ([`SNAPSHOT_COMMAND`]). The desktop keeps its settings and
//!   calls these functions.
//! - **A backup item.** A snapshot is placed like a photo, against the
//!   strategy's catalogue rule (`helios_storage::levels::catalogue_rule`:
//!   at least one protected copy, one more on a normal support worked
//!   toward), across the local disks and the reached nodes' supports
//!   (`helios_library::backup::plan_catalogue`). A copy on another node
//!   goes with the object transfer ([`crate::nodes::push`]) and is
//!   verified on receipt, its hash and then its database check; a copy on
//!   a local disk is written, synced and read back. Each lands at
//!   `Helios Backup/.catalogue/<library id>/<node>/<date>.helios`
//!   ([`remote_rel`]), and each support keeps the newest of a node
//!   ([`prune`]): [`KEPT_PER_SUPPORT`], or the receiving node's
//!   `catalogue.snapshotsKeptPerSupport`.
//! - **Restore** ([`RESTORE_COMMAND`]) brings a snapshot's library-wide
//!   data into this node's catalogue, its node-local data left as it is
//!   (`helios_vault::scope`): a peer's snapshot restores the library on a
//!   fresh node without taking that peer's identity, secrets or promises
//!   ([`restore`]). The health check offers it when the catalogue is
//!   missing or damaged, as a fix, never a popup.
//! - **A peer's snapshot** is listed and fetched over the object link
//!   (`objects.catalogue`, `objects.get` by place): only a paired node of
//!   the same library is served, and the bytes are checked on receipt,
//!   their hash and then the database ([`fetch`]). It is then restored
//!   library-wide only, like any other.
//! - **On a headless node** ([`Snapshots`]): the commands
//!   ([`specs`]) and the schedule ([`Snapshots::schedule`]), every
//!   `catalogue.snapshotEvery`, each run placed as above.
//! - **Gentle:** a scheduled run lowers its thread's priority
//!   ([`lower_priority`]); the copy is the vault's verified one, read once.
//!
//! Left: a snapshot taken at an older schema version is refused at
//! restore, with a message saying so; it is not migrated.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use helios_library::backup::{self, Network};
use helios_storage::strategy::{self, Strategy};
use helios_storage::{Volume, VolumeId, Volumes};
use helios_vault::{Store, Vault};
use helios_vault_sqlite::snapshot;
use serde::Serialize;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};

/// Hours between scheduled snapshots, at `settings/catalogue.snapshotEvery`.
pub const SETTING_EVERY: &str = "catalogue.snapshotEvery";

/// Snapshots kept next to the catalogue and on each support, at
/// `settings/catalogue.snapshotsKept`.
pub const SETTING_KEPT: &str = "catalogue.snapshotsKept";

/// Snapshots each support keeps per node, at
/// `settings/catalogue.snapshotsKeptPerSupport`.
pub const SETTING_KEPT_PER_SUPPORT: &str = "catalogue.snapshotsKeptPerSupport";

/// Snapshots each support keeps per node by default.
pub const KEPT_PER_SUPPORT: usize = 5;

/// Hours between scheduled snapshots by default: daily.
pub const EVERY_HOURS: u64 = 24;

/// Snapshots kept by default, beside the catalogue and per node on each
/// support.
pub const KEPT: usize = 5;

/// Takes a snapshot now.
pub const SNAPSHOT_COMMAND: &str = "library.catalogue.snapshot";

/// Lists the snapshots, here and on the supports plugged in.
pub const LIST_COMMAND: &str = "library.catalogue.snapshots";

/// Restores one (`snapshot`).
pub const RESTORE_COMMAND: &str = "library.catalogue.restore";

/// The kind of a snapshot's job (and of its promise, in the Activity
/// focus).
pub const JOB_KIND: &str = "snapshot";

/// The snapshots' folder under `Helios Backup/` on a support.
pub const FOLDER: &str = ".catalogue";

/// A pushed snapshot's extension.
pub const EXTENSION: &str = "helios";

/// Days from the civil date `y-m-d` to 1970-01-01 (H. Hinnant's
/// algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of `days` since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `taken` (seconds since the epoch) as a pushed snapshot's name stem,
/// in UTC: `20261130T094500Z`, sorting as it ages.
pub fn stamp(taken: u64) -> String {
    let secs = i64::try_from(taken).unwrap_or(i64::MAX);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// The time a [`stamp`] names; `None` for another name.
pub fn parse_stamp(name: &str) -> Option<u64> {
    let b = name.as_bytes();
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| name.get(r)?.parse::<u32>().ok();
    let (y, m, d) = (num(0..4)?, num(4..6)?, num(6..8)?);
    let (h, mi, s) = (num(9..11)?, num(11..13)?, num(13..15)?);
    let days = days_from_civil(i64::from(y), m, d);
    u64::try_from(days * 86_400 + i64::from(h * 3600 + mi * 60 + s)).ok()
}

/// A name as a path part: letters, digits, `-`, `_` and `.` kept, any
/// other character `-`, never empty nor a dot alone.
fn part(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if s.is_empty() || s.chars().all(|c| c == '.') {
        "unnamed".into()
    } else {
        s
    }
}

/// Where node `node`'s snapshot taken at `taken` goes on a support,
/// relative to its mount:
/// `Helios Backup/.catalogue/<library id>/<node>/<date>.helios`.
pub fn remote_rel(library_id: &str, node: &str, taken: u64) -> PathBuf {
    folder_rel(library_id, node).join(format!("{}.{EXTENSION}", stamp(taken)))
}

/// The folder of node `node`'s snapshots on a support, relative to its
/// mount.
pub fn folder_rel(library_id: &str, node: &str) -> PathBuf {
    Path::new(strategy::BACKUP_FOLDER)
        .join(FOLDER)
        .join(part(library_id))
        .join(part(node))
}

/// Whether `rel` (a path on a support) is a catalogue snapshot's place:
/// under `Helios Backup/.catalogue/`.
pub fn is_catalogue(rel: &Path) -> bool {
    let mut parts = rel.components();
    parts.next() == Some(Component::Normal(strategy::BACKUP_FOLDER.as_ref()))
        && parts.next() == Some(Component::Normal(FOLDER.as_ref()))
}

/// The pushed snapshots in `dir`, oldest first.
pub fn list_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u64, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == EXTENSION))
        .filter_map(|p| Some((parse_stamp(p.file_stem()?.to_str()?)?, p)))
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// Removes the oldest pushed snapshots in `dir` beyond `keep` (one at
/// least is kept): the ones removed.
///
/// # Errors
/// A file that cannot be removed.
pub fn prune(dir: &Path, keep: usize) -> Result<Vec<PathBuf>, String> {
    let all = list_in(dir);
    let excess = all.len().saturating_sub(keep.max(1));
    for old in &all[..excess] {
        std::fs::remove_file(old).map_err(|e| format!("{}: {e}", old.display()))?;
    }
    Ok(all[..excess].to_vec())
}

/// Checks a snapshot that just landed at `placed` (a put from another
/// node, its hash already checked): the database reads back whole, and
/// its folder keeps the newest `keep`. A snapshot that fails is
/// removed.
///
/// # Errors
/// The snapshot fails its check.
pub fn received(placed: &Path, keep: usize) -> Result<(), String> {
    if let Err(e) = snapshot::verify(placed) {
        let _ = std::fs::remove_file(placed);
        return Err(e);
    }
    if let Some(dir) = placed.parent()
        && let Err(e) = prune(dir, keep)
    {
        log::warn!(target: "helios::catalogue", "snapshot retention: {e}");
    }
    Ok(())
}

/// Lowers the calling thread's priority, for a scheduled snapshot: on
/// Linux its niceness (a thread's own) to the lowest. Its I/O follows:
/// with no I/O class set, Linux derives the thread's I/O priority from
/// its niceness, the lowest best-effort level here. The idle I/O class
/// would need a raw syscall (no safe wrapper), so it is not set.
/// Elsewhere, nothing.
pub fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        let tid = rustix::thread::gettid();
        if let Err(e) = rustix::process::setpriority_process(Some(tid), 19) {
            log::debug!(target: "helios::catalogue", "snapshot: nice: {e}");
        }
    }
}

/// Takes a snapshot of the catalogue at `file` now (`reason`: `daily`,
/// `by-hand`), beside it, keeping `keep` there.
///
/// # Errors
/// The copy or its check failed: no snapshot was named.
pub fn take(file: &Path, reason: &str, keep: usize) -> Result<PathBuf, String> {
    let options = helios_vault_sqlite::Options {
        keep_snapshots: keep.max(1),
        ..helios_vault_sqlite::Options::default()
    };
    snapshot::take_file(file, reason, &options)
}

/// Whether a scheduled snapshot of the catalogue at `file` is due, every
/// `every` seconds, at `now`.
pub fn due(file: &Path, every: u64, now: u64) -> bool {
    snapshot::due(file, every, now)
}

/// A copy of a snapshot made on a support.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sent {
    pub support: VolumeId,
    /// The known node holding the support; `None`: a disk of this machine.
    pub node: Option<String>,
    /// Its path on the support.
    pub path: PathBuf,
}

/// Copies `file` to `target` on a local disk, verified: written under a
/// part name, synced, read back, then named; its folder keeps `keep`.
fn copy_local(file: &Path, target: &Path, keep: usize) -> Result<(), String> {
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let dir = target.parent().ok_or("a copy needs a folder")?;
    std::fs::create_dir_all(dir).map_err(|e| at(dir, e))?;
    let partial = target.with_extension("partial");
    let written = (|| {
        std::fs::copy(file, &partial).map_err(|e| at(&partial, e))?;
        std::fs::File::open(&partial)
            .and_then(|f| f.sync_all())
            .map_err(|e| at(&partial, e))?;
        snapshot::verify(&partial)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    std::fs::rename(&partial, target).map_err(|e| at(target, e))?;
    prune(dir, keep).map(drop)
}

/// Where a snapshot may go: the local `volumes` plugged in, the
/// `strategy` whose catalogue rule picks among them, and `net`'s reached
/// supports.
#[derive(Clone, Copy)]
pub struct Destinations<'a> {
    pub volumes: &'a [Volume],
    pub strategy: &'a Strategy,
    pub net: &'a Network,
}

/// Places the snapshot `file` (taken at `taken`) as a backup item: the
/// strategy's catalogue rule against the [`Destinations`]
/// (`backup::plan_catalogue`), each copy pushed to its node
/// ([`crate::nodes::push`], verified on receipt) or written to a local
/// disk, under [`remote_rel`] for this node, named `node`. The copies
/// made, and the errors met: one support failing does not stop the
/// others.
pub fn place<S: Store>(
    vault: &Vault<S>,
    file: &Path,
    taken: u64,
    to: Destinations<'_>,
    node: &str,
    keep: usize,
) -> (Vec<Sent>, Vec<String>) {
    let Destinations {
        volumes,
        strategy,
        net,
    } = to;
    let (mut sent, mut errors) = (Vec::new(), Vec::new());
    let library = match crate::shared::library_id(vault) {
        Ok(id) => id,
        Err(e) => return (sent, vec![e]),
    };
    let hash = match helios_library::import::hash_file(file) {
        Ok(h) => h,
        Err(e) => return (sent, vec![e]),
    };
    let size = std::fs::metadata(file).map_or(0, |m| m.len());
    let used = match strategy::usage(vault) {
        Ok(u) => u,
        Err(e) => return (sent, vec![e]),
    };
    let plan = backup::plan_catalogue(strategy, volumes, &used, net, hash, size);
    let rel = remote_rel(&library, node, taken);
    for (support, _) in plan.minimum.iter().chain(&plan.target) {
        if let Some(remote) = plan.nodes.get(support) {
            match crate::nodes::push(vault, remote, support.as_str(), &rel, file) {
                Ok(copy) => sent.push(Sent {
                    support: support.clone(),
                    node: Some(remote.clone()),
                    path: copy.path,
                }),
                Err(e) => errors.push(format!("{remote}: {e}")),
            }
            continue;
        }
        let Some(mount) = volumes
            .iter()
            .find(|v| &v.id == support)
            .and_then(|v| v.mount.clone())
        else {
            continue;
        };
        match copy_local(file, &mount.join(&rel), keep) {
            Ok(()) => sent.push(Sent {
                support: support.clone(),
                node: None,
                path: rel.clone(),
            }),
            Err(e) => errors.push(format!("{}: {e}", support.as_str())),
        }
    }
    (sent, errors)
}

/// One snapshot, where it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub file: PathBuf,
    /// When it was taken, in seconds since the epoch.
    pub taken: u64,
    pub reason: String,
    /// The schema version it was taken at; 0: not said by its name.
    pub version: u32,
    pub bytes: u64,
    /// The support holding it; `None`: next to the catalogue.
    pub disk: Option<String>,
    /// The node that took it, for one on a support.
    pub node: Option<String>,
    /// The known node holding it, for a peer's ([`peers`]): `file` is
    /// then its path on that node's `support`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// The support holding it on that peer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support: Option<String>,
}

fn listed_beside(dir: &Path, disk: Option<&str>) -> Vec<Listed> {
    snapshot::list_in(dir)
        .iter()
        .filter_map(|f| snapshot::info(f))
        .map(|i| Listed {
            file: i.file,
            taken: i.taken,
            reason: i.reason,
            version: i.version,
            bytes: i.bytes,
            disk: disk.map(String::from),
            node: None,
            peer: None,
            support: None,
        })
        .collect()
}

/// The catalogue's name in the older layout on backup disks
/// (`Helios Backup/catalogue/<name>/`): its file's stem.
pub fn library_name(file: &Path) -> String {
    file.file_stem()
        .map_or_else(|| "library".into(), |s| s.to_string_lossy().into_owned())
}

/// The snapshots of the catalogue at `file` (library `library_id`):
/// those next to it, then on each mounted volume those of every node
/// (`Helios Backup/.catalogue/<library id>/<node>/`) and those of the
/// older layout (`Helios Backup/catalogue/<name>/`); newest first in
/// each place.
pub fn list(file: &Path, library_id: &str, volumes: &[Volume]) -> Vec<Listed> {
    let mut out: Vec<Listed> = listed_beside(&snapshot::dir(file), None);
    out.reverse();
    let name = library_name(file);
    for v in volumes {
        let Some(mount) = &v.mount else { continue };
        let mut on = listed_beside(&strategy::catalogue_path(mount, &name), Some(&v.name));
        let root = mount
            .join(strategy::BACKUP_FOLDER)
            .join(FOLDER)
            .join(part(library_id));
        let mut nodes: Vec<PathBuf> = std::fs::read_dir(&root)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        nodes.sort();
        for dir in nodes {
            let node = dir.file_name().map(|n| n.to_string_lossy().into_owned());
            for f in list_in(&dir) {
                let Some(taken) = f
                    .file_stem()
                    .and_then(|s| parse_stamp(&s.to_string_lossy()))
                else {
                    continue;
                };
                on.push(Listed {
                    bytes: std::fs::metadata(&f).map_or(0, |m| m.len()),
                    file: f,
                    taken,
                    reason: String::new(),
                    version: 0,
                    disk: Some(v.name.clone()),
                    node: node.clone(),
                    peer: None,
                    support: None,
                });
            }
        }
        on.sort_by_key(|l| std::cmp::Reverse(l.taken));
        out.extend(on);
    }
    out
}

/// Restores the snapshot `from` into the catalogue at `file` (closed: a
/// node applies it before opening its vault): its library-wide data
/// replaces the catalogue's, its node-local data is not brought over
/// (`helios_vault_sqlite::snapshot::restore_library`). A snapshot of
/// another node restores the library here without that node's identity,
/// secrets, settings or promises.
///
/// # Errors
/// The snapshot fails its check or is at another schema version, or the
/// catalogue's.
pub fn restore(file: &Path, from: &Path, now: u64) -> Result<snapshot::Merged, String> {
    snapshot::restore_library(file, from, now)
}

/// The file naming the snapshot to restore, library-wide, at the next
/// opening of the catalogue at `file`.
pub fn pending_file(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".restore-library");
    file.with_file_name(name)
}

/// Asks for `snapshot` to be restored into the catalogue at `file` the
/// next time it is opened ([`apply_pending`]); the snapshot is verified
/// now, so a broken one is refused at once.
///
/// # Errors
/// The snapshot fails its check, or the request cannot be written.
pub fn request_restore(file: &Path, snapshot: &Path) -> Result<(), String> {
    snapshot::verify(snapshot)?;
    let marker = pending_file(file);
    std::fs::write(&marker, snapshot.to_string_lossy().as_bytes())
        .map_err(|e| format!("{}: {e}", marker.display()))
}

/// Applies the restore asked for at `file` ([`request_restore`]), before
/// the catalogue is opened. The request is dropped either way, so a
/// failing one does not come back at every start.
///
/// # Errors
/// As [`restore`].
pub fn apply_pending(file: &Path, now: u64) -> Result<Option<snapshot::Merged>, String> {
    let marker = pending_file(file);
    let Ok(from) = std::fs::read_to_string(&marker) else {
        return Ok(None);
    };
    let _ = std::fs::remove_file(&marker);
    let from = PathBuf::from(from.trim_end());
    if from.as_os_str().is_empty() {
        return Ok(None);
    }
    restore(file, &from, now).map(Some)
}

/// Why the catalogue at `file` cannot be used as it is: missing, not a
/// database, truncated, or not a Helios catalogue; `None` when it opens.
/// Cheap (its header and schema version, no full read): the health check
/// asks it each time. See [`snapshot::damaged`].
pub fn damaged(file: &Path) -> Option<String> {
    snapshot::damaged(file)
}

/// The health check's view of the snapshots of the catalogue at `file`
/// (next to it and on the mounted `volumes`, every node's): each one
/// there was verified when it was written; the newest is read back again
/// now, to say whether it can be restored. The catalogue itself is
/// checked too ([`damaged`]): the health check then offers a restore.
pub fn health(
    file: &Path,
    library_id: &str,
    volumes: &[Volume],
    now: u64,
) -> crate::health::snapshots::Snapshots {
    let all = list(file, library_id, volumes);
    let newest = all.iter().max_by_key(|l| l.taken).map(|l| l.file.clone());
    let list = all
        .into_iter()
        .map(|l| crate::health::snapshots::Snapshot {
            restorable: newest.as_ref() != Some(&l.file) || snapshot::verify(&l.file).is_ok(),
            verified: Some(l.taken),
            taken: l.taken,
            file: l.file,
        })
        .collect();
    crate::health::snapshots::Snapshots {
        list,
        now,
        max_age_days: crate::health::snapshots::MAX_AGE_DAYS,
        damaged: damaged(file),
    }
}

/// Whether `rel` (a path on a support) is a snapshot of library
/// `library_id`: `Helios Backup/.catalogue/<library id>/<node>/<stamp>.helios`,
/// every part a plain name. What a peer may be served, nothing else.
pub fn is_snapshot_of(rel: &Path, library_id: &str) -> bool {
    let parts: Vec<Component<'_>> = rel.components().collect();
    let [
        Component::Normal(backup),
        Component::Normal(folder),
        Component::Normal(library),
        Component::Normal(_node),
        Component::Normal(name),
    ] = parts.as_slice()
    else {
        return false;
    };
    let name = Path::new(name);
    *backup == std::ffi::OsStr::new(strategy::BACKUP_FOLDER)
        && *folder == std::ffi::OsStr::new(FOLDER)
        && *library == std::ffi::OsStr::new(&part(library_id))
        && name.extension().is_some_and(|e| e == EXTENSION)
        && name
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(parse_stamp)
            .is_some()
}

/// A snapshot a node holds on one of its supports, as it tells a peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Held {
    pub support: String,
    /// The node that took it (its folder's name).
    pub node: String,
    /// Its path on the support.
    pub path: PathBuf,
    pub taken: u64,
    pub bytes: u64,
}

/// The snapshots of library `library_id` on the plugged-in `volumes`:
/// every node's, newest first.
pub fn held(volumes: &[Volume], library_id: &str) -> Vec<Held> {
    let mut out = Vec::new();
    for v in volumes {
        let Some(mount) = &v.mount else { continue };
        let root = Path::new(strategy::BACKUP_FOLDER)
            .join(FOLDER)
            .join(part(library_id));
        let Ok(nodes) = std::fs::read_dir(mount.join(&root)) else {
            continue;
        };
        for dir in nodes.flatten().map(|e| e.path()) {
            let Some(node) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            for f in list_in(&dir) {
                let Some(name) = f.file_name() else { continue };
                let Some(taken) = f
                    .file_stem()
                    .and_then(|s| parse_stamp(&s.to_string_lossy()))
                else {
                    continue;
                };
                out.push(Held {
                    support: v.id.as_str().to_string(),
                    node: node.clone(),
                    path: root.join(&node).join(name),
                    taken,
                    bytes: std::fs::metadata(&f).map_or(0, |m| m.len()),
                });
            }
        }
    }
    out.sort_by_key(|h| std::cmp::Reverse(h.taken));
    out
}

/// The snapshots the known, paired nodes hold for this library, asked
/// over their object links (`objects.catalogue`); a node that cannot be
/// reached or refuses is skipped, its reason in the second list.
pub fn peers<S: Store>(vault: &Vault<S>) -> (Vec<Listed>, Vec<String>) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let library = match crate::shared::library_id(vault) {
        Ok(id) => id,
        Err(e) => return (out, vec![e]),
    };
    let known = match vault.known_nodes() {
        Ok(k) => k,
        Err(e) => return (out, vec![e]),
    };
    for (remote, _) in known {
        let listed = crate::nodes::object_link(vault, &remote).and_then(|(link, token)| {
            crate::objects::catalogue(&link, &token, &library).map_err(|e| {
                crate::nodes::object_link_failed(&remote, &e);
                e.to_string()
            })
        });
        let answer = match listed {
            Ok(a) => a,
            Err(e) => {
                errors.push(format!("{remote}: {e}"));
                continue;
            }
        };
        let held: Vec<Held> =
            serde_json::from_value(answer["snapshots"].clone()).unwrap_or_default();
        out.extend(held.into_iter().map(|h| Listed {
            file: h.path,
            taken: h.taken,
            reason: String::new(),
            version: 0,
            bytes: h.bytes,
            disk: None,
            node: Some(h.node),
            peer: Some(remote.clone()),
            support: Some(h.support),
        }));
    }
    (out, errors)
}

/// Fetches the snapshot at `path` on known node `remote`'s `support`
/// into the folder `into`, over the object link: only a paired node of
/// the same library serves it. Verified on receipt: the bytes hash to
/// what the node announced, then the database reads back whole; a copy
/// that fails is removed. Where it landed.
///
/// # Errors
/// The node cannot be reached or refused, or the copy fails its checks.
pub fn fetch<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    support: &str,
    path: &Path,
    into: &Path,
) -> Result<PathBuf, String> {
    let library = crate::shared::library_id(vault)?;
    let name = path
        .file_name()
        .ok_or_else(|| format!("{}: no file name", path.display()))?;
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let target = into.join(format!("{}-{}", part(remote), name.to_string_lossy()));
    let partial = target.with_extension("partial");
    let (link, token) = crate::nodes::object_link(vault, remote)?;
    let fetched = (|| {
        let mut to =
            std::fs::File::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
        let hash = crate::objects::get_catalogue(
            &link,
            &token,
            &library,
            support,
            &path.to_string_lossy(),
            &mut to,
        )
        .map_err(|e| {
            crate::nodes::object_link_failed(remote, &e);
            format!("{remote}: {e}")
        })?;
        to.sync_all().map_err(|e| e.to_string())?;
        drop(to);
        if helios_library::import::hash_file(&partial)? != hash {
            return Err(format!(
                "{remote}: the snapshot received does not hash to what was announced"
            ));
        }
        snapshot::verify(&partial)
    })();
    if let Err(e) = fetched {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    std::fs::rename(&partial, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(target)
}

/// The snapshot commands, as a node serves them: the desktop's ids and
/// params.
pub fn specs() -> Vec<CommandSpec> {
    let text = |about: &str| json!({ "type": "string", "description": about });
    vec![
        CommandSpec::new(
            SNAPSHOT_COMMAND,
            "Snapshot the catalogue now: a verified copy next to it, then placed on the backup supports",
            "Library",
        )
        .needs(Need::Vault),
        CommandSpec::new(
            LIST_COMMAND,
            "The catalogue's snapshots: next to it, on the supports plugged in and on the paired nodes, newest first",
            "Library",
        )
        .needs(Need::Vault)
        .read_only(),
        CommandSpec::new(
            RESTORE_COMMAND,
            "Restore the catalogue's library-wide data from a snapshot, at the node's next start; its node-local data stays",
            "Library",
        )
        .params(object(&[
            ("file", text("the snapshot, as listed"), false),
            ("snapshot", text("the same, as the health check's fix names it"), false),
            ("node", text("the paired node holding it, for a peer's"), false),
            ("support", text("the support holding it on that node"), false),
        ]))
        .needs(Need::Vault),
    ]
}

/// Whether `id` is a snapshot command.
pub fn handles(id: &str) -> bool {
    [SNAPSHOT_COMMAND, LIST_COMMAND, RESTORE_COMMAND].contains(&id)
}

/// How a headless node takes its snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terms {
    /// Between scheduled snapshots (`catalogue.snapshotEvery`); `None`:
    /// by hand only.
    pub every: Option<Duration>,
    /// Kept next to the catalogue (`catalogue.snapshotsKept`).
    pub kept: usize,
    /// Kept per node on each support (`catalogue.snapshotsKeptPerSupport`).
    pub kept_per_support: usize,
}

impl Default for Terms {
    fn default() -> Self {
        Self {
            every: Some(Duration::from_secs(EVERY_HOURS * 3600)),
            kept: KEPT,
            kept_per_support: KEPT_PER_SUPPORT,
        }
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Counts a snapshot run while it lasts.
struct Running<'a>(&'a AtomicUsize);

impl<'a> Running<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A node's catalogue snapshots: its commands ([`Snapshots::run`]) and
/// its schedule ([`Snapshots::schedule`]). One run at a time.
pub struct Snapshots<S: Store> {
    vault: Arc<Vault<S>>,
    file: PathBuf,
    volumes: Arc<dyn Volumes>,
    terms: Terms,
    running: AtomicUsize,
    one: Mutex<()>,
}

impl<S: Store + Send + 'static> Snapshots<S> {
    /// The snapshots of the catalogue at `file`, held by `vault`, placed
    /// on the machine's `volumes` and the reached nodes' supports.
    pub fn new(
        vault: Arc<Vault<S>>,
        file: &Path,
        volumes: Arc<dyn Volumes>,
        terms: Terms,
    ) -> Arc<Self> {
        Arc::new(Self {
            vault,
            file: file.to_path_buf(),
            volumes,
            terms,
            running: AtomicUsize::new(0),
            one: Mutex::new(()),
        })
    }

    /// Whether a snapshot is being taken or placed now: busy work, for
    /// the node's busy flag.
    pub fn busy(&self) -> bool {
        self.running.load(Ordering::SeqCst) > 0
    }

    /// The terms it runs on.
    pub fn terms(&self) -> &Terms {
        &self.terms
    }

    /// Takes a snapshot now (`reason`: `daily`, `by-hand`) and places it
    /// ([`place`]) when the library has a strategy: the snapshot, its
    /// copies and the errors met placing it.
    ///
    /// # Errors
    /// The snapshot could not be taken.
    pub fn take_now(&self, reason: &str) -> Result<Value, String> {
        let _one = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        let _running = Running::new(&self.running);
        let taken = take(&self.file, reason, self.terms.kept)?;
        let now = now_s();
        let (sent, errors) = self.place(&taken, now);
        for e in &errors {
            log::warn!(target: "helios::catalogue", "snapshot copy: {e}");
        }
        Ok(json!({
            "path": taken,
            "folder": taken.parent(),
            "copies": sent,
            "errors": errors,
        }))
    }

    fn place(&self, taken: &Path, now: u64) -> (Vec<Sent>, Vec<String>) {
        let vault = &*self.vault;
        let placed = (|| {
            let Some(strategy) = strategy::load(vault, &strategy::Scope::Library)? else {
                return Ok((Vec::new(), Vec::new()));
            };
            let volumes = helios_storage::registry::merged(vault, &self.volumes.volumes())?;
            let used = strategy::usage(vault)?;
            let own = crate::nodes::identity(vault)?["vault_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let net = backup::network(
                vault,
                &volumes,
                &strategy,
                &used,
                &own,
                backup::OFFLINE_COPY_MAX_AGE_DAYS,
            )?;
            Ok::<_, String>(place(
                vault,
                taken,
                now,
                Destinations {
                    volumes: &volumes,
                    strategy: &strategy,
                    net: &net,
                },
                &own,
                self.terms.kept_per_support,
            ))
        })();
        placed.unwrap_or_else(|e| (Vec::new(), vec![e]))
    }

    /// Every snapshot: next to the catalogue, on the supports plugged in,
    /// then the paired nodes' ([`peers`]).
    pub fn list(&self) -> Result<Value, String> {
        let library = crate::shared::library_id(&*self.vault)?;
        let mut all = list(&self.file, &library, &self.volumes.volumes());
        let (theirs, errors) = peers(&*self.vault);
        all.extend(theirs);
        Ok(json!({ "snapshots": all, "errors": errors }))
    }

    /// Asks for a restore at the next start ([`request_restore`]): of a
    /// snapshot here (`file`), or of a peer's (`node`, `support`, `file`),
    /// fetched first ([`fetch`]) beside this node's snapshots.
    ///
    /// # Errors
    /// No snapshot named, or it cannot be fetched or fails its check.
    pub fn restore(&self, params: &Value) -> Result<Value, String> {
        let named = params["file"]
            .as_str()
            .or_else(|| params["snapshot"].as_str())
            .ok_or("`file` is missing: the snapshot to restore, as listed")?;
        let from = match params["node"].as_str() {
            Some(remote) => {
                let support = params["support"]
                    .as_str()
                    .ok_or("`support` is missing: where the node holds it")?;
                let _running = Running::new(&self.running);
                fetch(
                    &*self.vault,
                    remote,
                    support,
                    Path::new(named),
                    &snapshot::dir(&self.file).join("from-peers"),
                )?
            }
            None => PathBuf::from(named),
        };
        request_restore(&self.file, &from)?;
        Ok(json!({
            "requested": true,
            "snapshot": from,
            "applied": "at the node's next start, library-wide only",
        }))
    }

    /// Answers snapshot command `id` ([`handles`]).
    ///
    /// # Errors
    /// The command's.
    pub fn run(&self, id: &str, params: &Value) -> Result<Value, String> {
        match id {
            SNAPSHOT_COMMAND => self.take_now("by-hand"),
            LIST_COMMAND => self.list(),
            RESTORE_COMMAND => self.restore(params),
            other => Err(format!("no snapshot command `{other}`")),
        }
    }

    /// Takes the scheduled snapshots on a thread of their own, at low
    /// priority ([`lower_priority`]): one whenever the newest next to the
    /// catalogue is older than `every`, looked at every `every` (a minute
    /// at most), until `stop`. None when the terms take none.
    pub fn schedule(
        self: &Arc<Self>,
        stop: Arc<AtomicBool>,
    ) -> Option<std::thread::JoinHandle<()>> {
        let every = self.terms.every?;
        let me = Arc::downgrade(self);
        let look = every.min(Duration::from_mins(1));
        std::thread::Builder::new()
            .name("helios-catalogue-snapshots".into())
            .spawn(move || {
                lower_priority();
                while !stop.load(Ordering::SeqCst) {
                    let Some(me) = me.upgrade() else { return };
                    if due(&me.file, every.as_secs().max(1), now_s())
                        && let Err(e) = me.take_now("daily")
                    {
                        log::warn!(target: "helios::catalogue", "scheduled snapshot: {e}");
                    }
                    drop(me);
                    let until = std::time::Instant::now() + look;
                    while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .map_err(|e| log::warn!(target: "helios::catalogue", "no snapshot thread: {e}"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_reads_back_and_sorts_as_it_ages() {
        for t in [0, 86_399, 1_780_000_000, 4_102_444_800] {
            assert_eq!(parse_stamp(&stamp(t)), Some(t));
        }
        assert_eq!(stamp(1_764_495_900), "20251130T094500Z");
        assert!(stamp(1_000) < stamp(100_000));
        assert_eq!(parse_stamp("notastamp"), None);
    }

    #[test]
    fn a_snapshot_goes_under_the_catalogue_folder_by_library_and_node() {
        let rel = remote_rel("lib 1", "nas/2", 0);
        assert_eq!(
            rel,
            Path::new("Helios Backup/.catalogue/lib-1/nas-2/19700101T000000Z.helios")
        );
        assert!(is_catalogue(&rel));
        assert!(!is_catalogue(Path::new("Helios Backup/2026/a.nef")));
    }
}
