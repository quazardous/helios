//! The Library trash: deleting a photo (`docs/library.md`, "Trash";
//! `docs/design/network-backup.md`, section 5, "Deleting a photo").
//!
//! Deleting a photo is not removing a copy: it removes the photo from the
//! whole system, every copy on every node. But the delete is **logical**
//! (owner, 2026-12-02):
//!
//! - **Trashed.** [`trash()`] takes the photo out of the Library and lists
//!   it in the trash ([`TRASHED`], with when and its size). No file is
//!   touched, every copy stays, and no copy quorum is asked: the user
//!   deletes the photo, not a copy. [`restore`] puts it back.
//! - **A quota.** The trash keeps what it holds while there is room:
//!   [`QUOTA_SETTING`], 20 GB by default ([`DEFAULT_QUOTA_GB`]). Past it,
//!   [`enforce_quota`] purges the oldest trashed photos first.
//! - **Purged.** [`purge`] deletes this node's files of the photo (to the
//!   system trash where there is one, else for good, journaled as a trash
//!   job, [`crate::trash`]) and records the photo [`PURGED`]: a library
//!   document every node receives (`helios_node_core::shared`, kind
//!   `purged`), on which each deletes its own copies ([`purge_local`]),
//!   at once when reached, else when it next connects.
//! - **Other purges.** [`empty`] (Empty Trash) purges all; [`make_room`]
//!   purges the oldest first when Helios needs space, before any surplus
//!   copy of a live photo is freed.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;

use helios_vault::{Changes, ImageId, Presence, Store, Vault};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::trash::{self, Bin, File, Job, Outcome};

/// The library documents' namespace of the trashed photos, by hex id.
pub const TRASHED: &str = "trashed";

/// The library documents' namespace of the purged photos, by hex id
/// (`{at, by}`): replicated, so every node deletes its copies.
pub const PURGED: &str = "purged";

/// The setting holding the trash's quota, in GB.
pub const QUOTA_SETTING: &str = "library.trash.quota_gb";

/// The trash's quota by default, in GB.
pub const DEFAULT_QUOTA_GB: f64 = 20.0;

/// A photo in the trash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    /// The photo (hex id).
    pub image: String,
    /// When it was trashed (seconds since the epoch).
    pub at: u64,
    pub by: String,
    /// Its size in bytes, as the quota counts it.
    pub size: u64,
}

/// What a purge did.
#[derive(Clone, Debug, Default)]
pub struct Purged {
    /// The photos purged.
    pub images: Vec<ImageId>,
    /// The journal of this node's files, when it held some.
    pub job: Option<Job>,
    /// Bytes the trash no longer holds.
    pub bytes: u64,
}

/// Sends a file to `0`, else (no system trash, or it failed) deletes it
/// for good: a purge never leaves the file because the bin refused it.
pub struct PurgeBin<'a>(pub &'a dyn Bin);

impl Bin for PurgeBin<'_> {
    fn put(&self, path: &Path) -> Result<(), String> {
        self.0.put(path).or_else(|first| {
            std::fs::remove_file(path).map_err(|e| format!("{first}; then {}: {e}", path.display()))
        })
    }
}

/// Deletes a file for good, with no system trash: a purge made to free
/// space, where a system trash on the same disk would free nothing (the
/// photo went through the Library trash already).
pub struct ForGood;

impl Bin for ForGood {
    fn put(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Puts `images` in the trash, out of the Library: no file touched.
/// Photos already there keep their time.
///
/// # Errors
/// An unknown photo, or the vault's.
pub fn trash<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    by: &str,
    now: u64,
) -> Result<Changes, String> {
    for id in images {
        if vault.library_document(TRASHED, &id.hex())?.is_some() {
            continue;
        }
        let size = vault
            .image(id)?
            .ok_or_else(|| format!("no photo {}", id.hex()))?
            .size;
        let entry = Trashed {
            image: id.hex(),
            at: now,
            by: by.into(),
            size,
        };
        let doc = serde_json::to_value(&entry).map_err(|e| e.to_string())?;
        vault.set_library_document(TRASHED, &id.hex(), Some(&doc))?;
    }
    vault.set_in_library(images, false, by, now)
}

/// Takes `images` out of the trash, back in the Library.
///
/// # Errors
/// A photo not in the trash, or the vault's.
pub fn restore<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    by: &str,
    now: u64,
) -> Result<Changes, String> {
    for id in images {
        if vault.library_document(TRASHED, &id.hex())?.is_none() {
            return Err(format!("{} is not in the trash", id.hex()));
        }
    }
    for id in images {
        vault.set_library_document(TRASHED, &id.hex(), None)?;
    }
    vault.set_in_library(images, true, by, now)
}

