//! The photo operations: what each one is, on the bus, and the state of
//! the ones running on each photo.
//!
//! - **Declared on the bus.** Each operation is declared once by the
//!   module that owns it ([`Operation`]): its class (a catalogue field, a
//!   layer of the edit, new pixels, files), the bytes it needs, its
//!   preview, where its authoritative work runs, its cost and its undo.
//!   The declarations are gathered through the request point
//!   [`PhotoOps`] (`helios.photo.ops`): each module adds its own from its
//!   listener (Helios's core ones from [`CORE_LISTENER`], [`CORE`]), and
//!   [`list`] passes the point to read them all. A plugin declares its
//!   operations the same way, under its own listener.
//! - **Facts on the journal.** A library write that acts on photos is
//!   one of these operations: once the node runs it,
//!   `helios.photo.op.started` is published with the operation and the
//!   photos, then `helios.photo.op.done` or `helios.photo.op.failed` with
//!   the reason ([`FACTS`]).
//! - **A per-photo state.** [`States`] holds, by photo, the operation
//!   asked and not written yet, or the last one that failed and why. The
//!   Library keeps it and its displays read it, as they read why a photo
//!   shows no picture: a symbol, never text on screen. An operation shows
//!   nothing for its first [`SHOW_AFTER`]: a turn written at once shows
//!   only the turned picture. Past that, the grid cell carries a
//!   "writing" badge of the icon registry and the viewer egui-pop's busy
//!   pip, each named by the operation and where it writes in its tooltip.
//!   A failure carries the danger symbol with its reason, until another
//!   operation is asked on that photo.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui_pop::api::bus::bus_contract::PointId;
use egui_pop::api::bus::bus_contract::{
    self, Bus, ListenOpts, Point, PointDecl, PointKind, Refused,
};
use helios_core::Message;
use serde::Serialize;

/// The request that gathers the operations' declarations.
pub const OPS: &str = "helios.photo.ops";
/// The listener that adds Helios's own operations ([`CORE`]).
pub const CORE_LISTENER: &str = "helios.photo.ops.core";
/// The owner of the listener.
pub const BUS_OWNER: &str = "helios.photo";

/// The fact said when the node starts an operation on photos.
pub const STARTED: &str = "helios.photo.op.started";
/// The fact said when an operation was written.
pub const DONE: &str = "helios.photo.op.done";
/// The fact said when an operation was refused or failed, with why.
pub const FAILED: &str = "helios.photo.op.failed";

/// How long an operation runs before its photos show it.
pub const SHOW_AFTER: Duration = Duration::from_millis(300);

/// What an operation changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// A catalogue field, maybe its sidecar.
    Metadata,
    /// A non-destructive step of an edit or a version, rendered on demand.
    Layer,
    /// New pixels, in a new file or version.
    Pixel,
    /// Files moved, renamed or deleted, no new pixels.
    Files,
}

/// What an operation needs to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    /// The catalogue only.
    Catalogue,
    /// A rendition of the photo (a thumbnail, a preview).
    Rendition,
    /// The original's bytes.
    Original,
    /// The files at hand, to write beside them.
    Sidecar,
}

/// What shows before the operation is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Preview {
    /// Nothing until it is written.
    None,
    /// The new value, shown at once and read back after.
    Value,
    /// The picture held, turned or flipped at once.
    Texture,
    /// A held rendition rendered again with the change.
    Proxy,
}

/// Where the operation's authoritative work may run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunsOn {
    /// The node that holds the library (the catalogue's writer).
    Library,
    /// The node holding each copy.
    Holder,
    /// This desktop, on bytes fetched to it.
    Local,
    /// Wherever it costs least.
    Any,
}

/// How long an operation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cost {
    /// Under 50 ms: no job.
    Instant,
    /// Under 2 s.
    Short,
    /// Always a job.
    Long,
}

/// How the operation is undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Undo {
    /// A step of the library's history.
    LibraryStep,
    /// A step of the edit's history.
    EditStep,
    /// The files' journal (`library.files.undo`).
    Journal,
    /// The system trash.
    SystemTrash,
    /// Not undone.
    None,
}

/// An operation on photos, as its module declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// Its bus name (`helios.photo.rotate`, a plugin's under its prefix).
    pub id: &'static str,
    pub class: Class,
    pub needs: Needs,
    pub preview: Preview,
    pub runs_on: RunsOn,
    pub cost: Cost,
    pub undo: Undo,
}

