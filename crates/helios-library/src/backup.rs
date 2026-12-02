//! The `backup` job: verified copies of library photos on the storage
//! places of the library's strategy (`docs/storage-backup-research.md`,
//! section 3; `helios_storage::strategy`). Every copy has the same
//! weight: a copy is one more place the photo lives, not a backup of it.
//!
//! - **From the library copy.** Each image is copied from its present copy
//!   in the library folder (or, for a referenced photo, on a library
//!   volume or a storage place), never from a card, to the destination
//!   storage place, mirroring the photo's folders: its path relative to
//!   the library folder (or to the storage place it lies in).
//! - **Verified.** The copy is written to a hidden part file in its
//!   folder with its hash computed while copying, read back and checked,
//!   then given its name. Nothing is overwritten: a name taken by another
//!   file gets ` (2)`, ` (3)`...; a file there already holding the image
//!   is verified and kept.
//!   The copy is recorded as a location (the volume, its path inside it,
//!   present, verified now) and as verified by hash, which is what makes it
//!   count.
//! - **Write permission.** Only to a storage place or a scratch volume,
//!   never a card or an ingest volume, and only inside it
//!   (`helios_storage::strategy::may_write`).
//! - **Pause.** A destination unplugged mid-run pauses the job ("Plug in
//!   `BACKUP_A` to go on") until it is back, at whatever mount point; it can
//!   still be cancelled, a copy under way removed.
//! - **Triggers.** [`run`] backs up what is below the strategy to every
//!   destination plugged in, when the strategy runs on that trigger: after
//!   an import ([`after_import`]), when a destination is plugged in, by
//!   hand (`library.backupNow`). A [`Gate`] keeps one run at a time.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use helios_core::jobs::{Jobs, Progress, Start};
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    NodePlacement, Role, SupportClass, Volume, VolumeId, Volumes, levels, registry,
};
use helios_vault::{ImageId, Location, Presence, Store, Vault};
use serde::Serialize;

use crate::import::{self, POLL, Part};

/// The kind of a backup's job.
pub const KIND: &str = "backup";

/// The backups' job ids in this process: `backup-1`, `backup-2`...
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What one backup job did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The destination volume.
    pub destination: Option<VolumeId>,
    /// The known node the destination is on; `None`: this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Bytes sent to that node (less than the photos' sizes when a cut
    /// send resumed, none for a copy it held already).
    #[serde(skip_serializing_if = "is_zero")]
    pub sent: u64,
    /// Images gone through.
    pub images: u64,
    /// New copies written and verified.
    pub copied: u64,
    /// Copies found there already, verified and recorded.
    pub verified: u64,
    /// Images that did not need a copy there.
    pub skipped: u64,
    pub failed: u64,
    pub cancelled: bool,
    /// Bytes read from library copies.
    pub read: u64,
    /// What the run could not place (a strategy with rules only): the
    /// photos left below their minimum and the bytes their copies need.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortfall: Option<Shortfall>,
    /// Where the plan relies on an offline node: by node name, the
    /// photos whose minimum is met only through a copy there.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub relies_offline: BTreeMap<String, u64>,
    /// By offline node name, its copies not counted: last verified longer
    /// ago than `backup.offline_copy.max_age_days`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stale_offline: BTreeMap<String, u64>,
    /// The virtual folders the run's plan parted, none of the supports
    /// having room for one whole (`keep_folders_together`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<Split>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A support placement may write to, with its room left.
#[derive(Clone, Debug)]
pub struct Support {
    pub volume: Volume,
    pub class: SupportClass,
    pub preferred: bool,
    /// Bytes it may still take: its quota less Helios's copies there,
    /// and no more than its free space when known; `None`: no limit.
    pub room: Option<u64>,
    /// The known node it is on, which a copy is pushed to; `None`: a disk
    /// of this machine.
    pub node: Option<String>,
    /// Its node's placement preference ([`node_placements`]).
    pub node_placement: NodePlacement,
}

impl Support {
    fn takes(&self, size: u64) -> bool {
        self.room.is_none_or(|r| r >= size && r > 0)
    }
}

/// `volume` as a support placement may write to: writable
/// (`strategy::may_store_on`), strongly identified, of a class that
/// counts, with room (its quota less `used`, no more than its free space
/// when known). `None` otherwise, a support at or over its quota too.
fn candidate(strategy: &Strategy, v: &Volume, used: &BTreeMap<VolumeId, u64>) -> Option<Support> {
    if v.identified_by == helios_storage::Identity::Weak || strategy::may_store_on(v).is_err() {
        return None;
    }
    let class = levels::class_of(v)?;
    // Never a copy on a support where it would not count: a temporary
    // support is where photos wait to leave, never where they go.
    if class <= SupportClass::Unsafe {
        return None;
    }
    let quota = v.support.as_ref().and_then(|t| t.quota);
    let left = quota.map(|q| q.saturating_sub(used.get(&v.id).copied().unwrap_or(0)));
    let room = match (left, v.free) {
        (Some(l), Some(f)) => Some(l.min(f)),
        (l, f) => l.or(f),
    };
    if room == Some(0) {
        return None;
    }
    Some(Support {
        volume: v.clone(),
        class,
        preferred: strategy.prefers(v),
        room,
        node: None,
        node_placement: NodePlacement::Normal,
    })
}

/// The order placement tries supports in: protected first, then by their
/// node's preference (preferred, normal, avoid), then the support's own
/// preferred mark, then the most room, then by id.
fn order(found: &mut [Support]) {
    found.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.class),
            s.node_placement,
            !s.preferred,
            std::cmp::Reverse(s.room.unwrap_or(u64::MAX)),
            s.volume.id.clone(),
        )
    });
}

/// Every node's placement preference, by vault id: library-wide
/// (`storage/node_placement`, exchanged as the `node` documents); a node
/// not listed is `normal`. Space pressure (S4) reads it too: copies on an
/// `avoid` node go first.
///
/// # Errors
/// The vault's.
pub fn node_placements<S: Store>(
    vault: &Vault<S>,
) -> Result<BTreeMap<String, NodePlacement>, String> {
    Ok(vault
        .shared_documents(helios_vault::storage::NODE_PLACEMENT)?
        .into_iter()
        .filter_map(|(id, d)| Some((id, serde_json::from_value(d["placement"].clone()).ok()?)))
        .collect())
}

/// Sets the placement preference of the node holding vault `vault_id`.
///
/// # Errors
/// The vault's.
pub fn set_node_placement<S: Store>(
    vault: &Vault<S>,
    vault_id: &str,
    placement: NodePlacement,
) -> Result<(), String> {
    let doc = serde_json::json!({ "placement": placement });
    vault.shared_transaction(|tx| {
        tx.set(helios_vault::storage::NODE_PLACEMENT, vault_id, Some(&doc))
    })
}

/// The supports placement may write to now: plugged in, strongly
/// identified, writable (`strategy::may_store_on`), of a class that
/// counts; protected first, then the preferred ones, then by id. A
/// support at or over its quota is left out.
pub fn supports(
    strategy: &Strategy,
    volumes: &[Volume],
    used: &BTreeMap<VolumeId, u64>,
) -> Vec<Support> {
    let mut found: Vec<Support> = volumes
        .iter()
        .filter(|v| v.online())
        .filter_map(|v| candidate(strategy, v, used))
        .collect();
    order(&mut found);
    found
}

/// What placement could not do: photos left below their minimum, and the
/// bytes of the copies they still need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Shortfall {
    pub photos: u64,
    pub bytes: u64,
}

/// Where the next copies go, in the order they are made: first what
/// brings photos up to their minimum, then toward their target; each a
/// support and the photos copied there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub minimum: Vec<(VolumeId, Vec<ImageId>)>,
    pub target: Vec<(VolumeId, Vec<ImageId>)>,
    pub shortfall: Shortfall,
    /// The supports of the plan on other nodes: the known node each is on.
    pub nodes: BTreeMap<VolumeId, String>,
    /// By offline node name, the photos whose minimum is met, after the
    /// plan, only through a copy there.
    pub relies_offline: BTreeMap<String, u64>,
    /// By offline node name, its copies not counted: verified too long ago.
    pub stale_offline: BTreeMap<String, u64>,
    /// The virtual folders placement parted, no single support having
    /// room for one whole (`keep_folders_together`), by path.
    pub splits: Vec<Split>,
}

