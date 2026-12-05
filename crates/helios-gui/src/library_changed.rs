//! The library changed, one signal.
//!
//! The vault says its library changed four ways (`helios.vault.library_changed`,
//! `helios.vault.locations_changed`, `helios.vault.changed_outside`,
//! `helios.vault.captures_set`), its stacks two (`helios.vault.stack_changed`,
//! `helios.library.decision`), and the desktop says it once an import ended
//! (`import.ended`'s `library.refill`) or a library step was undone or
//! redone ([`Publisher::changed`]); the node says an import through it
//! ended (`helios.library.imported`, its record in the import history).
//! [`crate::persist::Persist`] gathers
//! what one pass heard into one [`Change`] (its [`Kind`]s, and who said
//! it) and passes it once through the hook point [`LibraryChanged`], its
//! listeners in the order [`ORDER`] declares; once the Library read
//! again lands, the shell passes [`LibraryFilled`] ([`FILLED_ORDER`]).
//! Both are said on the journal (`library.changed`, `library.filled`)
//! with the listeners that ran (`ran`).
//!
//! The listeners of both points hold the interface's state (`Rc`): they
//! are local listeners ([`listen_changed`], [`listen_filled_local`],
//! [`listen_fill_local`]),
//! bound to the interface's thread, each doing its own part inside the
//! pass, `library.changed`'s only when the change concerns them
//! ([`wants`]). Their state is shared between the shell
//! ([`crate::shell::Shell::library_parts`]) and the persistence layer
//! (the reads off the interface's thread, [`crate::persist::Persist`]).
//!
//! A Library view's own query (a folder, a collection, a filter chosen)
//! is a fill too, with an id of its own: asked, it passes through
//! [`LibraryFill`] (`helios.library.fill`), whose [`GRID`] empties the
//! view's grid when the selection is new and makes it wait for that id;
//! answered, through [`LibraryFilled`] naming the query it answers
//! ([`Answer`]), whose [`GRID`] shows it, or drops it when the view
//! waits for a newer query. The photos of a selection are never shown
//! under another, whatever the source's latency (this computer, a
//! node). Both are said on the journal, the answer with `dropped`.
//!
//! While it runs, the query's progress passes [`LibraryProgress`]
//! (`helios.library.progress`): how many photos the node counted
//! (`expected`, once its cursor is open), how many ids came
//! (`received`, those just come in `came`), and the node it waits on
//! (`waiting_on`). [`GRID`] keeps it for the view waiting for that
//! query (an older query's is dropped): before the count, the empty
//! grid shows a delayed loader, or the offline-node symbol; once it is
//! in, the grid lays out a pending cell per photo expected, which the
//! ids that came fill in order, until the answer leaves none.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender};

use egui_pop::api::bus::bus_contract::PointId;
use egui_pop::api::bus::bus_contract::{
    self, Bus, HookError, ListenOpts, Point, PointDecl, Refused,
};
use serde_json::{Value, json};

/// The hook point a change of the library passes through, and the
/// journal's event once it did.
pub const CHANGED: &str = "helios.library.changed";
/// The hook point the Library read again passes through once shown,
/// and the journal's event once it did.
pub const FILLED: &str = "helios.library.filled";
/// The owner of the desktop's listeners of both points.
pub const BUS_OWNER: &str = "helios.library";

/// The volumes read again (the Storage page, the Library's volume names
/// and badges).
pub const VOLUMES: &str = "helios.library.volumes";
/// The Library read again, off the interface's thread (its cursor's
/// delta), and its thumbnails. Also the hook point a Library view's own
/// query passes through when asked ([`LibraryFill`]), and the journal's
/// event once it did.
pub const FILL: &str = "helios.library.fill";
/// The Library views' grids: emptied when a new selection's query is
/// asked ([`LibraryFill`]), filled with the answer to the query they
/// wait for ([`LibraryFilled`]), an older one's dropped.
pub const GRID: &str = "helios.library.grid";
/// The albums and the quick collection read again.
pub const ALBUMS: &str = "helios.library.albums";
/// The stacks read again; after an import, the stacks it suggests to
/// review (when the workspace asks for them).
pub const STACKS: &str = "helios.library.stacks";
/// The Library's import sessions read again (its Imports section).
pub const IMPORTS: &str = "helios.library.imports";
/// The photos an import brought selected, once the Library holds them
/// (the same listener as `import.ended`'s, which names them).
pub const SELECT: &str = crate::import_end::SELECT;

