//! What the desktop keeps in the vault, and how it hears about changes.
//!
//! The shell itself holds no vault: [`Persist`] is the host's link
//! between them. Once per frame ([`Persist::frame`]) it
//!
//! - writes what the user changed in the library, as field commands in one
//!   batch, through the desktop's node (`library.fields.set` on its
//!   in-process client, [`Persist::node`]): the call runs off the UI
//!   thread and its answer is picked up at a later frame. The writes go
//!   in two lanes, quick catalogue writes and slow ones (files, many
//!   rows, an edit saved), each lane one write at a time in the order
//!   made; a quick write passes a slow one only when they share no photo
//!   nor anything else, so a turn or a mark never waits behind sidecars
//!   being written (`lanes`). Whether the batch is
//!   kept or refused, the touched images are read back through the node
//!   (`library.fields.get`) and shown as the vault holds them, so a failed
//!   write never leaves the grid showing a value that is not stored (and
//!   a field another process changed meanwhile shows too);
//! - applies the vault's `helios.vault.field_changed` events (from any writer in
//!   this process sharing its bus) to the library, and reads its stacks
//!   again on `helios.vault.stack_changed`;
//! - reads the library through the node, off the UI thread: its photos
//!   through a cursor (`cursor.open`, `cursor.window`, `cursor.refresh`)
//!   and a [`ReadCache`] the bus's events keep true, the search filter's
//!   photos and facet counts (`library.facets`); a coming frame shows
//!   what was read ([`Persist::ask_fill`]). Keeps a stack expanded or
//!   collapsed as the user left it;
//! - answers the Stacks panel through the node: a new `stacks.suggest`
//!   proposal, a proposal accepted (all of it or corrected) or declined,
//!   as the user (`library.stacks.suggest`, `.accept`, `.decline`), in
//!   turn with the library's other writes; the stacks and the proposals
//!   waiting (`library.stacks.list`, `library.stacks.decisions`) are read
//!   with the library, and again off the UI thread on
//!   `helios.vault.stack_changed` and `helios.library.decision`;
//! - saves the edit of the image shown ([`Persist::open_image`]), with
//!   the labels and locks of its mask nodes (its `marks`) and the modules
//!   bypassed, as a version each time the value store commits a step: a
//!   write outside a gesture, the end of a gesture (a drag is one step,
//!   saved once when it ends), an undo, a redo. While a gesture goes on, what it changed
//!   is saved every [`FLUSH_SECONDS`] as a version labelled "in progress",
//!   so a crash in the middle of a long drag loses at most that much of
//!   it; a drag saved that way and then cancelled saves the values it put
//!   back, so the given-up values never stay the latest edit. Each
//!   version names who made its step (the user, an agent, a script), and
//!   each save is announced on the bus as `helios.edit.saved`, and keeps whether
//!   the edit changes the photo from its original (its `edited` field, the
//!   Library's and the filmstrip's "edited" badge);
//! - pins the image's history snapshots taken since (see
//!   `crate::edit_snapshots`): once the edit is saved, a snapshot taken
//!   at the step it holds is pinned to that version, and the image's
//!   pinned snapshots are kept in the vault; they are read back, with
//!   the values of their versions, when the image opens.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui_pop::api::bus::bus_contract;
use helios_core::{Bus, Envelope, Graph, Message, NodeId, Params};
use helios_inspect::cache::ReadCache;
use helios_inspect::client::{Client, Pending};
use helios_node_core::cursor::query_json;
use helios_vault::capture::CAPTURED;
use helios_vault::cull;
use helios_vault::fields::{LABELS, PICKED, Query, RATING, REJECTED, ROTATION, TAGS, TITLE};
use helios_vault::{
    EditSession, ImageId, LibraryRow, Location, Order, Presence, Store, Version, edit,
    edit_steps::StepKind,
};
use serde_json::{Value, json};

use crate::Shell;

mod fixtures;
pub use fixtures::Held;
mod lanes;
use crate::dialogs::Level;
use crate::library::{Entry, NodeNote};
use egui_pop::api::reads::ReadKernel;
use lanes::{Lane, Touches};

/// A search filter's answer: the photos it takes and the facet counts.
type Searched = (Vec<String>, helios_vault::Facets);

/// The fields the library shows (the capture time gives the day the
/// search field's dates match; the title is copied with the marks; the
/// camera, lens and exposure are the Results' details columns).
const SHOWN: [&str; 24] = [
    RATING,
    REJECTED,
    PICKED,
    LABELS,
    TAGS,
    TITLE,
    helios_vault::meta::DESCRIPTION,
    helios_vault::meta::CREATOR,
    helios_vault::meta::COPYRIGHT,
    ROTATION,
    CAPTURED,
    cull::FOCUS,
    cull::CLIP_WHITE,
    cull::CLIP_BLACK,
    helios_vault::edit::EDITED,
    helios_vault::capture::CAMERA_MAKE,
    helios_vault::capture::CAMERA_MODEL,
    helios_vault::capture::LENS,
    helios_vault::capture::APERTURE,
    helios_vault::capture::SHUTTER,
    helios_vault::capture::ISO,
    helios_vault::capture::GPS_LAT,
    helios_vault::capture::GPS_LON,
    helios_vault::capture::GPS_ALT,
];

/// Who the vault's audit trail names for what the desktop writes.
pub const WHO: &str = "user";

/// Who made a change, as the vault records it: `user`, `agent:<id>`,
/// `script:<id>`, `midi`, `remote:<id>`.
pub fn who(origin: &helios_shell::commands::Origin) -> String {
    use helios_shell::commands::Origin;
    match origin {
        Origin::User => WHO.into(),
        Origin::Agent(id) => format!("agent:{id}"),
        Origin::Script(id) => format!("script:{id}"),
        Origin::Midi => "midi".into(),
        Origin::Remote(id) => format!("remote:{id}"),
    }
}

/// The owner of the listeners this layer registers for the panels' asks.
pub const BUS_OWNER: &str = "helios.persist";
/// The listener that sends the Stacks panel's asks to the node.
pub const STACKS: &str = "helios.persist.stacks";
/// The listener that sends the Library's writes to the node.
pub const LIBRARY: &str = "helios.persist.library";

/// How often a gesture still going (a drag) is saved, in seconds.
pub const FLUSH_SECONDS: f64 = 1.0;

pub struct Persist<S: Store> {
    /// The node's library, for what the desktop wires on it.
    library: helios_node_core::desktop::Library<S>,
    bus: Arc<Bus>,
    events: Receiver<Envelope>,
    editing: Option<Editing>,
    /// The edit open, lent to `image.open` / `image.close`'s `edit.save`
    /// listener while the request passes ([`Persist::switch`]).
    desk: Arc<Mutex<Option<Editing>>>,
    /// The bus `image.open` / `image.close`'s listeners are registered on
    /// (the shell's), once.
    darkroom: Option<Arc<dyn egui_pop::api::bus::bus_contract::Bus>>,
    /// Where the desktop says the library changed (an import ended, a
    /// step undone), heard with the vault's events as one change
    /// ([`crate::library_changed`]).
    changes: (
        crate::library_changed::Publisher,
        Receiver<(crate::library_changed::Kind, &'static str)>,
    ),
    /// The bus `library.changed`'s listeners are registered on (the
    /// shell's), once.
    listening: Option<Arc<dyn egui_pop::api::bus::bus_contract::Bus>>,
    /// The bus the panels' asks' listeners are registered on (the
    /// shell's), once ([`Persist::listen_asks`]).
    asking: Mutex<Option<Arc<dyn egui_pop::api::bus::bus_contract::Bus>>>,
    /// The desktop's node, in this process: the library's writes go
    /// through it.
    node: Arc<Client>,
    /// The writes waiting their turn, in the order made; shared with the
    /// listeners of the asks made while the panels drew (`stacks.answer`,
    /// `library.write`), which add theirs in the pass they are heard.
    writes: Arc<Mutex<VecDeque<Write>>>,
    /// The writes the node runs now: one a lane at most ([`lanes`]), so
    /// a quick write never waits behind a slow one.
    writing: Vec<Running>,
    /// The reads back of written images, with the images each names.
    reading: Vec<(BTreeSet<String>, Pending)>,
    /// The library's reads through the node.
    reader: Reader,
    /// The library's reads off the interface's thread (the Library read
    /// again, the stacks), shared with `library.changed`'s listeners.
    reads: Arc<Reads>,
    /// Where the images of the library the host asked read can be read,
    /// once shown ([`Persist::take_filled`]).
    filled: Option<Files>,
    /// The photos whose thumbnails came from other nodes since the host
    /// last asked ([`Persist::take_thumbs_arrived`]).
    thumbs_arrived: Vec<String>,
    /// The search filters' queries being run, by gallery, each with its id: the photos
    /// each takes and the facet counts.
    searching: Vec<Searching>,
    /// The node's trees (`trees.sources`, `trees.get`), read away from
    /// the frame and kept by the read kernel, out of date when the tree
    /// service says one changed (`helios.trees.changed`).
    trees: Arc<ReadKernel>,
    /// The library's other reads through the node (the Library's filter
    /// history, the virtual folders), answered at a coming frame; shared
    /// with `library.write`'s listener (a trash asked first).
    asked: Arc<Mutex<Vec<(Asked, Pending)>>>,
}

/// A read of the library sent to the node, shown when it is answered.
enum Asked {
    /// The Library's pinned and recent filters (`library.documents.get`).
    FilterHistory,
    /// Every virtual folder with its counts (`library.vfolder.list`).
    VFolders,
    /// The albums and the quick collection (`library.albums.list`).
    Albums,
    /// What moving photos' files to the trash would do
    /// (`library.images.trash`, `plan`), to ask first.
    TrashPlan(crate::library::TrashAsk),
    /// What renaming or moving photos' files would do
    /// (`library.files.rename` or `.move`, `preview`), to ask first.
    FilesPlan(crate::library::FilesAsk),
    /// The photos in the Library trash, for the Trash view
    /// (`library.trash.list`).
    TrashList,
    /// What Empty Trash would purge (`library.trash.list`), to ask first.
    EmptyPlan,
    /// A photo's heads, for the versions strip (`library.versions.list`).
    Versions(String),
    /// The metadata templates (`library.documents.get`).
    Templates,
    /// The keywords' synonyms (`library.keywords.synonyms.get`).
    Synonyms,
    /// A photo's capture details, for the Metadata section
    /// (`library.fields.get`).
    Exif(String),
    /// The history of a photo opened with none parked, rebuilt from its
    /// versions (`library.edit.history`): installed if it is still the
    /// one open ([`Persist::resume_history`]).
    History { image: String, unedited: Value },
}

/// A write of the library sent to the node.
enum Write {
    /// A stack expanded or collapsed (`library.stacks.expand`).
    Expand(String, bool),
    /// Stacks proposed over images, every image when none
    /// (`library.stacks.suggest`).
    Suggest(Vec<String>),
    /// A proposal accepted: the groups taken, all when none
    /// (`library.stacks.accept`).
    Accept(String, Option<Vec<usize>>),
    /// A proposal declined (`library.stacks.decline`).
    Decline(String),
    /// Photos taken out of the Library (`library.images.remove`), asked
    /// at a time (seconds): one step of the library's history.
    Remove(Vec<String>, f64, crate::library::Batch),
    /// Photos turned (`library.images.rotate`), asked at a time
    /// (seconds): one step of the library's history.
    Rotate(
        Vec<String>,
        crate::library::Turn,
        f64,
        crate::library::Batch,
    ),
    /// Photos duplicated (`library.images.duplicate`): a new version of
    /// each, from its current edit or the original.
    Duplicate(Vec<String>, helios_vault::versions::DuplicateFrom),
    /// Photos' metadata saved to their XMP sidecars
    /// (`library.sidecars.write`): a journaled job, not a history step.
    SaveMetadata(Vec<String>),
    /// Photos' files renamed or moved, or a missing folder relinked,
    /// confirmed (`library.files.*`, `library.folder.relink`): a
    /// journaled job, not a history step.
    Files(crate::library::FilesAsk),
    /// Photos deleted into the Library trash, confirmed
    /// (`library.images.trash`), with the trash's quota in GB the
    /// settings say (`library.trash.quota_gb`): not a history step.
    Trash(Vec<String>, Option<f64>),
    /// Photos put back from the Library trash (`library.images.restore`).
    Restore(Vec<String>),
    /// Empty Trash, confirmed (`library.trash.empty`).
    EmptyTrash,
    /// One of a photo's heads made its current version
    /// (`library.versions.switch`), asked at a time (seconds): one step of
    /// the library's history.
    SwitchVersion(String, String, f64, crate::library::Batch),
    /// A copy removed (`library.versions.remove`), asked at a time
    /// (seconds): one step of the library's history.
    RemoveVersion(String, String, f64, crate::library::Batch),
    /// Photos grouped, ungrouped or a stack's top set
    /// (`library.stacks.group`, `.ungroup`, `.top`), asked at a time
    /// (seconds): one step of the library's history.
    Stack(crate::library::StackAsk, f64, crate::library::Batch),
    /// A keyword branch renamed or merged on every photo
    /// (`library.keywords.rename`, `.merge`), asked at a time (seconds):
    /// one step of the library's history.
    Keyword(crate::library::KeywordAsk, f64, crate::library::Batch),
    /// Photos' metadata set as a group (`library.meta.set`), asked at a
    /// time (seconds): one step of the library's history.
    Meta(crate::library::MetaEdit, f64, crate::library::Batch),
    /// RAW+JPEG files paired or unpaired (`library.pairs.pair`,
    /// `.unpair`), asked at a time (seconds): one step of the library's
    /// history.
    Pair(crate::library::PairAsk, f64, crate::library::Batch),
    /// A library document kept, or removed when none
    /// (`library.documents.set`).
    Document {
        ns: &'static str,
        key: &'static str,
        document: Option<Value>,
    },
    /// A workshop session's record kept, or dropped when none
    /// (`library.workshop.sessions.set`).
    Session(String, Option<Value>),
    /// An album or the quick collection changed (`library.albums.edit`),
    /// recorded in the library's history at `f64` (seconds) once done.
    Album(crate::library::AlbumEdit, f64, crate::library::Batch),
    /// A step of the edit shown (`library.edit.add`).
    Edit(Box<EditStep>),
    /// An image's snapshots kept (`library.snapshots.set`).
    Snapshots(ImageId, Vec<helios_vault::snapshots::Snapshot>),
}

/// A step of an edit session sent to the node.
struct EditStep {
    version: Version,
    in_progress: bool,
    /// The edit changes the image from its original
    /// (`crate::edit_marks::Marks::edited`), kept as its `edited` field.
    edited: bool,
    /// The session once the step is written.
    after: EditSession,
}

impl Write {
    /// The node's method and params.
    fn call(&self) -> (&'static str, Value) {
        match self {
            Self::Expand(stack, expanded) => (
                "library.stacks.expand",
                json!({ "stack": stack, "expanded": expanded }),
            ),
            Self::Suggest(images) => ("library.stacks.suggest", json!({ "images": images })),
            Self::Accept(decision, groups) => (
                "library.stacks.accept",
                json!({ "decision": decision, "groups": groups }),
            ),
            Self::Decline(decision) => ("library.stacks.decline", json!({ "decision": decision })),
            Self::Remove(images, ..) => (
                helios_node_core::library::REMOVE,
                json!({ "images": images }),
            ),
            Self::Rotate(images, turn, ..) => (
                helios_node_core::library::ROTATE,
                json!({ "images": images, "turn": turn_word(*turn) }),
            ),
            Self::Duplicate(images, from) => (
                helios_node_core::library::DUPLICATE,
                json!({ "images": images, "from": match from {
                    helios_vault::versions::DuplicateFrom::Current => "current",
                    helios_vault::versions::DuplicateFrom::Original => "original",
                } }),
            ),
            Self::SaveMetadata(images) => (
                helios_node_core::library::SIDECARS_WRITE,
                json!({ "images": images }),
            ),
            Self::Files(ask) => files_call(ask, false),
            Self::Trash(images, quota_gb) => (
                helios_node_core::library::TRASH,
                match quota_gb {
                    Some(gb) => json!({ "images": images, "quota_gb": gb }),
                    None => json!({ "images": images }),
                },
            ),
            Self::Restore(images) => (
                helios_node_core::library::RESTORE,
                json!({ "images": images }),
            ),
            Self::EmptyTrash => (helios_node_core::library::TRASH_EMPTY, json!({})),
            Self::Stack(ask, ..) => {
                use crate::library::StackAsk;
                match ask {
                    StackAsk::Group { images, top } => (
                        helios_node_core::library::STACKS_GROUP,
                        json!({ "images": images, "top": top }),
                    ),
                    StackAsk::Ungroup { images } => (
                        helios_node_core::library::STACKS_UNGROUP,
                        json!({ "images": images }),
                    ),
                    StackAsk::Top { stack, image } => (
                        "library.stacks.top",
                        json!({ "stack": stack, "image": image }),
                    ),
                }
            }
            Self::Keyword(ask, ..) => {
                use crate::library::KeywordAsk;
                match ask {
                    KeywordAsk::Rename { from, to } => (
                        helios_node_core::library::KEYWORDS_RENAME,
                        json!({ "from": from, "to": to }),
                    ),
                    KeywordAsk::Merge { from, into } => (
                        helios_node_core::library::KEYWORDS_MERGE,
                        json!({ "from": from, "into": into }),
                    ),
                    KeywordAsk::Synonyms { keyword, synonyms } => (
                        helios_node_core::library::KEYWORDS_SYNONYMS_SET,
                        json!({ "keyword": keyword, "synonyms": synonyms }),
                    ),
                }
            }
            Self::Meta(edit, ..) => (helios_node_core::library::META_SET, edit.params()),
            Self::Pair(ask, ..) => {
                use crate::library::PairAsk;
                match ask {
                    PairAsk::Pair { images, exact } => (
                        helios_node_core::library::PAIRS_PAIR,
                        json!({ "images": images, "exact": exact }),
                    ),
                    PairAsk::Unpair { images } => (
                        helios_node_core::library::PAIRS_UNPAIR,
                        json!({ "images": images }),
                    ),
                }
            }
            Self::SwitchVersion(image, version, ..) => (
                helios_node_core::library::VERSIONS_SWITCH,
                json!({ "image": image, "version": version }),
            ),
            Self::RemoveVersion(image, version, ..) => (
                helios_node_core::library::VERSIONS_REMOVE,
                json!({ "image": image, "version": version }),
            ),
            Self::Document { ns, key, document } => (
                "library.documents.set",
                json!({ "ns": ns, "key": key, "document": document }),
            ),
            Self::Session(id, record) => (
                "library.workshop.sessions.set",
                json!({ "id": id, "record": record }),
            ),
            Self::Album(edit, ..) => ("library.albums.edit", album_params(edit)),
            Self::Edit(step) => (
                "library.edit.add",
                json!({
                    "version": step.version,
                    "step": step.after.steps(),
                    "inProgress": step.in_progress,
                    "edited": step.edited,
                }),
            ),
            Self::Snapshots(image, snapshots) => (
                "library.snapshots.set",
                json!({
                    "image": image.hex(),
                    "snapshots": snapshots.iter().map(helios_vault::snapshots::Snapshot::to_json).collect::<Vec<_>>(),
                }),
            ),
        }
    }