/// A file of a photo as placement sees it: a one-file photo, or one of
/// a RAW+JPEG pair's files.
#[derive(Clone, Debug)]
pub struct Photo {
    pub id: ImageId,
    /// The photo it is a file of: its own id for a master or a one-file
    /// photo. Files of one photo are placed together.
    pub photo: ImageId,
    pub size: u64,
    pub rule: levels::Rule,
    /// Which levels of its rule ask for copies of this file (the rule's
    /// contents, `docs/design/raw-jpeg-pairs.md`, section 6.1): a level
    /// that does not ask for it places no copy of it.
    pub asked: levels::Asked,
    pub copies: Vec<levels::Copy>,
    /// Whether a library copy is at hand to copy from.
    pub source: bool,
    /// Whether its only file here is on a temporary support: placed
    /// first, and an `avoid` node does not hold it back.
    pub waiting: bool,
    /// The names of its photo's virtual folder from the root
    /// (`["2024", "Japan"]`); empty: none, or the root. With
    /// `keep_folders_together`, a folder is placed whole.
    pub folder: Vec<String>,
}

/// Places copies of `photos` on `supports` (as [`supports`] orders them):
/// photos below their minimum first, then toward their target; within
/// each, in the order given (the photos waiting on temp first). For each,
/// the unmet alternative needing the fewest new copies that the supports
/// can take ([`levels::needs`]), protected copies first, never a second
/// copy on one drive, never past a support's room. No copy is removed.
///
/// **The photo is the unit** (`docs/design/raw-jpeg-pairs.md`, section
/// 6.3): the files of one photo ([`Photo::photo`]) go to the same
/// support in the same pass, and a support without room for all of the
/// files it would take is skipped for that photo. Copies are still
/// counted per file, so a pair split by an older copy is counted right.
///
/// **Folder affinity** (`keep_folders_together`, on here): see
/// [`place_with`].
pub fn place(photos: Vec<Photo>, supports: Vec<Support>) -> Plan {
    place_with(photos, supports, true)
}

/// [`place`], with folder affinity or without (`together`,
/// `keep_folders_together`; `docs/design/network-backup.md`, section 4).
/// With it, each virtual folder under the root ([`Photo::folder`]) is
/// placed whole: each pass, the first support (in [`order`]) that takes
/// a copy of every photo of the folder still needing one takes them all.
/// A folder no single support can take splits along its sub-folders
/// first, each whole, and only a folder with no sub-folder parts its
/// photos; [`Plan::splits`] says which and how. The root's own photos go
/// one by one. Without it, photo by photo, as before. A photo's files
/// (a RAW+JPEG pair) are never parted either way.
pub fn place_with(photos: Vec<Photo>, supports: Vec<Support>, together: bool) -> Plan {
    place_all(photos, supports, together, |_| None)
}

/// Whether `support` can take a copy of `file` toward `level`: one of
/// its needs asks for that class (off site when asked), and the file has
/// no copy on that drive yet.
fn fits(file: &Photo, level: &[levels::Alternative], support: &Support) -> bool {
    let drive = strategy::drive_of(&support.volume);
    !file.copies.iter().any(|c| c.drive == drive)
        && levels::needs(level, &file.copies).iter().any(|need| {
            need.next_class() == Some(support.class)
                && (!need.off_site || support.volume.off_site)
                && new_node(need, &file.copies, support)
        })
}

/// Whether `support` suits `need`'s spread over nodes: a need asking for
/// copies on other nodes (`distinct_nodes`) takes no support on a node
/// already holding one of `copies`.
fn new_node(need: &levels::Need, copies: &[levels::Copy], support: &Support) -> bool {
    let node = levels::node_of(&support.volume);
    need.other_nodes == 0 || !copies.iter().any(|c| c.node == node)
}

/// The level a placement phase aims at for `p`: the minimum, else the
/// target; empty (met) when that level's contents do not ask for it.
fn level_of(p: &Photo, minimum: bool) -> &[levels::Alternative] {
    p.rule.level_for(minimum, p.asked)
}

/// How placement parted a virtual folder no single support could take
/// whole (`keep_folders_together`, `docs/design/network-backup.md`,
/// section 4, "Folder affinity").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitBy {
    /// Its sub-folders (and its own photos) went each whole, to
    /// different supports.
    SubFolders,
    /// Its own photos were parted, photo by photo: the last resort.
    Photos,
}

/// A virtual folder placement parted, and how: what the health check or
/// the Activity says when a folder is not on one support.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Split {
    /// Its path from the Library's root (`2024/Japan`).
    pub folder: String,
    pub by: SplitBy,
}

/// A virtual folder as placement sees it: the photos (groups of files)
/// linked to it and its sub-folders, each in the order its first photo
/// comes.
#[derive(Default)]
struct Unit {
    path: String,
    groups: Vec<usize>,
    children: Vec<Unit>,
}

impl Unit {
    /// Its photos and every sub-folder's.
    fn all(&self, out: &mut Vec<usize>) {
        out.extend(&self.groups);
        for c in &self.children {
            c.all(out);
        }
    }

    /// Where its first photo comes.
    fn first(&self) -> usize {
        let mut all = Vec::new();
        self.all(&mut all);
        all.into_iter().min().unwrap_or(usize::MAX)
    }
}

/// The virtual folder tree of `groups` (the photos, each its files), by
/// the first file's [`Photo::folder`] that names one; the photos in no
/// folder (or the root) stay in the root's own list.
fn units(groups: &[Vec<usize>], photos: &[Photo]) -> Unit {
    let mut root = Unit::default();
    for (g, files) in groups.iter().enumerate() {
        let folder = files
            .iter()
            .map(|&i| &photos[i].folder)
            .find(|f| !f.is_empty());
        let mut at = &mut root;
        for name in folder.into_iter().flatten() {
            let i = if let Some(i) = at
                .children
                .iter()
                .position(|c| c.path.rsplit('/').next() == Some(name.as_str()))
            {
                i
            } else {
                let path = if at.path.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{name}", at.path)
                };
                at.children.push(Unit {
                    path,
                    ..Unit::default()
                });
                at.children.len() - 1
            };
            at = &mut at.children[i];
        }
        at.groups.push(g);
    }
    root
}

/// One placement phase's state: the files, the supports with their room
/// left, and what was placed where.
struct Placer<'a> {
    photos: &'a mut [Photo],
    supports: &'a mut [Support],
    groups: &'a [Vec<usize>],
    /// The minimum's phase, else the target's.
    phase: bool,
    by: BTreeMap<usize, Vec<ImageId>>,
    splits: BTreeSet<Split>,
}

