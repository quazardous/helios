//! Temporary supports: where an import's overflow waits to leave this
//! machine (`docs/design/network-backup.md`, section 5, "Temporary
//! supports").
//!
//! - **One per node by default**, of class `temporary`, in the OS temp
//!   area: `$XDG_CACHE_HOME/helios/spool`, else `/var/tmp/helios` (never
//!   the tmpfs `/tmp`) on Linux; `%TEMP%\Helios` on Windows;
//!   `~/Library/Caches/Helios` on macOS ([`default_folder`]). No quota by
//!   default, one may be set; a node may declare several folders, each
//!   tagged [`Kind::Fast`] or [`Kind::Large`] ([`Spool`], kept in the
//!   vault as a local setting: it is this node's).
//! - **Never the default path.** An import that fits its library folder
//!   goes straight there; only what does not fit goes to temp, whole
//!   virtual folders first ([`split`]).
//! - **Counts for nothing.** A copy there meets no level: placement pushes
//!   the photos only there first, and once a photo meets its minimum
//!   elsewhere through verified copies its temp file is deleted
//!   ([`release`]): safe by construction, so no decision is asked.
//! - **One API.** [`reserve`] (or [`Spool::reserve`]) books bytes for a
//!   [`Purpose`] and answers a [`Reservation`] that frees them when
//!   dropped; bytes booked are counted per purpose ([`reserved`]).
//! - **A floor.** Below [`Spool::floor`] bytes free on a temp disk nothing
//!   is booked there: an import waits, paused, rather than fill the disk
//!   ([`Refused::Floor`]).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use helios_storage::strategy::{self, Strategy};
use helios_storage::{Volume, levels};
use helios_vault::{ImageId, Location, Presence, Store, Vault};
use serde::{Deserialize, Serialize};

/// The vault's local setting holding this node's temp folders.
pub const SETTING: &str = "temp_folders";

/// The free space kept on a temp disk by default: 1 GiB.
pub const DEFAULT_FLOOR: u64 = 1 << 30;

/// What a temp folder is good at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A fast disk (an SSD): staging, short-lived parts.
    Fast,
    /// A large disk: an import's overflow, a cache of remote originals.
    #[default]
    Large,
}

/// One temp folder of this node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    #[serde(default)]
    pub kind: Kind,
    /// How much Helios may fill it; `None`: no limit but the disk's floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<u64>,
}

/// This node's temp folders and the floor of free space kept on them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spool {
    pub folders: Vec<Folder>,
    #[serde(default = "default_floor")]
    pub floor: u64,
}

fn default_floor() -> u64 {
    DEFAULT_FLOOR
}

/// What bytes are booked for: each prefers a kind of folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Purpose {
    /// What an import could not fit in its library folder.
    ImportOverflow,
    /// Parts written before they take their name.
    Staging,
    /// Originals fetched from another node, kept a while.
    RemoteCache,
}

impl Purpose {
    pub fn name(self) -> &'static str {
        match self {
            Self::ImportOverflow => "import-overflow",
            Self::Staging => "staging",
            Self::RemoteCache => "remote-cache",
        }
    }

    /// The kind of folder it goes to first.
    pub fn prefers(self) -> Kind {
        match self {
            Self::Staging => Kind::Fast,
            Self::ImportOverflow | Self::RemoteCache => Kind::Large,
        }
    }
}

/// Why bytes could not be booked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No temp folder is declared.
    None,
    /// The temp disk is below its floor of free space.
    Floor {
        folder: PathBuf,
        free: u64,
        floor: u64,
    },
    /// The temp folders' quotas leave too little room.
    Room { wanted: u64, room: u64 },
}

impl Refused {
    /// What to tell a person, as an import's pause says it.
    pub fn said(&self) -> String {
        match self {
            Self::None => "no temporary folder is declared".into(),
            Self::Floor { folder, free, .. } => format!(
                "The temporary disk is nearly full ({} MB free at {}): \
                 import paused until photos leave this machine or space is freed",
                free / 1_000_000,
                folder.display()
            ),
            Self::Room { wanted, room } => format!(
                "The temporary folders are full ({} MB wanted, {} MB left): \
                 import paused until photos leave this machine",
                wanted / 1_000_000,
                room / 1_000_000
            ),
        }
    }
}

