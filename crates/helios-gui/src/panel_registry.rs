//! The panel registry: every panel Helios declares, once, with what it is
//! (`docs/design/ergonomics.md`).
//!
//! One [`PanelDecl`] per panel kind says:
//! - its **role** in a topology ([`PanelRole`]: a navigator, a display or
//!   an inspector);
//! - its **multiplicity** ([`Multiplicity`]: one per app, or as many as
//!   asked);
//! - the **topology template** it joins, if any (the Library's panels),
//!   and the **contracts** it provides and consumes, by name;
//! - what it **accepts by drag and drop** ([`DropDecl`]), nested: on its
//!   background or on one of its elements, the most specific winning;
//!   and what it **offers as a drag source** ([`DragDecl`]): the payload
//!   and its ghost ([`GhostKind`]), the drag session painting it;
//! - for a Studio's core, how it **receives an item sent to it**
//!   ([`ReceiveDecl`]): the verb its buttons and menus say, its symbol,
//!   the item kinds it takes and the bus command it runs on one
//!   (`send.to`, [`crate::send_to`]);
//! - its **side** in a topology's home window ([`HomeSide`]);
//! - what egui-pop's workbench needs today: its title, its area and the
//!   areas it may move to, whether it starts open, its kind
//!   ([`PanelKind`]: view, control or mixed), its icon, whether it is a
//!   palette and whether it follows the photo shown.
//!
//! The name `PanelRole` keeps clear of egui-pop's `PanelKind`, which says
//! whether a panel edits the photo, not where it stands in a topology.
//!
//! The contracts are live for the Library's displays: each publishes
//! its `photo-in-view`, and a Library view's link follows one through
//! [`crate::panel_contracts`]. The other consumers, and the drop
//! declarations, still link and take drops as they did (later steps of
//! the design).

use egui_pop::model::panels::{Area, PanelKind};
use helios_core::Message;
use serde_json::{Value, json};

use crate::{display_surfaces, library, workshops};

/// A panel's role in a topology (the Library's table in
/// `docs/design/ergonomics.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelRole {
    /// A way into the photos: it says which (Explore, the Filters, the
    /// filmstrip). It provides a `photo-set`.
    Navigator,
    /// It shows the photos (the grid, Compare, the image). It provides
    /// the `photo-in-view`; the topology's core is one of them.
    Display,
    /// It shows or edits what a display shows (the details, the modules,
    /// the scopes), or serves the whole app (the Log, the Queue).
    Inspector,
}

impl PanelRole {
    /// Its name on the bus and for agents.
    pub fn as_str(self) -> &'static str {
        match self {
            PanelRole::Navigator => "navigator",
            PanelRole::Display => "display",
            PanelRole::Inspector => "inspector",
        }
    }
}

/// How many of a panel the app holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Multiplicity {
    /// One per app: the menu shows it, or brings it forward.
    Single,
    /// As many as asked (egui-pop's instances, `<panel>#<n>`), each with
    /// its own state.
    Multiple,
}

/// Where a panel goes in its topology's home window, beside the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HomeSide {
    /// The centre: a display.
    Centre,
    Left,
    Right,
    Bottom,
}

/// What can be dropped on a panel, or dragged out of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Payload {
    /// Photos of the Library (dragged out of a gallery).
    Photos,
    /// Files from the operating system.
    OsFiles,
    /// A keyword branch of the Library (dragged out of Explore).
    Keyword,
    /// A virtual folder of the Library (dragged out of Explore).
    Folder,
}

/// What a drag carries under the pointer, as a source declares it: egui-pop
/// paints it (`egui_pop::api::bus::drag::Ghost`), and the target it hovers
/// adds its verdict as a symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GhostKind {
    /// Items with a picture: the first one's thumbnail, the edges of a
    /// stack behind it and a count when more go.
    Thumbs,
    /// One object: its icon (a name of egui-pop's icon registry) and its
    /// name.
    Object { icon: &'static str },
}

/// One drag a panel offers: what goes, from which of its elements, and
/// its ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DragDecl {
    pub payload: Payload,
    /// The element it starts on, by kind (`gallery-cell`).
    pub from: &'static str,
    pub ghost: GhostKind,
}

impl DragDecl {
    /// The ghost of a drag of `payload` out of any panel: one declaration
    /// per payload, the same ghost wherever it starts.
    pub fn ghost_of(payload: Payload) -> Option<GhostKind> {
        PANELS
            .iter()
            .flat_map(|p| p.offers)
            .find(|d| d.payload == payload)
            .map(|d| d.ghost)
    }
}