/// Photos turned.
pub const ROTATE: &str = "helios.photo.rotate";
/// Photos' marks set: rating, flag, labels, tags, title.
pub const MARKS: &str = "helios.photo.marks";
/// Photos taken out of the Library.
pub const REMOVE: &str = "helios.photo.remove";
/// Photos put back from the Library's trash.
pub const RESTORE: &str = "helios.photo.restore";
/// A version made of each photo.
pub const DUPLICATE: &str = "helios.photo.duplicate";
/// A version switched or removed.
pub const VERSION: &str = "helios.photo.version";
/// Photos grouped, ungrouped, a stack's top set.
pub const STACK: &str = "helios.photo.stack";
/// RAW and JPEG files paired or unpaired.
pub const PAIR: &str = "helios.photo.pair";
/// Photos' metadata saved to their sidecars.
pub const SAVE_METADATA: &str = "helios.photo.save_metadata";
/// Photos' files renamed or moved.
pub const FILES: &str = "helios.photo.files";
/// Photos' files sent to the system trash.
pub const TRASH: &str = "helios.photo.trash";
/// The camera's look fitted on raws.
pub const LOOK_FIT: &str = "helios.photo.look_fit";
/// Photos exported to new files.
pub const EXPORT: &str = "helios.photo.export";

/// Helios's own operations.
pub const CORE: &[Operation] = {
    use {Class as C, Cost as K, Needs as N, Preview as P, RunsOn as R, Undo as U};
    const fn op(
        id: &'static str,
        class: Class,
        needs: Needs,
        preview: Preview,
        runs_on: RunsOn,
        cost: Cost,
        undo: Undo,
    ) -> Operation {
        Operation {
            id,
            class,
            needs,
            preview,
            runs_on,
            cost,
            undo,
        }
    }
    &[
        op(
            ROTATE,
            C::Metadata,
            N::Catalogue,
            P::Texture,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            MARKS,
            C::Metadata,
            N::Catalogue,
            P::Value,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            REMOVE,
            C::Metadata,
            N::Catalogue,
            P::None,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            RESTORE,
            C::Metadata,
            N::Catalogue,
            P::None,
            R::Library,
            K::Instant,
            U::None,
        ),
        op(
            DUPLICATE,
            C::Layer,
            N::Catalogue,
            P::None,
            R::Library,
            K::Short,
            U::None,
        ),
        op(
            VERSION,
            C::Layer,
            N::Catalogue,
            P::None,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            STACK,
            C::Metadata,
            N::Catalogue,
            P::None,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            PAIR,
            C::Metadata,
            N::Catalogue,
            P::None,
            R::Library,
            K::Instant,
            U::LibraryStep,
        ),
        op(
            SAVE_METADATA,
            C::Metadata,
            N::Sidecar,
            P::None,
            R::Holder,
            K::Long,
            U::None,
        ),
        op(
            FILES,
            C::Files,
            N::Sidecar,
            P::None,
            R::Holder,
            K::Long,
            U::Journal,
        ),
        op(
            TRASH,
            C::Files,
            N::Sidecar,
            P::None,
            R::Holder,
            K::Long,
            U::SystemTrash,
        ),
        op(
            LOOK_FIT,
            C::Layer,
            N::Original,
            P::None,
            R::Local,
            K::Long,
            U::LibraryStep,
        ),
        op(
            EXPORT,
            C::Pixel,
            N::Original,
            P::None,
            R::Local,
            K::Long,
            U::None,
        ),
    ]
};

/// The operations declared, as the request gathers them.
#[derive(Clone, Debug, Default)]
pub struct Declared {
    pub operations: Vec<Operation>,
}

/// The request that gathers the operations' declarations: each module's
/// listener adds its own.
pub struct PhotoOps;

impl Point for PhotoOps {
    const ID: PointId = PointId::new(OPS);
    type Input = ();
    type Value = Declared;
    const KIND: PointKind = PointKind::Request;
}

/// The operations' point, its contract with the application's bus:
/// declared by [`declare`].
pub const POINTS: &[PointDecl] = &[PointDecl::of::<PhotoOps>(
    "The operations on photos, each declared by its module: its class, the bytes it needs, its preview, where it runs, its cost and its undo",
)
.fail_closed()];

/// The facts of the operations run on photos.
pub const FACTS: &[helios_core::FactDecl] = {
    use helios_core::FactDecl;
    const DATA: &str = "{op, photos[, reason]}";
    &[
        FactDecl::json(STARTED, DATA, "An operation on photos started"),
        FactDecl::json(DONE, DATA, "An operation on photos was written"),
        FactDecl::json(FAILED, DATA, "An operation on photos failed, and why"),
    ]
};

