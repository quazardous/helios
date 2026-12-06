//! The library: the vault's images in egui-pop's photo library widgets (the
//! Library panel's thumbnail grid, the Filmstrip, the Compare panel), with
//! their rating, flag (picked or rejected), colour labels and tags.
//!
//! The shell does not hold the vault: the host gives it the images
//! ([`Shell::set_library`](crate::Shell::set_library)) and their stacks
//! ([`Library::set_stacks`]), sends their thumbnails as they are read (from
//! any thread, through [`Library::thumbnails`]: the embedded previews of
//! raws, each burst of them waking an idle window once), and applies what the user changes. A mark
//! (a rating, a flag, a colour label, a tag, a paste of marks) is asked
//! of the vault as a group edit (`library.meta.set`), one step of the
//! library's history that Ctrl+Z undoes. The shown values change at once;
//! the host puts back what the vault holds ([`Library::show_field`]) when
//! a write ends or fails, or another writer changes a field.
//!
//! Every mark goes through egui-pop's library steps (`library.rate`,
//! `library.flag`, `library.label`, `library.tag`), whether it comes from
//! the grid's culling keys, the marks bar, a Helios command (`helios.vault.*`, the
//! keys a profile or a template binds) or an agent's `library.*` command:
//! a plugin may veto or redirect it, and what ran is what is written.
//!
//! A change says what the user did, never "here is my copy": a colour
//! label or a tag is added or removed, so one another writer put on
//! meanwhile stays, and a reject is a field of its own, so taking it back
//! keeps the stars.
//!
//! The search field's filter becomes a vault query (rating, labels, flags,
//! tags, and dates as capture days; [`query_of`]), run by the host
//! ([`Library::take_queries`], [`Library::set_matches`]); its words are
//! matched here, on the names and tags the library holds.
//!
//! Each photo's backups (`helios_storage::strategy::statuses`, read once
//! per refresh: [`Library::set_backups`]) show as a badge when the library
//! has a strategy ([`BackupMark`]: backed up, short, unverified, no
//! backup), and the search field takes `backup:met`, `backup:short`
//! (short or unverified), `backup:unverified` and `backup:none`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SendError, Sender, channel};
use std::sync::{Arc, OnceLock};

use egui::{Color32, ColorImage, TextureHandle, Ui};
use egui_pop::api::AppHandle;
use egui_pop::api::bus::drag::{self, Seen};
use egui_pop::core::icon::{IconWidget, Source as IconSource, Tone as IconTone};
use egui_pop::core::tooltip::TooltipExt as _;
use egui_pop::core::ui::{TextRole, UiPop as _};
use egui_pop::core::widgets;
use helios_ui::{Action, Scroll};

use crate::thumb_textures::{Pass, Resident, Turnable};
use egui_pop::views::library::compare::{CompareView, Intent, Pane};
use helios_node_core::photo_access::Reason;
use helios_node_core::photo_access::scheduler::{Direction, Visible};

/// The Compare surface's name.
const COMPARE_SURFACE: &str = "helios.compare";

use crate::comparison::Comparison;
use egui_pop::views::library::filter::{AppChip, Filter, SearchEvent, SearchField, Suggestion};
use egui_pop::views::library::grid;
use egui_pop::views::library::marks::{ColorLabels, FlagToggle, RatingStars};
use egui_pop::views::library::tags::TagInputState;
use egui_pop::views::library::{
    Badge, Change as Mark, ColorLabel, CullAction, CullKeymap, Flag, LibraryItems, Marks, Signal,
    Stack, Thumb, ThumbGrid, ThumbSource, Tone as BadgeTone, change,
};
use helios_core::{Image, Message, Region};

use crate::head_render::HeadRender;
use helios_template::ResultsMode;
use helios_vault::capture::CAPTURED;
use helios_vault::cull;
pub use helios_vault::fields::Op;
use helios_vault::fields::{
    COPYRIGHT, CREATOR, DESCRIPTION, LABELS as LABELS_FIELD, PICKED, Query, RATING, REJECTED,
    ROTATION, TAGS, TITLE,
};
use serde_json::{Value, json};

mod advanced;
mod batch;
mod cells;
pub mod commander;
mod details;
pub mod explorer;
pub(crate) mod file_ops;
pub mod folder_terms;
mod gallery;
mod grouping;
mod keywords;
mod metadata;
mod pairing;
pub mod path_tree;
mod regenerate;
pub mod scope;
mod search_keys;
mod sources;
pub mod suggest;
pub mod trash_view;
mod versions;

/// The batch a change was asked in, if any
/// ([`crate::library_history::Group`]).
pub type Batch = Option<crate::library_history::Group>;

pub use batch::{
    CopiedMarks, DELETE_REJECTED_COMMAND, MARK_KINDS, MARKS_COPY_COMMAND, MARKS_PASTE_COMMAND,
    PasteMode, REMOVE_COMMAND, RESET_ROTATION_COMMAND, ROTATE_LEFT_COMMAND, ROTATE_RIGHT_COMMAND,
    SELECT_COMMAND, SELECT_INVERT_COMMAND, SELECT_NONE_COMMAND, SELECT_SIMILAR_COMMAND, Similar,
    TRASH_COMMAND, TrashAsk, Turn,
};
pub use batch::{DUPLICATE_COMMAND, DUPLICATE_ORIGINAL_COMMAND, SAVE_METADATA_COMMAND};
pub use batch::{
    MARKS_LIST, MenuEntry, SELECT_LIST, SIMILAR_LIST, SIMILAR_MENU, marks_entries, select_entries,
    similar_entries,
};
pub use explorer::BROWSE_COMMAND;
pub use file_ops::{
    FIND_MISSING_FOLDER_COMMAND, FilesAction, FilesAsk, MOVE_TO_FOLDER_COMMAND,
    RENAME_FILES_COMMAND,
};
pub use gallery::{
    DETAILS_PANEL, EXPLORE_PANEL, EXPLORER, Explorer, FILTERS_PANEL, Gallery, GalleryOptions,
    MAIN_GALLERY, OLD_WINDOW_GALLERY, Parts, RESULTS_PANEL, SearchMode, SourcesPlace, Waiting,
    auto_advance_of, explorer_of, gallery_of, set_auto_advance, set_view, view_of,
};
pub use grouping::{GROUP_COMMAND, STACK_TOP_COMMAND, StackAsk, UNGROUP_COMMAND};
pub use keywords::{
    DraggedKeyword, KEYWORD_ADD_COMMAND, KEYWORD_COMMAND, KEYWORD_LIST_COMMAND,
    KEYWORD_MERGE_COMMAND, KEYWORD_REMOVE_COMMAND, KEYWORD_RENAME_COMMAND,
    KEYWORD_SYNONYMS_COMMAND, KeywordAsk, KeywordReferences,
};
pub use metadata::{
    META_GET_COMMAND, META_SET_COMMAND, MetaEdit, MetaWhat, TEMPLATE_APPLY_COMMAND,
    TEMPLATE_DELETE_COMMAND, TEMPLATE_LIST_COMMAND, TEMPLATE_SAVE_COMMAND, Template,
};
pub use pairing::{PAIR_COMMAND, PairAsk, UNPAIR_COMMAND};
pub use regenerate::{REGENERATE_CATEGORY, REGENERATE_COMMAND};
pub use search_keys::{SearchKey, SearchKeys, Term as KeyTerm, ValueText, Values as KeyValues};
pub use trash_view::{EMPTY_TRASH_COMMAND, RESTORE_COMMAND};

/// A gallery's vault query for the host to run
/// ([`Library::take_queries`]), with its own id: said on the bus when
/// asked (`helios.library.fill`), named by its answer
/// (`helios.library.filled`).
#[derive(Clone, Debug)]
pub struct AskedQuery {
    /// The gallery it is for (`main`, a Library view's id); with
    /// [`scope::FILTERS_QUERY`] after it, the gallery's filters alone
    /// (Explore's counts).
    pub gallery: String,
    /// Its id, new for each query asked.
    pub id: u64,
    pub query: Query,
    /// A new selection (the filter or scope changed), not the same one
    /// read again: the grid empties until it is answered.
    pub fresh: bool,
}
pub use versions::{REMOVE_VERSION_COMMAND, VersionAsk, VersionHead, VersionSink};

/// The library's name in egui-pop's steps and commands (`library` in
/// their arguments).
pub const LIBRARY: &str = "helios.library";

/// What the search field's box holds beside its text (its icon, its "+"
/// and their spacing), so the bar can give the text what is left.
const SEARCH_BESIDE: f32 = 72.0;

/// What the search field's box holds beside its text when the text may
/// be cleared: the × button and its spacing.
const SEARCH_CLEAR: f32 = 28.0;

/// The width the search field's text takes in a column: the line's,
/// less its box's icon, +, × and the Advanced button (`advanced`, its
/// words) beside it; in a column too narrow for that, the field's
/// narrow width (220 points at most), the button going under it.
fn search_width(ui: &Ui, advanced: &str) -> f32 {
    let spacing = ui.spacing();
    let words = egui::WidgetText::from(advanced)
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        )
        .size()
        .x;
    let button = words + 2.0 * spacing.button_padding.x + spacing.item_spacing.x;
    // A narrow column keeps the field as wide as before, the Advanced
    // button wrapping under it.
    let narrow = (ui.available_width() - SEARCH_BESIDE).clamp(80.0, 220.0);
    (ui.available_width() - SEARCH_BESIDE - SEARCH_CLEAR - button).max(narrow)
}

/// The most rows the completion list offers for a `folder:` value.
const FOLDER_OFFERS: usize = 12;

/// How long a new selection's empty grid waits before its loader
/// shows, in seconds: a quick source (this computer) shows none.
const WAIT_DELAY: f64 = 0.15;

/// Why a new selection's empty grid waits, its loader's tooltip and
/// accessible name: the node it waits on (`None`: this computer).
fn waiting_words(node: Option<&NodeNote>) -> Message {
    match node {
        Some(n) => Message::new("gui-library-waiting-on-node", "Waiting on { $node }")
            .with("node", n.name.as_str()),
        None => Message::new("gui-library-waiting-here", "Waiting on this computer"),
    }
}

/// How many times wider than tall a Filters panel is to be drawn as a
/// bar: docked above the Results across the window, not a side panel's
/// column made short by a small window.
const BAR_SHAPE: f32 = 2.0;

/// Whether a Filters panel of `size` is drawn as a bar (one line) rather
/// than a column: it is at least [`BAR_SHAPE`] times as wide as tall.
fn is_bar_shaped(size: egui::Vec2) -> bool {
    size.y.is_finite() && size.y > 0.0 && size.x >= BAR_SHAPE * size.y
}

/// The command turning culling's auto-advance on or off in the gallery
/// the user works in.
pub const AUTO_ADVANCE_COMMAND: &str = "vault.autoAdvance";

/// The zooms the Results' view menu offers, as thumbnails per row, the
/// smallest first: one per row fills the view.
const PER_ROW_CHOICES: [u32; 5] = [8, 5, 3, 2, 1];

/// The name of a zoom of so many thumbnails per row in the view menu.
fn per_row_name(per_row: u32) -> Message {
    Message::new("gui-library-view-per-row", "Thumbnails, { $count } per row")
        .with("count", per_row)
}

/// The labels, in the order darktable gives them F1 to F5.
/// The keys the grid and the filmstrip read themselves: the thumbnails'
/// size only. The culling keys are the keymap's alone (`crate::keys`),
/// scoped by their `when`, so a key the user takes away stays away.
fn grid_keys() -> CullKeymap {
    let mut keys = CullKeymap::lightroom();
    keys.bindings
        .retain(|(_, a)| matches!(a, CullAction::ZoomIn | CullAction::ZoomOut));
    keys
}

pub const LABELS: [&str; 5] = ["red", "yellow", "green", "blue", "purple"];

/// How long a frame may spend reading the thumbnail cache for the cells
/// it drew without a texture: about a frame at 60 Hz. A 256 px entry
/// decodes in about a millisecond, so a screen of cells is read in one or
/// two frames.
pub const WARM_FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(12);

/// Reads `ids` from `cache` on a few threads (never waiting for its
/// folder's listing), each taking the next id until `budget` is spent:
/// the thumbnails found, the ids the cache has no current entry for (for
/// the pool), and those not reached, in order.
pub fn read_cached(
    cache: &helios_thumbs::ThumbCache,
    ids: Vec<String>,
    budget: std::time::Duration,
) -> (Vec<(String, helios_thumbs::Rgb8)>, Vec<String>, Vec<String>) {
    use std::sync::atomic::AtomicUsize;
    if !cache.listed() {
        // Its listing still runs on the pool's threads: the pool reads them.
        return (Vec::new(), ids, Vec::new());
    }
    let deadline = std::time::Instant::now() + budget;
    let next = AtomicUsize::new(0);
    let threads = helios_thumbs::workers().min(ids.len());
    let mut results: Vec<Option<Option<helios_thumbs::Rgb8>>> = Vec::new();
    std::thread::scope(|scope| {
        let work = || {
            let mut got = Vec::new();
            loop {
                if std::time::Instant::now() >= deadline {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(id) = ids.get(i) else { break };
                got.push((
                    i,
                    cache.try_get(&helios_thumbs::key_of(id), helios_thumbs::SMALL),
                ));
            }
            got
        };
        let helpers: Vec<_> = (1..threads).map(|_| scope.spawn(work)).collect();
        let mut all = work();
        for h in helpers {
            all.extend(h.join().unwrap_or_default());
        }
        results = (0..ids.len()).map(|_| None).collect();
        for (i, r) in all {
            results[i] = Some(r);
        }
    });
    let (mut found, mut missed, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for (id, r) in ids.into_iter().zip(results) {
        match r {
            Some(Some(rgb)) => found.push((id, rgb)),
            Some(None) => missed.push(id),
            None => left.push(id),
        }
    }
    (found, missed, left)
}

/// Where thumbnails are sent, by image id, from any thread: the first one
/// after a frame wakes the window, so previews read while it is idle show
/// without waiting for an input, and a burst of them costs one repaint.
#[derive(Clone)]
pub struct ThumbnailSink {
    sender: Sender<(String, Arrival)>,
    wake: Arc<Wake>,
}

/// What is told the thumbnails wanted (see [`Library::set_on_view`]).
type OnView = dyn Fn(&[String]);

/// What is told what the grid shows (see [`Library::set_on_visible`]).
type OnVisible = dyn Fn(&Visible);

/// The grid's view id in the photo-access layer's declarations
/// (`helios.photo.visible`).
pub const GRID_VIEW: &str = "library.grid";

/// What is asked an image's large thumbnail (see [`Library::set_on_large`]).
type OnLarge = dyn Fn(&str);

/// A thumbnail on its way to the window.
enum Arrival {
    /// In the working space, no larger than [`THUMB`] (see [`small`]).
    Linear(Image),
    /// 8-bit sRGB, as the thumbnail cache holds it.
    Srgb(helios_thumbs::Rgb8),
    /// The cache's large entry (Compare's first paint), 8-bit sRGB.
    Large(helios_thumbs::Rgb8),
    /// No picture to show, and the photo-access layer's reason: its cell
    /// shows the placeholder, with why ([`Library::no_picture`]) unless
    /// its file merely holds no preview.
    Missing(Reason),
}

/// What a sink needs to wake the window.
#[derive(Default)]
struct Wake {
    /// The window's context, known once the library is first drawn: until
    /// then, its first frame takes whatever was sent.
    ctx: OnceLock<egui::Context>,
    /// How the host is told something came in, from any thread (the
    /// desktop says it on its bus: `helios.library.window.news`, whose
    /// listener wakes the window it is drawn in); without one, the
    /// window's context is repainted.
    news: OnceLock<News>,
    /// A thumbnail was sent since the window last took them: a repaint is
    /// already on its way.
    pending: AtomicBool,
}

/// What tells the host something came in (see [`Library::set_news`]).
type News = Box<dyn Fn() + Send + Sync>;

impl Wake {
    /// Something came in: the host told, else the window repainted.
    fn wake(&self) {
        if let Some(news) = self.news.get() {
            news();
        } else if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }
}

impl ThumbnailSink {
    /// Sends a thumbnail; an error once the library is gone.
    ///
    /// # Errors
    /// The thumbnail back when the library no longer exists.
    pub fn send(&self, thumb: (String, Image)) -> Result<(), SendError<(String, Image)>> {
        let (id, image) = thumb;
        self.arrive(id, Arrival::Linear(image))
            .map_err(|SendError((id, a))| match a {
                Arrival::Linear(image) => SendError((id, image)),
                _ => unreachable!("sent as an image"),
            })
    }

    /// Sends an 8-bit sRGB thumbnail (from the thumbnail cache or its
    /// fast read); `false` once the library is gone.
    pub fn send_srgb(&self, id: String, thumb: helios_thumbs::Rgb8) -> bool {
        self.arrive(id, Arrival::Srgb(thumb)).is_ok()
    }

    /// Sends an image's large thumbnail (the cache's 1024 px entry):
    /// Compare draws it until the render of its head version lands;
    /// `false` once the library is gone.
    pub fn send_large(&self, id: String, thumb: helios_thumbs::Rgb8) -> bool {
        self.arrive(id, Arrival::Large(thumb)).is_ok()
    }

    /// Says an image has no picture to show, and why (`why`, the
    /// photo-access layer's reason): its cell shows the placeholder (its
    /// file's type), the reason over it (its node offline, a card
    /// unplugged, its file unreadable; nothing for a file with no
    /// preview), and Compare has its picture fetched from its node when
    /// its file is there; `false` once the library is gone.
    pub fn send_missing(&self, id: String, why: Reason) -> bool {
        self.arrive(id, Arrival::Missing(why)).is_ok()
    }

    fn arrive(&self, id: String, arrival: Arrival) -> Result<(), SendError<(String, Arrival)>> {
        self.sender.send((id, arrival))?;
        if !self.wake.pending.swap(true, Ordering::SeqCst) {
            self.wake.wake();
        }
        Ok(())
    }
}

/// Where renders of images' head versions are sent, from any thread
/// (see [`crate::head_render`]): each wakes the window as a thumbnail
/// does.
#[derive(Clone)]
pub struct HeadSink {
    sender: Sender<HeadRender>,
    wake: Arc<Wake>,
}

impl HeadSink {
    /// Sends a render; ignored once the library is gone.
    pub fn send(&self, render: HeadRender) {
        if self.sender.send(render).is_ok() && !self.wake.pending.swap(true, Ordering::SeqCst) {
            self.wake.wake();
        }
    }
}

/// A render of an image's head version, as a texture.
struct HeadTexture {
    /// The version it shows (hex); none for an image never edited.
    version: Option<String>,
    /// The longest side it was asked at.
    size: u32,
    texture: Turnable,
    /// The edit or the network changed since: rendered again, drawn
    /// until the new one lands.
    stale: bool,
}

/// The renders of images' head versions the Compare panel draws, in
/// place of a raw's embedded preview once each lands.
struct Heads {
    renders: HashMap<String, HeadTexture>,
    /// Renders asked and not back yet, by image: the generation asked at.
    pending: HashMap<String, u64>,
    /// Each image's generation, raised when its edit changes: a render
    /// asked before is stale when it lands.
    generations: HashMap<String, u64>,
    /// Images whose render failed, not asked again until their edit or
    /// the network changes.
    failed: HashSet<String>,
    /// What the host is to render: (image, longest side).
    wanted: Vec<(String, u32)>,
    sender: Sender<HeadRender>,
    receiver: Receiver<HeadRender>,
}

impl Default for Heads {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Heads {
            renders: HashMap::new(),
            pending: HashMap::new(),
            generations: HashMap::new(),
            failed: HashSet::new(),
            wanted: Vec::new(),
            sender,
            receiver,
        }
    }
}

/// The stack an image is in, as the library shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StackOf {
    /// The vault's stack id.
    pub id: String,
    /// The image shown when it is collapsed.
    pub top: String,
    /// How many of its images the library holds.
    pub count: usize,
}

/// An image of the library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The vault's id (hex).
    pub id: String,
    /// What to call it: its file name.
    pub name: String,
    /// 0 to 5 stars.
    pub rating: i64,
    /// Rejected; the stars stay beside it.
    pub rejected: bool,
    /// Picked while culling.
    pub picked: bool,
    pub labels: Vec<String>,
    pub tags: Vec<String>,
    /// Its title, when it has one.
    pub title: Option<String>,
    /// Its description (caption), when it has one.
    pub description: Option<String>,
    /// Who made it, when said.
    pub creator: Option<String>,
    /// Its copyright notice, when it has one.
    pub copyright: Option<String>,
    /// The file's size in bytes, when it is on disk.
    pub bytes: Option<u64>,
    /// When the file was last modified, in seconds since 1970 (UTC); shown
    /// in the system's time zone.
    pub modified: Option<i64>,
    /// When it was taken: the camera's clock read as UTC, in seconds (the
    /// vault's `captured` field, from the file's EXIF, else its time).
    pub captured: Option<f64>,
    /// Its capture day (`YYYY-MM-DD`, by the camera's clock), for the
    /// search field's dates; none until its capture is read.
    pub day: Option<String>,
    pub stack: Option<StackOf>,
    /// Whether a copy of its file is at hand: present, offline (on a
    /// volume not plugged in) or missing: an offline or missing photo
    /// shows a badge in the grid.
    pub presence: helios_vault::Presence,
    /// The volume an offline copy is on (its id), to say which one to
    /// plug in.
    pub offline_on: Option<String>,
    /// The node its copies are on, when it is offline because that node
    /// is not reached (not a disk unplugged here): its name and when it
    /// was last reached.
    pub offline_node: Option<NodeNote>,
    /// When its file was found changed by another application (seconds
    /// since 1970), until the user acknowledges it: a badge in the grid.
    pub changed_outside: Option<u64>,
    /// Quarter turns clockwise the user gave it (the vault's `rotation`
    /// field), on top of its file's orientation: its pictures are shown
    /// turned.
    pub rotation: u8,
    /// Its culling focus (the vault's `focus` field), once measured.
    pub focus: Option<f64>,
    /// The largest share of one channel blown white, once measured.
    pub clip_white: Option<f64>,
    /// The largest share of one channel crushed black, once measured.
    pub clip_black: Option<f64>,
    /// Its edit changed it from the original, as of the last step saved
    /// (`helios_vault::edit::EDITED`; unknown: not edited).
    pub edited: bool,
    /// The camera's make and model, as its file says.
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    /// The lens, as its file says.
    pub lens: Option<String>,
    /// The aperture (f-number), the shutter time in seconds and the ISO,
    /// as its file says.
    pub aperture: Option<f64>,
    pub shutter: Option<f64>,
    pub iso: Option<f64>,
    /// Where it was taken: latitude, longitude (decimal degrees) and
    /// altitude (metres), as its file says or as edited.
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
    pub gps_alt: Option<f64>,
}

/// Another node as the library names it: its name, and when it was last
/// reached (milliseconds since the epoch, the known node's `last_seen`
/// that `nodes.list` answers).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeNote {
    pub name: String,
    pub last_seen: Option<u64>,
    /// Reached the last time it was asked (`nodes.list`'s `state`).
    pub online: bool,
}

/// Why an offline photo is not at hand, as the photo-access layer says
/// it: on another node not reached ([`Reason::NodeOffline`], since it was
/// last reached), or on a disk of this node not plugged in
/// ([`Reason::VolumeUnplugged`]; `volume`: the disk it names, when
/// known).
pub fn absence_of(entry: &Entry, volume: Option<&VolumeNote>) -> Reason {
    if let Some(node) = &entry.offline_node {
        return Reason::NodeOffline {
            node: node.name.clone(),
            since: node.last_seen.map(|ms| ms / 1000),
        };
    }
    let disk = volume
        .map(|v| v.name.clone())
        .or_else(|| entry.offline_on.clone());
    Reason::VolumeUnplugged {
        volume: disk.unwrap_or_default(),
    }
}

/// What an offline photo's symbol says (its tooltip and accessible name):
/// "On cloudy, offline since 17:42" for a node not reached, "On Ann's
/// disk, unplugged" for a disk; `volume`: the disk it names, when known.
pub fn absence_message(entry: &Entry, volume: Option<&VolumeNote>) -> Message {
    crate::no_picture::words(&absence_of(entry, volume))
}

/// When a node was last reached, short and in the system's time zone:
/// its time (`17:42`) today, its day (`2026-11-28`) before.
pub fn seen_text(ms: u64) -> String {
    seen_text_in(ms, chrono::Utc::now(), &chrono::Local)
}

/// [`seen_text`] as of `now` in time zone `tz`.
pub fn seen_text_in<Tz: chrono::TimeZone>(
    ms: u64,
    now: chrono::DateTime<chrono::Utc>,
    tz: &Tz,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(at) = i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
    else {
        return "?".into();
    };
    let (at, now) = (at.with_timezone(tz), now.with_timezone(tz));
    if at.date_naive() == now.date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%Y-%m-%d").to_string()
    }
}

/// A volume as the library names it: its name, and when and on which
/// node it was last seen (seconds since the epoch).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeNote {
    pub name: String,
    pub last_seen: Option<(u64, String)>,
    /// Mounted here, now.
    pub online: bool,
    /// Where it is mounted, while it is.
    pub mount: Option<PathBuf>,
    /// The registry icon of its kind (a card, a USB disk, a share).
    pub icon: Option<&'static str>,
    /// Where it was last mounted, on the node that last saw it: what
    /// places another node's folders on no volume onto it
    /// ([`node_tree`]).
    pub last_mount: Option<PathBuf>,
}

impl VolumeNote {
    /// Its last-seen day and node, as the messages say them.
    fn seen(&self) -> (String, String) {
        self.last_seen.as_ref().map_or_else(
            || ("?".to_string(), "?".to_string()),
            |(at, node)| {
                (
                    i64::try_from(*at)
                        .ok()
                        .and_then(day_text)
                        .unwrap_or_else(|| "?".into()),
                    node.clone(),
                )
            },
        )
    }
}

/// A file size as the interface's language writes it: `12.3 MiB`,
/// `12,3 Mio` in French.
pub fn size_text(ctx: &egui::Context, bytes: u64) -> String {
    let locale = crate::i18n::locale(ctx);
    let b = bytes as f64;
    let (unit, value) = if bytes < 1024 {
        (Message::new("gui-size-bytes", "{ $size } B"), b)
    } else if b < 1024.0 * 1024.0 {
        (Message::new("gui-size-kib", "{ $size } KiB"), b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        (
            Message::new("gui-size-mib", "{ $size } MiB"),
            b / (1024.0 * 1024.0),
        )
    } else {
        (
            Message::new("gui-size-gib", "{ $size } GiB"),
            b / (1024.0 * 1024.0 * 1024.0),
        )
    };
    let size = crate::i18n::number(&locale, value, 1);
    crate::i18n::text(ctx, unit.with("size", size))
}

/// A moment (seconds since 1970) as the calendar day and time it was in
/// time zone `tz`, its offset at that moment (summer time included).
pub fn day_in<Tz: chrono::TimeZone>(tz: &Tz, seconds: i64) -> egui_pop::i18n::format::Date {
    use chrono::Offset;
    let offset = chrono::DateTime::from_timestamp(seconds, 0).map_or(0, |utc| {
        i64::from(
            tz.offset_from_utc_datetime(&utc.naive_utc())
                .fix()
                .local_minus_utc(),
        )
    });
    egui_pop::i18n::format::Date::from_unix(seconds + offset)
}

/// The day a moment (seconds since 1970) was in the system's time zone,
/// as `YYYY-MM-DD`.
pub fn day_text(seconds: i64) -> Option<String> {
    let utc = chrono::DateTime::from_timestamp(seconds, 0)?;
    Some(
        utc.with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// What the library says of an image's file beside its name: its size and
/// the day it was last modified, in the interface's language and the
/// system's time zone.
pub fn file_details(ctx: &egui::Context, entry: &Entry) -> Option<String> {
    file_details_in(ctx, entry, &chrono::Local)
}

/// [`file_details`] with the day as it was in time zone `tz`.
pub fn file_details_in<Tz: chrono::TimeZone>(
    ctx: &egui::Context,
    entry: &Entry,
    tz: &Tz,
) -> Option<String> {
    use egui_pop::i18n::format::{DateStyle, date};
    let locale = crate::i18n::locale(ctx);
    let size = entry.bytes.map(|b| size_text(ctx, b));
    let day = entry
        .modified
        .map(|s| date(&locale, &day_in(tz, s), DateStyle::Medium));
    match (size, day) {
        (Some(size), Some(day)) => Some(crate::i18n::text(
            ctx,
            Message::new("gui-library-file", "{ $size } · modified { $day }")
                .with("size", size)
                .with("day", day),
        )),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

/// A set field as a list of names.
fn names(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// A text field's value, none when empty.
fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

impl Entry {
    /// Shows a field's stored value (`None`: the field is empty).
    pub fn show(&mut self, field: &str, value: Option<&Value>) {
        match field {
            RATING => self.rating = value.and_then(Value::as_i64).unwrap_or(0),
            REJECTED => self.rejected = value.and_then(Value::as_bool).unwrap_or(false),
            PICKED => self.picked = value.and_then(Value::as_bool).unwrap_or(false),
            LABELS_FIELD => {
                self.labels = names(value);
                self.labels
                    .sort_by_key(|l| LABELS.iter().position(|k| k == l));
            }
            TAGS => self.tags = names(value),
            TITLE => self.title = text(value),
            DESCRIPTION => self.description = text(value),
            CREATOR => self.creator = text(value),
            COPYRIGHT => self.copyright = text(value),
            CAPTURED => {
                self.captured = value.and_then(Value::as_f64);
                self.day = self.captured.map(helios_vault::capture::day_text);
            }
            ROTATION => self.rotation = helios_vault::rotation::quarter_turns(value),
            cull::FOCUS => self.focus = value.and_then(Value::as_f64),
            cull::CLIP_WHITE => self.clip_white = value.and_then(Value::as_f64),
            cull::CLIP_BLACK => self.clip_black = value.and_then(Value::as_f64),
            helios_vault::edit::EDITED => {
                self.edited = value.and_then(Value::as_bool).unwrap_or(false);
            }
            helios_vault::capture::CAMERA_MAKE => self.camera_make = text(value),
            helios_vault::capture::CAMERA_MODEL => self.camera_model = text(value),
            helios_vault::capture::LENS => self.lens = text(value),
            helios_vault::capture::APERTURE => self.aperture = value.and_then(Value::as_f64),
            helios_vault::capture::SHUTTER => self.shutter = value.and_then(Value::as_f64),
            helios_vault::capture::ISO => self.iso = value.and_then(Value::as_f64),
            helios_vault::capture::GPS_LAT => self.gps_lat = value.and_then(Value::as_f64),
            helios_vault::capture::GPS_LON => self.gps_lon = value.and_then(Value::as_f64),
            helios_vault::capture::GPS_ALT => self.gps_alt = value.and_then(Value::as_f64),
            _ => {}
        }
    }

    /// Where it was taken, when it says.
    pub fn position(&self) -> Option<helios_vault::capture::Position> {
        Some(helios_vault::capture::Position {
            lat: self.gps_lat?,
            lon: self.gps_lon?,
            alt: self.gps_alt,
        })
    }

    /// Its flag: a reject wins over a pick.
    pub fn flag(&self) -> Flag {
        if self.rejected {
            Flag::Reject
        } else if self.picked {
            Flag::Pick
        } else {
            Flag::None
        }
    }

    /// Its marks, as the views draw them.
    pub fn marks(&self) -> Marks {
        Marks {
            rating: self.rating.clamp(0, 5) as u8,
            labels: self
                .labels
                .iter()
                .filter_map(|l| ColorLabel::parse(l))
                .collect(),
            flag: self.flag(),
        }
    }
}

/// The vault query a search filter makes: all of it runs in the vault
/// (`docs/design/library.md`, L4). The filter is written as one search
/// text ([`Filter::to_text`]: its chips, then the text typed)
/// and read with the vault's grammar (`helios_vault::rules::parse_text`):
/// every key, `-`, `OR`, ranges and relative dates, a date being the
/// capture day by the camera's clock; the words left are looked for in the
/// photo's name and tags. A text the grammar refuses (a `(` not closed)
/// searches its words. A `backup:` term is measured against no volume
/// until the library sets its rule ([`Library::set_backup_rule`]).
pub fn query_of(filter: &Filter) -> Query {
    query_in(filter, &folder_terms::FolderPlaces::default())
}

/// [`query_of`], each `folder:` term's readable form made the stored keys
/// it stands for among the folders `places` knows
/// ([`folder_terms::FolderPlaces::canonical_text`]).
pub fn query_in(filter: &Filter, places: &folder_terms::FolderPlaces) -> Query {
    let text = places.canonical_text(&filter.to_text());
    match helios_vault::rules::parse_text(&text) {
        Ok(rules) => Query {
            rules: (!matches!(&rules, helios_vault::rules::Rule::Group { rules, .. } if rules.is_empty()))
                .then_some(rules),
            ..Query::default()
        },
        Err(_) => Query {
            words: tokens(&text).iter().map(|w| unquoted(w)).collect(),
            ..Query::default()
        },
    }
}

/// The terms of a filter's text: Helios's own keys, and the words left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Terms {
    pub words: Vec<String>,
    pub cameras: Vec<String>,
    pub lenses: Vec<String>,
    pub file_types: Vec<String>,
    pub folder: Option<String>,
    /// The collection the photos are in (its id): an album for now.
    pub collection: Option<String>,
    /// The import session the photos came in with (its id in the import
    /// history): the Library's Imports section.
    pub import: Option<String>,
    /// The keyword branches the photos carry a keyword of (`Animals`
    /// takes `Animals|Dog`): the Library's Keywords section.
    pub keywords: Vec<String>,
    pub presence: Vec<helios_vault::Presence>,
    /// The backup states every `backup:` term allows (`None`: no term).
    pub backup: Option<Vec<helios_vault::BackupState>>,
    /// The culling states (`cull:sharp`, `soft`, `clipped`, `unmeasured`),
    /// any of them.
    pub cull: Vec<String>,
}

/// The backup states a `backup:` word takes: `met` (or `ok`), `short`
/// (short, unverified, or no copy at all), `unverified`, `none`.
fn backup_states(word: &str) -> Option<Vec<helios_vault::BackupState>> {
    use helios_vault::BackupState as B;
    Some(match word {
        "met" | "ok" => vec![B::Met],
        "short" => vec![B::Short, B::Unverified, B::None],
        "unverified" => vec![B::Unverified],
        "none" => vec![B::None],
        _ => return None,
    })
}

/// A filter's text cut into words, a double-quoted value kept whole
/// (`camera:"Z 8"`, `folder:"/photos/2024 trip"`), as the vault's
/// grammar cuts it.
fn tokens(text: &str) -> Vec<String> {
    helios_vault::rules::split_terms(text)
        .into_iter()
        .map(String::from)
        .collect()
}

/// A term's value without its quotes, as the vault's grammar reads it.
fn unquoted(value: &str) -> String {
    helios_vault::rules::read_value(value)
}

/// A value as a term writes it, for the vault's grammar to read it back
/// whole: quoted when it holds a space, a quote or a parenthesis
/// (`camera:"Z 8"`). Every term a facet, a chip or a panel writes goes
/// through it.
pub fn quoted(value: &str) -> String {
    helios_vault::rules::value_text(value)
}

/// Helios's own keys in a filter's text (the words egui-pop's grammar
/// leaves): `camera:<model>`, `lens:<lens>`, `type:<cr3>` (each exact;
/// several of one key take any of them), `folder:<path>` (a copy there
/// or below), `collection:<id>` (in that album), `import:<id>` (brought
/// in by that import session), `keyword:<path>` (a keyword of that
/// branch: the path or one below it), `presence:present|offline|missing`,
/// `cull:sharp|soft|clipped|unmeasured` (several: any of them) and
/// `backup:<state>` (several: every one holds). A key with a value it does not know stays
/// a word, as before.
pub fn helios_terms(text: &str) -> Terms {
    let mut t = Terms::default();
    for token in tokens(text) {
        let lower = token.to_lowercase();
        let value = |key: &str| {
            lower
                .starts_with(key)
                .then(|| unquoted(&token[key.len()..]))
                .filter(|v| !v.is_empty())
        };
        if let Some(v) = value("camera:") {
            t.cameras.push(v);
        } else if let Some(v) = value("lens:") {
            t.lenses.push(v);
        } else if let Some(v) = value("type:") {
            t.file_types.push(v.to_lowercase());
        } else if let Some(v) = value("folder:") {
            t.folder = Some(v);
        } else if let Some(v) = value("collection:") {
            t.collection = Some(v);
        } else if let Some(v) = value("import:") {
            t.import = Some(v);
        } else if let Some(v) = value("keyword:") {
            t.keywords.push(v);
        } else if let Some(p) = value("presence:").and_then(|v| match v.to_lowercase().as_str() {
            "present" => Some(helios_vault::Presence::Present),
            "offline" => Some(helios_vault::Presence::Offline),
            "missing" => Some(helios_vault::Presence::Missing),
            _ => None,
        }) {
            t.presence.push(p);
        } else if let Some(state) = lower
            .strip_prefix("cull:")
            .filter(|v| cull::STATES.contains(v))
        {
            t.cull.push(state.to_string());
        } else if let Some(states) = lower.strip_prefix("backup:").and_then(backup_states) {
            t.backup = Some(match t.backup.take() {
                None => states,
                Some(before) => before.into_iter().filter(|s| states.contains(s)).collect(),
            });
        } else {
            t.words.push(token);
        }
    }
    t
}

/// The search filter a workspace's library query makes (see
/// `helios_template::QueryDesc`): the library opens on it, its other
/// terms as the text typed.
pub fn filter_of(query: &helios_template::QueryDesc) -> Filter {
    Filter {
        min_rating: query.min_rating,
        labels: query
            .labels
            .iter()
            .filter_map(|l| ColorLabel::parse(l))
            .collect(),
        flags: query.flags.iter().filter_map(|f| Flag::parse(f)).collect(),
        tags: query.tags.clone(),
        text: query.search.trim().to_string(),
        ..Filter::default()
    }
}

/// A library query typed as in the search field (`flag:pick rating:3
/// -camera:R5`), read with the vault's grammar: its stars, labels, flags
/// and tags kept as the query's criteria, every other term as its
/// `search` text; a text the grammar refuses (a `(` not closed) is
/// refused; nothing typed is no query.
pub fn query_typed(text: &str) -> Result<Option<helios_template::QueryDesc>, String> {
    use helios_vault::rules::{Match, Rule, parse_text, to_text};
    let tree = parse_text(text).map_err(|e| format!("the library's query `{text}`: {e}"))?;
    let Rule::Group { rules, .. } = tree else {
        return Ok(None);
    };
    let mut q = helios_template::QueryDesc::default();
    // A condition, or an `any` group of one key's, as one key's values.
    let values = |rule: &Rule, field: &str, op: &str| -> Option<Vec<String>> {
        let one = |r: &Rule| match r {
            Rule::Condition(c) if c.field.name == field && c.op == op => {
                c.value.as_str().map(String::from)
            }
            _ => None,
        };
        match rule {
            Rule::Group {
                mode: Match::Any,
                rules,
            } if !rules.is_empty() => rules.iter().map(one).collect(),
            other => one(other).map(|v| vec![v]),
        }
    };
    let mut rest = Vec::new();
    for rule in rules {
        let stars = match &rule {
            Rule::Condition(c) if c.field.name == "rating" && c.op == ">=" => {
                c.value.as_u64().and_then(|n| u8::try_from(n).ok())
            }
            _ => None,
        };
        if let Some(n) = stars.filter(|_| q.min_rating.is_none()) {
            q.min_rating = Some(n);
        } else if let Some(v) = values(&rule, "label", "has").filter(|_| q.labels.is_empty()) {
            q.labels = v;
        } else if let Some(v) = values(&rule, "flag", "is").filter(|_| q.flags.is_empty()) {
            q.flags = v;
        } else if let Some(v) = values(&rule, "tag", "has")
            .filter(|v| v.len() == 1 && !v[0].contains(char::is_whitespace))
        {
            q.tags.extend(v);
        } else {
            rest.push(rule);
        }
    }
    q.search = to_text(&Rule::group(Match::All, rest));
    Ok((!q.is_empty()).then_some(q))
}

/// A culling state's name in the facets bar.
fn cull_value(state: &str) -> Message {
    match state {
        cull::SHARP => Message::new("gui-library-cull-sharp", "sharp"),
        cull::SOFT => Message::new("gui-library-cull-soft", "soft"),
        cull::CLIPPED => Message::new("gui-library-cull-clipped", "clipped"),
        _ => Message::new("gui-library-cull-unmeasured", "not measured"),
    }
}

/// `filter` with a facet's term added: a mark (`rating>=3`, `label:red`,
/// `flag:pick`) as its chip, any other term in the text whole, as
/// written ([`quoted`]): `Filter::parse` never cuts a quoted value at
/// its spaces (`camera:"Z 8"`).
pub fn with_facet_term(filter: &Filter, term: &str) -> Filter {
    filter.merged(&Filter::parse(term))
}

/// The filter term taking a facet's value (`label:red`, `camera:"Z 8"`).
pub fn facet_term(facet: &str, value: &str) -> String {
    match facet {
        "rating" => format!("rating>={value}"),
        "file_type" => format!("type:{}", quoted(value)),
        other => format!("{other}:{}", quoted(value)),
    }
}

/// The Physical tree as the node's tree service built it
/// (`helios.trees`, `trees.get` per source), read through the read
/// kernel ([`Library::follow_trees`]) and mapped to [`NodeTree`]s once
/// per new snapshot, never per frame.
#[derive(Default)]
struct PhysicalTree {
    /// The kernel the trees are read through (the desktop's node's).
    reads: Option<Arc<egui_pop::api::reads::ReadKernel>>,
    /// What the tree was mapped from: each source's id, version, and
    /// whether it was reached and when.
    seen: Vec<(String, u64, bool, Option<u64>)>,
    /// The folders' counts of every source, as the snapshots hold them.
    counts: helios_vault::VolumeFolders,
    /// The tree mapped, once a snapshot came.
    tree: Option<Vec<NodeTree>>,
    /// The context repainted when a new tree is mapped.
    ctx: Option<egui::Context>,
}

impl std::fmt::Debug for PhysicalTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicalTree")
            .field("seen", &self.seen)
            .finish_non_exhaustive()
    }
}

/// A volume of the folders tree (`docs/design/library.md`, L5): a disk or
/// card the photos' copies are on, its folders below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeNode {
    /// Its id; `None` for the copies on no known volume.
    pub id: Option<String>,
    /// Its name (the user's, else its label); empty for one the registry
    /// does not know and for the copies on no known volume (the tree then
    /// says so in words, never with the id).
    pub name: String,
    /// The photos with a copy on it.
    pub count: u64,
    /// Mounted here, now: an offline volume's folders still filter the
    /// grid (their thumbnails are cached), its row greyed. On another
    /// node: that node is reached.
    pub online: bool,
    /// When it was last seen (seconds since the epoch), offline.
    pub last_seen: Option<u64>,
    /// Where it is mounted, while it is: its row's menu acts there.
    pub mount: Option<PathBuf>,
    /// The registry icon of its kind, when the registry knows it.
    pub icon: Option<&'static str>,
    pub folders: Vec<FolderNode>,
}

/// A node of the folders tree: this computer, or another node of the
/// library, its volumes below it (`docs/design/library.md`, "Explore").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeTree {
    /// Its vault id; `None` for this computer.
    pub node: Option<String>,
    /// Its name, as the known nodes say it; empty for this computer and
    /// for a node not known (the tree says so in words, never the id).
    pub name: String,
    /// Reached the last time it was asked; this computer always is.
    pub online: bool,
    /// When it was last reached (milliseconds since the epoch).
    pub last_seen: Option<u64>,
    pub volumes: Vec<VolumeNode>,
}

/// The registry icon of a volume's kind.
fn volume_icon(kind: helios_storage::VolumeKind) -> Option<&'static str> {
    use helios_storage::VolumeKind as K;
    match kind {
        K::Internal => Some("phosphor:hard-drive"),
        K::External | K::Removable => Some("phosphor:usb"),
        K::Share => Some("phosphor:share-network"),
        K::Remote => None,
    }
}