/// Bytes booked now, by folder then purpose, in this process.
static BOOKED: Mutex<BTreeMap<PathBuf, BTreeMap<Purpose, u64>>> = Mutex::new(BTreeMap::new());

/// The process's spool, once [`configure`]d.
static SPOOL: Mutex<Option<Spool>> = Mutex::new(None);

/// Bytes booked in a folder: a [`Reservation`] alive. Freed when dropped.
#[derive(Debug)]
pub struct Reservation {
    folder: PathBuf,
    purpose: Purpose,
    bytes: u64,
}

impl Reservation {
    /// The folder its bytes go to.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut booked = BOOKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(by) = booked.get_mut(&self.folder) {
            if let Some(n) = by.get_mut(&self.purpose) {
                *n = n.saturating_sub(self.bytes);
            }
            by.retain(|_, n| *n > 0);
        }
        booked.retain(|_, by| !by.is_empty());
    }
}

/// Bytes booked now for `purpose`, every folder together.
pub fn reserved(purpose: Purpose) -> u64 {
    let booked = BOOKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    booked.values().filter_map(|by| by.get(&purpose)).sum()
}

fn booked_in(folder: &Path) -> u64 {
    let booked = BOOKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    booked.get(folder).map_or(0, |by| by.values().sum())
}

/// The bytes of the files under `dir`.
fn size_of(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size_of(&e.path()),
            Ok(_) => e.metadata().map_or(0, |m| m.len()),
            Err(_) => 0,
        })
        .sum()
}

/// The free space of the disk `dir` is on (or will be, for a folder not
/// made yet).
fn free_at(dir: &Path) -> Option<u64> {
    dir.ancestors()
        .find(|a| a.exists())
        .and_then(helios_storage::detect::free_space)
}

/// The default temp folder on this OS ([`default_folder_on`]).
pub fn default_folder() -> Option<PathBuf> {
    default_folder_on(std::env::consts::OS, |k| std::env::var_os(k))
}

/// The default temp folder on `os`, reading the environment from `env`:
/// `$XDG_CACHE_HOME/helios/spool`, else `/var/tmp/helios` (never the
/// tmpfs `/tmp`); `%TEMP%\Helios` on Windows; `~/Library/Caches/Helios`
/// on macOS.
pub fn default_folder_on(os: &str, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match os {
        "windows" => set("TEMP").or_else(|| set("TMP")).map(|t| t.join("Helios")),
        "macos" => set("HOME").map(|h| h.join("Library/Caches/Helios")),
        _ => Some(
            set("XDG_CACHE_HOME")
                .filter(|p| p.is_absolute())
                .map_or_else(
                    || PathBuf::from("/var/tmp/helios"),
                    |c| c.join("helios/spool"),
                ),
        ),
    }
}

impl Default for Spool {
    /// One large folder at the OS default ([`default_folder`]), no quota.
    fn default() -> Self {
        Spool {
            folders: default_folder()
                .map(|path| Folder {
                    path,
                    kind: Kind::Large,
                    quota: None,
                })
                .into_iter()
                .collect(),
            floor: DEFAULT_FLOOR,
        }
    }
}

impl Spool {
    /// This node's spool as the vault keeps it; the default when none is
    /// set.
    ///
    /// # Errors
    /// The vault's.
    pub fn load<S: Store>(vault: &Vault<S>) -> Result<Self, String> {
        Ok(
            match vault.library_document(helios_vault::read_order::LIBRARY_SETTINGS, SETTING)? {
                Some(doc) => serde_json::from_value(doc).map_err(|e| format!("{SETTING}: {e}"))?,
                None => Spool::default(),
            },
        )
    }