/// The ghost egui-pop paints for a drag of `payload`, as the registry
/// declares it: `thumb` the first item's thumbnail (its texture and size)
/// and `count` how many go for pictures, `name` the object's for one.
pub fn ghost(
    payload: Payload,
    thumb: Option<(egui::TextureId, egui::Vec2)>,
    count: usize,
    name: &str,
) -> egui_pop::api::bus::drag::Ghost {
    use egui_pop::api::bus::drag::Ghost;
    match DragDecl::ghost_of(payload) {
        Some(GhostKind::Thumbs) => Ghost::thumbs(thumb, count),
        Some(GhostKind::Object { icon }) => Ghost::object(icon, name),
        None => Ghost::None,
    }
}

/// The ghost of a keyword branch dragged out of Explore.
pub const KEYWORD_GHOST: GhostKind = GhostKind::Object {
    icon: "phosphor:tag",
};
/// The ghost of a virtual folder dragged out of Explore.
pub const FOLDER_GHOST: GhostKind = GhostKind::Object { icon: "folder" };

/// The photos a gallery offers: its cells (or rows), the selection when
/// the drag starts on it.
const PHOTO_DRAGS: &[DragDecl] = &[DragDecl {
    payload: Payload::Photos,
    from: "gallery-cell",
    ghost: GhostKind::Thumbs,
}];

/// Where in a panel a drop lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropOn {
    /// The panel's background: what no element of it took.
    Background,
    /// One of its elements, by kind (`album-row`): more specific than the
    /// background, so it wins when both accept.
    Element(&'static str),
}

/// One drop a panel accepts: what, where, and the command it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DropDecl {
    pub payload: Payload,
    pub on: DropOn,
    /// The bus command the drop runs.
    pub command: &'static str,
}

/// What may hold a panel. Every panel today lives in a topology's
/// windows (docked, tabbed, floating or detached); other hosts, such as a
/// wizard window's fixed regions, join this list when they come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelHost {
    /// A topology's windows, where the user places it.
    StudioTopology,
}

/// The Library's topology template.
pub const LIBRARY: &str = "library";
/// The Activity's topology template ([`ACTIVITY_TEMPLATE`]).
pub const ACTIVITY: &str = "activity";
/// The Calibration's topology template ([`CALIBRATION_TEMPLATE`]).
pub const CALIBRATION: &str = "calibration";
/// The Darkroom's topology template ([`DARKROOM_TEMPLATE`]).
pub const DARKROOM: &str = "darkroom";

/// The Job detail panel: the selected job's detail and its log, the
/// Activity's inspector.
pub const JOB_PANEL: &str = "helios.job";

/// The Calibration's core: the chart shot shown, its corner handles and
/// the patches' sampling grid.
pub const CHART_SHOT_PANEL: &str = "helios.calibrate.shot";
/// The Calibration's measurements: the dry run's report and each patch's
/// Delta E.
pub const MEASUREMENTS_PANEL: &str = "helios.calibrate.report";
/// The Calibration's profiles: the profile made from the shot, and the
/// saved ones, each with its actions.
pub const PROFILES_PANEL: &str = "helios.calibrate.profiles";

/// One panel a topology template lays out in its home window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplatePanel {
    /// Its panel id: a Helios panel, or one an egui-pop plugin declares
    /// (the Jobs list, `egui_pop.jobs`).
    pub panel: &'static str,
    pub role: PanelRole,
    /// The area of the home window it opens in.
    pub area: Area,
}

/// A topology template as data: its main panels and where each opens in
/// the topology's home window, the first one its core (principle 12:
/// closing the core moves the role to the next one listed). Opening the
/// topology opens each one not shown there yet, once per opening; the
/// user then moves, closes and docks them as anywhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopologyTemplate {
    /// Its id ([`ACTIVITY`]).
    pub id: &'static str,
    /// Its home window's id.
    pub window: &'static str,
    /// Its main panels, the core first.
    pub panels: &'static [TemplatePanel],
}

impl TopologyTemplate {
    /// Its core: the first of its main panels.
    pub fn core(&self) -> &'static str {
        self.panels[0].panel
    }

    /// The role `panel` (an instance is its panel's) has in it, if it is
    /// one of its main panels.
    pub fn role_of(&self, panel: &str) -> Option<PanelRole> {
        let base = panel.split_once('#').map_or(panel, |(base, _)| base);
        self.panels.iter().find(|p| p.panel == base).map(|p| p.role)
    }
}

/// The Activity: every background job in one place. Its navigator, on
/// the start side, is the one jobs list, egui-pop's Jobs panel, fed by
/// Helios's row sources (the node's promises, the connected nodes'
/// jobs); its core, in the centre, the Job detail: the job opened, its
/// detail and log.
pub const ACTIVITY_TEMPLATE: TopologyTemplate = TopologyTemplate {
    id: ACTIVITY,
    window: "activity",
    panels: &[
        TemplatePanel {
            panel: JOB_PANEL,
            role: PanelRole::Inspector,
            area: Area::Center,
        },
        TemplatePanel {
            panel: "egui_pop.jobs",
            role: PanelRole::Navigator,
            area: Area::StartSide,
        },
    ],
};