/// The folders tree by node ([`helios_vault::Place`]): this computer
/// first, then the other nodes (reached first, by name); under each, its
/// volumes, online ones first, then offline ones, by name, the copies on
/// no known volume last; under each volume, its folders named from the
/// volume or the node's disk, never with the node's key.
fn node_tree(
    counts: &helios_vault::VolumeFolders,
    volumes: &HashMap<String, VolumeNote>,
    nodes: &HashMap<String, NodeNote>,
) -> Vec<NodeTree> {
    use std::collections::BTreeMap;
    type Entries = Vec<path_tree::PathEntry<String>>;
    // Each folder normalised to its node, its volume and its segments
    // (`physical_entry`), then placed on a volume of its node that holds
    // it when it was counted on none (`rebase`).
    let mut by: BTreeMap<Option<String>, BTreeMap<Option<String>, Entries>> = BTreeMap::new();
    for (volume, folders) in counts {
        for (key, n) in folders {
            let place = helios_vault::Place::parse(key);
            // A node's or a support's own level: its row is the node's or
            // the volume's, not a folder.
            if place.is_remote() && place.path.is_empty() {
                continue;
            }
            let volume = if place.is_remote() {
                place.volume.clone()
            } else {
                volume.as_ref().map(|v| v.as_str().to_string())
            };
            by.entry(place.node.clone())
                .or_default()
                .entry(volume)
                .or_default()
                .push(physical_entry(&place, key, *n));
        }
    }
    for (node, on) in &mut by {
        if node.is_some() {
            rebase(on, volumes);
        }
    }
    // This computer is shown even with nothing on it: it heads the tree.
    by.entry(None).or_default();
    let mut out: Vec<NodeTree> = by
        .into_iter()
        .map(|(node, on)| {
            let note = node.as_ref().and_then(|n| nodes.get(n));
            let reached = node.is_none() || note.is_some_and(|n| n.online);
            let mut vols: Vec<VolumeNode> = on
                .into_iter()
                .map(|(id, mut entries)| {
                    let vnote = id.as_ref().and_then(|id| volumes.get(id));
                    // The usual spelling first: a level reached both ways
                    // is chosen by it.
                    entries.sort_by_key(|e| e.form);
                    let tree = path_tree::build(entries, true);
                    let at = Origin {
                        node: node.as_deref(),
                        volume: id.as_deref(),
                    };
                    VolumeNode {
                        name: vnote.map(|n| n.name.clone()).unwrap_or_default(),
                        // Each photo on it once, however its folders are
                        // spelt.
                        count: tree.total,
                        // Only the registry says a volume of this computer is
                        // offline: copies on none, or on one it does not
                        // know, are not greyed. Another node's follow it.
                        online: if node.is_some() {
                            reached
                        } else {
                            vnote.is_none_or(|n| n.online)
                        },
                        last_seen: vnote.and_then(|n| n.last_seen.as_ref().map(|(at, _)| *at)),
                        // Its menu acts on this computer only.
                        mount: vnote
                            .and_then(|n| n.mount.clone())
                            .filter(|_| node.is_none()),
                        icon: vnote.and_then(|n| n.icon),
                        folders: tree.children.iter().map(|n| at.folder(n)).collect(),
                        id,
                    }
                })
                .collect();
            vols.sort_by(|a, b| {
                (a.id.is_none(), !a.online, &a.name).cmp(&(b.id.is_none(), !b.online, &b.name))
            });
            NodeTree {
                name: note.map(|n| n.name.clone()).unwrap_or_default(),
                online: reached,
                last_seen: note.and_then(|n| n.last_seen),
                volumes: vols,
                node,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        (a.node.is_some(), !a.online, &a.name).cmp(&(b.node.is_some(), !b.online, &b.name))
    });
    out
}

/// A counted folder as the Physical tree takes it: its segments, its
/// spelling and its key (what a click scopes to).
///
/// - On this computer, its absolute path's components (`/` is the
///   volume's row; a drive's prefix, `C:`, is a segment).
/// - On another node's volume, its path inside it; one written with a
///   leading `/` is the same folder, in another spelling.
/// - On another node's disk (no volume), its absolute path there; one
///   written without the leading `/` is the same folder, in another
///   spelling (#5705: `red_leader/nas/…` beside `/red_leader/nas/…`).
fn physical_entry(place: &helios_vault::Place, key: &str, n: u64) -> path_tree::PathEntry<String> {
    let (segments, form) = if place.is_remote() {
        let slash = place.path.starts_with('/');
        let usual = if place.volume.is_some() {
            !slash
        } else {
            slash
        };
        (slash_segments(&place.path), u32::from(!usual))
    } else {
        let segments = Path::new(&place.path)
            .components()
            .filter(|c| !matches!(c, std::path::Component::RootDir))
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        (segments, 0)
    };
    path_tree::PathEntry {
        segments,
        form,
        total: n,
        item: key.to_string(),
    }
}

/// A path's segments, split at `/`, the empty ones dropped.
fn slash_segments(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Another node's folders on no volume (`None`) that lie under one of
/// its volumes' mount points, moved onto that volume, their paths made
/// relative to it: the folder `/red_leader/nas/photo` on a volume mounted
/// at `/` is that volume's `red_leader/nas/photo`, one tree. Their keys
/// stay as counted (a click scopes to the copies recorded that way);
/// their spellings follow the volume's own (2 and above).
fn rebase(
    on: &mut std::collections::BTreeMap<Option<String>, Vec<path_tree::PathEntry<String>>>,
    volumes: &HashMap<String, VolumeNote>,
) {
    let mounts: Vec<(String, Vec<String>)> = on
        .keys()
        .flatten()
        .filter_map(|id| {
            let note = volumes.get(id)?;
            let mount = note
                .mount
                .as_ref()
                .or(note.last_mount.as_ref())
                .map(|m| m.to_string_lossy().into_owned())
                // A volume named by its mount point (its label).
                .or_else(|| note.name.starts_with('/').then(|| note.name.clone()))?;
            Some((id.clone(), slash_segments(&mount)))
        })
        .collect();
    if mounts.is_empty() {
        return;
    }
    let Some(loose) = on.remove(&None) else {
        return;
    };
    let mut kept = Vec::new();
    for mut e in loose {
        // The deepest mount holding it.
        let home = mounts
            .iter()
            .filter(|(_, m)| e.segments.starts_with(m))
            .max_by_key(|(_, m)| m.len());
        match home {
            Some((id, m)) => {
                e.segments.drain(..m.len());
                e.form += 2;
                on.entry(Some(id.clone())).or_default().push(e);
            }
            None => kept.push(e),
        }
    }
    if !kept.is_empty() {
        on.insert(None, kept);
    }
}

/// Where a volume's folders are: what names a level no folder key named.
struct Origin<'a> {
    node: Option<&'a str>,
    volume: Option<&'a str>,
}

impl Origin<'_> {
    /// The key of a level at `segments`, when no counted folder gave one.
    fn key(&self, segments: &[String]) -> String {
        let path = segments.join("/");
        match self.node {
            None => format!("/{path}"),
            Some(node) if self.volume.is_none() => {
                helios_vault::Place::remote(node, None, format!("/{path}")).key()
            }
            Some(node) => helios_vault::Place::remote(node, self.volume, path).key(),
        }
    }

    /// The folders tree's row of a [`path_tree::PathNode`].
    fn folder(&self, n: &path_tree::PathNode<String>) -> FolderNode {
        let key = |l: &path_tree::PathLevel<String>| {
            l.item.clone().unwrap_or_else(|| self.key(&l.segments))
        };
        let path = key(n.level());
        FolderNode {
            full: helios_vault::Place::parse(&path).path,
            chain: n.chain.iter().map(|l| (l.name.clone(), key(l))).collect(),
            name: n.label(),
            count: n.total,
            children: n.children.iter().map(|c| self.folder(c)).collect(),
            path,
        }
    }
}

/// A folder of the folders tree (`docs/design/library.md`, L5), as the
/// shared tree model builds it ([`path_tree`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderNode {
    /// Its key, as a `folder:` term takes it.
    pub path: String,
    /// What the tree shows: its name, or a chain of folders that each
    /// hold one folder and no photo of their own, joined by ` / `
    /// (`red_leader / nas / photo`), as Visual Studio Code compacts them.
    pub name: String,
    /// Its full path, as its tip shows it.
    pub full: String,
    /// The levels its row draws, top first: each one's name and key.
    pub chain: Vec<(String, String)>,
    /// The photos with a copy here or below, each once.
    pub count: u64,
    pub children: Vec<FolderNode>,
}

/// The command a folder's "Scan this folder" runs (`path`): the image
/// map's job lists the folder and those below it again, recording the
/// files new or changed there.
pub const SCAN_FOLDER_COMMAND: &str = "library.scanFolder";

/// The command that scopes the library to a folder (`path`; null: the
/// whole library), kept with the workspace.
pub const FOLDER_COMMAND: &str = "library.folder";

/// A folder's or a volume's context menu in the folders tree, through the
/// shell's menus: "Show in file manager", "Scan this folder", "Import
/// new photos here", greyed for a folder not at hand (an offline volume's),
/// and "Find Missing Folder…" for a folder gone from its disk.
fn folder_menu(row: &egui::Response, path: Option<&str>, at_hand: bool) {
    use crate::dialogs::MenuItem;
    if !row.secondary_clicked() {
        return;
    }
    let ctx = &row.ctx;
    let word = |m: Message| crate::i18n::text(ctx, m);
    let path = path.unwrap_or_default();
    let item = |id: &str, args: serde_json::Value, label: Message| {
        MenuItem::run(id, args)
            .labeled(word(label))
            .enabled(at_hand && !path.is_empty())
    };
    crate::dialogs::context_menu(
        row,
        vec![
            item(
                "library.openFolder",
                serde_json::json!({ "path": path }),
                Message::new("gui-library-folder-show", "Show in file manager"),
            ),
            item(
                SCAN_FOLDER_COMMAND,
                serde_json::json!({ "path": path }),
                Message::new("gui-library-folder-scan", "Scan this folder"),
            ),
            MenuItem::Separator,
            item(
                crate::clipboard::images::WINDOW,
                serde_json::json!({ "source": path }),
                Message::new("gui-library-folder-import", "Import new photos here"),
            ),
            MenuItem::Separator,
            // Offered for a folder gone from a disk at hand (moved or
            // renamed outside Helios); an unplugged disk's is offline,
            // not missing.
            MenuItem::run(
                FIND_MISSING_FOLDER_COMMAND,
                serde_json::json!({ "from": path }),
            )
            .labeled(word(Message::new(
                "gui-library-folder-find-missing",
                "Find Missing Folder…",
            )))
            .enabled(at_hand && !path.is_empty() && !std::path::Path::new(path).is_dir()),
        ],
    );
}

/// The command that scopes the library to an import session of the
/// import history (`id`; null: the whole library), its photos selected
/// with `select: true`.
pub const IMPORT_SESSION_COMMAND: &str = "library.importSession";

/// The command showing exactly a set of photos in the Library (`ids`),
/// all of them selected: a job's photos (an export, the trash, a batch).
pub const SHOW_COMMAND: &str = "library.show";

/// The command running the workshop applied on the Library's selection
/// ("Run Workshop…": `workshop.run` on the selection).
pub const RUN_WORKSHOP_COMMAND: &str = "library.runWorkshop";

/// An import session the Library's Imports section lists: an import of
/// the import history, its photos a virtual collection (nothing copied
/// or moved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSession {
    /// Its id in the import history.
    pub id: String,
    /// When it ran (seconds since the epoch).
    pub when: u64,
    /// Its source, as the history names it (a card, a folder, a
    /// connector's source).
    pub source: String,
    /// The photos it brought in or found again.
    pub count: u64,
}

impl ImportSession {
    /// When it ran, in local time.
    fn local(&self) -> Option<chrono::DateTime<chrono::Local>> {
        chrono::DateTime::from_timestamp(i64::try_from(self.when).unwrap_or(0), 0)
            .map(|utc| utc.with_timezone(&chrono::Local))
    }

    /// The day it ran (`2026-12-01`, local time): its group in the
    /// Imports tree.
    pub fn day(&self) -> String {
        self.local()
            .map(|t| t.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }

    /// The time it ran (`14:32`, local time): its row under its day.
    pub fn time(&self) -> String {
        self.local()
            .map(|t| t.format("%H:%M").to_string())
            .unwrap_or_default()
    }

    /// Its row: when, the source, how many photos.
    pub fn line(&self) -> String {
        let when = self
            .local()
            .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        format!("{when} · {} · {}", self.source, self.count)
    }
}

/// The command that scopes the library to a collection (`id`; null: the
/// whole library), kept with the workspace.
pub const COLLECTION_COMMAND: &str = "library.collection";
/// Makes an album (`name`; `images`, else the selection), or with
/// `kind: "smart"` a smart album (`rules`, a tree, or the form's keys),
/// or with `kind: "set"` an album set (`set`: the set it goes in);
/// without `name`, asks it.
pub const COLLECTION_CREATE_COMMAND: &str = "library.collection.create";
/// Renames an album (`id`, `name`); without `name`, asks it.
pub const COLLECTION_RENAME_COMMAND: &str = "library.collection.rename";
/// Forgets an album (`id`); its photos stay in the Library. A set's
/// albums move up, or with `members: true` are forgotten too.
pub const COLLECTION_DELETE_COMMAND: &str = "library.collection.delete";
/// Moves an album or a set (`id`) into a set (`set`; null: the top);
/// without `set`, asks it.
pub const COLLECTION_MOVE_COMMAND: &str = "library.collection.move";
/// Puts photos in an album (`id`; `images`, else the selection).
pub const COLLECTION_ADD_COMMAND: &str = "library.collection.add";
/// Takes photos out of an album (`id`; `images`, else the selection).
pub const COLLECTION_REMOVE_COMMAND: &str = "library.collection.remove";
/// Sets a smart album's rules (`id`; `rules`, a tree, or the form's
/// keys); without them, opens the rule editor on them.
pub const COLLECTION_RULES_COMMAND: &str = "library.collection.rules";
/// Edits the rules in the open rule editor, one edit a step
/// ([`crate::rule_editor::Edit::parse`]), or undoes, redoes, applies,
/// cancels; answers the editor's state.
pub const COLLECTION_RULES_EDIT_COMMAND: &str = "library.collection.rules.edit";
/// Opens or closes the search's Advanced rows (`open`: true or false,
/// else the other way), the first row focused when opened; answers
/// whether they are open and the search's text (Ctrl+Shift+F).
pub const ADVANCED_COMMAND: &str = "library.filter.advanced";
/// Lists the albums, with how many photos each holds.
pub const COLLECTION_LIST_COMMAND: &str = "library.collection.list";
/// B: puts the selected photos (`images`, else the selection) in the
/// target quick collection (`id`: another one), or takes them out when it
/// holds them all; with `add: true`, only puts in those it lacks.
pub const QUICK_TOGGLE_COMMAND: &str = "library.quick.toggle";
/// Empties a quick collection (`id`; none: the target).
pub const QUICK_CLEAR_COMMAND: &str = "library.quick.clear";
/// Makes an album of a quick collection (`id`, none: the target; `name`;
/// `clear` to empty it too); without `name`, asks it.
pub const QUICK_SAVE_COMMAND: &str = "library.quick.saveAs";
/// Makes a quick collection (`name`; `images`, else none); without
/// `name`, asks it. With `target: true` it becomes the target.
pub const QUICK_CREATE_COMMAND: &str = "library.quick.create";
/// Renames a quick collection (`id`, `name`); without `name`, asks it.
pub const QUICK_RENAME_COMMAND: &str = "library.quick.rename";
/// Forgets a quick collection (`id`), not the first; its photos stay in
/// the Library. When it was the target, the first one is.
pub const QUICK_DELETE_COMMAND: &str = "library.quick.delete";
/// Makes a quick collection (`id`) the target, where B puts photos.
pub const QUICK_TARGET_COMMAND: &str = "library.quick.target";
/// Puts photos in a quick collection (`id`, none: the target; `images`,
/// else the selection); those in already stay.
pub const QUICK_ADD_COMMAND: &str = "library.quick.add";
/// Takes photos out of a quick collection (`id`, none: the target;
/// `images`, else the selection); they stay in the Library.
pub const QUICK_REMOVE_COMMAND: &str = "library.quick.remove";
/// Lists the quick collections: `id`, `name`, `count`, `target`.
pub const QUICK_LIST_COMMAND: &str = "library.quick.list";
/// Moves photos from one quick collection (`from`) to another (`id`;
/// `images`, else the selection): in the one, out of the other, one
/// step. A drag between two quick collections does it; Ctrl copies
/// ([`QUICK_ADD_COMMAND`]).
pub const QUICK_MOVE_COMMAND: &str = "library.quick.move";

/// Whether something is to be read again by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wanted {
    Yes,
    No,
}

/// An album change the Library asks the host to make in the vault, one
/// undo step each (`docs/design/library.md`, L6). Images by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AlbumEdit {
    Create {
        id: String,
        name: String,
        images: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    /// An album forgotten; a set's members move up, or with `members`
    /// are forgotten too.
    Delete {
        id: String,
        members: bool,
    },
    /// An album set, in the set `set` when given.
    CreateSet {
        id: String,
        name: String,
        set: Option<String>,
    },
    /// An album or a set moved into the set `set` (none: the top).
    Move {
        id: String,
        set: Option<String>,
    },
    Add {
        id: String,
        images: Vec<String>,
    },
    Remove {
        id: String,
        images: Vec<String>,
    },
    /// A smart album: its rules choose its photos.
    CreateSmart {
        id: String,
        name: String,
        rules: helios_vault::rules::Rule,
    },
    /// A smart album's rules.
    Rules {
        id: String,
        rules: helios_vault::rules::Rule,
    },
    /// B: the photos in or out of the quick collection `id`.
    QuickToggle {
        id: String,
        images: Vec<String>,
    },
    /// The quick collection `id` emptied.
    QuickClear {
        id: String,
    },
    /// The quick collection `from` saved as an album (`id`, `name`),
    /// emptied when `clear`.
    QuickSave {
        from: String,
        id: String,
        name: String,
        clear: bool,
    },
    /// A quick collection made.
    QuickCreate {
        id: String,
        name: String,
        images: Vec<String>,
    },
    QuickRename {
        id: String,
        name: String,
    },
    /// A quick collection forgotten (not the first).
    QuickDelete {
        id: String,
    },
    /// The quick collection B and drops put photos in.
    QuickTarget {
        id: String,
    },
    QuickAdd {
        id: String,
        images: Vec<String>,
    },
    QuickRemove {
        id: String,
        images: Vec<String>,
    },
}

impl AlbumEdit {
    /// The album it changes.
    pub fn id(&self) -> &str {
        match self {
            AlbumEdit::Create { id, .. }
            | AlbumEdit::Rename { id, .. }
            | AlbumEdit::Delete { id, .. }
            | AlbumEdit::CreateSet { id, .. }
            | AlbumEdit::Move { id, .. }
            | AlbumEdit::Add { id, .. }
            | AlbumEdit::Remove { id, .. }
            | AlbumEdit::CreateSmart { id, .. }
            | AlbumEdit::Rules { id, .. }
            | AlbumEdit::QuickSave { id, .. }
            | AlbumEdit::QuickToggle { id, .. }
            | AlbumEdit::QuickClear { id }
            | AlbumEdit::QuickCreate { id, .. }
            | AlbumEdit::QuickRename { id, .. }
            | AlbumEdit::QuickDelete { id }
            | AlbumEdit::QuickTarget { id }
            | AlbumEdit::QuickAdd { id, .. }
            | AlbumEdit::QuickRemove { id, .. } => id,
        }
    }
}

/// An album's context menu in the Albums section, through the shell's
/// menus: add or remove the selected photos (greyed with none), rename,
/// move to a set (greyed when there is none to go to), delete. A set's
/// menu makes a set in it, renames, moves it, deletes it keeping its
/// albums or with them.
fn album_menu(
    row: &egui::Response,
    album: &helios_vault::collections::Album,
    selection: bool,
    movable: bool,
) {
    use crate::dialogs::MenuItem;
    let (id, smart) = (album.id.as_str(), album.is_smart());
    if !row.secondary_clicked() {
        return;
    }
    let ctx = &row.ctx;
    let word = |m: Message| crate::i18n::text(ctx, m);
    let args = serde_json::json!({ "id": id });
    let item =
        |command: &str, label: Message| MenuItem::run(command, args.clone()).labeled(word(label));
    let move_to = item(
        COLLECTION_MOVE_COMMAND,
        Message::new("gui-library-album-move", "Move to set…"),
    )
    .enabled(movable);
    if album.is_set() {
        crate::dialogs::context_menu(
            row,
            vec![
                MenuItem::run(
                    COLLECTION_CREATE_COMMAND,
                    serde_json::json!({ "kind": helios_vault::collections::SET, "set": id }),
                )
                .labeled(word(Message::new(
                    "gui-library-set-new-in",
                    "New set inside…",
                ))),
                MenuItem::Separator,
                item(
                    COLLECTION_RENAME_COMMAND,
                    Message::new("gui-library-album-rename", "Rename…"),
                ),
                move_to,
                MenuItem::Separator,
                item(
                    COLLECTION_DELETE_COMMAND,
                    Message::new("gui-library-set-delete", "Delete the set, keep its albums"),
                ),
                MenuItem::run(
                    COLLECTION_DELETE_COMMAND,
                    serde_json::json!({ "id": id, "members": true }),
                )
                .labeled(word(Message::new(
                    "gui-library-set-delete-all",
                    "Delete the set and its albums",
                ))),
            ],
        );
        return;
    }
    // A smart album's photos follow its rules: its menu edits them.
    let fill = if smart {
        vec![item(
            COLLECTION_RULES_COMMAND,
            Message::new("gui-library-album-rules", "Edit the rules…"),
        )]
    } else {
        vec![
            item(
                COLLECTION_ADD_COMMAND,
                Message::new("gui-library-album-add", "Add the selected photos"),
            )
            .enabled(selection),
            item(
                COLLECTION_REMOVE_COMMAND,
                Message::new("gui-library-album-remove", "Remove the selected photos"),
            )
            .enabled(selection),
        ]
    };
    crate::dialogs::context_menu(
        row,
        [
            fill,
            vec![MenuItem::Separator],
            vec![
                item(
                    COLLECTION_RENAME_COMMAND,
                    Message::new("gui-library-album-rename", "Rename…"),
                ),
                move_to,
                item(
                    COLLECTION_DELETE_COMMAND,
                    Message::new("gui-library-album-delete", "Delete the album"),
                ),
            ],
        ]
        .concat(),
    );
}

/// The photos of the quick collection `id` in `list`.
fn images_of<'a>(
    list: &'a [helios_vault::collections::QuickCollection],
    id: &str,
) -> Option<&'a Vec<String>> {
    list.iter().find(|q| q.id == id).map(|q| &q.images)
}

/// A quick collection's name as shown: the one the user gave it, else
/// "Quick collection" (the first one).
pub fn quick_label(
    ctx: &egui::Context,
    quick: &helios_vault::collections::QuickCollection,
) -> String {
    match &quick.name {
        Some(name) => name.clone(),
        None => crate::i18n::text(ctx, Message::new("gui-library-quick", "Quick collection")),
    }
}

/// A quick collection's context menu in the Albums section: put the
/// selected photos in or out (greyed with none), make it the target
/// (greyed when it is), open it in a panel, rename it, save it as an
/// album or empty it (greyed when empty), delete it (greyed for the
/// first one).
fn quick_menu(
    row: &egui::Response,
    quick: &helios_vault::collections::QuickCollection,
    target: bool,
    selection: bool,
    filled: bool,
) {
    use crate::dialogs::MenuItem;
    if !row.secondary_clicked() {
        return;
    }
    let ctx = &row.ctx;
    let word = |m: Message| crate::i18n::text(ctx, m);
    let args = serde_json::json!({ "id": quick.id });
    let item =
        |command: &str, label: Message| MenuItem::run(command, args.clone()).labeled(word(label));
    crate::dialogs::context_menu(
        row,
        vec![
            item(
                QUICK_TOGGLE_COMMAND,
                Message::new(
                    "gui-library-quick-toggle",
                    "Add or remove the selected photos",
                ),
            )
            .enabled(selection),
            item(
                QUICK_TARGET_COMMAND,
                Message::new("gui-library-quick-set-target", "Set as target"),
            )
            .enabled(!target),
            item(
                crate::library_views::QUICK_OPEN_COMMAND,
                Message::new("gui-library-quick-open", "Open in a panel"),
            ),
            MenuItem::Separator,
            item(
                QUICK_RENAME_COMMAND,
                Message::new("gui-library-quick-rename", "Rename…"),
            ),
            item(
                QUICK_SAVE_COMMAND,
                Message::new("gui-library-quick-save", "Save as album…"),
            )
            .enabled(filled),
            item(
                QUICK_CLEAR_COMMAND,
                Message::new("gui-library-quick-clear", "Clear the quick collection"),
            )
            .enabled(filled),
            item(
                QUICK_DELETE_COMMAND,
                Message::new("gui-library-quick-delete", "Delete the quick collection"),
            )
            .enabled(quick.id != helios_vault::collections::QUICK),
        ],
    );
}

/// Where the user's last gesture was: a write with no photos of its
/// own (a key, a menu entry) acts on that surface's photos, never on
/// whatever another window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteSource {
    /// A gallery (the grid, a list, the filmstrip): its selection.
    #[default]
    Gallery,
    /// The Compare view: its active photo.
    Compare,
}

/// Photos dragged out of the grid or the filmstrip (image ids): the
/// payload the Albums section's rows take (`docs/design/library.md`, L6).
/// The second field is the quick collection they were dragged out of,
/// when the view showed one: dropped on another quick collection, they
/// move there (Ctrl copies).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedPhotos(pub Vec<String>, pub Option<String>);

impl DraggedPhotos {
    /// Photos dragged out of no quick collection.
    pub fn of(keys: Vec<String>) -> DraggedPhotos {
        DraggedPhotos(keys, None)
    }
}

/// Starts egui-pop's drag session (`bus::drag`, which carries it to the
/// window it is let go over) when a library view starts carrying photos
/// out (`from`: the quick collection the view shows, if one), with the
/// ghost the registry declares for photos: the first one's thumbnail
/// (from `textures`, once received), a stack and their count. While
/// photos or a keyword are carried, the grabbing hand, unless a drop
/// target set its own cursor.
///
/// Every view signals a drag out once the press is decidedly a drag
/// (past egui's drag threshold): the grid and the filmstrip as the list
/// and the details. A press let go before is a click: it selects, and no
/// drag starts (a drag refused on every click hid the clicks that never
/// selected).
fn carry_out(
    ctx: &egui::Context,
    signals: &[Signal<String>],
    from: Option<String>,
    textures: &crate::thumb_textures::Resident,
) {
    for s in signals {
        if let Signal::DragOut { keys } = s {
            let thumb = keys.first().and_then(|k| textures.get(k)).map(|t| {
                let [w, h] = t.size();
                (t.id(), egui::vec2(w as f32, h as f32))
            });
            let ghost = crate::panel_registry::ghost(
                crate::panel_registry::Payload::Photos,
                thumb,
                keys.len(),
                "",
            );
            drag::start_with(
                ctx,
                "photos",
                DraggedPhotos(keys.clone(), from.clone()),
                ghost,
            );
        }
    }
    let carried = drag::payload::<DraggedPhotos>(ctx).is_some()
        || drag::payload::<DraggedKeyword>(ctx).is_some()
        || drag::payload::<explorer::DraggedVFolder>(ctx).is_some();
    if carried && ctx.output(|o| o.cursor_icon) == egui::CursorIcon::Default {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
}

/// A row of the Albums section photos may be dropped on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropOn {
    /// A quick collection (its key): they go in.
    Quick(String),
    /// An album: they go in. A smart album or a set refuses them.
    Album(String),
    /// A keyword branch of the Keywords section (its path): they take it.
    Keyword(String),
    /// A virtual folder of the explorer (its path): they are linked to it.
    VFolder(String),
}

impl DropOn {
    /// The row's id as a drop target of egui-pop's drag session, unique
    /// in its window.
    fn target_id(&self) -> String {
        match self {
            DropOn::Quick(id) => format!("library.quick:{id}"),
            DropOn::Album(id) => format!("library.album:{id}"),
            DropOn::Keyword(path) => format!("library.keyword:{path}"),
            DropOn::VFolder(path) => format!("library.vfolder:{path}"),
        }
    }
}