impl Placer<'_> {
    /// The files of photo `g` that still need a copy in this phase.
    fn needing(&self, g: usize) -> Vec<usize> {
        self.groups[g]
            .iter()
            .copied()
            .filter(|&i| {
                let p = &self.photos[i];
                p.source && !levels::needs(level_of(p, self.phase), &p.copies).is_empty()
            })
            .collect()
    }

    /// The support that takes a copy of every photo of `gs` still needing
    /// one, and the files it takes: the first photo's needs in their order
    /// (fewest new copies first), the supports in theirs; each other photo
    /// must need that class too and take a file there, and all the bytes
    /// must fit. An `avoid` node only when nothing else meets the minimum.
    fn pick(&self, gs: &[usize]) -> Option<(usize, Vec<usize>)> {
        let needing: Vec<Vec<usize>> = gs
            .iter()
            .map(|&g| self.needing(g))
            .filter(|n| !n.is_empty())
            .collect();
        let lead = &self.photos[*needing.first()?.first()?];
        let needs = levels::needs(level_of(lead, self.phase), &lead.copies);
        let waiting = needing
            .iter()
            .all(|files| files.iter().any(|&i| self.photos[i].waiting));
        let pick_with = |avoid: bool| {
            needs.iter().find_map(|need| {
                let class = need.next_class()?;
                self.supports.iter().enumerate().find_map(|(at, s)| {
                    if s.class != class
                        || (s.node_placement == NodePlacement::Avoid) != avoid
                        || (need.off_site && !s.volume.off_site)
                        || !new_node(need, &lead.copies, s)
                    {
                        return None;
                    }
                    let drive = strategy::drive_of(&s.volume);
                    let mut files = Vec::new();
                    for (k, group) in needing.iter().enumerate() {
                        let first = &self.photos[group[0]];
                        if first.copies.iter().any(|c| c.drive == drive) {
                            return None;
                        }
                        // Another photo of the folder: it needs that class.
                        if k > 0
                            && !levels::needs(level_of(first, self.phase), &first.copies)
                                .iter()
                                .any(|n| {
                                    n.next_class() == Some(class)
                                        && (!n.off_site || s.volume.off_site)
                                })
                        {
                            return None;
                        }
                        let taken: Vec<usize> = group
                            .iter()
                            .copied()
                            .filter(|&i| {
                                let p = &self.photos[i];
                                fits(p, level_of(p, self.phase), s)
                            })
                            .collect();
                        if k > 0 && taken.is_empty() {
                            return None;
                        }
                        files.extend(taken);
                    }
                    let bytes = files.iter().map(|&i| self.photos[i].size).sum();
                    s.takes(bytes).then_some((at, files))
                })
            })
        };
        pick_with(false).or_else(|| {
            if self.phase || waiting {
                pick_with(true)
            } else {
                None
            }
        })
    }

    /// Records a copy of `files` on support `at`, its room taken.
    fn apply(&mut self, at: usize, files: Vec<usize>) {
        let bytes: u64 = files.iter().map(|&i| self.photos[i].size).sum();
        let s = &mut self.supports[at];
        if let Some(room) = &mut s.room {
            *room = room.saturating_sub(bytes);
        }
        let copy = levels::Copy::new(&strategy::drive_of(&s.volume), s.class, s.volume.off_site);
        for i in files {
            self.photos[i].copies.push(copy.clone());
            self.by.entry(at).or_default().push(self.photos[i].id);
        }
    }

    /// Places photo `g`, a copy per pass; a level asks for a few at most.
    fn photo(&mut self, g: usize) {
        for _ in 0..16 {
            let Some((at, files)) = self.pick(&[g]) else {
                break;
            };
            self.apply(at, files);
        }
    }

    /// Places folder `unit` whole: each pass, one support takes a copy of
    /// every photo in it still needing one. When none can, it splits:
    /// its own photos and each sub-folder go whole on their own, and a
    /// folder with no sub-folder parts its photos, the last resort.
    fn folder(&mut self, unit: &Unit) {
        let mut all = Vec::new();
        unit.all(&mut all);
        for _ in 0..16 {
            if all.iter().all(|&g| self.needing(g).is_empty()) {
                return;
            }
            let Some((at, files)) = self.pick(&all) else {
                break;
            };
            self.apply(at, files);
        }
        if all.iter().all(|&g| self.needing(g).is_empty()) {
            return;
        }
        if unit.children.is_empty() {
            self.splits.insert(Split {
                folder: unit.path.clone(),
                by: SplitBy::Photos,
            });
            for &g in &unit.groups {
                self.photo(g);
            }
            return;
        }
        self.splits.insert(Split {
            folder: unit.path.clone(),
            by: SplitBy::SubFolders,
        });
        let own = Unit {
            path: unit.path.clone(),
            groups: unit.groups.clone(),
            children: Vec::new(),
        };
        let mut parts: Vec<&Unit> = unit.children.iter().collect();
        if !own.groups.is_empty() {
            parts.push(&own);
        }
        parts.sort_by_key(|u| u.first());
        for part in parts {
            self.folder(part);
        }
    }
}

/// [`place`], then `relies(photo)` names, for each photo placed, the
/// offline node its minimum leans on, if any. With `together`
/// (`keep_folders_together`), each top virtual folder goes whole
/// ([`Placer::folder`]); without, photo by photo.
fn place_all(
    mut photos: Vec<Photo>,
    mut supports: Vec<Support>,
    together: bool,
    relies: impl Fn(&Photo) -> Option<String>,
) -> Plan {
    // The files of each photo, in the order the photos first come.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of: BTreeMap<ImageId, usize> = BTreeMap::new();
    for (i, p) in photos.iter().enumerate() {
        let g = *group_of.entry(p.photo).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    // What is placed in turn: the root's own photos one by one, each top
    // folder whole, in the order their first photo comes.
    let root = if together {
        units(&groups, &photos)
    } else {
        Unit {
            groups: (0..groups.len()).collect(),
            ..Unit::default()
        }
    };
    let mut turns: Vec<(usize, Option<&Unit>)> = root.groups.iter().map(|&g| (g, None)).collect();
    turns.extend(root.children.iter().map(|u| (u.first(), Some(u))));
    turns.sort_by_key(|(first, _)| *first);
    let mut plan = Plan::default();
    let mut placer = Placer {
        photos: &mut photos,
        supports: &mut supports,
        groups: &groups,
        phase: true,
        by: BTreeMap::new(),
        splits: BTreeSet::new(),
    };
    for phase in [true, false] {
        placer.phase = phase;
        for (g, unit) in &turns {
            match unit {
                Some(u) => placer.folder(u),
                None => placer.photo(*g),
            }
        }
        let list: Vec<(VolumeId, Vec<ImageId>)> = std::mem::take(&mut placer.by)
            .into_iter()
            .map(|(at, ids)| (placer.supports[at].volume.id.clone(), ids))
            .collect();
        if phase {
            plan.minimum = list;
        } else {
            plan.target = list;
        }
    }
    plan.splits = std::mem::take(&mut placer.splits).into_iter().collect();
    // A photo short counts once, with the bytes all its files need.
    for group in &groups {
        let mut short = false;
        for &i in group {
            let photo = &photos[i];
            if let Some(need) = levels::needs(level_of(photo, true), &photo.copies).first() {
                short = true;
                plan.shortfall.bytes += photo.size * u64::from(need.total());
            }
        }
        if short {
            plan.shortfall.photos += 1;
        }
        if let Some(node) = group.iter().find_map(|&i| relies(&photos[i])) {
            *plan.relies_offline.entry(node).or_insert(0) += 1;
        }
    }
    plan
}

/// A copy space pressure may drop: a copy above its photo's target, or a
/// temp copy whose photo is safe elsewhere.
#[derive(Clone, Debug)]
pub struct Freeable {
    /// The file.
    pub id: ImageId,
    /// Its photo: the files of one photo (a RAW+JPEG pair) go together.
    pub photo: ImageId,
    /// Its virtual folder's path from the root; empty: none (or the root).
    pub folder: String,
    pub size: u64,
    /// When its photo was last touched (seconds since the epoch).
    pub touched: u64,
}

/// Which of `copies` to drop to free `need` bytes, in the order they go.
/// With `together` (`keep_folders_together`), whole virtual folders, the
/// least recently touched first (a folder is as recent as its latest
/// photo), ties by path; a photo in no folder goes on its own. Without,
/// photo by photo, the least recently touched first. A photo's files
/// always go together, and a folder is never cut short: once started it
/// is dropped whole, so a little more than `need` may be freed.
pub fn frees(copies: &[Freeable], need: u64, together: bool) -> Vec<ImageId> {
    // Each unit: (touched, key) and its files.
    let mut units: BTreeMap<(bool, String), (u64, Vec<&Freeable>)> = BTreeMap::new();
    for c in copies {
        let key = if together && !c.folder.is_empty() {
            (true, c.folder.clone())
        } else {
            (false, c.photo.hex())
        };
        let unit = units.entry(key).or_default();
        unit.0 = unit.0.max(c.touched);
        unit.1.push(c);
    }
    let mut order: Vec<_> = units.into_iter().collect();
    order.sort_by(|(ka, (ta, _)), (kb, (tb, _))| ta.cmp(tb).then_with(|| ka.cmp(kb)));
    let mut freed = 0u64;
    let mut out = Vec::new();
    for (_, (_, files)) in order {
        if freed >= need {
            break;
        }
        for f in files {
            freed += f.size;
            out.push(f.id);
        }
    }
    out
}

/// How long a copy on an offline node keeps counting after its last
/// verification, by default (`backup.offline_copy.max_age_days`,
/// `docs/design/network-backup.md`, section 13, decision 8).
pub const OFFLINE_COPY_MAX_AGE_DAYS: u64 = 30;

/// Other nodes' supports as placement sees them.
#[derive(Clone, Debug, Default)]
pub struct Network {
    /// Supports on nodes reached now, writable, with room: targets like
    /// a local disk, each with its node ([`Support::node`]).
    pub supports: Vec<Support>,
    /// Supports on nodes not reached now, with the node's name: never a
    /// target; a copy there counts while verified within `max_age`.
    pub offline: BTreeMap<VolumeId, String>,
    /// Seconds a copy on an offline node keeps counting after its last
    /// verification.
    pub max_age: u64,
    /// Photos this node holds that a reached node with a smaller vault id
    /// holds too (its `photo` document): that node places them, not this
    /// one, so two holders never place one photo twice.
    pub placed_elsewhere: BTreeSet<ImageId>,
    /// This node's own placement preference, for its local disks.
    pub own_placement: NodePlacement,
}

/// The supports of other nodes, from the shared library documents: each
/// `support` document whose owner is a known node's vault. A node
/// reached last time it was asked (`state: online`) offers its supports
/// as targets ([`candidate`]: a storage place, a class that
/// counts, room left under its quota as `used` measures it); an offline
/// node's are listed in [`Network::offline`]. Any number of nodes: each
/// known node counts the same. `own` is this node's vault id;
/// `max_age_days`: `backup.offline_copy.max_age_days`.
///
/// **Who places a photo several nodes hold.** Each node places only the
/// photos it holds a library copy of, and sends them itself. When
/// reached nodes hold the same photo too (their `photo` documents), the
/// one with the smallest vault id places it ([`Network::placed_elsewhere`]):
/// the first holder online, by a rule every node reads the same way. A
/// measure of the best-connected holder can replace it later.
///
/// # Errors
/// The vault's.
pub fn network<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: &Strategy,
    used: &BTreeMap<VolumeId, u64>,
    own: &str,
    max_age_days: u64,
) -> Result<Network, String> {
    let nodes = vault.known_nodes()?;
    let placements = node_placements(vault)?;
    let mut net = Network {
        max_age: max_age_days.saturating_mul(86_400),
        own_placement: placements.get(own).copied().unwrap_or_default(),
        ..Network::default()
    };
    let online = |vault_id: &str| {
        nodes
            .iter()
            .any(|(_, d)| d["vault_id"] == vault_id && reachable(d))
    };
    for (key, doc) in vault.shared_documents(helios_vault::shared::DOCS)? {
        if let Some(rest) = key.strip_prefix("photo\t") {
            let Some((hex, holder)) = rest.split_once('\t') else {
                continue;
            };
            if !own.is_empty()
                && holder < own
                && online(holder)
                && !doc["value"].is_null()
                && let Ok(id) = ImageId::from_hex(hex)
            {
                net.placed_elsewhere.insert(id);
            }
            continue;
        }
        let Some(id) = key.strip_prefix("support\t") else {
            continue;
        };
        let owner = doc["value"]["owner"].as_str().unwrap_or_default();
        let Some((node, about)) = nodes
            .iter()
            .find(|(_, d)| !owner.is_empty() && d["vault_id"] == owner)
        else {
            continue;
        };
        let Some(volume) = volumes.iter().find(|v| v.id.as_str() == id) else {
            continue;
        };
        if !reachable(about) {
            let name = about["name"].as_str().unwrap_or(node);
            net.offline.insert(volume.id.clone(), name.to_string());
            continue;
        }
        // Its free space is the other machine's to know: its quota alone.
        let far = Volume {
            free: None,
            ..volume.clone()
        };
        if let Some(mut support) = candidate(strategy, &far, used) {
            support.node = Some(node.clone());
            support.node_placement = placements.get(owner).copied().unwrap_or_default();
            net.supports.push(support);
        }
    }
    Ok(net)
}