/// The Calibration: a camera's colour profile made from a chart shot.
/// Its core, in the centre, is the shot with its corner handles; the
/// measurements (the dry run's report, each patch's Delta E) are its
/// inspector on the end side, the profiles (the one made, the saved
/// ones) another on the start side. It has no navigator yet: its shots
/// are files named by their path, until the one item browser lists them.
pub const CALIBRATION_TEMPLATE: TopologyTemplate = TopologyTemplate {
    id: CALIBRATION,
    window: "calibrate",
    panels: &[
        TemplatePanel {
            panel: CHART_SHOT_PANEL,
            role: PanelRole::Display,
            area: Area::Center,
        },
        TemplatePanel {
            panel: MEASUREMENTS_PANEL,
            role: PanelRole::Inspector,
            area: Area::EndSide,
        },
        TemplatePanel {
            panel: PROFILES_PANEL,
            role: PanelRole::Inspector,
            area: Area::StartSide,
        },
    ],
};

/// The Darkroom: one photo's edit. Its core, in the centre, is the
/// image (the viewport, its display); the film strip under it is its
/// navigator, the photos to go through; the Modules with egui-pop's
/// History beside them on the start side and the Parameters on the end
/// side are its inspectors. Its home window is the main window, where
/// the Darkroom place shows it: entering the place lays these panels out
/// once, those not shown anywhere, and leaving it gives the window back
/// to the place under it (the Library).
///
/// The Image and the film strip declare no template: the Image is also
/// the Library's satellite ("Show in Image"), the film strip the
/// Compare place's, so they stay free panels the template uses.
pub const DARKROOM_TEMPLATE: TopologyTemplate = TopologyTemplate {
    id: DARKROOM,
    window: crate::studio_topologies::MAIN_WINDOW,
    panels: &[
        TemplatePanel {
            panel: display_surfaces::IMAGE,
            role: PanelRole::Display,
            area: Area::Center,
        },
        TemplatePanel {
            panel: "helios.filmstrip",
            role: PanelRole::Navigator,
            area: Area::Bottom,
        },
        TemplatePanel {
            panel: "helios.modules",
            role: PanelRole::Inspector,
            area: Area::StartSide,
        },
        TemplatePanel {
            // egui-pop's History panel (`history_view::PANEL_HISTORY`).
            panel: "egui_pop.history",
            role: PanelRole::Inspector,
            area: Area::StartSide,
        },
        TemplatePanel {
            panel: "helios.params",
            role: PanelRole::Inspector,
            area: Area::EndSide,
        },
    ],
};

/// The topology templates laid out as data.
pub const TEMPLATES: &[TopologyTemplate] =
    &[ACTIVITY_TEMPLATE, CALIBRATION_TEMPLATE, DARKROOM_TEMPLATE];

/// The template `id`.
pub fn template(id: &str) -> Option<&'static TopologyTemplate> {
    TEMPLATES.iter().find(|t| t.id == id)
}

/// What an item sent to a Studio is (`send.to`'s `item.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    /// Photos, by id (`ids`).
    Photos,
    /// An import of the import history (`import`: its record's id).
    Import,
    /// A background job (`id`: its promise, or `job`: its journal id).
    Job,
}

impl ItemKind {
    /// Its word in `item.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Photos => "photos",
            ItemKind::Import => "import",
            ItemKind::Job => "job",
        }
    }

    /// The kind `word` names.
    pub fn parse(word: &str) -> Option<ItemKind> {
        [ItemKind::Photos, ItemKind::Import, ItemKind::Job]
            .into_iter()
            .find(|k| k.as_str() == word)
    }
}

/// The receive contract of a Studio's core: what `send.to` does with an
/// item sent to that Studio, and the words its buttons and menus say.
/// The module owning the core declares it, so a target that edits says
/// so ("Edit in…") and one that reveals says "Show in…".
#[derive(Clone, Copy, Debug)]
pub struct ReceiveDecl {
    /// The target `send.to` names: its topology template ([`LIBRARY`],
    /// [`ACTIVITY`]), or, for a display of no template, the target's own
    /// word ([`IMAGE_TARGET`], [`COMPARE_TARGET`]).
    pub target: &'static str,
    /// Its name as a verb's object (the French says it with its
    /// article).
    pub name: fn() -> Message,
    /// Its verb, the name as `$template`; `None`: [`open_in`].
    pub verb: Option<fn() -> Message>,
    /// Its symbol, by name in egui-pop's icon registry.
    pub symbol: &'static str,
    /// The item kinds it takes.
    pub accepts: &'static [ItemKind],
    /// The bus command it runs on an item.
    pub effect: &'static str,
    /// The effect's arguments for an item (`send.to`'s `item`).
    pub args: fn(&Value) -> Value,
    /// The command opening its Studio when none is open (beside the
    /// origin); `None`: its effect opens it.
    pub opens: Option<&'static str>,
}