    /// Keeps this node's spool in the vault.
    ///
    /// # Errors
    /// The vault's.
    pub fn save<S: Store>(&self, vault: &Vault<S>) -> Result<(), String> {
        let doc = serde_json::to_value(self).map_err(|e| e.to_string())?;
        vault.set_library_document(
            helios_vault::read_order::LIBRARY_SETTINGS,
            SETTING,
            Some(&doc),
        )
    }

    /// Whether `path` is under one of its folders.
    pub fn holds(&self, path: &Path) -> bool {
        self.folders.iter().any(|f| path.starts_with(&f.path))
    }

    /// The folder holding `path`.
    pub fn folder_of(&self, path: &Path) -> Option<&Folder> {
        self.folders.iter().find(|f| path.starts_with(&f.path))
    }

    /// The bytes `folder` may still take: its quota less what it holds
    /// and what is booked, no more than its disk's free space above the
    /// floor; `Err` when the disk is below the floor.
    fn room(&self, folder: &Folder) -> Result<Option<u64>, Refused> {
        let booked = booked_in(&folder.path);
        let left = folder
            .quota
            .map(|q| q.saturating_sub(size_of(&folder.path) + booked));
        let Some(free) = free_at(&folder.path) else {
            return Ok(left);
        };
        if free <= self.floor.saturating_add(booked) {
            return Err(Refused::Floor {
                folder: folder.path.clone(),
                free,
                floor: self.floor,
            });
        }
        let above = free - self.floor - booked;
        Ok(Some(left.map_or(above, |l| l.min(above))))
    }

    /// The most bytes one booking for `purpose` could take now; `None`:
    /// no limit known.
    ///
    /// # Errors
    /// Every folder is below its floor, or none is declared.
    pub fn room_for(&self, _purpose: Purpose) -> Result<Option<u64>, Refused> {
        let mut best: Option<Option<u64>> = None;
        let mut refused = Refused::None;
        for f in &self.folders {
            match self.room(f) {
                Ok(None) => return Ok(None),
                Ok(Some(r)) => best = Some(Some(best.flatten().map_or(r, |b| b.max(r)))),
                Err(e) => refused = e,
            }
        }
        best.ok_or(refused)
    }

    /// Books `bytes` for `purpose` in the folder of its preferred kind
    /// with room (then any other), the one with the most room first.
    ///
    /// # Errors
    /// Below the floor everywhere, or no room.
    pub fn reserve(&self, purpose: Purpose, bytes: u64) -> Result<Reservation, Refused> {
        let mut fits: Vec<(&Folder, Option<u64>)> = Vec::new();
        let mut refused = Refused::None;
        let mut most = 0;
        for f in &self.folders {
            match self.room(f) {
                Ok(room) if room.is_none_or(|r| r >= bytes) => fits.push((f, room)),
                Ok(room) => most = most.max(room.unwrap_or(0)),
                Err(e) => refused = e,
            }
        }
        if fits.is_empty() && refused == Refused::None && !self.folders.is_empty() {
            refused = Refused::Room {
                wanted: bytes,
                room: most,
            };
        }
        let prefers = purpose.prefers();
        fits.sort_by_key(|(f, room)| {
            (
                f.kind != prefers,
                std::cmp::Reverse(room.unwrap_or(u64::MAX)),
            )
        });
        let Some((folder, _)) = fits.first() else {
            return Err(refused);
        };
        let mut booked = BOOKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *booked
            .entry(folder.path.clone())
            .or_default()
            .entry(purpose)
            .or_insert(0) += bytes;
        Ok(Reservation {
            folder: folder.path.clone(),
            purpose,
            bytes,
        })
    }
}

/// Sets this process's spool, the one [`reserve`] books in.
pub fn configure(spool: Spool) {
    *SPOOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(spool);
}

/// Books `bytes` for `purpose` in this process's spool ([`configure`], else
/// the OS default): a guard that frees them when dropped.
///
/// # Errors
/// Below the floor everywhere, or no room ([`Spool::reserve`]).
pub fn reserve(purpose: Purpose, bytes: u64) -> Result<Reservation, Refused> {
    let spool = SPOOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_default();
    spool.reserve(purpose, bytes)
}

