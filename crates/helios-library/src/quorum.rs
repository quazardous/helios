//! The copy quorum against the vault: whether one of a photo's copies may
//! go, for the trash ([`crate::trash`]) and for the strategy's own
//! freeing ([`crate::temp::release_with`]), by one rule
//! ([`helios_storage::quorum::check`], `docs/design/network-backup.md`,
//! section 5, "The copy quorum").
//!
//! A copy is worth what every other copy is worth, wherever it sits: a
//! storage place protects nothing by itself (owner, 2026-12-02). The
//! photo's rule (its minimum, from [`strategy::photo_levels`]) says how
//! many verified copies must remain; without a strategy, one.

use std::collections::BTreeMap;
use std::path::Path;

use helios_storage::levels::Alternative;
use helios_storage::quorum::{self, Held, Verdict, Window};
use helios_storage::strategy::{self, PhotoLevel, Strategy, Verified};
use helios_storage::{Volume, VolumeId, levels};
use helios_vault::{ImageId, Location, Presence, Store, Vault};

/// What the check reads, loaded once for many photos.
#[derive(Clone, Debug, Default)]
pub struct Quorum {
    /// The library's rules; empty without a strategy.
    rules: Vec<levels::Rule>,
    /// Each Library file against its rule.
    levels: BTreeMap<ImageId, PhotoLevel>,
    verified: Verified,
    volumes: Vec<Volume>,
    /// The supports of nodes not reached now, with the node's name.
    offline: BTreeMap<VolumeId, String>,
    window: Window,
}

impl Quorum {
    /// The library's quorum now: its strategy (if any), each photo's
    /// rule, the copies verified, and the nodes offline (a copy there
    /// counts while verified within
    /// [`crate::backup::OFFLINE_COPY_MAX_AGE_DAYS`]).
    ///
    /// # Errors
    /// The vault's.
    pub fn load<S: Store>(vault: &Vault<S>, volumes: &[Volume], now: u64) -> Result<Self, String> {
        let strategy = strategy::load(vault, &strategy::Scope::Library)?;
        let levels = match &strategy {
            Some(s) => strategy::photo_levels(vault, volumes, s)?,
            None => BTreeMap::new(),
        };
        let used = strategy::usage(vault)?;
        let net = crate::backup::network(
            vault,
            volumes,
            strategy.as_ref().unwrap_or(&Strategy::default()),
            &used,
            "",
            crate::backup::OFFLINE_COPY_MAX_AGE_DAYS,
        )?;
        Ok(Self {
            rules: strategy.map(|s| s.rules()).unwrap_or_default(),
            levels,
            verified: strategy::verified(vault)?,
            volumes: volumes.to_vec(),
            offline: net.offline,
            window: Window {
                now,
                max_age: net.max_age,
            },
        })
    }

    /// The same, built from what the caller already holds (the strategy's
    /// rules and levels): the strategy's own freeing.
    pub fn of(
        rules: Vec<levels::Rule>,
        levels: BTreeMap<ImageId, PhotoLevel>,
        verified: Verified,
        volumes: &[Volume],
        offline: BTreeMap<VolumeId, String>,
        window: Window,
    ) -> Self {
        Self {
            rules,
            levels,
            verified,
            volumes: volumes.to_vec(),
            offline,
            window,
        }
    }

    /// The minimum `image`'s copies must keep: its rule's, as its
    /// contents ask for this file; `None` without a rule (one verified
    /// copy then).
    pub fn minimum(&self, image: &ImageId) -> Option<&[Alternative]> {
        let level = self.levels.get(image)?;
        let rule = self.rules.get(level.rule)?;
        Some(rule.level_for(true, level.asked))
    }

    /// Each of `locations` (an image's) as the quorum reads it.
    pub fn held(&self, image: &ImageId, locations: &[Location]) -> Vec<Held> {
        let verified = self.verified.get(image);
        locations
            .iter()
            .map(|l| {
                if l.presence == Presence::Missing {
                    return Held {
                        copy: None,
                        verified: None,
                        offline_node: None,
                    };
                }
                let at = strategy::located(l, &self.volumes);
                let recorded = at.as_ref().and_then(|(v, rel)| {
                    verified.and_then(|m| m.get(&strategy::copy_key(v, rel)).copied())
                });
                Held {
                    copy: strategy::level_copy(l, &self.volumes, verified),
                    verified: recorded.or((l.last_verified > 0).then_some(l.last_verified)),
                    offline_node: at.and_then(|(v, _)| self.offline.get(&v).cloned()),
                }
            })
            .collect()
    }

