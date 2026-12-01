//! `library.folders.anomalies`: what is wrong with the library's folders,
//! read from where its photos' copies are (`helios report folders`, the
//! desktop and agents share it).
//!
//! Each folder holding copies directly is looked at:
//!
//! - **`unbound`**: counted under no volume and under a volume. A scan
//!   links a copy to its volume after it lists it, so on a node scanning
//!   it is transient ("not yet bound to a volume"); once no scan runs it
//!   is a problem;
//! - **`two_volumes`**: counted under two volumes or more;
//! - **`missing`**: the folder is not on this machine's disk any more
//!   (the topmost folder gone, its photos summed below it);
//! - **`empty`**: the folder is there and holds nothing, while the
//!   library counts photos in it.
//!
//! The disk is looked at only for folders of this machine: never for a
//! place on another node (`helios-node:…`), nor for a folder whose
//! copies are all offline (their volume not at hand). Read-only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use helios_vault::{ImageId, Location, Presence};
use serde_json::{Value, json};

/// The command's id.
pub const ANOMALIES: &str = "library.folders.anomalies";

/// At most this many anomalies answered, unless `limit` says otherwise.
pub const LIMIT: usize = 1000;

/// What a folder is on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disk {
    /// Not there.
    Gone,
    /// There, with nothing in it.
    Empty,
    /// There, holding something.
    Holds,
}

/// This machine's disk: what `dir` is.
pub fn probe(dir: &Path) -> Disk {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                Disk::Holds
            } else {
                Disk::Empty
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Gone,
        // There but unreadable (permissions): not said gone.
        Err(_) => Disk::Holds,
    }
}

/// One folder's copies: the photos per volume (`None`: no volume), and
/// whether one of them is a copy of this machine not offline.
#[derive(Default)]
struct Held {
    by_volume: BTreeMap<Option<String>, BTreeSet<ImageId>>,
    local: bool,
}

impl Held {
    fn photos(&self) -> usize {
        self.by_volume
            .values()
            .flatten()
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// The anomalies of the folders `locations` hold, the disk read through
/// `disk` when given. Sorted by kind, then path; at most `limit`, the
/// answer's `more` counting those left out.
pub fn anomalies(
    locations: &[(ImageId, Location)],
    disk: Option<&dyn Fn(&Path) -> Disk>,
    limit: usize,
) -> Value {
    let mut folders: BTreeMap<PathBuf, Held> = BTreeMap::new();
    for (id, location) in locations {
        let Some(dir) = location.path.parent() else {
            continue;
        };
        let held = folders.entry(dir.to_path_buf()).or_default();
        held.by_volume
            .entry(location.volume.as_ref().map(|v| v.0.clone()))
            .or_default()
            .insert(*id);
        held.local |= !location.is_remote() && location.presence != Presence::Offline;
    }
    let mut found: Vec<Value> = Vec::new();
    let volumes = |held: &Held| -> Value {
        held.by_volume
            .iter()
            .map(|(v, ids)| json!({ "volume": v, "photos": ids.len() }))
            .collect()
    };
    for (dir, held) in &folders {
        let bound = held.by_volume.keys().filter(|v| v.is_some()).count();
        let kind = if bound >= 1 && held.by_volume.contains_key(&None) {
            Some("unbound")
        } else if bound >= 2 {
            Some("two_volumes")
        } else {
            None
        };
        if let Some(kind) = kind {
            found.push(json!({ "kind": kind, "path": dir, "photos": held.photos(),
                               "volumes": volumes(held) }));
        }
    }
    if let Some(disk) = disk {
        // The topmost folder gone, with the photos of every folder below.
        let mut gone: BTreeMap<PathBuf, BTreeSet<ImageId>> = BTreeMap::new();
        for (dir, held) in folders.iter().filter(|(_, h)| h.local) {
            match disk(dir) {
                Disk::Holds => {}
                Disk::Empty => found.push(json!({ "kind": "empty", "path": dir,
                                                  "photos": held.photos() })),
                Disk::Gone => {
                    let mut top = dir.as_path();
                    while let Some(parent) = top.parent().filter(|p| disk(p) == Disk::Gone) {
                        top = parent;
                    }
                    gone.entry(top.to_path_buf())
                        .or_default()
                        .extend(held.by_volume.values().flatten());
                }
            }
        }
        for (dir, ids) in gone {
            found.push(json!({ "kind": "missing", "path": dir, "photos": ids.len() }));
        }
    }
    found.sort_by(|a, b| {
        (a["kind"].as_str(), a["path"].as_str()).cmp(&(b["kind"].as_str(), b["path"].as_str()))
    });
    let more = found.len().saturating_sub(limit);
    found.truncate(limit);
    json!({ "anomalies": found, "more": more, "disk_checked": disk.is_some() })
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
                ..Location::seen(path.into(), 1, 1, 1)
            },
        )
    }

    #[test]
    fn each_kind_of_folder_anomaly_is_found_and_the_rest_left_alone() {
        use Presence::{Offline, Present};
        let locations = [
            copy(1, "/nas/photo/2024/a.nef", Some("uuid:nas"), Present),
            copy(2, "/nas/photo/2024/b.nef", None, Present),
            copy(3, "/nas/photo/2025/c.nef", Some("uuid:nas"), Present),
            copy(3, "/nas/photo/2025/c.jpg", Some("uuid:usb"), Present),
            copy(4, "/gone/trip/day1/d.jpg", None, Present),
            copy(5, "/gone/trip/day2/e.jpg", None, Present),
            copy(6, "/hollow/f.jpg", None, Present),
            copy(7, "/media/usb/old/g.jpg", Some("uuid:usb"), Offline),
            copy(8, "helios-node:abc/photo/h.jpg", None, Present),
            copy(9, "/fine/i.jpg", None, Present),
        ];
        let disk = |p: &Path| -> Disk {
            let p = p.to_string_lossy();
            if p.starts_with("/gone") || p.starts_with("/media/usb/old") || p.starts_with("helios")
            {
                Disk::Gone
            } else if p == "/hollow" {
                Disk::Empty
            } else {
                Disk::Holds
            }
        };
        let answer = anomalies(&locations, Some(&disk), LIMIT);
        let kinds: Vec<(String, String, u64)> = answer["anomalies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["kind"].as_str().unwrap().into(),
                    a["path"].as_str().unwrap().into(),
                    a["photos"].as_u64().unwrap(),
                )
            })
            .collect();
        let want = |k: &str, p: &str, n: u64| (k.to_string(), p.to_string(), n);
        assert_eq!(
            kinds,
            vec![
                want("empty", "/hollow", 1),
                want("missing", "/gone", 2),
                want("two_volumes", "/nas/photo/2025", 1),
                want("unbound", "/nas/photo/2024", 2),
            ],
            "an offline volume's folder and another node's are not looked at on disk: {answer}"
        );
        assert_eq!(answer["anomalies"][3]["volumes"][0]["volume"], Value::Null);
        assert_eq!(answer["more"], 0);
        assert_eq!(answer["disk_checked"], true);

        let capped = anomalies(&locations, None, 1);
        assert_eq!(capped["anomalies"].as_array().unwrap().len(), 1);
        assert_eq!(
            capped["more"], 1,
            "without the disk: the two volume anomalies"
        );
        assert_eq!(capped["disk_checked"], false);
    }
}