/// The key of a known node's record naming the listening node through
/// which it was reached at its last ping, when not directly (a PC that
/// does not listen, calling in at a NAS).
pub const REACHABLE_VIA: &str = "reachable_via";

/// Whether the known node of record `doc` was reachable at its last
/// ping: online, or reached through a listening node it calls in at
/// ([`REACHABLE_VIA`]). Its supports are placement targets then.
pub fn reachable(doc: &serde_json::Value) -> bool {
    doc["state"] == "online" || doc[REACHABLE_VIA].as_str().is_some_and(|v| !v.is_empty())
}

/// A photo's counted copies once `net` is applied: a location on an
/// offline node's support verified longer ago than `net.max_age` (before
/// `now`) is left out, and counted in `stale`.
fn counted_copies(
    locations: &[Location],
    volumes: &[Volume],
    verified: Option<&BTreeMap<String, u64>>,
    net: &Network,
    now: u64,
    stale: &mut BTreeMap<String, u64>,
) -> Vec<levels::Copy> {
    let kept: Vec<Location> = locations
        .iter()
        .filter(|l| {
            let Some(node) = l.volume.as_ref().and_then(|v| net.offline.get(v)) else {
                return true;
            };
            let at = match (&l.volume, &l.rel_path) {
                (Some(v), Some(rel)) => verified
                    .and_then(|m| m.get(&strategy::copy_key(v, rel)))
                    .copied()
                    .unwrap_or(l.last_verified),
                _ => l.last_verified,
            };
            let fresh = now.saturating_sub(at) <= net.max_age;
            if !fresh {
                *stale.entry(node.clone()).or_insert(0) += 1;
            }
            fresh
        })
        .cloned()
        .collect();
    strategy::level_copies(&kept, volumes, verified)
}

/// Each photo's virtual folder, as the names of its path from the root:
/// the first folder it was linked to (the smallest id), the root left
/// out. A photo in no folder is not listed.
///
/// # Errors
/// The vault's.
pub fn folder_names<S: Store>(vault: &Vault<S>) -> Result<BTreeMap<ImageId, Vec<String>>, String> {
    let tree = vault.vfolder_tree()?;
    let mut first: BTreeMap<ImageId, helios_vault::vfolders::FolderId> = BTreeMap::new();
    // By folder id: each photo keeps the first folder it meets.
    for (folder, photos) in vault.vfolder_links()? {
        if folder == helios_vault::vfolders::ROOT {
            continue;
        }
        for photo in photos {
            first.entry(photo).or_insert(folder);
        }
    }
    Ok(first
        .into_iter()
        .map(|(photo, folder)| {
            let names = tree
                .path(folder)
                .split('/')
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect();
            (photo, names)
        })
        .collect())
}

/// The library's placement now: each photo against its rule in
/// `strategy`, the supports plugged in with their room ([`supports`],
/// [`strategy::usage`]), placed ([`place`]).
pub fn plan<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: &Strategy,
) -> Result<Plan, String> {
    plan_across(vault, volumes, strategy, &Network::default(), 0)
}

/// [`plan`] across the nodes: `net`'s supports on reached nodes are
/// targets beside the local ones, in one order (protected first, then
/// preferred); a copy on an offline node counts while verified within
/// `net.max_age` of `now`. The plan says which targets are on which node
/// and where it relies on an offline node.
///
/// An alternative's `distinct_nodes` is honoured: a copy it still needs
/// on another node goes to a support whose node holds none yet.
///
/// # Errors
/// The vault's.
pub fn plan_across<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: &Strategy,
    net: &Network,
    now: u64,
) -> Result<Plan, String> {
    let rules = strategy.rules();
    let root = import::library_root(vault)?;
    let verified = strategy::verified(vault)?;
    let mut stale = BTreeMap::new();
    let spool = crate::temp::Spool::load(vault)?;
    let folders = if strategy.keep_folders_together {
        folder_names(vault)?
    } else {
        BTreeMap::new()
    };
    let mut photos: Vec<Photo> = strategy::photo_levels(vault, volumes, strategy)?
        .into_iter()
        .map(|(id, p)| {
            // A copy on temp counts for nothing, wherever the temp folder
            // sits.
            let on_temp = p.locations.iter().any(|l| spool.holds(&l.path));
            let locations = if on_temp {
                crate::temp::counted(&p.locations, &spool)
            } else {
                p.locations.clone()
            };
            let waiting =
                on_temp && crate::temp::is_waiting(&p.locations, &spool, root.as_deref(), volumes);
            // A file whose only copy here waits on temp is placed as if
            // asked: the temp copy is its original, and it leaves only
            // once copied elsewhere.
            let asked = levels::Asked {
                minimum: p.asked.minimum || waiting,
                target: p.asked.target,
            };
            Photo {
                id,
                photo: p.photo,
                size: p.size,
                asked,
                source: library_copy(&p.locations, root.as_deref(), &spool, volumes).is_some()
                    && !net.placed_elsewhere.contains(&id),
                rule: rules[p.rule].clone(),
                copies: if net.offline.is_empty() && !on_temp {
                    p.copies
                } else {
                    counted_copies(&locations, volumes, verified.get(&id), net, now, &mut stale)
                },
                waiting,
                folder: folders
                    .get(&p.photo)
                    .or_else(|| folders.get(&id))
                    .cloned()
                    .unwrap_or_default(),
            }
        })
        .collect();
    // The photos waiting on temp first: they are leaving.
    photos.sort_by_key(|p| !p.waiting);
    let used = strategy::usage(vault)?;
    let mut targets = supports(strategy, volumes, &used);
    for t in &mut targets {
        t.node_placement = net.own_placement;
    }
    targets.extend(net.supports.iter().cloned());
    order(&mut targets);
    let nodes: BTreeMap<VolumeId, String> = targets
        .iter()
        .filter_map(|s| Some((s.volume.id.clone(), s.node.clone()?)))
        .collect();
    // The drives of the offline nodes' supports: what the plan leans on.
    let far: BTreeMap<String, &String> = net
        .offline
        .iter()
        .filter_map(|(id, name)| {
            let v = volumes.iter().find(|v| &v.id == id)?;
            Some((strategy::drive_of(v), name))
        })
        .collect();
    let mut plan = place_all(photos, targets, strategy.keep_folders_together, |photo| {
        if !photo.asked.minimum {
            return None;
        }
        let near: Vec<levels::Copy> = photo
            .copies
            .iter()
            .filter(|c| !far.contains_key(&c.drive))
            .cloned()
            .collect();
        if levels::meets(&photo.rule.minimum, &near)
            || !levels::meets(&photo.rule.minimum, &photo.copies)
        {
            return None;
        }
        photo
            .copies
            .iter()
            .find_map(|c| far.get(&c.drive).map(|n| (*n).clone()))
    });
    plan.nodes = nodes;
    plan.stale_offline = stale;
    Ok(plan)
}

