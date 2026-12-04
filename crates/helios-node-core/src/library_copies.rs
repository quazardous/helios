//! Where the Library's photos have their copies, read two ways
//! (`helios report duplicates,offline`, the desktop and agents share
//! them):
//!
//! - **`library.duplicates`**: the exact duplicates. A photo is its
//!   content (its id is the hash of its file), so two files with the same
//!   content are two locations of one photo. A group is **local** when
//!   this node holds two copies or more, **cross** when the photo is on
//!   two nodes or more (this one and another, e.g. a PC and its NAS). A
//!   group whose files have different names is a **renamed** pair: the
//!   same content under another name. The **master** is the copy every
//!   reader of the photo opens ([`ReadOrder::pick`]), if one is present.
//!   Only local extra copies count as bytes to reclaim: a copy on another
//!   node is a backup;
//! - **`library.offline`**: the photos with no copy this node can read,
//!   each under one reason, the first that holds: a copy of this machine
//!   gone from its disk (`missing`), a copy on an unplugged volume
//!   (`volume_unplugged`), a copy on a node not reached (`node_offline`),
//!   copies only on other nodes, never one here (`remote_only`).
//!
//! Both are read-only and read the Library's locations only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use helios_vault::read_order::ReadOrder;
use helios_vault::{ImageId, Location, Presence, REMOTE};
use serde_json::{Value, json};

/// The duplicates command's id.
pub const DUPLICATES: &str = "library.duplicates";

/// The offline command's id.
pub const OFFLINE: &str = "library.offline";

/// At most this many groups (or examples per reason), unless `limit`
/// says otherwise.
pub const LIMIT: usize = 1000;

/// Which duplicates are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Two copies or more on this node.
    Local,
    /// Copies on two nodes or more.
    Cross,
    /// Both.
    All,
}

impl Scope {
    /// The word read back (`local`, `cross`, `all`); none is `all`.
    ///
    /// # Errors
    /// Another word.
    pub fn parse(word: Option<&str>) -> Result<Self, String> {
        match word {
            None | Some("all") => Ok(Self::All),
            Some("local") => Ok(Self::Local),
            Some("cross") => Ok(Self::Cross),
            Some(other) => Err(format!(
                "scope `{other}`: one of local, cross or all is expected"
            )),
        }
    }

    /// As said in the answer.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Cross => "cross",
            Self::All => "all",
        }
    }
}

/// The node a location is on: `None` for this one, else the other
/// node's vault id, with the path there.
fn node_of(location: &Location) -> (Option<String>, String) {
    let path = location.path.to_string_lossy();
    match path.strip_prefix(REMOTE) {
        Some(rest) => {
            let (vault, inside) = rest.split_once('/').unwrap_or((rest, ""));
            (Some(vault.to_string()), format!("/{inside}"))
        }
        None => (None, path.into_owned()),
    }
}

/// A file name, the last part of a path (`/` or `\`).
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Each Library photo's locations, by photo.
fn by_photo(locations: &[(ImageId, Location)]) -> BTreeMap<ImageId, Vec<Location>> {
    let mut out: BTreeMap<ImageId, Vec<Location>> = BTreeMap::new();
    for (id, location) in locations {
        out.entry(*id).or_default().push(location.clone());
    }
    out
}

