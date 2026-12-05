//! The gallery: one view of the Library (`docs/design/library-search.md`,
//! section 6).
//!
//! [`Gallery`] holds what one view of the photos keeps for itself: its
//! search field, filter, restriction (album, folder, import session, a
//! set shown alone), the order it shows, its selection and cursor, its
//! facet counts. [`super::Library`] keeps what every view reads (the
//! entries, albums, folders, thumbnails, the sort the entries are read
//! in) and one gallery per host, by id: the main window's Library panel
//! (`main`) and the Library window (`window`) each have their own, so
//! filtering or restricting one never changes the other (owner,
//! 2026-11-15). The workspace keeps each one's restriction and query
//! apart. The commander layout and the filmstrip add more later.
//!
//! [`GalleryOptions`] is what a host asks of the gallery it draws: its
//! id, which of its two parts, and a more or less complete search
//! depending on where it is hosted.
//!
//! A gallery is an explorer of two linked parts (owner, 2026-11-17): its
//! **Filters** (the search, the filters and the sources, nothing else)
//! and its **Results** (the photos, shown as thumbnails at a size, as a
//! list or as details in columns, with the view's options in its bar). The main window draws
//! them as two panels ([`EXPLORER`]: `helios.filters` and
//! `helios.vault`), linked by the gallery id they both draw; the Library
//! window draws its gallery's two parts side by side. A second explorer
//! is a second pair naming another gallery id.

use egui_pop::views::library::LibraryState;
use egui_pop::views::library::filter::{Filter, SearchState};
use egui_pop::views::library::grid::{self, Zoom};
use egui_pop::views::list::ListState;
use egui_pop::views::table::TableState;
use helios_template::{LibraryDesc, ResultsColumn, ResultsDesc, ResultsMode, ViewDesc};
use helios_vault::fields::Query;
use std::collections::HashSet;

/// The main window's Library panel's gallery.
pub const MAIN_GALLERY: &str = "main";

/// The gallery the Library window kept before its home view was a
/// Results instance: the workspace's `library.views` entry of that name
/// is moved into the home view when it is first made
/// ([`crate::library_views::home_state`]).
pub const OLD_WINDOW_GALLERY: &str = "window";

/// The main window's Filters panel: the main gallery's search, filters
/// and sources.
pub const FILTERS_PANEL: &str = "helios.filters";

/// The main window's Results panel: the main gallery's photos.
pub const RESULTS_PANEL: &str = "helios.vault";

/// The main window's Explore panel: the main gallery's ways into the
/// photos (virtual folders, folders on disk, albums, keywords, dates,
/// imports), one mode at a time, as a file commander's tree.
pub const EXPLORE_PANEL: &str = "helios.library.explore";

/// The main window's Details panel: the current photo's capture details,
/// marks, metadata and versions (the selection's, when several are
/// selected).
pub const DETAILS_PANEL: &str = "helios.library.details";

/// One explorer of the main window: a Filters panel and the Results
/// panel it feeds, linked by the gallery both draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Explorer {
    /// The gallery both panels draw.
    pub gallery: &'static str,
    /// The Filters panel's id.
    pub filters: &'static str,
    /// The Results panel's id.
    pub results: &'static str,
}

/// The main window's explorer. The other Library views are Results
/// instances, each drawing its own gallery ([`gallery_of`]).
pub const EXPLORER: Explorer = Explorer {
    gallery: MAIN_GALLERY,
    filters: FILTERS_PANEL,
    results: RESULTS_PANEL,
};

/// The explorers of the main window, by panel: the one whose Filters,
/// Results, Explore or Details panel `panel` is.
pub fn explorer_of(panel: &str) -> Option<Explorer> {
    let commander = panel == EXPLORE_PANEL || panel == DETAILS_PANEL;
    [EXPLORER]
        .into_iter()
        .find(|e| commander || e.filters == panel || e.results == panel)
}

/// The gallery a panel of the main window draws: the main explorer's
/// for its Filters and Results panels, its own for a Library view opened
/// as another Results instance (`helios.vault#2` draws the gallery
/// `helios.vault#2`, its Filters a panel instance paired with it).
pub fn gallery_of(panel: &str) -> Option<String> {
    if let Some(e) = explorer_of(panel) {
        return Some(e.gallery.to_string());
    }
    let (kind, n) = panel.split_once('#')?;
    (kind == RESULTS_PANEL && n.parse::<u32>().is_ok_and(|n| n > 1)).then(|| panel.to_string())
}

