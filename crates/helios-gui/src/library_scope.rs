//! The Library's scope and filters, said on the bus.
//!
//! The Library as a file commander (`docs/design/library.md` section 8)
//! has two panels into the photos that do not know each other: Explore
//! sets a gallery's **scope** (`library.browse` and the scope commands),
//! the Filters its **filters** within it (`library.filter.set`,
//! `library.filter.clear`, the search field and the facets). Each change
//! passes through its hook point, [`LibraryScope`]
//! (`helios.library.scope`) or [`LibraryFilters`]
//! (`helios.library.filters`), with the gallery's whole state
//! ([`Browse`]), then is said on the journal under the point's name with
//! the listeners that ran. Whoever follows the scope or the filters
//! listens there: Explore's counts after the filters ([`EXPLORE_COUNTS`])
//! ask the vault for the photos passing the filters alone.
//!
//! The listeners hold the interface's state (`Rc`): they are local
//! listeners, bound to the interface's thread ([`listen_local`]), as
//! `crate::library_changed`'s are.

use egui_pop::api::bus::bus_contract::PointId;
use egui_pop::api::bus::bus_contract::{
    self, Bus, HookError, ListenOpts, Point, PointDecl, Refused,
};
use serde_json::{Value, json};

/// The hook point a gallery's scope passes through when it changes,
/// and the journal's event once it did.
pub const SCOPE: &str = "helios.library.scope";
/// The hook point a gallery's filters pass through when they change,
/// and the journal's event once they did.
pub const FILTERS: &str = "helios.library.filters";
/// The owner of the desktop's listeners of both points.
pub const BUS_OWNER: &str = "helios.library";

/// Explore's counts after the filters: the photos passing the filters
/// alone, asked of the vault while a scope narrows the grid.
pub const EXPLORE_COUNTS: &str = "helios.library.explore.counts";

/// The listeners of both points, each with the one it runs after.
pub const ORDER: &[(&str, Option<&str>)] = &[(EXPLORE_COUNTS, None)];

/// A gallery's scope and filters, as both points pass them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Browse {
    /// The gallery (`main`, a Library view's id).
    pub gallery: String,
    /// Its scoping terms (`vfolder:Japan`), empty for every photo.
    pub scope: String,
    /// Its filters as the search field types them, empty for none.
    pub filters: String,
}

impl Browse {
    /// As the journal says it.
    pub fn to_json(&self) -> Value {
        json!({ "gallery": self.gallery, "scope": self.scope, "filters": self.filters })
    }
}

/// What the points' listeners did, in order.
#[derive(Clone, Debug, Default)]
pub struct Reactions {
    /// The listeners that ran, in their order.
    pub ran: Vec<String>,
}

/// The hook point a gallery's scope passes through.
pub struct LibraryScope;

impl Point for LibraryScope {
    const ID: PointId = PointId::new(SCOPE);
    type Input = Browse;
    type Value = Reactions;
}

/// The hook point a gallery's filters pass through.
pub struct LibraryFilters;

impl Point for LibraryFilters {
    const ID: PointId = PointId::new(FILTERS);
    type Input = Browse;
    type Value = Reactions;
}

/// The points, this crate's contract with the application's bus.
pub const POINTS: &[PointDecl] = &[
    PointDecl::of::<LibraryScope>(
        "A Library view's scope changed (Explore's node): what follows the scope",
    ),
    PointDecl::of::<LibraryFilters>(
        "A Library view's filters changed (within its scope): what follows the filters",
    ),
];

/// Declares [`POINTS`] on `bus` (once).
pub fn declare(bus: &dyn Bus) {
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "library scope: {refused}");
        }
    }
}

/// Registers the listener `id` (one of [`ORDER`]'s) on both points of
/// `bus`, bound to the calling thread (the interface's), doing its part
/// (`run`) inside each pass. One there already under `id` is replaced.
///
/// # Errors
/// `id` is not in [`ORDER`], or the bus refused it.
pub fn listen_local(
    bus: &dyn Bus,
    id: &'static str,
    run: impl Fn(&Browse) + Clone + 'static,
) -> Result<(), String> {
    let Some((_, after)) = ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {SCOPE}"));
    };
    declare(bus);
    let opts = || {
        let opts = ListenOpts::new().owner(BUS_OWNER);
        match after {
            Some(after) => opts.after(*after),
            None => opts,
        }
    };
    bus.unlisten(SCOPE, id);
    bus.unlisten(FILTERS, id);
    let on_scope = run.clone();
    bus.listen_local::<LibraryScope>(id, opts(), move |browse, reactions| {
        on_scope(browse);
        reactions.ran.push(id.to_owned());
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())?;
    bus.listen_local::<LibraryFilters>(id, opts(), move |browse, reactions| {
        run(browse);
        reactions.ran.push(id.to_owned());
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// Passes `browse` through [`LibraryScope`] on `bus`: the listeners
/// that ran, in order.
pub fn pass_scope(bus: &dyn Bus, browse: Browse) -> Vec<String> {
    let altered = bus.alter::<LibraryScope>(browse, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{SCOPE}: {failure}");
    }
    altered.value.ran
}

/// Passes `browse` through [`LibraryFilters`] on `bus`: the listeners
/// that ran, in order.
pub fn pass_filters(bus: &dyn Bus, browse: Browse) -> Vec<String> {
    let altered = bus.alter::<LibraryFilters>(browse, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{FILTERS}: {failure}");
    }
    altered.value.ran
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_points_are_helios_s_and_name_each_once() {
        let mut ids: Vec<&str> = POINTS.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.iter().all(|id| id.starts_with("helios.library.")));
        ids.dedup();
        assert_eq!(ids.len(), 2);
        assert!(ORDER.iter().all(|(l, _)| l.starts_with("helios.")));
    }
}