    /// The images whose shown fields it writes (a mark, a group edit of
    /// metadata, a turn): read back once it ends.
    fn images(&self) -> Vec<&str> {
        match self {
            Self::Meta(edit, ..) => edit.images.iter().map(String::as_str).collect(),
            Self::Rotate(images, ..) => images.iter().map(String::as_str).collect(),
            Self::Expand(..)
            | Self::Suggest(_)
            | Self::Accept(..)
            | Self::Decline(_)
            | Self::Remove(..)
            | Self::Duplicate(..)
            | Self::Trash(..)
            | Self::SaveMetadata(_)
            | Self::Files(_)
            | Self::Restore(_)
            | Self::EmptyTrash
            | Self::SwitchVersion(..)
            | Self::RemoveVersion(..)
            | Self::Stack(..)
            | Self::Keyword(..)
            | Self::Pair(..)
            | Self::Document { .. }
            | Self::Session(..)
            | Self::Album(..)
            | Self::Edit(_)
            | Self::Snapshots(..) => Vec::new(),
        }
    }

    /// Its lane ([`lanes`]): quick for a catalogue write of a few rows (a
    /// turn, marks, a removal, a stack, an album, a pairing, a version
    /// switched), slow for one that touches files, writes many rows or
    /// saves an edit or a document.
    fn lane(&self) -> Lane {
        use crate::library::KeywordAsk;
        match self {
            Self::Expand(..)
            | Self::Decline(_)
            | Self::Remove(..)
            | Self::Rotate(..)
            | Self::SwitchVersion(..)
            | Self::RemoveVersion(..)
            | Self::Stack(..)
            | Self::Keyword(KeywordAsk::Synonyms { .. }, ..)
            | Self::Meta(..)
            | Self::Pair(..)
            | Self::Album(..) => Lane::Quick,
            Self::Suggest(_)
            | Self::Accept(..)
            | Self::Duplicate(..)
            | Self::SaveMetadata(_)
            | Self::Files(_)
            | Self::Trash(..)
            | Self::Restore(_)
            | Self::EmptyTrash
            | Self::Keyword(..)
            | Self::Document { .. }
            | Self::Session(..)
            | Self::Edit(_)
            | Self::Snapshots(..) => Lane::Slow,
        }
    }

    /// What it writes, for its order with the other lane's writes
    /// ([`lanes::Touches`]).
    fn touches(&self) -> Touches {
        use crate::library::{AlbumEdit, KeywordAsk, PairAsk, StackAsk};
        fn ids(images: &[String]) -> impl Iterator<Item = &str> {
            images.iter().map(String::as_str)
        }
        let stacks = || "stacks".to_string();
        let albums = || "albums".to_string();
        match self {
            Self::Expand(..) | Self::Suggest(_) | Self::Accept(..) | Self::Decline(_) => {
                Touches::of([], [stacks()])
            }
            Self::Remove(images, ..)
            | Self::Rotate(images, ..)
            | Self::Duplicate(images, _)
            | Self::SaveMetadata(images)
            | Self::Trash(images, _)
            | Self::Restore(images) => Touches::of(ids(images), []),
            Self::Meta(edit, ..) => Touches::of(ids(&edit.images), []),
            // A relink names no photo: every file of a folder.
            Self::Files(ask) if ask.images.is_empty() => Touches::every(),
            Self::Files(ask) => Touches::of(ids(&ask.images), []),
            Self::SwitchVersion(image, ..) | Self::RemoveVersion(image, ..) => {
                Touches::of([image.as_str()], [])
            }
            Self::Stack(ask, ..) => match ask {
                StackAsk::Group { images, .. } | StackAsk::Ungroup { images } => {
                    Touches::of(ids(images), [stacks()])
                }
                StackAsk::Top { image, .. } => Touches::of([image.as_str()], [stacks()]),
            },
            Self::Keyword(KeywordAsk::Synonyms { .. }, ..) => {
                Touches::of([], ["keywords".to_string()])
            }
            // Empty Trash, a keyword renamed or merged on every photo that
            // has it, the whole library paired.
            Self::EmptyTrash
            | Self::Keyword(..)
            | Self::Pair(PairAsk::Pair { images: None, .. }, ..) => Touches::every(),
            Self::Pair(
                PairAsk::Pair {
                    images: Some(images),
                    ..
                }
                | PairAsk::Unpair { images },
                ..,
            ) => Touches::of(ids(images), [stacks(), albums()]),
            Self::Album(edit, ..) => match edit {
                AlbumEdit::Create { images, .. }
                | AlbumEdit::Add { images, .. }
                | AlbumEdit::Remove { images, .. }
                | AlbumEdit::QuickToggle { images, .. }
                | AlbumEdit::QuickCreate { images, .. } => Touches::of(ids(images), [albums()]),
                _ => Touches::of([], [albums()]),
            },
            Self::Document { ns, key, .. } => Touches::of([], [format!("doc:{ns}/{key}")]),
            Self::Session(id, _) => Touches::of([], [format!("session:{id}")]),
            Self::Edit(step) => Touches::of([step.version.image.hex().as_str()], []),
            Self::Snapshots(image, _) => Touches::of([image.hex().as_str()], []),
        }
    }

    /// The photo operation it is ([`crate::photo_ops`]) and the photos it
    /// acts on, when it acts on named photos: what their cells show while
    /// it is written, or why it failed.
    fn operation(&self) -> Option<(&'static str, Vec<String>)> {
        use crate::library::{PairAsk, StackAsk};
        use crate::photo_ops as ops;
        let (op, images) = match self {
            Self::Rotate(images, ..) => (ops::ROTATE, images.clone()),
            Self::Meta(edit, ..) => (ops::MARKS, edit.images.clone()),
            Self::Remove(images, ..) => (ops::REMOVE, images.clone()),
            Self::Restore(images) => (ops::RESTORE, images.clone()),
            Self::Duplicate(images, _) => (ops::DUPLICATE, images.clone()),
            Self::SaveMetadata(images) => (ops::SAVE_METADATA, images.clone()),
            Self::Trash(images, _) => (ops::TRASH, images.clone()),
            Self::Files(ask) => (ops::FILES, ask.images.clone()),
            Self::SwitchVersion(image, ..) | Self::RemoveVersion(image, ..) => {
                (ops::VERSION, vec![image.clone()])
            }
            Self::Stack(StackAsk::Group { images, .. } | StackAsk::Ungroup { images }, ..) => {
                (ops::STACK, images.clone())
            }
            Self::Stack(StackAsk::Top { image, .. }, ..) => (ops::STACK, vec![image.clone()]),
            Self::Pair(
                PairAsk::Pair {
                    images: Some(images),
                    ..
                }
                | PairAsk::Unpair { images },
                ..,
            ) => (ops::PAIR, images.clone()),
            _ => return None,
        };
        (!images.is_empty()).then_some((op, images))
    }
}

/// A write the node runs now, in its lane, since when.
struct Running {
    lane: Lane,
    write: Write,
    pending: Pending,
    since: std::time::Instant,
}

/// A write running longer than this is said in the log.
const SLOW_WRITE: std::time::Duration = std::time::Duration::from_secs(1);

/// A turn as `library.images.rotate` names it.
fn turn_word(turn: crate::library::Turn) -> &'static str {
    use crate::library::Turn;
    match turn {
        Turn::Left => "left",
        Turn::Right => "right",
        Turn::Reset => "reset",
    }
}

/// The params of `library.albums.edit` making `edit`.
fn album_params(edit: &crate::library::AlbumEdit) -> Value {
    use crate::library::AlbumEdit as E;
    match edit {
        E::Create { id, name, images } => {
            json!({ "op": "create", "id": id, "name": name, "images": images })
        }
        E::Rename { id, name } => json!({ "op": "rename", "id": id, "name": name }),
        E::Delete { id, members } => json!({ "op": "delete", "id": id, "members": members }),
        E::CreateSet { id, name, set } => {
            json!({ "op": "createSet", "id": id, "name": name, "set": set })
        }
        E::Move { id, set } => json!({ "op": "move", "id": id, "set": set }),
        E::Add { id, images } => json!({ "op": "add", "id": id, "images": images }),
        E::Remove { id, images } => json!({ "op": "remove", "id": id, "images": images }),
        E::CreateSmart { id, name, rules } => {
            json!({ "op": "createSmart", "id": id, "name": name, "rules": rules.to_json() })
        }
        E::Rules { id, rules } => json!({ "op": "rules", "id": id, "rules": rules.to_json() }),
        E::QuickToggle { id, images } => {
            json!({ "op": "quickToggle", "id": id, "images": images })
        }
        E::QuickClear { id } => json!({ "op": "quickClear", "id": id }),
        E::QuickSave {
            from,
            id,
            name,
            clear,
        } => {
            json!({ "op": "quickSave", "from": from, "id": id, "name": name, "clear": clear })
        }
        E::QuickCreate { id, name, images } => {
            json!({ "op": "quickCreate", "id": id, "name": name, "images": images })
        }
        E::QuickRename { id, name } => json!({ "op": "quickRename", "id": id, "name": name }),
        E::QuickDelete { id } => json!({ "op": "quickDelete", "id": id }),
        E::QuickTarget { id } => json!({ "op": "quickTarget", "id": id }),
        E::QuickAdd { id, images } => json!({ "op": "quickAdd", "id": id, "images": images }),
        E::QuickRemove { id, images } => {
            json!({ "op": "quickRemove", "id": id, "images": images })
        }
    }
}

/// The edit of the image shown.
struct Editing {
    /// The session as the steps made: some may still be on their way to
    /// the node.
    session: EditSession,
    /// The session as the node wrote it: what a refused step goes back to.
    confirmed: EditSession,
    /// The module each node of the shown network runs, and the
    /// parameters it has, by node name: what an edit saves.
    modules: BTreeMap<String, (String, BTreeSet<String>)>,
    /// The value store's committed steps when last saved.
    committed: u64,
    /// When the gesture going on was last saved (or started).
    flushed_at: Option<f64>,
    /// The gesture going on, by label, and who makes it.
    gesture: Option<(String, String)>,
    /// The last save failed: the head is not the edit shown.
    unsaved: bool,
    /// Why the last save failed, while it is unsaved.
    failed: Option<String>,
    /// The orientation the image's file gives (its EXIF tag, as its
    /// network's orientation step had it when opened), none without
    /// such a step: what the library's turns are composed with.
    exif: Option<u8>,
    /// The library's quarter turns clockwise the image is shown with
    /// (`docs/design/library.md` L9).
    turns: u8,
}

/// How many images one window of the library's cursor holds: the rows
/// the node reads in one store query, fields and locations together.
pub const PAGE: usize = helios_node_core::cursor::CHUNK;

/// How long the cursor of the library shown lives unread on the node, in
/// seconds: past it, the next refresh reads the library whole again.
const SHOWN_LEASE: u64 = 3_600;

/// The image's undo history rebuilt from its saved versions, `answer`
/// (`library.edit.history`'s, read off the frame), and installed into
/// `values`, when it fits them and the image has no step yet
/// ([`helios_values::Store::install_image_line`]): whether it was.
///
/// # Errors
/// The answer does not read as steps.
pub fn install_from_versions(
    values: &Mutex<helios_values::Store>,
    answer: &Value,
    unedited: &Value,
) -> Result<bool, String> {
    let mut store = held(values);
    let (undo, redo) = crate::rebuilt_history::steps_of(&store, answer, unedited)?;
    Ok((!undo.is_empty() || !redo.is_empty()) && store.install_image_line(undo, redo))
}

/// The desktop's node as the library's reads reach it: its in-process
/// client, and the cache of its answers ([`ReadCache`]) the bus's events
/// keep true. Cloned to read on a thread of its own: the UI thread never
/// waits for a read.
#[derive(Clone)]
pub struct Reader {
    node: Arc<Client>,
    cache: Arc<ReadCache>,
    /// How many times the library shown was brought up to date
    /// (`cursor.refresh` asked of the node), for tests.
    refreshes: Arc<std::sync::atomic::AtomicU64>,
}