/// The photos in the trash, the oldest first.
///
/// # Errors
/// The vault's.
pub fn list<S: Store>(vault: &Vault<S>) -> Result<Vec<Trashed>, String> {
    let mut all: Vec<Trashed> = vault
        .library_documents(TRASHED)?
        .into_iter()
        .filter_map(|(_, d)| serde_json::from_value(d).ok())
        .collect();
    all.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.image.cmp(&b.image)));
    Ok(all)
}

/// Whether `id` was purged (here or on another node).
///
/// # Errors
/// The vault's.
pub fn is_purged<S: Store>(vault: &Vault<S>, id: &ImageId) -> Result<bool, String> {
    Ok(vault.library_document(PURGED, &id.hex())?.is_some())
}

/// Purges `images`: this node's files deleted ([`purge_local`]), the
/// photos out of the trash and recorded purged, for every node to follow.
///
/// # Errors
/// The vault's.
pub fn purge<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    bin: &dyn Bin,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let sizes: BTreeMap<String, u64> = list(vault)?
        .into_iter()
        .map(|t| (t.image, t.size))
        .collect();
    let mut purged = purge_local(vault, images, bin, by, now)?;
    for id in images {
        purged.bytes += sizes.get(&id.hex()).copied().unwrap_or(0);
        vault.set_library_document(TRASHED, &id.hex(), None)?;
        vault.set_library_document(PURGED, &id.hex(), Some(&json!({ "at": now, "by": by })))?;
    }
    Ok(purged)
}

/// Deletes this node's files of `images` (a purge here, or one another
/// node recorded): every location not on another node, through `bin`
/// (else for good), journaled as a trash job; the photos leave the
/// Library. A volume not plugged in keeps its file, recorded refused:
/// the purge stays recorded, so it is deleted when found again.
///
/// # Errors
/// The vault's.
pub fn purge_local<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    bin: &dyn Bin,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let mut files = Vec::new();
    for id in images {
        for l in vault.locations(id)? {
            if l.presence == Presence::Missing
                || l.path.to_string_lossy().starts_with("helios-node:")
            {
                continue;
            }
            let offline = l.presence == Presence::Offline;
            files.push(File {
                image: id.hex(),
                path: l.path.clone(),
                volume: l.volume.as_ref().map(|v| v.as_str().to_string()),
                outcome: if offline {
                    Outcome::Refused
                } else {
                    Outcome::Pending
                },
                reason: offline.then(|| "its volume is not plugged in".to_string()),
                overridable: false,
                anyway: false,
            });
        }
    }
    let mut out = Purged {
        images: images.to_vec(),
        ..Purged::default()
    };
    if !files.is_empty() {
        let job = Job {
            id: format!(
                "purge-{now}-{}",
                trash::NEXT.fetch_add(1, Ordering::Relaxed)
            ),
            at: now,
            by: by.into(),
            images: images.iter().map(ImageId::hex).collect(),
            files,
            done: false,
        };
        trash::save(vault, &job)?;
        out.job = Some(trash::work(vault, &job.id, &PurgeBin(bin), None, now)?.job);
    }
    // Out of the Library whatever is left (a volume not plugged in).
    let known: Vec<ImageId> = images
        .iter()
        .filter(|id| vault.image(id).ok().flatten().is_some())
        .copied()
        .collect();
    vault.set_in_library(&known, false, by, now)?;
    Ok(out)
}

/// A scan found files of photos already purged: a volume unplugged while
/// the purge ran (its file kept, refused) and plugged in again, or a copy
/// back from elsewhere. Each such photo's files present here are deleted
/// ([`purge_local`]: through `bin`, else for good, journaled). Called
/// after each scan of the volumes.
///
/// # Errors
/// The vault's.
pub fn purge_found<S: Store>(
    vault: &Vault<S>,
    bin: &dyn Bin,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let mut found = Vec::new();
    for (hex, _) in vault.library_documents(PURGED)? {
        let Ok(id) = ImageId::from_hex(&hex) else {
            continue;
        };
        let present = vault.locations(&id)?.iter().any(|l| {
            l.presence == Presence::Present && !l.path.to_string_lossy().starts_with("helios-node:")
        });
        if present {
            found.push(id);
        }
    }
    if found.is_empty() {
        return Ok(Purged::default());
    }
    purge_local(vault, &found, bin, by, now)
}

/// Empty Trash: purges every photo in the trash.
///
/// # Errors
/// The vault's.
pub fn empty<S: Store>(
    vault: &Vault<S>,
    bin: &dyn Bin,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let all: Vec<ImageId> = list(vault)?
        .iter()
        .map(|t| ImageId::from_hex(&t.image))
        .collect::<Result<_, _>>()?;
    purge(vault, &all, bin, by, now)
}