/// Where a catalogue snapshot (`id`, `size` bytes) goes: placed like a
/// photo, against the strategy's catalogue rule
/// ([`Strategy::catalogue_rule`]), on the local supports plugged in and
/// the reached nodes' ones (`net`), in one order (protected first). The
/// snapshot beside the catalogue counts for nothing: it shares the
/// catalogue's disk.
pub fn plan_catalogue(
    strategy: &Strategy,
    volumes: &[Volume],
    used: &BTreeMap<VolumeId, u64>,
    net: &Network,
    id: ImageId,
    size: u64,
) -> Plan {
    let mut targets = supports(strategy, volumes, used);
    for t in &mut targets {
        t.node_placement = net.own_placement;
    }
    targets.extend(net.supports.iter().cloned());
    order(&mut targets);
    let nodes: BTreeMap<VolumeId, String> = targets
        .iter()
        .filter_map(|s| Some((s.volume.id.clone(), s.node.clone()?)))
        .collect();
    let snapshot = Photo {
        id,
        photo: id,
        size,
        rule: strategy.catalogue_rule(),
        asked: levels::Asked::ALL,
        copies: Vec::new(),
        source: true,
        waiting: false,
        folder: Vec::new(),
    };
    let mut plan = place(vec![snapshot], targets);
    plan.nodes = nodes;
    plan
}

/// Keeps one backup run at a time: a run asked while one goes on is
/// dropped (the one going on catches up).
#[derive(Default)]
pub struct Gate(AtomicBool);

impl Gate {
    /// An open gate.
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// Runs `f` unless a run holds the gate.
    pub fn run<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        struct Open<'a>(&'a AtomicBool);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        if self.0.swap(true, Ordering::SeqCst) {
            return None;
        }
        let _open = Open(&self.0);
        Some(f())
    }
}

/// What happened to one image.
enum Done {
    Copied,
    Verified,
    Skipped,
}

/// Where a photo's library copy is: its present file and its path in the
/// library (what the backup copy is placed under).
fn library_copy(
    locations: &[Location],
    root: Option<&Path>,
    temp: &crate::temp::Spool,
    volumes: &[Volume],
) -> Option<(PathBuf, PathBuf)> {
    let present = || locations.iter().filter(|l| l.present() && l.path.is_file());
    if let Some(root) = root
        && let Some(l) = present().find(|l| l.path.starts_with(root))
    {
        let rel = l.path.strip_prefix(root).ok()?.to_path_buf();
        return Some((l.path.clone(), rel));
    }
    // A photo waiting on temp: sent from there, filed by its virtual
    // folder as it would be in the library folder.
    if let Some(l) = present().find_map(|l| {
        let top = temp.folder_of(&l.path)?;
        Some((
            l.path.clone(),
            l.path.strip_prefix(&top.path).ok()?.to_path_buf(),
        ))
    }) {
        return Some(l);
    }
    // A referenced photo: its copy on a library volume or a storage
    // place, never a card's; filed by its path there, a copy in the old
    // `Helios Backup/` folder by its path inside it.
    present().find_map(|l| {
        let volume = volumes.iter().find(|v| Some(&v.id) == l.volume.as_ref())?;
        let library = (volume.roles.contains(&Role::Library) || volume.is_storage())
            && !volume.is_card()
            && !volume.roles.contains(&Role::Ingest);
        library.then(|| Some((l.path.clone(), source_relative(l.rel_path.as_deref()?))))?
    })
}

/// A copy's path relative to its source root, as a copy elsewhere mirrors
/// it: `rel`, out of the old `Helios Backup/` or `Helios Archive/` folder
/// when it lies in one.
pub fn source_relative(rel: &Path) -> PathBuf {
    [strategy::BACKUP_FOLDER, strategy::ARCHIVE_FOLDER]
        .iter()
        .find_map(|f| rel.strip_prefix(f).ok())
        .filter(|r| r.components().next().is_some())
        .unwrap_or(rel)
        .to_path_buf()
}

/// Whether one of `locations` is a verified copy on `dest`'s drive.
fn on_drive(
    locations: &[Location],
    volumes: &[Volume],
    verified: Option<&BTreeMap<String, u64>>,
    dest: &Volume,
) -> bool {
    let drive = strategy::drive_of(dest);
    locations.iter().any(|l| {
        let (Some(id), Some(rel)) = (&l.volume, &l.rel_path) else {
            return false;
        };
        l.presence != Presence::Missing
            && volumes
                .iter()
                .any(|v| &v.id == id && strategy::drive_of(v) == drive)
            && verified.is_some_and(|v| v.contains_key(&strategy::copy_key(id, rel)))
    })
}

/// The images `strategy` still needs a copy of on `dest`: below it, and
/// with no verified copy on `dest`'s drive yet.
pub fn pending<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: &Strategy,
    dest: &Volume,
) -> Result<Vec<ImageId>, String> {
    let verified = strategy::verified(vault)?;
    Ok(strategy::statuses(vault, volumes, Some(strategy))?
        .into_iter()
        .filter(|(id, (status, locations))| {
            strategy.needs(status, dest) && !on_drive(locations, volumes, verified.get(id), dest)
        })
        .map(|(id, _)| id)
        .collect())
}

/// The destination as plugged in now: `None` while it is not.
fn plugged(mounted: &dyn Volumes, dest: &VolumeId) -> Option<PathBuf> {
    mounted
        .volumes()
        .into_iter()
        .find(|v| &v.id == dest)
        .and_then(|v| v.mount)
}

fn modified_secs(path: &Path) -> Result<(u64, u64), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// The state of one backup.
struct Run<'a, S: Store> {
    vault: &'a Vault<S>,
    dest: Volume,
    root: Option<PathBuf>,
    strategy: Option<Strategy>,
    now: u64,
    stop: Arc<AtomicBool>,
    cancel: Option<Arc<AtomicBool>>,
    job: String,
    report: Report,
}

impl<S: Store> Run<'_, S> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
            || self
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// Copies one image to the destination mounted at `mount`.
    fn image(&mut self, id: &ImageId, mount: &Path) -> Result<Done, String> {
        let volumes = registry::known(self.vault)?;
        let locations = self.vault.locations(id)?;
        let verified = strategy::verified(self.vault)?;
        let dest = Volume {
            mount: Some(mount.to_path_buf()),
            ..self.dest.clone()
        };
        if on_drive(&locations, &volumes, verified.get(id), &dest) {
            return Ok(Done::Skipped);
        }
        if let Some(s) = self.strategy.as_ref().filter(|s| !s.has_rules()) {
            let status = strategy::status(&locations, &volumes, verified.get(id), Some(s));
            if !s.needs(&status, &dest) {
                return Ok(Done::Skipped);
            }
        }
        let (src, in_library) = library_copy(
            &locations,
            self.root.as_deref(),
            &crate::temp::Spool::load(self.vault)?,
            &volumes,
        )
        .ok_or_else(|| format!("{}: no library copy at hand", id.hex()))?;
        let target = strategy::copy_path(mount, &in_library);
        strategy::may_write(&dest, &target)?;
        let dir = target.parent().ok_or("a copy needs a folder")?;
        let name = target.file_name().ok_or("a copy needs a name")?;
        // The part lies in the copy's own folder, hidden: its rename is
        // atomic, and a scan passes over it.
        let part = Part(dir.join(format!(
            ".{}.helios-part-{}-{}",
            name.to_string_lossy(),
            std::process::id(),
            self.job
        )));
        strategy::may_write(&dest, &part.0)?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let (stop, cancel) = (self.stop.clone(), self.cancel.clone());
        let stopped = move || {
            stop.load(Ordering::SeqCst) || cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
        };
        let read = import::stage(&src, &part.0, &mut self.report.read, &stopped)?;
        if read != *id {
            return Err(format!(
                "{}: the library copy no longer matches its hash",
                src.display()
            ));
        }
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image");
        let ext = target.extension().and_then(|e| e.to_str()).unwrap_or("");
        let (placed, copied) = import::place_numbered(&part.0, dir, stem, ext, id)?;
        let rel = placed
            .strip_prefix(mount)
            .map_err(|_| format!("{}: outside its volume", placed.display()))?
            .to_path_buf();
        let (size, modified) = modified_secs(&placed)?;
        let location = Location {
            path: placed.clone(),
            size,
            modified,
            last_verified: self.now,
            volume: Some(self.dest.id.clone()),
            rel_path: Some(rel.clone()),
            presence: Presence::Present,
        };
        self.vault.update_locations(&[(*id, placed, location)])?;
        strategy::record_verified(self.vault, id, &self.dest.id, &rel, self.now)?;
        Ok(if copied { Done::Copied } else { Done::Verified })
    }
}