/// Whether `album` takes photos dropped on it, else why not.
fn drop_refusal(album: &helios_vault::collections::Album) -> Option<Message> {
    if album.is_smart() {
        Some(Message::new(
            "gui-library-drop-smart",
            "Not here: a smart album's rules choose its photos",
        ))
    } else if album.is_set() {
        Some(Message::new(
            "gui-library-drop-set",
            "Not here: drop the photos on one of the set's albums",
        ))
    } else {
        None
    }
}

/// A row of the Albums section as a drop target for [`DraggedPhotos`],
/// in whichever window they were dragged from (egui-pop's drag session):
/// while they hover it, its outline (the accent when it takes them, the
/// error colour with a "not allowed" cursor and the reason beside the
/// pointer when not); dropped, they go in (one step of the library's
/// history, through the command an agent runs), or the reason is said.
fn drop_target(
    row: &egui::Response,
    target: DropOn,
    refusal: Option<Message>,
    hover: &std::cell::Cell<Option<(DropOn, bool)>>,
) {
    let ctx = &row.ctx;
    let allowed = refusal.is_none();
    let seen = drag::target::<DraggedPhotos>(ctx, &target.target_id(), row.rect, |_| {
        refusal.clone().map(|m| crate::i18n::text(ctx, m))
    });
    let photos = match seen {
        Seen::Over { payload, .. } => {
            hover_over(row, &target, refusal.as_ref(), &payload, hover);
            return;
        }
        Seen::Refused { .. } => {
            if let Some(m) = refusal {
                crate::dialogs::request(
                    ctx,
                    crate::dialogs::Request::Notify(crate::dialogs::Level::Warning, m),
                );
            }
            return;
        }
        Seen::Dropped(photos) if allowed => photos,
        _ => return,
    };
    let (command, args) = match target {
        DropOn::Quick(id) => match quick_drop(ctx, &id, &photos) {
            Some(drop) => drop,
            None => return,
        },
        DropOn::Album(id) => (
            COLLECTION_ADD_COMMAND,
            serde_json::json!({ "id": id, "images": photos.0 }),
        ),
        DropOn::Keyword(path) => (KEYWORD_ADD_COMMAND, keywords::drop_args(&path, &photos)),
        DropOn::VFolder(path) => (
            helios_library::vfolders::ADD,
            serde_json::json!({ "folder": path, "images": photos.0 }),
        ),
    };
    crate::dialogs::request(
        ctx,
        crate::dialogs::Request::Run(command.into(), args, helios_shell::commands::Origin::User),
    );
}

/// What photos dropped on the quick collection `id` run: dragged out of
/// another quick collection, a move (Ctrl, or Cmd, copies: an add);
/// from anywhere else, an add. Dropped back on the one they came from,
/// nothing.
fn quick_drop(
    ctx: &egui::Context,
    id: &str,
    photos: &DraggedPhotos,
) -> Option<(&'static str, serde_json::Value)> {
    match quick_drop_kind(ctx, id, photos) {
        QuickDrop::Move(from) => Some((
            QUICK_MOVE_COMMAND,
            serde_json::json!({ "from": from, "id": id, "images": photos.0 }),
        )),
        QuickDrop::Add => Some((
            QUICK_ADD_COMMAND,
            serde_json::json!({ "id": id, "images": photos.0 }),
        )),
        QuickDrop::Stay => None,
    }
}

/// What a drop of photos on a quick collection does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum QuickDrop {
    /// They leave this quick collection for the one dropped on.
    Move(String),
    /// They are added (Ctrl, or not from a quick collection).
    Add,
    /// Dropped back where they came from: nothing.
    Stay,
}

/// What photos dropped on the quick collection `id` do.
fn quick_drop_kind(ctx: &egui::Context, id: &str, photos: &DraggedPhotos) -> QuickDrop {
    match photos.1.as_deref() {
        Some(from) if from == id => QuickDrop::Stay,
        Some(from) if !ctx.input(|i| i.modifiers.command) => QuickDrop::Move(from.to_string()),
        _ => QuickDrop::Add,
    }
}

/// Photos hovering a row of the Albums section: its outline, and beside
/// the pointer what a drop would do, or why not.
fn hover_over(
    row: &egui::Response,
    target: &DropOn,
    refusal: Option<&Message>,
    photos: &DraggedPhotos,
    hover: &std::cell::Cell<Option<(DropOn, bool)>>,
) {
    let ctx = &row.ctx;
    hover.set(Some((target.clone(), refusal.is_none())));
    let text = match refusal {
        Some(m) => crate::i18n::text(ctx, m.clone()),
        None => match target {
            DropOn::Keyword(path) => crate::i18n::text(
                ctx,
                Message::new(
                    "gui-library-keyword-drop",
                    "Tag { $count } photos with { $keyword }",
                )
                .with("count", photos.0.len())
                .with("keyword", path.as_str()),
            ),
            DropOn::Quick(id) if matches!(quick_drop_kind(ctx, id, photos), QuickDrop::Move(_)) => {
                crate::i18n::text(
                    ctx,
                    Message::new(
                        "gui-library-drop-move",
                        "Move { $count } photos here (Ctrl copies)",
                    )
                    .with("count", photos.0.len()),
                )
            }
            _ => crate::i18n::text(
                ctx,
                Message::new("gui-library-drop-add", "Add { $count } photos")
                    .with("count", photos.0.len()),
            ),
        },
    };
    let action = match target {
        DropOn::Keyword(_) => drag::Action::Tag,
        DropOn::VFolder(_) => drag::Action::Link,
        DropOn::Quick(id) if matches!(quick_drop_kind(ctx, id, photos), QuickDrop::Move(_)) => {
            drag::Action::Move
        }
        _ => drag::Action::Add,
    };
    drop_hint(ctx, &target.target_id(), action, refusal.is_none(), text);
}

/// A drop target hovered by a drag (egui-pop's drag session), `id` as
/// it registered: what a drop would do (`action`, its title `text`),
/// which egui-pop shows as a symbol on the drag's ghost and, after a
/// pause, the title beside it, the target outlined; refused, the "not
/// allowed" cursor (egui-pop shows the refusal's reason the target gave
/// it). Shared by the drop targets of the desktop (the Albums rows, the
/// Queue panel).
pub(crate) fn drop_hint(
    ctx: &egui::Context,
    id: &str,
    action: drag::Action,
    allowed: bool,
    text: String,
) {
    if allowed {
        drag::verdict(ctx, id, action, Some(text));
    } else {
        ctx.set_cursor_icon(egui::CursorIcon::NotAllowed);
    }
}

/// The albums as the Albums section moves them: where each may go.
struct AlbumTree<'a> {
    albums: &'a [helios_vault::collections::Album],
}

impl<'a> AlbumTree<'a> {
    fn of(albums: &'a [helios_vault::collections::Album]) -> Self {
        Self { albums }
    }

    /// Whether there is somewhere to move `album`: out of its set, or
    /// into a set other than itself.
    fn has_sets_for(&self, album: &helios_vault::collections::Album) -> bool {
        album.set.is_some() || self.albums.iter().any(|a| a.is_set() && a.id != album.id)
    }
}

/// The longest side of a thumbnail, in pixels.
pub const THUMB: u32 = 256;

/// A photo's backups as the grid marks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackupMark {
    /// Its verified copies meet the strategy.
    Met,
    /// Some verified copies, fewer than the strategy asks (or none off
    /// site when one must be).
    Short,
    /// Copies on backup disks not verified by hash yet, short otherwise.
    Unverified,
    /// No backup copy at all.
    None,
}

impl BackupMark {
    /// The mark of a photo with `status`.
    pub fn of(status: &helios_storage::strategy::BackupStatus) -> Self {
        if status.have == 0 && status.unverified == 0 {
            Self::None
        } else if status.met() {
            Self::Met
        } else if status.unverified > 0 {
            Self::Unverified
        } else {
            Self::Short
        }
    }
}

pub struct Library {
    /// The gallery in force (`gallery`), `view_id`: its search, filter,
    /// restriction, order and selection. Each host draws its own
    /// ([`GalleryOptions::id`]); what does not name one acts on it.
    view: Gallery,
    /// The id of the gallery in force.
    view_id: String,
    /// The other galleries, by id: each keeps its own state while
    /// another is in force.
    parked: Vec<(String, Gallery)>,
    /// The library's sort (`library.sort`, kept with the workspace): the
    /// order the vault reads the entries in, which a gallery without a
    /// sort of its own shows.
    read_sort: helios_vault::Order,
    /// The gallery commands act on: the last one drawn in a pass with
    /// input (the window the user works in).
    focused: String,
    /// How strongly `focused` was taken in which pass
    /// ([`Library::show_as`]): a press in a host beats a host on a
    /// window drawn over the main one (an embedded Library window),
    /// which beats a host of the main window's.
    focus_claim: (u64, u8),
    /// The pane in use: the gallery of the last of the Compare panes
    /// template's two topologies the pointer pressed in (a grid or its
    /// Filters, [`GalleryOptions::drives_pane`]; the main window's
    /// Explore for the main grid). F5 and F6 copy and move from it, the
    /// Photo details follow it.
    pane: String,
    /// The filter keys, built-in and declared by modules
    /// ([`Library::search_keys_mut`]).
    search_keys: SearchKeys,
    pub entries: Vec<Entry>,
    /// The active photo of the comparison chosen in the Compare place:
    /// what the marks act on there, instead of the gallery's selection,
    /// which Compare leaves alone ([`Library::set_compare_active`]).
    compare_active: Option<String>,
    /// Where the user's last gesture was, which says what a write with no
    /// photos of its own acts on ([`Library::targets`]).
    write_source: WriteSource,
    /// The passes each window last drew a gallery and the Compare view
    /// in (`cumulative_pass_nr`): a window with one kind alone gives its
    /// focus to that kind.
    drawn_in: HashMap<egui::ViewportId, (u64, u64)>,
    /// The open display surfaces and the double click's target, as the
    /// shell last told them ([`crate::display_surfaces::Seen`]).
    surfaces: crate::display_surfaces::Seen,
    /// Marks a plugin refused, to say.
    pub notes: Vec<String>,
    /// The Albums section's row photos are dragged over this pass, and
    /// whether it takes them.
    drop_hover: std::cell::Cell<Option<(DropOn, bool)>>,
    /// The pass `drop_hover` was last cleared in: cleared once a pass, so
    /// a tree drawn after the hovered one (two topologies' navigators, each
    /// its sources) does not clear the hover the first one found.
    drop_hover_pass: std::cell::Cell<u64>,
    /// The workspace has an import source: the Library panel's toolbar
    /// offers it.
    pub import_offered: bool,
    /// The user asked to import from it.
    import_asked: bool,
    /// Each entry's place, by id.
    index: HashMap<String, usize>,
    revision: u64,
    /// Raised when something came in that a window showing the Library
    /// draws differently (thumbnails, renders, marks, a read answered, a
    /// selection moved): with `revision`, the [`Library::stamp`] a window
    /// drawn apart compares to the one it drew.
    shown: u64,
    /// What a backup state is measured against (`backup:` terms, the
    /// backup facet): the library's strategy and backup volumes.
    backup_rule: helios_vault::Backups,
    /// The folders tree (`docs/design/library.md`, L5): photos with a
    /// copy in each folder or below, for the whole Library, as the node's
    /// tree service last built it; the last one kept while it is built
    /// again.
    physical: PhysicalTree,
    /// The virtual folders with their counts (`library.vfolder.list`,
    /// every folder), as far as they are read: asked once the Folders
    /// mode shows.
    vfolders: explorer::VFolderCounts,
    /// The window's virtual folder changes seen
    /// ([`crate::library_vfolders::changed_since`]).
    vfolders_seen: u64,
    /// The virtual folders read last, shown while they are read again.
    vfolders_stale: Option<Vec<explorer::VFolderRow>>,
    /// The vault's albums (`docs/design/library.md`, L6), as last read;
    /// none until the host reads them.
    albums: Option<Vec<helios_vault::collections::Album>>,
    /// Whether the albums must be read again
    /// ([`Library::take_albums_wanted`]).
    albums_wanted: Wanted,
    /// The Library trash as the Trash view shows it.
    trash: trash_view::TrashView,
    /// The import sessions of the import history, newest first, as the
    /// host last read them (the Imports section).
    imports: Vec<ImportSession>,
    /// The import session whose photos are all selected once its query
    /// answers ([`Library::show_import`]).
    select_session: Option<String>,
    /// The target quick collection's photos, as last read with the
    /// albums.
    quick: Vec<String>,
    /// Every quick collection, the first one first, as last read with
    /// the albums.
    quicks: Vec<helios_vault::collections::QuickCollection>,
    /// The target quick collection's key.
    quick_target: String,
    /// The same, for the grid's badge.
    quick_set: HashSet<String>,
    /// How many heads each photo with more than one has (its versions:
    /// copies made with [`DUPLICATE_COMMAND`], darktable duplicates), for
    /// the grid's badge.
    head_counts: HashMap<String, usize>,
    /// The heads of the photos under the views' cursors, as the node
    /// listed them, for the versions strips; the latest last.
    versions: Vec<(String, Vec<VersionHead>)>,
    /// The photos whose heads the strips want listed, for the host.
    versions_wanted: Vec<String>,
    /// The photos whose heads were asked, until they come.
    versions_asked: Vec<String>,
    /// How many photos carry a keyword of each branch (the Keywords
    /// section), built from the photos' tags; none until built again
    /// after they change.
    keyword_counts: Option<std::collections::BTreeMap<String, u64>>,
    /// The keywords' synonyms, as last read from the library; none until
    /// the host reads them.
    keyword_synonyms: Option<helios_vault::keywords::Synonyms>,
    /// Whether the host is to read the synonyms (at the start, after a
    /// change, an undo or a redo).
    synonyms_wanted: Wanted,
    /// The metadata templates, once read from the library.
    templates: Option<Vec<Template>>,
    /// Whether the host is to read the templates.
    templates_wanted: Wanted,
    /// The Metadata section's state.
    meta_panel: metadata::MetaPanel,
    /// The pinned and recent filters (`crate::recent_filters`), as last
    /// read from the vault; none until the host reads them.
    filter_history: Option<crate::recent_filters::FilterHistory>,
    /// Whether the host is to read the history (once, at the start).
    filter_history_wanted: Wanted,
    /// Filters used before the history was read, oldest first.
    used_early: Vec<Filter>,
    /// The scope and filters each gallery said last on the bus
    /// ([`Library::take_scope_news`]).
    said_scope: scope::SaidScope,
    /// The last id given to a gallery's query ([`Library::take_queries`]):
    /// each query asked carries its own, its answer names it.
    query_seq: u64,
    /// Whether the history changed, for the host to write.
    filter_history_write: Wanted,
    tags: TagInputState,
    /// Every tag the library's images carry, for completion.
    known_tags: Vec<String>,
    app: Option<AppHandle>,
    /// The group edit a paste gathers its marks in, sent as one step
    /// when it ends; `None` sends each mark as its own.
    gathering: Option<MetaEdit>,
    /// An image opened (Enter, a double click), for the host.
    activated: Option<String>,
    /// A head's cell opened while another head was current: the photo
    /// and the head, opened once the node made it current.
    open_after_switch: Option<(String, String)>,
    sink: ThumbnailSink,
    receiver: Receiver<(String, Arrival)>,
    /// The thumbnails' textures, within their budget.
    textures: Resident,
    /// The large thumbnails Compare draws until a render lands.
    large_textures: HashMap<String, Turnable>,
    /// The large thumbnails asked for, not arrived yet.
    large_asked: HashSet<String>,
    /// The thumbnails being made again ([`Library::regenerate_thumbnails`]):
    /// their cells show their loading state, never read from the cache,
    /// until the pool sends the new picture or why there is none.
    regenerating: HashSet<String>,
    /// The thumbnails asked made again, for the host's pool
    /// ([`Library::take_regenerate`]).
    regenerate_asked: Vec<String>,
    /// The large thumbnails each Compare drew at its last pass, by
    /// (window, surface): every window shares this Library, so an entry
    /// is freed only once no Compare still drawn shows it.
    large_drawn: HashMap<(egui::ViewportId, String), LargeDrawn>,
    /// The large thumbnails the viewer waits for ([`Library::ask_large`]),
    /// kept until it takes them ([`Library::take_large`]).
    large_awaited: HashSet<String>,
    /// Asked an image's large thumbnail.
    on_large: Option<Box<OnLarge>>,
    /// Why an image shows no picture, for every display that draws it
    /// (`crate::no_picture`).
    no_pictures: HashMap<String, Reason>,
    /// The photo operations asked and not written yet, or failed, by
    /// image: their symbol on every display (`crate::photo_ops`).
    operations: crate::photo_ops::States,
    /// The images with no copy at hand and nothing cached.
    unavailable: HashSet<String>,
    /// The grid's cells in view changed since the margin was asked.
    view_changed: std::cell::Cell<bool>,
    /// The placeholders' textures, by file type (`CR2`, `?`).
    placeholders: HashMap<String, TextureHandle>,
    /// The grid's cells in view at its last pass (the thumbnail benchmark
    /// reads them: `examples/thumb_bench.rs`).
    in_view: RefCell<Vec<String>>,
    /// Told the thumbnails wanted (the cells in view without one, then a
    /// margin around them): the thumbnail pool reads those first.
    on_view: Option<Box<OnView>>,
    /// Told what the grid shows, each time it changes: the photo-access
    /// layer serves those first (a declaration of interest).
    on_visible: Option<Box<OnVisible>>,
    /// Where the grid's first cell in view was in its order, and the way
    /// it scrolled last.
    scrolled: std::cell::Cell<(Option<usize>, Direction)>,
    /// The thumbnail cache, read on the interface's frame for the cells
    /// drawn without a texture (see [`Library::set_thumb_cache`]).
    warm: Option<Arc<helios_thumbs::ThumbCache>>,
    /// How long a frame may spend reading the cache for those cells.
    warm_budget: std::time::Duration,
    heads: Heads,
    /// The renders of photos' versions the versions strips show.
    version_renders: versions::VersionRenders,
    /// Where each image's file is, by id: what a copy of images names.
    files: HashMap<String, PathBuf>,
    /// The volumes the vault knows, by id: what an offline photo names.
    volumes: HashMap<String, VolumeNote>,
    /// The other nodes this one knows, by vault id: what the folders
    /// tree names them.
    nodes: HashMap<String, NodeNote>,
    /// The folders of the tree and the nodes' names, as the `folder:`
    /// key's readable forms read them ([`folder_terms`]).
    folder_places: folder_terms::FolderPlaces,
    /// Each photo's backups, by id, as last read.
    backups: HashMap<String, BackupMark>,
    /// Whether the grid shows the backup badges: the library has a
    /// strategy.
    backup_badges: Shown,
    /// The image map's feed: the thumbnail re-check reads the files of
    /// the cells in view first.
    map_feed: Option<helios_library::map_job::Feed>,
    /// The ids in view in the grid and in Compare, as last fed.
    fed: (Vec<String>, Vec<String>),
    /// The marks copied last ([`MARKS_COPY_COMMAND`]), to paste.
    copied: Option<CopiedMarks>,
    /// The writes asked with no application to ask them on (a Library
    /// made alone, in a unit test), for the test to read.
    #[cfg(test)]
    unheard: Vec<crate::library_write::WriteAsk>,
}

/// What can limit the photos the Library shows
/// ([`Library::restrictions`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restriction {
    /// An album (`collection:`), maybe opened by the workspace.
    Album,
    /// A folder (`folder:`).
    Folder,
    /// An import session (`import:`).
    Import,
    /// A set shown alone (a job's photos).
    Set,
}

/// The library's sort when nothing chose one: by capture time, oldest
/// first (`docs/design/library.md`, L-C1).
pub const DEFAULT_SORT: helios_vault::Order =
    helios_vault::Order::asc(helios_vault::Sort::Captured);

/// The command that sorts the library (`by`, `descending`).
pub const SORT_COMMAND: &str = "library.sort";

/// Whether a gallery can sort by `by` alone, from what its entries hold
/// (the import and edit times are the vault's to read: those sort the
/// whole library).
pub fn sorts_in_memory(by: helios_vault::Sort) -> bool {
    use helios_vault::Sort;
    matches!(
        by,
        Sort::Id | Sort::Captured | Sort::Name | Sort::Rating | Sort::Size | Sort::Focus
    )
}

/// `order` (indices of `entries`, a stack's members right after its
/// top) sorted by `sort`: each stack moves as one, by its top; a photo
/// without the value sorts last; ties keep the order read.
fn sorted_in_memory(entries: &[Entry], order: Vec<usize>, sort: helios_vault::Order) -> Vec<usize> {
    use helios_vault::Sort;
    use std::cmp::Ordering;
    // The units moved: a photo, or a stack (its top first).
    let mut units: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let joins = units.last().is_some_and(|u| {
            let (top, e) = (&entries[u[0]], &entries[i]);
            top.stack.is_some()
                && top.stack.as_ref().map(|s| &s.id) == e.stack.as_ref().map(|s| &s.id)
        });
        match units.last_mut() {
            Some(u) if joins => u.push(i),
            _ => units.push(vec![i]),
        }
    }
    let by = |a: &Entry, b: &Entry| -> Ordering {
        // A missing value last, whichever the direction.
        fn opt<T: PartialOrd>(a: Option<T>, b: Option<T>, desc: bool) -> Ordering {
            match (a, b) {
                (Some(x), Some(y)) => {
                    let o = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
                    if desc { o.reverse() } else { o }
                }
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
        let desc = sort.descending;
        let plain = |o: Ordering| if desc { o.reverse() } else { o };
        match sort.by {
            Sort::Captured => {
                opt(a.captured, b.captured, desc).then_with(|| plain(a.name.cmp(&b.name)))
            }
            Sort::Name => plain(a.name.cmp(&b.name)),
            Sort::Rating => plain(a.rating.cmp(&b.rating)),
            Sort::Size => opt(a.bytes, b.bytes, desc),
            Sort::Focus => opt(a.focus, b.focus, desc),
            Sort::Id => plain(a.id.cmp(&b.id)),
            Sort::Imported | Sort::Edited => Ordering::Equal,
        }
    };
    // Stable: ties keep the order read.
    units.sort_by(|a, b| by(&entries[a[0]], &entries[b[0]]));
    units.into_iter().flatten().collect()
}

/// The sort a template's library names (its default when it names none);
/// `None` for a sort it does not know.
pub fn sort_of(desc: Option<&helios_template::SortDesc>) -> Option<helios_vault::Order> {
    let Some(d) = desc else {
        return Some(DEFAULT_SORT);
    };
    let by = helios_vault::Sort::parse(&d.by).filter(|s| *s != helios_vault::Sort::Id)?;
    Some(helios_vault::Order {
        by,
        descending: d.descending,
    })
}

/// A sort as a template's library writes it (nothing for the default).
pub fn sort_desc(order: helios_vault::Order) -> Option<helios_template::SortDesc> {
    (order != DEFAULT_SORT).then(|| helios_template::SortDesc {
        by: order.by.name().into(),
        descending: order.descending,
    })
}

/// A sort's name in the menu.
fn sort_label(by: helios_vault::Sort) -> Message {
    use helios_vault::Sort;
    match by {
        Sort::Captured => Message::new("gui-library-sort-captured", "Capture time"),
        Sort::Imported => Message::new("gui-library-sort-imported", "Import time"),
        Sort::Name => Message::new("gui-library-sort-name", "File name"),
        Sort::Rating => Message::new("gui-library-sort-rating", "Rating"),
        Sort::Edited => Message::new("gui-library-sort-edited", "Last edit"),
        Sort::Size => Message::new("gui-library-sort-size", "File size"),
        Sort::Focus => Message::new("gui-library-sort-focus", "Sharpness"),
        Sort::Id => Message::new("gui-library-sort-id", "Content"),
    }
}

/// Whether something is drawn (a struct of many flags reads worse).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    No,
    Yes,
}

impl Default for Library {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Library {
            entries: Vec::new(),
            view: Gallery::new(LIBRARY),
            view_id: MAIN_GALLERY.to_string(),
            parked: Vec::new(),
            read_sort: DEFAULT_SORT,
            focused: MAIN_GALLERY.to_string(),
            focus_claim: (0, 0),
            pane: MAIN_GALLERY.to_string(),
            search_keys: SearchKeys::builtin(),
            compare_active: None,
            write_source: WriteSource::Gallery,
            drawn_in: HashMap::new(),
            surfaces: crate::display_surfaces::Seen::default(),
            notes: Vec::new(),
            drop_hover: std::cell::Cell::new(None),
            drop_hover_pass: std::cell::Cell::new(u64::MAX),
            import_offered: false,
            import_asked: false,
            index: HashMap::new(),
            revision: 0,
            shown: 0,
            backup_rule: helios_vault::Backups::default(),
            physical: PhysicalTree::default(),
            vfolders: explorer::VFolderCounts::Unread,
            vfolders_seen: 0,
            vfolders_stale: None,
            albums: None,
            albums_wanted: Wanted::Yes,
            trash: trash_view::TrashView::default(),
            imports: Vec::new(),
            select_session: None,
            quick: Vec::new(),
            quicks: Vec::new(),
            quick_target: helios_vault::collections::QUICK.to_string(),
            quick_set: HashSet::new(),
            head_counts: HashMap::new(),
            versions: Vec::new(),
            versions_wanted: Vec::new(),
            versions_asked: Vec::new(),
            keyword_counts: None,
            keyword_synonyms: None,
            synonyms_wanted: Wanted::Yes,
            templates: None,
            templates_wanted: Wanted::Yes,
            meta_panel: metadata::MetaPanel::default(),
            filter_history: None,
            filter_history_wanted: Wanted::Yes,
            used_early: Vec::new(),
            said_scope: scope::SaidScope::default(),
            query_seq: 0,
            filter_history_write: Wanted::No,
            tags: TagInputState::default(),
            known_tags: Vec::new(),
            app: None,
            #[cfg(test)]
            unheard: Vec::new(),
            gathering: None,
            activated: None,
            open_after_switch: None,
            sink: ThumbnailSink {
                sender,
                wake: Arc::default(),
            },
            receiver,
            textures: Resident::default(),
            large_textures: HashMap::new(),
            large_asked: HashSet::new(),
            regenerating: HashSet::new(),
            regenerate_asked: Vec::new(),
            large_drawn: HashMap::new(),
            large_awaited: HashSet::new(),
            on_large: None,
            no_pictures: HashMap::new(),
            operations: crate::photo_ops::States::default(),
            unavailable: HashSet::new(),
            view_changed: std::cell::Cell::new(false),
            placeholders: HashMap::new(),
            in_view: RefCell::default(),
            on_view: None,
            on_visible: None,
            scrolled: std::cell::Cell::new((None, Direction::Still)),
            warm: None,
            warm_budget: WARM_FRAME_BUDGET,
            heads: Heads::default(),
            version_renders: versions::VersionRenders::default(),
            files: HashMap::new(),
            volumes: HashMap::new(),
            nodes: HashMap::new(),
            folder_places: folder_terms::FolderPlaces::default(),
            backups: HashMap::new(),
            backup_badges: Shown::No,
            map_feed: None,
            fed: (Vec::new(), Vec::new()),
            copied: None,
        }
    }
}

/// An image scaled to no larger than [`THUMB`]: what a thread reading
/// thumbnails sends, so the interface thread never scales a full-size
/// preview (scaling a small one again costs a copy).
pub fn small(image: &Image) -> Image {
    let r = image.region();
    let scale = (f64::from(THUMB) / f64::from(r.width.max(r.height).max(1))).min(1.0);
    let w = ((f64::from(r.width) * scale).round() as u32).max(1);
    let h = ((f64::from(r.height) * scale).round() as u32).max(1);
    let at = |v: i64| (v as f64 * scale).floor() as i64;
    image.sample_at(
        Region {
            x: at(r.x),
            y: at(r.y),
            width: w,
            height: h,
        },
        scale,
    )
}

/// An 8-bit sRGB thumbnail as a picture for a texture.
pub fn rgb_image(rgb: &helios_thumbs::Rgb8) -> ColorImage {
    ColorImage::from_rgb([rgb.width as usize, rgb.height as usize], &rgb.pixels)
}

/// A picture turned `turns` quarters clockwise (L9's rotation): its
/// pixels moved, nothing decoded again.
pub fn turned(image: ColorImage, turns: u8) -> ColorImage {
    let [w, h] = image.size;
    let at = |x: usize, y: usize| image.pixels[y * w + x];
    match turns % 4 {
        0 => image,
        2 => {
            let mut pixels = image.pixels.clone();
            pixels.reverse();
            ColorImage::new([w, h], pixels)
        }
        quarter => {
            // The new picture is h wide and w high; its pixel (x, y)
            // comes from (y, h - 1 - x) turned clockwise, from
            // (w - 1 - y, x) turned counter-clockwise.
            let mut pixels = Vec::with_capacity(w * h);
            for y in 0..w {
                for x in 0..h {
                    pixels.push(if quarter == 1 {
                        at(y, h - 1 - x)
                    } else {
                        at(w - 1 - y, x)
                    });
                }
            }
            ColorImage::new([h, w], pixels)
        }
    }
}

/// An image in the working space (linear Rec.2020) as an sRGB picture no
/// larger than [`THUMB`].
pub fn thumbnail(image: &Image) -> ColorImage {
    srgb(&small(image))
}

/// An image in the working space (linear Rec.2020) as an sRGB picture,
/// at its size.
pub fn srgb(small: &Image) -> ColorImage {
    use helios_photo::color;
    let (w, h) = (small.region().width, small.region().height);
    let to_srgb = color::mul(
        &color::inverse(&color::SRGB_TO_XYZ).expect("invertible primaries"),
        &color::REC2020_TO_XYZ,
    );
    let n = small.channels() as usize;
    let pixels = small
        .data()
        .chunks_exact(n)
        .map(|p| {
            let rgb = [0, 1, 2].map(|c| f64::from(p[c.min(n - 1)]));
            let v = color::apply(&to_srgb, rgb)
                .map(|v| (color::srgb_encode(v.clamp(0.0, 1.0)) * 255.0).round() as u8);
            Color32::from_rgb(v[0], v[1], v[2])
        })
        .collect();
    ColorImage::new([w as usize, h as usize], pixels)
}

/// The badges' words for an image not at hand, translated.
struct PresenceWords {
    /// The context the per-photo words (where an offline copy is) are
    /// translated in.
    ctx: egui::Context,
    missing: String,
    backed_up: String,
    short: String,
    unverified: String,
    no_backup: String,
    changed: String,
    soft: String,
    blown: String,
    crushed: String,
    quick: String,
    versions: String,
    edited: String,
}

impl PresenceWords {
    fn of(ctx: &egui::Context) -> Self {
        Self {
            ctx: ctx.clone(),
            missing: crate::i18n::text(ctx, Message::new("gui-library-badge-missing", "missing")),
            backed_up: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-backed-up", "backed up"),
            ),
            short: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-backup-short", "backup short"),
            ),
            unverified: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-backup-unverified", "unverified"),
            ),
            no_backup: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-no-backup", "no backup"),
            ),
            changed: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-changed-outside", "changed outside"),
            ),
            soft: crate::i18n::text(ctx, Message::new("gui-library-badge-soft", "soft focus")),
            blown: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-blown", "blown highlights"),
            ),
            crushed: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-crushed", "crushed shadows"),
            ),
            quick: crate::i18n::text(ctx, Message::new("gui-library-badge-quick", "quick")),
            versions: crate::i18n::text(
                ctx,
                Message::new("gui-library-badge-versions", "versions"),
            ),
            edited: crate::i18n::text(ctx, Message::new("gui-library-badge-edited", "edited")),
        }
    }
}

/// The images the views show.
/// What a Results view drew this pass: its response and what its steps
/// ran.
struct Drawn {
    response: egui::Response,
    signals: Vec<Signal<String>>,
}

struct Items<'a> {
    entries: &'a [Entry],
    order: &'a [usize],
    /// Stacks shown (a filter flattens them).
    stacks: bool,
    revision: u64,
    words: &'a PresenceWords,
    /// Each photo's backups, when the badges show.
    backups: Option<&'a HashMap<String, BackupMark>>,
    /// The photos in the quick collection.
    quick: &'a HashSet<String>,
    /// How many heads the photos with more than one have.
    heads: &'a HashMap<String, usize>,
    /// The volumes the vault knows: the disk an offline photo names.
    volumes: &'a HashMap<String, VolumeNote>,
    /// Why photos show no picture (`crate::no_picture`).
    no_pictures: &'a HashMap<String, Reason>,
    /// The photo operations running or failed (`crate::photo_ops`).
    operations: &'a crate::photo_ops::States,
    /// When the cells are drawn: an operation shows past its delay.
    now: std::time::Instant,
}

impl Items<'_> {
    fn entry(&self, i: usize) -> &Entry {
        &self.entries[self.order[i]]
    }
}

impl LibraryItems<String> for Items<'_> {
    fn len(&self) -> usize {
        self.order.len()
    }

    fn key(&self, index: usize) -> String {
        self.entry(index).id.clone()
    }

    fn label(&self, index: usize) -> String {
        self.entry(index).name.clone()
    }

    fn marks(&self, index: usize) -> Marks {
        self.entry(index).marks()
    }

    fn stack(&self, index: usize) -> Option<Stack<String>> {
        let s = self.entry(index).stack.as_ref().filter(|_| self.stacks)?;
        Some(Stack {
            top: s.top.clone(),
            count: s.count,
        })
    }

    /// Status badges are icons of the icon registry, each named in the
    /// interface's language (its tooltip, and said after the cell's name);
    /// the file type and the versions count stay short text, as every
    /// photo application shows them.
    fn badges(&self, index: usize) -> Vec<Badge> {
        let entry = self.entry(index);
        let path = std::path::Path::new(&entry.name);
        let mut badges = Vec::new();
        if path.extension().is_some() && helios_load::Kind::of(path) == helios_load::Kind::Raw {
            badges.push(Badge::new("RAW"));
        }
        // Not at hand: on a disk not plugged in, or gone.
        match entry.presence {
            helios_vault::Presence::Present => {}
            // A symbol for where it is, named for its tooltip: a node
            // not reached, or a disk not plugged in.
            helios_vault::Presence::Offline => {
                let volume = entry
                    .offline_on
                    .as_deref()
                    .and_then(|v| self.volumes.get(v));
                let absence = absence_of(entry, volume);
                let said = crate::i18n::text(&self.words.ctx, crate::no_picture::words(&absence));
                badges.push(Badge::icon(absence.icon(), said).tone(BadgeTone::Warning));
            }
            helios_vault::Presence::Missing => {
                badges.push(
                    Badge::icon("phosphor:link-break", &self.words.missing).tone(BadgeTone::Danger),
                );
            }
        }
        // No picture to show, and why: fetching from its node, its node
        // offline, the fetch or the read failed.
        if let Some(no) = self.no_pictures.get(&entry.id) {
            let said = crate::i18n::text(&self.words.ctx, crate::no_picture::words(no));
            let tone = if no.on_the_way() {
                BadgeTone::Info
            } else {
                BadgeTone::Warning
            };
            badges.push(Badge::icon(no.icon(), said).tone(tone));
        }
        // An operation being written on it past its delay, or failed:
        // its symbol, the operation and where it writes, or why it
        // failed, in its tooltip.
        if let Some(op) = self.operations.shown(&entry.id, self.now) {
            let tone = match op {
                crate::photo_ops::Shown::Writing(_) => BadgeTone::Info,
                crate::photo_ops::Shown::Failed(..) => BadgeTone::Danger,
            };
            badges.push(Badge::icon(op.icon(), op.words(&self.words.ctx)).tone(tone));
        }
        // Its file rewritten by another application, not acknowledged.
        if entry.changed_outside.is_some() {
            badges.push(
                Badge::icon("phosphor:arrows-clockwise", &self.words.changed).tone(BadgeTone::Info),
            );
        }
        if self.quick.contains(&entry.id) {
            badges.push(Badge::icon("phosphor:lightning", &self.words.quick).tone(BadgeTone::Info));
        }
        // Its edit changed it from the original. TODO: declared through
        // the thumbnail badge contract (`BadgeDecl` over an `edited` fact,
        // docs/design/thumbnail-badges.md, slice 4) once it exists.
        if entry.edited {
            badges.push(
                Badge::icon("phosphor:pencil-simple", &self.words.edited).tone(BadgeTone::Info),
            );
        }
        // Its versions (L10, L-C5 B): copies and darktable duplicates,
        // counted, one cell for the photo.
        if let Some(&n) = self.heads.get(&entry.id).filter(|n| **n > 1) {
            badges.push(Badge::new(format!("{n} {}", self.words.versions)).tone(BadgeTone::Info));
        }
        if let Some(mark) = self.backups.and_then(|b| b.get(&entry.id)) {
            let w = self.words;
            badges.push(match mark {
                BackupMark::Met => {
                    Badge::icon("phosphor:shield-check", &w.backed_up).tone(BadgeTone::Success)
                }
                BackupMark::Short => {
                    Badge::icon("phosphor:shield-warning", &w.short).tone(BadgeTone::Warning)
                }
                BackupMark::Unverified => {
                    Badge::icon("phosphor:seal-question", &w.unverified).tone(BadgeTone::Info)
                }
                BackupMark::None => {
                    Badge::icon("phosphor:shield-slash", &w.no_backup).tone(BadgeTone::Danger)
                }
            });
        }
        // The culling measures, once measured: soft focus, blown
        // highlights, crushed shadows.
        if entry.focus.is_some_and(cull::soft) {
            badges
                .push(Badge::icon("phosphor:drop-half", &self.words.soft).tone(BadgeTone::Warning));
        }
        if entry.clip_white.is_some_and(|w| w > cull::CLIPPED_WHITE) {
            badges.push(Badge::icon("phosphor:sun", &self.words.blown).tone(BadgeTone::Warning));
        }
        if entry.clip_black.is_some_and(|b| b > cull::CLIPPED_BLACK) {
            badges.push(Badge::icon("phosphor:moon", &self.words.crushed).tone(BadgeTone::Warning));
        }
        badges
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

/// The large thumbnails a Compare drew ([`Library::ask_compare_large`]).
struct LargeDrawn {
    /// Its window's pass (`cumulative_pass_nr`).
    pass: u64,
    keys: Vec<String>,
}

/// What the Compare panel draws: an image's head version rendered once
/// it is, its thumbnail (a raw's embedded preview) until then.
struct CompareThumbs<'a> {
    heads: &'a HashMap<String, HeadTexture>,
    /// The cache's large entries, drawn until a render lands.
    large_textures: &'a HashMap<String, Turnable>,
    thumbs: Thumbs<'a>,
}