/// The listeners of [`LibraryChanged`], each with the one it runs after:
/// the order they run in.
pub const ORDER: &[(&str, Option<&str>)] = &[
    (VOLUMES, None),
    (FILL, Some(VOLUMES)),
    (ALBUMS, Some(FILL)),
    (STACKS, Some(ALBUMS)),
    (IMPORTS, Some(STACKS)),
];

/// The listeners of [`LibraryFilled`], in order.
pub const FILLED_ORDER: &[(&str, Option<&str>)] = &[(SELECT, None), (GRID, Some(SELECT))];

/// The listeners of [`LibraryFill`], in order.
pub const FILL_ORDER: &[(&str, Option<&str>)] = &[(GRID, None)];

/// The hook point a Library view's query's progress passes through, and
/// the journal's event once it did.
pub const PROGRESS: &str = "helios.library.progress";

/// The listeners of [`LibraryProgress`], in order.
pub const PROGRESS_ORDER: &[(&str, Option<&str>)] = &[(GRID, None)];

/// What changed in the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Photos put in or taken out (an import, an undo or a redo, the
    /// trash, another client).
    Contents,
    /// Where the copies are, or their state (a scan, a disk plugged in
    /// or out, a file changed outside Helios).
    Locations,
    /// When photos were taken (their capture times set).
    Captures,
    /// The stacks, or the suggestions waiting.
    Stacks,
    /// An import recorded in the import history (any client's).
    Imports,
}

impl Kind {
    /// Its name, as the journal says it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Contents => "contents",
            Kind::Locations => "locations",
            Kind::Captures => "captures",
            Kind::Stacks => "stacks",
            Kind::Imports => "imports",
        }
    }

    /// What a vault event of kind `event` says changed, if anything here.
    pub fn of_event(event: &str) -> Option<Kind> {
        match event {
            helios_vault::LIBRARY_CHANGED => Some(Kind::Contents),
            helios_vault::LOCATIONS_CHANGED | helios_vault::changed::CHANGED_OUTSIDE => {
                Some(Kind::Locations)
            }
            helios_vault::capture::CAPTURES_SET => Some(Kind::Captures),
            "helios.vault.stack_changed" | "helios.library.decision" => Some(Kind::Stacks),
            "helios.library.imported" => Some(Kind::Imports),
            _ => None,
        }
    }
}

/// Who said the library changed: the vault's events, an import's end,
/// a library step undone or redone.
pub const BY_VAULT: &str = "vault";
/// An import ended ([`crate::import_end::REFILL`]).
pub const BY_IMPORT: &str = "import";
/// A library step undone or redone.
pub const BY_HISTORY: &str = "history";

/// What one pass heard changed, as [`LibraryChanged`]'s listeners read
/// it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub kinds: BTreeSet<Kind>,
    /// Who said it ([`BY_VAULT`], [`BY_IMPORT`], [`BY_HISTORY`]).
    pub by: BTreeSet<&'static str>,
}

