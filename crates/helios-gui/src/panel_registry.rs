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
//! [`crate::panel_contracts`]. The other consumers still link as they
//! did (later steps of the design).
//!
//! The drop declarations are live: a panel's drop target registers
//! through [`drop_target`], which takes it only when the panel declares
//! it. While a drag lasts, egui-pop's drag session highlights every
//! target that takes its payload, and under the pointer the most
//! specific one (an element over its panel's background) takes the drop.

use std::any::Any;

use egui_pop::api::bus::drag::{self, Seen};
use egui_pop::model::panels::{Area, PanelKind};

use crate::{comparison, display_surfaces, library, queue, workflow_queue, workshops};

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

impl PanelDecl {
    /// The drop it declares for `payload` on `on`, if any.
    pub fn accepts(&self, on: DropOn, payload: Payload) -> Option<&'static DropDecl> {
        self.accepts
            .iter()
            .find(|d| d.on == on && d.payload == payload)
    }
}

/// The drop the panel `panel` (an instance, `<panel>#<n>`, is its
/// panel's) declares for `payload` on `on`, if any.
pub fn accepts(panel: &str, on: DropOn, payload: Payload) -> Option<&'static DropDecl> {
    decl(panel).and_then(|d| d.accepts(on, payload))
}

/// A drop target of the panel `panel`, on its background or one of its
/// elements (`on`), for a `payload` of type `T`: egui-pop's drag session
/// sees it ([`drag::target`], `id` unique in its window) only when the
/// panel declares that drop. Undeclared, it is no target: never
/// highlighted, never given a drop (and a debug build says so), so what
/// a panel's declaration lists is what it takes.
///
/// While a drag of `T` lasts, the session highlights every declared
/// target that takes it (`refusal` returns `None`); under the pointer,
/// the most specific one sees [`Seen::Over`] and takes the drop, which
/// the caller runs as the declared bus command ([`DropDecl::command`]),
/// queued with its window so that it carries its origin
/// ([`crate::command_origin`]).
#[allow(
    clippy::too_many_arguments,
    reason = "the declaration's three keys and the session's four inputs, read once"
)]
pub fn drop_target<T: Any + Send + Sync>(
    ctx: &egui::Context,
    panel: &str,
    on: DropOn,
    payload: Payload,
    id: &str,
    rect: egui::Rect,
    refusal: impl FnOnce(&T) -> Option<String>,
) -> Seen<T> {
    if accepts(panel, on, payload).is_none() {
        debug_assert!(
            false,
            "{panel} declares no drop of {payload:?} on {on:?} (panel_registry::PANELS)"
        );
        return Seen::Nothing;
    }
    drag::target::<T>(ctx, id, rect, refusal)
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

/// The rows of Explore that take a dragged keyword or folder: another
/// keyword branch merges into a keyword row, a folder moves into a
/// folder row.
const SOURCE_MOVES: &[DropDecl] = &[
    DropDecl {
        payload: Payload::Keyword,
        on: DropOn::Element("keyword-row"),
        command: library::KEYWORD_MERGE_COMMAND,
    },
    DropDecl {
        payload: Payload::Folder,
        on: DropOn::Element("virtual-folder-row"),
        command: helios_library::vfolders::MOVE,
    },
];

/// Everything Explore takes: photos on its rows, keywords and folders
/// moved onto them.
const EXPLORE_DROPS: &[DropDecl] = &[
    SOURCE_DROPS[0],
    SOURCE_DROPS[1],
    SOURCE_DROPS[2],
    SOURCE_DROPS[3],
    SOURCE_MOVES[0],
    SOURCE_MOVES[1],
];

/// Every panel Helios declares, in the order the workbench gets them.
pub const PANELS: &[PanelDecl] = &[
    PanelDecl {
        role: PanelRole::Display,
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
        accepts: &[
            DropDecl {
                payload: Payload::Photos,
                on: DropOn::Background,
                command: library::QUICK_ADD_COMMAND,
            },
            // A keyword dragged out of Explore onto a cell tags its
            // photos.
            DropDecl {
                payload: Payload::Keyword,
                on: DropOn::Element("gallery-cell"),
                command: library::KEYWORD_ADD_COMMAND,
            },
        ],
        offers: PHOTO_DRAGS,
        side: HomeSide::Centre,
        area: Area::StartSide,
        areas: ANYWHERE,
        open: true,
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
        ..PanelDecl::new("helios.modules", "Modules", "phosphor:puzzle-piece")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Left,
        area: Area::StartSide,
        open: true,
        kind: PanelKind::Control,
        palette: true,
        ..PanelDecl::new("helios.masks", "Masks", "phosphor:selection")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        side: HomeSide::Left,
        area: Area::StartSide,
        palette: true,
        follows_photo: true,
        ..PanelDecl::new("helios.navigator", "Navigator", "phosphor:compass")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        open: true,
        kind: PanelKind::Control,
        ..PanelDecl::new("helios.params", "Parameters", "phosphor:sliders-horizontal")
    },
    PanelDecl {
        consumes: &[PHOTO_IN_VIEW],
        open: true,
        kind: PanelKind::Mixed,
        palette: true,
        follows_photo: true,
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
    // Photos dropped on the Queue join the run queued, or are exported
    // with the last settings ([`queue`]).
    PanelDecl {
        accepts: &[DropDecl {
            payload: Payload::Photos,
            on: DropOn::Background,
            command: workflow_queue::SUBMIT,
        }],
        side: HomeSide::Bottom,
        area: Area::Bottom,
        areas: &[],
        open: true,
        ..PanelDecl::new(queue::PANEL, "Queue", "phosphor:queue")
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
        // Photos dropped on it join the comparison where they are let go
        // (egui-pop's compare view, its insertion bar).
        accepts: &[DropDecl {
            payload: Payload::Photos,
            on: DropOn::Background,
            command: comparison::ADD_COMMAND,
        }],
        side: HomeSide::Centre,
        area: Area::Center,
        areas: ANYWHERE,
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
    // (principle 2).
    PanelDecl {
        role: PanelRole::Navigator,
        template: Some(LIBRARY),
        provides: &[PHOTO_SET],
        accepts: EXPLORE_DROPS,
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
/// instances, `<panel>#<n>`): the Library's Results, each new one a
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

    /// Each drop the desktop takes is declared: by its panel, on its
    /// background or one of its elements, with its command.
    #[test]
    fn every_drop_taken_is_declared() {
        use Payload::*;
        let el = DropOn::Element;
        let taken = [
            (
                display_surfaces::IMAGE,
                DropOn::Background,
                Photos,
                display_surfaces::SHOW_COMMAND,
            ),
            (
                display_surfaces::COMPARE,
                DropOn::Background,
                Photos,
                comparison::ADD_COMMAND,
            ),
            (
                queue::PANEL,
                DropOn::Background,
                Photos,
                workflow_queue::SUBMIT,
            ),
            (
                library::EXPLORE_PANEL,
                el("album-row"),
                Photos,
                library::COLLECTION_ADD_COMMAND,
            ),
            (
                library::EXPLORE_PANEL,
                el("quick-collection-row"),
                Photos,
                library::QUICK_ADD_COMMAND,
            ),
            (
                library::EXPLORE_PANEL,
                el("keyword-row"),
                Photos,
                library::KEYWORD_ADD_COMMAND,
            ),
            (
                library::EXPLORE_PANEL,
                el("virtual-folder-row"),
                Photos,
                helios_library::vfolders::ADD,
            ),
            (
                library::EXPLORE_PANEL,
                el("keyword-row"),
                Keyword,
                library::KEYWORD_MERGE_COMMAND,
            ),
            (
                library::EXPLORE_PANEL,
                el("virtual-folder-row"),
                Folder,
                helios_library::vfolders::MOVE,
            ),
            (
                library::RESULTS_PANEL,
                el("gallery-cell"),
                Keyword,
                library::KEYWORD_ADD_COMMAND,
            ),
        ];
        for (panel, on, payload, command) in taken {
            let d = accepts(panel, on, payload)
                .unwrap_or_else(|| panic!("{panel}: {payload:?} on {on:?} undeclared"));
            assert_eq!(d.command, command, "{panel}: {payload:?} on {on:?}");
            // An instance answers as its panel.
            assert!(accepts(&format!("{panel}#2"), on, payload).is_some());
        }
        assert!(accepts(library::FILTERS_PANEL, DropOn::Background, Photos).is_none());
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
                library::RESULTS_PANEL,
                library::FILTERS_PANEL,
                display_surfaces::COMPARE,
                library::DETAILS_PANEL
            ]
        );
    }
}