impl ThumbSource<String> for CompareThumbs<'_> {
    fn thumb(&self, key: &String, size: u32) -> Thumb {
        match self.heads.get(key) {
            Some(h) => {
                let [w, ht] = h.texture.texture().size();
                Thumb::Ready {
                    texture: h.texture.texture().id(),
                    size: [w as u32, ht as u32],
                }
            }
            None => match self.large_textures.get(key).map(Turnable::texture) {
                Some(t) => {
                    let [w, h] = t.size();
                    Thumb::Ready {
                        texture: t.id(),
                        size: [w as u32, h as u32],
                    }
                }
                None => self.thumbs.thumb(key, size),
            },
        }
    }
}

/// The thumbnails received so far.
struct Thumbs<'a> {
    textures: &'a Resident,
    /// The pass drawn, in its window (what a texture's last use counts).
    pass: Pass,
    /// Where the cells the grid builds are recorded, when it does.
    in_view: Option<&'a RefCell<Vec<String>>>,
    /// Set when the cells in view change.
    changed: Option<&'a std::cell::Cell<bool>>,
}

impl ThumbSource<String> for Thumbs<'_> {
    fn thumb(&self, key: &String, _size: u32) -> Thumb {
        match self.textures.draw(key, self.pass) {
            Some(t) => {
                let [w, h] = t.size();
                Thumb::Ready {
                    texture: t.id(),
                    size: [w as u32, h as u32],
                }
            }
            None => Thumb::Pending { average: None },
        }
    }

    fn wanted(&self, keys: &[String], _size: u32) {
        if let Some(in_view) = self.in_view {
            let mut in_view = in_view.borrow_mut();
            if in_view.as_slice() != keys {
                *in_view = keys.to_vec();
                if let Some(changed) = self.changed {
                    changed.set(true);
                }
            }
        }
    }
}

impl Library {
    /// The application whose steps the marks run through.
    pub fn set_app(&mut self, app: AppHandle) {
        self.app = Some(app);
    }

    /// Where the images' files are, by id (their first present copy).
    pub fn set_files(&mut self, files: impl IntoIterator<Item = (String, PathBuf)>) {
        self.files = files.into_iter().collect();
    }

    /// Where an image's file is, when it is on disk here: not a file on
    /// another node ([`Library::on_node`]), which is fetched to be read.
    /// Only to name the file: Clippy bans it in this crate, a display
    /// asks the photo-access layer for a photo's bytes (Compare's
    /// renders, [`crate::compare_originals`]).
    pub fn file(&self, id: &str) -> Option<&Path> {
        self.files
            .get(id)
            .map(PathBuf::as_path)
            .filter(|p| !helios_vault::is_remote(p))
    }

    /// The place of an image's file on another node, reached now, when
    /// that is where it is read from (the photo-access layer's node-link
    /// driver fetches it).
    pub fn on_node(&self, id: &str) -> Option<&Path> {
        self.files
            .get(id)
            .map(PathBuf::as_path)
            .filter(|p| helios_vault::is_remote(p))
    }

    /// The volumes the vault knows: what an offline photo names.
    pub fn set_volumes(&mut self, volumes: &[helios_storage::Volume]) {
        let volumes: HashMap<String, VolumeNote> = volumes
            .iter()
            .map(|v| {
                (
                    v.id.as_str().to_string(),
                    VolumeNote {
                        name: v.name.clone(),
                        last_seen: v.last_seen.as_ref().map(|s| (s.at, s.node.clone())),
                        online: v.online(),
                        mount: v.mount.clone(),
                        icon: volume_icon(v.kind),
                        last_mount: v.last_seen.as_ref().and_then(|s| s.mount.clone()),
                    },
                )
            })
            .collect();
        if self.volumes != volumes {
            self.volumes = volumes;
            self.shown_changed();
            // The folders tree names its volumes from them.
            self.map_physical();
        }
    }

    /// Each photo's backups, by id, read once per refresh; `badges`: the
    /// library has a strategy, so the grid shows them. The `backup:`
    /// words of the search field match on them.
    pub fn set_backups(&mut self, backups: HashMap<String, BackupMark>, badges: bool) {
        let badges = if badges { Shown::Yes } else { Shown::No };
        if self.backups == backups && self.backup_badges == badges {
            return;
        }
        self.backups = backups;
        self.backup_badges = badges;
        // Backups changed: a `backup:` term may take other photos.
        if self.view.filter.text.to_lowercase().contains("backup:") {
            self.ask_query();
        }
        self.reorder();
    }

    /// What a backup state is measured against: the library's strategy
    /// and backup volumes (`helios_storage::strategy::rule`).
    pub fn set_backup_rule(&mut self, rule: helios_vault::Backups) {
        if self.backup_rule != rule {
            self.backup_rule = rule;
            self.ask_query();
        }
    }

    /// The backup rule the facets count against: only when the library
    /// has a strategy (its badges show).
    pub fn facet_rule(&self) -> Option<&helios_vault::Backups> {
        (self.backup_badges == Shown::Yes).then_some(&self.backup_rule)
    }

    /// The facet counts of the filter, as the vault counted them.
    pub fn set_facets(&mut self, facets: helios_vault::Facets) {
        self.shown_changed();
        self.view.facets = Some(facets);
    }

    /// Whether culling auto-advances in the gallery in force (the one
    /// the user works in, outside a pass): after a rating, flag or
    /// reject from the keyboard, the cursor moves to the next photo.
    pub fn auto_advance(&self) -> bool {
        self.view.auto_advance
    }

    /// Turns auto-advance on or off in the gallery in force; the other
    /// galleries keep theirs.
    pub fn set_auto_advance(&mut self, on: bool) {
        self.view.auto_advance = on;
    }

    /// How the gallery in force shows its results.
    pub fn results(&self) -> helios_template::ResultsDesc {
        self.view.results()
    }

    /// Shows the gallery in force's results as `results` says (from the
    /// workspace: nothing to keep again).
    pub fn set_results(&mut self, results: &helios_template::ResultsDesc) {
        self.view.set_results(results);
        self.view.results_changed = false;
    }

    /// How the gallery in force shows its results: thumbnails, a list or
    /// details in columns, as its view menu sets it (`library.view.set`
    /// from the bus); kept with the view as the menu's choice is.
    pub fn set_results_mode(&mut self, mode: helios_template::ResultsMode) {
        if self.view.mode != mode {
            self.view.mode = mode;
            self.view.results_changed = true;
            self.shown_changed();
        }
    }

    /// How the gallery in force shows a photo's versions: a badge on its
    /// one cell, or a cell each (`library.view.set`'s `versions`); kept
    /// with the view as its mode is.
    pub fn set_versions_shown(&mut self, versions: helios_template::VersionsShown) {
        if self.view.versions != versions {
            self.view.versions = versions;
            self.view.results_changed = true;
            self.revision += 1;
            self.shown_changed();
        }
    }

    /// The galleries whose results the user showed another way (mode,
    /// size) since the last call, with how they show now: for the host
    /// to keep with the workspace.
    pub fn take_results_changes(&mut self) -> Vec<(String, helios_template::ResultsDesc)> {
        let mut out = Vec::new();
        let galleries = std::iter::once((&self.view_id, &mut self.view))
            .chain(self.parked.iter_mut().map(|(id, g)| (&*id, g)));
        for (id, g) in galleries {
            if std::mem::take(&mut g.results_changed) {
                out.push((id.clone(), g.results()));
            }
        }
        out
    }

    /// The id of the gallery in force: the one the filter, restriction
    /// and selection methods act on.
    pub fn gallery_id(&self) -> &str {
        &self.view_id
    }

    /// The galleries' ids, the one in force first.
    pub fn gallery_ids(&self) -> Vec<String> {
        std::iter::once(self.view_id.clone())
            .chain(self.parked.iter().map(|(id, _)| id.clone()))
            .collect()
    }

    /// Puts the gallery `id` in force, made showing everything the first
    /// time. Each gallery keeps its own sort ([`Library::gallery_sort`]);
    /// one without shows the entries in the library's.
    pub fn activate(&mut self, id: &str) {
        if self.view_id == id {
            return;
        }
        let (incoming, made) = match self.parked.iter().position(|(g, _)| g == id) {
            Some(i) => (self.parked.swap_remove(i).1, false),
            None => (Gallery::new(&format!("{LIBRARY}.{id}")), true),
        };
        let out = std::mem::replace(&mut self.view, incoming);
        let out_id = std::mem::replace(&mut self.view_id, id.to_string());
        self.parked.push((out_id, out));
        if made {
            self.reorder_view();
        }
    }

    /// Runs `f` with the gallery `id` in force, then puts back the one
    /// that was.
    pub fn with_gallery<R>(&mut self, id: &str, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.view_id.clone();
        self.activate(id);
        let out = f(self);
        self.activate(&before);
        out
    }

    /// The gallery the user works in: commands without a gallery of
    /// their own act on it.
    pub fn focused_gallery(&self) -> &str {
        &self.focused
    }

    /// Makes the gallery `id` the one commands without a gallery act
    /// on, while it is there (a command run in the topology it displays,
    /// `crate::command_origin`): the gallery that was, to put back.
    pub fn focus_gallery(&mut self, id: &str) -> Option<String> {
        if !self.has_gallery(id) || self.focused == id {
            return None;
        }
        let was = std::mem::replace(&mut self.focused, id.to_string());
        self.activate_focused();
        Some(was)
    }

    /// Puts the gallery the user works in in force.
    pub fn activate_focused(&mut self) {
        let id = self.focused.clone();
        self.activate(&id);
    }

    /// The filter keys the search knows.
    pub fn search_keys(&self) -> &SearchKeys {
        &self.search_keys
    }

    /// Where a module declares its filter keys (`library.search.keys`
    /// once the hook kernel exists).
    pub fn search_keys_mut(&mut self) -> &mut SearchKeys {
        &mut self.search_keys
    }

    /// The facet counts shown, once counted.
    pub fn facets(&self) -> Option<&helios_vault::Facets> {
        self.view.facets.as_ref()
    }

    /// Reads the folders tree through `reads`, the kernel over the
    /// node's tree service (`trees.sources`, `trees.get`), from now on.
    pub fn attach_trees(&mut self, reads: Arc<egui_pop::api::reads::ReadKernel>) {
        self.physical.reads = Some(reads);
    }

    /// The host's turn: the folders tree's snapshots read (never
    /// waiting: what the kernel holds now), and mapped to the tree shown
    /// when one is new. The drawing only shows the tree mapped.
    pub fn follow_trees(&mut self) {
        use helios_node_core::trees::{GET, LOCAL, NODE, PHYSICAL, SOURCES};
        use serde_json::json;
        let Some(reads) = self.physical.reads.clone() else {
            return;
        };
        let Some(listed) = reads.read(SOURCES, &json!({ "kind": PHYSICAL })).value else {
            return;
        };
        let mut seen = Vec::new();
        let mut trees = Vec::new();
        for row in listed["sources"].as_array().into_iter().flatten() {
            let source = row["source"].as_str().unwrap_or(LOCAL).to_string();
            let read = reads.read(GET, &json!({ "kind": PHYSICAL, "source": source }));
            let Some(tree) = read.value.filter(|t| t["nodes"].is_array()) else {
                continue;
            };
            seen.push((
                source.clone(),
                tree["version"].as_u64().unwrap_or(0),
                tree["online"].as_bool().unwrap_or(true),
                tree["last_seen"].as_u64(),
            ));
            trees.push((
                source,
                row["name"].as_str().unwrap_or_default().to_string(),
                tree,
            ));
        }
        if trees.is_empty() || (self.physical.tree.is_some() && seen == self.physical.seen) {
            return;
        }
        let mut counts = helios_vault::VolumeFolders::new();
        let mut nodes = HashMap::new();
        for ((source, name, tree), (_, _, online, last_seen)) in trees.into_iter().zip(&seen) {
            if let Some(node) = source.strip_prefix(NODE) {
                if !name.is_empty() {
                    crate::host::name_node(node, &name);
                }
                nodes.insert(
                    node.to_string(),
                    NodeNote {
                        name,
                        last_seen: *last_seen,
                        online: *online,
                    },
                );
            }
            for n in tree["nodes"].as_array().into_iter().flatten() {
                if n["level"] != "folder" {
                    continue;
                }
                let (Some(key), Some(count)) = (n["key"].as_str(), n["count"].as_u64()) else {
                    continue;
                };
                let volume = n["volume"]
                    .as_str()
                    .map(|v| helios_vault::storage::VolumeId(v.to_string()));
                counts
                    .entry(volume)
                    .or_default()
                    .insert(key.to_string(), count);
            }
        }
        self.physical.seen = seen;
        self.physical.counts = counts;
        self.nodes = nodes;
        self.map_physical();
    }

    /// Maps the snapshots' counts to the tree shown, with the volumes'
    /// and the nodes' names as known now.
    fn map_physical(&mut self) {
        if self.physical.seen.is_empty() {
            self.folder_places = folder_terms::FolderPlaces::of(&[], &self.nodes);
            return;
        }
        let tree = node_tree(&self.physical.counts, &self.volumes, &self.nodes);
        self.folder_places = folder_terms::FolderPlaces::of(&tree, &self.nodes);
        self.physical.tree = Some(tree);
        self.shown_changed();
        if let Some(ctx) = &self.physical.ctx {
            ctx.request_repaint();
        }
    }

    /// Whether a read the drawing asked (the virtual folders) waits for
    /// the host's pass: a window drawn apart asks the main window's pass
    /// for it, input or not.
    pub fn wants_host_read(&self) -> bool {
        self.vfolders_wanted()
    }

    /// The folders tree of this computer, once counted: its volumes,
    /// each with its top folders and theirs below.
    pub fn folder_tree(&self) -> Option<Vec<VolumeNode>> {
        let nodes = self.node_tree()?;
        Some(
            nodes
                .iter()
                .find(|n| n.node.is_none())
                .map(|n| n.volumes.clone())
                .unwrap_or_default(),
        )
    }

    /// The whole folders tree, once the tree service built it: this
    /// computer, then each other node of the library, each with its
    /// volumes and folders.
    pub fn node_tree(&self) -> Option<&[NodeTree]> {
        self.physical.tree.as_deref()
    }

    /// The context repainted when a new folders tree is mapped.
    pub(crate) fn trees_context(&mut self, ctx: &egui::Context) {
        if self.physical.ctx.is_none() {
            self.physical.ctx = Some(ctx.clone());
        }
        if let Some(reads) = &self.physical.reads {
            reads.set_context(ctx);
        }
    }

    /// The other nodes this one knows, by vault id: what the folders tree
    /// names them and whether each is reached. The tree service's
    /// snapshots set them; a host without it (a test) sets them here.
    pub fn set_nodes(&mut self, nodes: HashMap<String, NodeNote>) {
        if self.nodes != nodes {
            self.nodes = nodes;
            self.map_physical();
            self.shown_changed();
        }
    }

    /// The folder the filter is scoped to: the stored key its `folder:`
    /// term stands for, whatever form it is written in
    /// ([`folder_terms`]).
    pub fn folder(&self) -> Option<String> {
        helios_terms(&self.view.filter.text)
            .folder
            .map(|f| self.folder_key(f))
    }

    /// The stored key a `folder:` value stands for: itself when no
    /// folder known answers it.
    fn folder_key(&self, value: String) -> String {
        self.folder_places.key_of(&value).unwrap_or(value)
    }

    /// The folders known and the nodes' names, as the `folder:` key's
    /// readable forms read them.
    pub fn folder_places(&self) -> &folder_terms::FolderPlaces {
        &self.folder_places
    }

    /// Scopes the library to a folder and below (its `folder:` term in
    /// the filter, in place of any other), or to no folder; the rest of
    /// the filter is kept. The term is written in its shortest readable
    /// form (`folder:cloudy:…/Japon/DCIM`), never with a node's key.
    pub fn set_folder(&mut self, folder: Option<&str>) {
        let mut words: Vec<String> = tokens(&self.view.filter.text)
            .into_iter()
            .filter(|t| !t.to_lowercase().starts_with("folder:"))
            .collect();
        if let Some(folder) = folder {
            let key = self
                .folder_places
                .key_of(folder)
                .unwrap_or_else(|| folder.to_string());
            words.push(format!(
                "folder:{}",
                quoted(&self.folder_places.readable(&key))
            ));
        }
        let filter = Filter {
            text: words.join(" "),
            ..self.view.filter.clone()
        };
        self.set_filter(filter);
    }

    /// The collection the filter is scoped to (its `collection:` term).
    pub fn collection(&self) -> Option<String> {
        helios_terms(&self.view.filter.text).collection
    }

    /// Scopes the library to a collection (its `collection:` term in the
    /// filter, in place of any other), or to none; the rest of the filter
    /// is kept.
    pub fn set_collection(&mut self, id: Option<&str>) {
        let mut words: Vec<String> = tokens(&self.view.filter.text)
            .into_iter()
            .filter(|t| !t.to_lowercase().starts_with("collection:"))
            .collect();
        if let Some(id) = id {
            words.push(format!("collection:{}", quoted(id)));
        }
        let filter = Filter {
            text: words.join(" "),
            ..self.view.filter.clone()
        };
        self.set_filter(filter);
    }

    /// The quick collection the view in force shows (its `collection:`
    /// term names one): what photos dragged out of it leave, dropped on
    /// another.
    pub fn shown_quick(&self) -> Option<String> {
        let id = self.collection()?;
        (id == helios_vault::collections::QUICK || self.quick_collection(&id).is_some())
            .then_some(id)
    }

    /// Makes the panel's `rect` a drop target for photos, as the quick
    /// collection `id`'s row in the Albums section is: photos dragged out
    /// of another quick collection move in (Ctrl copies), others are
    /// added; photos dragged out of this one are not taken.
    pub fn quick_drop_target(&self, ui: &mut Ui, id: &str, rect: egui::Rect) {
        let from_here =
            drag::payload::<DraggedPhotos>(ui.ctx()).is_some_and(|p| p.1.as_deref() == Some(id));
        if from_here {
            return;
        }
        let area = ui.interact(
            rect,
            egui::Id::unique(("helios.library.quick.drop", id)),
            egui::Sense::hover(),
        );
        drop_target(&area, DropOn::Quick(id.to_string()), None, &self.drop_hover);
    }

    /// The import session the filter is scoped to (its `import:` term).
    pub fn import_session(&self) -> Option<String> {
        helios_terms(&self.view.filter.text).import
    }

    /// Scopes the library to an import session (its `import:` term in
    /// the filter, in place of any other), or to none; the rest of the
    /// filter is kept. With `select`, its photos are all selected once
    /// its query answers.
    pub fn show_import(&mut self, id: Option<&str>, select: bool) {
        let mut words: Vec<String> = tokens(&self.view.filter.text)
            .into_iter()
            .filter(|t| !t.to_lowercase().starts_with("import:"))
            .collect();
        if let Some(id) = id {
            words.push(format!("import:{}", quoted(id)));
        }
        let filter = Filter {
            text: words.join(" "),
            ..self.view.filter.clone()
        };
        self.select_session = id.filter(|_| select).map(String::from);
        self.set_filter(filter);
    }

    /// The import sessions the Imports section lists, newest first.
    pub fn imports(&self) -> &[ImportSession] {
        &self.imports
    }

    /// The import sessions as the host read them, newest first.
    pub fn set_imports(&mut self, imports: Vec<ImportSession>) {
        self.shown_changed();
        self.imports = imports;
    }

    /// The vault's albums, as last read (none before the host reads them).
    pub fn albums(&self) -> Option<&[helios_vault::collections::Album]> {
        self.albums.as_deref()
    }

    /// How many photos of the Library an album holds (a photo taken out
    /// of the Library since does not count); a smart album, how many its
    /// rules selected when the albums were read; a set, how many its
    /// members held together then.
    pub fn album_count(&self, album: &helios_vault::collections::Album) -> usize {
        if album.is_smart() || album.is_set() {
            return album.count.unwrap_or(0);
        }
        album
            .images
            .iter()
            .filter(|i| self.index.contains_key(*i))
            .count()
    }

    /// The target quick collection's photos, by id, as last read (those
    /// taken out of the Library since among them).
    pub fn quick(&self) -> &[String] {
        &self.quick
    }

    /// Every quick collection, the first one first, as last read.
    pub fn quick_collections(&self) -> &[helios_vault::collections::QuickCollection] {
        &self.quicks
    }

    /// The target quick collection's key.
    pub fn quick_target(&self) -> &str {
        &self.quick_target
    }

    /// The quick collection `id`, as last read.
    pub fn quick_collection(
        &self,
        id: &str,
    ) -> Option<&helios_vault::collections::QuickCollection> {
        self.quicks.iter().find(|q| q.id == id)
    }

    /// How many photos of the Library the quick collection `id` holds.
    pub fn quick_count_of(&self, id: &str) -> usize {
        self.quick_collection(id).map_or(0, |q| {
            q.images
                .iter()
                .filter(|i| self.index.contains_key(*i))
                .count()
        })
    }

    /// The quick collections as the vault holds them, and the target's
    /// key; the photos of the one shown are asked again when they
    /// changed.
    pub fn set_quick_collections(
        &mut self,
        quicks: Vec<helios_vault::collections::QuickCollection>,
        target: String,
    ) {
        if self.quicks == quicks && self.quick_target == target {
            return;
        }
        let shown = self.collection();
        let ask = shown
            .as_deref()
            .is_some_and(|id| images_of(&self.quicks, id) != images_of(&quicks, id));
        self.quicks = quicks;
        self.quick_target = target;
        self.shown_changed();
        if ask {
            self.ask_query();
        }
    }

    /// The Albums section's row photos were dragged over last pass, and
    /// whether it takes them.
    pub fn drop_hover(&self) -> Option<(DropOn, bool)> {
        let h = self.drop_hover.take();
        self.drop_hover.set(h.clone());
        h
    }

    /// Clears the row photos are dragged over, once a pass (`pass`):
    /// each sources tree drawn this pass adds to it, none clears what
    /// another found.
    pub(super) fn clear_drop_hover(&self, pass: u64) {
        if self.drop_hover_pass.get() != pass {
            self.drop_hover_pass.set(pass);
            self.drop_hover.set(None);
        }
    }

    /// How many photos of the Library the quick collection holds.
    pub fn quick_count(&self) -> usize {
        self.quick
            .iter()
            .filter(|i| self.index.contains_key(*i))
            .count()
    }

    /// How many heads the photos with more than one have, as the node
    /// counts them (`library.versions.heads`): the grid's badge follows.
    pub fn set_heads(&mut self, heads: HashMap<String, usize>) {
        if self.head_counts == heads {
            return;
        }
        self.head_counts = heads;
        self.versions_changed();
        self.revision += 1;
    }

    /// Sets one photo's head count, as a duplicate's answer gives it.
    pub fn set_heads_of(&mut self, image: &str, heads: usize) {
        let before = if heads > 1 {
            self.head_counts.insert(image.to_string(), heads)
        } else {
            self.head_counts.remove(image)
        };
        if before != Some(heads).filter(|n| *n > 1) {
            self.revision += 1;
            // Its strip lists its heads again: one came or went.
            self.versions.retain(|(id, _)| id != image);
            self.versions_asked.retain(|id| id != image);
        }
    }

    /// How many heads a photo has, when more than one.
    pub fn heads_of(&self, image: &str) -> Option<usize> {
        self.head_counts.get(image).copied()
    }

    /// The quick collection as the vault holds it: the grid's badges
    /// follow, and its photos are asked again when it is shown.
    pub fn set_quick(&mut self, images: Vec<String>) {
        if self.quick == images {
            return;
        }
        self.shown_changed();
        self.quick_set = images.iter().cloned().collect();
        self.quick = images;
        if self
            .collection()
            .as_deref()
            .is_some_and(|c| c == self.quick_target)
        {
            self.ask_query();
        }
        self.reorder();
    }

    /// Whether the host must read the albums ([`Library::set_albums`]),
    /// once.
    pub fn take_albums_wanted(&mut self) -> bool {
        std::mem::replace(&mut self.albums_wanted, Wanted::No) == Wanted::Yes
    }

    /// The albums as the vault holds them; the photos of the album shown
    /// are asked again.
    pub fn set_albums(&mut self, albums: Vec<helios_vault::collections::Album>) {
        self.shown_changed();
        self.albums = Some(albums);
        if self.collection().is_some() {
            self.ask_query();
        }
    }

    /// Asks the host to read the albums again (an undo, a redo), and the
    /// virtual folders (a folder step undone or redone changes no photo,
    /// so the Library read again would not).
    pub fn ask_albums(&mut self) {
        self.ask_keyword_references();
        self.forget_vfolders();
    }

    /// Asks the host to read again what names keywords besides the
    /// photos: the smart albums, the synonyms, the metadata templates and
    /// the pinned and recent filters. A keyword renamed or merged (or
    /// that step undone) rewrote them in the vault, and a stale copy
    /// written back would undo it.
    pub fn ask_keyword_references(&mut self) {
        self.albums_wanted = Wanted::Yes;
        self.synonyms_wanted = Wanted::Yes;
        self.templates_wanted = Wanted::Yes;
        self.filter_history_wanted = Wanted::Yes;
    }

    /// Asks an album change of the vault (`library.write`).
    pub fn edit_album(&mut self, edit: AlbumEdit) {
        self.ask_write(crate::library_write::WriteAsk::Album(
            edit,
            crate::library_history::current_batch(),
        ));
    }

    /// Asks `write` of the vault on the application's bus
    /// (`library.write`), heard after the drawing: the host's listener
    /// sends it to the node with the other writes, in ask order. With no
    /// application (a Library made alone), it is kept for a unit test to
    /// read, and dropped outside the tests.
    pub(crate) fn ask_write(&mut self, write: crate::library_write::WriteAsk) {
        match &self.app {
            Some(app) => crate::library_write::ask(&*app.bus(), write),
            None => {
                #[cfg(test)]
                self.unheard.push(write);
                #[cfg(not(test))]
                log::error!(target: "helios", "{}: no application, {write:?} dropped", crate::library_write::WRITE);
            }
        }
    }

    /// The vault query of the filter in force, its backup rule set.
    fn query_for(&self, filter: &Filter) -> Query {
        Query {
            backup_rule: Some(self.backup_rule.clone()),
            ..query_in(filter, &self.folder_places)
        }
    }

    /// The vault query of a search's rules apart from the filter in
    /// force (an agent's `helios.library.photos` `query`), its backup
    /// rule set as the filter's is.
    pub fn query_of_rules(&self, rules: helios_vault::rules::Rule) -> Query {
        Query {
            backup_rule: Some(self.backup_rule.clone()),
            rules: Some(rules),
            ..Query::default()
        }
    }

    /// Asks the host to run the filter's query again (the photos or what
    /// it measures changed); nothing without a filter.
    fn ask_query(&mut self) {
        if !self.view.filter.is_empty() {
            self.view.query = Some(self.query_for(&self.view.filter));
        }
        // Explore's counts after the filters, read again with the grid's.
        if self.view.passing_query.is_none() && self.view.passing.is_some() {
            let filters = scope::filters_of(&self.view.filter);
            self.view.passing_query = Some(self.query_for(&filters));
        }
    }

    /// A photo's backups, as last read.
    pub fn backup_of(&self, id: &str) -> Option<BackupMark> {
        self.backups.get(id).copied()
    }

    /// The volume an offline image is on, as the library names it.
    pub fn offline_volume(&self, id: &str) -> Option<VolumeNote> {
        let entry = self.entry(id)?;
        if entry.presence != helios_vault::Presence::Offline {
            return None;
        }
        let volume = entry.offline_on.as_deref()?;
        Some(
            self.volumes
                .get(volume)
                .cloned()
                .unwrap_or_else(|| VolumeNote {
                    name: volume.to_string(),
                    ..VolumeNote::default()
                }),
        )
    }

    /// What hovering an offline or missing image says: the volume it is
    /// on and when that was last seen, or that it is missing.
    pub fn presence_note(&self, id: &str) -> Option<Message> {
        match self.entry(id)?.presence {
            helios_vault::Presence::Present => None,
            helios_vault::Presence::Offline if self.entry(id)?.offline_node.is_some() => {
                Some(absence_message(self.entry(id)?, None))
            }
            helios_vault::Presence::Offline => Some(match self.offline_volume(id) {
                Some(v) => {
                    let (date, node) = v.seen();
                    Message::new(
                        "gui-library-offline-on",
                        "On { $volume }, last seen { $date } on { $node }",
                    )
                    .with("volume", v.name)
                    .with("date", date)
                    .with("node", node)
                }
                None => Message::new(
                    "gui-library-offline-unknown",
                    "On a disk that is not plugged in",
                ),
            }),
            helios_vault::Presence::Missing => Some(Message::new(
                "gui-library-missing-note",
                "Missing: its file is not where it was, and no other copy is known",
            )),
        }
    }

    /// Why an image cannot be opened, when a disk would help: "Plug in
    /// \<volume\> to open this photo", with its last-seen date. `None` for
    /// a present or missing image.
    pub fn unavailable(&self, id: &str) -> Option<Message> {
        let v = self.offline_volume(id)?;
        let (date, node) = v.seen();
        Some(
            Message::new(
                "gui-library-plug-in",
                "Plug in { $volume } to open this photo (last seen { $date } on { $node })",
            )
            .with("volume", v.name)
            .with("date", date)
            .with("node", node),
        )
    }

    /// The badges an image shows in the grid, in the interface's
    /// language: RAW, offline, missing, changed outside Helios, in the
    /// quick collection, its versions counted, its backups when the library has a strategy,
    /// and its culling measures (soft focus, blown highlights, crushed
    /// shadows) once measured.
    pub fn badges_of(&self, ctx: &egui::Context, id: &str) -> Vec<String> {
        self.badge_marks_of(ctx, id)
            .into_iter()
            .map(|(_, said)| said)
            .collect()
    }

    /// [`Library::badges_of`] with the registry icon each is drawn as
    /// (`None`: drawn as its text), for tests and agents to tell the
    /// symbols apart.
    pub fn badge_marks_of(&self, ctx: &egui::Context, id: &str) -> Vec<(Option<String>, String)> {
        let Some(&i) = self.index.get(id) else {
            return Vec::new();
        };
        let words = PresenceWords::of(ctx);
        let order = [i];
        let items = Items {
            entries: &self.entries,
            order: &order,
            stacks: false,
            revision: 0,
            words: &words,
            backups: (self.backup_badges == Shown::Yes).then_some(&self.backups),
            quick: &self.quick_set,
            heads: &self.head_counts,
            volumes: &self.volumes,
            no_pictures: &self.no_pictures,
            operations: &self.operations,
            now: std::time::Instant::now(),
        };
        items
            .badges(0)
            .iter()
            .map(|b| (b.icon.clone(), b.said().to_owned()))
            .collect()
    }

    /// Hovering an offline or missing image in a view says why: the
    /// volume it is on, or that it is missing. (A cell's id is the view's
    /// own: egui-pop's library views name them so.)
    fn presence_hover(&self, ui: &Ui, view: &str) {
        let grid = egui::Id::unique(("egui_pop_views::library", LIBRARY, view));
        for e in &self.entries {
            if e.presence == helios_vault::Presence::Present {
                continue;
            }
            let Some(r) = ui.ctx().read_response(grid.with(("cell", &e.id))) else {
                continue;
            };
            if r.hovered()
                && let Some(note) = self.presence_note(&e.id)
            {
                r.tip(crate::i18n::text(ui.ctx(), note));
                return;
            }
        }
    }