impl Change {
    /// Adds `kind`, said by `by`.
    pub fn add(&mut self, kind: Kind, by: &'static str) {
        self.kinds.insert(kind);
        self.by.insert(by);
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    /// As the journal says it.
    pub fn to_json(&self) -> Value {
        json!({
            "kinds": self.kinds.iter().map(|k| k.name()).collect::<Vec<_>>(),
            "by": self.by,
        })
    }
}

/// Whether listener `id` of [`LibraryChanged`] has a part in `change`.
pub fn wants(id: &str, change: &Change) -> bool {
    let any = |kinds: &[Kind]| kinds.iter().any(|k| change.kinds.contains(k));
    match id {
        VOLUMES | FILL => any(&[Kind::Contents, Kind::Locations, Kind::Captures]),
        ALBUMS => any(&[Kind::Contents]),
        STACKS => any(&[Kind::Stacks]) || change.by.contains(BY_IMPORT),
        IMPORTS => any(&[Kind::Imports]),
        _ => false,
    }
}

/// The Library read again and shown, or a Library view's query
/// answered, as [`LibraryFilled`]'s listeners read it.
#[derive(Clone, Debug, Default)]
pub struct Filled {
    /// How many photos it shows (the Library read again) or takes (a
    /// view's query).
    pub photos: usize,
    /// A Library view's query answered; `None`: the whole Library read
    /// again.
    pub answer: Option<Answer>,
}

/// A Library view's query answered: the query it answers, by id, and
/// what the vault said.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    /// The view (`main`, a Library view's id; Explore's counts with
    /// [`crate::library::scope::FILTERS_QUERY`] after it).
    pub gallery: String,
    /// The query it answers ([`Fill::query`]).
    pub query: u64,
    /// The photos it takes, in its order.
    pub ids: Vec<String>,
    /// How many of them carry each value of each facet.
    pub facets: helios_vault::Facets,
}

/// A Library view's query asked, as [`LibraryFill`]'s listeners read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fill {
    /// The view (as [`Answer::gallery`]).
    pub gallery: String,
    /// Its id, new for each query: its answer names it.
    pub query: u64,
    /// A new selection (a folder, a collection, a filter chosen), not the
    /// same one read again: the grid empties until it is answered.
    pub fresh: bool,
}

impl Fill {
    /// As the journal says it.
    pub fn to_json(&self) -> Value {
        json!({ "gallery": self.gallery, "query": self.query, "fresh": self.fresh })
    }
}

/// A Library view's query on its way, as [`LibraryProgress`]'s
/// listeners read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// The view (as [`Answer::gallery`]).
    pub gallery: String,
    /// The query it is the progress of ([`Fill::query`]).
    pub query: u64,
    /// How many photos it takes, once the node counted them (its cursor
    /// open); `None` before.
    pub expected: Option<usize>,
    /// How many of their ids came so far.
    pub received: usize,
    /// The ids that came since the progress before, in the query's
    /// order: the grid shows them in its pending cells before the
    /// answer. The journal says how many (`came`), not which.
    pub came: Vec<String>,
    /// The node it waits on, by name: another node's folder; `None`:
    /// this computer's.
    pub waiting_on: Option<String>,
}

impl Progress {
    /// As the journal says it.
    pub fn to_json(&self) -> Value {
        json!({
            "gallery": self.gallery,
            "query": self.query,
            "expected": self.expected,
            "received": self.received,
            "came": self.came.len(),
            "waiting_on": self.waiting_on,
        })
    }
}

/// What the points' listeners did, in order.
#[derive(Clone, Debug, Default)]
pub struct Reactions {
    /// The listeners that ran, in their order.
    pub ran: Vec<String>,
    /// [`LibraryFilled`] and [`LibraryProgress`] only: the answer or the
    /// progress was dropped (its view waits for a newer query).
    pub dropped: bool,
}

/// Whether listener `id` of [`LibraryFilled`] has a part in `filled`:
/// the photos an import brought, at the Library read again; the grid,
/// at a view's query answered.
pub fn wants_filled(id: &str, filled: &Filled) -> bool {
    match id {
        GRID => filled.answer.is_some(),
        _ => filled.answer.is_none(),
    }
}

/// The hook point a change of the library passes through.
pub struct LibraryChanged;

impl Point for LibraryChanged {
    const ID: PointId = PointId::new(CHANGED);
    type Input = Change;
    type Value = Reactions;
}

/// The hook point the Library read again passes through once shown.
pub struct LibraryFilled;

impl Point for LibraryFilled {
    const ID: PointId = PointId::new(FILLED);
    type Input = Filled;
    type Value = Reactions;
}