/// Where each file of an import goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goes {
    Local,
    Temp,
}

/// Splits an import's photos, grouped by virtual folder in import order
/// (each folder its photos with their sizes, a RAW+JPEG pair one photo
/// of both files' bytes), between the library folder, with `local` bytes
/// of room, and temp, with `temp` (`None`: no limit). The photo is the
/// unit: its files are never parted (`docs/design/raw-jpeg-pairs.md`,
/// section 6.3).
///
/// With `together` (`keep_folders_together`, the default), each folder
/// goes whole: to the library folder while it fits, in import order,
/// else whole to temp. A folder is split only when it alone exceeds both
/// rooms: its photos go local while they fit, the rest to temp. Without
/// `together`, photo by photo. Never fails: what fits nowhere goes to
/// temp, whose booking then waits.
pub fn split(
    folders: &[Vec<u64>],
    local: u64,
    temp: Option<u64>,
    together: bool,
) -> Vec<Vec<Goes>> {
    let mut local_left = local;
    let mut temp_left = temp.unwrap_or(u64::MAX);
    folders
        .iter()
        .map(|files| {
            let total: u64 = files.iter().sum();
            if together && total <= local_left {
                local_left -= total;
                return vec![Goes::Local; files.len()];
            }
            if together && total <= temp_left {
                temp_left -= total;
                return vec![Goes::Temp; files.len()];
            }
            files
                .iter()
                .map(|&size| {
                    if size <= local_left {
                        local_left -= size;
                        Goes::Local
                    } else {
                        temp_left = temp_left.saturating_sub(size);
                        Goes::Temp
                    }
                })
                .collect()
        })
        .collect()
}

/// The photos of the Library whose present files are all on temp: the
/// ones waiting to leave this machine.
///
/// # Errors
/// The vault's.
pub fn waiting<S: Store>(vault: &Vault<S>, spool: &Spool) -> Result<Vec<ImageId>, String> {
    if spool.folders.is_empty() {
        return Ok(Vec::new());
    }
    let root = vault.library_folder()?;
    let volumes = helios_storage::registry::known(vault)?;
    let mut by: BTreeMap<ImageId, Vec<Location>> = BTreeMap::new();
    for (id, l) in vault.all_locations()? {
        by.entry(id).or_default().push(l);
    }
    let mut out = Vec::new();
    for (id, locations) in by {
        if is_waiting(&locations, spool, root.as_deref(), &volumes) && vault.holds(&id)? {
            out.push(id);
        }
    }
    Ok(out)
}

/// Whether a photo with `locations` waits on temp: a present file there,
/// and none in the library folder `root` nor on a known support whose
/// copies count (a card it was read from is no copy).
pub fn is_waiting(
    locations: &[Location],
    spool: &Spool,
    root: Option<&Path>,
    volumes: &[Volume],
) -> bool {
    let present = || locations.iter().filter(|l| l.present());
    present().any(|l| spool.holds(&l.path))
        && !present().any(|l| {
            !spool.holds(&l.path)
                && (root.is_some_and(|r| l.path.starts_with(r))
                    || l.volume.as_ref().is_some_and(|v| {
                        volumes
                            .iter()
                            .find(|k| &k.id == v)
                            .and_then(levels::class_of)
                            .is_some_and(|c| c >= helios_storage::SupportClass::Normal)
                    }))
        })
}

/// The locations of `locations` that count, temp copies left out: a
/// temp folder on a known disk still counts for nothing.
pub fn counted(locations: &[Location], spool: &Spool) -> Vec<Location> {
    locations
        .iter()
        .filter(|l| !spool.holds(&l.path))
        .cloned()
        .collect()
}

