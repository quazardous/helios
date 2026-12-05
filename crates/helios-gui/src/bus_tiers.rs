//! The tier of each point on the desktop's bus (`docs/design/bus-tiers.md`):
//! how deep a signal goes, from what a panel shows to what crosses between
//! nodes. A panel emits view and intent points and listens to view points;
//! a service bridges the tiers; only domain and node points cross.
//!
//! [`TIERS`] maps a point id, or a prefix ending in `.`, to its tier; the
//! longest match wins, so a subject that spans tiers (`helios.library.*`)
//! has a default and its exceptions. The libraries' points are classified
//! here too, by their prefixes (`pop.*`, `stack.*`), until each library
//! declares its own tiers. `every_point_on_the_desktop_bus_has_a_tier`
//! (the `bus_names` integration tests) holds every point the desktop's bus
//! registers to this table.
//!
//! This is the vocabulary only: nothing checks a listener or an emit
//! against it yet.

/// How deep a bus signal goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tier {
    /// Presentation: windows, panels, layout, focus, a view's own queries
    /// and answers, and declarations of interest (what is in view).
    View,
    /// A request a user, an agent or a menu asks, answered by its owner.
    Intent,
    /// The facts and requests of the owners of state: vault, library,
    /// jobs, engine, photo access, storage, decisions, health.
    Domain,
    /// Communication between nodes: peers, links, relays, cross requests.
    Node,
}

impl Tier {
    /// Its name, as the design document writes it.
    pub const fn name(self) -> &'static str {
        match self {
            Tier::View => "view",
            Tier::Intent => "intent",
            Tier::Domain => "domain",
            Tier::Node => "node",
        }
    }
}

use Tier::{Domain, Intent, Node, View};

/// Each point id, or prefix ending in `.`, and its tier. The longest
/// match wins.
pub const TIERS: &[(&str, Tier)] = &[
    // egui-pop: windows, panels, layout, popups, drag, editors, notices.
    ("pop.", View),
    ("pop.command.run", Intent),
    ("pop.command.args", Intent),
    ("pop.history.target", Intent),
    ("pop.settings.changed", Intent),
    // egui_stack: docking, layout, windows.
    ("stack.", View),
    // Helios, by subject.
    ("helios.app.", Intent),
    ("helios.backup.", Domain),
    ("helios.calibrate.window.news", View),
    ("helios.caption.", View),
    ("helios.card.", Domain),
    ("helios.contract.", View),
    ("helios.control.", Node),
    ("helios.decision.", Domain),
    ("helios.decision.answer", Node),
    ("helios.decisions.answer", Intent),
    ("helios.display.", View),
    ("helios.edit.", Domain),
    ("helios.edit.save", Intent),
    ("helios.engine.", Domain),
    ("helios.export.", Domain),
    ("helios.export.start", Intent),
    ("helios.health.", Domain),
    ("helios.health.badge", View),
    ("helios.image.", Domain),
    ("helios.image.open", Intent),
    ("helios.image.close", Intent),
    ("helios.import.", Domain),
    ("helios.job.", Domain),
    ("helios.job.cancel", Node),
    ("helios.library.", Domain),
    ("helios.library.choose", Intent),
    ("helios.library.fill", View),
    ("helios.library.filled", View),
    ("helios.library.filters", View),
    ("helios.library.grid", View),
    ("helios.library.scope", View),
    ("helios.library.select", View),
    ("helios.library.switch", Intent),
    ("helios.library.window.news", View),
    ("helios.library.write", Intent),
    ("helios.node.", Node),
    ("helios.nodes.", Node),
    ("helios.panels.", View),
    ("helios.param.", Intent),
    ("helios.photo.", Domain),
    ("helios.photo.hidden", View),
    ("helios.photo.near", View),
    ("helios.photo.shown", View),
    ("helios.photo.visible", View),
    ("helios.promise.", Domain),
    ("helios.quit.", Intent),
    ("helios.scheduler.", Domain),
    ("helios.stacks.answer", Intent),
    ("helios.storage.", Domain),
    ("helios.settings.", Intent),
    ("helios.values.", Intent),
    ("helios.vault.", Domain),
    ("helios.volume.", Domain),
    ("helios.window.", View),
    ("helios.workspace.", View),
];

/// The tier of the point `id`: its longest entry in [`TIERS`], an exact
/// id or a prefix ending in `.`. `None` when no entry matches.
pub fn tier_of(id: &str) -> Option<Tier> {
    TIERS
        .iter()
        .filter(|(key, _)| {
            if key.ends_with('.') {
                id.starts_with(key)
            } else {
                id == *key
            }
        })
        .max_by_key(|(key, _)| key.len())
        .map(|&(_, tier)| tier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_entry_wins_and_an_exact_id_is_not_a_prefix() {
        assert_eq!(tier_of("helios.library.changed"), Some(Domain));
        assert_eq!(tier_of("helios.library.grid"), Some(View));
        assert_eq!(tier_of("helios.library.gridded"), Some(Domain));
        assert_eq!(tier_of("helios.job.cancel"), Some(Node));
        assert_eq!(tier_of("pop.window.open"), Some(View));
        assert_eq!(tier_of("pop.command.run"), Some(Intent));
        assert_eq!(tier_of("elsewhere.point"), None);
    }

    #[test]
    fn each_entry_is_listed_once() {
        let mut keys: Vec<&str> = TIERS.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "an entry of TIERS is listed twice");
    }
}