/// The hook point a Library view's query passes through when asked.
pub struct LibraryFill;

impl Point for LibraryFill {
    const ID: PointId = PointId::new(FILL);
    type Input = Fill;
    type Value = Reactions;
}

/// The hook point a Library view's query's progress passes through.
pub struct LibraryProgress;

impl Point for LibraryProgress {
    const ID: PointId = PointId::new(PROGRESS);
    type Input = Progress;
    type Value = Reactions;
}

/// The library's points, this crate's contract with the application's
/// bus: declared by [`declare`].
pub const POINTS: &[PointDecl] = &[
    PointDecl::of::<LibraryChanged>("The library changed: what the desktop reads again")
        .budget(crate::INTERFACE_PASS_BUDGET),
    PointDecl::of::<LibraryFill>(
        "A Library view's query is asked (a new selection empties its grid)",
    ),
    PointDecl::of::<LibraryFilled>(
        "The Library read again is shown, or a view's query answered: what follows it",
    ),
    PointDecl::of::<LibraryProgress>(
        "A Library view's query on its way: the photos expected, received, the node waited on",
    ),
];

/// Declares [`POINTS`] on `bus` (once; a second desktop on the same bus
/// finds them there).
pub fn declare(bus: &dyn Bus) {
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "library: {refused}");
        }
    }
}

fn opts(after: Option<&str>) -> ListenOpts {
    let opts = ListenOpts::new().owner(BUS_OWNER);
    match after {
        Some(after) => opts.after(after),
        None => opts,
    }
}