/// What the workspace keeps for the gallery `id`: the main panel's at the
/// top of `library` (where a workspace written before the views were
/// apart has it), another's under `library.views`.
pub fn view_of(library: Option<&LibraryDesc>, id: &str) -> ViewDesc {
    let Some(l) = library else {
        return ViewDesc::default();
    };
    if id == MAIN_GALLERY {
        ViewDesc {
            query: l.query.clone(),
            folder: l.folder.clone(),
            collection: l.collection.clone(),
            auto_advance: None,
            results: l.results.clone(),
        }
    } else {
        l.views.get(id).cloned().unwrap_or_default()
    }
}

/// Writes what the workspace keeps for the gallery `id` ([`view_of`]); an
/// empty view of another gallery is none at all.
pub fn set_view(library: &mut LibraryDesc, id: &str, view: ViewDesc) {
    if id == MAIN_GALLERY {
        library.query = view.query;
        library.folder = view.folder;
        library.collection = view.collection;
        library.results = view.results;
        if let Some(on) = view.auto_advance {
            library.auto_advance = on;
        }
    } else if view.is_empty() {
        library.views.remove(id);
    } else {
        library.views.insert(id.to_string(), view);
    }
}

/// Whether culling auto-advances in the gallery `id`, as the workspace
/// keeps it: its own value, else the library's (the main view's, which
/// a workspace written before each view had its own shares with all).
pub fn auto_advance_of(library: Option<&LibraryDesc>, id: &str) -> bool {
    let Some(l) = library else {
        return false;
    };
    if id == MAIN_GALLERY {
        return l.auto_advance;
    }
    l.views
        .get(id)
        .and_then(|v| v.auto_advance)
        .unwrap_or(l.auto_advance)
}

/// Writes whether culling auto-advances in the gallery `id`. The main
/// view's value is the library's, which the other views without their
/// own follow: changing it gives each known view its own first, so it
/// changes the main view only.
pub fn set_auto_advance(library: &mut LibraryDesc, id: &str, on: bool) {
    if id == MAIN_GALLERY {
        // The other views known (each kept under its gallery's id).
        let ids: Vec<String> = library.views.keys().cloned().collect();
        for other in ids {
            let mut view = view_of(Some(library), &other);
            if view.auto_advance.is_none() && library.auto_advance != on {
                view.auto_advance = Some(library.auto_advance);
                set_view(library, &other, view);
            }
        }
        library.auto_advance = on;
    } else {
        let mut view = view_of(Some(library), id);
        view.auto_advance = (on != library.auto_advance).then_some(on);
        set_view(library, id, view);
    }
}

/// How much search a gallery offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// No search bar: the gallery shows its source, or follows the
    /// gallery it is linked to (the filmstrip).
    None,
    /// One field with its criteria (the main window's panel).
    Compact,
    /// The field, and the advanced rules once they are drawn inline
    /// (the Library window).
    Full,
}

/// Where a gallery offers its sources (folders, albums, keywords,
/// imports).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcesPlace {
    /// None: the gallery shows what its host or its link gives it.
    None,
    /// In the gallery's own Filters: under the facets in a column, a
    /// "Sources" drop-down in a bar. Left only to a Library view's and a
    /// commander pane's Filters, until each has an Explore instance of
    /// its own: elsewhere the sources are an Explore panel of their own,
    /// so the facets' height never moves the tree.
    Header,
}

/// What a host asks of the gallery it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GalleryOptions {
    /// The gallery's id: the state it draws and the workspace keeps
    /// (`main`, `window`; later `pane-1`, `filmstrip`).
    pub id: &'static str,
    /// Which of the gallery's parts the host draws.
    pub parts: Parts,
    pub search: SearchMode,
    pub sources: SourcesPlace,
    /// The sort menu and the count of photos shown.
    pub sort_count: bool,
    /// The view options in the Results bar: how the results show
    /// (thumbnails or a list, their size), auto-advance and Compare.
    pub view_options: bool,
}

