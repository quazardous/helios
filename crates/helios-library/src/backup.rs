//! The `backup` job: verified copies of library photos on the backup
//! volumes of the library's strategy (`docs/storage-backup-research.md`,
//! section 3; `helios_storage::strategy`).
//!
//! - **From the library copy.** Each image is copied from its present copy
//!   in the library folder (or, for a referenced photo, on a library
//!   volume), never from a card, to `Helios Backup/` on the destination
//!   plus the photo's path in the library.
//! - **Verified.** The copy is written to a hidden part file with its hash
//!   computed while copying, read back and checked, then given its name.
//!   Nothing is overwritten: a name taken by another file gets `-1`,
//!   `-2`...; a file there already holding the image is verified and kept.
//!   The copy is recorded as a location (the volume, its path inside it,
//!   present, verified now) and as verified by hash, which is what makes it
//!   count.
//! - **Write permission.** Only to a volume with a backup, archive or
//!   scratch role, never a card or an ingest volume, and only inside
//!   `Helios Backup/` (`helios_storage::strategy::may_write`).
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
/// (`strategy::may_back_up_to`), strongly identified, of a class that
/// counts, with room (its quota less `used`, no more than its free space
/// when known). `None` otherwise, a support at or over its quota too.
fn candidate(strategy: &Strategy, v: &Volume, used: &BTreeMap<VolumeId, u64>) -> Option<Support> {
    if v.identified_by == helios_storage::Identity::Weak || strategy::may_back_up_to(v).is_err() {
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
/// identified, writable (`strategy::may_back_up_to`), of a class that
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
pub fn place(photos: Vec<Photo>, supports: Vec<Support>) -> Plan {
    place_all(photos, supports, |_| None)
}

/// Whether `support` can take a copy of `file` toward `level`: one of
/// its needs asks for that class (off site when asked), and the file has
/// no copy on that drive yet.
fn fits(file: &Photo, level: &[levels::Alternative], support: &Support) -> bool {
    let drive = strategy::drive_of(&support.volume);
    !file.copies.iter().any(|c| c.drive == drive)
        && levels::needs(level, &file.copies).iter().any(|need| {
            need.next_class() == Some(support.class) && (!need.off_site || support.volume.off_site)
        })
}

/// The level a placement phase aims at for `p`: the minimum, else the
/// target; empty (met) when that level's contents do not ask for it.
fn level_of(p: &Photo, minimum: bool) -> &[levels::Alternative] {
    p.rule.level_for(minimum, p.asked)
}

/// [`place`], then `relies(photo)` names, for each photo placed, the
/// offline node its minimum leans on, if any.
fn place_all(
    mut photos: Vec<Photo>,
    mut supports: Vec<Support>,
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
    let mut plan = Plan::default();
    for phase in [true, false] {
        let mut by: BTreeMap<usize, Vec<ImageId>> = BTreeMap::new();
        for group in &groups {
            let waiting = group.iter().any(|&i| photos[i].waiting);
            // A copy per pass; a level asks for a few at most.
            for _ in 0..16 {
                let needing: Vec<usize> = group
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let p = &photos[i];
                        p.source && !levels::needs(level_of(p, phase), &p.copies).is_empty()
                    })
                    .collect();
                let Some(&lead) = needing.first() else { break };
                // The files of the photo a support would take, and their
                // bytes: all of them must fit.
                let taken = |s: &Support| -> (Vec<usize>, u64) {
                    let files: Vec<usize> = needing
                        .iter()
                        .copied()
                        .filter(|&i| fits(&photos[i], level_of(&photos[i], phase), s))
                        .collect();
                    let bytes = files.iter().map(|&i| photos[i].size).sum();
                    (files, bytes)
                };
                let needs = levels::needs(level_of(&photos[lead], phase), &photos[lead].copies);
                let drives: Vec<String> = photos[lead]
                    .copies
                    .iter()
                    .map(|c| c.drive.clone())
                    .collect();
                // An `avoid` node only when nothing else meets the minimum.
                let pick_with = |avoid: bool| {
                    needs.iter().find_map(|need| {
                        let class = need.next_class()?;
                        supports.iter().position(|s| {
                            s.class == class
                                && (s.node_placement == NodePlacement::Avoid) == avoid
                                && (!need.off_site || s.volume.off_site)
                                && !drives.contains(&strategy::drive_of(&s.volume))
                                && s.takes(taken(s).1)
                        })
                    })
                };
                let pick = pick_with(false).or_else(|| {
                    if phase || waiting {
                        pick_with(true)
                    } else {
                        None
                    }
                });
                let Some(at) = pick else { break };
                let (files, bytes) = taken(&supports[at]);
                let s = &mut supports[at];
                if let Some(room) = &mut s.room {
                    *room = room.saturating_sub(bytes);
                }
                let copy =
                    levels::Copy::new(&strategy::drive_of(&s.volume), s.class, s.volume.off_site);
                for i in files {
                    photos[i].copies.push(copy.clone());
                    by.entry(at).or_default().push(photos[i].id);
                }
            }
        }
        let list: Vec<(VolumeId, Vec<ImageId>)> = by
            .into_iter()
            .map(|(at, ids)| (supports[at].volume.id.clone(), ids))
            .collect();
        if phase {
            plan.minimum = list;
        } else {
            plan.target = list;
        }
    }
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
/// as targets ([`candidate`]: role backup or archive, a class that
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
/// TODO(S1b): honour an alternative's `distinct_nodes` once levels have
/// it: today two disks of one machine meet `2 × normal`.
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
    let mut plan = place_all(photos, targets, |photo| {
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
    // A referenced photo: its copy on a library volume, never a card's.
    present().find_map(|l| {
        let volume = volumes.iter().find(|v| Some(&v.id) == l.volume.as_ref())?;
        let library = volume.roles.contains(&Role::Library)
            && !volume.is_card()
            && !volume.roles.contains(&Role::Ingest);
        library.then(|| Some((l.path.clone(), l.rel_path.clone()?)))?
    })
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
        let target = strategy::backup_path(mount, &in_library);
        strategy::may_write(&dest, &target)?;
        let dir = target.parent().ok_or("a copy needs a folder")?;
        let staging = mount
            .join(strategy::BACKUP_FOLDER)
            .join(".helios-part")
            .join(format!("{}-{}", std::process::id(), self.job));
        strategy::may_write(&dest, &staging)?;
        std::fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
        let name = target.file_name().ok_or("a copy needs a name")?;
        let part = Part(staging.join(name));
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
        let (placed, copied) = import::place(&part.0, dir, stem, ext, id)?;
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
            strategy::may_back_up_to(dest)?;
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
    if let Some(mount) = &last_mount {
        let staging = mount.join(strategy::BACKUP_FOLDER).join(".helios-part");
        let _ = std::fs::remove_dir_all(staging.join(format!("{}-{id}", std::process::id())));
        let _ = std::fs::remove_dir(staging);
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
            "folder": mount.join(strategy::BACKUP_FOLDER),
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
        let plan = match across {
            Some(a) => {
                let used = strategy::usage(vault)?;
                let net = network(vault, &volumes, &strategy, &used, &a.own, a.max_age_days)?;
                plan_across(vault, &volumes, &strategy, &net, now)?
            }
            None => plan(vault, &volumes, &strategy)?,
        };
        let to = Targets {
            mounted,
            volumes: &volumes,
            push: across.map(|a| a.push),
        };
        let reports = run_plan(vault, jobs, &to, &plan, by_hand, now, cancel)?;
        // What left temp for good is freed there: safe by construction.
        let spool = crate::temp::Spool::load(vault)?;
        let freed = crate::temp::release(vault, &spool, &volumes, &strategy)?;
        if freed > 0 {
            log::info!("temporary support: {freed} photos left this machine, their files freed");
        }
        return Ok(reports);
    }
    let dests = strategy::destinations_online(&strategy, &volumes);
    if dests.is_empty() && by_hand {
        return Err("no backup disk of the strategy is plugged in".into());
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
    /// Sends `file` to the known node `node`, as a copy on its support
    /// `support` at `path` (`Helios Backup/<path in library>`).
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
    let path = Path::new(strategy::BACKUP_FOLDER).join(&in_library);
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
}