    /// An image the library holds, by id.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.index.get(id).and_then(|&i| self.entries.get(i))
    }

    /// The ids of the images in view, in order.
    pub fn ids(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.id.clone()).collect()
    }

    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        self.shown_changed();
        // A photo found changed outside Helios has a new thumbnail under
        // its key: its texture is read again.
        // A photo turned (an undo, another writer) shows its pictures
        // turned, from the pixels held.
        let mut turned = Vec::new();
        for e in &entries {
            let before = self.entry(&e.id).and_then(|old| old.changed_outside);
            if e.changed_outside.is_some() && e.changed_outside != before {
                self.forget_pictures(&e.id);
            } else if self
                .entry(&e.id)
                .is_some_and(|old| old.rotation != e.rotation)
            {
                turned.push(e.id.clone());
            }
        }
        self.entries = entries;
        self.reindex();
        for id in turned {
            self.turn_pictures(&id);
        }
        self.forget_vfolders();
        // Photos came or went: the vault answers the filter again.
        self.ask_query();
        self.reorder();
    }

    fn reindex(&mut self) {
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        let mut tags: Vec<String> = self
            .entries
            .iter()
            .flat_map(|e| e.tags.iter().cloned())
            .collect();
        tags.sort_unstable();
        tags.dedup();
        self.known_tags = tags;
        // Built again when the Keywords section is drawn.
        self.keyword_counts = None;
    }

    /// The vault's stacks: each member of one whose top image the library
    /// holds shows in it, collapsed or expanded as the vault keeps it.
    pub fn set_stacks(&mut self, stacks: &[helios_vault::Stack]) {
        for e in &mut self.entries {
            e.stack = None;
        }
        for s in stacks {
            if !self.index.contains_key(&s.top) {
                continue;
            }
            let held: Vec<usize> = s
                .members
                .iter()
                .filter_map(|m| self.index.get(m).copied())
                .collect();
            for &i in &held {
                self.entries[i].stack = Some(StackOf {
                    id: s.id.clone(),
                    top: s.top.clone(),
                    count: held.len(),
                });
            }
            self.view.state.set_expanded(s.top.clone(), s.expanded);
        }
        self.reorder();
    }

    /// Whether an image passes the filter: the vault matched it (every
    /// term runs in the vault's query). Until the vault answers a new
    /// filter, the last answer stands.
    fn passes(&self, e: &Entry) -> bool {
        self.view.only.as_ref().is_none_or(|o| o.contains(&e.id))
            && (self.view.filter.is_empty()
                || self.view.matches.as_ref().is_none_or(|m| m.contains(&e.id)))
    }

    /// What the views show, in order: a stack's top image first, its
    /// other members right after it.
    /// Something a window showing the Library draws came in.
    pub(crate) fn shown_changed(&mut self) {
        self.shown = self.shown.wrapping_add(1);
    }

    /// Where the Library stands, as a window drawn apart from the main
    /// one sees it: it changes whenever something it shows came in or
    /// moved (thumbnails and renders, marks, the entries and their order,
    /// a read answered, a selection). A window comparing it with the one
    /// it drew knows whether it has anything new to draw.
    pub fn stamp(&self) -> u64 {
        self.revision.wrapping_add(self.shown)
    }

    /// Thumbnails or renders sent and not taken yet: the next pass that
    /// draws the Library takes them.
    pub fn arrivals_waiting(&self) -> bool {
        self.sink.wake.pending.load(Ordering::SeqCst)
    }

    fn reorder(&mut self) {
        self.reorder_view();
        // The entries changed for every gallery: each shows them again.
        for i in 0..self.parked.len() {
            std::mem::swap(&mut self.view, &mut self.parked[i].1);
            self.reorder_view();
            std::mem::swap(&mut self.view, &mut self.parked[i].1);
        }
    }

    /// The gallery in force's order, from the entries and its filter.
    fn reorder_view(&mut self) {
        let stacks = self.view.filter.is_empty() && self.view.only.is_none();
        let mut order = Vec::new();
        let mut placed: HashSet<&str> = HashSet::new();
        for (i, e) in self.entries.iter().enumerate() {
            if !self.passes(e) {
                continue;
            }
            match e.stack.as_ref().filter(|_| stacks) {
                None => order.push(i),
                Some(s) => {
                    if !placed.insert(s.id.as_str()) {
                        continue;
                    }
                    let members: Vec<usize> = self
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, m)| m.stack.as_ref().is_some_and(|t| t.id == s.id))
                        .map(|(j, _)| j)
                        .collect();
                    order.extend(members.iter().filter(|&&j| self.entries[j].id == s.top));
                    order.extend(members.iter().filter(|&&j| self.entries[j].id != s.top));
                }
            }
        }
        if let Some(sort) = self.view.own_sort.filter(|s| *s != self.read_sort) {
            order = sorted_in_memory(&self.entries, order, sort);
        }
        self.view.order = order;
        self.revision += 1;
    }

    /// The ids the views show, in order (a collapsed stack's members
    /// included: the views fold them).
    pub fn shown(&self) -> Vec<String> {
        self.view
            .order
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .collect()
    }

    /// The images the views show, and of them those picked and those
    /// rejected (a reject wins over a pick).
    pub fn counts(&self) -> (usize, usize, usize) {
        let (mut picked, mut rejected) = (0, 0);
        for &i in &self.view.order {
            match self.entries[i].flag() {
                Flag::Pick => picked += 1,
                Flag::Reject => rejected += 1,
                Flag::None => {}
            }
        }
        (self.view.order.len(), picked, rejected)
    }

    /// Whether the views show the stack topped by `top` expanded.
    pub fn is_expanded(&self, top: &str) -> bool {
        self.view.state.is_expanded(&top.to_string())
    }

    /// The search field's filter in force.
    pub fn filter(&self) -> &Filter {
        &self.view.filter
    }

    /// Filters the library: its vault query waits for the host
    /// ([`Library::take_queries`]).
    pub fn set_filter(&mut self, filter: Filter) {
        // Set by code, the whole text is the field's: no chips of it.
        self.view.rules.clear();
        self.view.search.set_filter(filter.clone());
        self.filtered(filter);
    }

    fn filtered(&mut self, filter: Filter) {
        self.view.only = None;
        self.view.query = (!filter.is_empty()).then(|| self.query_for(&filter));
        // A new selection: its fill empties the grid until it is answered
        // (`helios.library.fill`). The same filter again is a re-read.
        self.view.query_fresh =
            !filter.is_empty() && (self.view.query_fresh || filter != self.view.filter);
        if filter.is_empty() {
            self.view.matches = None;
            self.view.facets = None;
            // No query for every photo: a late answer to the last one is
            // dropped.
            self.view.awaiting = None;
            self.view.waiting = None;
        }
        self.view.filter = filter;
        self.reorder_view();
    }

    /// The library's sort (`library.sort`): the order the photos are
    /// read in, shown by every gallery without a sort of its own.
    pub fn sort(&self) -> helios_vault::Order {
        self.read_sort
    }

    /// Sorts the library: the host reads it again in that order
    /// ([`Library::take_resort`]); the selection follows its photos. The
    /// galleries with a sort of their own keep it.
    pub fn set_sort(&mut self, sort: helios_vault::Order) {
        if sort != self.read_sort {
            self.shown_changed();
            self.read_sort = sort;
            self.view.resort = Some(sort);
        }
    }

    /// The gallery in force's sort: its own (a pane sorted apart,
    /// `library.view.set`), else the library's.
    pub fn gallery_sort(&self) -> helios_vault::Order {
        self.view.own_sort.unwrap_or(self.read_sort)
    }

    /// The gallery in force's own sort, when it has one: what its pane
    /// keeps with the layout.
    pub fn own_sort(&self) -> Option<helios_vault::Order> {
        self.view.own_sort
    }

    /// Sorts the gallery in force alone (`None`: as the library is), its
    /// photos ordered here from what the entries hold, the other
    /// galleries left as they are. A sort the entries do not hold
    /// ([`sorts_in_memory`]) is the library's to read: none is kept.
    pub fn set_gallery_sort(&mut self, sort: Option<helios_vault::Order>) {
        let sort = sort.filter(|s| sorts_in_memory(s.by));
        if sort != self.view.own_sort {
            self.shown_changed();
            self.view.own_sort = sort;
            self.reorder_view();
        }
    }

    /// Asks the host to read the photos again in the sort (they were read
    /// in another).
    pub fn ask_resort(&mut self) {
        self.view.resort = Some(self.read_sort);
    }

    /// Whether the photos must be read again in the sort, once.
    pub fn take_resort(&mut self) -> bool {
        let mut any = self.view.resort.take().is_some();
        for (_, g) in &mut self.parked {
            any |= g.resort.take().is_some();
        }
        any
    }

    /// The filter in force used (applied, a facet, a folder or an album
    /// chosen): first of the recent filters.
    pub fn record_filter(&mut self) {
        self.view.typed = None;
        let filter = self.view.filter.clone();
        if let Some(h) = &mut self.filter_history {
            if h.record(&filter) {
                self.filter_history_write = Wanted::Yes;
            }
        } else if !filter.is_empty() {
            self.used_early.retain(|f| *f != filter);
            self.used_early.push(filter);
        }
    }

    /// Filters the library with `filter`, used: recorded as recent.
    pub fn apply_filter(&mut self, filter: Filter) {
        self.set_filter(filter);
        self.record_filter();
    }

    /// The pinned and recent filters, once read.
    pub fn filter_history(&self) -> Option<&crate::recent_filters::FilterHistory> {
        self.filter_history.as_ref()
    }

    /// Whether the host is to read the history: once, at the start.
    pub fn take_filter_history_wanted(&mut self) -> bool {
        std::mem::replace(&mut self.filter_history_wanted, Wanted::No) == Wanted::Yes
    }

    /// The history as the vault keeps it; what was used before it was
    /// read goes on top.
    pub fn set_filter_history(&mut self, history: crate::recent_filters::FilterHistory) {
        self.shown_changed();
        let early = std::mem::take(&mut self.used_early);
        let merged = history.clone().merged(&early);
        if merged != history {
            self.filter_history_write = Wanted::Yes;
        }
        self.filter_history = Some(merged);
    }

    /// Pins a filter, or unpins it; whether that changed anything.
    pub fn pin_filter(&mut self, filter: &Filter, pinned: bool) -> bool {
        let history = self.filter_history.get_or_insert_with(Default::default);
        let changed = history.pin(filter, pinned);
        if changed {
            self.filter_history_write = Wanted::Yes;
        }
        changed
    }

    /// The history to write, once after it changed.
    pub fn take_filter_history_write(&mut self) -> Option<crate::recent_filters::FilterHistory> {
        (std::mem::replace(&mut self.filter_history_write, Wanted::No) == Wanted::Yes)
            .then(|| self.filter_history.clone())
            .flatten()
    }

    /// The vault queries the galleries need run, once each, each with
    /// the gallery it is for and an id of its own: the host says it on
    /// the bus (`helios.library.fill`, [`Library::fill_asked`]), and its
    /// answer names it ([`Library::set_answer`]).
    pub fn take_queries(&mut self) -> Vec<AskedQuery> {
        let mut taken = Vec::new();
        if let Some(q) = self.view.query.take() {
            taken.push((
                self.view_id.clone(),
                q,
                std::mem::take(&mut self.view.query_fresh),
            ));
        }
        if let Some(q) = self.view.passing_query.take() {
            taken.push((
                format!("{}{}", self.view_id, scope::FILTERS_QUERY),
                q,
                false,
            ));
        }
        for (id, g) in &mut self.parked {
            if let Some(q) = g.query.take() {
                taken.push((id.clone(), q, std::mem::take(&mut g.query_fresh)));
            }
            if let Some(q) = g.passing_query.take() {
                taken.push((format!("{id}{}", scope::FILTERS_QUERY), q, false));
            }
        }
        taken
            .into_iter()
            .map(|(gallery, query, fresh)| {
                self.query_seq += 1;
                AskedQuery {
                    gallery,
                    id: self.query_seq,
                    query,
                    fresh,
                }
            })
            .collect()
    }

    /// The query `id` of the gallery `gallery` was asked (its fill, said
    /// on the bus): the gallery waits for its answer, any other dropped.
    /// A new selection (`fresh`) empties the grid at once: the photos of
    /// the selection before are never shown under the new one.
    pub fn fill_asked(&mut self, gallery: &str, id: u64, fresh: bool) {
        if let Some(gallery) = gallery.strip_suffix(scope::FILTERS_QUERY) {
            if self.has_gallery(gallery) {
                self.with_gallery(gallery, |lib| lib.view.passing_awaiting = Some(id));
            }
            return;
        }
        if !self.has_gallery(gallery) {
            return;
        }
        self.with_gallery(gallery, |lib| {
            lib.view.awaiting = Some(id);
            // A new selection waits with its grid empty; a re-read keeps
            // what it shows.
            lib.view.waiting = fresh.then(|| Waiting {
                query: id,
                ..Waiting::default()
            });
            if fresh {
                lib.view.matches = Some(HashSet::new());
                lib.view.facets = None;
                lib.reorder_view();
                lib.shown_changed();
            }
        });
    }

    /// The progress of the query `query` of the gallery `gallery`
    /// (`helios.library.progress`): how many photos the node counted,
    /// once it did, how many ids came, and those come since the last
    /// (`came`). Kept while the gallery waits for that query with its
    /// grid emptied (a new selection): the count lays out the grid's
    /// pending cells ([`Library::pending_len`]), the ids come fill them.
    /// Another query's is dropped: false.
    pub fn set_progress(
        &mut self,
        gallery: &str,
        query: u64,
        expected: Option<usize>,
        received: usize,
        came: &[String],
    ) -> bool {
        if !self.has_gallery(gallery) {
            return false;
        }
        let kept = self.with_gallery(gallery, |lib| match &mut lib.view.waiting {
            Some(w) if w.query == query && lib.view.awaiting == Some(query) => {
                let mut changed = w.expected != expected || w.received != received;
                w.expected = expected;
                w.received = received;
                // The photos come so far shown before the answer, in
                // the places of the first pending cells.
                if let Some(matches) = lib.view.matches.as_mut() {
                    let before = matches.len();
                    matches.extend(came.iter().cloned());
                    if matches.len() != before {
                        lib.reorder_view();
                        changed = true;
                    }
                }
                Some(changed)
            }
            _ => None,
        });
        if kept == Some(true) {
            self.shown_changed();
        }
        kept.is_some()
    }

    /// What the grid of `gallery` waits for: its new selection's query
    /// and its progress, until it is answered.
    pub fn waiting(&self, gallery: &str) -> Option<Waiting> {
        if self.view_id == gallery {
            return self.view.waiting.clone();
        }
        self.parked
            .iter()
            .find(|(g, _)| g == gallery)
            .and_then(|(_, g)| g.waiting.clone())
    }

    /// The other node the gallery in force's selection is read from (its
    /// folder on that node), as the library knows it: its name and
    /// whether it was reached; `None`: this computer's.
    pub fn waited_node(&self) -> Option<NodeNote> {
        let folder = self.folder()?;
        let node = helios_node_core::shared::node_of(Path::new(&folder))?;
        Some(self.nodes.get(&node).cloned().unwrap_or(NodeNote {
            name: node,
            last_seen: None,
            online: true,
        }))
    }

    /// The node the gallery `gallery`'s selection waits on, by name
    /// (`helios.library.progress`'s `waiting_on`).
    pub fn waiting_on(&self, gallery: &str) -> Option<String> {
        if self.view_id == gallery {
            return self.waited_node().map(|n| n.name);
        }
        let folder = self
            .parked
            .iter()
            .find(|(g, _)| g == gallery)
            .and_then(|(_, g)| helios_terms(&g.filter.text).folder)
            .map(|f| self.folder_key(f))?;
        let node = helios_node_core::shared::node_of(Path::new(&folder))?;
        Some(self.nodes.get(&node).map_or(node, |n| n.name.clone()))
    }

    /// How many cells the grid of the gallery in force lays out for its
    /// new selection on its way: the photos the node counted, while it
    /// waits for the answer (0 before the count, and once answered). The
    /// photos come take the first of them; the rest are pending cells.
    pub fn pending_len(&self) -> usize {
        self.view
            .waiting
            .as_ref()
            .and_then(|w| w.expected)
            .unwrap_or(0)
    }

    /// The query of `gallery` whose answer it waits for, by id.
    pub fn awaiting(&self, gallery: &str) -> Option<u64> {
        if self.view_id == gallery {
            return self.view.awaiting;
        }
        self.parked
            .iter()
            .find(|(g, _)| g == gallery)
            .and_then(|(_, g)| g.awaiting)
    }

    /// The vault's answer to the query `query` of the gallery `id`: the
    /// facet counts and the images it matched. An answer to a query the
    /// gallery no longer waits for (an older selection's, come late) is
    /// dropped: false.
    pub fn set_answer(
        &mut self,
        id: &str,
        query: u64,
        facets: helios_vault::Facets,
        ids: impl IntoIterator<Item = String>,
    ) -> bool {
        // The filters' own query (Explore's counts): the photos passing
        // them, whatever the scope.
        if let Some(gallery) = id.strip_suffix(scope::FILTERS_QUERY) {
            if !self.has_gallery(gallery) {
                return false;
            }
            let ids: HashSet<String> = ids.into_iter().collect();
            let taken = self.with_gallery(gallery, |lib| {
                let taken = lib.view.passing_awaiting == Some(query);
                if taken {
                    lib.view.passing_awaiting = None;
                    lib.view.passing = Some(ids);
                }
                taken
            });
            if taken {
                self.shown_changed();
            }
            return taken;
        }
        if !self.has_gallery(id) {
            return false;
        }
        self.with_gallery(id, |lib| {
            if lib.view.awaiting != Some(query) {
                return false;
            }
            lib.view.awaiting = None;
            lib.view.waiting = None;
            lib.set_facets(facets);
            lib.set_matches(ids);
            true
        })
    }

    /// The images the vault matched for the query last taken.
    pub fn set_matches(&mut self, ids: impl IntoIterator<Item = String>) {
        self.view.matches = Some(ids.into_iter().collect());
        self.reorder_view();
        // An import session shown with its photos selected: all of them,
        // once its query answered.
        if self.select_session.is_some() && self.select_session == self.import_session() {
            self.select_session = None;
            let all = self.shown_where(|_| true);
            self.set_selected(all);
        }
    }

    /// Where thumbnails are sent, by image id, from any thread.
    pub fn thumbnails(&self) -> ThumbnailSink {
        self.sink.clone()
    }

    /// Told the thumbnails wanted, in the order wanted: the cells in view
    /// without a texture (one never received, or freed beyond the
    /// textures' budget), then a margin of a screen around them. The
    /// thumbnail pool reads those first, from its cache.
    /// The thumbnail cache the cells drawn without a texture are read from
    /// at once, on the frame that drew them (decoded on a few threads,
    /// within [`WARM_FRAME_BUDGET`]): a cached thumbnail shows the next
    /// frame, never after the pool's queue. Misses go to the pool
    /// ([`Library::set_on_view`]).
    pub fn set_thumb_cache(&mut self, cache: Option<Arc<helios_thumbs::ThumbCache>>) {
        self.warm = cache;
    }

    /// How long a frame may spend reading the cache for the cells drawn
    /// without a texture ([`WARM_FRAME_BUDGET`] by default).
    pub fn set_warm_budget(&mut self, budget: std::time::Duration) {
        self.warm_budget = budget;
    }

    /// How the host is told, from any thread, that thumbnails or renders
    /// came in, instead of a repaint of the window's context: once; a
    /// second is ignored.
    pub fn set_news(&self, news: impl Fn() + Send + Sync + 'static) {
        let _ = self.sink.wake.news.set(Box::new(news));
    }

    pub fn set_on_view(&mut self, on_view: impl Fn(&[String]) + 'static) {
        self.on_view = Some(Box::new(on_view));
        // A new pool: what the last one was asked is asked again.
        self.textures.clear_requests();
        self.large_asked.clear();
    }

    /// Tells `on_visible` what the grid shows, each time it changes
    /// ([`Library::visible`]).
    pub fn set_on_visible(&mut self, on_visible: impl Fn(&Visible) + 'static) {
        self.on_visible = Some(Box::new(on_visible));
    }

    /// What the grid shows: its cells in view, in its order, the next
    /// screen in the way it scrolled last (after them when it has not
    /// scrolled), and that way.
    pub fn visible(&self) -> Visible {
        let ids = self.in_view.borrow().clone();
        let (_, direction) = self.scrolled.get();
        let ahead = match self.shown_span() {
            Some((first, last)) => {
                let m = ids.len();
                let order: Vec<usize> = if direction == Direction::Backward {
                    self.view.order[first.saturating_sub(m)..first]
                        .iter()
                        .rev()
                        .copied()
                        .collect()
                } else {
                    self.view
                        .order
                        .iter()
                        .skip(last + 1)
                        .take(m)
                        .copied()
                        .collect()
                };
                order
                    .into_iter()
                    .map(|e| self.entries[e].id.clone())
                    .collect()
            }
            None => Vec::new(),
        };
        Visible {
            view: GRID_VIEW.to_string(),
            ids,
            ahead,
            direction,
        }
    }

    /// The first and last places in the grid's order of its cells in
    /// view.
    fn shown_span(&self) -> Option<(usize, usize)> {
        let in_view = self.in_view.borrow();
        let shown: HashSet<usize> = in_view
            .iter()
            .filter_map(|k| self.index.get(k).copied())
            .collect();
        let mut span: Option<(usize, usize)> = None;
        for (pos, e) in self.view.order.iter().enumerate() {
            if shown.contains(e) {
                span = Some(span.map_or((pos, pos), |(f, l)| (f.min(pos), l.max(pos))));
            }
        }
        span
    }

    /// The grid's cells in view changed: the way it scrolled, then the
    /// layer told what it shows.
    fn tell_visible(&self) {
        let Some(on_visible) = &self.on_visible else {
            return;
        };
        let first = self.shown_span().map(|(f, _)| f);
        let (before, way) = self.scrolled.get();
        let way = match (before, first) {
            (Some(b), Some(f)) if f > b => Direction::Forward,
            (Some(b), Some(f)) if f < b => Direction::Backward,
            _ => way,
        };
        self.scrolled.set((first, way));
        on_visible(&self.visible());
    }

    /// The image map's feed: the files of the grid's and Compare's cells
    /// in view are told it, so the thumbnail re-check reads them first.
    pub fn set_map_feed(&mut self, feed: helios_library::map_job::Feed) {
        self.map_feed = Some(feed);
    }

    /// Asks the image map's job to list `folder` and those below it again
    /// ([`SCAN_FOLDER_COMMAND`]); false without the job (no vault).
    pub fn scan_folder(&self, folder: &Path) -> bool {
        let Some(feed) = &self.map_feed else {
            return false;
        };
        feed.scan_folder(folder.to_path_buf());
        true
    }

    /// Tells the map's feed the files in view when they changed: the
    /// grid's cells (`grid`) or Compare's panes; each image's file is the
    /// sighting the library reads it from.
    #[expect(
        clippy::disallowed_methods,
        reason = "photo access: names a file, reads none of its bytes: the map's fixity feed (it checks that copy)"
    )]
    fn feed_in_view(&mut self, ids: Vec<String>, grid: bool) {
        let Some(feed) = &self.map_feed else {
            return;
        };
        let last = if grid {
            &mut self.fed.0
        } else {
            &mut self.fed.1
        };
        if *last == ids {
            return;
        }
        *last = ids;
        let paths: Vec<PathBuf> = self
            .fed
            .0
            .iter()
            .chain(&self.fed.1)
            .filter_map(|id| self.file(id).map(Path::to_path_buf))
            .collect();
        feed.on_screen(paths);
    }

    /// Asked an image's large thumbnail (the cache's 1024 px entry):
    /// Compare's first paint, before the render of its head version.
    pub fn set_on_large(&mut self, on_large: impl Fn(&str) + 'static) {
        self.on_large = Some(Box::new(on_large));
        self.large_asked.clear();
    }

    /// The thumbnails' textures budget, in bytes
    /// (`system.cache.textures`).
    pub fn set_texture_budget(&mut self, bytes: u64) {
        self.textures.set_budget(bytes);
    }

    /// The loupe's first frame: the large thumbnail (the cache's 1024 px
    /// entry) of an image being opened, handed over once it arrived (the
    /// library keeps no copy), asked of the pool the first time. The
    /// render of its head version Compare holds, when it does.
    pub fn take_large(&mut self, ctx: &egui::Context, id: &str) -> Option<TextureHandle> {
        self.receive(ctx);
        if let Some(h) = self.heads.renders.get(id) {
            return Some(h.texture.texture().clone());
        }
        if let Some(t) = self.large_textures.remove(id) {
            self.large_awaited.remove(id);
            return Some(t.texture().clone());
        }
        self.ask_large(id);
        None
    }

    /// The viewer no longer waits for image `id`'s large thumbnail (its
    /// render came first, or another photo is opened): Compare frees it
    /// when it does not draw it.
    pub fn stop_awaiting_large(&mut self, id: &str) {
        self.large_awaited.remove(id);
    }

    /// Asks the pool an image's large thumbnail, once (until it arrives),
    /// for the viewer: kept until it takes it ([`Library::take_large`]),
    /// whatever Compare draws meanwhile.
    pub fn ask_large(&mut self, id: &str) {
        self.large_awaited.insert(id.to_string());
        if let Some(on_large) = &self.on_large
            && self.large_asked.insert(id.to_string())
        {
            on_large(id);
        }
    }

    /// Why image `id` shows no picture, when it does not and why is
    /// known: what every display draws over its placeholder.
    pub fn no_picture(&self, id: &str) -> Option<&Reason> {
        self.no_pictures.get(id)
    }

    /// The photo operations' state, by image ([`crate::photo_ops`]): fed
    /// by the host as its writes are asked and answered.
    pub fn operations_mut(&mut self) -> &mut crate::photo_ops::States {
        &mut self.operations
    }

    /// What image `id`'s displays show of its operation now: one being
    /// written past its delay, or one that failed, and why.
    pub fn operation(&self, id: &str) -> Option<crate::photo_ops::Shown<'_>> {
        self.operations.shown(id, std::time::Instant::now())
    }

    /// Records why image `id` shows no picture (`None`: it shows one, or
    /// will). A new reason is logged once, and the displays redrawn.
    pub fn set_no_picture(&mut self, id: &str, why: Option<Reason>) {
        if self.no_pictures.get(id) == why.as_ref() {
            return;
        }
        match why {
            Some(why) => {
                crate::no_picture::log(&why, id);
                self.no_pictures.insert(id.to_string(), why);
            }
            None => {
                self.no_pictures.remove(id);
            }
        }
        self.shown_changed();
    }

    /// The render of image `id`'s head version asked
    /// ([`Library::take_head_requests`]) will not be made now: its
    /// original cannot come, for `why` (said over its pane, not asked
    /// again until its edit or the network changes), or, with no reason,
    /// its ask was set aside (asked again when it is drawn again).
    pub fn head_not_rendered(&mut self, id: &str, why: Option<Reason>) {
        self.heads.pending.remove(id);
        if let Some(why) = why {
            self.heads.failed.insert(id.to_string());
            self.set_no_picture(id, Some(why));
        }
    }

    /// Image `id`'s original is at hand now (fetched from another node
    /// for its renders): a reason said while it came is cleared.
    pub fn original_at_hand(&mut self, id: &str) {
        if matches!(
            self.no_pictures.get(id),
            Some(Reason::Coming { .. } | Reason::Awaiting { .. })
        ) {
            self.set_no_picture(id, None);
        }
    }

    /// The large thumbnail Compare draws for an image until its render
    /// lands: its size, when one is held.
    pub fn large_thumbnail(&self, id: &str) -> Option<[usize; 2]> {
        self.large_textures.get(id).map(|t| t.texture().size())
    }

    /// After a pass drawing thumbnails: asks those drawn without one (and,
    /// when the grid's cells in view changed, a margin around them), then
    /// frees what the budget cannot hold.
    fn after_pass(&mut self, ctx: &egui::Context) {
        let mut wanted = self.textures.take_missing();
        // Being made again: the pool sends them, never the old entry.
        wanted.retain(|id| !self.regenerating.contains(id));
        if let Some(cache) = self.warm.clone() {
            wanted = self.read_warm(ctx, &cache, wanted);
        }
        if self.view_changed.replace(false) {
            let margin = self.margin();
            wanted.extend(
                self.textures
                    .ask(margin)
                    .into_iter()
                    .filter(|id| !self.regenerating.contains(id)),
            );
            self.tell_visible();
        }
        if !wanted.is_empty()
            && let Some(on_view) = &self.on_view
        {
            on_view(&wanted);
        }
        self.textures
            .evict(|window| ctx.cumulative_pass_nr_for(window));
    }

    /// Reads the cells drawn without a texture from the cache, on a few
    /// threads, until the frame's budget is spent: each found becomes its
    /// texture now; those not reached are asked again on the next frame
    /// (a repaint is requested). The misses are returned, for the pool.
    fn read_warm(
        &mut self,
        ctx: &egui::Context,
        cache: &helios_thumbs::ThumbCache,
        ids: Vec<String>,
    ) -> Vec<String> {
        if ids.is_empty() {
            return ids;
        }
        let (found, missed, left) = read_cached(cache, ids, self.warm_budget);
        let pass = Pass::of(ctx);
        for (id, rgb) in found {
            let texture = Turnable::load(
                ctx,
                format!("helios.library.{id}"),
                rgb_image(&rgb),
                self.turns(&id),
            );
            self.textures.insert(id, texture, false, pass);
        }
        for id in &left {
            self.textures.dropped(id);
        }
        ctx.request_repaint();
        missed
    }

    /// The images around the grid's cells in view, a screen's worth on
    /// each side, those after first.
    fn margin(&self) -> Vec<String> {
        let in_view = self.in_view.borrow();
        if in_view.is_empty() {
            return Vec::new();
        }
        let shown: HashSet<usize> = in_view
            .iter()
            .filter_map(|k| self.index.get(k).copied())
            .collect();
        let mut first = usize::MAX;
        let mut last = 0;
        for (pos, e) in self.view.order.iter().enumerate() {
            if shown.contains(e) {
                first = first.min(pos);
                last = last.max(pos);
            }
        }
        if first == usize::MAX {
            return Vec::new();
        }
        let m = in_view.len();
        let after = self.view.order.iter().skip(last + 1).take(m);
        let before = self.view.order[first.saturating_sub(m)..first].iter().rev();
        after
            .chain(before)
            .map(|&e| self.entries[e].id.clone())
            .collect()
    }

    /// An image's file type, for its placeholder: its file's extension,
    /// upper case (`?` when unknown).
    fn file_type(&self, id: &str) -> String {
        let name = self.index.get(id).map(|&i| self.entries[i].name.as_str());
        let from_file = self.files.get(id).and_then(|p| p.extension());
        from_file
            .or_else(|| name.and_then(|n| Path::new(n).extension()))
            .and_then(|e| e.to_str())
            .map_or_else(|| "?".to_string(), str::to_ascii_uppercase)
    }

    /// The size of the thumbnail an image's cell draws, turned as the
    /// photo is (width, height), once received.
    pub fn thumb_size(&self, id: &str) -> Option<[usize; 2]> {
        self.textures.get(id).map(egui::TextureHandle::size)
    }

    /// The texture an image's cell draws, once received: a turn keeps
    /// it (its pixels turned in place).
    pub fn thumb_texture(&self, id: &str) -> Option<egui::TextureId> {
        self.textures.get(id).map(egui::TextureHandle::id)
    }

    /// Whether this image's cell shows the placeholder (no preview).
    pub fn has_placeholder(&self, id: &str) -> bool {
        self.textures.is_shared(id)
            && self
                .textures
                .get(id)
                .is_some_and(|t| self.placeholders.values().any(|p| p.id() == t.id()))
    }

    /// Where renders of images' head versions are sent, from any thread.
    pub fn head_sink(&self) -> HeadSink {
        HeadSink {
            sender: self.heads.sender.clone(),
            wake: self.sink.wake.clone(),
        }
    }

    /// The renders of head versions the library wants since the last
    /// call: (image, longest side), for the host to run off the window's
    /// thread ([`crate::head_render::spawn`]) and send to
    /// [`Library::head_sink`].
    pub fn take_head_requests(&mut self) -> Vec<(String, u32)> {
        std::mem::take(&mut self.heads.wanted)
    }

    /// Asks a render of each raw among `keys` with no current one at
    /// `size` (its longest side, kept between 256 and 4096), unless one
    /// is on its way. A picture is drawn from its thumbnail, as before.
    pub fn ask_heads(&mut self, keys: &[String], size: u32) {
        let size = size.clamp(256, 4096);
        for k in keys {
            let raw = self.entry(k).is_some_and(|e| {
                let path = Path::new(&e.name);
                path.extension().is_some() && helios_load::Kind::of(path) == helios_load::Kind::Raw
            });
            let h = &mut self.heads;
            if !raw || h.pending.contains_key(k) || h.failed.contains(k) {
                continue;
            }
            let current = h.renders.get(k).is_some_and(|r| !r.stale && r.size >= size);
            if current {
                continue;
            }
            let generation = h.generations.get(k).copied().unwrap_or(0);
            h.pending.insert(k.clone(), generation);
            h.wanted.push((k.clone(), size));
        }
    }

    /// Takes the renders that landed; whether any did.
    pub fn receive_heads(&mut self, ctx: &egui::Context) -> bool {
        let mut any = false;
        while let Ok(r) = self.heads.receiver.try_recv() {
            any = true;
            let asked = self.heads.pending.remove(&r.id);
            let now = self.heads.generations.get(&r.id).copied().unwrap_or(0);
            match r.image {
                Ok(image) => {
                    let texture = Turnable::load(
                        ctx,
                        format!("helios.library.head.{}", r.id),
                        srgb(&image),
                        self.turns(&r.id),
                    );
                    self.heads.renders.insert(
                        r.id,
                        HeadTexture {
                            version: r.version,
                            size: r.size,
                            texture,
                            stale: asked != Some(now),
                        },
                    );
                }
                Err(e) => {
                    self.notes.push(e);
                    self.heads.failed.insert(r.id);
                }
            }
        }
        if any {
            self.shown_changed();
        }
        any
    }

    /// The image's edit changed: its render is drawn until a new one of
    /// the new version lands.
    pub fn edit_changed(&mut self, id: &str) {
        self.shown_changed();
        *self.heads.generations.entry(id.to_string()).or_default() += 1;
        self.heads.failed.remove(id);
        if let Some(r) = self.heads.renders.get_mut(id) {
            r.stale = true;
        }
    }

    /// The workspace's network changed: every render is made again.
    pub fn network_changed(&mut self) {
        self.shown_changed();
        self.forget_version_renders(None);
        let ids: Vec<String> = self
            .heads
            .renders
            .keys()
            .chain(self.heads.pending.keys())
            .cloned()
            .collect();
        for id in ids {
            self.edit_changed(&id);
        }
        self.heads.failed.clear();
    }

    /// The render of an image's head version the Compare panel draws:
    /// the version it shows and its size, and whether it is stale.
    pub fn head_render(&self, id: &str) -> Option<(Option<&str>, [usize; 2], bool)> {
        self.heads
            .renders
            .get(id)
            .map(|r| (r.version.as_deref(), r.texture.texture().size(), r.stale))
    }

    /// The grid's cells in view at its last pass, by id.
    pub fn in_view(&self) -> Vec<String> {
        self.in_view.borrow().clone()
    }

    /// The thumbnails' textures held (the placeholders, shared, left
    /// out), and their bytes.
    pub fn thumbnail_textures(&self) -> (usize, u64) {
        self.textures.usage()
    }

    /// The thumbnails' textures budget, in bytes.
    pub fn texture_budget(&self) -> u64 {
        self.textures.budget()
    }

    /// Whether this image's thumbnail is held (received, and not freed
    /// since).
    pub fn has_thumbnail(&self, id: &str) -> bool {
        self.textures.contains(id)
    }

    /// Drops the placeholder this image's cell shows, if any: a thumbnail
    /// came for it since (fetched from another node), read next. Whether
    /// it had one.
    pub fn forget_placeholder(&mut self, id: &str) -> bool {
        let had = self.textures.is_shared(id);
        if had {
            self.textures.forget(id);
        }
        had
    }

    /// Whether the user asked to import from the workspace's source,
    /// once.
    pub fn take_import_asked(&mut self) -> bool {
        std::mem::take(&mut self.import_asked)
    }

    /// The open display surfaces and the double click's target, told by
    /// the shell each frame.
    pub fn set_surfaces(&mut self, seen: crate::display_surfaces::Seen) {
        self.surfaces = seen;
    }

    /// The display surface a double click reaches, when it wears the
    /// target mark (two surfaces or more open).
    pub fn double_click_target(&self) -> Option<&str> {
        self.surfaces.target.as_deref()
    }

    /// The photo menu's "Show in ▸": each open display surface (the
    /// Image always, being the primary one, each Compare by its name),
    /// "New surface" and "New window" (a new Compare), then "Add to
    /// comparison"; each a `photo.show` (or `compare.add`) of `photo`, as
    /// an agent runs it. Opened on a photo of a selection of several, the
    /// items carry the whole selection (`photos`), as a drag of it does
    /// (the gallery's `PanelDecl::offers`): Compare shows them all, the
    /// Image `photo`.
    pub fn show_in_items(&self, ctx: &egui::Context, photo: &str) -> Vec<crate::dialogs::MenuItem> {
        use crate::dialogs::MenuItem;
        use crate::display_surfaces as ds;
        let selection = self.selection();
        let photos: Vec<String> = if selection.len() > 1 && selection.iter().any(|p| p == photo) {
            selection
        } else {
            vec![photo.to_string()]
        };
        let show = |surface: &str| {
            if photos.len() > 1 {
                json!({ "photo": photo, "photos": photos, "surface": surface })
            } else {
                json!({ "photo": photo, "surface": surface })
            }
        };
        let mut open: Vec<(String, bool)> = self.surfaces.open.clone();
        if !open.iter().any(|(s, _)| s == ds::IMAGE) {
            open.insert(0, (ds::IMAGE.to_string(), false));
        }
        if !open.iter().any(|(s, _)| ds::is_compare(s)) {
            open.push((ds::COMPARE.to_string(), false));
        }
        let mut items: Vec<MenuItem> = open
            .into_iter()
            .map(|(s, windowed)| {
                let name = crate::i18n::text(ctx, crate::shell::surface_name(&s));
                let label = if windowed {
                    crate::i18n::text(
                        ctx,
                        Message::new("gui-show-in-window", "{ $surface } (its own window)")
                            .with("surface", name),
                    )
                } else {
                    name
                };
                MenuItem::run(ds::SHOW_COMMAND, show(&s)).labeled(label)
            })
            .collect();
        for (surface, label) in [
            (ds::NEW, Message::new("gui-show-in-new", "New surface")),
            (
                ds::NEW_WINDOW,
                Message::new("gui-show-in-new-window", "New window"),
            ),
        ] {
            items.push(
                MenuItem::run(ds::SHOW_COMMAND, show(surface))
                    .labeled(crate::i18n::text(ctx, label)),
            );
        }
        items.push(MenuItem::Separator);
        items.push(
            MenuItem::run(crate::comparison::ADD_COMMAND, json!({ "images": photos }))
                .labeled(crate::i18n::text(
                    ctx,
                    Message::new("gui-library-compare-add", "Add to comparison"),
                ))
                .enabled(self.comparing()),
        );
        items
    }

    /// The image the user opened (Enter, a double click), once.
    pub fn take_activated(&mut self) -> Option<String> {
        self.activated.take()
    }

    /// The image under the gallery's cursor, by its place in `entries`:
    /// the cursor is the gallery's own (with its selection), so each view
    /// reads its own.
    pub fn selected(&self) -> Option<usize> {
        self.view
            .state
            .selection()
            .cursor()
            .and_then(|c| self.at(c))
    }

    /// Whether the window shows the Compare place (the gallery bar's
    /// Compare then leaves it).
    pub fn comparing(&self) -> bool {
        self.app.as_ref().is_some_and(crate::contexts::comparing)
    }

    /// The images selected in the views, in order.
    pub fn selection(&self) -> Vec<String> {
        self.view.state.selection().keys().to_vec()
    }

    /// Selects one image, by its place in `entries`.
    pub fn select(&mut self, index: usize) {
        self.shown_changed();
        if let Some(e) = self.entries.get(index) {
            let key = e.id.clone();
            self.view.state.set_selection([key.clone()], Some(key));
            self.view.state.reveal_cursor();
        }
    }

    /// Whether the Library holds the image `id`.
    pub fn holds(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    /// Shows exactly the photos `ids` (what a job worked on: an export,
    /// the trash, a batch), the filter cleared, all of them selected; an
    /// id the Library does not hold is left out. The next filter set
    /// (cleared included) shows by it again.
    pub fn show_ids(&mut self, ids: &[String]) {
        self.set_filter(Filter::default());
        self.view.only = Some(ids.iter().cloned().collect());
        self.reorder_view();
        self.select_ids(ids);
    }

    /// How many photos the set shown alone holds ([`Library::show_ids`]),
    /// while one is.
    pub fn shown_set(&self) -> Option<usize> {
        self.view.only.as_ref().map(HashSet::len)
    }

    /// Drops the set shown alone: the Library shows by its filter again.
    pub fn clear_shown_set(&mut self) {
        if self.view.only.take().is_some() {
            self.reorder_view();
        }
    }

    /// Selects images by id, the cursor on the last.
    pub fn select_ids(&mut self, ids: &[String]) {
        self.shown_changed();
        let known: Vec<String> = ids
            .iter()
            .filter(|id| self.index.contains_key(*id))
            .cloned()
            .collect();
        let cursor = known.last().cloned();
        self.view.state.set_selection(known, cursor);
        self.view.state.reveal_cursor();
    }

    /// Selects images by id with the cursor on `cursor` (a photo of its
    /// own, in the selection or not), as a view kept them: an id the
    /// Library does not hold is left out.
    pub fn select_kept(&mut self, ids: &[String], cursor: Option<&str>) {
        self.shown_changed();
        let known: Vec<String> = ids
            .iter()
            .filter(|id| self.index.contains_key(*id))
            .cloned()
            .collect();
        let cursor = cursor
            .filter(|c| self.index.contains_key(*c))
            .map(str::to_string);
        self.view.state.set_selection(known, cursor);
        self.view.state.reveal_cursor();
    }

    /// Moves the cursor by `step` among the images shown, within bounds.
    pub fn step(&mut self, step: i64) {
        self.shown_changed();
        if self.view.order.is_empty() {
            return;
        }
        let last = self.view.order.len() as i64 - 1;
        let at = self
            .selected()
            .and_then(|i| self.view.order.iter().position(|&o| o == i))
            .map_or(0, |p| (p as i64 + step).clamp(0, last));
        let index = self.view.order[at as usize];
        self.select(index);
    }

    /// The Compare place's active photo, what the marks act on while it
    /// is shown (none: the gallery's selection again). Compare never
    /// writes a gallery's selection or cursor: the filmstrip keeps its
    /// place while photos are compared.
    pub fn set_compare_active(&mut self, id: Option<String>) {
        if self.compare_active != id {
            self.shown_changed();
        }
        // Photos put in Compare, or its active photo moved: the user
        // works in Compare now.
        if id.is_some() {
            self.write_source = WriteSource::Compare;
        }
        self.compare_active = id;
    }

    /// The Compare place's active photo, while it is shown and the
    /// user's last gesture was in it ([`WriteSource::Compare`]).
    fn compare_target(&self) -> Option<&String> {
        self.compare_active.as_ref().filter(|k| {
            self.write_source == WriteSource::Compare
                && self.index.contains_key(*k)
                && self.comparing()
        })
    }

    /// Where the user's last gesture was: what [`Library::targets`]
    /// reads.
    pub fn write_source(&self) -> WriteSource {
        self.write_source
    }

    /// Notes a pass of `source` drawn in `ui`'s window: a press inside it
    /// makes it the source of the writes that follow; so does its window
    /// having the focus, when it holds no surface of the other kind (a
    /// Compare window of its own, a Library window without Compare).
    fn note_gesture(&mut self, ui: &Ui, source: WriteSource) {
        let ctx = ui.ctx();
        let pass = ctx.cumulative_pass_nr();
        let drawn = self.drawn_in.entry(ctx.viewport_id()).or_default();
        let other = match source {
            WriteSource::Gallery => {
                drawn.0 = pass;
                drawn.1
            }
            WriteSource::Compare => {
                drawn.1 = pass;
                drawn.0
            }
        };
        let alone = other.saturating_add(1) < pass;
        let pressed_here = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .press_origin()
                    .is_some_and(|p| ui.clip_rect().intersect(ui.max_rect()).contains(p))
        });
        let focused = ui.input(|i| i.viewport().focused == Some(true));
        if (pressed_here || (focused && alone)) && self.write_source != source {
            log::debug!(target: "helios::library", "writes now act on the {source:?}'s photos");
            self.write_source = source;
        }
    }

    /// What a mark or a copy acts on: in the Compare place its active
    /// photo when the user's last gesture was there, else the selection,
    /// else the cursor's image.
    pub fn targets(&self) -> Result<Vec<String>, String> {
        if let Some(active) = self.compare_target() {
            return Ok(vec![active.clone()]);
        }
        let sel = self.view.state.selection();
        let keys: Vec<String> = if sel.is_empty() {
            sel.cursor().cloned().into_iter().collect()
        } else {
            sel.keys().to_vec()
        };
        let keys: Vec<String> = keys
            .into_iter()
            .filter(|k| self.index.contains_key(k))
            .collect();
        if keys.is_empty() {
            Err("no image selected".into())
        } else {
            Ok(keys)
        }
    }

    /// Shows a mark on an image at once; its write goes to the vault as
    /// a group edit ([`Library::send_marks`]).
    fn show_at(&mut self, i: usize, field: &str, op: Op) {
        let entry = &mut self.entries[i];
        match &op {
            Op::Set(v) => entry.show(field, v.as_ref()),
            Op::SetIfAbsent(_) => {}
            Op::Add(name) => {
                if field == TAGS {
                    if !entry.tags.contains(name) {
                        entry.tags.push(name.clone());
                        entry.tags.sort_unstable();
                    }
                } else if !entry.labels.contains(name) {
                    entry.labels.push(name.clone());
                    entry
                        .labels
                        .sort_by_key(|l| LABELS.iter().position(|k| k == l));
                }
            }
            Op::Remove(name) => {
                if field == TAGS {
                    entry.tags.retain(|t| t != name);
                } else {
                    entry.labels.retain(|l| l != name);
                }
            }
        }
    }

    /// The ids of the images at `places`.
    fn ids_at(&self, places: &[usize]) -> Vec<String> {
        places.iter().map(|&i| self.entries[i].id.clone()).collect()
    }

    /// Sends marks to the vault: each its own group edit
    /// (`library.meta.set`), so one step of the library's history, in the
    /// undo batch asked in; while a paste gathers, into its one edit.
    fn send_marks(&mut self, edits: Vec<MetaEdit>) {
        for edit in edits {
            if edit.images.is_empty() || edit.is_empty() {
                continue;
            }
            match &mut self.gathering {
                Some(all) => {
                    for id in edit.images {
                        if !all.images.contains(&id) {
                            all.images.push(id);
                        }
                    }
                    all.fields.extend(edit.fields);
                    all.keywords_add.extend(edit.keywords_add);
                    all.keywords_remove.extend(edit.keywords_remove);
                    all.labels_add.extend(edit.labels_add);
                    all.labels_remove.extend(edit.labels_remove);
                }
                None => self.ask_write(crate::library_write::WriteAsk::Meta(
                    edit,
                    crate::library_history::current_batch(),
                )),
            }
        }
    }

    fn at(&self, key: &str) -> Option<usize> {
        self.index.get(key).copied()
    }

    /// The places of the images named.
    fn places(&self, keys: &[String]) -> Vec<usize> {
        keys.iter().filter_map(|k| self.at(k)).collect()
    }

    /// Applies what the library's steps ran (a mark, a selection, a stack
    /// opened); whether marks changed.
    fn handle(&mut self, signals: Vec<Signal<String>>) -> bool {
        if !signals.is_empty() {
            self.shown_changed();
        }
        let mut marked = false;
        let mut edits = Vec::new();
        for s in signals {
            match s {
                Signal::Rate { keys, rating } => {
                    let places = self.places(&keys);
                    let mut edit = MetaEdit {
                        images: self.ids_at(&places),
                        what: MetaWhat::Rate,
                        ..MetaEdit::default()
                    };
                    edit.fields.insert(RATING.into(), Value::from(rating));
                    for i in places {
                        // As in darktable, a rating takes back a reject.
                        if self.entries[i].rejected {
                            self.show_at(i, REJECTED, Op::Set(None));
                            edit.fields.insert(REJECTED.into(), Value::Null);
                        }
                        self.show_at(i, RATING, Op::Set(Some(Value::from(rating))));
                    }
                    edits.push(edit);
                    marked = true;
                }
                Signal::Label { keys, label, on } => {
                    let name = label.name().to_string();
                    let places = self.places(&keys);
                    let mut edit = MetaEdit {
                        images: self.ids_at(&places),
                        what: MetaWhat::Label,
                        ..MetaEdit::default()
                    };
                    if on {
                        edit.labels_add.push(name.clone());
                    } else {
                        edit.labels_remove.push(name.clone());
                    }
                    for i in places {
                        let has = self.entries[i].labels.contains(&name);
                        if on != has {
                            let op = if on {
                                Op::Add(name.clone())
                            } else {
                                Op::Remove(name.clone())
                            };
                            self.show_at(i, LABELS_FIELD, op);
                        }
                    }
                    edits.push(edit);
                    marked = true;
                }
                Signal::Flag { keys, flag } => {
                    let places = self.places(&keys);
                    let mut edit = MetaEdit {
                        images: self.ids_at(&places),
                        what: MetaWhat::Flag,
                        ..MetaEdit::default()
                    };
                    // A pick and a reject exclude each other; a field
                    // cleared, not set false, so an unflagged photo
                    // stays as it was.
                    let (picked, rejected) = match flag {
                        Flag::Pick => (Value::from(true), Value::Null),
                        Flag::Reject => (Value::Null, Value::from(true)),
                        Flag::None => (Value::Null, Value::Null),
                    };
                    edit.fields.insert(PICKED.into(), picked);
                    edit.fields.insert(REJECTED.into(), rejected);
                    for i in places {
                        self.flag_at(i, flag);
                    }
                    edits.push(edit);
                    marked = true;
                }
                Signal::Tag { keys, add, remove } => {
                    let places = self.places(&keys);
                    for &i in &places {
                        for t in &remove {
                            self.show_at(i, TAGS, Op::Remove(t.clone()));
                        }
                        for t in &add {
                            self.show_at(i, TAGS, Op::Add(t.clone()));
                        }
                    }
                    edits.push(MetaEdit {
                        images: self.ids_at(&places),
                        keywords_add: add,
                        keywords_remove: remove,
                        what: MetaWhat::Tag,
                        ..MetaEdit::default()
                    });
                    self.reindex();
                    marked = true;
                }
                Signal::Stack { top, expanded } => {
                    if let Some(s) = self.at(&top).and_then(|i| self.entries[i].stack.clone()) {
                        self.ask_write(crate::library_write::WriteAsk::Expand(s.id, expanded));
                    }
                }
                Signal::Activate { key } => self.activated = Some(key),
                // A zoom: by size (the grid keeps the size on a resize,
                // `GridResize::FixedSize`; an older count per row turned
                // into one included), or by count from a grid that does
                // not. A selection: the gallery's state holds it, cursor
                // included, already.
                Signal::Zoom { .. } | Signal::ZoomSize { .. } => self.view.results_changed = true,
                Signal::Select { .. } | Signal::DragOut { .. } => {}
                Signal::Vetoed { step, reason } => self.notes.push(format!("{step}: {reason}")),
            }
        }
        self.send_marks(edits);
        if marked && !self.view.filter.is_empty() {
            // The vault answers again; what no longer matches goes now.
            self.view.query = Some(self.query_for(&self.view.filter));
        }
        if marked {
            // So do the other galleries' filters.
            let asks: Vec<(usize, Query)> = (self.parked.iter().enumerate())
                .filter(|(_, (_, g))| !g.filter.is_empty())
                .map(|(i, (_, g))| (i, self.query_for(&g.filter)))
                .collect();
            for (i, q) in asks {
                self.parked[i].1.query = Some(q);
            }
            self.reorder();
        }
        marked
    }

    /// A flag on one image: a pick and a reject exclude each other, the
    /// stars stay either way.
    fn flag_at(&mut self, i: usize, flag: Flag) {
        let (picked, rejected) = (self.entries[i].picked, self.entries[i].rejected);
        match flag {
            Flag::Pick => {
                if rejected {
                    self.show_at(i, REJECTED, Op::Set(None));
                }
                if !picked {
                    self.show_at(i, PICKED, Op::Set(Some(Value::from(true))));
                }
            }
            Flag::Reject => {
                if picked {
                    self.show_at(i, PICKED, Op::Set(None));
                }
                self.show_at(i, REJECTED, Op::Set(Some(Value::from(true))));
            }
            Flag::None => {
                if rejected {
                    self.show_at(i, REJECTED, Op::Set(None));
                }
                if picked {
                    self.show_at(i, PICKED, Op::Set(None));
                }
            }
        }
    }

    /// Runs a mark through the library's step and applies what ran;
    /// refused when a plugin vetoes it.
    fn mark(&mut self, mark: Mark<String>) -> Result<(), String> {
        let signal = change(self.app.as_ref(), LIBRARY, mark);
        if let Signal::Vetoed { step, reason } = &signal {
            return Err(format!("{step}: {reason}"));
        }
        self.handle(vec![signal]);
        Ok(())
    }

    /// A mark asked for by a command (a key): then, culling one photo
    /// with auto-advance on, the cursor moves to the next image.
    fn command_mark(&mut self, mark: Mark<String>) -> Result<(), String> {
        // Only a mark on one photo advances: moving on selects the next
        // photo alone, so on a selection of several the marks that follow
        // (a batch's next command, the next key) would miss the photos
        // the user chose.
        let one = self.targets().is_ok_and(|keys| keys.len() == 1);
        self.mark(mark)?;
        // In Compare the mark went to its active photo: the gallery's
        // cursor stays where it was.
        if one && self.view.auto_advance && self.compare_target().is_none() {
            self.step(1);
        }
        Ok(())
    }

    /// Rates the selected images, 0 to 5 stars; a rejected image is taken
    /// back from the reject, as in darktable.
    pub fn rate(&mut self, rating: i64) -> Result<(), String> {
        if !(0..=5).contains(&rating) {
            return Err(format!("a rating is 0 to 5 stars, not {rating}"));
        }
        let keys = self.targets()?;
        self.command_mark(Mark::Rate {
            keys,
            rating: rating as u8,
        })
    }

    /// Flags the selected images: picked, rejected or neither.
    pub fn flag(&mut self, flag: Flag) -> Result<(), String> {
        let keys = self.targets()?;
        self.command_mark(Mark::Flag { keys, flag })
    }

    /// Rejects the selected images, or takes the reject back when they
    /// all are; the stars are kept either way.
    pub fn toggle_reject(&mut self) -> Result<(), String> {
        let keys = self.targets()?;
        let all = self
            .places(&keys)
            .into_iter()
            .all(|i| self.entries[i].rejected);
        let flag = if all { Flag::None } else { Flag::Reject };
        self.command_mark(Mark::Flag { keys, flag })
    }

    /// Puts a colour label on the selected images, or takes it off (as
    /// the cursor's image has it): one label added or removed, whatever
    /// else the set holds in the vault.
    pub fn toggle_label(&mut self, label: &str) -> Result<(), String> {
        let parsed = ColorLabel::parse(label)
            .filter(|_| LABELS.contains(&label))
            .ok_or_else(|| format!("`{label}` is not one of {}", LABELS.join(", ")))?;
        let keys = self.targets()?;
        let first = self.selected().or_else(|| self.at(&keys[0]));
        let on = !first
            .and_then(|i| self.entries.get(i))
            .is_some_and(|e| e.labels.iter().any(|l| l == label));
        self.command_mark(Mark::Label {
            keys,
            label: parsed,
            on,
        })
    }

    /// Adds tags to the selected images and takes others off.
    pub fn tag(&mut self, add: &[String], remove: &[String]) -> Result<(), String> {
        let keys = self.targets()?;
        self.mark(Mark::Tag {
            keys,
            add: add.to_vec(),
            remove: remove.to_vec(),
        })
    }

    /// Expands or collapses the stack under the cursor.
    pub fn toggle_stack(&mut self) -> Result<(), String> {
        let i = self.selected().ok_or("no image selected")?;
        let s = self.entries[i]
            .stack
            .clone()
            .ok_or("the image is in no stack")?;
        let expanded = !self.view.state.is_expanded(&s.top);
        self.view.state.set_expanded(s.top.clone(), expanded);
        self.ask_write(crate::library_write::WriteAsk::Expand(s.id, expanded));
        Ok(())
    }

    /// Shows a field as the vault holds it, for an image of the library:
    /// after another writer changed it, or after a write failed.
    pub fn show_field(&mut self, image: &str, field: &str, value: Option<&Value>) {
        self.shown_changed();
        if let Some(i) = self.at(image) {
            let (turns, edited) = (self.entries[i].rotation, self.entries[i].edited);
            self.entries[i].show(field, value);
            if self.entries[i].edited != edited {
                // Its "edited" badge comes or goes.
                self.revision += 1;
            }
            if self.entries[i].rotation != turns {
                self.turn_pictures(image);
            }
            if field == TAGS {
                self.reindex();
            }
        }
        if field == helios_vault::copies::CURRENT_VERSION {
            self.versions_changed();
            self.edit_changed(image);
        }
    }

    /// Drops an image's pictures (its thumbnail, its large preview, its
    /// head's render): asked again when drawn, from the thumbnails' cache.
    fn forget_pictures(&mut self, id: &str) {
        self.textures.forget(id);
        self.large_textures.remove(id);
        self.large_asked.remove(id);
        self.forget_version_renders(Some(id));
        if self.heads.renders.remove(id).is_some() {
            let generation = self.heads.generations.entry(id.to_string()).or_default();
            *generation += 1;
        }
    }

    /// Shows an image's pictures held (its thumbnail, its large
    /// preview, its head's and versions' renders) at its quarter turns
    /// now: each turned from the pixels it came as, into its own texture,
    /// at once; nothing dropped, read or fetched again (a node's photo
    /// turns as fast as a local one). A thumbnail with no pixels to turn
    /// (a placeholder) stays as it is.
    fn turn_pictures(&mut self, id: &str) {
        let turns = self.turns(id);
        self.textures.turn(id, turns);
        if let Some(t) = self.large_textures.get_mut(id) {
            t.turn(turns);
        }
        if let Some(h) = self.heads.renders.get_mut(id) {
            h.texture.turn(turns);
        }
        self.version_renders.turn_of(id, turns);
        // Its cells drawn again: the size of their pictures changed.
        self.revision += 1;
    }

    /// An image's quarter turns clockwise, as its pictures are shown.
    fn turns(&self, id: &str) -> u8 {
        self.entry(id).map_or(0, |e| e.rotation)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let wake = &self.sink.wake;
        if wake.ctx.get().is_none() {
            let _ = wake.ctx.set(ctx.clone());
        }
        // Cleared before the queue is drained: a thumbnail sent after the
        // drain sets it again and wakes the window.
        wake.pending.store(false, Ordering::SeqCst);
        let mut any = false;
        let pass = Pass::of(ctx);
        while let Ok((id, arrival)) = self.receiver.try_recv() {
            // RGBA, as the texture holds it.
            let bytes = |w: u32, h: u32| u64::from(w) * u64::from(h) * 4;
            let picture = match arrival {
                Arrival::Linear(image) => thumbnail(&image),
                Arrival::Srgb(rgb) => {
                    // Made again: the new picture, whatever was shown.
                    if self.regenerating.remove(&id) {
                        self.textures.forget(&id);
                    }
                    if self.textures.contains(&id) {
                        // Read from the cache on the frame that drew it
                        // already: the pool's copy is the same picture.
                        self.textures.dropped(&id);
                        continue;
                    }
                    if !self.textures.accepts(&id, bytes(rgb.width, rgb.height)) {
                        // Out of view, beyond the budget: read again from
                        // the cache when its cell comes in view.
                        self.textures.dropped(&id);
                        continue;
                    }
                    rgb_image(&rgb)
                }
                Arrival::Large(rgb) => {
                    self.large_asked.remove(&id);
                    if !self.heads.renders.contains_key(&id) {
                        let texture = Turnable::load(
                            ctx,
                            format!("helios.library.large.{id}"),
                            rgb_image(&rgb),
                            self.turns(&id),
                        );
                        self.large_textures.insert(id, texture);
                        any = true;
                    }
                    continue;
                }
                Arrival::Missing(why) => {
                    self.regenerating.remove(&id);
                    match why {
                        // The file type's placeholder says it all.
                        Reason::NoPreview => {}
                        Reason::Unreadable { .. } => self.set_no_picture(&id, Some(why)),
                        // On another node: its cell says so, until a
                        // picture comes (a display may fetch it).
                        Reason::Awaiting { .. } => {
                            self.unavailable.insert(id.clone());
                            if self.on_node(&id).is_some() && !self.no_pictures.contains_key(&id) {
                                self.set_no_picture(&id, Some(why));
                            }
                        }
                        // Why, as the photo-access layer said.
                        why => {
                            self.unavailable.insert(id.clone());
                            self.set_no_picture(&id, Some(why));
                        }
                    }
                    // A picture shown already (the large entry missing
                    // while the small one is there) stays.
                    if self.textures.contains(&id) && !self.textures.is_shared(&id) {
                        any = true;
                        continue;
                    }
                    let kind = self.file_type(&id);
                    let texture = self
                        .placeholders
                        .entry(kind.clone())
                        .or_insert_with(|| {
                            ctx.load_texture(
                                format!("helios.library.placeholder.{kind}"),
                                rgb_image(&helios_thumbs::placeholder(&kind)),
                                egui::TextureOptions::LINEAR,
                            )
                        })
                        .clone();
                    self.textures
                        .insert(id, Turnable::fixed(texture), true, pass);
                    any = true;
                    continue;
                }
            };
            let texture = Turnable::load(
                ctx,
                format!("helios.library.{id}"),
                picture,
                self.turns(&id),
            );
            // A thumbnail came (the node's, fetched by the link watch):
            // nothing is awaited any more.
            if matches!(self.no_pictures.get(&id), Some(Reason::Awaiting { .. })) {
                self.unavailable.remove(&id);
                self.set_no_picture(&id, None);
            }
            self.textures.insert(id, texture, false, pass);
            any = true;
        }
        any |= self.receive_heads(ctx);
        any |= self.receive_version_renders(ctx);
        if any {
            self.shown_changed();
            ctx.request_repaint();
        }
    }

    /// The Filters' search field: what the gallery shows, typed.
    fn search_bar(&mut self, ui: &mut Ui) {
        // Wrapped, the field no wider than what is left of the line: a
        // narrow panel takes the bar on several lines rather than widen
        // its content past its edge (and cut what comes under it).
        ui.horizontal_wrapped(|ui| self.search_field(ui, true));
        self.advanced_rows(ui);
    }

    /// The search's whole text: its chips' rules, then the words typed
    /// (what the field's filter reads).
    fn whole_search(&self) -> String {
        self.view
            .rules
            .iter()
            .map(|r| r.trim())
            .chain(Some(self.view.search.text().trim()))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The search's whole text as the Advanced rows read it: each
    /// `folder:` term's readable form made its stored key, which the
    /// rows' grammar takes.
    fn advanced_search(&self) -> String {
        self.folder_places.canonical_text(&self.whole_search())
    }

    /// Writes `text` in the search: its key terms as chips, its words
    /// typed. The filter follows at the field's next pass.
    fn write_search(&mut self, text: &str) {
        if let Some((rules, rest)) = suggest::commit(text) {
            self.view.rules = rules;
            self.view.search.set_text(rest);
        } else {
            self.view.rules.clear();
            self.view.search.set_text(text.trim());
        }
    }

    /// Opens the search's Advanced rows (`open`), the first row focused,
    /// or closes them, the rules kept ([`ADVANCED_COMMAND`]); `None` the
    /// other way. Answers whether they are open, and the search's text.
    pub fn set_advanced(&mut self, open: Option<bool>) -> Value {
        let open = open.unwrap_or(self.view.advanced.is_none());
        if !open {
            self.view.advanced = None;
        } else if self.view.advanced.is_none() {
            let mut rows = advanced::Advanced::of(&self.advanced_search());
            rows.focus = true;
            self.view.advanced = Some(rows);
        }
        json!({ "open": open, "query": self.whole_search() })
    }

    /// The Advanced button: opens or closes the search's rows.
    fn advanced_toggle(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = |m: Message| crate::i18n::text(&ctx, m);
        let open = self.view.advanced.is_some();
        let clicked = widgets::selectable_label(
            ui,
            open,
            t(Message::new("gui-library-advanced", "Advanced")),
        )
        .tip(t(Message::new(
            "gui-library-advanced-tip",
            "The search as rows of rules, each one editable",
        )))
        .clicked();
        if clicked {
            self.view.advanced = if open {
                None
            } else {
                Some(advanced::Advanced::of(&self.advanced_search()))
            };
        }
    }

    /// The search's Advanced rows under the field, when open: one row per
    /// rule, kept in step with the field both ways
    /// ([`advanced::Advanced`]).
    fn advanced_rows(&mut self, ui: &mut Ui) {
        let whole = self.advanced_search();
        let Some(rows) = self.view.advanced.as_mut() else {
            return;
        };
        rows.follow(&whole);
        let ctx = ui.ctx().clone();
        let words = crate::rule_editor_ui::Words::new(&|m| crate::i18n::text(&ctx, m));
        let focus = std::mem::take(&mut rows.focus);
        let asked = ui
            .push_id(("helios.library.advanced", &self.view_id), |ui| {
                crate::rule_editor_ui::rows(ui, &rows.editor, &[], &words, focus)
            })
            .inner;
        let Some(text) = asked.and_then(|args| rows.edit(&args)) else {
            return;
        };
        self.write_search(&text);
        let whole = self.advanced_search();
        if let Some(rows) = self.view.advanced.as_mut() {
            rows.written(whole);
        }
        ctx.request_repaint();
    }

    /// What the completion list offers for a `folder:` value being typed
    /// at the end of `typed`, by path level from the folders tree
    /// ([`folder_terms::FolderPlaces::complete`]): each row its place's
    /// levels and its photos.
    fn folder_suggestions(&self, typed: &str, t: &dyn Fn(Message) -> String) -> Vec<Suggestion> {
        let Some((at, value)) = folder_terms::typed_value(typed) else {
            return Vec::new();
        };
        let unnamed = t(Message::new("gui-library-node-unnamed", "Unnamed node"));
        self.folder_places
            .complete(value, &unnamed, FOLDER_OFFERS)
            .iter()
            .map(|o| {
                Suggestion::new(
                    o.levels.join(" › "),
                    format!("{}{}", &typed[..at], folder_terms::written(o)),
                )
                .kind(o.count.to_string())
            })
            .collect()
    }

    /// A chip's words for its term: the rule in words, a `folder:` value
    /// said as its node and its last levels
    /// (`cloudy › Japon › DCIM › 112_PANA`), never a node's key.
    pub fn chip_words(&self, term: &str, t: &dyn Fn(Message) -> String) -> String {
        let (masked, aside) = folder_terms::mask(term);
        let Ok(mut rule) = helios_vault::rules::parse_text(&masked) else {
            return term.to_string();
        };
        let unnamed = t(Message::new("gui-library-node-unnamed", "Unnamed node"));
        folder_terms::show_folders(&mut rule, &|v| {
            let v = folder_terms::masked_value(v, &aside).unwrap_or(v);
            self.folder_places.chip(v, &unnamed).join(" › ")
        });
        suggest::chip_words(&rule, t)
    }

    /// The search field, in the line `ui` lays out, no wider than what is
    /// left of it: what is typed filters the gallery. In a column
    /// (`fill`), it takes the line's width but for its +, × and the
    /// Advanced button, and widens with the column; the chips wrap above
    /// the text. In a bar it stays narrow, the facets beside it.
    fn search_field(&mut self, ui: &mut Ui, fill: bool) {
        let ctx = ui.ctx().clone();
        let search = crate::i18n::text(&ctx, Message::new("gui-library-search", "Search images"));
        let width = if fill {
            let advanced =
                crate::i18n::text(&ctx, Message::new("gui-library-advanced", "Advanced"));
            search_width(ui, &advanced)
        } else {
            // The field's box holds its icon and its "+" beside the text.
            (ui.available_width() - SEARCH_BESIDE).clamp(80.0, 220.0)
        };
        // Helios reads the whole text with the vault's grammar: the key
        // terms typed in full show as chips (its rules), the words stay
        // text, and the keys the word typed starts are suggested (G4).
        let t = |m: Message| crate::i18n::text(&ctx, m);
        let typed = self.view.search.text().to_string();
        let mut offered: Vec<Suggestion> = suggest::key_suggestions(&self.search_keys, &typed)
            .into_iter()
            .map(|k| {
                Suggestion::new(
                    suggest::key_row(k, &t),
                    suggest::complete_key(&typed, &k.key),
                )
            })
            .collect();
        offered.extend(self.folder_suggestions(&typed, &t));
        let chips: Vec<AppChip> = self
            .view
            .rules
            .iter()
            .enumerate()
            .map(|(k, rule)| {
                let words = self.chip_words(rule, &t);
                // Its rule is part of the field's filter: the
                // `library.filter` step sees the whole search.
                AppChip::new(k.to_string(), words).term(rule.clone())
            })
            .collect();
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        // The main gallery's field is the Library's (`library.filter`
        // names it); another gallery's is its own, its widgets apart
        // when both draw in one pass (an embedded Library window).
        let name = if self.view_id == MAIN_GALLERY {
            LIBRARY.to_string()
        } else {
            format!("{LIBRARY}:{}", self.view_id)
        };
        let mut field = SearchField::new(&name)
            .label(search)
            .width(width)
            .whole_text(true)
            .suggestions(&offered)
            .chips(&chips);
        if let Some(app) = &self.app {
            field = field.app(app);
        }
        let out = field.show(ui, &mut self.view.search);
        self.advanced_toggle(ui);
        let mut picked = false;
        for event in self.view.search.take_events() {
            match event {
                // The text is now the suggestion's: its value comes next.
                SearchEvent::Picked(_) => picked = true,
                SearchEvent::ChipRemoved(id) => {
                    if let Ok(k) = id.parse::<usize>()
                        && k < self.view.rules.len()
                    {
                        self.view.rules.remove(k);
                    }
                }
                // Set whole (a command, a hook): its rules are in the
                // text now.
                SearchEvent::FilterSet => self.view.rules.clear(),
                _ => {}
            }
        }
        // A key term typed in full (a space after it, or Enter) becomes a
        // chip; the words stay in the field.
        let text = self.view.search.text().to_string();
        let entered = enter && !picked && (out.response.has_focus() || out.response.lost_focus());
        if ((text != typed && text.ends_with(char::is_whitespace)) || entered)
            && let Some((rules, rest)) = suggest::commit(&text)
        {
            self.view.rules.extend(rules);
            self.view.search.set_text(rest);
        }
        // The field's filter is the whole search: the chips' rules, then
        // the words typed. A chip made or removed reaches it at the next
        // pass.
        let asked = out.changed;
        let now = ctx.input(|i| i.time);
        if let Some(filter) = asked {
            self.view.typed = Some((filter.clone(), now));
            self.filtered(filter);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                crate::recent_filters::TYPED_REST,
            ));
        }
        // A filter typed counts as used once it rests.
        if self.view.typed.as_ref().is_some_and(|(f, at)| {
            now - at >= crate::recent_filters::TYPED_REST && *f == self.view.filter
        }) {
            self.record_filter();
        }
    }

    /// The Results' bar: the count and the sort on a line; then how the
    /// results show (thumbnails at a size, or a list), auto-advance,
    /// Compare and Import. Each group on a line of its own, so a narrow
    /// panel does not wrap the count away from what it counts.
    fn results_bar(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        let ctx = ui.ctx().clone();
        let count = crate::i18n::text(
            &ctx,
            Message::new("gui-library-count", "{ $shown } of { $total }")
                .with("shown", self.view.order.len())
                .with("total", self.entries.len()),
        );
        if options.sort_count {
            ui.horizontal_wrapped(|ui| {
                self.sort_menu(ui);
                ui.muted(count);
            });
        }
        if !options.view_options {
            return;
        }
        let import = self
            .import_offered
            .then(|| crate::i18n::text(&ctx, Message::new("gui-library-import", "Import…")));
        // A toggle: in Compare, it says the way back and takes it.
        let comparing = self.comparing();
        let (compare, compare_hint) = if comparing {
            (
                back_to_grid(&ctx),
                crate::i18n::text(
                    &ctx,
                    Message::new(
                        "gui-library-compare-leave-tip",
                        "Leave Compare, back to the grid (C or Escape)",
                    ),
                ),
            )
        } else {
            (
                crate::i18n::text(&ctx, Message::new("gui-library-compare", "Compare")),
                crate::i18n::text(
                    &ctx,
                    Message::new(
                        "gui-library-compare-tip",
                        "The selected photos side by side (C)",
                    ),
                ),
            )
        };
        let can_compare = comparing || self.view.state.selection().len() >= 2;
        ui.horizontal_wrapped(|ui| {
            self.view_menu(ui);
            self.auto_advance_toggle(ui);
            // Compare's words where they fit on the line, else its icon
            // alone (named, with its tip), so a narrow panel keeps it on
            // the line, on one line.
            let words = egui::WidgetText::from(compare.as_str())
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Button,
                )
                .size()
                .x
                + 2.0 * ui.spacing().button_padding.x;
            let narrow = ui.available_size_before_wrap().x < words;
            let clicked = ui
                .add_enabled_ui(can_compare, |ui| {
                    if narrow {
                        let icon = if comparing {
                            "phosphor:squares-four"
                        } else {
                            "phosphor:square-split-horizontal"
                        };
                        ui.add(
                            IconWidget::new(IconSource::named(icon, "library bar"))
                                .label(&compare)
                                .sense_click(),
                        )
                    } else {
                        helios_ui::action(ui, Action::Secondary, &compare)
                    }
                })
                .inner
                .tip(compare_hint)
                .clicked();
            if clicked {
                crate::dialogs::request(
                    ui.ctx(),
                    crate::dialogs::Request::Run(
                        crate::comparison::COMMAND.into(),
                        Value::Null,
                        helios_shell::commands::Origin::User,
                    ),
                );
            }
            if let Some(import) = import
                && helios_ui::action(ui, Action::Secondary, &import).clicked()
            {
                self.import_asked = true;
            }
        });
    }

    /// How the results show, as a file browser's dialog offers it:
    /// thumbnails so many per row (one fills the view), a list, or
    /// details in columns. A count picked is the size that shows it at
    /// the view's width, kept as the window is resized (more columns as it
    /// widens). A count zoomed to (Ctrl and the wheel, + and -) shows as
    /// one more choice.
    fn view_menu(&mut self, ui: &mut Ui) {
        /// A choice of the menu: thumbnails so many per row, a list,
        /// details.
        #[derive(Clone, Copy, PartialEq)]
        enum Shown {
            Thumbnails(u32),
            List,
            Details,
        }
        let ctx = ui.ctx().clone();
        let word = |m: Message| crate::i18n::text(&ctx, m);
        let per_row = self
            .view
            .state
            .zoom()
            .per_row()
            .or(self.view.shown_per_row)
            .unwrap_or(grid::DEFAULT_PER_ROW);
        let mut current = match self.view.mode {
            ResultsMode::List => Shown::List,
            ResultsMode::Details => Shown::Details,
            ResultsMode::Thumbnails => Shown::Thumbnails(per_row),
        };
        let mut options: Vec<(Shown, String)> = PER_ROW_CHOICES
            .iter()
            .map(|&n| (Shown::Thumbnails(n), word(per_row_name(n))))
            .collect();
        if let Shown::Thumbnails(n) = current
            && !PER_ROW_CHOICES.contains(&n)
        {
            let at = PER_ROW_CHOICES.iter().filter(|&&c| c > n).count();
            options.insert(at, (Shown::Thumbnails(n), word(per_row_name(n))));
        }
        options.push((
            Shown::List,
            word(Message::new("gui-library-view-list", "List")),
        ));
        options.push((
            Shown::Details,
            word(Message::new("gui-library-view-details", "Details")),
        ));
        let name = word(Message::new("gui-library-view", "View as"));
        let tip = word(Message::new(
            "gui-library-view-tip",
            "Show the results as thumbnails so many per row, as a list, or as details in columns",
        ));
        if helios_ui::choice(ui, "helios.library.view", &name, &mut current, &options)
            .tip(&tip)
            .changed()
        {
            match current {
                Shown::Thumbnails(n) => {
                    self.view.mode = ResultsMode::Thumbnails;
                    self.view.state.set_zoom(grid::Zoom::PerRow(n));
                }
                Shown::List => self.view.mode = ResultsMode::List,
                Shown::Details => self.view.mode = ResultsMode::Details,
            }
            self.view.results_changed = true;
        }
        // Versions as cells (L-C5 option C), through the bus as an agent
        // sets it: `library.view.set` on this pane.
        let cells_name = word(Message::new(
            "gui-library-versions-as-cells",
            "Show Versions as Cells",
        ));
        let mut cells = self.view.versions == helios_template::VersionsShown::Cells;
        let r = egui_pop::core::widgets::checkbox(ui, &mut cells, cells_name.as_str());
        egui_pop::core::a11y::name(&r, egui::Role::CheckBox, &cells_name);
        if r.changed() {
            let versions = if cells {
                helios_template::VersionsShown::Cells
            } else {
                helios_template::VersionsShown::Badge
            };
            // The pane by the name `library.view.set` takes: `main`, a
            // Library view's id; a gallery it cannot name (the Library
            // window's) is the one in use, as the click made it.
            let pane = if self.view_id == MAIN_GALLERY {
                Value::from(MAIN_GALLERY)
            } else if crate::library_views::is_view(&self.view_id) {
                Value::from(self.view_id.clone())
            } else {
                Value::Null
            };
            crate::dialogs::request(
                ui.ctx(),
                crate::dialogs::Request::Run(
                    crate::library_views::SET_COMMAND.into(),
                    json!({ "pane": pane, "versions": versions.name() }),
                    helios_shell::commands::Origin::User,
                ),
            );
        }
    }

    /// Auto-advance, a discreet toggle: the fast-forward icon, muted off
    /// and in the accent on; named, and said pressed or not, for screen
    /// readers. It runs `vault.autoAdvance`, which turns it on or off in
    /// the gallery the user works in (this one) and keeps it with that
    /// view in the workspace.
    fn auto_advance_toggle(&mut self, ui: &mut Ui) {
        let on = self.view.auto_advance;
        let tip = self.mark_tip(
            ui.ctx(),
            Message::new(
                "gui-library-auto-advance-tip",
                "Auto-advance: after a rating, flag or reject from the keyboard, go to the next photo",
            ),
            AUTO_ADVANCE_COMMAND,
        );
        let tone = if on {
            IconTone::Accent
        } else {
            IconTone::Muted
        };
        let response = ui.add(
            IconWidget::new(IconSource::named("phosphor:fast-forward", "library bar"))
                .tone(tone)
                .label(&tip)
                .selected(on),
        );
        if response.clicked() {
            crate::dialogs::request(
                ui.ctx(),
                crate::dialogs::Request::Run(
                    AUTO_ADVANCE_COMMAND.into(),
                    json!({ "on": !on }),
                    helios_shell::commands::Origin::User,
                ),
            );
        }
    }

    /// The facet counts of the filter in force (`docs/design/library.md`,
    /// L4), a line per facet: each value with how many of the photos
    /// shown carry it; a click adds it to the filter. Shown while a filter
    /// is in force, once the vault counted.
    fn facets_bar(&mut self, ui: &mut Ui) {
        self.facet_lines(ui, false);
    }

    /// The facets, each on a line of its own, or all in the line `ui`
    /// lays out when `one_line`.
    fn facet_lines(&mut self, ui: &mut Ui, one_line: bool) {
        if self.view.filter.is_empty() {
            return;
        }
        let Some(facets) = self.view.facets.clone() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let mut add = None;
        for (key, facet) in self.search_keys.faceted() {
            let values = facets.of(facet);
            if values.is_empty() {
                continue;
            }
            let facet_ui = |ui: &mut Ui| {
                ui.muted(crate::i18n::text(&ctx, key.label.clone()));
                for (value, n) in values {
                    let shown = key.shown(&ctx, value);
                    if helios_ui::row_action(ui, Action::Secondary, &format!("{shown} {n}"))
                        .clicked()
                    {
                        add = Some(key.term_of(value));
                    }
                }
            };
            if one_line {
                facet_ui(ui);
            } else {
                ui.horizontal_wrapped(facet_ui);
            }
        }
        if let Some(term) = add {
            let filter = with_facet_term(&self.view.filter, &term);
            self.apply_filter(filter);
        }
    }

    /// The sort's menu and its direction: a change runs
    /// [`SORT_COMMAND`], which the workspace keeps.
    fn sort_menu(&mut self, ui: &mut Ui) {
        use helios_vault::{Order, Sort};
        let ctx = ui.ctx().clone();
        let word = |m: Message| crate::i18n::text(&ctx, m);
        let shown = self.gallery_sort();
        let mut chosen = shown;
        let current = word(sort_label(shown.by));
        let tip = word(Message::new("gui-library-sort-tip", "Sort by"));
        let combo = widgets::combo_box("helios.library.sort").selected_text(current.clone());
        let menu = ui
            .combo_box(combo, |ui| {
                for by in Sort::ALL.into_iter().filter(|s| *s != Sort::Id) {
                    // Sharpness starts with the sharpest.
                    let descending = if by == Sort::Focus && shown.by != Sort::Focus {
                        true
                    } else {
                        shown.descending
                    };
                    widgets::selectable_value(
                        ui,
                        &mut chosen,
                        Order { by, descending },
                        word(sort_label(by)),
                    );
                }
            })
            .response
            .tip(&tip);
        // Named for screen readers (and tests): "Sort by", its value the
        // sort chosen.
        menu.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), &tip);
            info.current_text_value = Some(current.clone());
            info
        });
        let (arrow, tip) = if shown.descending {
            (
                "↓",
                Message::new(
                    "gui-library-sort-descending",
                    "Descending: newest, largest or Z first",
                ),
            )
        } else {
            (
                "↑",
                Message::new(
                    "gui-library-sort-ascending",
                    "Ascending: oldest, smallest or A first",
                ),
            )
        };
        let tip = word(tip);
        let flip = helios_ui::action(ui, Action::Secondary, arrow).tip(&tip);
        flip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &tip));
        if flip.clicked() {
            chosen.descending = !chosen.descending;
        }
        if chosen != shown {
            self.ask_sort(ui.ctx(), chosen);
        }
    }

    /// Asks the gallery in force sorted by `order`: a pane (the main
    /// gallery or a Library view) alone, through `library.view.set`, as
    /// its sort menu or a header click does; another gallery sorts the
    /// library ([`SORT_COMMAND`]).
    pub(crate) fn ask_sort(&self, ctx: &egui::Context, order: helios_vault::Order) {
        let sort = serde_json::json!({ "by": order.by.name(), "descending": order.descending });
        let id = self.view_id.as_str();
        let (command, args) = if id == MAIN_GALLERY || crate::library_views::is_view(id) {
            (
                crate::library_views::SET_COMMAND,
                serde_json::json!({ "pane": id, "sort": sort }),
            )
        } else {
            (SORT_COMMAND, sort)
        };
        crate::dialogs::request(
            ctx,
            crate::dialogs::Request::Run(
                command.into(),
                args,
                helios_shell::commands::Origin::User,
            ),
        );
    }

    /// A mark button's tooltip and name: what a click does, with the
    /// keys `command` is bound to now (a key the user rebound shows as
    /// rebound, none when it has none).
    fn mark_tip(&self, ctx: &egui::Context, what: Message, command: &str) -> String {
        let what = crate::i18n::text(ctx, what);
        let keys = self
            .app
            .as_ref()
            .and_then(|app| {
                egui_pop::model::ids::CommandId::new(command)
                    .ok()
                    .map(|id| app.keys_for(&id))
            })
            .unwrap_or_default();
        with_keys(ctx, what, &keys)
    }

    /// egui-pop's colour label buttons, each with Helios's tooltip: what
    /// a click does and the keys bound to it now.
    fn color_labels(
        &self,
        ctx: &egui::Context,
        labels: egui_pop::views::library::Labels,
        side: f32,
    ) -> ColorLabels {
        ColorLabel::ALL
            .into_iter()
            .fold(ColorLabels::new(labels).size(side), |buttons, label| {
                let (what, command) = label_tip(label);
                buttons.tooltip(label, self.mark_tip(ctx, what, command))
            })
    }

    /// egui-pop's pick and reject buttons, each with Helios's tooltip:
    /// what a click does and the keys bound to it now.
    fn flag_toggle(&self, ctx: &egui::Context, flag: Flag, side: f32) -> FlagToggle {
        [
            (
                Flag::Pick,
                Message::new("gui-library-flag-pick-tip", "Flag as pick"),
                "vault.flag.pick",
            ),
            (
                Flag::Reject,
                Message::new("gui-library-flag-reject-tip", "Reject"),
                "vault.flag.reject",
            ),
        ]
        .into_iter()
        .fold(
            FlagToggle::new(flag).size(side),
            |buttons, (which, what, command)| {
                buttons.tooltip(which, self.mark_tip(ctx, what, command))
            },
        )
    }

    /// The `main` gallery as a host asks for it
    /// (`docs/design/library-search.md`, section 6): the search, the
    /// sources, the sort and count, the view options and the current
    /// photo's marks each drawn when the options ask, then the grid.
    pub fn show(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        self.show_as(ui, options, options.id);
    }

    /// [`Library::show`], drawing the gallery `id` in place of the
    /// options' own: a Library view opened as a panel instance draws the
    /// gallery named after it (`helios.vault#2`).
    pub fn show_as(&mut self, ui: &mut Ui, options: &GalleryOptions, id: &str) {
        // Each host draws its own gallery; a pass with input makes it the
        // one commands act on, a pass without leaves that as it was.
        let input = ui
            .ctx()
            .input(|i| !i.events.is_empty() || i.pointer.any_down());
        self.note_gesture(ui, WriteSource::Gallery);
        // The pane in use: the one pressed in (every pane draws in a pass
        // with input, so the press's place tells them apart).
        let pressed_here =
            ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect());
        if input {
            self.claim_focus(ui, id, pressed_here);
        }
        if pressed_here && options.drives_pane() {
            self.pane = id.to_string();
        }
        self.activate(id);
        self.show_view(ui, options);
        self.activate_focused();
    }

    /// The pane the user works in, whose topology F5 and F6 copy and move
    /// from and the Photo details follow: the last pane worked in, while
    /// it is there, else the main gallery.
    pub fn pane(&self) -> &str {
        if self.pane != MAIN_GALLERY && self.has_gallery(&self.pane) {
            &self.pane
        } else {
            MAIN_GALLERY
        }
    }

    /// Makes the pane `id` the one in use, as a press in it does (Tab,
    /// [`commander::SWITCH_COMMAND`]): the Photo details follow it, and
    /// commands without a gallery act on it.
    pub fn set_pane(&mut self, id: &str) {
        if self.has_gallery(id) {
            self.pane = id.to_string();
            self.focused = id.to_string();
        }
    }

    /// The main window's Explore panel ([`EXPLORE_PANEL`]): the main
    /// gallery's mode switch and the mode's tree, the whole panel's
    /// height, scrolled. A click scopes the grid through a command
    /// ([`BROWSE_COMMAND`] and the scope commands). Its counts follow
    /// the filters ("2 of 3"); while filters narrow the grid, a chip
    /// says them, removed to drop them ([`scope::FILTER_CLEAR_COMMAND`]),
    /// whether the Filters panel is open or not: what Explore draws
    /// depends on its photo set alone, never on the other panels.
    pub fn explore(&mut self, ui: &mut Ui) {
        // The main grid's navigator: a press in it makes the main grid
        // the pane in use (the Compare panes template's first topology),
        // as a press in the main Filters does.
        if ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
            self.pane = MAIN_GALLERY.to_string();
        }
        self.explore_of(ui, MAIN_GALLERY);
    }

    /// The Explore of the gallery `id`, as [`Library::explore`] draws the
    /// main gallery's: a Library view's own, drawn by an Explore instance
    /// paired with it ([`crate::library_views::CompanionState`]). A click
    /// in its tree scopes that view alone.
    pub fn explore_of(&mut self, ui: &mut Ui, id: &str) {
        self.show_part_of(ui, id, |library, ui| {
            if !library.explorable() {
                let text = crate::i18n::text(
                    ui.ctx(),
                    Message::new("gui-library-explore-empty", "No photos to explore yet"),
                );
                ui.muted(text);
                return;
            }
            library.explorer_switch(ui);
            if library.has_filters() {
                let said = crate::i18n::text(
                    ui.ctx(),
                    Message::new("gui-library-explore-filtered", "Filtered: { $filters }")
                        .with("filters", library.filters()),
                );
                if helios_ui::restriction(ui, &said) {
                    crate::dialogs::request(
                        ui.ctx(),
                        crate::dialogs::Request::Run(
                            scope::FILTER_CLEAR_COMMAND.into(),
                            json!({ "gallery": library.view_id }),
                            helios_shell::commands::Origin::User,
                        ),
                    );
                }
            }
            let id = format!("helios.library.explore.{}", library.view_id);
            helios_ui::scroll(ui, &id, Scroll::Region, |ui| library.sources_tree(ui));
        });
    }

    /// The main window's Details panel ([`DETAILS_PANEL`]): the current
    /// photo's capture details, then the selection's marks, fields,
    /// keywords and versions; "No image under the cursor" without one.
    pub fn details(&mut self, ui: &mut Ui) {
        let pane = self.pane().to_string();
        self.details_of(ui, &pane);
    }

    /// The Photo details (the Metadata panel) of the gallery `id`: a
    /// Library view's own, drawn by a Photo details instance paired with
    /// it ([`crate::library_views::CompanionState`]).
    pub fn details_of(&mut self, ui: &mut Ui, id: &str) {
        self.show_part_of(ui, id, |library, ui| {
            let id = format!("helios.library.details.{}", library.view_id);
            helios_ui::scroll(ui, &id, Scroll::Region, |ui| library.details_body(ui));
        });
    }

    /// A host of the gallery `id` drawn in a pass with input makes it the
    /// one commands act on. Where several hosts draw in one pass (a
    /// Library window embedded in the main one: kittest, the web), the
    /// one pressed in wins, else one on a window over the main window's
    /// panels, else the last drawn.
    fn claim_focus(&mut self, ui: &Ui, id: &str, pressed_here: bool) {
        let claim = if pressed_here {
            2
        } else {
            u8::from(ui.layer_id().order != egui::Order::Background)
        };
        let pass = ui.ctx().cumulative_pass_nr();
        if self.focus_claim.0 != pass || claim >= self.focus_claim.1 {
            self.focused = id.to_string();
            self.focus_claim = (pass, claim);
        }
    }

    /// Draws one part of the gallery `pane` in a panel of its own, as
    /// [`Library::show_as`] draws the Filters and the Results: that
    /// gallery in force while it draws, the one with the input focused.
    fn show_part_of(&mut self, ui: &mut Ui, pane: &str, part: impl FnOnce(&mut Self, &mut Ui)) {
        let input = ui
            .ctx()
            .input(|i| !i.events.is_empty() || i.pointer.any_down());
        let pane = pane.to_string();
        if input {
            let pressed_here =
                ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect());
            self.claim_focus(ui, &pane, pressed_here);
        }
        self.activate(&pane);
        self.receive(ui.ctx());
        part(self, ui);
        self.activate_focused();
    }

    /// Forgets the gallery `id` (a Library view closed): its search,
    /// filter, selection and cursor go; the others keep theirs. The one
    /// in force or focused is the main gallery's after.
    pub fn forget_gallery(&mut self, id: &str) {
        if id == MAIN_GALLERY {
            return;
        }
        if self.focused == id {
            self.focused = MAIN_GALLERY.to_string();
        }
        if self.pane == id {
            self.pane = MAIN_GALLERY.to_string();
        }
        if self.view_id == id {
            self.activate(MAIN_GALLERY);
        }
        self.parked.retain(|(g, _)| g != id);
    }

    /// Whether a gallery `id` was made (drawn or set) since the Library
    /// started or it was forgotten.
    pub fn has_gallery(&self, id: &str) -> bool {
        self.view_id == id || self.parked.iter().any(|(g, _)| g == id)
    }

    /// The photo under the cursor of the gallery in force, by id.
    pub fn cursor(&self) -> Option<String> {
        self.view.state.selection().cursor().cloned()
    }

    /// [`Library::show`], its gallery in force: the part its host asks.
    /// A host draws one part: the Filters and the Results are panels of
    /// their own, placed by the workbench.
    fn show_view(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        self.receive(ui.ctx());
        match options.parts {
            Parts::Filters => self.filters_part(ui, options),
            Parts::Results => self.results_part(ui, options),
        }
    }

    /// The gallery's Filters: the search field, what restricts the view,
    /// the facets and the sources. No photos: the marks are the Photo
    /// details' (the Metadata panel).
    ///
    /// The panel's shape lays them out, with nothing to set: docked
    /// wider than tall (above the Results, a bar's shape), the search,
    /// the restrictions and the facets share one line, the sources behind
    /// a "Sources" drop-down at its start; otherwise they stack in a
    /// column ([`is_bar_shaped`]).
    fn filters_part(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        let id = format!("helios.library.filters.{}", self.view_id);
        let bar = is_bar_shaped(ui.available_size());
        helios_ui::scroll(ui, &id, Scroll::Region, |ui| {
            if bar {
                self.filters_bar(ui, options);
            } else {
                if options.has_search() {
                    self.search_bar(ui);
                    self.restrictions_line(ui);
                    self.facets_bar(ui);
                }
                if options.has_sources() {
                    self.sources_panel(ui);
                }
            }
        });
    }

    /// The Filters as a bar: the sources' drop-down, the search field,
    /// the restrictions and the facets on one line (wrapped only when
    /// they overflow it), the advanced rows under it.
    fn filters_bar(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        ui.horizontal_wrapped(|ui| {
            if options.has_sources() {
                self.sources_menu(ui);
            }
            if options.has_search() {
                self.search_field(ui, false);
                let restrictions = self.restrictions(ui.ctx());
                if !restrictions.is_empty() || !self.view.filter.is_empty() {
                    self.restriction_chips(ui, restrictions);
                }
                self.facet_lines(ui, true);
            }
        });
        if options.has_search() {
            self.advanced_rows(ui);
        }
    }

    /// The gallery's Results: its bar, then the photos as thumbnails or
    /// as a list, with the culling keys.
    fn results_part(&mut self, ui: &mut Ui, options: &GalleryOptions) {
        // The bar (with the import button) stays in place while the
        // library is empty.
        self.results_bar(ui, options);
        if self.entries.is_empty() {
            let text = crate::i18n::text(
                ui.ctx(),
                Message::new(
                    "gui-library-empty",
                    "No photos yet: import a card or a folder, or drop photos on the window",
                ),
            );
            ui.muted(text);
            self.import_button(ui);
            return;
        }
        // The photos a new selection on its way was counted to take: the
        // grid lays them out at once, the rows come filling them.
        let expected = self.pending_len();
        if self.view.order.is_empty() && self.view.waiting.is_some() && expected == 0 {
            // A new selection on its way, not counted yet: no photo of
            // the one before, and no "nothing matches" before it is
            // answered.
            self.waiting_part(ui);
            return;
        }
        if self.view.order.is_empty() && self.view.waiting.is_none() && self.answered() {
            // Photos there, none shown: say why, with the way out (a
            // workspace may open on an empty album).
            let case = if self.collection().is_some() {
                helios_ui::Empty::EmptyAlbum
            } else {
                helios_ui::Empty::NoMatch
            };
            if helios_ui::empty(ui, case) {
                self.show_all();
            }
            return;
        }
        let label = crate::i18n::text(ui.ctx(), Message::new("gui-library-images", "Images"));
        let keymap = grid_keys();
        let words = PresenceWords::of(ui.ctx());
        let out = if self.view.mode == ResultsMode::List {
            self.results_list(ui, &label)
        } else if self.view.mode == ResultsMode::Details {
            self.results_table(ui, &label)
        } else {
            // Versions as cells: a cell per head, in a grid state of
            // their own (`cells`), the badge counting them left out.
            let cells = self.shows_cells().then(|| self.cells_order());
            if cells.is_some() {
                self.cells_before();
            }
            let no_heads = HashMap::new();
            let items = Items {
                entries: &self.entries,
                order: cells.as_ref().map_or(&self.view.order, |(o, _)| o),
                stacks: self.view.filter.is_empty(),
                revision: self.revision,
                words: &words,
                backups: (self.backup_badges == Shown::Yes).then_some(&self.backups),
                quick: &self.quick_set,
                heads: if cells.is_some() {
                    &no_heads
                } else {
                    &self.head_counts
                },
                volumes: &self.volumes,
                no_pictures: &self.no_pictures,
                operations: &self.operations,
                now: std::time::Instant::now(),
            };
            let thumbs = Thumbs {
                textures: &self.textures,
                pass: Pass::of(ui.ctx()),
                in_view: Some(&self.in_view),
                changed: Some(&self.view_changed),
            };
            // The zoom is a size: a wider view shows more columns of
            // thumbnails that keep their size, as catalogue apps do.
            let mut grid = ThumbGrid::new("grid")
                .label(label)
                .keymap(keymap)
                .drag_out(true)
                .resize(grid::GridResize::FixedSize);
            if let Some(app) = &self.app {
                grid = grid.app(app);
            }
            // The photos still to come as pending cells after those come
            // (a head per cell counts versions, not photos: none there).
            if cells.is_none() {
                grid = grid.expected_len(expected);
            }
            // The room the grid has, as it reads it: the view menu names
            // the zoom by the count per row its size shows there.
            let width = ui.available_width() - ui.spacing().scroll.allocated_width();
            let gap = egui_pop::core::theme::Tokens::of(ui.ctx()).space.s;
            let before = self.view.state.zoom();
            let mut out = match &cells {
                Some((_, numbers)) => {
                    let items = cells::CellItems {
                        items,
                        numbers,
                        heads: &self.head_counts,
                    };
                    let thumbs = cells::CellThumbs {
                        thumbs,
                        heads: &self.versions,
                        renders: &self.version_renders,
                    };
                    let mut out = grid.show(ui, &mut self.view.cells, &items, &thumbs);
                    out.signals = self.cells_after(out.signals);
                    out
                }
                None => grid.show(ui, &mut self.view.state, &items, &thumbs),
            };
            self.view.shown_per_row = match self.view.state.zoom() {
                grid::Zoom::Points(p) => grid::Zoom::from_points(p, width, gap)
                    .per_row()
                    .map(|n| n.min(grid::Zoom::most_per_row(width, gap))),
                grid::Zoom::PerRow(n) => Some(n),
            };
            // A count per row the grid turned into the size that shows it
            // (the default zoom, an older workspace's) is no zoom of the
            // user's: the same thumbnails show, so it is not kept as a
            // workspace edit, which would be an undo step nobody made.
            if let grid::Zoom::PerRow(n) = before
                && matches!(self.view.state.zoom(), grid::Zoom::Points(_))
                && self.view.shown_per_row
                    == Some(n.max(1).min(grid::Zoom::most_per_row(width, gap)))
            {
                out.signals
                    .retain(|s| !matches!(s, grid::Signal::ZoomSize { .. }));
            }
            (out.response, out.signals)
        };
        let out = Drawn {
            response: out.0,
            signals: out.1,
        };
        self.after_pass(ui.ctx());
        let in_view = self.in_view.borrow().clone();
        self.feed_in_view(in_view, true);
        carry_out(ui.ctx(), &out.signals, self.shown_quick(), &self.textures);
        self.drop_keyword_on_grid(&out.response);
        crate::name_rect(ui.ctx(), "helios.library.grid", out.response.rect);
        self.presence_hover(ui, "grid");
        // Its context menu, a secondary click anywhere on it (a cell
        // takes the click, the grid only its focus).
        self.photo_menu(ui, out.response.rect);
        self.deselect_on_empty_click(ui, out.response.rect);
        self.bind_clipboard(ui.ctx(), out.response.rect);
        self.handle(out.signals);
    }

    /// A plain click on the grid's empty space, between or after the
    /// photos, selects none, as in a file manager (owner rule): no cell
    /// took the click (egui-pop's cells and rows sense clicks, its band
    /// only drags), nothing drawn over the grid there. It runs
    /// [`SELECT_NONE_COMMAND`] on this pane, over the bus.
    fn deselect_on_empty_click(&self, ui: &Ui, area: egui::Rect) {
        let at = ui.input(|i| {
            (i.pointer.primary_clicked() && i.modifiers.is_none())
                .then(|| i.pointer.interact_pos())
                .flatten()
        });
        let Some(at) = at.filter(|p| area.contains(*p)) else {
            return;
        };
        let ctx = ui.ctx();
        if ctx.layer_id_at(at) != Some(ui.layer_id())
            || ctx.viewport(|v| v.interact_widgets.clicked.is_some())
            || self.view.state.selection().keys().is_empty()
        {
            return;
        }
        crate::dialogs::request(
            ctx,
            crate::dialogs::Request::Run(
                SELECT_NONE_COMMAND.into(),
                json!({ "view": self.view_id }),
                helios_shell::commands::Origin::User,
            ),
        );
    }

    /// The empty grid of a new selection on its way: before the node
    /// counted its photos, a loader once [`WAIT_DELAY`] passed (a quick
    /// source shows none), its reason in its tooltip (the node it waits
    /// on); the offline-node symbol instead when that node is not
    /// reached. Once the count is in, the loader goes: the grid lays out
    /// its pending cells instead (none for a count of 0).
    fn waiting_part(&mut self, ui: &mut Ui) {
        use egui_pop::core::motion::{self, Busy};
        use egui_pop::core::progress::Spinner;
        let ctx = ui.ctx().clone();
        let Some(waiting) = self.view.waiting.as_mut() else {
            return;
        };
        // The delay counts from the first pass that waited.
        let since = *waiting.since.get_or_insert_with(|| motion::now(&ctx));
        let (query, counted) = (waiting.query, waiting.expected.is_some());
        crate::name_rect(
            &ctx,
            "helios.library.waiting",
            ui.available_rect_before_wrap(),
        );
        if counted {
            return;
        }
        let node = self.waited_node();
        if let Some(n) = node.as_ref().filter(|n| !n.online) {
            let offline = Reason::NodeOffline {
                node: n.name.clone(),
                since: n.last_seen.map(|ms| ms / 1000),
            };
            // Centred in the empty results by their layout.
            ui.centered_and_justified(|ui| crate::no_picture::symbol_here(ui, &offline));
            return;
        }
        let id = egui::Id::unique(("helios.library.waiting", &self.view_id, query));
        if !Busy::new(id, since)
            .delay(WAIT_DELAY)
            .min(0.0)
            .visible(&ctx, true)
        {
            return;
        }
        let said = crate::i18n::text(&ctx, waiting_words(node.as_ref()));
        // Centred in the empty results by their layout: the spinner keeps
        // its own size inside it.
        ui.centered_and_justified(|ui| {
            ui.add(Spinner::new().name(&said).size(32.0)).tip(&said);
        });
    }

    /// Whether what is shown is final: no filter, or the vault answered
    /// it, or a set is shown alone.
    fn answered(&self) -> bool {
        self.view.only.is_some() || self.view.filter.is_empty() || self.view.matches.is_some()
    }

    /// Every photo of the Library: no album, folder, import, set or
    /// filter.
    pub fn show_all(&mut self) {
        self.set_filter(Filter::default());
    }

    /// What limits the photos shown, each with how to lift it: the
    /// album, the folder, the import session, a set shown alone.
    pub fn restrictions(&self, ctx: &egui::Context) -> Vec<(String, Restriction)> {
        let mut out = Vec::new();
        if let Some(id) = self.collection() {
            let name = self
                .albums
                .as_deref()
                .and_then(|albums| albums.iter().find(|a| a.id == id))
                .map_or(id.clone(), |a| a.name.clone());
            let text =
                Message::new("gui-library-scope-album", "Album: { $name }").with("name", name);
            out.push((crate::i18n::text(ctx, text), Restriction::Album));
        }
        if let Some(key) = self.folder() {
            // Its node and its last levels (`cloudy › Japon › DCIM`),
            // never a node's key.
            let unnamed = crate::i18n::text(
                ctx,
                Message::new("gui-library-node-unnamed", "Unnamed node"),
            );
            let path = self.folder_places.chip(&key, &unnamed).join(" › ");
            let text =
                Message::new("gui-library-scope-folder", "Folder: { $path }").with("path", path);
            out.push((crate::i18n::text(ctx, text), Restriction::Folder));
        }
        if let Some(id) = self.import_session() {
            let line = self
                .imports
                .iter()
                .find(|s| s.id == id)
                .map_or(id.clone(), ImportSession::line);
            let text =
                Message::new("gui-library-scope-import", "Import: { $line }").with("line", line);
            out.push((crate::i18n::text(ctx, text), Restriction::Import));
        }
        if let Some(only) = &self.view.only {
            let text = Message::new("gui-library-scope-set", "{ $count } photos shown alone")
                .with("count", only.len());
            out.push((crate::i18n::text(ctx, text), Restriction::Set));
        }
        out
    }

    /// Lifts one restriction.
    pub fn lift(&mut self, restriction: Restriction) {
        match restriction {
            Restriction::Album => self.set_collection(None),
            Restriction::Folder => self.set_folder(None),
            Restriction::Import => self.show_import(None, false),
            Restriction::Set => self.clear_shown_set(),
        }
    }

    /// Under the search: what limits the photos shown, each removable,
    /// and "All photos" while anything limits them.
    fn restrictions_line(&mut self, ui: &mut Ui) {
        let restrictions = self.restrictions(ui.ctx());
        if restrictions.is_empty() && self.view.filter.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| self.restriction_chips(ui, restrictions));
    }

    /// `restrictions`, each removable, then "All photos", in the line
    /// `ui` lays out.
    fn restriction_chips(&mut self, ui: &mut Ui, restrictions: Vec<(String, Restriction)>) {
        let all = crate::i18n::text(
            ui.ctx(),
            Message::new("gui-library-all-photos", "All photos"),
        );
        let mut lift = None;
        for (text, restriction) in restrictions {
            if helios_ui::restriction(ui, &text) {
                lift = Some(restriction);
            }
        }
        let all_asked = helios_ui::action(ui, helios_ui::Action::Secondary, &all).clicked();
        if all_asked {
            self.show_all();
        } else if let Some(r) = lift {
            self.lift(r);
        }
    }

    /// While the grid or the filmstrip has the focus, the Edit commands
    /// copy its images and paste into the library
    /// (`crate::clipboard::images`).
    fn bind_clipboard(&self, ctx: &egui::Context, area: egui::Rect) {
        if let Some(app) = &self.app
            && let Some(id) = crate::clipboard::focused_within(ctx, area)
        {
            crate::clipboard::images::focus(app, id);
        }
    }

    /// An empty library's way in, whether or not the workspace has an
    /// import source: "Import photos…" asks for a card or a folder.
    fn import_button(&mut self, ui: &mut Ui) {
        let label = crate::i18n::text(
            ui.ctx(),
            Message::new("gui-library-import-photos", "Import photos…"),
        );
        if helios_ui::action(ui, Action::Secondary, &label).clicked() {
            self.import_asked = true;
        }
    }

    /// The Results as a list (egui-pop's list view): a row per photo,
    /// its name, its stars and its flag; the selection is the gallery's,
    /// as in the grid; Enter or a double click opens a photo, a drag
    /// from a row carries photos out ([`details::row_gestures`]).
    fn results_list(&mut self, ui: &mut Ui, label: &str) -> (egui::Response, Vec<Signal<String>>) {
        use egui_pop::views::list::{ListView, Signal as ListSignal};
        let selection = self.view.state.selection();
        let (keys, cursor) = (selection.keys().to_vec(), selection.cursor().cloned());
        self.view.list.set_selection(keys, cursor);
        let mut rows = details::ListedRows {
            entries: &self.entries,
            order: &self.view.order,
        };
        let mut list = ListView::new("list")
            .label(label)
            .mode(egui_pop::views::Mode::Multiple);
        if let Some(app) = &self.app {
            list = list.app(app);
        }
        let out = list.show(ui, &mut self.view.list, &mut rows);
        let mut signals = Vec::new();
        for s in out.signals {
            match s {
                ListSignal::Select { keys, cursor } => {
                    self.view.state.set_selection(keys.clone(), cursor.clone());
                    signals.push(Signal::Select { keys, cursor });
                }
                ListSignal::Vetoed { step, reason } => {
                    signals.push(Signal::Vetoed { step, reason });
                }
                // egui-pop's list says more since its signals became
                // non-exhaustive; the library reads these two.
                _ => {}
            }
        }
        let selection = self.view.state.selection();
        let ctx = ui.ctx().clone();
        let row_at = |p: egui::Pos2| {
            let keys = self.view.order.iter().map(|&i| self.entries[i].id.clone());
            details::list_row_at(&ctx, "list", keys, p)
        };
        signals.extend(details::row_gestures(ui, &out.response, &row_at, selection));
        (out.response, signals)
    }

    /// The photo views' context menu (the Results grid, the filmstrip),
    /// on a secondary click anywhere over `area` (a cell takes the click,
    /// the view only its focus): what acts on the images, the selection
    /// else what the library shows. In Compare, "Add to comparison"
    /// first: the selected photos join the photos compared.
    fn photo_menu(&self, ui: &Ui, area: egui::Rect) {
        use crate::dialogs::MenuItem;
        if !(ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.secondary_clicked())) {
            return;
        }
        let ctx = ui.ctx();
        let at = ui
            .input(|i| i.pointer.interact_pos())
            .unwrap_or(area.center());
        let mut items = Vec::new();
        if self.comparing() {
            items.push(
                MenuItem::command(crate::comparison::ADD_COMMAND)
                    .labeled(crate::i18n::text(
                        ctx,
                        Message::new("gui-library-compare-add", "Add to comparison"),
                    ))
                    .enabled(!self.view.state.selection().is_empty()),
            );
            items.push(MenuItem::Separator);
        }
        if let Some(photo) = self.cursor() {
            items.push(MenuItem::Submenu {
                label: crate::i18n::text(ctx, Message::new("gui-show-in", "Show in")),
                items: self.show_in_items(ctx, &photo),
            });
            items.push(MenuItem::Separator);
        }
        items.extend(vec![
            crate::dialogs::MenuItem::command("library.export"),
            crate::dialogs::MenuItem::command("library.copyFiles"),
            crate::dialogs::MenuItem::command("library.fitCameraLook").labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-fit-camera-look", "Fit Camera Look"),
            )),
            crate::dialogs::MenuItem::command(RUN_WORKSHOP_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-run-workshop", "Run Workshop…"),
            )),
            crate::dialogs::MenuItem::command(SAVE_METADATA_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-save-metadata", "Save Metadata to Files"),
            )),
            crate::dialogs::MenuItem::command(RENAME_FILES_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-rename-files", "Rename…"),
            )),
            crate::dialogs::MenuItem::command(MOVE_TO_FOLDER_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-move-to-folder", "Move to Folder…"),
            )),
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(ROTATE_LEFT_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-rotate-left", "Rotate Left"),
            )),
            crate::dialogs::MenuItem::command(ROTATE_RIGHT_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-rotate-right", "Rotate Right"),
            )),
            crate::dialogs::MenuItem::command(RESET_ROTATION_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-rotate-reset", "Reset Rotation"),
            )),
            crate::dialogs::MenuItem::Separator,
        ]);
        items.extend(self.select_and_marks_items(ctx));
        items.extend(vec![
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(DUPLICATE_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-duplicate", "Duplicate"),
            )),
            crate::dialogs::MenuItem::command(DUPLICATE_ORIGINAL_COMMAND).labeled(
                crate::i18n::text(
                    ctx,
                    Message::new("gui-library-duplicate-original", "Duplicate Original"),
                ),
            ),
            crate::dialogs::MenuItem::command(REMOVE_VERSION_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-remove-version", "Remove Version…"),
            )),
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(GROUP_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-stack-group", "Group into Stack"),
            )),
            crate::dialogs::MenuItem::command(UNGROUP_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-stack-ungroup", "Unstack"),
            )),
            crate::dialogs::MenuItem::command(STACK_TOP_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-stack-top", "Move to Top of Stack"),
            )),
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(PAIR_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-pair-files", "Pair RAW+JPEG Files"),
            )),
            crate::dialogs::MenuItem::command(UNPAIR_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-unpair-files", "Unpair Files"),
            )),
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(REGENERATE_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-regenerate-thumbnails", "Regenerate Thumbnails"),
            )),
            crate::dialogs::MenuItem::Separator,
            crate::dialogs::MenuItem::command(REMOVE_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-remove", "Remove from Library"),
            )),
            crate::dialogs::MenuItem::command(TRASH_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-trash", "Move to Trash…"),
            )),
            crate::dialogs::MenuItem::command(DELETE_REJECTED_COMMAND).labeled(crate::i18n::text(
                ctx,
                Message::new("gui-library-delete-rejected", "Delete Rejected…"),
            )),
        ]);
        crate::dialogs::request(ctx, crate::dialogs::Request::menu(ctx, at, items));
    }

    /// The photo menu's Select ▸ submenu (Select None, Invert Selection,
    /// Select Similar ▸) and the marks entries, as the Edit menu has them:
    /// greyed when they cannot act (nothing selected, nothing shown,
    /// nothing copied, no photo under the cursor).
    fn select_and_marks_items(&self, ctx: &egui::Context) -> Vec<crate::dialogs::MenuItem> {
        use crate::dialogs::MenuItem;
        let entry = |(label, command, args): MenuEntry, on: bool| {
            MenuItem::run(command, args)
                .labeled(crate::i18n::text(ctx, label))
                .enabled(on)
        };
        let selected = !self.view.state.selection().is_empty();
        let shown = !self.view.order.is_empty();
        let [none, invert] = select_entries();
        let similar = similar_entries()
            .into_iter()
            .map(|e| entry(e, selected))
            .collect();
        let [copy, paste, replace] = marks_entries();
        let copied = self.copied_marks().is_some();
        vec![
            MenuItem::Submenu {
                label: crate::i18n::text(ctx, Message::new("gui-library-select", "Select")),
                items: vec![
                    entry(none, selected),
                    entry(invert, shown),
                    MenuItem::Submenu {
                        label: crate::i18n::text(
                            ctx,
                            Message::new("gui-library-select-similar", "Select Similar"),
                        ),
                        items: similar,
                    },
                ],
            },
            entry(copy, self.cursor().is_some() || selected),
            entry(paste, copied && selected),
            entry(replace, copied && selected),
        ]
    }

    /// The Filmstrip panel: one row, the grid's selection.
    pub fn filmstrip(&mut self, ui: &mut Ui) {
        self.strip_ui(ui, "helios.library.strip", None);
    }

    /// The gallery `id` in one row (a Library view laid out as a
    /// filmstrip, the culling strip), named `label` for screen readers:
    /// the strip's response, once there are photos.
    pub fn strip_as(&mut self, ui: &mut Ui, id: &str, label: &str) -> Option<egui::Response> {
        let input = ui
            .ctx()
            .input(|i| !i.events.is_empty() || i.pointer.any_down());
        if input {
            self.focused = id.to_string();
        }
        self.note_gesture(ui, WriteSource::Gallery);
        self.activate(id);
        let out = self.strip_ui(ui, &format!("helios.library.strip.{id}"), Some(label));
        self.activate_focused();
        out
    }

    /// One row of the gallery in force, its rectangle named `name`.
    fn strip_ui(&mut self, ui: &mut Ui, name: &str, label: Option<&str>) -> Option<egui::Response> {
        self.receive(ui.ctx());
        if self.entries.is_empty() {
            ui.horizontal_wrapped(|ui| {
                self.import_button(ui);
                ui.muted(crate::i18n::text(
                    ui.ctx(),
                    Message::new("gui-library-none", "No images"),
                ));
            });
            return None;
        }
        let keymap = grid_keys();
        let height = ui.available_height().clamp(64.0, 200.0);
        let words = PresenceWords::of(ui.ctx());
        let out = {
            let items = Items {
                entries: &self.entries,
                order: &self.view.order,
                stacks: self.view.filter.is_empty(),
                revision: self.revision,
                words: &words,
                backups: (self.backup_badges == Shown::Yes).then_some(&self.backups),
                quick: &self.quick_set,
                heads: &self.head_counts,
                volumes: &self.volumes,
                no_pictures: &self.no_pictures,
                operations: &self.operations,
                now: std::time::Instant::now(),
            };
            let thumbs = Thumbs {
                textures: &self.textures,
                pass: Pass::of(ui.ctx()),
                in_view: None,
                changed: None,
            };
            let mut strip = ThumbGrid::filmstrip("strip")
                .keymap(keymap)
                .height(height)
                .drag_out(true);
            if let Some(app) = &self.app {
                strip = strip.app(app);
            }
            if let Some(label) = label {
                strip = strip.label(label);
            }
            strip.show(ui, &mut self.view.state, &items, &thumbs)
        };
        self.after_pass(ui.ctx());
        carry_out(ui.ctx(), &out.signals, self.shown_quick(), &self.textures);
        crate::name_rect(ui.ctx(), name, out.response.rect);
        self.presence_hover(ui, "strip");
        self.photo_menu(ui, out.response.rect);
        self.bind_clipboard(ui.ctx(), out.response.rect);
        self.handle(out.signals);
        Some(out.response)
    }

    /// The Compare panel: the comparison's photos side by side (the
    /// selection's two to four when it has none chosen), each drawn from
    /// its edit, zoom and pan synchronised (a toggle), one active and
    /// outlined, its marks at hand, one marked best; keeping the best
    /// picks it and rejects the others.
    ///
    /// The comparison is the focus's ([`Comparison`]); with photos chosen
    /// (the Compare place), the culling keys mark its active photo and a
    /// click in the filmstrip on one of them makes it active, as in
    /// Lightroom's Survey view. It never writes the gallery's selection
    /// or cursor: the filmstrip keeps its place.
    pub fn compare_ui(&mut self, ui: &mut Ui, cmp: &mut Comparison, instance: Option<&str>) {
        self.receive(ui.ctx());
        // Only the main Compare's active photo is a write's target.
        if instance.is_none() {
            self.note_gesture(ui, WriteSource::Compare);
        }
        // Another Compare (`helios.compare#<n>`) shows its own photos
        // alone: never the selection, never the Compare place.
        let surface = instance.unwrap_or(crate::display_surfaces::COMPARE);
        let comparing = instance.is_none() && self.comparing();
        let selection = if instance.is_none() {
            self.selection()
        } else {
            Vec::new()
        };
        let keys: Vec<String> = cmp
            .shown(&selection)
            .into_iter()
            .filter(|k| self.index.contains_key(k))
            .collect();
        let chosen = !cmp.photos().is_empty();
        // A photo of the comparison selected elsewhere (a click in the
        // filmstrip) becomes active, once, when the selection changes:
        // the active photo is the comparison's own.
        if chosen
            && cmp.selection_changed(&selection)
            && let [one] = selection.as_slice()
            && let Some(i) = keys.iter().position(|k| k == one)
        {
            cmp.set_active(i);
        }
        self.feed_in_view(keys.clone(), false);
        let ctx = ui.ctx().clone();
        let sync = crate::i18n::text(&ctx, Message::new("gui-library-sync", "Sync zoom and pan"));
        let keep_text = crate::i18n::text(
            &ctx,
            Message::new(
                "gui-library-keep-best",
                "Keep the best: pick it, reject the others",
            ),
        );
        let best = cmp.best().map(String::from).filter(|b| keys.contains(b));
        let mut keep = false;
        ui.horizontal_wrapped(|ui| {
            if comparing {
                back_to_grid_action(ui);
                ui.divider();
            }
            if self.surfaces.target.as_deref() == Some(surface) {
                target_mark(ui);
                ui.divider();
            }
            let mut synced = cmp.synced;
            if widgets::checkbox(ui, &mut synced, sync.as_str()).changed() {
                cmp.set_synced(synced);
            }
            keep = ui
                .add_enabled_ui(best.is_some(), |ui| {
                    helios_ui::action(ui, Action::Secondary, &keep_text)
                })
                .inner
                .clicked();
            ui.divider();
            // The active photo, chosen by its name (or the arrow keys).
            for (i, k) in keys.iter().enumerate() {
                let name = self.at(k).map_or(k.as_str(), |i| &self.entries[i].name);
                if widgets::selectable_label(ui, i == cmp.active_index(keys.len()), name).clicked()
                {
                    cmp.set_active(i);
                }
            }
        });
        self.active_marks(ui, cmp.active(&keys).cloned());
        let panes: Vec<Pane<String>> = keys
            .iter()
            .filter_map(|k| {
                let i = self.at(k)?;
                Some(Pane::new(k.clone(), self.entries[i].name.clone()))
            })
            .collect();
        // Each raw drawn from its head version, rendered at about the
        // size of a pane.
        if !keys.is_empty() {
            let pane = ui.available_size() * ui.ctx().pixels_per_point();
            let side = pane.x / keys.len() as f32;
            self.ask_heads(&keys, side.max(pane.y).ceil() as u32);
        }
        self.ask_compare_large(ui, surface, &keys);
        let out = {
            let thumbs = CompareThumbs {
                heads: &self.heads.renders,
                large_textures: &self.large_textures,
                thumbs: Thumbs {
                    textures: &self.textures,
                    pass: Pass::of(ui.ctx()),
                    in_view: None,
                    changed: None,
                },
            };
            CompareView::new(instance.unwrap_or(COMPARE_SURFACE))
                .synced(cmp.synced)
                .best(best.clone())
                .active(cmp.active(&keys).cloned())
                .max_panes(crate::comparison::MAX_PANES)
                .removable(true)
                .carry("photos", DraggedPhotos::of, |p: &DraggedPhotos| {
                    (!p.0.is_empty()).then(|| p.0.clone())
                })
                .show(ui, &mut cmp.view, &panes, &thumbs)
        };
        let active = cmp.active_index(keys.len());
        for (k, area) in keys.iter().zip(&out.panes) {
            if let Some(no) = self.no_pictures.get(k) {
                crate::no_picture::symbol(ui, *area, no);
            } else {
                let shown = self.compare_shown(k);
                crate::renditions::loader(ui, *area, k, shown, &format!("compare.loader.{k}"));
            }
        }
        if instance.is_none() {
            crate::name_rect(ui.ctx(), "helios.library.compare", out.response.rect);
            if let Some(area) = out.panes.get(active) {
                crate::name_rect(ui.ctx(), "helios.library.compare.active", *area);
            }
        }
        self.after_pass(ui.ctx());
        if let Some(k) = out.best {
            cmp.set_best(Some(k));
        }
        if keep && let Some(best) = best {
            self.keep_best(&best, &keys);
        }
        let mut active = active;
        for intent in out.intents {
            if let Some(i) = Self::compare_intent(ui.ctx(), cmp, &keys, chosen, instance, intent) {
                active = i;
            }
        }
        // The marks follow the active photo of the main comparison, when
        // chosen; the gallery's selection and cursor stay as they were.
        if instance.is_none() {
            self.compare_active = keys.get(active).filter(|_| chosen).cloned();
        }
    }

    /// What the Compare surface asked of the list: the active photo
    /// changed here (its new place), the list edited through the
    /// `compare.*` commands so the Compare place, and the workspace,
    /// keep it. A comparison of the selection becomes one of its own.
    /// Another Compare's (`instance`) are sent to it (`surface`).
    fn compare_intent(
        ctx: &egui::Context,
        cmp: &mut Comparison,
        keys: &[String],
        chosen: bool,
        instance: Option<&str>,
        intent: Intent<String>,
    ) -> Option<usize> {
        use crate::comparison as c;
        let run = |id: &str, mut args: Value| {
            // Named always: a command without one goes to the active
            // Compare, which may be another.
            args["surface"] = json!(instance.unwrap_or(crate::display_surfaces::COMPARE));
            crate::dialogs::request(
                ctx,
                crate::dialogs::Request::Run(id.into(), args, helios_shell::commands::Origin::User),
            );
        };
        let mut list = keys.to_vec();
        match intent {
            Intent::Active { key } => {
                let i = keys.iter().position(|k| *k == key)?;
                cmp.set_active(i);
                return Some(i);
            }
            Intent::Remove { key } if chosen => {
                run(c::REMOVE_COMMAND, json!({ "images": [key] }));
                return None;
            }
            Intent::Add { keys: added, at } if chosen => {
                run(c::ADD_COMMAND, json!({ "images": added, "at": at }));
                return None;
            }
            Intent::Move { key, to } if chosen => {
                if let Some(list) = cmp.with_moved(&key, to) {
                    run(c::SET_COMMAND, json!({ "images": list }));
                }
                return None;
            }
            Intent::Remove { key } => list.retain(|k| *k != key),
            Intent::Add { keys: added, at } => {
                let mut at = at.min(list.len());
                for k in added {
                    if !list.contains(&k) {
                        list.insert(at, k);
                        at += 1;
                    }
                }
            }
            Intent::Move { key, to } => {
                let from = list.iter().position(|k| *k == key)?;
                let k = list.remove(from);
                list.insert(to.min(list.len()), k);
            }
            _ => return None,
        }
        if list.is_empty() {
            return None;
        }
        list.truncate(c::MAX_PANES);
        run(c::SET_COMMAND, json!({ "images": list }));
        None
    }

    /// The active photo's marks in the Compare panel: its name, stars,
    /// colour labels and flag, each changed on it alone.
    fn active_marks(&mut self, ui: &mut Ui, active: Option<String>) {
        let Some(entry) = active
            .and_then(|k| self.at(&k))
            .map(|i| self.entries[i].clone())
        else {
            return;
        };
        let marks = entry.marks();
        let keys = vec![entry.id.clone()];
        let rating = crate::i18n::text(
            ui.ctx(),
            Message::new("gui-compare-rating", "Active photo's rating"),
        );
        let mut asked = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.text_role(TextRole::Section, &entry.name);
            if let Some(rating) = RatingStars::new(marks.rating)
                .label(rating)
                .show(ui)
                .changed
            {
                asked.push(Mark::Rate {
                    keys: keys.clone(),
                    rating,
                });
            }
            let side = egui_pop::core::theme::Tokens::of(ui.ctx())
                .size
                .control_height;
            let labels = self.color_labels(ui.ctx(), marks.labels, side).show(ui);
            if let Some(labels) = labels.changed {
                for label in ColorLabel::ALL {
                    if labels.has(label) != marks.labels.has(label) {
                        asked.push(Mark::Label {
                            keys: keys.clone(),
                            label,
                            on: labels.has(label),
                        });
                    }
                }
            }
            let flags = self.flag_toggle(ui.ctx(), marks.flag, side).show(ui);
            if let Some(flag) = flags.changed {
                asked.push(Mark::Flag {
                    keys: keys.clone(),
                    flag,
                });
            }
        });
        for m in asked {
            if let Err(e) = self.mark(m) {
                self.notes.push(e);
            }
        }
    }

    /// The rendition a Compare pane draws of image `id` (`CompareThumbs`):
    /// its head version's render, its large thumbnail, its thumbnail, or
    /// nothing yet.
    fn compare_shown(&self, id: &str) -> Option<helios_node_core::photo_access::Rendition> {
        use helios_node_core::photo_access::Rendition;
        if self.heads.renders.contains_key(id) {
            Some(Rendition::Original)
        } else if self.large_textures.contains_key(id) {
            Some(Rendition::Thumb1024)
        } else {
            self.has_thumbnail(id).then_some(Rendition::Thumb256)
        }
    }

    /// Compare's first paint: the cache's large entry of each image shown
    /// with no render of its head version yet, asked once. The large
    /// entries no Compare shows any more (in any window: they share this
    /// Library), none the viewer waits for, or rendered, are freed.
    /// Each Compare keeping its own photos' entries alone, two of them
    /// (two windows, or `helios.compare#<n>`), or Compare and the viewer,
    /// would free each other's entry and ask it again, in a loop.
    fn ask_compare_large(&mut self, ui: &Ui, surface: &str, keys: &[String]) {
        let ctx = ui.ctx();
        let window = ctx.viewport_id();
        self.large_drawn.insert(
            (window, surface.to_string()),
            LargeDrawn {
                pass: ctx.cumulative_pass_nr(),
                keys: keys.to_vec(),
            },
        );
        // A Compare not drawn at its window's last pass (closed, hidden,
        // or its window gone) shows nothing any more.
        self.large_drawn.retain(|(window, _), drawn| {
            let now = ctx.cumulative_pass_nr_for(*window);
            drawn.pass <= now && now <= drawn.pass + 1
        });
        let drawn = &self.large_drawn;
        let awaited = &self.large_awaited;
        let renders = &self.heads.renders;
        self.large_textures.retain(|k, _| {
            !renders.contains_key(k)
                && (awaited.contains(k) || drawn.values().any(|d| d.keys.contains(k)))
        });
        let Some(on_large) = &self.on_large else {
            return;
        };
        for k in keys {
            if !renders.contains_key(k)
                && !self.large_textures.contains_key(k)
                && self.large_asked.insert(k.clone())
            {
                on_large(k);
            }
        }
    }

    /// Keeps the best of `among`: picks it and rejects the others.
    pub fn keep_best(&mut self, best: &str, among: &[String]) {
        let others: Vec<String> = among.iter().filter(|k| *k != best).cloned().collect();
        let mut marks = vec![Mark::Flag {
            keys: vec![best.to_string()],
            flag: Flag::Pick,
        }];
        if !others.is_empty() {
            marks.push(Mark::Flag {
                keys: others,
                flag: Flag::Reject,
            });
        }
        for m in marks {
            if let Err(e) = self.mark(m) {
                self.notes.push(e);
            }
        }
    }
}