/// The trash held to `quota` bytes: the oldest trashed photos purged
/// first until the rest fits.
///
/// # Errors
/// The vault's.
pub fn enforce_quota<S: Store>(
    vault: &Vault<S>,
    quota: u64,
    bin: &dyn Bin,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let all = list(vault)?;
    let mut held: u64 = all.iter().map(|t| t.size).sum();
    let mut out = Vec::new();
    for t in &all {
        if held <= quota {
            break;
        }
        held = held.saturating_sub(t.size);
        out.push(ImageId::from_hex(&t.image)?);
    }
    if out.is_empty() {
        return Ok(Purged::default());
    }
    purge(vault, &out, bin, by, now)
}

/// Helios needs `need` bytes: the oldest trashed photos purged first
/// until that many are freed (or the trash is empty). Called before any
/// surplus copy of a live photo is freed. The files are deleted for good
/// ([`ForGood`]), never to a system trash: one on the same disk would
/// free nothing. The bytes freed.
///
/// # Errors
/// The vault's.
pub fn make_room<S: Store>(
    vault: &Vault<S>,
    need: u64,
    by: &str,
    now: u64,
) -> Result<Purged, String> {
    let mut freed = 0u64;
    let mut out = Vec::new();
    for t in list(vault)? {
        if freed >= need {
            break;
        }
        freed += t.size;
        out.push(ImageId::from_hex(&t.image)?);
    }
    if out.is_empty() {
        return Ok(Purged::default());
    }
    purge(vault, &out, &ForGood, by, now)
}

