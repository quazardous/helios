//! How well the Library's photos are backed up against the library's
//! backup strategy (`helios report backup`; the desktop and agents can
//! read it too), as `library.backup.coverage` answers it:
//!
//! - **the strategy in force**: its name, its copies, its destinations
//!   and its rules (each rule's minimum and target, as alternatives of
//!   copies per support class), or `null` when none is set;
//! - **the photos short of their minimum**, grouped by where the photo
//!   lives (its node and volume), with counts and examples. Copies are
//!   counted as the strategy's levels count them
//!   (`helios_storage::strategy::photo_levels`): verified copies on
//!   supports of a class that counts, one per physical drive, copies on
//!   other nodes' supports included;
//! - **the supports**: each known volume that is not a card, its class,
//!   its node, when it was last seen, and the copies it holds;
//! - **the cards**: each known card, its photos and how many are short of
//!   their minimum; a card whose photos all meet it is safe to format.
//!
//! Read-only: it reads the vault's locations, the verified copies and the
//! volume registry.

use std::collections::{BTreeMap, BTreeSet};

use helios_storage::levels::{self, LevelState};
use helios_storage::strategy::{self, Strategy};
use helios_storage::{Role, Volume};
use helios_vault::{ImageId, Location, Presence, REMOTE, Store, Vault};
use serde_json::{Value, json};

/// The command's id.
pub const COVERAGE: &str = "library.backup.coverage";

/// At most this many groups (and examples per group), unless `limit`
/// says otherwise.
pub const LIMIT: usize = 1000;

/// Where a photo lives: its node (`None`: this one) and its volume.
type Place = (Option<String>, Option<String>);

/// Whether `volume` is a card (or a camera, or an ingest volume): where
/// photos come from, never a backup.
fn is_card(volume: &Volume) -> bool {
    volume.is_card() || volume.has_dcim || volume.roles.contains(&Role::Ingest)
}

/// The node a location is on: `None` for this one, else the other
/// node's vault id.
fn node_of(location: &Location) -> Option<String> {
    let path = location.path.to_string_lossy();
    let rest = path.strip_prefix(REMOTE)?;
    Some(rest.split('/').next().unwrap_or(rest).to_string())
}

/// Where a photo lives, for grouping: its first copy not missing, one of
/// this node first.
fn home(locations: &[Location]) -> Option<&Location> {
    let alive = || locations.iter().filter(|l| l.presence != Presence::Missing);
    alive()
        .find(|l| !l.is_remote())
        .or_else(|| alive().next())
        .or_else(|| locations.first())
}