/// Which part of a gallery a host draws. Each is a panel of its own,
/// placed by the workbench: a host never splits its room between the two
/// (no hand-drawn split, `docs/design/ergonomics.md`, principle 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parts {
    /// The search, the filters and the sources: no photos.
    Filters,
    /// The photos and the view's bar.
    Results,
}

impl GalleryOptions {
    /// The main window's Filters panel: the search, the restrictions and
    /// the facets. The sources are the Explore panel's, the current
    /// photo's marks the Details panel's.
    pub const FILTERS_PANEL: GalleryOptions = GalleryOptions {
        id: MAIN_GALLERY,
        parts: Parts::Filters,
        search: SearchMode::Compact,
        sources: SourcesPlace::None,
        sort_count: false,
        view_options: false,
    };

    /// The main window's Results panel.
    pub const RESULTS_PANEL: GalleryOptions = GalleryOptions {
        id: MAIN_GALLERY,
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: true,
        view_options: true,
    };

    /// The Library window's home view, a Results instance docked in its
    /// centre ([`crate::library_views::ViewState::home`]): its photos
    /// and their bar, its gallery its own (its search, filter,
    /// restriction and selection). Its Filters are a Filters instance of
    /// their own ([`GalleryOptions::HOME_FILTERS`]). Drawn with the
    /// instance's own gallery.
    pub const HOME: GalleryOptions = GalleryOptions {
        id: "home",
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: true,
        view_options: true,
    };

    /// The home view's Filters, a Filters instance
    /// ([`crate::library_views::CompanionState`]) docked on the Library
    /// window's start side: the full search, no sources. The sources are
    /// an Explore instance paired with the home view, above the Filters
    /// as in the main window; the marks the Photo details' (the Metadata
    /// panel), another instance paired with it.
    pub const HOME_FILTERS: GalleryOptions = GalleryOptions {
        id: "home",
        parts: Parts::Filters,
        search: SearchMode::Full,
        sources: SourcesPlace::None,
        sort_count: false,
        view_options: false,
    };

    /// A Library view opened as another Results instance
    /// ([`crate::library_views`]): its photos and their bar. Its Filters
    /// are a Filters instance of their own
    /// ([`GalleryOptions::VIEW_FILTERS`]). Drawn with the instance's own
    /// gallery ([`super::Library::show_as`]).
    pub const VIEW: GalleryOptions = GalleryOptions {
        id: RESULTS_PANEL,
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: true,
        view_options: true,
    };

    /// A Library view's Filters, a Filters instance
    /// ([`crate::library_views::CompanionState`]): its search and sources.
    pub const VIEW_FILTERS: GalleryOptions = GalleryOptions {
        id: RESULTS_PANEL,
        parts: Parts::Filters,
        search: SearchMode::Compact,
        sources: SourcesPlace::Header,
        sort_count: false,
        view_options: false,
    };

    /// A commander's pane ([`crate::library_views`], the Compare panes
    /// template's second grid): its photos and their bar alone, as the
    /// main Results, the core of a topology of its own. Its Filters are a
    /// Filters instance of their own ([`GalleryOptions::PANE_FILTERS`]);
    /// the Photo details follow it while it is the pane in use
    /// ([`super::Library::pane`]). Drawn with the instance's own gallery.
    pub const PANE: GalleryOptions = GalleryOptions {
        // Told apart from a quick-collection panel's by its id alone.
        id: "pane",
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: true,
        view_options: true,
    };

    /// A commander's pane's Filters, a Filters instance paired with it
    /// ([`crate::library_views::CompanionState`]): its search and
    /// sources, its topology's navigator. Worked in, it makes its pane
    /// the pane in use, as a press in the pane's grid does.
    pub const PANE_FILTERS: GalleryOptions = GalleryOptions {
        // Told apart from a plain view's Filters by its id alone.
        id: "pane",
        parts: Parts::Filters,
        search: SearchMode::Compact,
        sources: SourcesPlace::Header,
        sort_count: false,
        view_options: false,
    };

    /// Whether a press in a host drawn with these options makes its
    /// gallery the pane in use ([`super::Library::pane`]): the main
    /// Results and Filters, a commander's pane and its Filters, the
    /// display and navigator of the Compare panes template's two
    /// topologies.
    pub fn drives_pane(&self) -> bool {
        [
            GalleryOptions::RESULTS_PANEL,
            GalleryOptions::FILTERS_PANEL,
            GalleryOptions::PANE,
            GalleryOptions::PANE_FILTERS,
        ]
        .contains(self)
    }

