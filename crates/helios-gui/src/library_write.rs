//! What the Library asks written in the vault, on the bus: a request
//! asked while the Library draws or runs a command, heard after the
//! drawing in the same pass.
//!
//! The Library holds no vault. A photo removed, turned, duplicated or
//! trashed, a stack grouped, a keyword renamed, metadata set, files
//! paired, a version switched or removed, an album changed, a stack
//! expanded, the metadata templates changed: each is asked on
//! [`LibraryWrite`] (`library.write`) with the undo batch it was asked
//! in, through bus-contract's `Defer` ([`ask`]): the
//! Library is borrowed while it draws, so its listener runs after the
//! drawing (egui-pop drains the asks once per pass, and before it
//! quits). The listener, the host's (`persist.library`), adds each to
//! the writes the node runs in turn, in ask order, so an undo batch made
//! of several asks stays in one queue in the order it was made.
//!
//! The asker gets nothing back: what the write did is said by the
//! library's events (`library.changed`) and the history's steps.

use egui_pop::api::bus::bus_contract::PointId;
use egui_pop::api::bus::bus_contract::{self, Bus, Point, PointDecl, PointKind, Refused};
use egui_pop::api::bus::bus_contract_defer::BusDefer as _;

use crate::library::{
    AlbumEdit, Batch, KeywordAsk, MetaEdit, PairAsk, StackAsk, Template, TrashAsk, Turn, VersionAsk,
};

/// The request a Library write is asked on.
pub const WRITE: &str = "helios.library.write";

/// A write the Library asks of the vault.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteAsk {
    /// Photos taken out of the Library (`library.images.remove`).
    Remove(Vec<String>, Batch),
    /// Photos turned (`library.images.rotate`).
    Rotate(Vec<String>, Turn, Batch),
    /// Photos duplicated (`library.images.duplicate`).
    Duplicate(Vec<String>, helios_vault::versions::DuplicateFrom),
    /// Photos' metadata saved to their sidecars (`library.sidecars.write`).
    SaveMetadata(Vec<String>),
    /// Photos' files to the trash, confirmed or to ask first.
    Trash(TrashAsk),
    /// Photos' files renamed or moved, or a missing folder relinked
    /// (`library.files.*`, `library.folder.relink`): previewed and asked
    /// first unless confirmed.
    Files(crate::library::FilesAsk),
    /// Photos put back from the Library trash (`library.images.restore`).
    Restore(Vec<String>),
    /// Empty Trash (`library.trash.empty`): confirmed, else to ask first.
    EmptyTrash(bool),
    /// Photos grouped, ungrouped, a stack's top set.
    Stack(StackAsk, Batch),
    /// A keyword branch renamed or merged.
    Keyword(KeywordAsk, Batch),
    /// Photos' metadata set as a group.
    Meta(MetaEdit, Batch),
    /// RAW+JPEG files paired or unpaired.
    Pair(PairAsk, Batch),
    /// A version switched or removed (confirmed, or to ask first).
    Version(VersionAsk, Batch),
    /// An album changed.
    Album(AlbumEdit, Batch),
    /// A stack expanded or collapsed.
    Expand(String, bool),
    /// The metadata templates, written back.
    Templates(Vec<Template>),
}

impl WriteAsk {
    /// What the write does to photos, and the photos it targets: for the
    /// log, which names every photo a write acts on.
    pub fn targets(&self) -> Option<(&'static str, &[String])> {
        match self {
            WriteAsk::Remove(ids, _) => Some(("remove", ids)),
            WriteAsk::Rotate(ids, turn, _) => Some((
                match turn {
                    Turn::Left => "rotate left",
                    Turn::Right => "rotate right",
                    Turn::Reset => "reset rotation",
                },
                ids,
            )),
            WriteAsk::Duplicate(ids, _) => Some(("duplicate", ids)),
            WriteAsk::SaveMetadata(ids) => Some(("save metadata", ids)),
            WriteAsk::Trash(t) => Some(("trash", &t.images)),
            WriteAsk::Files(f) => Some(("files", &f.images)),
            WriteAsk::Restore(ids) => Some(("restore", ids)),
            WriteAsk::Meta(edit, _) => Some(("marks", &edit.images)),
            _ => None,
        }
    }
}

/// The ids a log line names: the first ten, then how many more.
fn named(ids: &[String]) -> String {
    const SHOWN: usize = 10;
    let shown = ids
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match ids.len().checked_sub(SHOWN) {
        Some(more) if more > 0 => format!("{shown} and {more} more"),
        _ => shown,
    }
}

/// The request a Library write is asked on: heard after the drawing.
pub struct LibraryWrite;

impl Point for LibraryWrite {
    const ID: PointId = PointId::new(WRITE);
    type Input = WriteAsk;
    type Value = ();
    const KIND: PointKind = PointKind::Request;
}

/// The Library's write point, its contract with the application's bus:
/// declared by [`declare`].
pub const POINTS: &[PointDecl] = &[PointDecl::of::<LibraryWrite>(
    "A write the Library asks of the vault (remove, turn, duplicate, save metadata to files, rename, move and relink files, trash, stacks, keywords, metadata, pairs, versions, albums, expansions, templates), with its undo batch: heard after the drawing, sent to the node in ask order",
)
.fail_closed()];

/// Declares [`POINTS`] on `bus` (once).
pub fn declare(bus: &dyn Bus) {
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "library: {refused}");
        }
    }
}

/// Asks `write` on `bus`, heard after the drawing; on a bus without
/// `Defer`, at once. Fail-closed (the point is declared so): a listener
/// that fails refuses the write, and egui-pop's drain logs it.
pub fn ask(bus: &dyn Bus, write: WriteAsk) {
    declare(bus);
    if let Some((what, ids)) = write.targets() {
        log::info!(target: "helios::library", "write {what}: {}", named(ids));
    }
    if let Some(defer) = bus.defer() {
        defer.ask::<LibraryWrite>(write, ());
    } else if let Some(r) = bus.alter::<LibraryWrite>(write, ()).refused {
        log::warn!(target: "helios", "{r}");
    }
}