impl ReceiveDecl {
    /// What its buttons and menu entries say: its verb, else "Open in".
    pub fn label(&self) -> Message {
        self.verb.unwrap_or(open_in)().with("template", (self.name)())
    }

    /// Whether it takes items of `kind`.
    pub fn takes(&self, kind: ItemKind) -> bool {
        self.accepts.contains(&kind)
    }
}

/// The verb of a core declaring none.
pub fn open_in() -> Message {
    Message::new("gui-send-open-in", "Open in { $template }")
}

/// The verb of the cores that reveal: select and scroll to the item.
fn show_in() -> Message {
    Message::new("gui-send-show-in", "Show in { $template }")
}

/// The verb of the cores that collect items.
fn add_to() -> Message {
    Message::new("gui-send-add-to", "Add to { $template }")
}

/// `send.to`'s target word for the Image.
pub const IMAGE_TARGET: &str = "image";
/// `send.to`'s target word for Compare.
pub const COMPARE_TARGET: &str = "compare";

/// An item's own fields, its kind left out: the effect's arguments.
fn item_fields(item: &Value) -> Value {
    let mut args = item.clone();
    if let Some(map) = args.as_object_mut() {
        map.remove("kind");
    }
    args
}

/// The Library's display: the photos or the import's session revealed,
/// selected (`library.show`).
const LIBRARY_RECEIVES: ReceiveDecl = ReceiveDecl {
    target: LIBRARY,
    name: || Message::new("gui-send-library", "Library"),
    verb: Some(show_in),
    symbol: "phosphor:images-square",
    accepts: &[ItemKind::Photos, ItemKind::Import],
    effect: library::SHOW_COMMAND,
    args: item_fields,
    opens: Some(crate::shell::LIBRARY_WINDOW_COMMAND),
};

/// The Activity's Job detail: the job selected (`activity.show`, which
/// opens the Activity when it is not).
const ACTIVITY_RECEIVES: ReceiveDecl = ReceiveDecl {
    target: ACTIVITY,
    name: || Message::new("gui-send-activity", "Activity"),
    verb: Some(show_in),
    symbol: "phosphor:pulse",
    accepts: &[ItemKind::Job],
    effect: crate::activity::COMMAND,
    args: item_fields,
    opens: None,
};

/// The Image: the photo shown full size (`photo.show` on it, which
/// opens it where it can be seen). No verb: "Open in Image".
const IMAGE_RECEIVES: ReceiveDecl = ReceiveDecl {
    target: IMAGE_TARGET,
    name: || Message::new("gui-send-image", "Image"),
    verb: None,
    symbol: "phosphor:image",
    accepts: &[ItemKind::Photos],
    effect: display_surfaces::SHOW_COMMAND,
    args: |item| json!({ "photos": item["ids"], "surface": display_surfaces::IMAGE }),
    opens: None,
};

/// Compare: the photos added to its comparison (`compare.add`, which
/// opens Compare when it is not).
const COMPARE_RECEIVES: ReceiveDecl = ReceiveDecl {
    target: COMPARE_TARGET,
    name: || Message::new("gui-send-compare", "Compare"),
    verb: Some(add_to),
    symbol: "phosphor:square-split-horizontal",
    accepts: &[ItemKind::Photos],
    effect: crate::comparison::ADD_COMMAND,
    args: |item| json!({ "images": item["ids"] }),
    opens: None,
};

/// The cores that receive items, each with its contract, in the order
/// menus list them.
pub fn receivers() -> impl Iterator<Item = (&'static PanelDecl, &'static ReceiveDecl)> {
    PANELS
        .iter()
        .filter_map(|p| p.receive.as_ref().map(|r| (p, r)))
}

/// The core receiving for `target`, with its contract.
pub fn receiver(target: &str) -> Option<(&'static PanelDecl, &'static ReceiveDecl)> {
    receivers().find(|(_, r)| r.target == target)
}

/// The contracts taking items of `kind`, in menu order.
pub fn receiving(kind: ItemKind) -> Vec<&'static ReceiveDecl> {
    receivers()
        .map(|(_, r)| r)
        .filter(|r| r.takes(kind))
        .collect()
}

/// The contract of a set of photos to show: a place and filters.
pub const PHOTO_SET: &str = "photo-set";
/// The contract of the photo in view and the selection.
pub const PHOTO_IN_VIEW: &str = "photo-in-view";