/// What a click on a colour label's button does, and the command its
/// keys are bound to.
fn label_tip(label: ColorLabel) -> (Message, &'static str) {
    match label {
        ColorLabel::Red => (
            Message::new("gui-library-label-red-tip", "Red label"),
            "vault.label.red",
        ),
        ColorLabel::Yellow => (
            Message::new("gui-library-label-yellow-tip", "Yellow label"),
            "vault.label.yellow",
        ),
        ColorLabel::Green => (
            Message::new("gui-library-label-green-tip", "Green label"),
            "vault.label.green",
        ),
        ColorLabel::Blue => (
            Message::new("gui-library-label-blue-tip", "Blue label"),
            "vault.label.blue",
        ),
        ColorLabel::Purple => (
            Message::new("gui-library-label-purple-tip", "Purple label"),
            "vault.label.purple",
        ),
    }
}

/// `what`, with `keys` after it in brackets when there are any: "Red
/// label (6)".
fn with_keys(ctx: &egui::Context, what: String, keys: &[String]) -> String {
    if keys.is_empty() {
        return what;
    }
    crate::i18n::text(
        ctx,
        Message::new("gui-library-mark-keys", "{ $what } ({ $keys })")
            .with("what", what)
            .with("keys", keys.join(", ")),
    )
}

