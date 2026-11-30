//! Catalogue snapshots on the desktop, over the node's
//! (`helios_node_core::catalogue`, which every node runs, the headless
//! one included): the desktop keeps its settings and its jobs. They are
//! verified copies of the library's vault database (`helios_vault_sqlite::snapshot`), taken on a schedule
//! (`catalogue.snapshotEvery`, in hours, daily by default), before a
//! migration (the vault does it) and by hand (`library.catalogue.snapshot`),
//! kept next to the catalogue (`catalogue.snapshotsKept`, five by
//! default) and copied, verified, to the backup disks of the library's
//! strategy plugged in, under `Helios Backup/catalogue/<library>/`.
//!
//! Restoring one (`library.catalogue.restore`) asks the vault to replace
//! the catalogue at its next opening: Helios closes and starts again,
//! the current catalogue kept aside, the snapshot checked before and
//! after it is put in place.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use egui_pop::core::binding::SharedStore;
use egui_pop::model::ids::SettingId;
use helios_inspect::client::Client;
use helios_node_core::catalogue as node;
use helios_storage::strategy::{self, Strategy};
use helios_storage::{Volume, registry};
use helios_vault_sqlite::snapshot;
use serde::Serialize;

/// Hours between scheduled snapshots, at `settings/catalogue.snapshotEvery`.
pub const SETTING_EVERY: SettingId = SettingId::from_static(node::SETTING_EVERY);

/// Snapshots kept next to the catalogue and on each backup disk, at
/// `settings/catalogue.snapshotsKept`.
pub const SETTING_KEPT: SettingId = SettingId::from_static(node::SETTING_KEPT);

/// Snapshots kept per node on each backup support, at
/// `settings/catalogue.snapshotsKeptPerSupport`.
pub const SETTING_KEPT_PER_SUPPORT: SettingId =
    SettingId::from_static(node::SETTING_KEPT_PER_SUPPORT);

/// Snapshots kept per support by default.
pub const KEPT_PER_SUPPORT: usize = node::KEPT_PER_SUPPORT;

/// Hours between scheduled snapshots by default: daily.
pub const EVERY_HOURS: u64 = node::EVERY_HOURS;

/// Snapshots kept by default.
pub const KEPT: usize = node::KEPT;

/// Takes a snapshot now.
pub const SNAPSHOT_COMMAND: &str = node::SNAPSHOT_COMMAND;

/// Lists the snapshots, here and on the backup disks plugged in.
pub const LIST_COMMAND: &str = node::LIST_COMMAND;

/// Restores one (`file`), Helios starting again.
pub const RESTORE_COMMAND: &str = node::RESTORE_COMMAND;

fn setting(store: &SharedStore, id: SettingId) -> Option<u64> {
    store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&format!("settings/{id}"))
        .and_then(|e| e.value.as_i64())
        .and_then(|d| u64::try_from(d).ok())
}

/// Seconds between scheduled snapshots, from the settings' `store`.
pub fn every(store: &SharedStore) -> u64 {
    setting(store, SETTING_EVERY).unwrap_or(EVERY_HOURS).max(1) * 3600
}

/// Snapshots kept, from the settings' `store`.
pub fn kept(store: &SharedStore) -> usize {
    setting(store, SETTING_KEPT)
        .and_then(|k| usize::try_from(k).ok())
        .unwrap_or(KEPT)
        .max(1)
}

/// Snapshots kept on each backup support, from the settings' `store`.
pub fn kept_per_support(store: &SharedStore) -> usize {
    setting(store, SETTING_KEPT_PER_SUPPORT)
        .and_then(|k| usize::try_from(k).ok())
        .unwrap_or(KEPT_PER_SUPPORT)
        .max(1)
}

/// How many snapshots are kept: next to the catalogue, and on each
/// backup support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    pub beside: usize,
    pub per_support: usize,
}

impl From<usize> for Keep {
    /// The same count in both places.
    fn from(n: usize) -> Self {
        Self {
            beside: n,
            per_support: n,
        }
    }
}

/// Both retentions, from the settings' `store`.
pub fn keep(store: &SharedStore) -> Keep {
    Keep {
        beside: kept(store),
        per_support: kept_per_support(store),
    }
}

/// The catalogue's name on backup disks: its file's stem.
pub fn library_name(file: &Path) -> String {
    node::library_name(file)
}

/// One snapshot, where it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub file: PathBuf,
    /// When it was taken, in seconds since the epoch.
    pub taken: u64,
    pub reason: String,
    /// The schema version it was taken at.
    pub version: u32,
    pub bytes: u64,
    /// The backup disk holding it; `None`: next to the catalogue.
    pub disk: Option<String>,
}

fn listed(dir: &Path, disk: Option<&str>) -> Vec<Listed> {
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
        })
        .collect()
}

/// The snapshots of the catalogue at `file`: those next to it, then those
/// on the mounted `volumes` (any disk holding a `Helios Backup/catalogue/`
/// folder of this library), newest first in each place.
pub fn list(file: &Path, volumes: &[Volume]) -> Vec<Listed> {
    let mut out: Vec<Listed> = listed(&snapshot::dir(file), None)
        .into_iter()
        .rev()
        .collect();
    let name = library_name(file);
    for v in volumes {
        let Some(mount) = &v.mount else { continue };
        let mut on = listed(&strategy::catalogue_path(mount, &name), Some(&v.name));
        on.reverse();
        out.extend(on);
    }
    out
}