/// Registers the listener `id` of [`LibraryChanged`] (one of [`ORDER`]'s)
/// on `bus`, in its declared place: a local listener bound to the calling
/// thread (the interface's: its state is `Rc`), doing its part (`run`)
/// inside the pass when the change concerns it ([`wants`]). One there
/// already under `id` is replaced.
///
/// # Errors
/// `id` is not in [`ORDER`], or the bus refused it.
pub fn listen_changed(
    bus: &dyn Bus,
    id: &'static str,
    run: impl Fn(&Change) + 'static,
) -> Result<(), String> {
    let Some((_, after)) = ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {CHANGED}"));
    };
    declare(bus);
    bus.unlisten(CHANGED, id);
    bus.listen_local::<LibraryChanged>(id, opts(*after), move |change, reactions| {
        if wants(id, change) {
            run(change);
            reactions.ran.push(id.to_owned());
        }
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// Registers the listener `id` of [`LibraryFilled`] (one of
/// [`FILLED_ORDER`]'s) on `bus`, in its declared place; its part is done
/// by the one passing the point. One there already under `id` is
/// replaced.
///
/// # Errors
/// `id` is not in [`FILLED_ORDER`], or the bus refused it.
pub fn listen_filled(bus: &dyn Bus, id: &'static str) -> Result<(), String> {
    let Some((_, after)) = FILLED_ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {FILLED}"));
    };
    declare(bus);
    bus.unlisten(FILLED, id);
    bus.listen::<LibraryFilled>(id, opts(*after), move |filled, reactions| {
        if wants_filled(id, filled) {
            reactions.ran.push(id.to_owned());
        }
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// [`listen_filled`] for a listener holding the interface's state (not
/// `Send + Sync`): a local listener bound to the calling thread (the
/// interface's), in the same declared place, doing its part (`run`)
/// inside the pass when it has one ([`wants_filled`]); `run` says
/// whether it dropped an answer.
///
/// # Errors
/// `id` is not in [`FILLED_ORDER`], or the bus refused it.
pub fn listen_filled_local(
    bus: &dyn Bus,
    id: &'static str,
    run: impl Fn(&Filled) -> bool + 'static,
) -> Result<(), String> {
    let Some((_, after)) = FILLED_ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {FILLED}"));
    };
    declare(bus);
    bus.unlisten(FILLED, id);
    bus.listen_local::<LibraryFilled>(id, opts(*after), move |filled, reactions| {
        if wants_filled(id, filled) {
            reactions.dropped |= run(filled);
            reactions.ran.push(id.to_owned());
        }
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// Registers the listener `id` of [`LibraryFill`] (one of
/// [`FILL_ORDER`]'s) on `bus`, bound to the calling thread (the
/// interface's), doing its part (`run`) inside each pass. One there
/// already under `id` is replaced.
///
/// # Errors
/// `id` is not in [`FILL_ORDER`], or the bus refused it.
pub fn listen_fill_local(
    bus: &dyn Bus,
    id: &'static str,
    run: impl Fn(&Fill) + 'static,
) -> Result<(), String> {
    let Some((_, after)) = FILL_ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {FILL}"));
    };
    declare(bus);
    bus.unlisten(FILL, id);
    bus.listen_local::<LibraryFill>(id, opts(*after), move |fill, reactions| {
        run(fill);
        reactions.ran.push(id.to_owned());
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// Registers the listener `id` of [`LibraryProgress`] (one of
/// [`PROGRESS_ORDER`]'s) on `bus`, bound to the calling thread (the
/// interface's), doing its part (`run`) inside each pass; `run` says
/// whether it dropped the progress (its view waits for another query).
/// One there already under `id` is replaced.
///
/// # Errors
/// `id` is not in [`PROGRESS_ORDER`], or the bus refused it.
pub fn listen_progress_local(
    bus: &dyn Bus,
    id: &'static str,
    run: impl Fn(&Progress) -> bool + 'static,
) -> Result<(), String> {
    let Some((_, after)) = PROGRESS_ORDER.iter().find(|(listener, _)| *listener == id) else {
        return Err(format!("`{id}` is not a listener of {PROGRESS}"));
    };
    declare(bus);
    bus.unlisten(PROGRESS, id);
    bus.listen_local::<LibraryProgress>(id, opts(*after), move |progress, reactions| {
        reactions.dropped |= run(progress);
        reactions.ran.push(id.to_owned());
        Ok::<(), HookError>(())
    })
    .map_err(|e| e.to_string())
}

/// Passes `progress` through [`LibraryProgress`] on `bus`: what its
/// listeners did (those that ran; whether it was dropped).
pub fn pass_progress(bus: &dyn Bus, progress: Progress) -> Reactions {
    let altered = bus.alter::<LibraryProgress>(progress, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{PROGRESS}: {failure}");
    }
    altered.value
}

/// Passes `change` through [`LibraryChanged`] on `bus`: the listeners
/// that ran, in order.
pub fn pass_changed(bus: &dyn Bus, change: Change) -> Vec<String> {
    let altered = bus.alter::<LibraryChanged>(change, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{CHANGED}: {failure}");
    }
    altered.value.ran
}

/// Passes `filled` through [`LibraryFilled`] on `bus`: what its
/// listeners did (those that ran, in order; whether the answer was
/// dropped).
pub fn pass_filled(bus: &dyn Bus, filled: Filled) -> Reactions {
    let altered = bus.alter::<LibraryFilled>(filled, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{FILLED}: {failure}");
    }
    altered.value
}

/// Passes `fill` through [`LibraryFill`] on `bus`: the listeners that
/// ran, in order.
pub fn pass_fill(bus: &dyn Bus, fill: Fill) -> Vec<String> {
    let altered = bus.alter::<LibraryFill>(fill, Reactions::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{FILL}: {failure}");
    }
    altered.value.ran
}

/// The order the library points' listeners run in on `bus`.
pub fn order(bus: &dyn Bus) -> String {
    bus_contract::order_dump(bus, &[CHANGED, FILL, FILLED, PROGRESS])
}

/// Where the desktop says the library changed, from any thread: heard
/// with the vault's events at the next pass, and passed with them as one
/// change.
#[derive(Clone)]
pub struct Publisher {
    said: Sender<(Kind, &'static str)>,
    wake: Option<egui::Context>,
}

impl Publisher {
    /// A publisher and where what it says is heard.
    pub fn channel() -> (Publisher, Receiver<(Kind, &'static str)>) {
        let (said, heard) = std::sync::mpsc::channel();
        (Publisher { said, wake: None }, heard)
    }

    /// `ctx` woken once a change is said.
    #[must_use]
    pub fn waking(mut self, ctx: egui::Context) -> Publisher {
        self.wake = Some(ctx);
        self
    }

    /// The library changed (`kind`), said by `by`.
    pub fn changed(&self, kind: Kind, by: &'static str) {
        let _ = self.said.send((kind, by));
        if let Some(ctx) = &self.wake {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listeners_run_in_the_declared_order_and_only_when_concerned() {
        let bus = egui_pop::api::bus::egui_pop_hooks::Kernel::new();
        for (id, _) in ORDER.iter().rev() {
            listen_changed(&bus, id, |_| {}).unwrap();
        }
        let mut change = Change::default();
        change.add(Kind::Contents, BY_IMPORT);
        assert_eq!(pass_changed(&bus, change), [VOLUMES, FILL, ALBUMS, STACKS]);
        let mut change = Change::default();
        change.add(Kind::Locations, BY_VAULT);
        assert_eq!(pass_changed(&bus, change), [VOLUMES, FILL]);
        let mut change = Change::default();
        change.add(Kind::Stacks, BY_VAULT);
        assert_eq!(pass_changed(&bus, change), [STACKS]);
        let mut change = Change::default();
        change.add(Kind::Contents, BY_HISTORY);
        assert_eq!(pass_changed(&bus, change), [VOLUMES, FILL, ALBUMS]);
        let mut change = Change::default();
        change.add(Kind::Imports, BY_VAULT);
        assert_eq!(pass_changed(&bus, change), [IMPORTS]);
    }

    /// Each listener does its own part inside the pass, in the declared
    /// order: done when `pass_changed` returns, nothing left to the one
    /// passing the point.
    #[test]
    fn each_listener_does_its_part_inside_the_pass() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let bus = egui_pop::api::bus::egui_pop_hooks::Kernel::new();
        let done: Rc<RefCell<Vec<String>>> = Rc::default();
        for (id, _) in ORDER {
            let done = done.clone();
            listen_changed(&bus, id, move |change| {
                done.borrow_mut()
                    .push(format!("{id} {}", change.to_json()["kinds"]));
            })
            .unwrap();
        }
        let mut change = Change::default();
        change.add(Kind::Locations, BY_VAULT);
        let ran = pass_changed(&bus, change);
        assert_eq!(ran, [VOLUMES, FILL]);
        assert_eq!(
            *done.borrow(),
            [
                "helios.library.volumes [\"locations\"]",
                "helios.library.fill [\"locations\"]"
            ]
        );
        assert!(
            order(&bus).contains(
                "helios.library.fill (owner helios.library): local; after helios.library.volumes"
            ),
            "{}",
            order(&bus)
        );
    }

    #[test]
    fn a_listener_not_declared_is_refused() {
        let bus = egui_pop::api::bus::egui_pop_hooks::Kernel::new();
        assert!(listen_changed(&bus, "nobody.knows", |_| {}).is_err());
        assert!(listen_filled(&bus, FILL).is_err());
    }

    #[test]
    fn the_vault_events_say_their_kind() {
        assert_eq!(
            Kind::of_event(helios_vault::LIBRARY_CHANGED),
            Some(Kind::Contents)
        );
        assert_eq!(
            Kind::of_event(helios_vault::changed::CHANGED_OUTSIDE),
            Some(Kind::Locations)
        );
        assert_eq!(
            Kind::of_event(helios_vault::capture::CAPTURES_SET),
            Some(Kind::Captures)
        );
        assert_eq!(
            Kind::of_event("helios.vault.stack_changed"),
            Some(Kind::Stacks)
        );
        assert_eq!(
            Kind::of_event("helios.library.imported"),
            Some(Kind::Imports)
        );
        assert_eq!(Kind::of_event("helios.vault.field_changed"), None);
    }
}