/// The coverage of the Library against `strategy` (`None`: no strategy
/// set), the volumes known being `volumes`: at most `limit` groups of
/// photos short of their minimum, `limit` examples each.
///
/// # Errors
/// The vault's.
pub fn coverage<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: Option<&Strategy>,
    limit: usize,
) -> Result<Value, String> {
    let locations = vault.all_locations()?;
    let photos: BTreeSet<ImageId> = vault.images()?.into_iter().map(|i| i.id).collect();
    // Each master's state against its rule, and each rule's counts; none
    // without a strategy.
    let mut by_rule = Vec::new();
    let states: Option<BTreeMap<ImageId, (LevelState, String, usize)>> = strategy
        .map(|s| -> Result<_, String> {
            let rules = s.rules();
            let levels = strategy::photo_levels(vault, volumes, s)?;
            by_rule = strategy::rule_counts(s, &levels);
            Ok(levels
                .into_iter()
                .filter(|(id, p)| p.is_master(id))
                .map(|(id, p)| {
                    let rule = rules
                        .get(p.rule)
                        .map(|r| r.name.clone())
                        .unwrap_or_default();
                    (id, (p.state, rule, p.copies.len()))
                })
                .collect())
        })
        .transpose()?;
    let short = |id: &ImageId| {
        states.as_ref().is_none_or(|s| {
            s.get(id)
                .is_some_and(|(state, _, _)| *state == LevelState::BelowMinimum)
        })
    };

    // The photos below their minimum, grouped by node and volume.
    let mut by_photo: BTreeMap<ImageId, Vec<Location>> = BTreeMap::new();
    for (id, location) in &locations {
        by_photo.entry(*id).or_default().push(location.clone());
    }
    let mut groups: BTreeMap<Place, Vec<Value>> = BTreeMap::new();
    let mut totals = (0u64, 0u64, 0u64);
    if let Some(states) = &states {
        for (id, (state, rule, copies)) in states {
            match state {
                LevelState::BelowMinimum => totals.0 += 1,
                LevelState::AtMinimum => {
                    totals.1 += 1;
                    continue;
                }
                LevelState::AtTarget => {
                    totals.2 += 1;
                    continue;
                }
            }
            let at = by_photo.get(id).and_then(|l| home(l));
            let key = (
                at.and_then(node_of),
                at.and_then(|l| l.volume.as_ref().map(|v| v.0.clone())),
            );
            let path = at.map(|l| {
                let p = l.path.to_string_lossy();
                match p.strip_prefix(REMOTE) {
                    Some(rest) => format!("/{}", rest.split_once('/').map_or("", |(_, r)| r)),
                    None => p.into_owned(),
                }
            });
            groups.entry(key).or_default().push(json!({
                "id": id.hex(), "path": path, "rule": rule, "copies": copies,
            }));
        }
    }
    let mut groups: Vec<(Place, Vec<Value>)> = groups.into_iter().collect();
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    let more = groups.len().saturating_sub(limit);
    let short_groups: Vec<Value> = groups
        .into_iter()
        .take(limit)
        .map(|((node, volume), list)| {
            json!({
                "node": node, "volume": volume, "photos": list.len(),
                "examples": list.into_iter().take(limit).collect::<Vec<_>>(),
            })
        })
        .collect();

    // The copies on each volume, and the photos on each card.
    let verified = strategy::verified(vault)?;
    let mut held: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    let mut on_card: BTreeMap<String, BTreeSet<ImageId>> = BTreeMap::new();
    for (id, l) in &locations {
        if l.presence == Presence::Missing || !photos.contains(id) {
            continue;
        }
        let Some(v) = &l.volume else { continue };
        let entry = held.entry(v.0.clone()).or_default();
        entry.0 += 1;
        // Helios's own copies, as quotas count them: those it placed and
        // verified in a storage place, and those in the old
        // `Helios Backup/` folders.
        if let Some(rel) = &l.rel_path {
            let checked = verified
                .get(id)
                .is_some_and(|m| m.contains_key(&strategy::copy_key(v, rel)));
            if checked || strategy::is_helios_copy(rel) {
                entry.1 += 1;
            }
            if checked {
                entry.2 += 1;
            }
        }
        on_card.entry(v.0.clone()).or_default().insert(*id);
    }
    let node_of_volume = |v: &Volume| {
        v.node
            .clone()
            .or_else(|| v.last_seen.as_ref().map(|s| s.node.clone()))
    };
    let supports: Vec<Value> = volumes
        .iter()
        .filter(|v| !is_card(v))
        .map(|v| {
            let (copies, helios, checked) = held.get(v.id.as_str()).copied().unwrap_or_default();
            json!({
                "volume": v.id.as_str(),
                "name": v.name,
                "node": node_of_volume(v),
                "class": levels::class_of(v).map(helios_storage::SupportClass::name),
                "off_site": v.off_site,
                "destination": strategy.is_some_and(|s| s.destinations.iter().any(|d| d.takes(v))),
                "last_seen": v.last_seen.as_ref().map(|s| s.at),
                "copies": copies,
                "backup_copies": helios,
                "verified": checked,
            })
        })
        .collect();
    let cards: Vec<Value> = volumes
        .iter()
        .filter(|v| is_card(v))
        .map(|v| {
            let ids = on_card.get(v.id.as_str()).cloned().unwrap_or_default();
            let short = ids.iter().filter(|id| short(id)).count();
            json!({
                "volume": v.id.as_str(),
                "name": v.name,
                "last_seen": v.last_seen.as_ref().map(|s| s.at),
                "photos": ids.len(),
                "short": short,
                "safe": short == 0,
            })
        })
        .collect();

    let strategy_json = strategy.map(|s| {
        json!({
            "name": s.name,
            "copies": s.copies,
            "off_site_required": s.off_site_required,
            "destinations": s.destinations,
            "rules": s.rules(),
            "counts": by_rule,
        })
    });
    let totals = if states.is_some() {
        json!({ "photos": photos.len(), "below_minimum": totals.0,
                "at_minimum": totals.1, "at_target": totals.2 })
    } else {
        json!({ "photos": photos.len(), "below_minimum": null,
                "at_minimum": null, "at_target": null })
    };
    Ok(json!({
        "strategy": strategy_json,
        "totals": totals,
        "short": short_groups,
        "more": more,
        "supports": supports,
        "cards": cards,
    }))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use helios_storage::{Identity, LastSeen, VolumeId, VolumeKind, detect};
    use helios_vault::{Image, MemoryStore, parse_hash};

    use super::*;

    fn disk(id: &str) -> Volume {
        Volume {
            id: VolumeId(id.into()),
            identified_by: Identity::Uuid,
            kind: VolumeKind::External,
            last_seen: Some(LastSeen {
                at: 1_764_590_400,
                node: "pc".into(),
                mount: None,
            }),
            ..detect::weak(id, Some(1_000))
        }
    }

    fn at(volume: &str, rel: &str) -> Location {
        Location {
            volume: Some(VolumeId(volume.into())),
            rel_path: Some(rel.into()),
            presence: Presence::Present,
            ..Location::seen(PathBuf::from("/m").join(volume).join(rel), 10, 1, 1)
        }
    }

    /// A library disk, a storage place and a card: photo 1 copied to the
    /// storage place and verified, photo 2 on the library disk only
    /// (short), photo 3 on the card and copied (the card safe).
    fn fixture() -> (Vault<MemoryStore>, Vec<Volume>, Vec<ImageId>) {
        let card = Volume {
            kind: VolumeKind::Removable,
            has_dcim: true,
            ..disk("uuid:card")
        };
        let storage = Volume {
            roles: [Role::Storage].into(),
            ..disk("uuid:bak")
        };
        let volumes = vec![disk("uuid:lib"), storage, card];
        let mut store = MemoryStore::default();
        let ids: Vec<ImageId> = (1..=3u8)
            .map(|n| {
                let hash = parse_hash(&format!("{n:02x}").repeat(32)).unwrap();
                let image = Image {
                    id: ImageId(hash),
                    size: 10,
                    partial: hash,
                };
                store.add_to_library(&image).unwrap();
                image.id
            })
            .collect();
        for (n, id) in ids.iter().enumerate() {
            store
                .put_location(id, &at("uuid:lib", &format!("2024/{n}.raf")))
                .unwrap();
        }
        // A copy mirrors the library path, with no backup folder.
        let backup = |n: usize| format!("2024/{n}.raf");
        for n in [0, 2] {
            store
                .put_location(&ids[n], &at("uuid:bak", &backup(n)))
                .unwrap();
        }
        store
            .put_location(&ids[2], &at("uuid:card", "DCIM/100/3.raf"))
            .unwrap();
        let vault = Vault::new(store);
        for n in [0, 2] {
            strategy::record_verified(
                &vault,
                &ids[n],
                &VolumeId("uuid:bak".into()),
                Path::new(&backup(n)),
                5,
            )
            .unwrap();
        }
        (vault, volumes, ids)
    }

    #[test]
    fn one_photo_short_is_grouped_by_its_volume_and_a_covered_card_is_safe() {
        let (vault, volumes, ids) = fixture();
        let s = Strategy::default();
        let answer = coverage(&vault, &volumes, Some(&s), LIMIT).unwrap();
        assert_eq!(answer["strategy"]["name"], "Backup", "{answer}");
        assert_eq!(answer["strategy"]["copies"], 1);
        assert_eq!(
            answer["strategy"]["rules"][0]["minimum"],
            json!([{ "normal": 2 }])
        );
        assert_eq!(
            answer["strategy"]["counts"],
            json!([{ "rule": "Backup", "photos": 3, "below_minimum": 1,
                     "at_minimum": 0, "at_target": 2 }])
        );
        assert_eq!(
            answer["totals"],
            json!({ "photos": 3, "below_minimum": 1, "at_minimum": 0, "at_target": 2 }),
            "{answer}"
        );
        assert_eq!(
            answer["short"],
            json!([{ "node": null, "volume": "uuid:lib", "photos": 1, "examples": [
                { "id": ids[1].hex(), "path": "/m/uuid:lib/2024/1.raf",
                  "rule": "Backup", "copies": 1 },
            ]}]),
            "{answer}"
        );
        let bak = &answer["supports"][1];
        assert_eq!(bak["volume"], "uuid:bak");
        assert_eq!(bak["destination"], true);
        assert_eq!(bak["class"], "normal");
        assert_eq!(bak["copies"], 2);
        assert_eq!(bak["backup_copies"], 2);
        assert_eq!(bak["verified"], 2);
        assert_eq!(bak["last_seen"], 1_764_590_400u64);
        assert_eq!(bak["node"], "pc");
        assert_eq!(answer["supports"].as_array().unwrap().len(), 2, "no card");
        assert_eq!(
            answer["cards"],
            json!([{ "volume": "uuid:card", "name": "uuid:card", "last_seen": 1_764_590_400u64,
                     "photos": 1, "short": 0, "safe": true }]),
            "{answer}"
        );
    }

    #[test]
    fn without_a_strategy_nothing_is_measured_and_no_card_is_safe() {
        let (vault, volumes, _) = fixture();
        let answer = coverage(&vault, &volumes, None, LIMIT).unwrap();
        assert_eq!(answer["strategy"], Value::Null);
        assert_eq!(answer["totals"]["photos"], 3);
        assert_eq!(answer["totals"]["below_minimum"], Value::Null);
        assert_eq!(answer["short"], json!([]));
        assert_eq!(answer["cards"][0]["safe"], false, "{answer}");
        assert_eq!(answer["cards"][0]["short"], 1);
    }
}