/// Backs up `images` to the volume `destination`, as a job on `jobs`
/// (kind `backup`); `mounted` says what is plugged in now. Cancelled (the
/// job's cancel or `cancel`), it stops before its next image.
pub fn backup<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    destination: &VolumeId,
    images: &[ImageId],
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Report, String> {
    let id = format!("backup-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let known = registry::merged(vault, &mounted.volumes())?;
    let title = |name: &str| format!("Back up to {name}");
    let checked = known
        .iter()
        .find(|v| &v.id == destination)
        .ok_or_else(|| format!("no volume {destination}"))
        .and_then(|dest| {
            strategy::may_store_on(dest)?;
            if dest.identified_by == helios_storage::Identity::Weak {
                return Err(format!(
                    "{}: known only by its label and size, a copy there would not count (mark the disk first)",
                    dest.name
                ));
            }
            Ok(dest.clone())
        });
    let dest = match checked {
        Ok(d) => d,
        Err(e) => {
            jobs.start(Start::new(&id, &title(destination.as_str()), KIND))
                .failed(&e);
            return Err(e);
        }
    };
    let total = images.len() as u64;
    let job = jobs.start(Start::new(&id, &title(&dest.name), KIND).total(total));
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        job.on_cancel(move || stop.store(true, Ordering::SeqCst));
    }
    let mut run = Run {
        vault,
        root: import::library_root(vault)?,
        strategy: strategy::load(vault, &Scope::Library)?,
        dest,
        now,
        stop,
        cancel,
        job: id.clone(),
        report: Report {
            destination: Some(destination.clone()),
            ..Report::default()
        },
    };
    let mut last_mount = None;
    for (done, image) in images.iter().enumerate() {
        if run.stopped() {
            break;
        }
        job.progress(
            Progress::new()
                .counts(done as u64, total)
                .item(&image.hex()[..12])
                .failed(run.report.failed)
                .skipped(run.report.skipped),
        );
        let mut outcome = Err(String::new());
        while !run.stopped() {
            let mut mount = plugged(mounted, destination);
            if mount.is_none() {
                // The destination went away: wait for it rather than fail
                // every image left.
                job.paused(&format!("Plug in {} to go on", run.dest.name));
                while mount.is_none() && !run.stopped() {
                    std::thread::sleep(POLL);
                    mount = plugged(mounted, destination);
                }
                if run.stopped() {
                    break;
                }
                job.resumed();
                job.log(format!("{} is back", run.dest.name));
            }
            let Some(at) = mount else { break };
            outcome = run.image(image, &at);
            last_mount = Some(at);
            // An image that failed as the destination went away is tried
            // again once it is back.
            if outcome.is_ok() || plugged(mounted, destination).is_some() {
                break;
            }
        }
        if run.stopped() && outcome.is_err() {
            break;
        }
        run.report.images += 1;
        match outcome {
            Ok(Done::Copied) => run.report.copied += 1,
            Ok(Done::Verified) => run.report.verified += 1,
            Ok(Done::Skipped) => run.report.skipped += 1,
            Err(e) => {
                run.report.failed += 1;
                job.item_failed(&image.hex(), &e);
            }
        }
    }
    if run.stopped() && run.report.images < total {
        run.report.cancelled = true;
        job.log(format!(
            "cancelled after {} of {total} photos",
            run.report.images
        ));
        job.cancelled();
        return Ok(run.report);
    }
    job.progress(
        Progress::new()
            .counts(total, total)
            .failed(run.report.failed)
            .skipped(run.report.skipped),
    );
    job.log(format!(
        "{} copied, {} found there and verified, {} not needed, {} failed",
        run.report.copied, run.report.verified, run.report.skipped, run.report.failed
    ));
    // Where the copies are: the Activity focus offers the folder.
    match &last_mount {
        Some(mount) => job.finished_result(serde_json::json!({
            "folder": mount,
        })),
        None => job.finished(),
    }
    Ok(run.report)
}

/// Backs up what is below the library's strategy, on `trigger`, to each
/// destination plugged in: one job per destination with photos to copy.
/// Nothing runs without a strategy, or when it does not run on `trigger`;
/// by hand, those are errors to show.
pub fn run<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    trigger: Trigger,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<Report>, String> {
    run_across(vault, jobs, mounted, trigger, now, cancel, None)
}

/// [`run`] across the nodes, when `across` is given: with a strategy with
/// rules, the supports of reached nodes are targets too
/// ([`plan_across`]), each copy there sent by `across.push`.
pub fn run_across<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    trigger: Trigger,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
    across: Option<&Across<'_>>,
) -> Result<Vec<Report>, String> {
    let by_hand = trigger == Trigger::ByHand;
    let Some(strategy) = strategy::load(vault, &Scope::Library)? else {
        return if by_hand {
            Err("no backup strategy set: choose one on the Storage page".into())
        } else {
            Ok(Vec::new())
        };
    };
    if !strategy.runs_on(trigger) {
        return Ok(Vec::new());
    }
    let volumes = registry::merged(vault, &mounted.volumes())?;
    if strategy.has_rules() {
        let plan_now = || -> Result<(Plan, Network), String> {
            Ok(match across {
                Some(a) => {
                    let used = strategy::usage(vault)?;
                    let net = network(vault, &volumes, &strategy, &used, &a.own, a.max_age_days)?;
                    (plan_across(vault, &volumes, &strategy, &net, now)?, net)
                }
                None => (plan(vault, &volumes, &strategy)?, Network::default()),
            })
        };
        let (mut plan, mut net) = plan_now()?;
        // Short of room: the Library trash is purged first, the oldest
        // first, before any copy of a live photo is given up.
        if plan.shortfall.bytes > 0 {
            let bin = crate::trash::bin();
            let purged =
                crate::photo_trash::make_room(vault, plan.shortfall.bytes, &*bin, "space", now)?;
            if !purged.images.is_empty() {
                log::info!(
                    "short of room: {} trashed photos purged, {} bytes",
                    purged.images.len(),
                    purged.bytes
                );
                (plan, net) = plan_now()?;
            }
        }
        let to = Targets {
            mounted,
            volumes: &volumes,
            push: across.map(|a| a.push),
        };
        let reports = run_plan(vault, jobs, &to, &plan, by_hand, now, cancel)?;
        // What left temp for good is freed there, through the copy
        // quorum the trash uses: never below a minimum, never on the
        // strength of an offline node's copy.
        let spool = crate::temp::Spool::load(vault)?;
        let window = helios_storage::quorum::Window {
            now,
            max_age: net.max_age,
        };
        let freed =
            crate::temp::release_with(vault, &spool, &volumes, &strategy, &net.offline, window)?;
        if freed > 0 {
            log::info!("temporary support: {freed} photos left this machine, their files freed");
        }
        return Ok(reports);
    }
    let dests = strategy::destinations_online(&strategy, &volumes);
    if dests.is_empty() && by_hand {
        return Err("no storage place of the strategy is plugged in".into());
    }
    let mut reports = Vec::new();
    for dest in dests {
        let todo = pending(vault, &volumes, &strategy, &dest)?;
        if todo.is_empty() {
            continue;
        }
        reports.push(backup(
            vault,
            jobs,
            mounted,
            &dest.id,
            &todo,
            now,
            cancel.clone(),
        )?);
        if reports.last().is_some_and(|r| r.cancelled) {
            break;
        }
    }
    Ok(reports)
}

/// Where a run's copies go: the disks plugged in here, the volumes
/// known, and how a copy reaches another node.
struct Targets<'a> {
    mounted: &'a dyn Volumes,
    volumes: &'a [Volume],
    push: Option<&'a dyn Push>,
}