/// What a unit test reads of the writes a Library made alone asked.
#[cfg(test)]
impl Library {
    /// The asks `pick` takes out of those not heard, in order; the
    /// others stay.
    fn asked<T>(&mut self, pick: impl Fn(&crate::library_write::WriteAsk) -> Option<T>) -> Vec<T> {
        let mut taken = Vec::new();
        self.unheard.retain(|w| match pick(w) {
            Some(t) => {
                taken.push(t);
                false
            }
            None => true,
        });
        taken
    }

    pub(crate) fn asked_removals(&mut self) -> Vec<(Vec<String>, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Remove(i, b) => Some((i.clone(), b.clone())),
            _ => None,
        })
    }

    pub(crate) fn asked_rotations(&mut self) -> Vec<(Vec<String>, Turn, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Rotate(i, t, b) => Some((i.clone(), *t, b.clone())),
            _ => None,
        })
    }

    pub(crate) fn asked_duplicates(
        &mut self,
    ) -> Vec<(Vec<String>, helios_vault::versions::DuplicateFrom)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Duplicate(i, f) => Some((i.clone(), *f)),
            _ => None,
        })
    }

    pub(crate) fn asked_metadata_saves(&mut self) -> Vec<Vec<String>> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::SaveMetadata(i) => Some(i.clone()),
            _ => None,
        })
    }

    pub(crate) fn asked_trash_asks(&mut self) -> Vec<TrashAsk> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Trash(t) => Some(t.clone()),
            _ => None,
        })
    }

    pub(crate) fn asked_meta(&mut self) -> Vec<MetaEdit> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Meta(edit, _) => Some(edit.clone()),
            _ => None,
        })
    }

    pub(crate) fn asked_stack_asks(&mut self) -> Vec<(StackAsk, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Stack(a, b) => Some((a.clone(), b.clone())),
            _ => None,
        })
    }

    pub(crate) fn asked_keyword_asks(&mut self) -> Vec<(KeywordAsk, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Keyword(a, b) => Some((a.clone(), b.clone())),
            _ => None,
        })
    }

    pub(crate) fn asked_pair_asks(&mut self) -> Vec<(PairAsk, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Pair(a, b) => Some((a.clone(), b.clone())),
            _ => None,
        })
    }

    pub(crate) fn asked_version_asks(&mut self) -> Vec<(VersionAsk, Batch)> {
        use crate::library_write::WriteAsk as W;
        self.asked(|w| match w {
            W::Version(a, b) => Some((a.clone(), b.clone())),
            _ => None,
        })
    }
}