    /// A quick-collection panel ([`crate::library_views`]): its photos
    /// and their bar, no search or sources (its source is the
    /// collection). Drawn with the instance's own gallery.
    pub const QUICK: GalleryOptions = GalleryOptions {
        id: RESULTS_PANEL,
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: true,
        view_options: true,
    };

    /// A grid with nothing around it: no search, no sources, no options.
    pub const BARE: GalleryOptions = GalleryOptions {
        id: "bare",
        parts: Parts::Results,
        search: SearchMode::None,
        sources: SourcesPlace::None,
        sort_count: false,
        view_options: false,
    };

    /// Whether the gallery draws its search field.
    pub fn has_search(&self) -> bool {
        self.search != SearchMode::None
    }

    /// Whether the gallery draws its sources.
    pub fn has_sources(&self) -> bool {
        self.sources != SourcesPlace::None
    }
}

/// One view's own state: what it searches, what it shows and in which
/// order, what is selected.
pub struct Gallery {
    /// The grid's selection, cursor and scroll.
    pub(super) state: LibraryState<String>,
    /// The search field's text and criteria.
    pub(super) search: SearchState,
    /// The search's rules the field shows as chips, each a term of the
    /// grammar (`camera:R5`), before the text typed
    /// ([`super::suggest::commit`]).
    pub(super) rules: Vec<String>,
    /// The search's Advanced rows, when open.
    pub(super) advanced: Option<super::advanced::Advanced>,
    pub(super) filter: Filter,
    /// What the views show, in order: the filter's matches, a stack's
    /// members right after its top image.
    pub(super) order: Vec<usize>,
    /// The images the vault matched for the filter, once the host ran its
    /// query.
    pub(super) matches: Option<HashSet<String>>,
    /// The set of photos shown alone (`Library::show_ids`: a job's
    /// photos), whatever the filter; the next filter set drops it.
    pub(super) only: Option<HashSet<String>>,
    /// A query for the host to run.
    pub(super) query: Option<Query>,
    /// Whether `query` asks for a new selection (the filter or scope
    /// changed), not the same one read again: its fill empties the grid
    /// until the answer lands (`helios.library.fill`).
    pub(super) query_fresh: bool,
    /// The query whose answer the grid waits for, by id, as its fill
    /// said it (`helios.library.fill`): an answer to another is dropped.
    pub(super) awaiting: Option<u64>,
    /// A new selection's query on its way, its grid emptied: what its
    /// progress said (`helios.library.progress`), what the empty grid
    /// shows until it is answered.
    pub(super) waiting: Option<Waiting>,
    /// The photos passing the filters alone, whatever the scope, as the
    /// vault last answered them (Explore's counts after the filters).
    pub(super) passing: Option<HashSet<String>>,
    /// The filters' own query for the host to run, apart from `query`.
    pub(super) passing_query: Option<Query>,
    /// The filters' own query whose answer the counts wait for, by id.
    pub(super) passing_awaiting: Option<u64>,
    /// How many photos of the filter carry each value of each facet, as
    /// the vault last counted them.
    pub(super) facets: Option<helios_vault::Facets>,
    /// A filter typed in the search field and when (the input's time):
    /// it counts as used once it rests ([`crate::recent_filters::TYPED_REST`]).
    pub(super) typed: Option<(Filter, f64)>,
    /// Its own sort, when it is sorted apart from the library (a pane's
    /// sort, `library.view.set`): its photos ordered in memory.
    pub(super) own_sort: Option<helios_vault::Order>,
    /// The sort the entries must be read again in, once it changed
    /// (`Library::take_resort`).
    pub(super) resort: Option<helios_vault::Order>,
    /// What is typed in the Metadata section, for this gallery's
    /// selection.
    pub(super) meta: super::metadata::MetaDrafts,
    /// Culling: after a mark from the keyboard, the cursor moves to the
    /// next image of this gallery.
    pub(super) auto_advance: bool,
    /// How the Results show the photos: thumbnails (their size is
    /// `state`'s) or a list.
    pub(super) mode: ResultsMode,
    /// How a photo's versions show: a badge, or a cell each.
    pub(super) versions: helios_template::VersionsShown,
    /// The grid's state while it shows versions as cells: its keys are
    /// the cells' (`super::cells`), its selection mapped to `state`'s.
    pub(super) cells: LibraryState<String>,
    /// The list's state, in list mode (its selection follows `state`'s).
    pub(super) list: ListState<String>,
    /// The details' columns as the user set them (order, widths); the
    /// default columns when empty.
    pub(super) columns: Vec<ResultsColumn>,
    /// The details' table's state, in details mode (its selection
    /// follows `state`'s).
    pub(super) table: TableState<String>,
    /// The value store the details' table reads its sort and widths
    /// from, for the columns it was made for (see
    /// [`super::details::TableStore`]).
    pub(super) table_store: Option<super::details::TableStore>,
    /// How the results show changed since the workspace last kept it
    /// ([`super::Library::take_results_changes`]).
    pub(super) results_changed: bool,
    /// How many thumbnails the grid's last pass showed per row: what the
    /// view menu names as the current zoom, the zoom itself being a size.
    pub(super) shown_per_row: Option<u32>,
    /// What the sources' panel shows: one mode at a time.
    pub(super) explorer: super::explorer::Explorer,
}