    /// Whether the copies of `image` at `removed` (paths among
    /// `locations`) may go.
    pub fn can_remove(
        &self,
        image: &ImageId,
        locations: &[Location],
        removed: &[&Path],
    ) -> Verdict {
        let held = self.held(image, locations);
        let gone: Vec<usize> = locations
            .iter()
            .enumerate()
            .filter(|(_, l)| removed.contains(&l.path.as_path()))
            .map(|(i, _)| i)
            .collect();
        quorum::check(self.minimum(image), &held, &gone, self.window)
    }
}

/// Whether the copy of `image` at `copy` may go, against the library's
/// quorum now: [`Verdict::Allowed`], [`Verdict::Ask`] (the minimum holds
/// only through an offline node's copy) or [`Verdict::Refused`] (the
/// last verified copy, or the minimum would break), with the reason.
///
/// # Errors
/// The vault's.
pub fn can_remove_copy<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    image: &ImageId,
    copy: &Path,
    now: u64,
) -> Result<Verdict, String> {
    let q = Quorum::load(vault, volumes, now)?;
    let locations = vault.locations(image)?;
    Ok(q.can_remove(image, &locations, &[copy]))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use helios_storage::SupportClass::{Normal, Protected};
    use helios_storage::levels::{Alternative, LevelContents, Rule};
    use helios_storage::{Identity, Role, SupportClass, SupportTerms, VolumeKind};
    use helios_vault::MemoryStore;

    use super::*;

    const DAY: u64 = 86_400;

    fn disk(id: &str, class: SupportClass, node: &str) -> Volume {
        let mut v = Volume::remote("x", "y", id);
        v.id = VolumeId(id.into());
        v.identified_by = Identity::Marker;
        v.kind = VolumeKind::Removable;
        v.roles = [Role::Storage].into();
        v.node = Some(node.into());
        v.support = Some(SupportTerms {
            class,
            ..SupportTerms::default()
        });
        v
    }

    /// A Library photo with one verified copy on each of `on`, at `at`.
    fn photo(vault: &Vault<MemoryStore>, on: &[&Volume], at: u64) -> (ImageId, Vec<Location>) {
        let dir = std::env::temp_dir().join(format!("helios-quorum-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join(format!("{}.jpg", on[0].id));
        std::fs::write(&first, format!("{on:?}")).unwrap();
        let id = vault.import_file(&first, at).unwrap();
        let mut updates = Vec::new();
        for (i, v) in on.iter().enumerate() {
            let rel = PathBuf::from(format!("p/{i}.jpg"));
            let mut l = Location::seen(PathBuf::from(format!("/{}/p/{i}.jpg", v.id)), 1, 0, at);
            l.volume = Some(v.id.clone());
            l.rel_path = Some(rel);
            updates.push((id, l.path.clone(), l));
        }
        let mut first_loc = vault.locations(&id).unwrap().remove(0);
        first_loc.presence = Presence::Missing;
        updates.push((id, first.clone(), first_loc));
        vault.update_locations(&updates).unwrap();
        let _ = std::fs::remove_file(first);
        (id, vault.locations(&id).unwrap())
    }

    fn path_on<'a>(locations: &'a [Location], volume: &str) -> &'a Path {
        locations
            .iter()
            .find(|l| l.volume.as_ref().is_some_and(|v| v.as_str() == volume))
            .map(|l| l.path.as_path())
            .unwrap()
    }

    /// The rule's minimum: `2 normal on 2 nodes` OR `1 protected`.
    fn rules() -> Vec<Rule> {
        vec![Rule {
            name: "Default".into(),
            query: String::new(),
            minimum: vec![
                Alternative::of(&[(Normal, 2)]).on_nodes(2),
                Alternative::of(&[(Protected, 1)]),
            ],
            target: vec![Alternative::of(&[(Protected, 1)])],
            contents: LevelContents::default(),
        }]
    }

    fn quorum(
        vault: &Vault<MemoryStore>,
        volumes: &[Volume],
        offline: &[(&str, &str)],
        now: u64,
    ) -> Quorum {
        let strategy = Strategy {
            rules: rules(),
            ..Strategy::default()
        };
        Quorum::of(
            rules(),
            strategy::photo_levels(vault, volumes, &strategy).unwrap(),
            strategy::verified(vault).unwrap(),
            volumes,
            offline
                .iter()
                .map(|(v, n)| (VolumeId((*v).into()), (*n).to_string()))
                .collect(),
            Window::days(now, 30),
        )
    }

    #[test]
    fn the_rule_s_alternatives_and_distinct_nodes_decide() {
        let vault = Vault::new(MemoryStore::default());
        let volumes = [
            disk("d1", Normal, "pc"),
            disk("d2", Normal, "pc"),
            disk("lap", Normal, "laptop"),
            disk("nas", Protected, "nas"),
        ];
        let (id, locs) = photo(&vault, &[&volumes[0], &volumes[1], &volumes[2]], DAY);
        let q = quorum(&vault, &volumes, &[], 2 * DAY);
        // d1 goes: d2 (pc) and lap (laptop) are 2 normal on 2 nodes.
        assert_eq!(
            q.can_remove(&id, &locs, &[path_on(&locs, "d1")]),
            Verdict::Allowed
        );
        // lap goes: two disks of one PC do not meet it.
        assert_eq!(
            q.can_remove(&id, &locs, &[path_on(&locs, "lap")]),
            Verdict::Refused(
                "The rule needs 2 normal copies on 2 nodes or 1 protected copy; 2 normal would remain."
                    .into()
            )
        );
        // With a NAS copy, the protected alternative holds alone.
        let (id, locs) = photo(&vault, &[&volumes[0], &volumes[3]], DAY);
        let q = quorum(&vault, &volumes, &[], 2 * DAY);
        assert_eq!(
            q.can_remove(&id, &locs, &[path_on(&locs, "d1")]),
            Verdict::Allowed
        );
        assert_eq!(
            q.can_remove(&id, &locs, &[path_on(&locs, "d1"), path_on(&locs, "nas")]),
            Verdict::Refused("This is the last verified copy.".into())
        );
    }

    #[test]
    fn an_offline_node_s_copy_asks_within_the_window_and_counts_for_nothing_after() {
        let vault = Vault::new(MemoryStore::default());
        let volumes = [disk("d1", Normal, "pc"), disk("nas", Protected, "nas")];
        let (id, locs) = photo(&vault, &[&volumes[0], &volumes[1]], DAY);
        let d1 = path_on(&locs, "d1");
        // Verified 10 days ago, the NAS offline: it keeps the minimum, so
        // removing d1's copy asks.
        let q = quorum(&vault, &volumes, &[("nas", "NAS")], 11 * DAY);
        assert_eq!(
            q.can_remove(&id, &locs, &[d1]),
            Verdict::Ask("The rule is met only through a copy on NAS, offline now.".into())
        );
        // Verified 40 days ago: it no longer counts, d1's is the last.
        let q = quorum(&vault, &volumes, &[("nas", "NAS")], 41 * DAY);
        assert_eq!(
            q.can_remove(&id, &locs, &[d1]),
            Verdict::Refused("This is the last verified copy.".into())
        );
        // Online: allowed.
        let q = quorum(&vault, &volumes, &[], 41 * DAY);
        assert_eq!(q.can_remove(&id, &locs, &[d1]), Verdict::Allowed);
    }

    #[test]
    fn without_a_strategy_one_verified_copy_is_the_quorum() {
        let vault = Vault::new(MemoryStore::default());
        let volumes = [disk("d1", Normal, "pc"), disk("d2", Normal, "pc")];
        let (id, locs) = photo(&vault, &[&volumes[0], &volumes[1]], DAY);
        let q = Quorum::load(&vault, &volumes, 2 * DAY).unwrap();
        assert_eq!(
            q.can_remove(&id, &locs, &[path_on(&locs, "d1")]),
            Verdict::Allowed
        );
        assert!(matches!(
            can_remove_copy(&vault, &volumes, &id, path_on(&locs, "d1"), 2 * DAY).unwrap(),
            Verdict::Allowed
        ));
    }
}