/// The way out of Compare, as its view and the gallery bar name it.
fn back_to_grid(ctx: &egui::Context) -> String {
    crate::i18n::text(
        ctx,
        Message::new("gui-library-compare-leave", "Back to grid"),
    )
}

/// The Compare view's way back to the grid (Escape, C): leaves Compare.
fn back_to_grid_action(ui: &mut Ui) {
    let label = back_to_grid(ui.ctx());
    let tip = crate::i18n::text(
        ui.ctx(),
        Message::new(
            "gui-library-compare-leave-tip",
            "Leave Compare, back to the grid (C or Escape)",
        ),
    );
    if helios_ui::action(ui, Action::Secondary, &label)
        .tip(tip)
        .clicked()
    {
        crate::dialogs::request(
            ui.ctx(),
            crate::dialogs::Request::Run(
                crate::comparison::LEAVE_COMMAND.into(),
                Value::Null,
                helios_shell::commands::Origin::User,
            ),
        );
    }
}

/// The small mark a display surface wears while a double click reaches
/// it ([`crate::display_surfaces`]).
pub fn target_mark(ui: &mut Ui) {
    let text = crate::i18n::text(
        ui.ctx(),
        Message::new("gui-surface-target", "◎ Double-click target"),
    );
    let tip = crate::i18n::text(
        ui.ctx(),
        Message::new(
            "gui-surface-target-tip",
            "A double click in a gallery shows the photo here (Settings: Double click shows the photo in)",
        ),
    );
    ui.meta(text).tip(tip);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_pop::views::library::filter::Candidate;

    /// Values with a space, a quote, a parenthesis or doubled spaces.
    const AWKWARD: [&str; 5] = [
        "Z 8",
        "Z 8  II",
        "say \"hi\"",
        "24-70 (II)",
        "C:\\Photos\\2024 trip\\",
    ];

    /// The one condition a filter's text adds after `label:red`.
    fn added(filter: &Filter) -> helios_vault::rules::Condition {
        use helios_vault::rules::Rule;
        let Some(Rule::Group { rules, .. }) = query_of(filter).rules else {
            panic!("no rules for {filter:?}");
        };
        let mut others = rules.into_iter().filter_map(|r| match r {
            Rule::Condition(c) if c.field.name != "label" => Some(c),
            _ => None,
        });
        let c = others.next().unwrap_or_else(|| panic!("{filter:?}"));
        assert!(others.next().is_none(), "{filter:?}");
        c
    }

    /// Every facet taking any text (camera, lens, type), clicked on a
    /// value holding a space or a quote, adds the exact value to the
    /// vault's query, the label already picked kept as its chip.
    #[test]
    fn a_facet_value_with_spaces_or_quotes_reaches_the_vault_whole() {
        let keys = search_keys::SearchKeys::builtin();
        let red = Filter::parse("label:red");
        let open: Vec<_> = keys
            .faceted()
            .filter(|(k, _)| k.values == search_keys::Values::Open)
            .map(|(k, f)| (k.key.clone(), f.to_string()))
            .collect();
        assert_eq!(
            open,
            [
                ("camera".into(), "camera".into()),
                ("lens".into(), "lens".into()),
                ("type".into(), "file_type".to_string())
            ]
        );
        for (key, field) in &open {
            for v in AWKWARD {
                let term = keys.get(key).unwrap().term_of(v);
                let filter = with_facet_term(&red, &term);
                assert_eq!(filter.labels, red.labels, "{term}");
                let c = added(&filter);
                // The vault reads a file type in lower case.
                let want = if key == "type" {
                    v.to_lowercase()
                } else {
                    v.into()
                };
                assert_eq!(
                    (c.field.name, c.value),
                    (field.as_str(), json!(want)),
                    "{term}"
                );
            }
        }
    }

    /// The other terms written for a value (a keyword's path, a folder,
    /// an album, an import, a virtual folder) read back whole, by the
    /// vault and by Helios's own reading of the text.
    #[test]
    fn a_written_term_with_spaces_or_quotes_reads_back_whole() {
        let red = Filter::parse("label:red");
        for v in AWKWARD {
            for (key, field) in [
                ("keyword", "keyword"),
                ("folder", "folder"),
                ("collection", "album"),
                ("import", "import"),
                ("vfolder", "vfolder"),
            ] {
                // A folder on disk is a whole path.
                let v = if key == "folder" {
                    format!("/photos/{v}")
                } else {
                    v.to_string()
                };
                let term = format!("{key}:{}", quoted(&v));
                let filter = with_facet_term(&red, &term);
                let c = added(&filter);
                assert_eq!((c.field.name, c.value), (field, json!(v)), "{term}");
                assert_eq!(explorer::term(&filter.text, &[key]), Some(v));
            }
            let t = helios_terms(&format!("camera:{} lens:{} word", quoted(v), quoted(v)));
            assert_eq!(
                (t.cameras, t.lenses, t.words),
                (
                    vec![v.to_string()],
                    vec![v.to_string()],
                    vec!["word".to_string()]
                )
            );
        }
        // A plain value stays bare, as the facets bar always wrote it.
        assert_eq!(quoted("R5"), "R5");
        assert_eq!(quoted("Z 8"), "\"Z 8\"");
    }

    /// A tooltip names its keys when the command has some, and only then.
    #[test]
    fn a_mark_tip_names_its_keys_when_bound() {
        let ctx = egui::Context::default();
        let (what, command) = label_tip(ColorLabel::Red);
        assert_eq!(command, "vault.label.red");
        let red = crate::i18n::text(&ctx, what);
        assert_eq!(with_keys(&ctx, red.clone(), &["6".into()]), "Red label (6)");
        assert_eq!(
            with_keys(&ctx, red.clone(), &["F1".into(), "6".into()]),
            "Red label (F1, 6)"
        );
        assert_eq!(with_keys(&ctx, red, &[]), "Red label");
    }

    /// An `import:` term's rule tree is a group, so it survives the trip
    /// to the node, which parses the tree and refuses a bare condition
    /// ("the rules must be a group").
    #[test]
    fn an_import_session_s_query_crosses_to_the_node() {
        let filter = Filter {
            text: "import:\"abc\"".into(),
            ..Filter::default()
        };
        let rules = query_of(&filter).rules.expect("an import rule");
        helios_vault::rules::Rule::parse(&rules.to_json())
            .unwrap_or_else(|e| panic!("refused at the node: {e}"));
    }

    /// A picture 3 wide and 2 high turned each way: its corners land
    /// where a quarter turn puts them, and four turns give it back.
    #[test]
    fn a_picture_turns_by_quarters() {
        let px = |n: u8| Color32::from_rgb(n, 0, 0);
        // 1 2 3
        // 4 5 6
        let picture = ColorImage::new([3, 2], (1..=6).map(px).collect());
        let reds = |p: &ColorImage| p.pixels.iter().map(Color32::r).collect::<Vec<_>>();
        let right = turned(picture.clone(), 1);
        assert_eq!(right.size, [2, 3]);
        assert_eq!(reds(&right), [4, 1, 5, 2, 6, 3]);
        let left = turned(picture.clone(), 3);
        assert_eq!(left.size, [2, 3]);
        assert_eq!(reds(&left), [3, 6, 2, 5, 1, 4]);
        assert_eq!(reds(&turned(picture.clone(), 2)), [6, 5, 4, 3, 2, 1]);
        let back = (0..4).fold(picture.clone(), |p, _| turned(p, 1));
        assert_eq!(reds(&back), reds(&picture));
    }

    /// The rule tree a search text makes, as the field hands it whole.
    fn rules_of(text: &str) -> Option<helios_vault::rules::Rule> {
        query_of(&Filter {
            text: text.into(),
            ..Filter::default()
        })
        .rules
    }

    fn parsed(text: &str) -> helios_vault::rules::Rule {
        helios_vault::rules::parse_text(text).unwrap()
    }

    /// The whole search text is read with the vault's grammar: Helios's
    /// keys, egui-pop's chips written before the text, unknown values left
    /// as words; a text the grammar refuses searches its words.
    #[test]
    fn the_search_text_is_read_with_the_vault_s_grammar() {
        let text = "camera:\"Z 8\" lens:L1 TYPE:NEF presence:offline presence:soon sea -(flag:reject OR cull:soft)";
        assert_eq!(rules_of(text), Some(parsed(text)));
        let chips = Filter {
            text: "sea".into(),
            min_rating: Some(3),
            labels: vec![ColorLabel::Red],
            from: Some("2024-06-01".into()),
            ..Filter::default()
        };
        assert_eq!(
            query_of(&chips).rules,
            Some(parsed("rating>=3 label:red from:2024-06-01 sea"))
        );
        assert_eq!(rules_of(""), None, "nothing typed: no rules");
        let refused = query_of(&Filter {
            text: "(label:red sea".into(),
            ..Filter::default()
        });
        assert_eq!(
            (refused.rules, refused.words),
            (None, vec!["(label:red".to_string(), "sea".to_string()])
        );
        assert_eq!(facet_term("camera", "Z 8"), "camera:\"Z 8\"");
        assert_eq!(facet_term("file_type", "nef"), "type:nef");
        assert_eq!(
            rules_of(&facet_term("camera", "Z 8")),
            Some(parsed("camera:\"Z 8\""))
        );
    }

    #[test]
    fn cull_terms_and_badges_follow_the_measures() {
        assert_eq!(
            rules_of("cull:soft cull:Clipped cull:blurry"),
            Some(parsed("cull:soft cull:clipped \"cull:blurry\""))
        );
        assert_eq!(facet_term("cull", "sharp"), "cull:sharp");
        let entry = |id: &str, focus: Option<f64>, white: Option<f64>, black: Option<f64>| {
            let mut e = Entry {
                id: id.into(),
                name: format!("{id}.jpg"),
                ..Entry::default()
            };
            e.show(cull::FOCUS, focus.map(Value::from).as_ref());
            e.show(cull::CLIP_WHITE, white.map(Value::from).as_ref());
            e.show(cull::CLIP_BLACK, black.map(Value::from).as_ref());
            e
        };
        let mut library = Library::default();
        library.set_entries(vec![
            entry("sharp", Some(0.02), Some(0.0), Some(0.0)),
            entry("soft", Some(0.0002), Some(0.0), Some(0.0)),
            entry("blown", Some(0.02), Some(0.06), Some(0.0)),
            entry("crushed", Some(0.02), Some(0.0), Some(0.2)),
            entry("all", Some(0.0001), Some(0.5), Some(0.5)),
            entry("none", None, None, None),
        ]);
        let ctx = egui::Context::default();
        let badges = |id: &str| library.badges_of(&ctx, id);
        assert!(badges("sharp").is_empty());
        assert_eq!(badges("soft"), ["soft focus"]);
        assert_eq!(badges("blown"), ["blown highlights"]);
        assert_eq!(badges("crushed"), ["crushed shadows"]);
        assert_eq!(
            badges("all"),
            ["soft focus", "blown highlights", "crushed shadows"]
        );
        assert!(badges("none").is_empty(), "not measured: no badge");
    }

    #[test]
    fn search_dates_are_capture_days_queried_in_the_vault() {
        use helios_vault::capture::day_start;
        let rules = |r: Vec<helios_vault::rules::Rule>| {
            Some(helios_vault::rules::Rule::group(
                helios_vault::rules::Match::All,
                r,
            ))
        };
        let c = |op: &str, v: serde_json::Value| {
            helios_vault::rules::Rule::condition("captured", op, v).unwrap()
        };
        let (from, after) = (
            day_start("2024-06-01").unwrap(),
            day_start("2024-06-03").unwrap(),
        );
        assert_eq!(
            query_of(&Filter::parse("date:2024-06-01..2024-06-02 rating>=2")).rules,
            rules(vec![
                helios_vault::rules::Rule::condition("rating", ">=", serde_json::json!(2)).unwrap(),
                c("between", serde_json::json!([from, after - 1])),
            ])
        );
        assert_eq!(
            query_of(&Filter::parse("from:2024-06-01")).rules,
            rules(vec![c(">=", serde_json::json!(from))])
        );
        let mut e = Entry {
            modified: Some(1_800_000_000),
            ..Entry::default()
        };
        assert_eq!(e.day, None, "no capture read: no day");
        let late = day_start("2024-06-01").unwrap() as f64 + 23.5 * 3600.0;
        e.show(CAPTURED, Some(&serde_json::json!(late)));
        assert_eq!(e.day.as_deref(), Some("2024-06-01"));
        assert!(
            Filter::parse("date:2024-06-01..2024-06-01").matches(&Candidate {
                name: &e.name,
                marks: e.marks(),
                tags: &e.tags,
                date: e.day.as_deref(),
            })
        );
    }

    #[test]
    fn the_files_in_view_feed_the_map_once_per_change() {
        let feed = helios_library::map_job::Feed::default();
        let mut library = Library::default();
        library.set_files([
            ("a".to_string(), PathBuf::from("/p/a.jpg")),
            ("b".to_string(), PathBuf::from("/p/b.jpg")),
            ("c".to_string(), PathBuf::from("/p/c.jpg")),
        ]);
        library.set_map_feed(feed.clone());
        library.feed_in_view(vec!["a".into(), "b".into()], true);
        let (changes, shown) = feed.shown();
        assert_eq!(
            shown,
            [PathBuf::from("/p/a.jpg"), PathBuf::from("/p/b.jpg")]
        );
        // The same cells again: nothing told.
        library.feed_in_view(vec!["a".into(), "b".into()], true);
        assert_eq!(feed.shown().0, changes);
        // Compare's panes join the grid's; an image with no file is left.
        library.feed_in_view(vec!["c".into(), "gone".into()], false);
        assert_eq!(
            feed.shown().1,
            [
                PathBuf::from("/p/a.jpg"),
                PathBuf::from("/p/b.jpg"),
                PathBuf::from("/p/c.jpg"),
            ]
        );
    }
}

#[cfg(test)]
mod seen_tests {
    use super::seen_text_in;

    #[test]
    fn a_node_last_seen_today_says_its_time_and_before_today_its_day() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-29T17:42:10Z")
            .unwrap()
            .to_utc();
        let ms = u64::try_from(at.timestamp_millis()).unwrap();
        let later = at + chrono::Duration::hours(2);
        assert_eq!(seen_text_in(ms, later, &chrono::Utc), "17:42");
        let tomorrow = at + chrono::Duration::days(1);
        assert_eq!(seen_text_in(ms, tomorrow, &chrono::Utc), "2026-11-29");
    }
}