/// A new selection's query on its way, as its grid waits for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waiting {
    /// The query, by id.
    pub query: u64,
    /// How many photos it takes, once the node counted them.
    pub expected: Option<usize>,
    /// How many of their ids came so far.
    pub received: usize,
    /// When its empty grid was first drawn (the motion clock's seconds):
    /// where its loader's delay counts from.
    pub since: Option<f64>,
}

impl Gallery {
    /// A gallery showing everything, in the default sort.
    pub fn new(id: &str) -> Self {
        Gallery {
            state: LibraryState::new(id),
            search: SearchState::new(),
            rules: Vec::new(),
            advanced: None,
            filter: Filter::default(),
            order: Vec::new(),
            matches: None,
            only: None,
            query: None,
            query_fresh: false,
            awaiting: None,
            waiting: None,
            passing: None,
            passing_query: None,
            passing_awaiting: None,
            facets: None,
            typed: None,
            own_sort: None,
            resort: None,
            meta: super::metadata::MetaDrafts::default(),
            auto_advance: false,
            mode: ResultsMode::Thumbnails,
            versions: helios_template::VersionsShown::Badge,
            cells: LibraryState::new(id),
            list: ListState::new(),
            columns: Vec::new(),
            table: TableState::new(),
            table_store: None,
            results_changed: false,
            shown_per_row: None,
            explorer: super::explorer::Explorer::default(),
        }
    }

    /// How the Results show the photos, as the workspace keeps it: the
    /// zoom as the thumbnails' size in points (the grid keeps the size on
    /// a resize, `GridResize::FixedSize`: a wider view shows more
    /// columns), or the count per row of an older workspace while the
    /// grid has not turned it into a size yet.
    pub fn results(&self) -> ResultsDesc {
        let (per_row, size) = match self.state.zoom() {
            Zoom::PerRow(n) => (
                (n != grid::DEFAULT_PER_ROW).then(|| u16::try_from(n).unwrap_or(u16::MAX)),
                None,
            ),
            Zoom::Points(p) => (None, Some(p.round() as u16)),
        };
        ResultsDesc {
            mode: self.mode,
            per_row,
            size,
            columns: self.columns.clone(),
            versions: self.versions,
        }
    }