/// One panel kind, as Helios declares it.
#[derive(Clone, Copy, Debug)]
pub struct PanelDecl {
    /// Its panel id (`helios.filters`).
    pub id: &'static str,
    /// Its title, in English (egui-pop translates it).
    pub title: &'static str,
    pub role: PanelRole,
    pub multiplicity: Multiplicity,
    /// The topology template it joins ([`LIBRARY`]); `None`: it belongs to
    /// no topology yet.
    pub template: Option<&'static str>,
    /// The contracts it provides, by name.
    pub provides: &'static [&'static str],
    /// The contracts it consumes, by name.
    pub consumes: &'static [&'static str],
    /// What it accepts by drag and drop.
    pub accepts: &'static [DropDecl],
    /// What it offers as a drag source, and the ghost of each.
    pub offers: &'static [DragDecl],
    /// Its side in a topology's home window.
    pub side: HomeSide,
    /// The workbench area it starts in.
    pub area: Area,
    /// The areas it may be moved to (empty: any).
    pub areas: &'static [Area],
    /// Whether it starts open.
    pub open: bool,
    /// What it does to the photo's edit (`docs/design/panel-kinds.md`):
    /// egui-pop's chrome marks the panels that edit.
    pub kind: PanelKind,
    /// Its icon, by name in egui-pop's icon registry (a Phosphor glyph,
    /// `phosphor:<name>`, where egui-pop's built-in set has none).
    pub icon: &'static str,
    /// It floats over the image as a palette (egui-pop's
    /// `PanelSpec::palette`).
    pub palette: bool,
    /// It follows the photo shown: from the moment another photo is
    /// selected until its new data lands, the workbench shows it as not
    /// current ([`crate::photo_panels`]).
    pub follows_photo: bool,
    /// What may hold it ([`PanelHost`]).
    pub hosts: &'static [PanelHost],
    /// How it receives an item sent to its Studio (`send.to`), for a
    /// core: `None` for the other panels.
    pub receive: Option<ReceiveDecl>,
}

impl PanelDecl {
    /// A single, closed inspector of no topology, on the end side, a view
    /// panel: the fields each entry then changes.
    const fn new(id: &'static str, title: &'static str, icon: &'static str) -> Self {
        PanelDecl {
            id,
            title,
            role: PanelRole::Inspector,
            multiplicity: Multiplicity::Single,
            template: None,
            provides: &[],
            consumes: &[],
            accepts: &[],
            offers: &[],
            side: HomeSide::Right,
            area: Area::EndSide,
            areas: SIDES,
            open: false,
            kind: PanelKind::View,
            icon,
            palette: false,
            follows_photo: false,
            hosts: &[PanelHost::StudioTopology],
            receive: None,
        }
    }
}

const SIDES: &[Area] = &[Area::StartSide, Area::EndSide, Area::Bottom];
const ANYWHERE: &[Area] = &[Area::Center, Area::StartSide, Area::EndSide, Area::Bottom];
const CENTRE: &[Area] = &[Area::Center];

/// The rows of the Library's sources (in Explore) that take photos.
const SOURCE_DROPS: &[DropDecl] = &[
    DropDecl {
        payload: Payload::Photos,
        on: DropOn::Element("album-row"),
        command: library::COLLECTION_ADD_COMMAND,
    },
    DropDecl {
        payload: Payload::Photos,
        on: DropOn::Element("quick-collection-row"),
        command: library::QUICK_ADD_COMMAND,
    },
    DropDecl {
        payload: Payload::Photos,
        on: DropOn::Element("keyword-row"),
        command: library::KEYWORD_ADD_COMMAND,
    },
    DropDecl {
        payload: Payload::Photos,
        on: DropOn::Element("virtual-folder-row"),
        command: helios_library::vfolders::ADD,
    },
];