/// Declares [`POINTS`] on `bus` (once).
pub fn declare(bus: &dyn Bus) {
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "photo operations: {refused}");
        }
    }
}

/// Registers Helios's own operations ([`CORE`]) on `bus`, under
/// [`CORE_LISTENER`]; one there already is replaced.
///
/// # Errors
/// The bus refused it.
pub fn listen_core(bus: &dyn Bus) -> Result<(), String> {
    declare(bus);
    bus.unlisten(OPS, CORE_LISTENER);
    bus.listen::<PhotoOps>(
        CORE_LISTENER,
        ListenOpts::new().owner(BUS_OWNER),
        |(), declared: &mut Declared| {
            declared.operations.extend_from_slice(CORE);
            Ok(())
        },
    )
    .map_err(|e| e.to_string())
}

/// The operations declared on `bus`, gathered from every listener of
/// [`PhotoOps`]. Fail-closed: a listener that fails refuses the whole
/// list, logged, and the list is then empty.
pub fn list(bus: &dyn Bus) -> Vec<Operation> {
    declare(bus);
    let altered = bus.alter::<PhotoOps>((), Declared::default());
    for failure in &altered.failures {
        log::warn!(target: "helios", "{failure}");
    }
    if let Some(r) = altered.refused {
        log::warn!(target: "helios", "{OPS}: {}", r.reason);
        return Vec::new();
    }
    altered.value.operations
}

/// The operation declared under `id` in Helios's own table.
pub fn core(id: &str) -> Option<&'static Operation> {
    CORE.iter().find(|o| o.id == id)
}

/// An operation's name, as its symbol's tooltip says it.
pub fn name(id: &str) -> Message {
    match id {
        ROTATE => Message::new("gui-photo-op-rotate", "Rotate"),
        MARKS => Message::new("gui-photo-op-marks", "Marks"),
        REMOVE => Message::new("gui-photo-op-remove", "Remove from Library"),
        RESTORE => Message::new("gui-photo-op-restore", "Put back"),
        DUPLICATE => Message::new("gui-photo-op-duplicate", "Duplicate"),
        VERSION => Message::new("gui-photo-op-version", "Version"),
        STACK => Message::new("gui-photo-op-stack", "Stack"),
        PAIR => Message::new("gui-photo-op-pair", "RAW+JPEG pair"),
        SAVE_METADATA => Message::new("gui-photo-op-save-metadata", "Save metadata to files"),
        FILES => Message::new("gui-photo-op-files", "Rename or move"),
        TRASH => Message::new("gui-photo-op-trash", "Move to Trash"),
        LOOK_FIT => Message::new("gui-photo-op-look-fit", "Fit camera look"),
        EXPORT => Message::new("gui-photo-op-export", "Export"),
        other => Message::new("gui-photo-op-other", "{ $id }").with("id", other),
    }
}

/// An operation's state on one photo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Asked, not written yet, since then.
    Running { op: &'static str, since: Instant },
    /// Refused or failed, and why.
    Failed { op: &'static str, reason: String },
}

/// What a photo's display shows of its operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown<'a> {
    /// Running for longer than [`SHOW_AFTER`].
    Writing(&'static str),
    /// Failed, and why.
    Failed(&'static str, &'a str),
}

impl Shown<'_> {
    /// Its symbol, an icon of egui-pop's registry.
    pub fn icon(self) -> &'static str {
        match self {
            Shown::Writing(_) => "phosphor:floppy-disk",
            Shown::Failed(..) => "phosphor:x-circle",
        }
    }

    /// Its plain words, for the tooltip and the accessible name: the
    /// operation, and where it writes or why it failed.
    pub fn words(self, ctx: &egui::Context) -> String {
        let text = |m: Message| crate::i18n::text(ctx, m);
        match self {
            Shown::Writing(op) => {
                let what = text(name(op));
                let files = core(op).is_some_and(|o| o.needs == Needs::Sidecar);
                text(if files {
                    Message::new(
                        "gui-photo-op-writing-files",
                        "{ $what }: writing the files…",
                    )
                    .with("what", what)
                } else {
                    Message::new(
                        "gui-photo-op-writing-catalogue",
                        "{ $what }: writing the catalogue…",
                    )
                    .with("what", what)
                })
            }
            Shown::Failed(op, reason) => text(
                Message::new("gui-photo-op-failed", "{ $what } failed: { $reason }")
                    .with("what", text(name(op)))
                    .with("reason", reason.to_string()),
            ),
        }
    }
}