    /// Shows the photos as `results` says: thumbnails of its size in
    /// points (the default count's size at the view's width when it says
    /// nothing). An older workspace's count per row is handed to the
    /// grid, whose next pass turns it into the size it gave at the view's
    /// width; the same thumbnails show, so the workspace is not edited
    /// (an undo step nobody made) until the user zooms.
    pub fn set_results(&mut self, results: &ResultsDesc) {
        self.mode = results.mode;
        self.versions = results.versions;
        if self.columns != results.columns {
            self.columns.clone_from(&results.columns);
            self.table_store = None;
        }
        self.state.set_zoom(match (results.size, results.per_row) {
            (Some(points), _) => Zoom::Points(f32::from(points)),
            (None, Some(n)) => Zoom::PerRow(u32::from(n)),
            (None, None) => Zoom::default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Library view's gallery: a Results instance's id.
    const VIEW: &str = "helios.vault#2";

    #[test]
    fn each_window_draws_its_own_gallery() {
        // Separate filters and restrictions per view (owner, 2026-11-15):
        // the two hosts name different galleries.
        assert_ne!(GalleryOptions::FILTERS_PANEL.id, GalleryOptions::HOME.id);
        assert_eq!(GalleryOptions::FILTERS_PANEL.search, SearchMode::Compact);
        assert_eq!(GalleryOptions::HOME_FILTERS.search, SearchMode::Full);
        // Each host draws one part: the Filters and the Results are
        // panels of their own, never split by hand.
        for (filters, results) in [
            (GalleryOptions::FILTERS_PANEL, GalleryOptions::RESULTS_PANEL),
            (GalleryOptions::HOME_FILTERS, GalleryOptions::HOME),
            (GalleryOptions::VIEW_FILTERS, GalleryOptions::VIEW),
        ] {
            assert_eq!(filters.parts, Parts::Filters);
            assert_eq!(results.parts, Parts::Results);
            assert!(!results.has_search() && !results.has_sources());
        }
        assert!(!GalleryOptions::BARE.has_search());
        assert!(!GalleryOptions::BARE.has_sources());
    }

    /// The sources are an Explore panel of their own wherever one is
    /// paired: a Filters part drawing them under its facets moves the
    /// tree each time the facets' height changes. Only the Filters with
    /// no Explore instance yet (a Library view's, a commander pane's)
    /// keep them, and no new Filters may join that list.
    #[test]
    fn no_filters_with_an_explore_panel_draws_the_sources() {
        let filters = [
            ("main", GalleryOptions::FILTERS_PANEL),
            ("home", GalleryOptions::HOME_FILTERS),
            ("view", GalleryOptions::VIEW_FILTERS),
            ("pane", GalleryOptions::PANE_FILTERS),
        ];
        let without_explore = ["view", "pane"];
        for (name, options) in filters {
            assert_eq!(options.parts, Parts::Filters, "{name}");
            if without_explore.contains(&name) {
                assert_eq!(options.sources, SourcesPlace::Header, "{name}");
            } else {
                assert!(!options.has_sources(), "{name}'s Filters draw the sources");
            }
        }
    }

    #[test]
    fn an_old_workspace_s_scope_is_the_main_panel_s() {
        // Written before the views were apart: `library.collection` alone.
        let old: LibraryDesc =
            serde_json::from_value(serde_json::json!({ "collection": "test" })).unwrap();
        assert_eq!(
            view_of(Some(&old), MAIN_GALLERY).collection.as_deref(),
            Some("test")
        );
        assert!(view_of(Some(&old), VIEW).is_empty());

        // The window's scope goes under `views`, the panel's stays.
        let mut l = old.clone();
        let window = ViewDesc {
            folder: Some("/photos".into()),
            ..ViewDesc::default()
        };
        set_view(&mut l, VIEW, window.clone());
        assert_eq!(view_of(Some(&l), VIEW), window);
        assert_eq!(l.collection.as_deref(), Some("test"));
        set_view(&mut l, VIEW, ViewDesc::default());
        assert!(l.views.is_empty(), "an empty view is none at all");
        assert_eq!(l, old);
    }

    #[test]
    fn auto_advance_is_kept_per_view_and_an_old_workspace_shares_it() {
        // Written before each view had its own: every view takes it.
        let mut l: LibraryDesc = serde_json::from_value(
            serde_json::json!({ "auto_advance": true, "views": { (VIEW): { "folder": "/p" } } }),
        )
        .unwrap();
        assert!(auto_advance_of(Some(&l), MAIN_GALLERY));
        assert!(auto_advance_of(Some(&l), VIEW));
        // Off in the main view: the view kept keeps its on.
        set_auto_advance(&mut l, MAIN_GALLERY, false);
        assert!(!auto_advance_of(Some(&l), MAIN_GALLERY));
        assert!(auto_advance_of(Some(&l), VIEW));
        // Off in the view too: nothing of its own left to keep.
        set_auto_advance(&mut l, VIEW, false);
        assert!(!auto_advance_of(Some(&l), VIEW));
        assert_eq!(l.views[VIEW].auto_advance, None);
    }
}