/// Every panel Helios declares, in the order the workbench gets them.
pub const PANELS: &[PanelDecl] = &[
    // As many as asked: each Darkroom topology draws its own image
    // ([`crate::darkrooms`]).
    PanelDecl {
        role: PanelRole::Display,
        multiplicity: Multiplicity::Multiple,
        provides: &[PHOTO_IN_VIEW],
        // Photos dropped on it: the first shown there
        // ([`display_surfaces::take_photo_drop`]).
        accepts: &[DropDecl {
            payload: Payload::Photos,
            on: DropOn::Background,
            command: display_surfaces::SHOW_COMMAND,
        }],
        side: HomeSide::Centre,
        area: Area::Center,
        areas: CENTRE,
        open: true,
        kind: PanelKind::Mixed,
        receive: Some(IMAGE_RECEIVES),
        ..PanelDecl::new(display_surfaces::IMAGE, "Image", "phosphor:image")
    },
    PanelDecl {
        role: PanelRole::Display,
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Centre,
        area: Area::Center,
        areas: CENTRE,
        open: true,
        kind: PanelKind::Control,
        ..PanelDecl::new("helios.graph", "Graph", "phosphor:graph")
    },
    // The Library's Results: the grid, the topology's core.
    PanelDecl {
        role: PanelRole::Display,
        multiplicity: Multiplicity::Multiple,
        template: Some(LIBRARY),
        provides: &[PHOTO_IN_VIEW],
        consumes: &[PHOTO_SET],
        accepts: &[DropDecl {
            payload: Payload::Photos,
            on: DropOn::Background,
            command: library::QUICK_ADD_COMMAND,
        }],
        offers: PHOTO_DRAGS,
        side: HomeSide::Centre,
        area: Area::StartSide,
        areas: ANYWHERE,
        open: true,
        receive: Some(LIBRARY_RECEIVES),
        ..PanelDecl::new(library::RESULTS_PANEL, "Library", "phosphor:images-square")
    },
    // Anywhere, as its Results: docked above them in the middle, it
    // draws itself as a bar. It only filters: no source rows to drop on.
    // As many as asked: each Library view drawing its photos alone has
    // one of its own ([`crate::library_views::companions`]).
    PanelDecl {
        role: PanelRole::Navigator,
        multiplicity: Multiplicity::Multiple,
        template: Some(LIBRARY),
        provides: &[PHOTO_SET],
        side: HomeSide::Left,
        area: Area::StartSide,
        areas: ANYWHERE,
        open: true,
        ..PanelDecl::new(library::FILTERS_PANEL, "Filters", "phosphor:funnel")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Left,
        area: Area::StartSide,
        open: true,
        kind: PanelKind::Control,
        multiplicity: Multiplicity::Multiple,
        ..PanelDecl::new("helios.modules", "Modules", "phosphor:puzzle-piece")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Left,
        area: Area::StartSide,
        open: true,
        kind: PanelKind::Control,
        palette: true,
        multiplicity: Multiplicity::Multiple,
        ..PanelDecl::new("helios.masks", "Masks", "phosphor:selection")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Left,
        area: Area::StartSide,
        palette: true,
        follows_photo: true,
        multiplicity: Multiplicity::Multiple,
        ..PanelDecl::new("helios.navigator", "Navigator", "phosphor:compass")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        open: true,
        kind: PanelKind::Control,
        multiplicity: Multiplicity::Multiple,
        ..PanelDecl::new("helios.params", "Parameters", "phosphor:sliders-horizontal")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        open: true,
        kind: PanelKind::Mixed,
        palette: true,
        follows_photo: true,
        multiplicity: Multiplicity::Multiple,
        ..PanelDecl::new("helios.scopes", "Scopes", "phosphor:chart-bar")
    },
    PanelDecl {
        role: PanelRole::Navigator,
        provides: &[PHOTO_SET],
        offers: PHOTO_DRAGS,
        side: HomeSide::Bottom,
        area: Area::Bottom,
        open: true,
        ..PanelDecl::new("helios.filmstrip", "Filmstrip", "phosphor:film-strip")
    },
    PanelDecl {
        side: HomeSide::Bottom,
        area: Area::Bottom,
        areas: &[],
        open: true,
        ..PanelDecl::new("helios.queue", "Queue", "phosphor:queue")
    },
    PanelDecl {
        side: HomeSide::Bottom,
        area: Area::Bottom,
        areas: &[],
        open: true,
        ..PanelDecl::new("helios.log", "Log", "phosphor:scroll")
    },
    PanelDecl {
        role: PanelRole::Display,
        multiplicity: Multiplicity::Multiple,
        provides: &[PHOTO_IN_VIEW],
        consumes: &[PHOTO_SET],
        side: HomeSide::Centre,
        area: Area::Center,
        areas: ANYWHERE,
        receive: Some(COMPARE_RECEIVES),
        ..PanelDecl::new(
            display_surfaces::COMPARE,
            "Compare",
            "phosphor:square-split-horizontal",
        )
    },
    PanelDecl {
        consumes: &[PHOTO_SET],
        ..PanelDecl::new("helios.stacks", "Stacks", "phosphor:stack")
    },
    PanelDecl {
        ..PanelDecl::new("helios.duplicates", "Duplicates", "copy")
    },
    PanelDecl {
        kind: PanelKind::Control,
        ..PanelDecl::new("helios.decisions", "Decisions", "phosphor:seal-question")
    },
    // The Library as a file commander: its ways into the photos (Explore)
    // on the start side, the current photo's details on the end side; any
    // side, never the centre (the grid's). Open by default, so every
    // fresh layout showing the Filters shows them too: the Filters only
    // filter, the sources are Explore's and the marks the Photo details'
    // (principle 2). As many as asked: the Library window's home view
    // has one of its own ([`crate::library_views::companions`]).
    PanelDecl {
        role: PanelRole::Navigator,
        multiplicity: Multiplicity::Multiple,
        template: Some(LIBRARY),
        provides: &[PHOTO_SET],
        accepts: SOURCE_DROPS,
        offers: &[
            DragDecl {
                payload: Payload::Keyword,
                from: "keyword-row",
                ghost: KEYWORD_GHOST,
            },
            DragDecl {
                payload: Payload::Folder,
                from: "virtual-folder-row",
                ghost: FOLDER_GHOST,
            },
        ],
        side: HomeSide::Left,
        area: Area::StartSide,
        open: true,
        ..PanelDecl::new(library::EXPLORE_PANEL, "Explore", "phosphor:tree-structure")
    },
    // The Metadata panel: as many as asked, the Library window's home
    // view having one of its own ([`crate::library_views::companions`]).
    PanelDecl {
        role: PanelRole::Inspector,
        multiplicity: Multiplicity::Multiple,
        template: Some(LIBRARY),
        consumes: &[PHOTO_IN_VIEW],
        open: true,
        ..PanelDecl::new(library::DETAILS_PANEL, "Photo details", "phosphor:info")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        kind: PanelKind::Control,
        ..PanelDecl::new(workshops::PANEL, "Workshops", "phosphor:flask")
    },
    // The Activity's inspector: the job the Jobs list opened, its detail
    // and log. One per app, as the Activity.
    // Anywhere: the Activity's template docks it in its window's centre.
    PanelDecl {
        template: Some(ACTIVITY),
        areas: ANYWHERE,
        receive: Some(ACTIVITY_RECEIVES),
        ..PanelDecl::new(JOB_PANEL, "Job detail", "phosphor:pulse")
    },
    // The Calibration's core: the chart shot and its handles. One per
    // app, as the Calibration; anywhere, its template docks it in its
    // window's centre.
    PanelDecl {
        role: PanelRole::Display,
        template: Some(CALIBRATION),
        side: HomeSide::Centre,
        area: Area::Center,
        areas: ANYWHERE,
        ..PanelDecl::new(CHART_SHOT_PANEL, "Chart shot", "phosphor:crosshair")
    },
    // Its inspectors: the measurements, and the profiles.
    PanelDecl {
        template: Some(CALIBRATION),
        areas: ANYWHERE,
        ..PanelDecl::new(MEASUREMENTS_PANEL, "Measurements", "phosphor:ruler")
    },
    PanelDecl {
        template: Some(CALIBRATION),
        side: HomeSide::Left,
        area: Area::StartSide,
        areas: ANYWHERE,
        ..PanelDecl::new(PROFILES_PANEL, "Colour profiles", "phosphor:swatches")
    },
];