/// Copies the snapshot `taken` to every backup disk of the library's
/// strategy plugged in, verified, keeping `keep` there; the copies made,
/// and the errors met (one disk failing does not stop the others). The
/// strategy and the disks the library knows are read through its node
/// (`library.storage.get`).
pub fn copy_to_backups(
    node: &Client,
    mounted: &[Volume],
    file: &Path,
    taken: &Path,
    keep: usize,
) -> (Vec<PathBuf>, Vec<String>) {
    let stored = match node.request("library.storage.get", serde_json::json!({})) {
        Ok(stored) => stored,
        Err(e) => return (Vec::new(), vec![e.message]),
    };
    let Ok(Some(s)) = serde_json::from_value::<Option<Strategy>>(stored["strategy"].clone()) else {
        return (Vec::new(), Vec::new());
    };
    let known: Vec<Volume> = match serde_json::from_value(stored["volumes"].clone()) {
        Ok(v) => v,
        Err(e) => return (Vec::new(), vec![e.to_string()]),
    };
    let volumes = registry::merge(known, mounted);
    let (mut copies, mut errors) = (Vec::new(), Vec::new());
    for (v, folder) in strategy::catalogue_destinations(&s, &volumes, &library_name(file)) {
        match snapshot::copy_verified(taken, &folder, keep) {
            Ok(c) => copies.push(c),
            Err(e) => errors.push(format!("{}: {e}", v.name)),
        }
    }
    (copies, errors)
}

/// Takes a snapshot of the catalogue at `file` now (`reason`: `daily`,
/// `by-hand`), keeping `keep` next to it, and copies it to the backup
/// disks, keeping `keep.per_support` there ([`copy_to_backups`]); a
/// failing copy is logged, the snapshot stands.
pub fn take(
    node: &Client,
    mounted: &[Volume],
    file: &Path,
    reason: &str,
    keep: impl Into<Keep>,
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let keep = keep.into();
    let taken = node::take(file, reason, keep.beside)?;
    let (copies, errors) = copy_to_backups(node, mounted, file, &taken, keep.per_support);
    for e in errors {
        log::warn!("catalogue snapshot copy: {e}");
    }
    Ok((taken, copies))
}

/// The kind of a snapshot's job (and of its promise, in the Activity
/// focus).
pub const JOB_KIND: &str = node::JOB_KIND;

/// [`take`], reported as a job on `jobs` when given (kind [`JOB_KIND`],
/// finished with the snapshot's `folder`): the node's promise of it shows
/// in the Activity focus.
///
/// # Errors
/// As [`take`].
pub fn take_reported(
    jobs: Option<&helios_core::jobs::Jobs>,
    node: &Client,
    mounted: &[Volume],
    file: &Path,
    reason: &str,
    keep: Keep,
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let job = jobs.map(|jobs| {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        jobs.start(
            helios_core::jobs::Start::new(
                &format!("{JOB_KIND}-{n}"),
                "Snapshot the catalogue",
                JOB_KIND,
            )
            .not_cancellable(),
        )
    });
    let taken = take(node, mounted, file, reason, keep);
    if let Some(job) = job {
        match &taken {
            Ok((at, copies)) => job.finished_result(serde_json::json!({
                "folder": at.parent(),
                "path": at,
                "copies": copies,
            })),
            Err(e) => job.failed(e),
        }
    }
    taken
}

/// Takes a snapshot by hand ([`take`]) on a thread of its own: the copy
/// of the catalogue waits for any writer holding it, so the frame that
/// asked does not. Reported as a job on `jobs` when given
/// ([`take_reported`]). `done` hears the snapshot and its copies, or why
/// not.
///
/// # Errors
/// No thread to take it on.
pub fn take_by_hand(
    jobs: Option<helios_core::jobs::Jobs>,
    node: &std::sync::Arc<Client>,
    file: &Path,
    keep: impl Into<Keep>,
    done: impl FnOnce(Result<(PathBuf, Vec<PathBuf>), String>) + Send + 'static,
) -> Result<(), String> {
    let (node, file, keep) = (node.clone(), file.to_path_buf(), keep.into());
    std::thread::Builder::new()
        .name("catalogue-snapshot".into())
        .spawn(move || {
            let mounted = helios_storage::system().volumes();
            done(take_reported(
                jobs.as_ref(),
                &node,
                &mounted,
                &file,
                "by-hand",
                keep,
            ));
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The health check's view of the snapshots of the catalogue at `file`
/// (next to it and on the mounted `volumes`): each one there was verified
/// when it was written; the newest is read back again now, to say
/// whether it can be restored.
pub fn health(
    file: &Path,
    volumes: &[Volume],
    now: u64,
) -> helios_node_core::health::snapshots::Snapshots {
    let all = list(file, volumes);
    let newest = all.iter().max_by_key(|l| l.taken).map(|l| l.file.clone());
    let list = all
        .into_iter()
        .map(|l| helios_node_core::health::snapshots::Snapshot {
            restorable: newest.as_ref() != Some(&l.file) || snapshot::verify(&l.file).is_ok(),
            verified: Some(l.taken),
            taken: l.taken,
            file: l.file,
        })
        .collect();
    helios_node_core::health::snapshots::Snapshots {
        list,
        now,
        max_age_days: helios_node_core::health::snapshots::MAX_AGE_DAYS,
        damaged: node::damaged(file),
    }
}