/// Makes the copies of `plan`: one job per support, the minimum's first;
/// a support on another node through `to.push` (skipped without it).
/// Each report carries the plan's shortfall and where it relies on an
/// offline node.
fn run_plan<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    to: &Targets<'_>,
    plan: &Plan,
    by_hand: bool,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<Report>, String> {
    let short = (plan.shortfall != Shortfall::default()).then_some(plan.shortfall);
    if plan.minimum.is_empty()
        && plan.target.is_empty()
        && by_hand
        && let Some(s) = short
    {
        return Err(format!(
            "{} photos below their minimum: no safe support has room ({} bytes missing)",
            s.photos, s.bytes
        ));
    }
    let mut reports = Vec::new();
    for (dest, todo) in plan.minimum.iter().chain(&plan.target) {
        let mut report = match (plan.nodes.get(dest), to.push) {
            (Some(node), Some(push)) => {
                let Some(volume) = to.volumes.iter().find(|v| &v.id == dest) else {
                    continue;
                };
                let send = ToNode {
                    push,
                    node,
                    dest: volume,
                };
                backup_to_node(vault, jobs, &send, todo, now, cancel.clone())?
            }
            (Some(_), None) => continue,
            (None, _) => backup(vault, jobs, to.mounted, dest, todo, now, cancel.clone())?,
        };
        report.shortfall = short;
        report.relies_offline.clone_from(&plan.relies_offline);
        report.stale_offline.clone_from(&plan.stale_offline);
        report.splits.clone_from(&plan.splits);
        let stop = report.cancelled;
        reports.push(report);
        if stop {
            break;
        }
    }
    Ok(reports)
}

/// A copy another node made and verified, as [`Push::push`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    /// Its path on the node's support.
    pub path: PathBuf,
    /// Its place here: the location this vault records
    /// (`helios-node:<vault id>/<support>/<path>`).
    pub place: PathBuf,
    /// Bytes sent; none when the node held it already.
    pub sent: u64,
    /// Whether the node held it already.
    pub already: bool,
}

/// How a copy reaches another node: `helios_node_core` sends it over
/// the node's object link, resumable, and the node verifies and records
/// it before answering.
pub trait Push {
    /// Sends `file` to the known node `node`, as a copy on its storage
    /// place `support` at `path`: its path relative to its source root,
    /// which the node mirrors there.
    ///
    /// # Errors
    /// The node cannot be reached or refused.
    fn push(
        &self,
        node: &str,
        support: &VolumeId,
        path: &Path,
        file: &Path,
    ) -> Result<Pushed, String>;
}

/// What a run across the nodes needs: how a copy reaches a node, and how
/// long an offline node's copy keeps counting.
pub struct Across<'a> {
    pub push: &'a dyn Push,
    /// This node's vault id.
    pub own: String,
    /// `backup.offline_copy.max_age_days`.
    pub max_age_days: u64,
}

/// One support on another node, and how to reach it.
struct ToNode<'a> {
    push: &'a dyn Push,
    node: &'a str,
    dest: &'a Volume,
}

/// Backs up `images` to the support `send.dest` on another node, as a
/// job on `jobs` (kind `backup`): each sent from its library copy
/// ([`Push::push`]), then recorded here as a verified copy on that
/// support. A photo with a verified copy there already is skipped; one
/// that fails is counted and the next tried.
fn backup_to_node<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    send: &ToNode<'_>,
    images: &[ImageId],
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Report, String> {
    let id = format!("backup-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let dest = send.dest;
    let node_name = vault
        .known_node(send.node)?
        .and_then(|d| d["name"].as_str().map(str::to_string))
        .unwrap_or_else(|| send.node.to_string());
    let total = images.len() as u64;
    let title = format!("Back up to {} on {node_name}", dest.name);
    let job = jobs.start(Start::new(&id, &title, KIND).total(total));
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        job.on_cancel(move || stop.store(true, Ordering::SeqCst));
    }
    let stopped =
        || stop.load(Ordering::SeqCst) || cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst));
    let root = import::library_root(vault)?;
    let mut report = Report {
        destination: Some(dest.id.clone()),
        node: Some(node_name.clone()),
        ..Report::default()
    };
    for (done, image) in images.iter().enumerate() {
        if stopped() {
            report.cancelled = true;
            break;
        }
        job.progress(
            Progress::new()
                .counts(done as u64, total)
                .item(&image.hex()[..12])
                .failed(report.failed)
                .skipped(report.skipped),
        );
        report.images += 1;
        match copy_to_node(vault, send, root.as_deref(), image, now) {
            Ok((Done::Copied, sent)) => {
                report.copied += 1;
                report.sent += sent;
            }
            Ok((Done::Verified, _)) => report.verified += 1,
            Ok((Done::Skipped, _)) => report.skipped += 1,
            Err(e) => {
                report.failed += 1;
                job.item_failed(&image.hex(), &e);
            }
        }
    }
    if report.cancelled {
        job.log(format!(
            "cancelled after {} of {total} photos",
            report.images
        ));
        job.cancelled();
        return Ok(report);
    }
    job.progress(
        Progress::new()
            .counts(total, total)
            .failed(report.failed)
            .skipped(report.skipped),
    );
    job.log(format!(
        "{node_name}: {} copied ({} bytes sent), {} held there already, {} not needed, {} failed",
        report.copied, report.sent, report.verified, report.skipped, report.failed
    ));
    job.finished();
    Ok(report)
}

/// Sends one photo to `send.dest` and records the verified copy here:
/// what happened, and the bytes sent.
fn copy_to_node<S: Store>(
    vault: &Vault<S>,
    send: &ToNode<'_>,
    root: Option<&Path>,
    image: &ImageId,
    now: u64,
) -> Result<(Done, u64), String> {
    let volumes = registry::known(vault)?;
    let locations = vault.locations(image)?;
    let verified = strategy::verified(vault)?;
    if on_drive(&locations, &volumes, verified.get(image), send.dest) {
        return Ok((Done::Skipped, 0));
    }
    let (src, in_library) = library_copy(
        &locations,
        root,
        &crate::temp::Spool::load(vault)?,
        &volumes,
    )
    .ok_or_else(|| format!("{}: no library copy at hand", image.hex()))?;
    // The node files it in its storage folder, mirroring ours.
    let path = in_library;
    let pushed = send.push.push(send.node, &send.dest.id, &path, &src)?;
    let location = Location {
        path: pushed.place.clone(),
        size: vault.image(image)?.map_or(0, |i| i.size),
        modified: 0,
        last_verified: now,
        volume: Some(send.dest.id.clone()),
        rel_path: Some(pushed.path.clone()),
        presence: Presence::Present,
    };
    vault.know_remote_copy(image, &location)?;
    strategy::record_verified(vault, image, &send.dest.id, &pushed.path, now)?;
    let done = if pushed.already {
        Done::Verified
    } else {
        Done::Copied
    };
    Ok((done, pushed.sent))
}

/// After an import: backs up when the strategy runs on import and the
/// import brought photos in (not when it was cancelled). `cancel` stops
/// it as [`run`]'s does.
pub fn after_import<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    imported: &import::Report,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<Report>, String> {
    after_import_across(vault, jobs, mounted, imported, now, cancel, None)
}