/// The declaration of the panel `id` (an instance, `<panel>#<n>`, is its
/// panel's).
pub fn decl(id: &str) -> Option<&'static PanelDecl> {
    let base = id.split_once('#').map_or(id, |(base, _)| base);
    PANELS.iter().find(|p| p.id == base)
}

/// The panels that float over the image as palettes (egui-pop's
/// `PanelSpec::palette`): floating in a new layout, docked from their
/// header or `<panel>.dock`, floated again from their tab's menu or
/// `<panel>.float`, hidden and shown again with Tab.
pub fn floatable() -> impl Iterator<Item = &'static str> {
    PANELS.iter().filter(|p| p.palette).map(|p| p.id)
}

/// The panels that follow the photo shown: from the moment another photo
/// is selected until their new data lands, the workbench shows them as
/// not current ([`crate::photo_panels`]).
pub fn follows_photo() -> impl Iterator<Item = &'static str> {
    PANELS.iter().filter(|p| p.follows_photo).map(|p| p.id)
}

/// The panels that open as many times as asked (egui-pop's panel
/// instances, `<panel>#<n>`): the Darkroom's (the Image and its
/// inspectors, each Darkroom topology drawing its own,
/// [`crate::darkrooms`]); the Library's Results, each new one a
/// Library view of its own ([`crate::library_views`]), with its Filters
/// and Photo details paired with it; and Compare, each new one a
/// comparison of its own ([`crate::display_surfaces`]).
pub fn multiple() -> impl Iterator<Item = &'static str> {
    PANELS
        .iter()
        .filter(|p| p.multiplicity == Multiplicity::Multiple)
        .map(|p| p.id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_panel_is_declared_once() {
        let mut seen = BTreeSet::new();
        for p in PANELS {
            assert!(seen.insert(p.id), "{} is declared twice", p.id);
            assert!(p.id.starts_with("helios."), "{} has Helios's prefix", p.id);
            assert!(decl(p.id).is_some_and(|d| d.id == p.id));
            assert!(!p.hosts.is_empty(), "{} has a host", p.id);
        }
        assert_eq!(decl("helios.vault#2").map(|d| d.id), Some("helios.vault"));
        assert!(decl("helios.unknown").is_none());
    }

    #[test]
    fn roles_and_sides_agree() {
        for p in PANELS {
            let fits = match p.role {
                PanelRole::Display => p.side == HomeSide::Centre,
                PanelRole::Navigator => matches!(p.side, HomeSide::Left | HomeSide::Bottom),
                PanelRole::Inspector => {
                    matches!(p.side, HomeSide::Left | HomeSide::Right | HomeSide::Bottom)
                }
            };
            assert!(fits, "{}: a {:?} on the {:?}", p.id, p.role, p.side);
            if p.role == PanelRole::Navigator {
                assert!(p.provides.contains(&PHOTO_SET), "{} provides a set", p.id);
            }
            if p.palette {
                assert!(
                    p.role != PanelRole::Display,
                    "{} floats, it is no display",
                    p.id
                );
            }
        }
    }

    #[test]
    fn the_library_template_has_its_navigator_display_and_inspector() {
        let library: Vec<_> = PANELS
            .iter()
            .filter(|p| p.template == Some(LIBRARY))
            .collect();
        for role in [
            PanelRole::Navigator,
            PanelRole::Display,
            PanelRole::Inspector,
        ] {
            assert!(library.iter().any(|p| p.role == role), "a {role:?}");
        }
        // What one provides, another of the topology consumes.
        for p in &library {
            for c in p.consumes {
                assert!(
                    library.iter().any(|o| o.provides.contains(c)),
                    "{} consumes {c}, which the Library provides",
                    p.id
                );
            }
        }
    }

    /// Each template lays out its main panels once, its core first, each
    /// Helios panel of it declaring the same role, and either that
    /// template or none (a free panel several topologies use, as the
    /// Darkroom's Image, also the Library's satellite).
    #[test]
    fn templates_are_data_their_core_first() {
        for t in TEMPLATES {
            assert!(!t.panels.is_empty(), "{}", t.id);
            assert_eq!(t.core(), t.panels[0].panel);
            assert_eq!(template(t.id), Some(t));
            for (i, p) in t.panels.iter().enumerate() {
                assert!(
                    t.panels[..i].iter().all(|o| o.panel != p.panel),
                    "{}: {} twice",
                    t.id,
                    p.panel
                );
                if let Some(d) = decl(p.panel) {
                    assert!(
                        d.template.is_none_or(|own| own == t.id),
                        "{}: of {:?}",
                        p.panel,
                        d.template
                    );
                    assert_eq!(d.role, p.role, "{}", p.panel);
                }
            }
        }
        assert_eq!(ACTIVITY_TEMPLATE.core(), JOB_PANEL);
        assert_eq!(
            ACTIVITY_TEMPLATE.role_of("egui_pop.jobs"),
            Some(PanelRole::Navigator)
        );
        assert!(ACTIVITY_TEMPLATE.role_of("helios.vault").is_none());
        assert_eq!(CALIBRATION_TEMPLATE.core(), CHART_SHOT_PANEL);
        assert_eq!(
            CALIBRATION_TEMPLATE.role_of(MEASUREMENTS_PANEL),
            Some(PanelRole::Inspector)
        );
        // The Darkroom: the image its core, the film strip its navigator.
        assert_eq!(DARKROOM_TEMPLATE.core(), display_surfaces::IMAGE);
        assert_eq!(
            DARKROOM_TEMPLATE.role_of("helios.filmstrip"),
            Some(PanelRole::Navigator)
        );
        assert_eq!(
            DARKROOM_TEMPLATE.role_of(egui_pop::api::history_view::PANEL_HISTORY.as_str()),
            Some(PanelRole::Inspector)
        );
    }

    #[test]
    fn drops_name_a_command_and_elements_a_kind() {
        for p in PANELS {
            for d in p.accepts {
                assert!(d.command.contains('.'), "{}: {}", p.id, d.command);
                if let DropOn::Element(kind) = d.on {
                    assert!(!kind.is_empty() && !kind.contains(' '), "{}: {kind}", p.id);
                }
            }
        }
    }

    /// Every drag a panel offers has a ghost, the same for one payload
    /// wherever it starts, an object's with an icon; the
    /// Library's sources (photos, keywords, folders) are declared.
    #[test]
    fn every_drag_offered_declares_its_ghost() {
        for p in PANELS {
            for d in p.offers {
                assert!(!d.from.is_empty() && !d.from.contains(' '), "{}", p.id);
                assert_eq!(DragDecl::ghost_of(d.payload), Some(d.ghost), "{}", p.id);
                if let GhostKind::Object { icon } = d.ghost {
                    assert!(!icon.is_empty(), "{}", p.id);
                }
            }
        }
        for payload in [Payload::Photos, Payload::Keyword, Payload::Folder] {
            assert!(DragDecl::ghost_of(payload).is_some(), "{payload:?}");
        }
    }

    #[test]
    fn the_tables_it_replaced_read_the_same() {
        assert_eq!(
            floatable().collect::<Vec<_>>(),
            ["helios.masks", "helios.navigator", "helios.scopes"]
        );
        assert_eq!(
            follows_photo().collect::<Vec<_>>(),
            ["helios.navigator", "helios.scopes"]
        );
        assert_eq!(
            multiple().collect::<Vec<_>>(),
            [
                display_surfaces::IMAGE,
                library::RESULTS_PANEL,
                library::FILTERS_PANEL,
                "helios.modules",
                "helios.masks",
                "helios.navigator",
                "helios.params",
                "helios.scopes",
                display_surfaces::COMPARE,
                library::EXPLORE_PANEL,
                library::DETAILS_PANEL
            ]
        );
    }
}