/// The quota in bytes from the setting's GB (a negative or absent value:
/// the default).
pub fn quota_bytes(gb: Option<f64>) -> u64 {
    let gb = gb.filter(|g| *g >= 0.0).unwrap_or(DEFAULT_QUOTA_GB);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative GB count well within u64"
    )]
    let bytes = (gb * 1e9) as u64;
    bytes
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use helios_vault::MemoryStore;

    use super::*;
    use crate::trash::FolderBin;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-photo-trash-{name}-{}-{}",
            std::process::id(),
            trash::NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A photo of `size` bytes at `dir/name`, in the Library.
    fn photo(vault: &Vault<MemoryStore>, dir: &Path, name: &str, size: usize) -> ImageId {
        let path = dir.join(name);
        let mut bytes = name.as_bytes().to_vec();
        bytes.resize(size.max(bytes.len()), b'.');
        std::fs::write(&path, bytes).unwrap();
        vault.import_file(&path, 1).unwrap()
    }

    #[test]
    fn a_trashed_photo_keeps_every_file_and_is_restored() {
        let dir = temp("restore");
        let vault = Vault::new(MemoryStore::default());
        let a = photo(&vault, &dir, "a.jpg", 10);
        trash(&vault, &[a], "user", 5).unwrap();
        assert!(!vault.in_library(&a).unwrap(), "hidden from the Library");
        assert!(dir.join("a.jpg").exists(), "no file touched");
        assert_eq!(list(&vault).unwrap()[0].image, a.hex());
        restore(&vault, &[a], "user", 6).unwrap();
        assert!(vault.in_library(&a).unwrap());
        assert!(list(&vault).unwrap().is_empty());
        assert!(
            restore(&vault, &[a], "user", 7).is_err(),
            "not in the trash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_quota_purges_the_oldest_first_and_empty_purges_all() {
        let dir = temp("quota");
        let bin = dir.join("bin");
        let vault = Vault::new(MemoryStore::default());
        let old = photo(&vault, &dir, "old.jpg", 100);
        let mid = photo(&vault, &dir, "mid.jpg", 100);
        let new = photo(&vault, &dir, "new.jpg", 100);
        trash(&vault, &[mid], "user", 20).unwrap();
        trash(&vault, &[old], "user", 10).unwrap();
        trash(&vault, &[new], "user", 30).unwrap();
        // Room for two: the oldest goes.
        let purged = enforce_quota(&vault, 250, &FolderBin(bin.clone()), "quota", 40).unwrap();
        assert_eq!(purged.images, [old]);
        assert!(!dir.join("old.jpg").exists() && bin.join("old.jpg").exists());
        assert!(dir.join("mid.jpg").exists());
        assert!(is_purged(&vault, &old).unwrap());
        let job = purged.job.unwrap();
        assert_eq!(job.count(Outcome::Trashed), 1, "journaled");
        assert_eq!(list(&vault).unwrap().len(), 2);
        // Within the quota: nothing more.
        assert!(
            enforce_quota(&vault, 250, &FolderBin(bin.clone()), "quota", 41)
                .unwrap()
                .images
                .is_empty()
        );
        // Empty Trash: the rest.
        let purged = empty(&vault, &FolderBin(bin.clone()), "user", 50).unwrap();
        assert_eq!(purged.images, [mid, new]);
        assert!(list(&vault).unwrap().is_empty());
        assert!(!dir.join("new.jpg").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn space_pressure_purges_the_trash_oldest_first_for_good_and_never_a_live_photo() {
        let dir = temp("room");
        let vault = Vault::new(MemoryStore::default());
        let live = photo(&vault, &dir, "live.jpg", 100);
        let old = photo(&vault, &dir, "old.jpg", 100);
        let new = photo(&vault, &dir, "new.jpg", 100);
        trash(&vault, &[old], "user", 10).unwrap();
        trash(&vault, &[new], "user", 20).unwrap();
        // A system trash set for this process: a purge for room skips it.
        let bin = dir.join("bin");
        trash::redirect(Some(bin.clone()));
        let purged = make_room(&vault, 50, "space", 30).unwrap();
        trash::redirect(None);
        assert_eq!(purged.images, [old]);
        assert_eq!(purged.bytes, 100);
        assert!(!dir.join("old.jpg").exists(), "the bytes freed");
        assert!(!bin.exists(), "no system-trash copy left");
        assert_eq!(purged.job.unwrap().count(Outcome::Trashed), 1, "journaled");
        assert!(dir.join("live.jpg").exists() && vault.in_library(&live).unwrap());
        // More than the trash holds: all of it, still no live photo.
        let purged = make_room(&vault, 10_000, "space", 31).unwrap();
        assert_eq!(purged.images, [new]);
        assert!(dir.join("live.jpg").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_on_a_disk_unplugged_during_the_purge_goes_when_a_scan_finds_it() {
        use helios_storage::{Identity, VolumeId, VolumeKind, detect, scan::scan};
        let dir = temp("unplugged");
        let bin = dir.join("bin");
        let mount = dir.join("media/Backup");
        std::fs::create_dir_all(&mount).unwrap();
        let disk = helios_storage::Volume {
            id: VolumeId("uuid:backup".into()),
            identified_by: Identity::Uuid,
            kind: VolumeKind::External,
            mount: Some(mount.clone()),
            ..detect::weak("uuid:backup", Some(1_000))
        };
        let root = helios_storage::Volume {
            id: VolumeId("uuid:root".into()),
            identified_by: Identity::Uuid,
            kind: VolumeKind::Internal,
            mount: Some(dir.clone()),
            node: Some("studio".into()),
            ..detect::weak("uuid:root", Some(1_000))
        };
        let both = [root.clone(), disk.clone()];
        let vault = Vault::new(MemoryStore::default());
        let a = photo(&vault, &mount, "a.jpg", 10);
        scan(&vault, &both, "studio", 2, None).unwrap();
        trash(&vault, &[a], "user", 3).unwrap();
        // Unplugged: the purge keeps its file, refused.
        scan(&vault, std::slice::from_ref(&root), "studio", 4, None).unwrap();
        let purged = purge(&vault, &[a], &FolderBin(bin.clone()), "user", 5).unwrap();
        assert_eq!(purged.job.unwrap().count(Outcome::Refused), 1);
        assert!(mount.join("a.jpg").exists());
        // Nothing found while it stays away.
        let none = purge_found(&vault, &FolderBin(bin.clone()), "scan", 6).unwrap();
        assert!(none.images.is_empty() && none.job.is_none());
        // Plugged in again: the scan sees the file, which goes, journaled.
        scan(&vault, &both, "studio", 7, None).unwrap();
        let found = purge_found(&vault, &FolderBin(bin.clone()), "scan", 8).unwrap();
        assert_eq!(found.images, [a]);
        assert_eq!(found.job.unwrap().count(Outcome::Trashed), 1, "journaled");
        assert!(!mount.join("a.jpg").exists() && bin.join("a.jpg").exists());
        // Once gone, the next scan finds nothing.
        scan(&vault, &both, "studio", 9, None).unwrap();
        assert!(
            purge_found(&vault, &FolderBin(bin), "scan", 10)
                .unwrap()
                .images
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_purge_without_a_system_trash_deletes_for_good() {
        struct NoBin;
        impl Bin for NoBin {
            fn put(&self, _: &Path) -> Result<(), String> {
                Err("no trash here".into())
            }
        }
        let dir = temp("nobin");
        let vault = Vault::new(MemoryStore::default());
        let a = photo(&vault, &dir, "a.jpg", 10);
        trash(&vault, &[a], "user", 1).unwrap();
        let purged = purge(&vault, &[a], &NoBin, "user", 2).unwrap();
        assert!(!dir.join("a.jpg").exists());
        assert_eq!(purged.job.unwrap().count(Outcome::Trashed), 1);
        assert_eq!(quota_bytes(None), 20_000_000_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