/// Deletes the temp copies of the photos that meet their minimum
/// elsewhere through verified copies (their rule in `strategy`, temp
/// copies counting for nothing), with the sidecars beside them, and marks
/// them missing. The photos whose temp copies were freed. No node is
/// offline here: [`release_with`] says which are.
///
/// **Whole folders** (`strategy.keep_folders_together`, the default): a
/// virtual folder's temp copies are freed together, once every photo of
/// the folder waiting on temp is safe, so a folder is never left half on
/// temp; a photo's files (a RAW+JPEG pair) go together too. Off: each
/// file as soon as it is safe.
///
/// # Errors
/// The vault's.
pub fn release<S: Store>(
    vault: &Vault<S>,
    spool: &Spool,
    volumes: &[Volume],
    strategy: &Strategy,
) -> Result<u64, String> {
    release_with(
        vault,
        spool,
        volumes,
        strategy,
        &BTreeMap::new(),
        helios_storage::quorum::Window::default(),
    )
}

/// [`release`], with the supports of the nodes offline now (`offline`,
/// by volume, the node's name) and the window their copies count in.
/// Each temp copy goes through the copy quorum the trash uses
/// ([`crate::quorum`]): only when it is [`Verdict::Allowed`], so a photo
/// is never taken below its minimum, and a removal that relies on an
/// offline node's copy is never done here (offline means ask; the
/// strategy frees without asking).
///
/// [`Verdict::Allowed`]: helios_storage::quorum::Verdict::Allowed
///
/// # Errors
/// The vault's.
pub fn release_with<S: Store>(
    vault: &Vault<S>,
    spool: &Spool,
    volumes: &[Volume],
    strategy: &Strategy,
    offline: &BTreeMap<helios_storage::VolumeId, String>,
    window: helios_storage::quorum::Window,
) -> Result<u64, String> {
    if spool.folders.is_empty() {
        return Ok(0);
    }
    let rules = strategy.rules();
    let verified = strategy::verified(vault)?;
    let levels = strategy::photo_levels(vault, volumes, strategy)?;
    let quorum = crate::quorum::Quorum::of(
        rules,
        levels.clone(),
        verified,
        volumes,
        offline.clone(),
        window,
    );
    let together = strategy.keep_folders_together;
    let folders = if together {
        crate::backup::folder_names(vault)?
    } else {
        BTreeMap::new()
    };
    // By unit (a folder, else a photo; each file alone when off): its
    // files' temp copies, and whether every one is safe.
    let mut units: BTreeMap<String, (bool, Vec<(ImageId, Location)>)> = BTreeMap::new();
    for (id, p) in levels {
        let temp: Vec<&Location> = p
            .locations
            .iter()
            .filter(|l| l.present() && spool.holds(&l.path))
            .collect();
        if temp.is_empty() {
            continue;
        }
        // Temp copies count for nothing: read with them out of the
        // count, then all of them removed at once.
        let kept: Vec<Location> = p
            .locations
            .iter()
            .map(|l| {
                if spool.holds(&l.path) {
                    Location {
                        presence: Presence::Missing,
                        ..l.clone()
                    }
                } else {
                    l.clone()
                }
            })
            .collect();
        let gone: Vec<&Path> = temp.iter().map(|l| l.path.as_path()).collect();
        let safe = quorum.can_remove(&id, &kept, &gone).allowed();
        let key = match folders.get(&p.photo).or_else(|| folders.get(&id)) {
            Some(names) => format!("folder\t{}", names.join("/")),
            None if together => format!("photo\t{}", p.photo.hex()),
            None => format!("file\t{}", id.hex()),
        };
        let unit = units.entry(key).or_insert((true, Vec::new()));
        unit.0 &= safe;
        unit.1.extend(temp.into_iter().map(|l| (id, l.clone())));
    }
    let mut freed = BTreeSet::new();
    let mut updates = Vec::new();
    for (safe, files) in units.into_values() {
        if !safe {
            continue;
        }
        for (id, l) in files {
            remove_with_sidecars(&l.path);
            if let Some(folder) = spool.folder_of(&l.path) {
                prune(&l.path, &folder.path);
            }
            updates.push((
                id,
                l.path.clone(),
                Location {
                    presence: Presence::Missing,
                    ..l
                },
            ));
            freed.insert(id);
        }
    }
    vault.update_locations(&updates)?;
    Ok(freed.len() as u64)
}