/// [`after_import`] across the nodes, as [`run_across`].
pub fn after_import_across<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    imported: &import::Report,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
    across: Option<&Across<'_>>,
) -> Result<Vec<Report>, String> {
    if imported.cancelled || imported.added + imported.located == 0 {
        return Ok(Vec::new());
    }
    run_across(vault, jobs, mounted, Trigger::OnImport, now, cancel, across)
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_storage::{Identity, SupportClass::*, VolumeKind, detect};

    fn support(id: &str, class: SupportClass, node: Option<&str>, preferred: bool) -> Support {
        Support {
            volume: Volume {
                id: VolumeId(id.into()),
                identified_by: Identity::Uuid,
                kind: VolumeKind::External,
                ..detect::weak(id, None)
            },
            class,
            preferred,
            room: Some(100),
            node: node.map(str::to_string),
            node_placement: NodePlacement::Normal,
        }
    }

    fn photo(byte: u8) -> Photo {
        let id = ImageId::from_hex(&format!("{byte:02x}").repeat(32)).unwrap();
        Photo {
            id,
            photo: id,
            size: 10,
            rule: levels::Rule {
                name: "Default".into(),
                query: String::new(),
                minimum: vec![
                    levels::Alternative::of(&[(Normal, 2)]),
                    levels::Alternative::of(&[(Protected, 1)]),
                ],
                target: vec![levels::Alternative::of(&[(Normal, 1), (Protected, 1)])],
                contents: levels::LevelContents::default(),
            },
            asked: levels::Asked::ALL,
            copies: vec![levels::Copy::new("laptop-disk", Normal, false)],
            source: true,
            waiting: false,
            folder: Vec::new(),
        }
    }

    /// Three nodes: this laptop's second disk, a desktop's disk and a
    /// NAS's protected pool. The NAS takes the copy; with the NAS at its
    /// room, the desktop's preferred disk before the laptop's own.
    #[test]
    fn placement_picks_among_the_supports_of_several_nodes() {
        let mut all = vec![
            support("laptop-2", Normal, None, false),
            support("desk-1", Normal, Some("node-desktop"), true),
            support("nas-pool", Protected, Some("node-nas"), false),
        ];
        order(&mut all);
        let plan = place(vec![photo(1)], all.clone());
        assert_eq!(
            plan.minimum,
            vec![(VolumeId("nas-pool".into()), vec![photo(1).id])]
        );
        assert!(plan.target.is_empty(), "{plan:?}");

        all.iter_mut()
            .filter(|s| s.class == Protected)
            .for_each(|s| s.room = Some(5));
        let plan = place(vec![photo(2)], all);
        assert_eq!(
            plan.minimum,
            vec![(VolumeId("desk-1".into()), vec![photo(2).id])]
        );
        assert_eq!(plan.shortfall, Shortfall::default());
    }

    /// A laptop (`avoid`), a desktop PC and a NAS: the NAS first, then
    /// the PC, never the laptop while the others have room; the laptop
    /// only when nothing else can meet the minimum, never for the target.
    #[test]
    fn an_avoided_node_takes_a_copy_only_when_nothing_else_meets_the_minimum() {
        let laptop = Support {
            node_placement: NodePlacement::Avoid,
            preferred: true,
            ..support("laptop-2", Normal, None, true)
        };
        let pc = support("pc-1", Normal, Some("node-pc"), false);
        let nas = support("nas-pool", Protected, Some("node-nas"), false);
        let mut all = vec![laptop.clone(), pc.clone(), nas.clone()];
        order(&mut all);
        let ids: Vec<&str> = all.iter().map(|s| s.volume.id.as_str()).collect();
        assert_eq!(ids, ["nas-pool", "pc-1", "laptop-2"]);
        let plan = place(vec![photo(3)], all.clone());
        assert_eq!(
            plan.minimum,
            vec![(VolumeId("nas-pool".into()), vec![photo(3).id])]
        );

        // The NAS full: the PC.
        let full = |mut s: Support| {
            s.room = Some(5);
            s
        };
        let mut all = vec![laptop.clone(), pc.clone(), full(nas.clone())];
        order(&mut all);
        let plan = place(vec![photo(4)], all);
        assert_eq!(
            plan.minimum,
            vec![(VolumeId("pc-1".into()), vec![photo(4).id])]
        );

        // Both full: the laptop, for the minimum only.
        let mut all = vec![laptop, full(pc), full(nas)];
        order(&mut all);
        let plan = place(vec![photo(5)], all);
        assert_eq!(
            plan.minimum,
            vec![(VolumeId("laptop-2".into()), vec![photo(5).id])]
        );
        assert!(plan.target.is_empty(), "never toward the target: {plan:?}");
        assert_eq!(plan.shortfall, Shortfall::default());
    }

    /// `photo(byte)` in the virtual folder `path`.
    fn photo_in(byte: u8, path: &str) -> Photo {
        Photo {
            folder: path.split('/').map(str::to_string).collect(),
            ..photo(byte)
        }
    }

    /// Two protected supports: `small` first (preferred), `big` after.
    fn two_pools(small: u64, big: u64) -> Vec<Support> {
        let mut all = vec![
            Support {
                room: Some(small),
                ..support("pool-a", Protected, None, true)
            },
            Support {
                room: Some(big),
                ..support("pool-b", Protected, None, false)
            },
        ];
        order(&mut all);
        all
    }

    /// Where each photo's copy went, by support id.
    fn placed(plan: &Plan) -> BTreeMap<ImageId, String> {
        plan.minimum
            .iter()
            .chain(&plan.target)
            .flat_map(|(v, ids)| ids.iter().map(move |id| (*id, v.as_str().to_string())))
            .collect()
    }

    /// A folder of three photos (30 bytes): the preferred support has
    /// room for two only, so the folder goes whole to the other one;
    /// photo by photo (`keep_folders_together` off), it is parted as
    /// before, two on the first support, the third on the next.
    #[test]
    fn a_folder_goes_whole_to_the_support_that_fits_it() {
        let folder = || {
            (1..=3)
                .map(|b| photo_in(b, "2024/Japan"))
                .collect::<Vec<_>>()
        };
        let plan = place(folder(), two_pools(25, 100));
        let at = placed(&plan);
        assert_eq!(at.len(), 3, "{plan:?}");
        assert!(at.values().all(|v| v == "pool-b"), "{at:?}");
        assert!(plan.splits.is_empty(), "{plan:?}");
        assert_eq!(plan.shortfall, Shortfall::default());

        let plan = place_with(folder(), two_pools(25, 100), false);
        let at = placed(&plan);
        assert_eq!(at[&photo(1).id], "pool-a");
        assert_eq!(at[&photo(2).id], "pool-a");
        assert_eq!(at[&photo(3).id], "pool-b");
        assert!(plan.splits.is_empty(), "off: nothing to report");
    }

    /// `2024` holds two sub-folders of 20 bytes each: no support (25
    /// each) takes the 40 bytes whole, so it splits along its
    /// sub-folders, each whole on its own support. A sub-folder alone too
    /// big for any support parts its photos, the last resort; both splits
    /// are reported.
    #[test]
    fn a_folder_too_big_for_any_support_splits_by_sub_folder_first() {
        let photos = vec![
            photo_in(1, "2024/a"),
            photo_in(2, "2024/a"),
            photo_in(3, "2024/b"),
            photo_in(4, "2024/b"),
        ];
        let plan = place(photos, two_pools(25, 25));
        let at = placed(&plan);
        assert_eq!(at.len(), 4, "{plan:?}");
        assert_eq!(at[&photo(1).id], at[&photo(2).id]);
        assert_eq!(at[&photo(3).id], at[&photo(4).id]);
        assert_ne!(at[&photo(1).id], at[&photo(3).id]);
        assert_eq!(
            plan.splits,
            vec![Split {
                folder: "2024".into(),
                by: SplitBy::SubFolders
            }]
        );

        let leaf: Vec<Photo> = (1..=3).map(|b| photo_in(b, "2024/c")).collect();
        let plan = place(leaf, two_pools(25, 25));
        assert_eq!(placed(&plan).len(), 3, "{plan:?}");
        // `2024` holds only `c`: it splits by sub-folder, then `c` by photo.
        assert_eq!(
            plan.splits,
            vec![
                Split {
                    folder: "2024".into(),
                    by: SplitBy::SubFolders
                },
                Split {
                    folder: "2024/c".into(),
                    by: SplitBy::Photos
                },
            ]
        );
    }

    /// A RAW+JPEG pair (two files of one photo) in a folder parted photo
    /// by photo still goes whole to one support; so it does with the
    /// setting off.
    #[test]
    fn a_pair_stays_on_one_support_whether_folders_are_kept_or_not() {
        let raw = photo_in(1, "2024/c");
        let jpeg = Photo {
            id: photo(2).id,
            photo: raw.id,
            ..raw.clone()
        };
        for together in [true, false] {
            let photos = vec![raw.clone(), jpeg.clone(), photo_in(3, "2024/c")];
            let plan = place_with(photos, two_pools(25, 25), together);
            let at = placed(&plan);
            assert_eq!(at.len(), 3, "{plan:?}");
            assert_eq!(at[&raw.id], at[&jpeg.id], "together: {together}");
            assert_ne!(at[&raw.id], at[&photo(3).id], "together: {together}");
        }
    }

    fn freeable(byte: u8, photo_byte: u8, folder: &str, touched: u64) -> Freeable {
        Freeable {
            id: photo(byte).id,
            photo: photo(photo_byte).id,
            folder: folder.into(),
            size: 10,
            touched,
        }
    }

    /// Space freed by whole folders, the least recently touched first,
    /// never cut short; a pair's files together. Off: photo by photo.
    #[test]
    fn frees_drop_whole_folders_least_recently_touched_first() {
        let copies = vec![
            freeable(1, 1, "2023/new", 300),
            freeable(2, 2, "2023/old", 100),
            freeable(3, 3, "2023/old", 150),
            freeable(4, 4, "2023/new", 200),
            // A pair: the JPEG of photo 5.
            freeable(5, 5, "", 50),
            freeable(6, 5, "", 50),
        ];
        let ids = |bytes: &[u8]| bytes.iter().map(|b| photo(*b).id).collect::<Vec<_>>();
        // 15 bytes: the pair (oldest, 20 bytes) alone is enough.
        assert_eq!(frees(&copies, 15, true), ids(&[5, 6]));
        // 25 bytes: the pair, then the whole `old` folder.
        assert_eq!(frees(&copies, 25, true), ids(&[5, 6, 2, 3]));
        // Off: photo by photo, the least recently touched first.
        assert_eq!(frees(&copies, 25, false), ids(&[5, 6, 2]));
        assert!(frees(&copies, 0, true).is_empty());
    }
}