/// The operations' state, by photo (hex id).
#[derive(Debug, Default)]
pub struct States {
    by_photo: HashMap<String, State>,
    /// The photos whose running operation already shows.
    showing: std::collections::HashSet<String>,
}

impl States {
    /// `op` asked on `photos` at `now`: a failure said before goes; one
    /// running already keeps its start.
    pub fn asked(&mut self, op: &'static str, photos: &[String], now: Instant) {
        for photo in photos {
            if matches!(self.by_photo.get(photo), Some(State::Running { .. })) {
                continue;
            }
            self.showing.remove(photo);
            self.by_photo
                .insert(photo.clone(), State::Running { op, since: now });
        }
    }

    /// `op` written on `photos`.
    pub fn done(&mut self, op: &'static str, photos: &[String]) {
        for photo in photos {
            if matches!(self.by_photo.get(photo), Some(State::Running { op: o, .. }) if *o == op) {
                self.by_photo.remove(photo);
                self.showing.remove(photo);
            }
        }
    }

    /// `op` refused or failed on `photos`, for `reason`.
    pub fn failed(&mut self, op: &'static str, photos: &[String], reason: &str) {
        for photo in photos {
            self.showing.remove(photo);
            self.by_photo.insert(
                photo.clone(),
                State::Failed {
                    op,
                    reason: reason.to_string(),
                },
            );
        }
    }

    /// The state of `photo`'s operation, if any.
    pub fn of(&self, photo: &str) -> Option<&State> {
        self.by_photo.get(photo)
    }

    /// What `photo`'s displays show of its operation at `now`.
    pub fn shown(&self, photo: &str, now: Instant) -> Option<Shown<'_>> {
        match self.by_photo.get(photo)? {
            State::Running { op, since } => {
                (now.saturating_duration_since(*since) >= SHOW_AFTER).then_some(Shown::Writing(op))
            }
            State::Failed { op, reason } => Some(Shown::Failed(op, reason)),
        }
    }

    /// Whether a photo's running operation started to show since the last
    /// call: its displays then redraw.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for (photo, state) in &self.by_photo {
            if let State::Running { since, .. } = state
                && now.saturating_duration_since(*since) >= SHOW_AFTER
            {
                changed |= self.showing.insert(photo.clone());
            }
        }
        changed
    }

    /// Whether no operation is running or failed.
    pub fn is_empty(&self) -> bool {
        self.by_photo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photos(ids: &[&str]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn an_operation_shows_only_past_its_delay_and_goes_once_written() {
        let t0 = Instant::now();
        let mut s = States::default();
        s.asked(ROTATE, &photos(&["a"]), t0);
        assert_eq!(s.shown("a", t0 + Duration::from_millis(100)), None);
        assert!(!s.tick(t0 + Duration::from_millis(100)));
        let later = t0 + SHOW_AFTER;
        assert_eq!(s.shown("a", later), Some(Shown::Writing(ROTATE)));
        assert!(s.tick(later));
        assert!(!s.tick(later), "said once");
        // Asked again while it runs: it keeps its start.
        s.asked(ROTATE, &photos(&["a"]), later);
        assert_eq!(s.shown("a", later), Some(Shown::Writing(ROTATE)));
        s.done(ROTATE, &photos(&["a"]));
        assert_eq!(s.shown("a", later), None);
        assert!(s.is_empty());
    }

    #[test]
    fn a_failure_stays_with_its_reason_until_another_operation_is_asked() {
        let t0 = Instant::now();
        let mut s = States::default();
        s.asked(MARKS, &photos(&["a", "b"]), t0);
        s.failed(MARKS, &photos(&["a"]), "catalogue busy");
        s.done(MARKS, &photos(&["b"]));
        assert_eq!(
            s.shown("a", t0),
            Some(Shown::Failed(MARKS, "catalogue busy"))
        );
        assert_eq!(s.shown("b", t0), None);
        s.asked(ROTATE, &photos(&["a"]), t0);
        assert!(matches!(s.of("a"), Some(State::Running { op: ROTATE, .. })));
    }

    #[test]
    fn helios_operations_are_declared_once_each_with_a_name() {
        let mut ids: Vec<_> = CORE.iter().map(|o| o.id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "an operation declared twice");
        for op in CORE {
            assert!(op.id.starts_with("helios.photo."), "{}", op.id);
            assert_ne!(
                name(op.id).key,
                "gui-photo-op-other",
                "{} has no name",
                op.id
            );
        }
    }
}