/// The exact duplicates among `locations` in `scope`, the master of each
/// group read through `order`. Groups sorted by the bytes their local
/// extra copies take (largest first), then by id; at most `limit`, the
/// answer's `more` counting those left out. The totals count them all.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: names a file, reads none of its bytes"
)]
pub fn duplicates(
    locations: &[(ImageId, Location)],
    order: &ReadOrder,
    scope: Scope,
    limit: usize,
) -> Value {
    let mut groups: Vec<(u64, ImageId, Value)> = Vec::new();
    let (mut local_groups, mut local_extra, mut reclaim) = (0u64, 0u64, 0u64);
    let (mut cross_groups, mut cross_extra, mut cross_bytes) = (0u64, 0u64, 0u64);
    let mut renamed_groups = 0u64;
    for (id, copies) in by_photo(locations) {
        if copies.len() < 2 {
            continue;
        }
        let here = copies.iter().filter(|l| !l.is_remote()).count() as u64;
        let nodes: BTreeSet<Option<String>> = copies.iter().map(|l| node_of(l).0).collect();
        let local = here >= 2;
        let cross = nodes.len() >= 2;
        let wanted = match scope {
            Scope::Local => local,
            Scope::Cross => cross,
            Scope::All => local || cross,
        };
        if !wanted {
            continue;
        }
        let size = copies.iter().map(|l| l.size).max().unwrap_or(0);
        let names: BTreeSet<String> = copies
            .iter()
            .map(|l| file_name(&node_of(l).1).to_string())
            .collect();
        let renamed = names.len() >= 2;
        let master = order.pick(&copies).map(|l| l.path.clone());
        let extra_here = here.saturating_sub(1);
        let extra_nodes = nodes.len() as u64 - 1;
        if local {
            local_groups += 1;
            local_extra += extra_here;
            reclaim += extra_here * size;
        }
        if cross {
            cross_groups += 1;
            cross_extra += extra_nodes;
            cross_bytes += extra_nodes * size;
        }
        renamed_groups += u64::from(renamed);
        let mut sorted = copies.clone();
        order.sort(&mut sorted);
        let files: Vec<Value> = sorted
            .iter()
            .map(|l| {
                let (node, path) = node_of(l);
                json!({
                    "node": node,
                    "volume": l.volume.as_ref().map(|v| v.0.clone()),
                    "path": path,
                    "size": l.size,
                    "presence": l.presence.as_str(),
                    "master": master.as_ref() == Some(&l.path),
                })
            })
            .collect();
        groups.push((
            if local { extra_here * size } else { 0 },
            id,
            json!({
                "id": id.hex(),
                "size": size,
                "local": local,
                "cross": cross,
                "renamed": renamed,
                "nodes": nodes.len(),
                "files": files,
            }),
        ));
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let more = groups.len().saturating_sub(limit);
    let total = groups.len();
    let groups: Vec<Value> = groups.into_iter().take(limit).map(|(_, _, g)| g).collect();
    json!({
        "scope": scope.as_str(),
        "groups": groups,
        "more": more,
        "totals": {
            "groups": total,
            "local": { "groups": local_groups, "extra_copies": local_extra,
                       "reclaimable_bytes": reclaim },
            "cross": { "groups": cross_groups, "extra_copies": cross_extra,
                       "bytes": cross_bytes },
            "renamed": renamed_groups,
        },
    })
}

/// A photo out of reach, with the path said for it.
type Example = (ImageId, String);

/// Why a photo has no copy this node can read, in the order they are
/// tried.
const REASONS: &[&str] = &["missing", "volume_unplugged", "node_offline", "remote_only"];

/// The photos among `locations` with no copy this node can read, under
/// their reason and its place (the volume unplugged, the node not
/// reached), with at most `limit` examples each. With `on_disk`, a copy
/// of this machine said present is looked at on its disk (gone: missing).
pub fn offline(
    locations: &[(ImageId, Location)],
    on_disk: Option<&dyn Fn(&Path) -> bool>,
    limit: usize,
) -> Value {
    // (reason, place) -> the photos, each with the path said.
    let mut found: BTreeMap<(usize, Option<String>), Vec<Example>> = BTreeMap::new();
    for (id, copies) in by_photo(locations) {
        let here: Vec<&Location> = copies.iter().filter(|l| !l.is_remote()).collect();
        let readable = |l: &Location| l.present() && on_disk.is_none_or(|exists| exists(&l.path));
        if here.iter().any(|l| readable(l)) {
            continue;
        }
        let path = |l: &Location| node_of(l).1;
        let gone = here.iter().find(|l| l.presence != Presence::Offline);
        let unplugged = here.iter().find(|l| l.presence == Presence::Offline);
        let remote = copies.iter().filter(|l| l.is_remote());
        let unreached = copies
            .iter()
            .find(|l| l.is_remote() && l.presence != Presence::Present);
        let (reason, place, said) = if let Some(l) = gone {
            (0, None, path(l))
        } else if let Some(l) = unplugged {
            (1, l.volume.as_ref().map(|v| v.0.clone()), path(l))
        } else if let Some(l) = unreached {
            (2, node_of(l).0, path(l))
        } else if let Some(l) = remote.clone().next() {
            (3, node_of(l).0, path(l))
        } else {
            continue;
        };
        found.entry((reason, place)).or_default().push((id, said));
    }
    let mut totals = serde_json::Map::new();
    for reason in REASONS {
        totals.insert((*reason).into(), json!(0));
    }
    let mut groups = Vec::new();
    let mut photos = 0usize;
    for ((reason, place), list) in found {
        let name = REASONS[reason];
        photos += list.len();
        totals[name] = json!(totals[name].as_u64().unwrap_or(0) + list.len() as u64);
        groups.push(json!({
            "reason": name,
            "place": place,
            "photos": list.len(),
            "examples": list.iter().take(limit).map(|(id, path)| json!({
                "id": id.hex(), "path": path,
            })).collect::<Vec<_>>(),
        }));
    }
    totals.insert("photos".into(), json!(photos));
    json!({ "groups": groups, "totals": totals, "disk_checked": on_disk.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_vault::storage::VolumeId;

    fn copy(n: u8, path: &str, volume: Option<&str>, presence: Presence) -> (ImageId, Location) {
        (
            ImageId(helios_core::ContentHash([n; 32])),
            Location {
                volume: volume.map(|v| VolumeId(v.into())),
                presence,
                ..Location::seen(path.into(), 100 * u64::from(n), 1, 1)
            },
        )
    }

    /// Two nodes: this PC (a library folder, a USB disk unplugged) and a
    /// NAS (`nas1`), and a third node (`old1`) not reached.
    fn fixture() -> Vec<(ImageId, Location)> {
        use Presence::{Missing, Offline, Present};
        vec![
            // A local duplicate pair, the library copy its master.
            copy(1, "/home/ann/photos/a.nef", None, Present),
            copy(1, "/home/ann/inbox/a.nef", None, Present),
            // A cross-node copy: a backup on the NAS.
            copy(2, "/home/ann/photos/b.nef", None, Present),
            copy(2, "helios-node:nas1/photo/b.nef", None, Present),
            // A renamed pair, local and cross.
            copy(3, "/home/ann/photos/c.jpg", None, Present),
            copy(3, "/home/ann/photos/IMG_0003.jpg", None, Present),
            copy(3, "helios-node:nas1/photo/c.jpg", None, Present),
            // An unplugged volume.
            copy(4, "/media/usb/d.jpg", Some("uuid:usb"), Offline),
            // A node not reached.
            copy(5, "helios-node:old1/e.jpg", None, Offline),
            // A file gone from disk.
            copy(6, "/home/ann/photos/f.jpg", None, Missing),
            // Only on the NAS.
            copy(7, "helios-node:nas1/photo/g.jpg", None, Present),
            // Fine: one copy here.
            copy(8, "/home/ann/photos/h.jpg", None, Present),
        ]
    }

    fn order() -> ReadOrder {
        ReadOrder {
            library: Some("/home/ann/photos".into()),
            ..ReadOrder::default()
        }
    }

    #[test]
    fn duplicates_are_grouped_local_and_cross_with_their_master_and_renamed_pairs() {
        let all = duplicates(&fixture(), &order(), Scope::All, LIMIT);
        assert_eq!(all["scope"], "all");
        assert_eq!(
            all["totals"],
            json!({ "groups": 3,
                    "local": { "groups": 2, "extra_copies": 2, "reclaimable_bytes": 400 },
                    "cross": { "groups": 2, "extra_copies": 2, "bytes": 500 },
                    "renamed": 1 }),
            "{all}"
        );
        // The largest reclaim first: photo 3 (300), then 1 (100), then 2.
        let ids: Vec<&str> = all["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| &g["id"].as_str().unwrap()[..2])
            .collect();
        assert_eq!(ids, ["03", "01", "02"], "{all}");
        let pair = &all["groups"][1];
        assert_eq!(pair["local"], true);
        assert_eq!(pair["cross"], false);
        assert_eq!(pair["renamed"], false);
        assert_eq!(
            pair["files"][0],
            json!({ "node": null, "volume": null, "path": "/home/ann/photos/a.nef",
                    "size": 100, "presence": "present", "master": true }),
            "the library folder's copy is read first"
        );
        assert_eq!(pair["files"][1]["master"], false);
        let backup = &all["groups"][2];
        assert_eq!(backup["files"][1]["node"], "nas1");
        assert_eq!(backup["files"][1]["path"], "/photo/b.nef");
        assert_eq!(all["groups"][0]["renamed"], true);

        let local = duplicates(&fixture(), &order(), Scope::Local, LIMIT);
        assert_eq!(local["groups"].as_array().unwrap().len(), 2);
        let cross = duplicates(&fixture(), &order(), Scope::Cross, 1);
        assert_eq!(cross["groups"].as_array().unwrap().len(), 1);
        assert_eq!(cross["more"], 1);
        assert_eq!(cross["totals"]["groups"], 2, "the totals count them all");
        assert!(Scope::parse(Some("nope")).is_err());
        assert_eq!(Scope::parse(None), Ok(Scope::All));
    }

    #[test]
    fn photos_out_of_reach_are_grouped_by_why() {
        let gone_from_disk = |p: &Path| !p.ends_with("h.jpg");
        let answer = offline(&fixture(), Some(&gone_from_disk), 10);
        let groups: Vec<(String, Value, u64)> = answer["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["reason"].as_str().unwrap().to_string(),
                    g["place"].clone(),
                    g["photos"].as_u64().unwrap(),
                )
            })
            .collect();
        let want = |r: &str, p: Value, n: u64| (r.to_string(), p, n);
        assert_eq!(
            groups,
            vec![
                want("missing", Value::Null, 2),
                want("volume_unplugged", json!("uuid:usb"), 1),
                want("node_offline", json!("old1"), 1),
                want("remote_only", json!("nas1"), 1),
            ],
            "{answer}"
        );
        assert_eq!(answer["totals"]["photos"], 5);
        assert_eq!(answer["totals"]["missing"], 2);
        assert_eq!(answer["groups"][3]["examples"][0]["path"], "/photo/g.jpg");

        // Without the disk, the copy said present is trusted.
        let trusted = offline(&fixture(), None, 1);
        assert_eq!(trusted["totals"]["missing"], 1);
        assert_eq!(trusted["disk_checked"], false);
    }
}