impl Reader {
    /// Reads `method` from the cache, else from the node (waiting for it):
    /// on a thread of its own, never the UI's.
    pub fn read(&self, method: &str, params: Value) -> Result<Value, String> {
        if method == "cursor.refresh" {
            self.refreshes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.cache
            .read(&self.node, method, params)
            .map_err(|e| e.message)
    }

    /// Lets cursor `cursor` go, without waiting for the node.
    fn close(&self, cursor: u64) {
        self.cache.forget_cursor(cursor);
        drop(self.node.call("cursor.close", json!({ "cursor": cursor })));
    }

    /// The cache of the node's reads.
    pub fn cache(&self) -> &ReadCache {
        &self.cache
    }

    /// How many times the library shown was brought up to date by its
    /// cursor's delta (`cursor.refresh` asked of the node): one per fill
    /// of a library already shown.
    pub fn refreshes(&self) -> u64 {
        self.refreshes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The library as the vault holds it: its entries (each with its
/// presence: present, offline or missing), and where each image can be
/// read (its first present copy), for thumbnails.
pub struct LibraryRows {
    entries: Vec<Entry>,
    files: Vec<(String, PathBuf)>,
    /// The node's cursor it was read through, kept open so the library
    /// shown is refreshed by its delta ([`Persist::fill_library`]).
    cursor: Option<u64>,
    /// The order it was read in.
    order: Order,
    /// Its stacks and the proposals waiting.
    stacked: Stacked,
    /// How many heads the photos with more than one have.
    heads: HashMap<String, usize>,
}

impl LibraryRows {
    /// How many images the library holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries read, in the library's order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// Reads the library through the desktop's node: a cursor opened on it
/// (`cursor.open`), read a window of [`PAGE`] images at a time
/// (`cursor.window`, fields and locations together), and the photos
/// changed outside Helios (`library.changed.list`). Nothing is asked of
/// the files: presence (present, offline, missing) is what the scans
/// stored, and the file's size and date are those of its location. It
/// waits for the node: a thread of its own reads it
/// ([`Persist::show_library`] shows it).
///
/// The photos come in `order` (the library's sort), sorted by the vault in
/// the query that opens the cursor.
pub fn read_library(reader: &Reader, order: Order) -> Result<LibraryRows, String> {
    let query = Query {
        order,
        ..Query::default()
    };
    let opened = reader.read(
        "cursor.open",
        json!({ "query": query_json(&query), "lease": SHOWN_LEASE }),
    )?;
    let cursor = opened["cursor"]
        .as_u64()
        .ok_or("the node opened no cursor")?;
    let count = to_usize(&opened["count"]);
    let read = read_cursor(reader, cursor, count);
    let read = read.and_then(|read| Ok((read, read_stacked(reader)?)));
    let read = read.and_then(|read| Ok((read, read_heads(reader)?)));
    if read.is_err() {
        reader.close(cursor);
    }
    let (((entries, files), stacked), heads) = read?;
    Ok(LibraryRows {
        entries,
        files,
        cursor: Some(cursor),
        order,
        stacked,
        heads,
    })
}

/// How many heads the photos with more than one have, as the node
/// counts them (`library.versions.heads`). Waits for the node.
fn read_heads(reader: &Reader) -> Result<HashMap<String, usize>, String> {
    let read = reader.read(helios_node_core::library::HEADS, json!({}))?;
    Ok(read["heads"]
        .as_object()
        .map(|heads| {
            heads
                .iter()
                .map(|(id, n)| (id.clone(), to_usize(n)))
                .collect()
        })
        .unwrap_or_default())
}

/// The library's stacks and the `stacks.suggest` proposals, as the node
/// lists them.
struct Stacked {
    stacks: Vec<helios_vault::Stack>,
    decisions: Vec<helios_library::stacks::Decision>,
    /// How many heads the photos with more than one have: a copy made,
    /// removed or brought back by an undo changes them without moving
    /// the library.
    heads: HashMap<String, usize>,
}

/// Reads the stacks and the proposals through the node
/// (`library.stacks.list`, `library.stacks.decisions`): the read cache
/// keeps both until a stack or a decision changes. Waits for the node.
fn read_stacked(reader: &Reader) -> Result<Stacked, String> {
    let listed = reader.read("library.stacks.list", json!({}))?;
    let stacks = serde_json::from_value(listed["stacks"].clone())
        .map_err(|e| format!("the node's stacks: {e}"))?;
    let waiting = reader.read("library.stacks.decisions", json!({}))?;
    let decisions = serde_json::from_value(waiting["decisions"].clone())
        .map_err(|e| format!("the node's stack proposals: {e}"))?;
    Ok(Stacked {
        stacks,
        decisions,
        heads: read_heads(reader)?,
    })
}

/// [`read_stacked`] once the read cache heard the bus up to `seq`, so a
/// change announced before is never shown older (a cache that cannot
/// follow is read as it stands: the node is asked whatever it dropped).
fn read_stacked_after(reader: &Reader, seq: u64) -> Result<Stacked, String> {
    reader
        .cache
        .wait_seen(seq, std::time::Duration::from_secs(10));
    read_stacked(reader)
}

fn to_usize(value: &Value) -> usize {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

/// Where each image can be read, by id.
type Files = Vec<(String, PathBuf)>;

/// Every image of a cursor as the library shows it, window by window.
fn read_cursor(reader: &Reader, cursor: u64, count: usize) -> Result<(Vec<Entry>, Files), String> {
    let changed = changed_outside(reader)?;
    let nodes = known_nodes(reader);
    let mut entries = Vec::with_capacity(count);
    let mut files = Vec::with_capacity(count);
    for offset in (0..count).step_by(PAGE) {
        let window = reader.read(
            "cursor.window",
            json!({ "cursor": cursor, "offset": offset, "len": PAGE,
                    "fields": SHOWN, "locations": true }),
        )?;
        for row in window["rows"].as_array().into_iter().flatten() {
            let (entry, path) = entry_of(row_of(row)?, &changed, &nodes);
            if let Some(path) = path {
                files.push((entry.id.clone(), path));
            }
            entries.push(entry);
        }
    }
    Ok((entries, files))
}

/// The ids a cursor holds from `offset`, `len` of them, in its order.
fn cursor_ids(reader: &Reader, cursor: u64, len: usize) -> Result<Vec<String>, String> {
    cursor_ids_told(reader, cursor, len, &|_, _| {})
}

/// [`cursor_ids`], `told` after each window read how many came so far
/// and the window's own ids, in the cursor's order.
fn cursor_ids_told(
    reader: &Reader,
    cursor: u64,
    len: usize,
    told: &dyn Fn(usize, &[String]),
) -> Result<Vec<String>, String> {
    let window = helios_node_core::cursor::MAX_WINDOW;
    let mut ids = Vec::with_capacity(len);
    for offset in (0..len).step_by(window) {
        let read = reader.read(
            "cursor.window",
            json!({ "cursor": cursor, "offset": offset, "len": window, "fields": [] }),
        )?;
        let before = ids.len();
        ids.extend(
            read["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["id"].as_str().map(String::from)),
        );
        told(ids.len(), &ids[before..]);
    }
    Ok(ids)
}

/// The photos another application changed, until acknowledged.
fn changed_outside(reader: &Reader) -> Result<HashMap<String, u64>, String> {
    let listed = reader.read("library.changed.list", json!({}))?;
    Ok(listed["images"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["image"].as_str()?.to_string(), i["at"].as_u64()?)))
        .collect())
}

/// The other nodes this one knows, by vault id: their name and when
/// each was last reached (`nodes.list`, once per read). None when the
/// node answers no list (a node with no vault): offline photos then name
/// a disk.
fn known_nodes(reader: &Reader) -> HashMap<String, NodeNote> {
    let Ok(listed) = reader.read("nodes.list", json!({})) else {
        return HashMap::new();
    };
    nodes_of(&listed)
}

/// The other nodes of a `nodes.list` answer, by vault id: their name,
/// whether each is reached and when it last was.
fn nodes_of(listed: &Value) -> HashMap<String, NodeNote> {
    listed["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let vault_id = n["vault_id"].as_str()?.to_string();
            let name = n["name"]
                .as_str()
                .or_else(|| n["id"].as_str())
                .unwrap_or(&vault_id)
                .to_string();
            crate::host::name_node(&vault_id, &name);
            let last_seen = n["last_seen"].as_u64();
            let online = n["state"] == "online";
            Some((
                vault_id,
                NodeNote {
                    name,
                    last_seen,
                    online,
                },
            ))
        })
        .collect()
}

/// The node vault id an offline copy is on, when it is on another node
/// (its place `helios-node:<vault id>/…`, or the support `node:<vault
/// id>` a copy with no volume names), not on a disk of this one.
fn node_of_copy(location: &Location) -> Option<String> {
    helios_node_core::shared::node_of(&location.path).or_else(|| {
        location
            .volume
            .as_ref()
            .and_then(|v| v.as_str().strip_prefix("node:"))
            .map(str::to_string)
    })
}

/// A row of a window (or of `library.fields.get`) read with its
/// locations.
fn row_of(row: &Value) -> Result<LibraryRow, String> {
    let location = |l: &Value| Location {
        path: PathBuf::from(l["path"].as_str().unwrap_or_default()),
        size: l["size"].as_u64().unwrap_or(0),
        modified: l["modified"].as_u64().unwrap_or(0),
        last_verified: l["last_verified"].as_u64().unwrap_or(0),
        volume: l["volume"]
            .as_str()
            .map(|v| helios_vault::storage::VolumeId(v.to_string())),
        rel_path: l["rel_path"].as_str().map(PathBuf::from),
        presence: Presence::parse(l["presence"].as_str().unwrap_or_default()),
    };
    Ok(LibraryRow {
        id: ImageId::from_hex(row["id"].as_str().unwrap_or_default())?,
        fields: row["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        locations: row["locations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(location)
            .collect(),
    })
}

/// An image as the library shows it, and where it can be read: its first
/// present copy, the node listing them in read order (the library's copy
/// before a card's file, `helios_vault::ReadOrder`).
fn entry_of(
    row: LibraryRow,
    changed: &HashMap<String, u64>,
    nodes: &HashMap<String, NodeNote>,
) -> (Entry, Option<PathBuf>) {
    let presence = Presence::of(&row.locations);
    let offline = row
        .locations
        .iter()
        .find(|l| l.presence == Presence::Offline);
    // The volume to plug in, for an image with no copy at hand.
    let offline_on = offline
        .and_then(|l| l.volume.as_ref())
        .map(|v| v.as_str().to_string());
    // Or the node to reach, when that copy is on another node.
    let offline_node = offline.and_then(node_of_copy).map(|id| {
        nodes.get(&id).cloned().unwrap_or(NodeNote {
            name: id,
            last_seen: None,
            online: false,
        })
    });
    let present = row.locations.into_iter().find(Location::present);
    let id = row.id.hex();
    let mut entry = Entry {
        id: id.clone(),
        presence,
        offline_on,
        offline_node,
        changed_outside: changed.get(&id).copied(),
        name: present
            .as_ref()
            .and_then(|l| l.path.file_name())
            .map_or_else(|| id[..12].to_string(), |n| n.to_string_lossy().into()),
        ..Entry::default()
    };
    // The file's size and date as its location holds them (what the
    // import or the last scan saw), for the library's details.
    if let Some(l) = &present {
        entry.bytes = Some(l.size);
        entry.modified = i64::try_from(l.modified).ok().filter(|&m| m > 0);
    }
    for field in SHOWN {
        entry.show(field, row.fields.get(field));
    }
    (entry, present.map(|l| l.path))
}

/// The library shown: the node's cursor it was read through and where
/// each of its images can be read.
struct Shown {
    cursor: u64,
    files: BTreeMap<String, PathBuf>,
    /// The order its cursor sorts by.
    order: Order,
}

/// What a read of the library brings back to the UI thread.
enum Fetched {
    /// Read whole, through a new cursor.
    Whole(LibraryRows),
    /// The cursor shown, brought up to date: what moved, if anything did,
    /// and the stacks and proposals read again.
    Delta(Shown, Option<Moved>, Stacked),
}

/// What moved in the library shown since it was read.
struct Moved {
    /// Every image now, in the library's order.
    order: Vec<String>,
    removed: Vec<String>,
    /// The images read again: added, their copies moved, or not shown.
    read: Vec<(Entry, Option<PathBuf>)>,
    changed: HashMap<String, u64>,
}

/// Reads the library in `order`: the cursor `shown` brought up to date
/// when it is still in that order (the images `known` are shown already),
/// else the library read whole through a new cursor. Waits for the node.
fn fetch(
    reader: &Reader,
    shown: Option<Shown>,
    order: Order,
    known: &BTreeSet<String>,
) -> Result<Fetched, String> {
    if let Some(mut shown) = shown {
        if shown.order == order {
            match refresh(reader, &mut shown, known)
                .and_then(|moved| Ok((moved, read_stacked(reader)?)))
            {
                Ok((moved, stacked)) => return Ok(Fetched::Delta(shown, moved, stacked)),
                // Read whole again, through a new cursor.
                Err(_) => reader.close(shown.cursor),
            }
        } else {
            reader.close(shown.cursor);
        }
    }
    read_library(reader, order).map(Fetched::Whole)
}

/// Brings the cursor shown up to date (`cursor.refresh`): nothing is read
/// when the catalog did not change, else the images added and those whose
/// copies moved (an import, a scan, an undo), in windows of [`PAGE`].
fn refresh(
    reader: &Reader,
    shown: &mut Shown,
    known: &BTreeSet<String>,
) -> Result<Option<Moved>, String> {
    let delta = reader.read("cursor.refresh", json!({ "cursor": shown.cursor }))?;
    if delta["changed"] != true {
        return Ok(None);
    }
    // The windows kept of the old snapshot no longer page it.
    reader.cache.forget_cursor(shown.cursor);
    let ids = |name: &str| -> Vec<String> {
        delta[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    };
    let (inserted, replaced, removed) = (ids("inserted"), ids("replaced"), ids("removed"));
    for id in &removed {
        shown.files.remove(id);
    }
    let order = cursor_ids(reader, shown.cursor, to_usize(&delta["count"]))?;
    // The images added, those whose copies moved, and any the library
    // does not show (it was filled from elsewhere).
    let mut wanted: Vec<String> = inserted.clone();
    wanted.extend(replaced);
    wanted.extend(
        order
            .iter()
            .filter(|id| !known.contains(*id) && !inserted.contains(id))
            .cloned(),
    );
    let changed = changed_outside(reader)?;
    let nodes = known_nodes(reader);
    let mut read = Vec::with_capacity(wanted.len());
    for ids in wanted.chunks(PAGE) {
        let rows = reader.read(
            "library.fields.get",
            json!({ "images": ids, "fields": SHOWN, "locations": true }),
        )?;
        for row in rows["rows"].as_array().into_iter().flatten() {
            let (entry, path) = entry_of(row_of(row)?, &changed, &nodes);
            match &path {
                Some(path) => shown.files.insert(entry.id.clone(), path.clone()),
                None => shown.files.remove(&entry.id),
            };
            read.push((entry, path));
        }
    }
    Ok(Some(Moved {
        order,
        removed,
        read,
        changed,
    }))
}

/// How far a query read through the node is: the photos it takes once
/// the node counted them (its cursor open), how many ids came, and the
/// ids of the window just read (in the query's order), which fill the
/// grid's pending cells before the answer.
type Told = (Option<usize>, usize, Vec<String>);

/// The photos a query takes, in its order, and how many of them carry
/// each value of each facet: a cursor opened on the query (its count
/// `told` at once, so the grid knows what comes), `library.facets`, then
/// the cursor read for its ids, each window `told`. Waits for the node.
fn search(
    reader: &Reader,
    query: &Query,
    rule: Option<&helios_vault::fields::Backups>,
    told: &dyn Fn(Told),
) -> Result<(Vec<String>, helios_vault::Facets), String> {
    let query = query_json(query);
    let opened = reader.read("cursor.open", json!({ "query": query.clone() }))?;
    let cursor = opened["cursor"]
        .as_u64()
        .ok_or("the node opened no cursor")?;
    let count = to_usize(&opened["count"]);
    told((Some(count), 0, Vec::new()));
    let read = facets_of(reader, &query, rule).and_then(|facets| {
        let ids = cursor_ids_told(reader, cursor, count, &|n, came| {
            told((Some(count), n, came.to_vec()));
        })?;
        Ok((ids, facets))
    });
    reader.close(cursor);
    read
}

/// How many photos of a query (its JSON) carry each value of each facet
/// (`library.facets`). Waits for the node.
fn facets_of(
    reader: &Reader,
    query: &Value,
    rule: Option<&helios_vault::fields::Backups>,
) -> Result<helios_vault::Facets, String> {
    // No rule, no `rule` term: the node's schema takes an object, never
    // null, and refuses the whole call otherwise.
    let mut params = json!({ "query": query.clone() });
    if let Some(rule) = rule {
        params["rule"] = helios_node_core::cursor::backups_json(rule);
    }
    let counted = reader.read("library.facets", params)?;
    serde_json::from_value(counted["facets"].clone())
        .map(helios_vault::Facets)
        .map_err(|e| format!("the node's facet counts: {e}"))
}

/// The ids of the photos a query (its JSON) selects, in its order, read
/// through a cursor the node opens and lets go.
fn ids_of(reader: &Reader, query: &Value) -> Result<Vec<String>, String> {
    let opened = reader.read("cursor.open", json!({ "query": query }))?;
    let cursor = opened["cursor"]
        .as_u64()
        .ok_or("the node opened no cursor")?;
    let ids = cursor_ids(reader, cursor, to_usize(&opened["count"]));
    reader.close(cursor);
    ids
}

/// The vault search of an agent's `helios.library.photos` `query`
/// ([`crate::agent_state::Search`]): the ids a query selects, read through
/// the node. Unlike the Library's own searches it waits for the node on
/// the thread that asks, as an agent's command answers on its call.
pub fn search_ids(reader: Reader) -> crate::agent_state::Search {
    std::rc::Rc::new(move |query: &Query| ids_of(&reader, &query_json(query)))
}

/// A Library view's query being run, on a thread of its own.
struct Searching {
    /// The view it is for.
    gallery: String,
    /// Its id, as `library.fill` said it: its answer names it.
    query: u64,
    answer: Receiver<Result<Searched, String>>,
    /// Its progress, as the search reads it ([`Told`]).
    told: Receiver<Told>,
}

/// A read of the library going on, on a thread of its own.
struct Filling {
    answer: Receiver<Result<Fetched, String>>,
    /// The host asked it, for the thumbnails ([`Persist::take_filled`]).
    host: bool,
}

/// The library's reads off the interface's thread that `library.changed`'s
/// listeners ask (`library.fill`, `library.stacks`) inside the pass, and
/// [`Persist`]'s frame shows once answered: shared between them (`Arc`:
/// [`Persist`] is built on the boot's thread).
struct Reads {
    reader: Reader,
    bus: Arc<Bus>,
    /// The library shown, refreshed by its cursor's delta.
    shown: Mutex<Option<Shown>>,
    /// The library being read again ([`Reads::ask_fill`]).
    filling: Mutex<Option<Filling>>,
    /// Asked again while it was read (true: by the host): read once more.
    fill_again: Mutex<Option<bool>>,
    /// The stacks and the proposals waiting being read again
    /// ([`Reads::ask_stacks`]).
    stacking: Mutex<Option<Receiver<Result<Stacked, String>>>>,
    /// Asked again while they were read: read once more.
    stack_again: AtomicBool,
}

/// `m` locked, even when a thread panicked holding it.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reads {
    /// Reads `library` again as [`Persist::fill_library`] does, on a
    /// thread of its own: a coming frame shows it. `host`: the host takes
    /// where its images can be read once shown ([`Persist::take_filled`]).
    /// Asked while a read goes on, it is read once more after it.
    fn ask_fill(&self, library: &crate::library::Library, host: bool) {
        let mut filling = held(&self.filling);
        if filling.is_some() {
            let mut again = held(&self.fill_again);
            *again = Some(again.unwrap_or(false) || host);
            return;
        }
        let shown = self.shown.lock().expect("library lock").take();
        let (reader, order, known) = (self.reader.clone(), library.sort(), known_in(library));
        let answer = spawn("helios-library-fill", move || {
            fetch(&reader, shown, order, &known)
        });
        *filling = Some(Filling { answer, host });
    }

    /// Reads the stacks and the proposals waiting again through the node,
    /// on a thread of its own: a coming frame shows them. Asked while a
    /// read goes on, they are read once more after it.
    fn ask_stacks(&self) {
        let mut stacking = held(&self.stacking);
        if stacking.is_some() {
            self.stack_again.store(true, Ordering::Relaxed);
            return;
        }
        let (reader, seq) = (self.reader.clone(), self.bus.last_seq());
        *stacking = Some(spawn("helios-stacks-read", move || {
            read_stacked_after(&reader, seq)
        }));
    }
}

/// Runs `read` on a thread of its own; its answer comes on the receiver.
fn spawn<T: Send + 'static>(
    name: &str,
    read: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Receiver<Result<T, String>> {
    let (send, answer) = std::sync::mpsc::channel();
    let sender = send.clone();
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = sender.send(read());
        });
    if let Err(e) = spawned {
        let _ = send.send(Err(format!("no thread to read the library: {e}")));
    }
    answer
}

/// The images the library shows.
fn known(shell: &Shell) -> BTreeSet<String> {
    known_in(&shell.library())
}

/// The photos `library` shows.
fn known_in(library: &crate::library::Library) -> BTreeSet<String> {
    library.entries.iter().map(|e| e.id.clone()).collect()
}

/// Shows the stacks in the library and the proposals waiting in the
/// Stacks panel.
fn show_stacked(shell: &mut Shell, stacked: Stacked) {
    shell.library_mut().set_stacks(&stacked.stacks);
    shell.stack_review_mut().set_decisions(stacked.decisions);
}

/// Drops the workshop sessions a former run left unkept, through the
/// node `node` (`library.workshop.sessions.list`, then `.set` for each):
/// how many were dropped. Waits for the node, so it runs on a thread of
/// its own, never the UI's.
///
/// # Errors
/// The node's refusal, or a node that does not answer.
pub fn drop_unkept_sessions(node: &Client) -> Result<usize, String> {
    let listed = node
        .request("library.workshop.sessions.list", json!({}))
        .map_err(|e| e.message)?;
    let mut n = 0;
    for session in listed["sessions"].as_array().into_iter().flatten() {
        if session["record"]["kept"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = session["id"].as_str() else {
            continue;
        };
        node.request(
            "library.workshop.sessions.set",
            json!({ "id": id, "record": null }),
        )
        .map_err(|e| e.message)?;
        n += 1;
    }
    Ok(n)
}

/// Shows a read of [`Asked`] the node answered.
fn show_asked(shell: &mut Shell, asked: &Asked, answer: Result<Value, helios_inspect::rpc::Error>) {
    let answer = match answer {
        Ok(answer) => answer,
        Err(e) => {
            match asked {
                // The filters' history is a convenience: a warning.
                Asked::FilterHistory => shell.notify(Level::Warning, e.message),
                // No list of nodes (a node with no vault): none named.
                // A history is answered by `Persist::resume_history`,
                // never here.
                Asked::History { .. } => {}
                Asked::VFolders
                | Asked::Albums
                | Asked::Versions(_)
                | Asked::Templates
                | Asked::Synonyms
                | Asked::Exif(_) => {
                    unreadable(shell, e.message);
                }
                Asked::TrashPlan(_) => not_trashed(shell, &e.message),
                Asked::FilesPlan(_) => files_not_moved(shell, &e.message),
                Asked::TrashList | Asked::EmptyPlan => unreadable(shell, e.message),
            }
            return;
        }
    };
    match asked {
        Asked::FilterHistory => {
            use crate::recent_filters::FilterHistory;
            let doc = Some(&answer["document"]).filter(|d| !d.is_null());
            shell
                .library_mut()
                .set_filter_history(FilterHistory::of(doc));
        }
        Asked::VFolders => shell
            .library_mut()
            .set_vfolders(crate::library::explorer::vfolders_of(&answer)),
        Asked::Albums => {
            let albums = answer["albums"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(helios_vault::collections::Album::from_json)
                .collect();
            let quick = answer["quick"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            // A node from before named quick collections answers none:
            // the first one, holding `quick`, is the target.
            let quicks: Vec<helios_vault::collections::QuickCollection> =
                serde_json::from_value(answer["quicks"].clone()).unwrap_or_default();
            let target = answer["target"]
                .as_str()
                .unwrap_or(helios_vault::collections::QUICK)
                .to_string();
            shell.library_mut().set_quick(quick);
            shell.library_mut().set_quick_collections(quicks, target);
            shell.library_mut().set_albums(albums);
        }
        Asked::TrashPlan(ask) => ask_trash(shell, ask, &answer),
        Asked::FilesPlan(ask) => ask_files(shell, ask, &answer),
        Asked::TrashList => shell
            .library_mut()
            .set_trash(crate::library::trash_view::trashed_of(&answer)),
        Asked::EmptyPlan => ask_empty_trash(shell, &answer),
        Asked::Versions(image) => {
            let heads = answer["heads"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(crate::library::VersionHead::from_json)
                .collect();
            shell.library_mut().set_versions(image.clone(), heads);
        }
        Asked::Templates => {
            let doc = Some(&answer["document"]).filter(|d| !d.is_null());
            shell
                .library_mut()
                .set_templates(crate::library::Template::list_of(doc));
        }
        Asked::Synonyms => {
            match serde_json::from_value::<helios_vault::keywords::Synonyms>(
                answer["synonyms"].clone(),
            ) {
                Ok(all) => shell.library_mut().set_keyword_synonyms(all),
                Err(e) => unreadable(shell, format!("the keywords' synonyms: {e}")),
            }
        }
        Asked::Exif(image) => {
            let fields = answer["rows"][0]["fields"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            shell.library_mut().set_exif(image.clone(), fields);
        }
        // Answered by `Persist::resume_history`, never here.
        Asked::History { .. } => {}
    }
}

/// Records a step of a photo's versions (`library.versions.switch` or
/// `remove`) in the library's history, so Ctrl+Z takes it back.
fn record_versions_step(
    shell: &mut Shell,
    answer: &Value,
    at: f64,
    removed: bool,
    batch: &crate::library::Batch,
) {
    match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
        Ok(changes) if changes.is_empty() => {}
        Ok(changes) => {
            let label = crate::library_history::version_label(removed);
            shell
                .library_history()
                .record_in(batch.as_ref(), label, changes, at);
        }
        Err(e) => shell.notify(
            Level::Warning,
            format!("the photo's versions cannot be set back with undo: {e}"),
        ),
    }
}

/// A write the Library asked, heard on `library.write`: added to the
/// writes waiting their turn, asked at the time it is heard; a trash not
/// confirmed asks the node what it would do first, a version's removal
/// not confirmed asks the user.
fn write_asked(
    writes: &Mutex<VecDeque<Write>>,
    asked: &Mutex<Vec<(Asked, Pending)>>,
    node: &Client,
    library: &crate::shell::LibraryParts,
    write: crate::library_write::WriteAsk,
) {
    use crate::library::VersionAsk;
    use crate::library_write::WriteAsk as W;
    let now = seconds_now();
    let write = match write {
        W::Remove(images, batch) => Write::Remove(images, now, batch),
        W::Rotate(images, turn, batch) => Write::Rotate(images, turn, now, batch),
        W::Duplicate(images, from) => Write::Duplicate(images, from),
        W::SaveMetadata(images) => Write::SaveMetadata(images),
        W::Files(ask) if ask.confirmed => Write::Files(ask),
        W::Files(ask) => {
            // Asked first: the node answers the new names and their
            // collisions, then the question shows them.
            let (command, params) = files_call(&ask, true);
            let pending = node.call(command, params);
            held(asked).push((Asked::FilesPlan(ask), pending));
            return;
        }
        W::Trash(ask) if ask.confirmed => {
            Write::Trash(ask.images, crate::library::trash_view::quota_gb())
        }
        W::Restore(images) => Write::Restore(images),
        W::EmptyTrash(true) => Write::EmptyTrash,
        W::EmptyTrash(false) => {
            // Asked first: the node lists what would go, then the
            // question names how many photos and their size.
            let pending = node.call(helios_node_core::library::TRASH_LIST, json!({}));
            held(asked).push((Asked::EmptyPlan, pending));
            return;
        }
        W::Trash(ask) => {
            // Asked first: the node says which files would go and which
            // stay, then the question names them.
            let pending = node.call(
                helios_node_core::library::TRASH,
                json!({ "images": &ask.images, "plan": true }),
            );
            held(asked).push((Asked::TrashPlan(ask), pending));
            return;
        }
        W::Stack(ask, batch) => Write::Stack(ask, now, batch),
        W::Keyword(ask, batch) => Write::Keyword(ask, now, batch),
        W::Meta(edit, batch) => Write::Meta(edit, now, batch),
        W::Pair(ask, batch) => Write::Pair(ask, now, batch),
        W::Version(VersionAsk::Switch { image, version }, batch) => {
            Write::SwitchVersion(image, version, now, batch)
        }
        W::Version(
            VersionAsk::Remove {
                image,
                version,
                confirmed: true,
            },
            batch,
        ) => Write::RemoveVersion(image, version, now, batch),
        W::Version(VersionAsk::Remove { image, version, .. }, _) => {
            ask_remove_version(&library.library(), &image, &version);
            return;
        }
        W::Album(edit, batch) => Write::Album(edit, now, batch),
        W::Expand(stack, expanded) => Write::Expand(stack, expanded),
        W::Templates(list) => Write::Document {
            ns: helios_vault::meta::TEMPLATES_NS,
            key: helios_vault::meta::TEMPLATES_KEY,
            document: Some(crate::library::Template::document(&list)),
        },
    };
    held(writes).push_back(write);
}

/// Asks before removing a copy of a photo: its number and name, in the
/// dialog the shell answers after the drawing.
fn ask_remove_version(library: &crate::library::Library, image: &str, version: &str) {
    let Some(app) = egui_pop::api::bus::asking() else {
        log::error!(target: "helios", "a version's removal asked outside a pass: not asked");
        return;
    };
    let ctx = app.egui();
    let text = |m: Message| crate::i18n::text(&ctx, m);
    let head = library
        .versions_of(image)
        .and_then(|heads| heads.iter().find(|h| h.version == version))
        .map_or(0, |h| h.number);
    let confirm = crate::dialogs::Confirm {
        title: text(
            Message::new("gui-version-remove-title", "Remove version { $number }?")
                .with("number", head),
        ),
        detail: text(Message::new(
            "gui-version-remove-detail",
            "This copy of the photo and the edits only it holds leave the Library; the file and the other versions stay. Undo brings it back.",
        )),
        verb: text(Message::new("gui-version-remove-verb", "Remove Version")),
        danger: true,
        command: crate::library::REMOVE_VERSION_COMMAND.to_owned(),
        args: json!({ "image": image, "version": version, "confirmed": true }),
    };
    crate::dialogs::request(&ctx, crate::dialogs::Request::Confirm(confirm));
}

/// Says the files were not moved to the trash, and why.
/// Says in the bell what "Save Metadata to Files" did: the files
/// written, then those held back because they changed outside Helios,
/// refused or failed, as a warning.
fn metadata_saved(shell: &mut Shell, done: &Value) {
    let count = |key: &str| {
        done[key]
            .as_array()
            .map_or_else(|| done[key].as_u64().unwrap_or(0), |a| a.len() as u64)
    };
    let mut line = shell.text(
        Message::new("gui-metadata-saved", "Metadata saved to { $count } files")
            .with("count", count("written")),
    );
    let mut level = Level::Info;
    for (key, message) in [
        (
            "conflicts",
            Message::new(
                "gui-metadata-conflicts",
                "{ $count } changed outside Helios since the last save, not overwritten",
            ),
        ),
        (
            "refused",
            Message::new(
                "gui-metadata-refused",
                "{ $count } refused (card or offline)",
            ),
        ),
        (
            "failed",
            Message::new("gui-metadata-failed", "{ $count } not written"),
        ),
    ] {
        let n = count(key);
        if n > 0 {
            level = Level::Warning;
            line = format!("{line}. {}", shell.text(message.with("count", n)));
        }
    }
    shell.notify(level, line);
}

/// The node's call for a file ask: its command and parameters, a
/// preview or the job itself.
fn files_call(ask: &crate::library::FilesAsk, preview: bool) -> (&'static str, Value) {
    use crate::library::FilesAction as A;
    use helios_node_core::library::{FILES_MOVE, FILES_RENAME, FOLDER_RELINK};
    match &ask.action {
        A::Rename(pattern) => (
            FILES_RENAME,
            json!({ "images": ask.images, "pattern": pattern, "preview": preview }),
        ),
        A::Move(folder) => (
            FILES_MOVE,
            json!({ "images": ask.images, "folder": folder, "preview": preview }),
        ),
        A::Relink { from, to } => (FOLDER_RELINK, json!({ "from": from, "to": to })),
    }
}

/// Says the files were not renamed, moved or relinked, and why.
fn files_not_moved(shell: &mut Shell, error: &str) {
    shell.notify(
        Level::Warning,
        Message::new("gui-files-not-moved", "No file moved: { $error }").with("error", error),
    );
}

/// The names of a path's last part, for a preview line.
fn name_of(path: &Value) -> String {
    let p = std::path::Path::new(path.as_str().unwrap_or_default());
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Asks before renaming or moving files, from the node's preview: the
/// first new names shown; a collision is said, and nothing is asked.
fn ask_files(shell: &mut Shell, ask: &crate::library::FilesAsk, plan: &Value) {
    use crate::library::{FilesAction as A, MOVE_TO_FOLDER_COMMAND, RENAME_FILES_COMMAND};
    let steps: Vec<&Value> = plan["steps"].as_array().into_iter().flatten().collect();
    let of = |outcome: &'static str| steps.iter().filter(move |s| s["outcome"] == outcome);
    let collisions: Vec<String> = of("collision")
        .filter_map(|s| s["reason"].as_str().map(String::from))
        .collect();
    if !collisions.is_empty() {
        let line = shell.text(
            Message::new(
                "gui-files-collisions",
                "{ $count } name collisions, nothing moved: { $names }",
            )
            .with("count", collisions.len())
            .with(
                "names",
                collisions
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
        );
        shell.notify(Level::Warning, line);
        return;
    }
    let moving: Vec<&&Value> = of("pending").collect();
    if moving.is_empty() {
        let why = shell.text(Message::new(
            "gui-files-nothing",
            "no file of these photos can move here",
        ));
        files_not_moved(shell, &why);
        return;
    }
    let count = moving.len();
    let mut lines: Vec<String> = moving
        .iter()
        .take(3)
        .map(|s| format!("{} → {}", name_of(&s["from"]), name_of(&s["to"])))
        .collect();
    if count > 3 {
        lines.push("…".into());
    }
    let refused = of("refused").count();
    if refused > 0 {
        lines.push(shell.text(
            Message::new(
                "gui-files-refused",
                "{ $count } copies left as they are (a card, not plugged in, or held by another node)",
            )
            .with("count", refused),
        ));
    }
    let (title, verb, command, mut args) = match &ask.action {
        A::Rename(pattern) => (
            Message::new("gui-files-rename-title", "Rename { $count } files?"),
            Message::new("gui-files-rename-verb", "Rename"),
            RENAME_FILES_COMMAND,
            json!({ "pattern": pattern }),
        ),
        A::Move(folder) => (
            Message::new(
                "gui-files-move-title",
                "Move { $count } files to { $folder }?",
            )
            .with("folder", folder.as_str()),
            Message::new("gui-files-move-verb", "Move"),
            MOVE_TO_FOLDER_COMMAND,
            json!({ "folder": folder }),
        ),
        A::Relink { .. } => return,
    };
    args["images"] = json!(ask.images);
    args["confirmed"] = json!(true);
    let confirm = crate::dialogs::Confirm {
        title: shell.text(title.with("count", count)),
        detail: lines.join("\n"),
        verb: shell.text(verb),
        danger: false,
        command: command.to_owned(),
        args,
    };
    shell.confirm(confirm);
}

/// Says in the bell what a rename, move or relink did.
fn files_done(shell: &mut Shell, ask: &crate::library::FilesAsk, done: &Value) {
    use crate::library::FilesAction as A;
    let count = |key: &str| {
        done[key]
            .as_array()
            .map_or_else(|| done[key].as_u64().unwrap_or(0), |a| a.len() as u64)
    };
    let mut line = shell.text(match &ask.action {
        A::Rename(_) => Message::new("gui-files-renamed", "{ $count } files renamed")
            .with("count", count("moved")),
        A::Move(_) => {
            Message::new("gui-files-moved", "{ $count } files moved").with("count", count("moved"))
        }
        A::Relink { .. } => Message::new(
            "gui-folder-relinked",
            "Folder found: { $count } photos relinked",
        )
        .with("count", count("found") + count("by_content")),
    });
    let mut level = Level::Info;
    for (key, message) in [
        (
            "refused",
            Message::new(
                "gui-files-refused",
                "{ $count } copies left as they are (a card, not plugged in, or held by another node)",
            ),
        ),
        (
            "failed",
            Message::new("gui-files-failed", "{ $count } not moved"),
        ),
        (
            "missing",
            Message::new("gui-folder-still-missing", "{ $count } still missing"),
        ),
    ] {
        let n = count(key);
        if n > 0 {
            level = Level::Warning;
            line = format!("{line}. {}", shell.text(message.with("count", n)));
        }
    }
    shell.notify(level, line);
}

fn not_trashed(shell: &mut Shell, error: &str) {
    shell.notify(
        Level::Warning,
        Message::new(
            "gui-trash-failed",
            "The files were not moved to the Trash: { $error }",
        )
        .with("error", error),
    );
}

/// Asks before emptying the Library trash, naming how many photos and
/// their size, and saying it is for good: every copy, on every node.
/// Says so when the trash is empty.
fn ask_empty_trash(shell: &mut Shell, list: &Value) {
    use crate::library::trash_view::trashed_of;
    let rows = trashed_of(list);
    if rows.is_empty() {
        shell.notify(
            Level::Info,
            Message::new("gui-trash-empty-nothing", "The Trash is empty"),
        );
        return;
    }
    // In MB, whole: the question's order of size.
    let size = rows.iter().map(|t| t.size).sum::<u64>().div_ceil(1_000_000);
    let confirm = crate::dialogs::Confirm {
        title: shell.text(
            Message::new(
                "gui-trash-empty-title",
                "Empty the Trash of { $count } photos ({ $size } MB)?",
            )
            .with("count", rows.len())
            .with("size", size),
        ),
        detail: shell.text(Message::new(
            "gui-trash-empty-detail",
            "They are deleted for good: every copy, on every node, at once where it is reached, else when it next connects. This cannot be undone.",
        )),
        verb: shell.text(Message::new("gui-trash-empty-verb", "Empty Trash")),
        danger: true,
        command: crate::library::EMPTY_TRASH_COMMAND.to_owned(),
        args: json!({ "confirmed": true }),
    };
    shell.confirm(confirm);
}

/// Asks before deleting photos into the Library trash, naming how many
/// and saying what it means: no file touched, every copy kept until the
/// trash is emptied or needs room, restorable.
fn ask_trash(shell: &mut Shell, ask: &crate::library::TrashAsk, plan: &Value) {
    use crate::library::{DELETE_REJECTED_COMMAND, TRASH_COMMAND};
    let count = plan["images"].as_u64().unwrap_or(ask.images.len() as u64);
    let title = if ask.rejected {
        Message::new(
            "gui-trash-rejected-title",
            "Delete { $count } rejected photos?",
        )
    } else {
        Message::new("gui-trash-title", "Move { $count } photos to the Trash?")
    }
    .with("count", count);
    let detail = shell.text(Message::new(
        "gui-trash-library-detail",
        "They leave the Library for its Trash, where they can be restored. Every copy stays until the Trash is emptied or runs out of room; then every copy, on every node, is deleted.",
    ));
    let confirm = crate::dialogs::Confirm {
        title: shell.text(title),
        detail,
        verb: shell.text(Message::new("gui-trash-verb", "Move to Trash")),
        danger: true,
        command: if ask.rejected {
            DELETE_REJECTED_COMMAND
        } else {
            TRASH_COMMAND
        }
        .to_owned(),
        args: json!({ "images": ask.images, "confirmed": true }),
    };
    shell.confirm(confirm);
}

/// Reads the node's trees (`trees.sources`, `trees.get`) through its
/// client, for the read kernel.
struct NodeTrees(Arc<Client>);

impl egui_pop::api::reads::ReadTransport for NodeTrees {
    fn serves(&self, command: &str) -> bool {
        helios_node_core::trees::handles(command)
    }

    fn read(&self, command: &str, args: &Value) -> Result<Value, String> {
        self.0
            .call(command, args.clone())
            .wait()
            .map_err(|e| e.message)
    }
}

/// The read kernel over the node's trees: a tree stays fresh until the
/// tree service says it changed.
fn trees_kernel(node: Arc<Client>) -> Arc<ReadKernel> {
    use egui_pop::api::reads::ReadPolicy;
    use helios_node_core::trees::{Changed, IDS};
    let kernel = ReadKernel::new(Arc::new(NodeTrees(node)));
    for command in IDS {
        kernel.policy(
            command,
            ReadPolicy::new().invalidated_by(&[<Changed as helios_core::Event>::KIND]),
        );
    }
    Arc::new(kernel)
}

/// Says the library could not be read.
fn unreadable(shell: &mut Shell, error: String) {
    shell.notify(
        Level::Error,
        Message::new(
            "gui-vault-unreadable",
            "Cannot read the library: { $error }",
        )
        .with("error", error),
    );
}

impl<S: Store + 'static> Persist<S> {
    /// The link to the node's `library`: the node's service in this
    /// process, reached through an in-process client.
    /// The explorer's trees are read from its tree service, when it runs
    /// one ([`helios_node_core::desktop::Library::with_trees`]).
    pub fn on_library(library: helios_node_core::desktop::Library<S>) -> Self {
        let bus = library.bus().clone();
        let events = bus.subscribe();
        let service = library.service(&format!("desktop-{}", std::process::id()));
        let node = Arc::new(Client::in_process(Arc::new(service)).with_origin(WHO));
        let trees = trees_kernel(node.clone());
        let cache = Arc::new(ReadCache::new());
        // The cache hears the vault's events on a thread of its own, so a
        // read on any thread never shows a value older than a change
        // announced (docs/protocol.md, "A client cache").
        let heard = bus.subscribe();
        let fed = cache.clone();
        let following = std::thread::Builder::new()
            .name("helios-read-cache".into())
            .spawn(move || {
                for event in heard {
                    fed.event(&json!({
                        "seq": event.seq, "kind": event.kind, "payload": event.payload,
                    }));
                }
            });
        if following.is_err() {
            // Unfollowed, it keeps nothing.
            cache.reset("no thread to follow the vault's events");
        }
        let reader = Reader {
            node: node.clone(),
            cache,
            refreshes: Arc::default(),
        };
        let reads = Arc::new(Reads {
            reader: reader.clone(),
            bus: bus.clone(),
            shown: Mutex::new(None),
            filling: Mutex::new(None),
            fill_again: Mutex::new(None),
            stacking: Mutex::new(None),
            stack_again: AtomicBool::new(false),
        });
        Self {
            library,
            bus,
            events,
            editing: None,
            desk: Arc::default(),
            darkroom: None,
            changes: crate::library_changed::Publisher::channel(),
            listening: None,
            asking: Mutex::new(None),
            node,
            writes: Arc::default(),
            writing: Vec::new(),
            reading: Vec::new(),
            reader,
            reads,
            filled: None,
            thumbs_arrived: Vec::new(),
            searching: Vec::new(),
            trees,
            asked: Arc::default(),
        }
    }

    /// The library's reads through the node, for a thread of its own
    /// ([`read_library`]).
    pub fn reader(&self) -> Reader {
        self.reader.clone()
    }

    /// The client of the desktop's node the library's writes go through.
    pub fn node(&self) -> &Arc<Client> {
        &self.node
    }

    /// Whether a call to the node is still to be answered: the host
    /// comes back at the next frame to pick its answer up.
    pub fn busy(&self) -> bool {
        !self.writing.is_empty()
            || !held(&self.writes).is_empty()
            || !self.reading.is_empty()
            || held(&self.reads.filling).is_some()
            || !self.searching.is_empty()
            || held(&self.reads.stacking).is_some()
            || !held(&self.asked).is_empty()
            || self.trees.in_flight() > 0
    }

    /// Waits until the node has answered every call made, and shows what
    /// they did: before Helios closes, so nothing the user changed is
    /// left unwritten, and in tests that look at the vault right after.
    pub fn settle(&mut self, shell: &mut Shell) {
        // A node that never answers is not waited for forever.
        let deadline = std::time::Instant::now() + std::time::Duration::from_mins(1);
        loop {
            while self.busy() && std::time::Instant::now() < deadline {
                self.pump(shell);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            // What the events heard ask read again (the stacks, a tree)
            // is waited for too.
            self.hear(shell);
            shell.library_mut().follow_trees();
            if !self.busy() || std::time::Instant::now() >= deadline {
                break;
            }
        }
    }

    /// [`Persist::frame`], then [`Persist::settle`].
    pub fn frame_settled(&mut self, shell: &mut Shell, now: f64) {
        self.frame(shell, now);
        self.settle(shell);
    }

    /// Picks up the node's answers that came and sends the next writes,
    /// one a lane.
    fn pump(&mut self, shell: &mut Shell) {
        self.operations_asked(shell);
        let mut at = 0;
        while at < self.writing.len() {
            let Some(answer) = self.writing[at].pending.poll() else {
                at += 1;
                continue;
            };
            let Running {
                lane, write, since, ..
            } = self.writing.remove(at);
            let took = since.elapsed();
            if took > SLOW_WRITE {
                log::warn!(
                    target: "helios",
                    "the library's write {} took {} ms ({} lane)",
                    write.call().0,
                    took.as_millis(),
                    lane.word()
                );
            }
            let operation = write.operation();
            let failed = answer.as_ref().err().map(|e| e.message.clone());
            self.written(shell, write, answer);
            if let Some((op, photos)) = operation {
                self.operation_ended(shell, op, &photos, failed.as_deref());
            }
        }
        self.start_writes();
        // An operation past its delay shows now: the displays redraw (the
        // host comes back each frame while a write runs, `busy`).
        let shows = shell
            .library_mut()
            .operations_mut()
            .tick(std::time::Instant::now());
        if shows {
            shell.library_mut().shown_changed();
        }
        let mut still = Vec::new();
        for (images, pending) in std::mem::take(&mut self.reading) {
            match pending.poll() {
                None => still.push((images, pending)),
                Some(answer) => self.show_read(shell, &images, answer),
            }
        }
        self.reading = still;
        let mut still = Vec::new();
        let asked = std::mem::take(&mut *held(&self.asked));
        for (asked, pending) in asked {
            match (pending.poll(), &asked) {
                (None, _) => still.push((asked, pending)),
                (Some(answer), Asked::History { image, unedited }) => {
                    self.resume_history(shell, image, unedited, answer);
                }
                (Some(answer), _) => show_asked(shell, &asked, answer),
            }
        }
        // Asked meanwhile (shown answers ask again): kept after.
        let mut asked = held(&self.asked);
        still.append(&mut asked);
        *asked = still;
        drop(asked);
        self.pump_reads(shell);
    }

    /// The history of `image` rebuilt from its versions, read off the
    /// frame since it opened with none parked: installed as its edit's
    /// history when it is still the image open (one left meanwhile does
    /// not take another's line) and the line fits its values.
    fn resume_history(
        &self,
        shell: &Shell,
        image: &str,
        unedited: &Value,
        answer: Result<Value, helios_inspect::rpc::Error>,
    ) {
        let open = self
            .editing
            .as_ref()
            .is_some_and(|e| e.session.image().hex() == image);
        if !open {
            return;
        }
        let installed = answer
            .map_err(|e| e.message)
            .and_then(|answer| install_from_versions(shell.values(), &answer, unedited));
        if let Err(e) = installed {
            log::warn!(target: "helios", "{}: {image}: {e}", crate::image_open::HISTORY);
        }
    }

    /// Shows the library's reads that came: the library read again, the
    /// search filter's photos and facet counts.
    fn pump_reads(&mut self, shell: &mut Shell) {
        use std::sync::mpsc::TryRecvError;
        let filled = held(&self.reads.filling).as_ref().and_then(|filling| {
            let read = match filling.answer.try_recv() {
                Ok(read) => Some(read),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("the library's reading stopped (a panic)".to_string()))
                }
            };
            read.map(|read| (read, filling.host))
        });
        if let Some((read, host)) = filled {
            *held(&self.reads.filling) = None;
            match read.and_then(|fetched| self.apply(shell, fetched)) {
                Ok(files) => {
                    if host {
                        self.filled = Some(files);
                    }
                    // What follows the Library shown: in this pass.
                    shell.library_filled();
                }
                Err(e) => unreadable(shell, e),
            }
            let again = held(&self.reads.fill_again).take();
            if let Some(host) = again {
                self.ask_fill(shell, host);
            }
        }
        // Each search's progress, the last count said with every id
        // that came since: through `library.progress`, kept by the
        // gallery waiting for it.
        for searching in &self.searching {
            let mut last = None;
            let mut came = Vec::new();
            for (expected, received, ids) in searching.told.try_iter() {
                came.extend(ids);
                last = Some((expected, received));
            }
            if let Some((expected, received)) = last {
                shell.library_progress(
                    &searching.gallery,
                    searching.query,
                    expected,
                    received,
                    came,
                );
            }
        }
        let mut i = 0;
        while i < self.searching.len() {
            let read = match self.searching[i].answer.try_recv() {
                Ok(read) => Some(read),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("the search stopped (a panic)".to_string()))
                }
            };
            let Some(read) = read else {
                i += 1;
                continue;
            };
            let Searching { gallery, query, .. } = self.searching.swap_remove(i);
            match read {
                // Through `library.filled`, naming its query: shown, or
                // dropped when the gallery waits for a newer one.
                Ok((ids, facets)) => {
                    shell.library_query_filled(&gallery, query, facets, ids);
                }
                Err(e) => unreadable(shell, e),
            }
        }
        let stacked =
            held(&self.reads.stacking)
                .as_ref()
                .and_then(|stacking| match stacking.try_recv() {
                    Ok(read) => Some(read),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        Some(Err("the stacks' reading stopped (a panic)".to_string()))
                    }
                });
        if let Some(read) = stacked {
            *held(&self.reads.stacking) = None;
            match read {
                Ok(stacked) => show_stacked(shell, stacked),
                Err(e) => shell.notify_from(crate::notices::Source::Background, Level::Error, e),
            }
            if self.reads.stack_again.swap(false, Ordering::Relaxed) {
                self.ask_stacks();
            }
        }
    }

    /// A write answered: a refusal said, the written images read back.
    fn written(
        &mut self,
        shell: &mut Shell,
        write: Write,
        answer: Result<Value, helios_inspect::rpc::Error>,
    ) {
        let write = match write {
            Write::Edit(step) => return self.edit_written(shell, *step, answer),
            other => other,
        };
        match (&write, answer) {
            (Write::Snapshots(..), Err(e)) => shell.notify(
                Level::Error,
                Message::new(
                    "gui-snapshots-not-saved",
                    "The snapshots were not saved: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Remove(_, at, batch), Ok(answer)) => {
                // The step the node made, recorded so Ctrl+Z puts the
                // photos back; the Library reads itself again on the
                // vault's event.
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) => {
                        let count = changes.images.len();
                        let label = crate::library_history::remove_label(count);
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the photos taken out cannot be put back with undo: {e}"),
                    ),
                }
            }
            (Write::SwitchVersion(image, version, at, batch), Ok(answer)) => {
                // Recorded so Ctrl+Z picks the version before; the strip
                // and the photo's picture follow, and a version's cell
                // opened waiting on it opens.
                record_versions_step(shell, &answer, *at, false, batch);
                shell.library_mut().versions_changed();
                shell.library_mut().edit_changed(image);
                shell.library_mut().version_switched(Some((image, version)));
            }
            (Write::RemoveVersion(image, _, at, batch), Ok(answer)) => {
                record_versions_step(shell, &answer, *at, true, batch);
                let heads = to_usize(&answer["heads"]);
                let mut lib = shell.library_mut();
                lib.set_heads_of(image, heads);
                lib.versions_changed();
                lib.edit_changed(image);
            }
            (Write::Stack(ask, at, batch), Ok(answer)) => {
                // The step the node made, recorded so Ctrl+Z takes it
                // back; the stacks are read again below.
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) if changes.is_empty() => {}
                    Ok(changes) => {
                        let label = crate::library_history::stack_label(ask);
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the stack cannot be set back with undo: {e}"),
                    ),
                }
            }
            (Write::Pair(ask, at, batch), Ok(answer)) => {
                log::info!(
                    target: "helios",
                    "library pairing ({ask:?}): paired {}, unpaired {}, conflicts {}",
                    answer["paired"],
                    answer["unpaired"],
                    answer["conflicts"]
                );
                // The step the node made, recorded so Ctrl+Z takes it
                // back; the Library reads itself again on the vault's
                // event. Marks the merge chose between are said.
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) if changes.is_empty() => {}
                    Ok(changes) => {
                        let count = to_usize(&answer["paired"]).max(to_usize(&answer["unpaired"]));
                        let label = crate::library_history::pair_label(ask, count);
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the pairing cannot be set back with undo: {e}"),
                    ),
                }
                let conflicts = to_usize(&answer["conflicts"]);
                if conflicts > 0 {
                    shell.notify(
                        Level::Info,
                        Message::new(
                            "gui-library-pair-conflicts",
                            "{ $pairs } pairs made one photo; { $count } marks set differently kept the RAW's",
                        )
                        .with("pairs", to_usize(&answer["paired"]))
                        .with("count", conflicts),
                    );
                }
            }
            (Write::Pair(ask, ..), Err(e)) => {
                log::warn!(target: "helios", "library pairing ({ask:?}) refused: {}", e.message);
                shell.notify(
                    Level::Warning,
                    Message::new(
                        "gui-library-pair-not-changed",
                        "The files were not paired or unpaired: { $error }",
                    )
                    .with("error", e.message),
                );
            }
            (Write::Stack(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-stack-not-changed",
                    "The stack was not changed: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Keyword(ask, at, batch), Ok(answer)) => {
                // The step the node made, recorded so Ctrl+Z moves the
                // branch back; the vault's events show the photos' tags.
                // What names keywords besides the photos is read again:
                // a move rewrote the synonyms, smart albums, templates
                // and saved filters along.
                shell.library_mut().ask_keyword_references();
                // The saved import sources the node rewrote along (in the
                // step, so Ctrl+Z sets them back too): said in Activity.
                if let Some(n) = answer["sources"].as_u64().filter(|n| *n > 0) {
                    shell.notify(
                        Level::Info,
                        Message::new(
                            "gui-library-keyword-sources-moved",
                            "Saved import sources whose keywords follow: { $count }",
                        )
                        .with("count", n),
                    );
                }
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) if changes.is_empty() => {}
                    Ok(changes) => {
                        let label = crate::library_history::keyword_label(ask);
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the keywords cannot be set back with undo: {e}"),
                    ),
                }
            }
            (Write::Meta(edit, at, batch), Ok(answer)) => {
                // The step the node made, recorded so Ctrl+Z sets the
                // photos' metadata back; the vault's events show it.
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) if changes.is_empty() => {}
                    Ok(changes) => {
                        let label =
                            crate::library_history::meta_label(edit.what, edit.images.len());
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the metadata cannot be set back with undo: {e}"),
                    ),
                }
            }
            // A mark or a paste of marks shows at once in the grid: when it
            // fails, the read back below puts the stored value back, and the
            // notice says so. No history step is recorded for it.
            (Write::Meta(edit, ..), Err(e)) if edit.what != crate::library::MetaWhat::Edit => {
                shell.notify(
                    Level::Warning,
                    Message::new(
                        "gui-library-not-saved",
                        "Not saved, the library shows what was saved last: { $error }",
                    )
                    .with("error", e.message),
                );
            }
            (Write::Meta(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-meta-not-set",
                    "The metadata was not set: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Keyword(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-keyword-not-changed",
                    "The keyword was not changed: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Rotate(_, turn, at, batch), Ok(answer)) => {
                // The step the node made, recorded so Ctrl+Z turns the
                // photos back; the vault's events show the turn.
                match serde_json::from_value::<helios_vault::Changes>(answer["changes"].clone()) {
                    Ok(changes) if changes.is_empty() => {}
                    Ok(changes) => {
                        let label =
                            crate::library_history::rotate_label(*turn, changes.images.len());
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(
                        Level::Warning,
                        format!("the photos turned cannot be turned back with undo: {e}"),
                    ),
                }
            }
            (Write::Duplicate(..), Ok(done)) => {
                // The grid's badge counts the photos' versions now.
                if let Some(heads) = done["heads"].as_object() {
                    for (id, n) in heads {
                        shell.library_mut().set_heads_of(id, to_usize(n));
                    }
                }
            }
            (Write::Restore(_), Ok(done)) => {
                shell.notify(
                    Level::Info,
                    Message::new(
                        "gui-trash-restored",
                        "{ $count } photos put back in the Library",
                    )
                    .with("count", done["restored"].as_u64().unwrap_or(0)),
                );
                shell.library_mut().ask_trash_list();
            }
            (Write::EmptyTrash, Ok(done)) => {
                shell.notify(
                    Level::Info,
                    Message::new(
                        "gui-trash-emptied",
                        "The Trash was emptied: { $count } photos deleted, every copy",
                    )
                    .with("count", done["purged"].as_u64().unwrap_or(0)),
                );
                shell.library_mut().ask_trash_list();
            }
            (Write::Restore(_) | Write::EmptyTrash, Err(e)) => shell.notify(
                Level::Error,
                Message::new(
                    "gui-trash-not-changed",
                    "The Trash was not changed: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::SaveMetadata(_), Ok(done)) => metadata_saved(shell, &done),
            (Write::Files(ask), Ok(done)) => files_done(shell, ask, &done),
            (Write::Files(_), Err(e)) => files_not_moved(shell, &e.message),
            (Write::SaveMetadata(_), Err(e)) => shell.notify(
                Level::Error,
                Message::new(
                    "gui-metadata-not-saved",
                    "The metadata was not saved to the files: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Trash(..), Ok(done)) => {
                shell.library_mut().ask_trash_list();
                let mut line = shell.text(
                    Message::new(
                        "gui-trash-library-done",
                        "{ $count } photos moved to the Trash",
                    )
                    .with("count", done["trashed"].as_u64().unwrap_or(0)),
                );
                let purged = done["quota"]["purged"].as_u64().unwrap_or(0);
                if purged > 0 {
                    line = format!(
                        "{line}. {}",
                        shell.text(
                            Message::new(
                                "gui-trash-quota-purged",
                                "The Trash was full: its { $count } oldest photos were deleted, every copy",
                            )
                            .with("count", purged)
                        )
                    );
                }
                shell.notify(Level::Info, line);
            }
            (Write::Album(edit, at, batch), Ok(done)) => {
                match serde_json::from_value::<helios_vault::Changes>(done["changes"].clone()) {
                    Ok(changes) => {
                        let name = done["name"].as_str().unwrap_or_default();
                        let count = to_usize(&done["count"]);
                        let added = done["added"].as_bool().unwrap_or(true);
                        let label = crate::library_history::album_label(edit, name, count, added);
                        shell
                            .library_history()
                            .record_in(batch.as_ref(), label, changes, *at);
                    }
                    Err(e) => shell.notify(Level::Warning, e.to_string()),
                }
                shell.library_mut().ask_albums();
                self.read_albums_if_wanted(shell);
            }
            (Write::Album(..), Err(e)) => shell.notify(
                Level::Error,
                Message::new(
                    "gui-album-not-changed",
                    "The album was not changed: { $error }",
                )
                .with("error", e.message),
            ),
            (_, Ok(_)) => {}
            (Write::Trash(..), Err(e)) => not_trashed(shell, &e.message),
            (Write::Duplicate(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-not-duplicated",
                    "The photos were not duplicated: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::Rotate(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-not-rotated",
                    "The photos were not rotated: { $error }",
                )
                .with("error", e.message),
            ),
            (Write::SwitchVersion(..) | Write::RemoveVersion(..), Err(e)) => {
                shell.library_mut().versions_changed();
                shell.library_mut().version_switched(None);
                shell.notify(
                    Level::Warning,
                    Message::new(
                        "gui-library-version-not-changed",
                        "The photo's versions were not changed: { $error }",
                    )
                    .with("error", e.message),
                );
            }
            (Write::Remove(..), Err(e)) => shell.notify(
                Level::Warning,
                Message::new(
                    "gui-library-not-removed",
                    "The photos were not removed from the Library: { $error }",
                )
                .with("error", e.message),
            ),
            (
                Write::Expand(..)
                | Write::Suggest(_)
                | Write::Accept(..)
                | Write::Decline(_)
                | Write::Document { .. }
                | Write::Session(..)
                | Write::Edit(_),
                Err(e),
            ) => shell.notify(Level::Warning, e.message),
        }
        if matches!(
            write,
            Write::Suggest(_)
                | Write::Accept(..)
                | Write::Decline(_)
                | Write::Stack(..)
                | Write::Pair(..)
        ) {
            self.ask_stacks();
        }
        let touched: BTreeSet<String> = write.images().into_iter().map(String::from).collect();
        if touched.is_empty() {
            return;
        }
        // Kept or not, show what the vault holds now.
        let pending = self.node.call(
            "library.fields.get",
            json!({ "images": touched, "fields": SHOWN }),
        );
        self.reading.push((touched, pending));
    }

    /// Starts, in each lane free, the write [`lanes::next`] lets go.
    fn start_writes(&mut self) {
        for lane in Lane::ALL {
            if self.writing.iter().any(|r| r.lane == lane) {
                continue;
            }
            let running: Vec<Touches> = self.writing.iter().map(|r| r.write.touches()).collect();
            let write = {
                let mut queue = held(&self.writes);
                lanes::next(
                    lane,
                    &running,
                    queue.iter().map(|w| (w.lane(), w.touches())),
                )
                .and_then(|at| queue.remove(at))
            };
            let Some(write) = write else {
                continue;
            };
            let (method, params) = write.call();
            let pending = self.node.call(method, params);
            if let Some((op, photos)) = write.operation() {
                self.bus.publish_value(
                    "helios",
                    None,
                    crate::photo_ops::STARTED,
                    json!({ "op": op, "photos": photos }),
                );
            }
            self.writing.push(Running {
                lane,
                write,
                pending,
                since: std::time::Instant::now(),
            });
        }
    }

    /// The photo operations queued or running, shown on their photos
    /// ([`crate::photo_ops::States::asked`]): each from the first frame it
    /// is seen, so its delay counts from the ask, waiting its turn
    /// included.
    fn operations_asked(&self, shell: &Shell) {
        let operations: Vec<_> = {
            let writes = held(&self.writes);
            self.writing
                .iter()
                .map(|r| &r.write)
                .chain(writes.iter())
                .filter_map(Write::operation)
                .collect()
        };
        if operations.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let mut lib = shell.library_mut();
        for (op, photos) in operations {
            lib.operations_mut().asked(op, &photos, now);
        }
    }

    /// Photo operation `op` on `photos` answered: written, or `failed`
    /// with the node's reason. Said on the bus and on its photos.
    fn operation_ended(
        &self,
        shell: &Shell,
        op: &'static str,
        photos: &[String],
        failed: Option<&str>,
    ) {
        let mut lib = shell.library_mut();
        match failed {
            None => {
                lib.operations_mut().done(op, photos);
                self.bus.publish_value(
                    "helios",
                    None,
                    crate::photo_ops::DONE,
                    json!({ "op": op, "photos": photos }),
                );
            }
            Some(reason) => {
                lib.operations_mut().failed(op, photos, reason);
                self.bus.publish_value(
                    "helios",
                    None,
                    crate::photo_ops::FAILED,
                    json!({ "op": op, "photos": photos, "reason": reason }),
                );
            }
        }
        lib.shown_changed();
    }

    /// The images with a write running or queued whose shown fields it
    /// writes ([`Write::images`]): its read back will show them.
    fn writes_coming(&self) -> BTreeSet<String> {
        let writes = held(&self.writes);
        self.writing
            .iter()
            .map(|r| &r.write)
            .chain(writes.iter())
            .flat_map(Write::images)
            .map(str::to_string)
            .collect()
    }

    /// Shows the stored fields read back, but for images with a write
    /// still to come: that write's own read back shows them.
    fn show_read(
        &self,
        shell: &mut Shell,
        images: &BTreeSet<String>,
        answer: Result<Value, helios_inspect::rpc::Error>,
    ) {
        let rows = match answer {
            Ok(answer) => answer["rows"].as_array().cloned().unwrap_or_default(),
            Err(e) => {
                shell.notify(
                    Level::Error,
                    Message::new(
                        "gui-vault-unreadable",
                        "Cannot read the library: { $error }",
                    )
                    .with("error", e.message),
                );
                return;
            }
        };
        let coming = self.writes_coming();
        let mut library = shell.library_mut();
        for row in rows {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            if !images.contains(id) || coming.contains(id) {
                continue;
            }
            for field in SHOWN {
                library.show_field(
                    id,
                    field,
                    Some(&row["fields"][field]).filter(|v| !v.is_null()),
                );
            }
        }
    }

    /// The node's library, for what the desktop wires on it.
    pub fn library(&self) -> &helios_node_core::desktop::Library<S> {
        &self.library
    }

    pub fn bus(&self) -> &Arc<Bus> {
        &self.bus
    }

    /// Where the desktop says the library changed, from any thread (an
    /// import ended, a library step undone or redone): heard at the next
    /// frame with the vault's events, and passed with them through
    /// `library.changed` once ([`crate::library_changed`]).
    pub fn changes(&self) -> crate::library_changed::Publisher {
        self.changes.0.clone()
    }

    /// `ctx` woken when the desktop says the library changed.
    pub fn wake_on_changes(&mut self, ctx: egui::Context) {
        self.changes.0 = self.changes.0.clone().waking(ctx);
    }

    /// Fills the Library again once an import ended: `import.ended`'s
    /// `library.refill` says the library changed (its contents).
    ///
    /// # Errors
    /// The bus refused the listener.
    pub fn listen_import_refill(&self, shell: &Shell) -> Result<(), String> {
        let changes = self.changes();
        shell.listen_import_ended_by(crate::import_end::REFILL, move |_| {
            changes.changed(
                crate::library_changed::Kind::Contents,
                crate::library_changed::BY_IMPORT,
            );
        })
    }

    /// How the library's history walks its steps (undo, redo): through
    /// the node (`library.changes.apply`: the step's rows all moved or
    /// none), then the library said changed.
    pub fn history_apply(&self) -> crate::library_history::Apply {
        let (node, changes) = (self.node.clone(), self.changes());
        Arc::new(move |walk, forward| {
            let r = node
                .request(
                    "library.changes.apply",
                    json!({ "changes": walk, "forward": forward }),
                )
                .map_err(|e| e.message)
                .and_then(|walked| serde_json::from_value(walked).map_err(|e| e.to_string()));
            changes.changed(
                crate::library_changed::Kind::Contents,
                crate::library_changed::BY_HISTORY,
            );
            r
        })
    }

    /// The order `library.changed`'s and `library.filled`'s listeners
    /// run in on the shell's bus.
    pub fn library_changed_order(&mut self, shell: &Shell) -> String {
        let bus = self.listen_library_changed(shell);
        crate::library_changed::order(&*bus)
    }

    /// Registers `library.changed`'s listeners on the shell's bus, once:
    /// local listeners, each doing its own part inside the pass, on the
    /// shell's parts ([`Shell::library_parts`]) and the reads this layer
    /// runs off the interface's thread. The bus.
    fn listen_library_changed(
        &mut self,
        shell: &Shell,
    ) -> Arc<dyn egui_pop::api::bus::bus_contract::Bus> {
        use crate::library_changed as lc;
        let bus = shell.app().handle().bus();
        if self
            .listening
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, &bus))
        {
            return bus;
        }
        let parts = shell.library_parts();
        let listened = [
            {
                let parts = parts.clone();
                lc::listen_changed(&*bus, lc::VOLUMES, move |_| parts.refresh_volumes())
            },
            {
                // Read off the interface's thread, shown at a coming frame.
                let (parts, reads) = (parts.clone(), self.reads.clone());
                lc::listen_changed(&*bus, lc::FILL, move |_| {
                    reads.ask_fill(&parts.library(), true);
                })
            },
            {
                let parts = parts.clone();
                lc::listen_changed(&*bus, lc::ALBUMS, move |_| parts.ask_albums())
            },
            {
                let reads = self.reads.clone();
                lc::listen_changed(&*bus, lc::STACKS, move |change| {
                    if change.kinds.contains(&lc::Kind::Stacks) {
                        reads.ask_stacks();
                    }
                    // The workspace proposes stacks after each import, to
                    // review.
                    if change.by.contains(lc::BY_IMPORT) {
                        parts.suggest_stacks_after_import();
                    }
                })
            },
        ];
        for e in listened.into_iter().filter_map(Result::err) {
            log::error!(target: "helios", "{}: {e}", lc::CHANGED);
        }
        self.listening = Some(bus.clone());
        bus
    }

    /// What one frame heard changed in the library, passed once through
    /// `library.changed`: each listener does its part inside the pass, in
    /// the order they run (the volumes, the Library read again, the
    /// albums, the stacks); then `library.changed` is said on the journal
    /// with what changed, who said it and the listeners that ran (`ran`).
    fn library_changed(&mut self, shell: &mut Shell, change: crate::library_changed::Change) {
        use crate::library_changed as lc;
        let bus = self.listen_library_changed(shell);
        let mut data = change.to_json();
        let ran = lc::pass_changed(&*bus, change);
        data["ran"] = json!(ran);
        shell
            .app()
            .handle()
            .publish("helios", None, lc::CHANGED, data);
    }

    /// Fills the library with the vault's images, read through the node;
    /// returns where each one can be read (its first present copy), for
    /// thumbnails. Once shown, the library is brought up to date by its
    /// cursor's delta: nothing is read when the catalog did not change,
    /// else the images added and those whose copies moved (an import, a
    /// scan, an undo), in windows of [`PAGE`]; the others keep their
    /// entries as shown.
    ///
    /// A library sorted another way since is read whole again, in its
    /// sort, through a new cursor.
    ///
    /// It waits for the node: the host asks [`Persist::ask_fill`] instead,
    /// read off the UI thread.
    pub fn fill_library(&self, shell: &mut Shell) -> Result<Vec<(String, PathBuf)>, String> {
        self.listen_asks(shell);
        let shown = self.reads.shown.lock().expect("library lock").take();
        let fetched = fetch(&self.reader, shown, shell.library().sort(), &known(shell))?;
        self.apply(shell, fetched)
    }

    /// Reads the library again as [`Persist::fill_library`] does, on a
    /// thread of its own: a coming frame shows it. `host`: the host takes
    /// where its images can be read once shown ([`Persist::take_filled`]),
    /// for thumbnails.
    pub fn ask_fill(&mut self, shell: &Shell, host: bool) {
        self.reads.ask_fill(&shell.library(), host);
    }

    /// Where each image of the library the host asked read
    /// ([`Persist::ask_fill`]) can be read, once shown.
    pub fn take_filled(&mut self) -> Option<Vec<(String, PathBuf)>> {
        self.filled.take()
    }

    /// The photos whose thumbnails came from other nodes since the last
    /// call (the link watch's `helios.node.thumbs.arrived`): the host
    /// reads their cells again.
    pub fn take_thumbs_arrived(&mut self) -> Vec<String> {
        std::mem::take(&mut self.thumbs_arrived)
    }

    /// Shows a read of the library; returns where each image can be read.
    fn apply(&self, shell: &mut Shell, fetched: Fetched) -> Result<Files, String> {
        match fetched {
            Fetched::Whole(rows) => self.show_library(shell, rows),
            Fetched::Delta(shown, moved, stacked) => {
                Ok(self.show_moved(shell, shown, moved, stacked))
            }
        }
    }

    /// Shows the library [`read_library`] read (on another thread, say),
    /// with the vault's stacks and the proposals waiting; returns where
    /// each image can be read, for thumbnails.
    pub fn show_library(
        &self,
        shell: &mut Shell,
        rows: LibraryRows,
    ) -> Result<Vec<(String, PathBuf)>, String> {
        // The Library shown asks its writes from now on.
        self.listen_asks(shell);
        // Read before the library's sort changed (on the thread reading it
        // as the window opens): read again in the sort, next frame.
        if rows.order != shell.library().sort() {
            shell.library_mut().ask_resort();
        }
        shell.set_library(rows.entries);
        let old = match rows.cursor {
            Some(cursor) => self
                .reads
                .shown
                .lock()
                .expect("library lock")
                .replace(Shown {
                    cursor,
                    files: rows.files.iter().cloned().collect(),
                    order: rows.order,
                }),
            None => None,
        };
        if let Some(old) = old {
            self.reader.close(old.cursor);
        }
        show_stacked(shell, rows.stacked);
        shell.library_mut().set_heads(rows.heads);
        Ok(rows.files)
    }

    /// Shows the library brought up to date by its cursor's delta.
    fn show_moved(
        &self,
        shell: &mut Shell,
        shown: Shown,
        moved: Option<Moved>,
        mut stacked: Stacked,
    ) -> Vec<(String, PathBuf)> {
        shell
            .library_mut()
            .set_heads(std::mem::take(&mut stacked.heads));
        if let Some(moved) = moved {
            // The entries shown, their fields kept up to date by the
            // vault's events.
            let mut entries: HashMap<String, Entry> = shell
                .library()
                .entries
                .iter()
                .map(|e| (e.id.clone(), e.clone()))
                .collect();
            for id in &moved.removed {
                entries.remove(id);
            }
            for (entry, _) in moved.read {
                entries.insert(entry.id.clone(), entry);
            }
            let entries = moved
                .order
                .iter()
                .filter_map(|id| {
                    let mut entry = entries.remove(id)?;
                    entry.changed_outside = moved.changed.get(id).copied();
                    Some(entry)
                })
                .collect();
            shell.set_library(entries);
        } else {
            // The backups are read again all the same (a strategy saved,
            // a copy verified: no catalog change), as a whole read does.
            shell.refresh_backups();
        }
        let files = shown
            .files
            .iter()
            .map(|(id, path)| (id.clone(), path.clone()))
            .collect();
        let old = self
            .reads
            .shown
            .lock()
            .expect("library lock")
            .replace(shown);
        if let Some(old) = old {
            self.reader.close(old.cursor);
        }
        show_stacked(shell, stacked);
        files
    }

    /// Reads the stacks and the proposals waiting again through the node,
    /// on a thread of its own: a coming frame shows them. Asked while a
    /// read goes on, they are read once more after it.
    fn ask_stacks(&mut self) {
        self.reads.ask_stacks();
    }

    /// The versions strip's reads and what was asked of photos'
    /// versions: a switch or a confirmed removal written, a removal not
    /// confirmed asked first.
    fn ask_versions(&mut self, shell: &mut Shell) {
        if let Some(image) = shell.library_mut().take_versions_wanted() {
            let pending = self.node.call(
                helios_node_core::library::VERSIONS_LIST,
                json!({ "image": image }),
            );
            held(&self.asked).push((Asked::Versions(image), pending));
        }
    }

    /// The order the listeners of the asks made while the panels drew
    /// (`stacks.answer`, `library.write`) run in on the shell's bus.
    pub fn asks_order(&self, shell: &Shell) -> String {
        let bus = self.listen_asks(shell);
        bus_contract::order_dump(
            &*bus,
            &[
                crate::decisions::ANSWER,
                crate::stack_review::ANSWER,
                crate::library_write::WRITE,
            ],
        )
    }

    /// Registers the listeners of the asks the panels make while they
    /// draw, on the shell's bus, once: each adds what was asked to the
    /// writes waiting their turn, in ask order, in the pass it is heard
    /// (after the drawing). `stacks.answer` (`persist.stacks`): a
    /// proposal asked, accepted or declined in the Stacks panel;
    /// `library.write` (`persist.library`): what the Library asks written
    /// (a removal, a turn, a stack, an album…), a trash or a version's
    /// removal not confirmed asked first. Registered by the host before
    /// the first pass ([`Persist::frame`] does it too). The bus.
    pub fn listen_asks(&self, shell: &Shell) -> Arc<dyn bus_contract::Bus> {
        use crate::stack_review::{Request, StacksAnswer};
        let bus = shell.app().handle().bus();
        if held(&self.asking)
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, &bus))
        {
            return bus;
        }
        crate::stack_review::declare(&*bus);
        crate::decisions::declare(&*bus);
        let writes = self.writes.clone();
        bus.unlisten(crate::stack_review::ANSWER, STACKS);
        let listened = bus.listen_local::<StacksAnswer>(
            STACKS,
            bus_contract::ListenOpts::new().owner(BUS_OWNER),
            move |r: &Request, (): &mut ()| {
                held(&writes).push_back(match r.clone() {
                    Request::Suggest { images } => Write::Suggest(images),
                    Request::Accept { decision, groups } => Write::Accept(decision, groups),
                    Request::Decline { decision } => Write::Decline(decision),
                });
                Ok(())
            },
        );
        if let Err(e) = listened {
            log::error!(target: "helios", "{}: {e}", crate::stack_review::ANSWER);
        }
        crate::library_write::declare(&*bus);
        let (writes, asked, node) = (self.writes.clone(), self.asked.clone(), self.node.clone());
        let library = shell.library_parts();
        bus.unlisten(crate::library_write::WRITE, LIBRARY);
        let listened = bus.listen_local::<crate::library_write::LibraryWrite>(
            LIBRARY,
            bus_contract::ListenOpts::new().owner(BUS_OWNER),
            move |w: &crate::library_write::WriteAsk, (): &mut ()| {
                write_asked(&writes, &asked, &node, &library, w.clone());
                Ok(())
            },
        );
        if let Err(e) = listened {
            log::error!(target: "helios", "{}: {e}", crate::library_write::WRITE);
        }
        // The operations these writes are, declared on the bus.
        if let Err(e) = crate::photo_ops::listen_core(&*bus) {
            log::error!(target: "helios", "{}: {e}", crate::photo_ops::OPS);
        }
        *held(&self.asking) = Some(bus.clone());
        bus
    }

    /// Shows an image's network in the viewport with the image's saved
    /// edit: its newest head, returned (none for an image never edited).
    /// From then on each step is saved as a version continuing it.
    pub fn open_image(
        &mut self,
        shell: &mut Shell,
        image: ImageId,
        graph: Graph,
        node: NodeId,
        port: &str,
    ) -> Result<Option<Version>, String> {
        // `image.open`: the edit open saved first; refused, it stays open.
        self.switch(shell, Some(image), seconds_now())?;
        let loaded = self.load_image(shell, image, graph, node, port);
        if loaded.is_err() {
            // Not loaded: no image open, as its followers know it.
            let bus = self.listen_darkroom(shell);
            crate::image_open::follow(&*bus, crate::image_open::Shown::default());
        }
        loaded
    }

    /// Loads `image` once `image.open` went through: its saved edit on
    /// the network, shown in the viewport, then `image.opened` passed.
    fn load_image(
        &mut self,
        shell: &mut Shell,
        image: ImageId,
        mut graph: Graph,
        node: NodeId,
        port: &str,
    ) -> Result<Option<Version>, String> {
        // Opened for the first time, a raw gets its camera's default
        // calibration profile and default camera look (as its first
        // edit, read just below).
        for said in crate::calibrate::on_open(&self.node, image, &graph, shell.values()) {
            shell.notify(Level::Info, said);
        }
        // The steps of an image still on their way are written first: its
        // head is read after them.
        self.settle_edits(shell);
        let head = self
            .reader
            .read("library.edit.head", json!({ "image": image.hex() }))?;
        let head: Option<Version> = match &head["head"] {
            Value::Null => None,
            row => Some(serde_json::from_value(row.clone()).map_err(|e| e.to_string())?),
        };
        let session = EditSession::resume(image, head.as_ref());
        // The image with no edit: what a snapshot pinned to no version
        // restores.
        let unedited = edit::of_graph(&graph);
        if let Some(head) = &head {
            for skipped in edit::apply_to_graph(&mut graph, &head.edit)? {
                shell.notify(
                    Level::Warning,
                    Message::new(
                        "gui-edit-does-not-fit",
                        "Part of the saved edit does not fit this network: { $part }",
                    )
                    .with("part", skipped),
                );
            }
        }
        // Turned in the library: shown turned (L9), the edit unchanged.
        let exif = crate::templates::orientation(&graph);
        let turns = self.turns_of(image);
        crate::templates::turn(&mut graph, turns)?;
        let modules = modules_of(&graph);
        shell.set_view_source(graph, node, port)?;
        // The active Darkroom's photo from now on (`crate::darkrooms`).
        shell.darkroom_photo_opened(&image.hex());
        let snapshots = self.read_snapshots(shell, image, &unedited);
        // `image.opened`: what follows the image open, once, in order.
        let bus = self.listen_darkroom(shell);
        let shown = crate::image_open::Shown {
            image: Some(image.hex()),
            snapshots,
            saved: saved_params(&modules),
            marks: head
                .as_ref()
                .map_or(Value::Null, |h| h.edit["marks"].clone()),
            unedited: unedited.clone(),
        };
        let followed = crate::image_open::follow(&*bus, shown);
        let committed = held(shell.values()).committed();
        self.editing = Some(Editing {
            confirmed: session.clone(),
            session,
            modules,
            committed,
            flushed_at: None,
            gesture: None,
            unsaved: false,
            failed: None,
            exif,
            turns,
        });
        shell.app().handle().publish(
            "helios",
            None,
            crate::image_open::OPENED,
            json!({ "image": image.hex(), "followed": followed.ran }),
        );
        Ok(head)
    }

    /// The library's quarter turns clockwise of `image` (its `rotation`),
    /// 0 when it cannot be read.
    fn turns_of(&self, image: ImageId) -> u8 {
        use helios_vault::rotation::{ROTATION, quarter_turns};
        let read = self.reader.read(
            "library.fields.get",
            json!({ "images": [image.hex()], "fields": [ROTATION] }),
        );
        read.map_or(0, |r| quarter_turns(r["rows"][0]["fields"].get(ROTATION)))
    }

    /// Follows the library's turns of the image open (a turn, its undo,
    /// another writer's): the darkroom shows it turned again, nothing
    /// decoded. The library's entry says them while it holds the image;
    /// else they stay as read when it was opened.
    fn follow_turns(&mut self, shell: &mut Shell) {
        let Some(e) = &mut self.editing else { return };
        let Some(exif) = e.exif else { return };
        if let Some(entry) = shell.library().entry(&e.session.image().hex()) {
            e.turns = entry.rotation;
        }
        let to = helios_vault::rotation::compose(exif, e.turns);
        // The network built again (a workspace edit) may have dropped
        // them: given again whenever the shown graph differs.
        shell.viewport_mut().set_orientation(to);
    }

    /// An image's pinned snapshots, each with the values of its version
    /// (`unedited`: the edit of one pinned to no version). One whose
    /// version cannot be read is left out, and said.
    fn read_snapshots(
        &self,
        shell: &mut Shell,
        image: ImageId,
        unedited: &Value,
    ) -> Vec<crate::edit_snapshots::Taken> {
        use crate::edit_snapshots::{Pin, Taken, origin_of, values_of_edit};
        let kept = match self
            .reader
            .read("library.snapshots.get", json!({ "image": image.hex() }))
        {
            Ok(k) => k,
            Err(e) => {
                shell.notify(Level::Warning, e);
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for row in kept["snapshots"].as_array().into_iter().flatten() {
            let s = match helios_vault::snapshots::Snapshot::from_json(row) {
                Ok(s) => s,
                Err(e) => {
                    shell.notify(Level::Warning, e);
                    continue;
                }
            };
            let edit = match (&s.version, row["error"].as_str()) {
                (_, Some(error)) => Err(error.to_string()),
                (None, None) => Ok(unedited.clone()),
                (Some(_), None) => Ok(row["edit"].clone()),
            };
            match edit.and_then(|e| values_of_edit(&e)) {
                Ok(values) => out.push(Taken {
                    id: s.id,
                    name: s.name,
                    // Taken in an earlier session: no step of this one
                    // (0; only a pending snapshot is pinned by its step).
                    step: 0,
                    origin: origin_of(&s.origin),
                    at: s.at as f64,
                    pin: Some(s.version.map_or(Pin::Unedited, Pin::Version)),
                    values,
                }),
                Err(e) => shell.notify(
                    Level::Warning,
                    Message::new(
                        "gui-snapshot-unreadable",
                        "Snapshot “{ $name }” cannot be read: { $error }",
                    )
                    .with("name", s.name)
                    .with("error", e),
                ),
            }
        }
        out
    }

    /// Pins the snapshots taken at the step the saved edit holds, once
    /// everything committed is saved and no gesture goes on, then keeps
    /// the image's pinned snapshots in the vault when they changed.
    fn pin_snapshots(&mut self, shell: &mut Shell) {
        let Some(e) = &self.editing else {
            return;
        };
        // Sent after the edit's steps they pin: a refusal is said once,
        // the next change writes the whole list again.
        if let Some((image, pinned)) = pin_book(e, shell.values(), shell.snapshots()) {
            held(&self.writes).push_back(Write::Snapshots(image, pinned));
        }
    }

    /// Waits until the node has written the steps of edits and the
    /// snapshots sent: an image opened is read after them.
    fn settle_edits(&mut self, shell: &mut Shell) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let edits = |p: &Self| {
            let edit = |w: &Write| matches!(w, Write::Edit(_) | Write::Snapshots(..));
            p.writing.iter().any(|r| edit(&r.write)) || held(&p.writes).iter().any(edit)
        };
        while edits(self) && std::time::Instant::now() < deadline {
            self.pump(shell);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Follows the network shown after it changed in place (see
    /// `Shell::keep_image_open`): its nodes are what an edit saves from
    /// now on, and the edit is saved at the next frame, the image's
    /// session going on.
    pub fn follow_graph(&mut self, shell: &Shell) {
        let Some(e) = &mut self.editing else {
            return;
        };
        if let Some(graph) = shell.viewport().graph() {
            e.modules = modules_of(graph);
            crate::edit_snapshots::lock(shell.snapshots()).set_saved(saved_params(&e.modules));
            // Saved at the next frame, under the step that changed it (an
            // edit the same as the last one saved is not saved again).
            e.committed = u64::MAX;
        }
    }

    /// Closes the image being edited, its last committed step saved:
    /// what the viewport shows next (a raw's preview drawn while the raw
    /// is made ready) is not saved into its edit.
    ///
    /// It passes `image.close` ([`crate::image_open`]): the edit saved
    /// first, its write answered.
    ///
    /// # Errors
    /// The save failed: the image stays open, its edit unsaved; the reason,
    /// in words.
    pub fn close_image(&mut self, shell: &mut Shell, now: f64) -> Result<(), String> {
        self.switch(shell, None, now)
    }

    /// Passes `image.open` (`to`) or `image.close` (none) on the shell's
    /// bus: the edit open saved first (`edit.save`, its write answered),
    /// then its history left (`history.scope`). Refused, the image open
    /// stays open and the refusal is said on the journal; gone through,
    /// no image is edited until the next one loads, and `image.closed` is
    /// said.
    ///
    /// # Errors
    /// A listener refused: the reason, in words.
    fn switch(&mut self, shell: &mut Shell, to: Option<ImageId>, now: f64) -> Result<(), String> {
        use crate::image_open::{self as io, Switch};
        // The steps on their way are written first: the save follows them.
        self.settle_edits(shell);
        let bus = self.listen_darkroom(shell);
        let switch = Switch {
            from: self.editing.as_ref().map(|e| e.session.image().hex()),
            to: to.as_ref().map(ImageId::hex),
            at: now,
        };
        *held(&self.desk) = self.editing.take();
        let switched = io::pass(&*bus, switch.clone());
        self.editing = held(&self.desk).take();
        let handle = shell.app().handle().clone();
        if let Some((image, edited)) = &switched.saved {
            let mut library = shell.library_mut();
            library.show_field(
                image,
                helios_vault::edit::EDITED,
                Some(&Value::Bool(*edited)),
            );
            library.edit_changed(image);
        }
        if let Some(refusal) = &switched.refused {
            handle.publish("helios", None, io::REFUSED, io::said(&switch, &switched));
            let reason = if refusal.listener == io::SAVE {
                shell.text(
                    Message::new("gui-edit-not-saved", "The edit was not saved: { $error }")
                        .with("error", refusal.reason.clone()),
                )
            } else {
                refusal.reason.clone()
            };
            return Err(reason);
        }
        self.editing = None;
        if switch.from.is_some() {
            let mut said = io::said(&switch, &switched);
            // Closed with none after it: what follows the image open
            // follows that, once. An image asked passes `image.opened`
            // once loaded.
            if to.is_none() {
                said["followed"] = json!(io::follow(&*bus, io::Shown::default()).ran);
            }
            handle.publish("helios", None, io::CLOSED, said);
        }
        Ok(())
    }

    /// The order `image.open`'s and `image.close`'s listeners run in on
    /// the shell's bus.
    pub fn darkroom_order(&mut self, shell: &Shell) -> String {
        let bus = self.listen_darkroom(shell);
        crate::image_open::order(&*bus)
    }

    /// Registers `image.open` / `image.close`'s listeners on the shell's
    /// bus, once: `edit.save` on the edit lent while the request passes
    /// (its step written through the node and answered inside the pass),
    /// `history.scope` on the shell's value store and snapshot book. The
    /// bus.
    fn listen_darkroom(&mut self, shell: &Shell) -> Arc<dyn egui_pop::api::bus::bus_contract::Bus> {
        use crate::image_open as io;
        let bus = shell.app().handle().bus();
        if self.darkroom.as_ref().is_some_and(|b| Arc::ptr_eq(b, &bus)) {
            return bus;
        }
        let (desk, values, node) = (self.desk.clone(), shell.values().clone(), self.node.clone());
        let book = shell.snapshots().clone();
        let saved = io::listen_local(&*bus, io::SAVE, move |switch, switched| {
            let mut desk = held(&desk);
            let Some(e) = desk.as_mut() else {
                return Ok(());
            };
            let started = std::time::Instant::now();
            switched.saved = save_now(e, &values, &node, switch.at)?;
            // The snapshots pending at the step just saved are pinned and
            // kept now: `history.scope` clears the book next.
            keep_snapshots_now(
                e,
                &values,
                &book,
                &node,
                SAVE_WAIT.saturating_sub(started.elapsed()),
            )
        });
        let (values, snapshots) = (shell.values().clone(), shell.snapshots().clone());
        let scoped = io::listen_local(&*bus, io::SCOPE, move |switch, _| {
            // The next image's values take this one's paths: its steps
            // must not be undone into them, nor its snapshots restored.
            // They are parked under the image, back when it opens again.
            // The workspace's steps (graph edits) are not the image's:
            // they stay.
            let mut store = held(&values);
            match &switch.from {
                Some(image) => store.park_image(image),
                None => store.leave_image(),
            }
            drop(store);
            crate::edit_snapshots::lock(&snapshots).clear();
            Ok(())
        });
        // The followers of `image.opened` / `image.closed`, each on its
        // own state.
        let snapshots = shell.snapshots().clone();
        let book = io::listen_follower_local(&*bus, io::SNAPSHOTS, move |shown| {
            let Some(image) = shown
                .image
                .as_deref()
                .and_then(|i| ImageId::from_hex(i).ok())
            else {
                return;
            };
            let mut book = crate::edit_snapshots::lock(&snapshots);
            book.load(image, shown.snapshots.clone());
            book.set_saved(shown.saved.clone());
        });
        let values = shell.values().clone();
        let marks = io::listen_follower_local(&*bus, io::MARKS, move |shown| {
            if shown.image.is_some() {
                crate::mask_tree::restore_marks(&mut held(&values), &shown.marks);
            }
        });
        let workshop = shell.listen_workshop_photo(&*bus);
        // Last, once the image's values, marks included, are loaded: its
        // parked steps come back onto them.
        let (values, node, asked) = (
            shell.values().clone(),
            self.node.clone(),
            self.asked.clone(),
        );
        let resumed = io::listen_follower_local(&*bus, io::HISTORY, move |shown| {
            let Some(image) = &shown.image else {
                return;
            };
            if held(&values).resume_image(image) {
                return;
            }
            // No line parked (a restart, a crash): the one its versions
            // say, rebuilt from their step markers. Read off the frame
            // (the node's history read took over 10 ms of `image.opened`'s
            // 4 ms budget), installed when it is answered while the image
            // is still open ([`Persist::resume_history`]).
            let pending = node.call(
                helios_node_core::library::EDIT_HISTORY,
                json!({ "image": image }),
            );
            let ask = Asked::History {
                image: image.clone(),
                unedited: shown.unedited.clone(),
            };
            held(&asked).push((ask, pending));
        });
        for e in [saved, scoped, book, marks, workshop, resumed]
            .into_iter()
            .filter_map(Result::err)
        {
            log::error!(target: "helios", "{}: {e}", io::OPEN);
        }
        self.darkroom = Some(bus.clone());
        bus
    }

    /// The edit being saved, if an image is open.
    pub fn session(&self) -> Option<&EditSession> {
        self.editing.as_ref().map(|e| &e.session)
    }

    /// Whether the edit open is marked unsaved: its last save failed, and
    /// it is saved again at the next frame or switch.
    pub fn unsaved(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| e.unsaved)
    }

    /// Why the edit open is not saved (its last save's failure), while it
    /// is not: what the quit's `helios.quit.unsaved` listener refuses
    /// with ([`Shell::set_unsaved_edit`], said at each frame).
    pub fn unsaved_reason(&self) -> Option<String> {
        self.editing
            .as_ref()
            .filter(|e| e.unsaved)
            .map(|e| e.failed.clone().unwrap_or_else(|| "its save failed".into()))
    }

    /// "Save" chosen before quitting ([`Shell::take_save_retry`]):
    /// the edit open saved now, its answer waited for, then the quit asked
    /// again: saved, it goes; failed again, the question is asked again.
    fn retry_save_on_quit(&mut self, shell: &mut Shell, now: f64) {
        if !shell.take_save_retry() {
            return;
        }
        self.settle_edits(shell);
        let (values, node) = (shell.values().clone(), self.node.clone());
        if let Some(e) = &mut self.editing {
            match save_now(e, &values, &node, now) {
                Ok(Some((image, edited))) => {
                    let mut library = shell.library_mut();
                    library.show_field(
                        &image,
                        helios_vault::edit::EDITED,
                        Some(&Value::Bool(edited)),
                    );
                    library.edit_changed(&image);
                }
                Ok(None) => {}
                Err(why) => {
                    log::warn!(target: "helios::quit", "the edit's save failed again: {why}");
                }
            }
        }
        shell.set_unsaved_edit(self.unsaved_reason());
        shell.quit_again();
    }

    /// Reads the metadata templates once, writes them back each time they
    /// change (a library document through the node, outside the
    /// library's history), and reads the capture details the Metadata
    /// section shows.
    fn keep_templates(&mut self, shell: &mut Shell) {
        use helios_vault::meta::{TEMPLATES_KEY, TEMPLATES_NS};
        if let Some(image) = shell.library_mut().take_exif_wanted() {
            let pending = self.node.call(
                "library.fields.get",
                json!({ "images": [image], "fields": helios_vault::capture::NAMES }),
            );
            held(&self.asked).push((Asked::Exif(image), pending));
        }
        if shell.library_mut().take_templates_wanted() {
            let pending = self.node.call(
                "library.documents.get",
                json!({ "ns": TEMPLATES_NS, "key": TEMPLATES_KEY }),
            );
            held(&self.asked).push((Asked::Templates, pending));
        }
        if shell.library_mut().take_synonyms_wanted() {
            let pending = self
                .node
                .call(helios_node_core::library::KEYWORDS_SYNONYMS_GET, json!({}));
            held(&self.asked).push((Asked::Synonyms, pending));
        }
    }

    /// Reads the Library's pinned and recent filters once, and writes
    /// them back each time they change (`crate::recent_filters`): a
    /// library document, outside the library's history. Both go through
    /// the node: the read is shown at a coming frame, the write is sent
    /// in its turn with the library's other writes.
    fn keep_filter_history(&mut self, shell: &mut Shell) {
        use crate::recent_filters::{KEY, NS};
        if shell.library_mut().take_filter_history_wanted() {
            let pending = self
                .node
                .call("library.documents.get", json!({ "ns": NS, "key": KEY }));
            held(&self.asked).push((Asked::FilterHistory, pending));
        }
        // Not written over the stored one before it is read.
        let reading = held(&self.asked)
            .iter()
            .any(|(asked, _)| matches!(asked, Asked::FilterHistory));
        if reading {
            return;
        }
        let write = shell.library_mut().take_filter_history_write();
        if let Some(history) = write {
            held(&self.writes).push_back(Write::Document {
                ns: NS,
                key: KEY,
                document: Some(history.to_json()),
            });
        }
    }

    /// Sends the album changes the library asked to the node, each one
    /// step of the library's history once answered ([`Persist::written`]);
    /// reads the albums when the Library wants them (an album changed,
    /// or `library.changed`'s `library.albums`: an import, an undo, a
    /// redo).
    fn edit_albums(&mut self, shell: &mut Shell) {
        self.keep_filter_history(shell);
        self.read_albums_if_wanted(shell);
        self.read_trash_if_wanted(shell);
    }

    /// Asks the node the albums and the quick collection when the
    /// Library wants them.
    fn read_albums_if_wanted(&mut self, shell: &mut Shell) {
        if shell.library_mut().take_albums_wanted() {
            let pending = self.node.call("library.albums.list", json!({}));
            held(&self.asked).push((Asked::Albums, pending));
        }
    }

    /// Asks the node the Library trash when the Trash view wants it read
    /// (at start, on its mode chosen, after a delete, a restore or a
    /// purge): Explore shows while the trash holds photos.
    fn read_trash_if_wanted(&mut self, shell: &mut Shell) {
        if shell.library_mut().take_trash_wanted() {
            let pending = self
                .node
                .call(helios_node_core::library::TRASH_LIST, json!({}));
            held(&self.asked).push((Asked::TrashList, pending));
        }
    }

    /// Writes what the user changed and shows what other writers did;
    /// `now` is the time in seconds (since the epoch for a real clock).
    pub fn frame(&mut self, shell: &mut Shell, now: f64) {
        // The asks made while the panels drew, heard: drained after the
        // drawing by the application already; here for a host that asked
        // outside a pass (a test, a command run between frames).
        self.listen_asks(shell);
        shell.app().handle().drain_asks();
        self.retry_save_on_quit(shell, now);
        if let Some(e) = &mut self.editing {
            e.session.set_meta(shell.session_meta());
        }
        self.save_edit(shell, now);
        self.follow_turns(shell);
        self.write_sessions(shell);
        self.pin_snapshots(shell);
        self.ask_versions(shell);
        self.keep_templates(shell);
        self.pump(shell);
        // A view's results shown another way (thumbnails, list, a
        // size): kept with that view in the workspace.
        let changes = shell.library_mut().take_results_changes();
        for (gallery, results) in changes {
            // Another Library view keeps them in its own state, with
            // the layout (`library_views`).
            if crate::library_views::is_view(&gallery) {
                continue;
            }
            if let Err(e) = shell.keep_library_results(&gallery, results) {
                log::warn!(target: "helios", "library results not kept: {e}");
            }
        }
        // The library sorted another way: read again in that order.
        if shell.library_mut().take_resort() {
            self.ask_fill(shell, false);
        }
        // The folders tree: the node's tree service's snapshots, as the
        // read kernel holds them now (read in the background when out of
        // date), mapped once each is new. Never counted here, and never
        // asked while the gallery is read: its first ask starts the
        // service's first scan, which waits for the grid's idle time.
        if held(&self.reads.filling).is_none() && self.searching.is_empty() {
            let mut library = shell.library_mut();
            library.attach_trees(self.trees.clone());
            library.follow_trees();
        }
        // The Folders mode shows: every virtual folder, counted.
        if shell.library_mut().take_vfolders_wanted() {
            let pending = self.node.call(
                helios_library::vfolders::LIST,
                json!({ "all": true, "photos": true }),
            );
            held(&self.asked).push((Asked::VFolders, pending));
        }
        self.edit_albums(shell);
        // A scope or filters changed while the panels drew: said on the
        // bus, its listeners' queries asked with the grid's.
        shell.library_scope_news();
        let queries = shell.library_mut().take_queries();
        for asked in queries {
            // Said on the bus with its id first (`library.fill`): a new
            // selection empties its grid there, whatever the source's
            // latency, and only this query's answer is shown.
            shell.library_fill(&asked.gallery, asked.id, asked.fresh);
            let crate::library::AskedQuery {
                gallery, id, query, ..
            } = asked;
            // How many photos carry each value of each facet, then the
            // photos it takes, read through the node on a thread of its
            // own: a coming frame shows them in the gallery that asked. A
            // newer query of a gallery replaces one still running, whose
            // answer is not shown.
            let rule = shell.library().facet_rule().cloned();
            let reader = self.reader.clone();
            let (tell, told) = std::sync::mpsc::channel();
            let running = spawn("helios-library-search", move || {
                // The host gone, its progress goes unread.
                search(&reader, &query, rule.as_ref(), &|t| {
                    let _ = tell.send(t);
                })
            });
            self.searching.retain(|s| s.gallery != gallery);
            self.searching.push(Searching {
                gallery,
                query: id,
                answer: running,
                told,
            });
        }
        self.hear(shell);
        // What a quit asks about: an edit whose save failed.
        shell.set_unsaved_edit(self.unsaved_reason());
    }

    /// Shows what the vault's events say changed: a field in place; what
    /// they and the desktop say changed in the library, passed once
    /// through `library.changed` ([`Persist::library_changed`]).
    fn hear(&mut self, shell: &mut Shell) {
        use crate::library_changed::{BY_VAULT, Change, Kind};
        let mut change = Change::default();
        while let Ok((kind, by)) = self.changes.1.try_recv() {
            change.add(kind, by);
        }
        while let Ok(event) = self.events.try_recv() {
            if event.kind == <helios_node_core::trees::Changed as helios_core::Event>::KIND {
                // A tree read through the kernel is read again.
                self.trees.event(event.kind);
            } else if let Some(kind) = Kind::of_event(event.kind) {
                change.add(kind, BY_VAULT);
            } else if event.kind
                == <helios_node_core::nodes::ThumbsArrived as helios_core::Event>::KIND
            {
                if let Some(photos) = event.payload["photos"].as_array() {
                    self.thumbs_arrived
                        .extend(photos.iter().filter_map(|p| p.as_str().map(str::to_string)));
                }
            } else if event.kind == "helios.vault.field_changed" {
                let p = &event.payload;
                if let (Some(image), Some(field)) = (p["image"].as_str(), p["field"].as_str()) {
                    // A turn of a photo with a write still to come: the
                    // library shows the turn asked already, and that
                    // write's read back shows what the vault keeps (two
                    // quick turns never show the first one again).
                    if field == ROTATION && self.writes_coming().contains(image) {
                        continue;
                    }
                    let new = Some(&p["new"]).filter(|v| !v.is_null());
                    shell.library_mut().show_field(image, field, new);
                }
            }
        }
        // Said by the desktop meanwhile (an import's end heard on
        // another thread): the same change.
        while let Ok((kind, by)) = self.changes.1.try_recv() {
            change.add(kind, by);
        }
        if !change.is_empty() {
            self.library_changed(shell, change);
        }
    }

    /// Keeps the workshop sessions' records the desktop wrote, and drops
    /// those it ended unkept.
    /// Each is sent to the node in its turn with the library's other
    /// writes (`library.workshop.sessions.set`).
    fn write_sessions(&mut self, shell: &mut Shell) {
        for (id, record) in shell.take_session_writes() {
            held(&self.writes).push_back(Write::Session(id, record));
        }
    }

    /// Drops the workshop sessions a former run left unkept (it ended
    /// before their session did): a session is kept only when the user
    /// says so (or, later, when it is generalised). Waits for the node:
    /// for a thread of its own ([`drop_unkept_sessions`]).
    pub fn drop_unkept_sessions(&self) -> Result<usize, String> {
        drop_unkept_sessions(&self.node)
    }

    /// Saves the edit when the value store committed a step, or while a
    /// gesture goes on, every [`FLUSH_SECONDS`].
    fn save_edit(&mut self, shell: &mut Shell, now: f64) {
        let Some(e) = &mut self.editing else {
            return;
        };
        let step = {
            let store = shell.values().lock().expect("value store lock");
            next_step(e, &store, now, false)
        };
        // Written by the node in its turn, off the UI thread; its answer
        // is picked up at a coming frame ([`Persist::written`]).
        if let Some(step) = step {
            held(&self.writes).push_back(Write::Edit(Box::new(step)));
        }
    }

    /// A step of an edit answered: the image's renders made again once a
    /// gesture ended; refused, the session goes back to what the node
    /// wrote, the steps made after it dropped.
    fn edit_written(
        &mut self,
        shell: &mut Shell,
        step: EditStep,
        answer: Result<Value, helios_inspect::rpc::Error>,
    ) {
        let image = step.version.image;
        let editing = self.editing.as_mut().filter(|e| e.session.image() == image);
        match answer {
            Ok(_) => {
                // Its thumbnails (the Library, the filmstrip) say whether
                // it is edited, as the vault now keeps it.
                shell.library_mut().show_field(
                    &image.hex(),
                    helios_vault::edit::EDITED,
                    Some(&Value::Bool(step.edited)),
                );
                if let Some(e) = editing {
                    e.confirmed = step.after;
                }
                // Renders of the image's head version are made again once
                // a gesture ends, not at each save while it goes (a drag).
                if !step.in_progress {
                    shell.library_mut().edit_changed(&image.hex());
                }
            }
            Err(err) => {
                if let Some(e) = editing {
                    e.session = e.confirmed.clone();
                    e.unsaved = true;
                    e.failed = Some(err.message.clone());
                }
                held(&self.writes)
                    .retain(|w| !matches!(w, Write::Edit(s) if s.version.image == image));
                shell.notify(
                    Level::Error,
                    Message::new("gui-edit-not-saved", "The edit was not saved: { $error }")
                        .with("error", err.message),
                );
            }
        }
    }
}

/// The step to save of the edit `e`, from the value store: a step when
/// the store committed one; while a gesture goes on, one every
/// [`FLUSH_SECONDS`] (`force`: at once); none when nothing changed.
fn next_step(
    e: &mut Editing,
    store: &helios_values::Store,
    now: f64,
    force: bool,
) -> Option<EditStep> {
    let at = now.max(0.0) as u64;
    let (committed, label, origin, gesture, current, edited, replayed) = {
        let mut modules: BTreeMap<String, (String, Params)> = BTreeMap::new();
        for (path, entry) in store.list("node/") {
            let Some((node, param)) = path
                .strip_prefix("node/")
                .and_then(|rest| rest.rsplit_once('/'))
            else {
                continue;
            };
            // A node or a parameter the network no longer has is kept
            // in the store for an undo, never saved.
            if let Some((module, params)) = e.modules.get(node)
                && params.contains(param)
            {
                modules
                    .entry(node.to_string())
                    .or_insert_with(|| (module.clone(), Params::new()))
                    .1
                    .set(param, entry.value.clone());
            }
        }
        let mut current = edit::from_modules(&modules);
        // The modules bypassed, marked on their entries.
        let bypassed: BTreeSet<String> = store
            .list(helios_values::BYPASS)
            .into_iter()
            .filter(|(_, e)| e.value.as_bool() == Some(true))
            .filter_map(|(p, _)| p.strip_prefix(helios_values::BYPASS).map(String::from))
            .filter(|n| e.modules.contains_key(n))
            .collect();
        edit::mark_bypassed(&mut current, &bypassed);
        // The Masks panel's labels and locks, kept with the edit.
        let marks = crate::mask_tree::marks(store);
        if !marks.is_empty() {
            current["marks"] = Value::Object(marks);
        }
        let gesture = store
            .open_gesture()
            .zip(store.open_gesture_origin())
            .map(|(label, origin)| (label.to_string(), who(origin)));
        (
            store.committed(),
            store.last_committed().to_string(),
            store.last_origin().map_or_else(|| WHO.to_string(), who),
            gesture,
            current,
            crate::edit_marks::Marks::read(store).edited(),
            // An undo or a redo (a jump ends with one): marked so in the
            // version, for the history rebuilt after a restart.
            if store.last_replayed() {
                Some(if store.last_committed().starts_with("undo ") {
                    StepKind::Undo
                } else {
                    StepKind::Redo
                })
            } else {
                // A change amending the open step (#5258 R7), saved
                // once already: marked so, the rebuilt history folds it
                // into that step. Not saved yet, it is a step of its own.
                store
                    .amended_since()
                    .is_some_and(|since| since <= e.committed)
                    .then_some(StepKind::Amend)
            },
        )
    };
    let step = if committed == e.committed {
        if let Some((gesture, by)) = gesture {
            e.gesture = Some((gesture.clone(), by.clone()));
            let since = *e.flushed_at.get_or_insert(now);
            if now - since < FLUSH_SECONDS && !force {
                return None;
            }
            e.flushed_at = Some(now);
            e.session.step_in_progress(current, &gesture, &by, at)
        } else {
            e.flushed_at = None;
            // A gesture ended with no step: cancelled. If it was
            // saved in progress, the values it put back are saved.
            let (gesture, by) = e.gesture.take()?;
            if !e.session.in_progress() {
                return None;
            }
            e.session.mark(StepKind::Cancel);
            e.session
                .step(current, &format!("{gesture} (cancelled)"), &by, at)
        }
    } else {
        e.committed = committed;
        e.flushed_at = None;
        e.gesture = None;
        if let Some(kind) = replayed {
            e.session.mark(kind);
        }
        e.session.step(current, &label, &origin, at)
    };
    e.unsaved = false;
    e.failed = None;
    step.map(|version| EditStep {
        version,
        in_progress: e.session.in_progress(),
        edited,
        after: e.session.clone(),
    })
}

/// Pins the snapshots of `e`'s image taken at the step its saved edit
/// holds (once everything committed is saved and no gesture goes on):
/// the image and its pinned snapshots, when the vault must keep them
/// again.
fn pin_book(
    e: &Editing,
    values: &Arc<Mutex<helios_values::Store>>,
    book: &crate::edit_snapshots::Shared,
) -> Option<(ImageId, Vec<helios_vault::snapshots::Snapshot>)> {
    use crate::edit_snapshots::{Pin, head_step};
    let image = e.session.image();
    let (step, committed, settled) = {
        let store = held(values);
        let settled =
            !e.unsaved && store.open_gesture().is_none() && store.committed() == e.committed;
        (head_step(&store), store.committed(), settled)
    };
    let mut book = crate::edit_snapshots::lock(book);
    if book.image() != Some(image) {
        return None;
    }
    let pin = e.session.head().map_or(Pin::Unedited, Pin::Version);
    book.settle(settled.then_some((step, committed, pin)));
    book.take_dirty().then(|| (image, book.pinned()))
}

/// `edit.save`, once the edit is saved: the snapshots pending at the step
/// it holds pinned, and the image's pinned snapshots kept through `node`,
/// its answer waited for up to `wait` (the image is about to be left, its
/// book cleared).
///
/// # Errors
/// The node refused them (or did not answer): the book stays to be kept
/// again; the reason, in words.
fn keep_snapshots_now(
    e: &Editing,
    values: &Arc<Mutex<helios_values::Store>>,
    book: &crate::edit_snapshots::Shared,
    node: &Client,
    wait: std::time::Duration,
) -> Result<(), String> {
    let Some((image, pinned)) = pin_book(e, values, book) else {
        return Ok(());
    };
    let (method, params) = Write::Snapshots(image, pinned).call();
    let answer = node.call(method, params).wait_timeout(wait);
    match answer {
        Some(Ok(_)) => Ok(()),
        failed => {
            crate::edit_snapshots::lock(book).keep_again();
            Err(match failed {
                Some(Err(err)) => format!("its snapshots: {}", err.message),
                _ => "its snapshots: the library did not answer in time".to_string(),
            })
        }
    }
}

/// How long `edit.save` waits for the node to answer a step.
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
// A save that ends within its own wait is never counted late by the bus
// (a late `edit.save` refuses the switch).
const _: () = assert!(SAVE_WAIT.as_secs() < crate::image_open::SAVE_DEADLINE.as_secs());

/// `edit.save`: the step of the edit `e` not saved yet written through
/// `node`, its answer waited for (the image is about to be left). Written,
/// the image and whether its edit changes it; nothing to save, none.
///
/// # Errors
/// The node refused the step (or did not answer): the edit goes back to
/// what the node holds, marked unsaved, and the node's reason.
fn save_now(
    e: &mut Editing,
    values: &Arc<Mutex<helios_values::Store>>,
    node: &Client,
    now: f64,
) -> Result<Option<(String, bool)>, String> {
    // A save that failed before: the edit shown is saved again, as a step.
    if e.unsaved {
        e.committed = u64::MAX;
    }
    let step = next_step(e, &held(values), now, true);
    let Some(step) = step else {
        return Ok(None);
    };
    let (image, edited) = (step.version.image.hex(), step.edited);
    let write = Write::Edit(Box::new(step));
    let (method, params) = write.call();
    let answer = node
        .call(method, params)
        .wait_timeout(SAVE_WAIT)
        .unwrap_or_else(|| {
            Err(helios_inspect::rpc::Error::new(
                -32603,
                "the library did not answer within 30 s",
            ))
        });
    match (answer, write) {
        (Ok(_), Write::Edit(step)) => {
            e.confirmed = step.after;
            Ok(Some((image, edited)))
        }
        (Err(err), _) => {
            e.session = e.confirmed.clone();
            e.unsaved = true;
            e.failed = Some(err.message.clone());
            Err(err.message)
        }
        (Ok(_), _) => Ok(None),
    }
}

/// The time now, in seconds since the epoch.
fn seconds_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The parameters an edit saves, by node name.
fn saved_params(
    modules: &BTreeMap<String, (String, BTreeSet<String>)>,
) -> BTreeMap<String, BTreeSet<String>> {
    modules
        .iter()
        .map(|(node, (_, params))| (node.clone(), params.clone()))
        .collect()
}

/// The module each module node of `graph` runs, and its parameters, by
/// node name.
fn modules_of(graph: &Graph) -> BTreeMap<String, (String, BTreeSet<String>)> {
    graph
        .ids()
        .filter_map(|id| {
            let manifest = graph.manifest(id).ok()??;
            let params = manifest.params.iter().map(|p| p.name.clone()).collect();
            Some((graph.name(id).ok()?.to_string(), (manifest.name, params)))
        })
        .collect()
}