/// Removes `file` and its darktable sidecars (`NAME.EXT.xmp`,
/// `NAME_NN.EXT.xmp`).
fn remove_with_sidecars(file: &Path) {
    let _ = std::fs::remove_file(file);
    let (Some(dir), Some(name)) = (file.parent(), file.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let sidecar = n.to_ascii_lowercase().ends_with(".xmp")
            && n.starts_with(stem)
            && n.contains(&format!(".{ext}"));
        if sidecar {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Removes the empty folders from `file`'s up to `top`, `top` kept.
fn prune(file: &Path, top: &Path) {
    for dir in file.ancestors().skip(1) {
        if dir == top || !dir.starts_with(top) || std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn the_default_folder_is_in_each_os_temp_area_never_tmp() {
        let linux = default_folder_on("linux", env(&[("XDG_CACHE_HOME", "/home/u/.cache")]));
        assert_eq!(linux, Some(PathBuf::from("/home/u/.cache/helios/spool")));
        let bare = default_folder_on("linux", env(&[]));
        assert_eq!(bare, Some(PathBuf::from("/var/tmp/helios")));
        let windows = default_folder_on("windows", env(&[("TEMP", "C:\\Temp")]));
        assert_eq!(windows, Some(PathBuf::from("C:\\Temp").join("Helios")));
        let mac = default_folder_on("macos", env(&[("HOME", "/Users/u")]));
        assert_eq!(mac, Some(PathBuf::from("/Users/u/Library/Caches/Helios")));
    }

    #[test]
    fn whole_folders_stay_local_in_order_and_the_next_goes_whole_to_temp() {
        use Goes::{Local, Temp};
        let three = vec![vec![10, 10], vec![10, 10], vec![10, 10]];
        // Room for two folders: two local, the third whole in temp.
        assert_eq!(
            split(&three, 45, None, true),
            vec![vec![Local, Local], vec![Local, Local], vec![Temp, Temp]]
        );
        // Everything fits: nothing to temp.
        assert!(
            split(&three, 60, None, true)
                .iter()
                .flatten()
                .all(|g| *g == Local)
        );
        // File by file without `keep_folders_together`.
        assert_eq!(
            split(&three, 45, None, false),
            vec![vec![Local, Local], vec![Local, Local], vec![Temp, Temp]]
        );
        assert_eq!(
            split(&[vec![10, 10]], 15, None, false),
            vec![vec![Local, Temp]]
        );
        // A folder bigger than both rooms is split: local first.
        assert_eq!(
            split(&[vec![10, 10, 10]], 15, Some(10), true),
            vec![vec![Local, Temp, Temp]]
        );
    }

    #[test]
    fn a_reservation_frees_its_bytes_when_dropped_and_prefers_its_kind() {
        let base = std::env::temp_dir().join(format!("helios-temp-unit-{}", std::process::id()));
        let spool = Spool {
            folders: vec![
                Folder {
                    path: base.join("fast"),
                    kind: Kind::Fast,
                    quota: Some(1000),
                },
                Folder {
                    path: base.join("large"),
                    kind: Kind::Large,
                    quota: Some(500),
                },
            ],
            floor: 0,
        };
        let r = spool.reserve(Purpose::ImportOverflow, 400).unwrap();
        assert_eq!(r.folder(), base.join("large"));
        assert!(reserved(Purpose::ImportOverflow) >= 400);
        // The large folder has 100 left: the next booking goes to the fast one.
        let s = spool.reserve(Purpose::ImportOverflow, 300).unwrap();
        assert_eq!(s.folder(), base.join("fast"));
        assert!(matches!(
            spool.reserve(Purpose::Staging, 900),
            Err(Refused::Room { .. })
        ));
        drop((r, s));
        assert_eq!(
            spool.reserve(Purpose::Staging, 900).unwrap().folder(),
            base.join("fast")
        );
        // A floor above the disk's free space refuses.
        let full = Spool {
            floor: u64::MAX / 2,
            ..spool
        };
        assert!(matches!(
            full.reserve(Purpose::ImportOverflow, 1),
            Err(Refused::Floor { .. })
        ));
    }
}
