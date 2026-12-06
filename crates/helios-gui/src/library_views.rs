//! Several Library views: the Results panel (`helios.vault`) opens as
//! many times as asked, as egui-pop panel instances (`helios.vault#2`,
//! `helios.vault#3`…). Each new one is a Library view of its own, as a
//! catalogue app's contact sheets are: its own gallery (the gallery id is
//! the instance's id), its own filter and cursor. It draws its photos
//! alone: its Filters, and for the Library window's home view its
//! Explore and its Photo details (the Metadata panel), are panel
//! instances of their own paired with it ([`companions`]), placed by the
//! workbench beside it; a view kept from before they were (0.95, and
//! before the home view's Explore) has them opened at its first draw.
//! Moving in one never moves another, unless it is linked: a linked
//! view ([`LINK_COMMAND`], the link drop-down in its bar) takes the
//! selection and cursor of the display it follows each time they change,
//! through the `photo-in-view` contract ([`crate::panel_contracts`]):
//! pinned to the main view or another view, or following the last
//! focused display; unlinked, it keeps its own.
//!
//! The main explorer (`helios.filters` + `helios.vault`, the gallery
//! `main`) stays as it was.
//!
//! **Kept.** Each view's filter (folder and album included: they are
//! terms of it), cursor and how its results show are the instance's
//! payload ([`ViewState`]), which egui-pop keeps in the layout. The
//! layout is saved with the workspace (its layout copy) and at quit, so
//! a restart gives each view back as it was. The main explorer's
//! selection and cursor go the same way: the main Results panel's
//! payload (instance 1 of `helios.vault`). Closing a view drops it and
//! its payload; the other views keep theirs. A view's state is view
//! state, never an undo step, and opening or closing one is layout.
//!
//! **Sorted per pane.** Each view, the main one included, may be sorted
//! apart ([`SET_COMMAND`]'s `sort`, a header click in its details): its
//! own sort is kept with the rest of its state, so a remodelled desk
//! gives each pane its sort back after a restart; a view closed drops
//! it. A view without one shows the library's sort (`library.sort`).
//!
//! **On the bus.** A view opens through `pop.panel.open` (`instance:
//! "new"`), as the View menu's "New Library" does; an agent runs
//! [`OPEN_COMMAND`] or [`CLOSE_COMMAND`].
//!
//! **Quick-collection panels.** A view may show a quick collection
//! ([`QUICK_OPEN_COMMAND`], a quick collection's "Open in a panel"): its
//! source is that collection (its filter is `collection:<id>`, kept with
//! the rest of its state), its tab is titled with the collection's name,
//! its grid has no search, and the whole panel takes dropped photos. Photos dragged from one quick collection to
//! another move (`library.quick.move`); with Ctrl they are copied
//! (`library.quick.add`); from anywhere else they are added. As many
//! can be open as wanted, each with its own cursor, so sorting between
//! them ("this one I like, this one less") moves no other view's.
//!
//! **The culling strip.** A view may be laid out in one row
//! ([`OPEN_COMMAND`] with `strip: true`, placed under Compare by
//! default): a filmstrip of its own, linked to the main view when it
//! opens (its link toggle unlinks it). The arrows move its cursor, and
//! Space adds the photo under it to the comparison, or takes it out
//! when it is compared (`compare.add`, `compare.remove`). Its layout is
//! kept with the rest of its state.

use std::collections::{BTreeMap, HashMap};

use egui::Ui;
use egui_pop::api::AppHandle;
use egui_pop::api::bus::{OpenPlace, PanelOpenAsk};
use egui_pop::model::ids::PanelId;
use egui_pop::views::library::filter::Filter;
use helios_template::ResultsDesc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::library::{
    DETAILS_PANEL, EXPLORE_PANEL, FILTERS_PANEL, GalleryOptions, Library, RESULTS_PANEL,
};
use crate::panel_contracts::{Board, Followed, Link, PHOTO_IN_VIEW};

/// Opens a new Library view (`place`: `last`, the default, `here` or an
/// area's name); answers its id (`view`). With `strip: true`, the view
/// is the culling strip: one row, linked to the main view, under
/// Compare (`bottom`) unless `place` says otherwise.
pub const OPEN_COMMAND: &str = "library.view.open";

/// Closes a Library view (`view`: its id, `helios.vault#<n>`); the
/// others keep their filter and cursor.
pub const CLOSE_COMMAND: &str = "library.view.close";

/// Opens a quick collection (`id`; none: the target) in a panel of its
/// own (`place`: `last`, the default, `here` or an area's name); answers
/// its id (`view`).
pub const QUICK_OPEN_COMMAND: &str = "library.quick.open";

/// Says a Library view's selection and cursor (`view`: its id,
/// `helios.vault#<n>`, or `main`; none: every view, the main one
/// first): `{ "view", "selection", "cursor" }`, or `{ "views": [...] }`.
/// What is kept with the layout reads back the same after a restart.
pub const SELECTION_COMMAND: &str = "library.view.selection";

/// Links a Library view to another display's photo in view, or unlinks
/// it (`view`: its id). `provider` says whom it follows: `main` (the main
/// view), another view's id (pinned to it), `focus` (the last focused
/// display, principle 8's default link) or null (its own selection);
/// without `provider`, `linked` (true or false, none: the other way
/// round) links it to the main view or unlinks it. A linked view takes
/// its provider's selection and cursor each time they change; an
/// unlinked one keeps its own. Kept with the view. Answers
/// `{ "view", "linked", "provider" }`.
pub const LINK_COMMAND: &str = "library.view.link";

/// Sets how a pane of the Library shows its photos (`pane`, or its
/// older name `view`: the pane's id, `helios.vault#<n>`, or `main`;
/// none: the pane the user works in): `mode` (`thumbnails`, `list` or
/// `details`, the view menu's choice) and `sort` (`name`, `-name` for
/// descending, or `{ "by", "descending" }`), each that pane's alone and
/// kept with it in the layout. A sort by import or edit time, which the
/// vault reads, sorts the library (`library.sort`) and that pane follows
/// it. `versions` (`badge`, the default, or `cells`) shows a photo's
/// versions counted on its one cell, or each as a cell of its own (L-C5),
/// kept with the pane the same way. Answers `{ "view", "mode", "sort":
/// { "by", "descending" }, "versions" }`.
pub const SET_COMMAND: &str = "library.view.set";

/// What a view linked by `linked: true` follows: the main view.
const LINKED_TO: &str = "main";
/// What a view following the last focused display keeps as its link.
const FOLLOW_FOCUS: &str = "focus";

/// The contract link a view's kept `link` says: `main` and a view's id
/// pin it, `focus` follows the focus; none: it keeps its own.
fn link_of(link: Option<&str>) -> Option<Link> {
    match link? {
        FOLLOW_FOCUS => Some(Link::Focus),
        LINKED_TO => Some(Link::Pinned(RESULTS_PANEL.to_string())),
        view => Some(Link::Pinned(view.to_string())),
    }
}

/// The gallery a display of the Library draws: the main Results the
/// main gallery, a Library view its own (its id).
pub fn gallery_of(provider: &str) -> &str {
    if provider == RESULTS_PANEL {
        crate::library::MAIN_GALLERY
    } else {
        provider
    }
}

/// What a display publishes for the `photo-in-view` contract: the photo
/// under the cursor of `gallery` and its selection.
pub fn photo_in_view(library: &mut Library, gallery: &str) -> Value {
    let kept = library.with_gallery(gallery, |lib| Kept::of(lib));
    json!({ "photo": kept.cursor, "selection": kept.selection })
}

/// What a Library view keeps: its instance's payload.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    /// Its filter, the folder and album it is scoped to included.
    #[serde(skip_serializing_if = "Filter::is_empty")]
    pub filter: Filter,
    /// The photo under its cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// The photos selected in it, in order, when more than the one under
    /// its cursor (a lone cursor is its own selection).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<String>,
    /// How its results show, when not the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<ResultsDesc>,
    /// The quick collection it shows, for a quick-collection panel: its
    /// source, the filter scoped to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick: Option<String>,
    /// Whom it follows, when linked: `main`, another view's id (pinned)
    /// or `focus` (the last focused display).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Laid out in one row: the culling strip.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strip: bool,
    /// A commander's pane (the Compare panes template's second grid):
    /// its photos alone, the core of a topology of its own, its Filters a
    /// Filters instance paired with it ([`companions`]); the Photo
    /// details follow it while it is the pane in use. A pane kept from
    /// before it had its own Filters (its topology driven by the main
    /// window's Explore and Filters) is paired at its first draw.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pane: bool,
    /// The Library window's home view: the Results instance its window
    /// opens with, docked in its centre, its Explore, Filters and Photo
    /// details instances paired with it, the core of the window's
    /// topology wherever it is moved to.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    /// What its left panel shows, when not the virtual folders.
    #[serde(skip_serializing_if = "crate::library::explorer::Explorer::is_default")]
    pub explorer: crate::library::explorer::Explorer,
    /// Its own sort, when sorted apart from the library
    /// ([`SET_COMMAND`]'s `sort`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<helios_template::SortDesc>,
    /// The panels paired with it, by panel (`helios.filters`): the
    /// instance opened for it (`helios.filters#2`), kept once opened, so
    /// one the user closes stays closed. A view kept without one (a
    /// workspace written before the views' Filters were panels of their
    /// own) has it opened at its first draw ([`companions`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub companions: BTreeMap<String, String>,
}

/// A pane's own sort as its state keeps it.
fn sort_kept(order: Option<helios_vault::Order>) -> Option<helios_template::SortDesc> {
    order.map(|o| helios_template::SortDesc {
        by: o.by.name().into(),
        descending: o.descending,
    })
}

/// A pane's own sort from its kept state (none for a sort not known).
fn sort_read(desc: Option<&helios_template::SortDesc>) -> Option<helios_vault::Order> {
    let d = desc?;
    Some(helios_vault::Order {
        by: helios_vault::Sort::parse(&d.by)?,
        descending: d.descending,
    })
}

impl ViewState {
    /// A quick-collection panel's state: the collection `id` its source.
    pub fn of_quick(id: &str) -> ViewState {
        ViewState {
            filter: crate::library::with_facet_term(
                &Filter::default(),
                &format!("collection:{}", crate::library::quoted(id)),
            ),
            quick: Some(id.to_string()),
            ..ViewState::default()
        }
    }
}

/// Whether `id` is a Library view opened as another Results instance
/// (not the main explorer's Results).
pub fn is_view(id: &str) -> bool {
    id != RESULTS_PANEL && crate::library::gallery_of(id).as_deref() == Some(id)
}

/// The Library views open now, the main explorer's Results left out.
pub fn open_views(app: &AppHandle) -> Vec<String> {
    let kind = PanelId::from_static(RESULTS_PANEL);
    app.panel_instances(&kind)
        .into_iter()
        .map(|p| p.to_string())
        .filter(|p| is_view(p))
        .collect()
}

/// Opens a new Library view at `place` through `pop.panel.open`; its id,
/// or `None` while the workbench queued the ask (asked while drawing).
pub fn open(app: &AppHandle, place: OpenPlace, owner: &str) -> Result<Option<String>, String> {
    let before = open_views(app);
    app.open_panel(PanelOpenAsk::new(RESULTS_PANEL, place, owner).instance("new"))?;
    Ok(open_views(app).into_iter().find(|v| !before.contains(v)))
}

/// The gallery a command's `view` names: `main` (or the main Results'
/// id) for the main view, a Library view's id, none: `focused`.
pub fn gallery_arg(app: &AppHandle, args: &Value, focused: &str) -> Result<String, String> {
    let view = match args.get("view") {
        None | Some(Value::Null) => return Ok(focused.to_string()),
        Some(Value::String(v)) => v.as_str(),
        Some(v) => return Err(format!("`view`: {v} is not a Library view's id")),
    };
    if view == LINKED_TO || view == RESULTS_PANEL {
        return Ok(crate::library::MAIN_GALLERY.to_string());
    }
    if !open_views(app).iter().any(|v| v == view) {
        return Err(format!(
            "`view`: no Library view `{view}` is open (`main` or `{RESULTS_PANEL}#<n>`)"
        ));
    }
    Ok(view.to_string())
}

/// The sort a command's `sort` names, as `library.sort`'s arguments:
/// `name`, `-name` (descending) or `{ "by", "descending" }`.
pub fn sort_arg(sort: &Value) -> Result<Value, String> {
    match sort {
        Value::String(s) => {
            let (by, descending) = match s.strip_prefix('-') {
                Some(by) => (by, true),
                None => (s.as_str(), false),
            };
            Ok(json!({ "by": by, "descending": descending }))
        }
        Value::Object(o) if o.get("by").is_some_and(Value::is_string) => Ok(json!({
            "by": o["by"],
            "descending": o.get("descending").cloned().unwrap_or(Value::Bool(false)),
        })),
        other => Err(format!(
            "`sort`: {other} is not a sort (`name`, `-name` or {{ \"by\", \"descending\" }})"
        )),
    }
}

/// A command's arguments with its `pane` read as `view` (the pane's id,
/// [`SET_COMMAND`]'s newer name for it); both given must agree.
pub fn pane_as_view(args: &Value) -> Result<Value, String> {
    let pane = args.get("pane").filter(|p| !p.is_null());
    let view = args.get("view").filter(|v| !v.is_null());
    let mut out = args.clone();
    match (pane, view) {
        (Some(p), Some(v)) if p != v => Err(format!(
            "`pane` {p} and `view` {v} name two panes: give one"
        )),
        (Some(p), _) => {
            if let Some(o) = out.as_object_mut() {
                o.insert("view".into(), p.clone());
                o.remove("pane");
            }
            Ok(out)
        }
        _ => Ok(out),
    }
}

/// The sort a command's `sort` names ([`sort_arg`]) as an order: by one
/// of the library's sorts, or by focus.
pub fn order_of(sort: &Value) -> Result<helios_vault::Order, String> {
    let name = sort["by"].as_str().unwrap_or_default();
    let by = helios_vault::Sort::parse(name)
        .filter(|s| {
            helios_template::format::SORTS.contains(&s.name()) || *s == helios_vault::Sort::Focus
        })
        .ok_or_else(|| {
            format!(
                "`sort`: `{name}` is not one of {}, focus",
                helios_template::format::SORTS.join(", ")
            )
        })?;
    let descending = match &sort["descending"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        v => return Err(format!("`descending`: {v} is not true or false")),
    };
    Ok(helios_vault::Order { by, descending })
}

/// The place a command's `place` names (`fallback` when none).
fn place_or(args: &Value, fallback: OpenPlace) -> Result<OpenPlace, String> {
    match args.get("place").filter(|p| !p.is_null()) {
        None => Ok(fallback),
        Some(p) => {
            let name = p.as_str().ok_or("`place`: not a place's name")?;
            OpenPlace::parse(name)
                .ok_or_else(|| format!("`place`: no place `{name}` (`last`, `here` or an area)"))
        }
    }
}

/// The place a command's `place` names (`last` when none).
fn place_arg(args: &Value) -> Result<OpenPlace, String> {
    place_or(args, OpenPlace::Last)
}

/// What [`OPEN_COMMAND`] does: `{ "view": <id> }` (and `"strip": true`
/// for the culling strip).
pub fn open_command(app: &AppHandle, args: &Value) -> Result<Value, String> {
    let strip = match args.get("strip") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(v) => return Err(format!("`strip`: {v} is not true or false")),
    };
    if !strip {
        return match open(app, place_arg(args)?, OPEN_COMMAND)? {
            Some(view) => Ok(json!({ "view": view })),
            None => Ok(json!({ "queued": true })),
        };
    }
    let under = OpenPlace::parse("bottom").unwrap_or(OpenPlace::Last);
    let Some(view) = open(app, place_or(args, under)?, OPEN_COMMAND)? else {
        // Asked while drawing (a menu's entry): the workbench opens the
        // view next frame, and its first draw makes it the strip.
        app.egui()
            .data_mut(|d| d.insert_temp(strip_pending_id(), true));
        return Ok(json!({ "queued": true, "strip": true }));
    };
    let id = PanelId::new(&view).map_err(|e| e.to_string())?;
    app.set_instance_payload(&id, strip_state())?;
    Ok(json!({ "view": view, "strip": true }))
}

/// Where a strip asked while drawing waits for its view to open.
fn strip_pending_id() -> egui::Id {
    egui::Id::unique("helios.library.strip.pending")
}

/// Where a home view's Explore just paired waits to be laid out above
/// its Filters ([`place_explore`]).
fn explore_pending_id() -> egui::Id {
    egui::Id::unique("helios.library.explore.pending")
}

/// Lays out the home views' Explore instances paired since the last call
/// above their Filters, once each, after the drawing (a layout is not
/// changed while its areas draw): the Explore and the Filters both in
/// view, each with its own scroll, so the facets' height never moves the
/// tree. An Explore the user already moved away from its Filters' tabs
/// stays where it is. Whether the layout changed.
pub fn place_explore(app: &AppHandle, ctx: &egui::Context) -> bool {
    let pending: Vec<String> = ctx
        .data_mut(|d| d.remove_temp::<Vec<String>>(explore_pending_id()))
        .unwrap_or_default();
    if pending.is_empty() {
        return false;
    }
    let mut layout = app.layout();
    let mut changed = false;
    for explore in pending {
        let Ok(explore) = PanelId::new(&explore) else {
            continue;
        };
        let Some(Serves::View(view)) = companion_view(app, &explore) else {
            continue;
        };
        let Ok(view_id) = PanelId::new(&view) else {
            continue;
        };
        let state: ViewState =
            serde_json::from_value(app.instance_payload(&view_id)).unwrap_or_default();
        let Some(filters) = state
            .companions
            .get(FILTERS_PANEL)
            .and_then(|f| PanelId::new(f).ok())
        else {
            continue;
        };
        changed |= split_explore(&mut layout, &explore, &filters);
    }
    if changed {
        for note in app.set_layout(layout) {
            log::info!(target: "helios", "the Library window's Explore placed: {note}");
        }
    }
    changed
}

/// Takes `explore` out of the tab group it shares with `filters` and
/// puts it above that group, split at the main window's share
/// ([`crate::workbench::explore_share`]), in whichever
/// window's areas the group is. Whether it did: not when the two are in
/// different groups.
pub fn split_explore(
    layout: &mut egui_pop::model::layout::Layout,
    explore: &PanelId,
    filters: &PanelId,
) -> bool {
    use egui_pop::model::layout::Node;
    fn split(node: &mut Node, explore: &PanelId, filters: &PanelId) -> bool {
        match node {
            Node::Tabs { panels, active } => {
                if !(panels.contains(explore) && panels.contains(filters)) {
                    return false;
                }
                let shown = panels.get(*active).filter(|p| *p != explore).cloned();
                panels.retain(|p| p != explore);
                let shown = shown
                    .and_then(|s| panels.iter().position(|p| *p == s))
                    .or_else(|| panels.iter().position(|p| p == filters))
                    .unwrap_or(0);
                let rest = Node::Tabs {
                    panels: std::mem::take(panels),
                    active: shown,
                };
                *node = Node::Split {
                    vertical: true,
                    ratio: crate::workbench::explore_share(),
                    a: Box::new(Node::tab(explore.clone())),
                    b: Box::new(rest),
                };
                true
            }
            Node::Split { a, b, .. } => split(a, explore, filters) || split(b, explore, filters),
            Node::Grid { children, .. } => children.iter_mut().any(|c| split(c, explore, filters)),
        }
    }
    layout
        .windows
        .iter_mut()
        .flat_map(|w| w.areas.iter_mut())
        .chain(layout.areas.iter_mut())
        .any(|(_, node)| split(node, explore, filters))
}

/// What a culling strip keeps when it opens: one row, linked to the
/// main view.
pub fn strip_state() -> Value {
    let state = ViewState {
        strip: true,
        link: Some(LINKED_TO.to_string()),
        ..ViewState::default()
    };
    serde_json::to_value(state).unwrap_or(Value::Null)
}

/// The Compare panes template's second grid
/// (`layouts/compare-panes.json`): the Results panel's second instance.
pub const SECOND_PANE: &str = "helios.vault#2";

/// The second grid's Filters in the Compare panes template: a Filters
/// instance paired with it ([`companions`]), the navigator of its
/// topology.
pub const SECOND_PANE_FILTERS: &str = "helios.filters#2";

/// What the Compare panes template's second grid keeps when it opens:
/// a commander's pane ([`ViewState::pane`]), paired with its Filters
/// ([`SECOND_PANE_FILTERS`]).
pub fn pane_state() -> Value {
    let state = ViewState {
        pane: true,
        companions: [(FILTERS_PANEL.to_string(), SECOND_PANE_FILTERS.to_string())].into(),
        ..ViewState::default()
    };
    serde_json::to_value(state).unwrap_or(Value::Null)
}

/// What the second grid's Filters keep when the template opens them:
/// the grid they serve.
pub fn pane_filters_state() -> Value {
    let state = CompanionState {
        view: Some(SECOND_PANE.to_string()),
    };
    serde_json::to_value(state).unwrap_or(Value::Null)
}

/// Whether the open view `view` is a commander's pane
/// ([`ViewState::pane`]).
pub fn is_pane(app: &AppHandle, view: &str) -> bool {
    PanelId::new(view).is_ok_and(|id| {
        app.instance_payload(&id)
            .get("pane")
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// The Compare panes template's second pane's tab title.
pub fn pane_title() -> helios_core::Message {
    helios_core::Message::new("gui-library-pane-second", "Second pane")
}

/// The Library window's home views open now ([`ViewState::home`]),
/// wherever they are docked.
pub fn home_views(app: &AppHandle) -> Vec<String> {
    open_views(app)
        .into_iter()
        .filter(|v| {
            PanelId::new(v).is_ok_and(|id| {
                app.instance_payload(&id)
                    .get("home")
                    .and_then(Value::as_bool)
                    == Some(true)
            })
        })
        .collect()
}

/// What a new home view keeps when it opens: the Library window's view
/// as a workspace written before the home view kept it
/// (`library.views.window`: its search, folder, album and how its
/// results show), read into a gallery of its own, so a Library window
/// saved before keeps its scope (the migration of that entry).
pub fn home_state(library: &mut Library, old: Option<&helios_template::ViewDesc>) -> Value {
    let mut state = ViewState {
        home: true,
        ..ViewState::default()
    };
    if let Some(view) = old.filter(|v| !v.is_empty()) {
        // A scratch gallery reads it as the Library reads a view.
        let scratch = "helios.library.home.migrated";
        library.forget_gallery(scratch);
        library.with_gallery(scratch, |lib| {
            if let Some(q) = &view.query {
                lib.set_filter(crate::library::filter_of(q));
            }
            if let Some(folder) = &view.folder {
                lib.set_folder(Some(folder));
            }
            if let Some(collection) = &view.collection {
                lib.set_collection(Some(collection));
            }
            state.filter = lib.filter().clone();
        });
        library.forget_gallery(scratch);
        state.results = view
            .results
            .clone()
            .filter(|r| *r != ResultsDesc::default());
    }
    serde_json::to_value(state).unwrap_or(Value::Null)
}

/// Asks a new Results instance in the Library window `window`'s centre:
/// the views open before the ask, to tell the new one once it opens
/// ([`make_home`]; the workbench may queue the ask to its next frame).
pub fn open_home(app: &AppHandle, window: &str) -> Result<Vec<String>, String> {
    let before = open_views(app);
    let centre = OpenPlace::Area(egui_pop::model::panels::Area::Center);
    app.open_panel(
        PanelOpenAsk::new(RESULTS_PANEL, centre, "helios.library.window")
            .instance("new")
            .origin(window),
    )?;
    Ok(before)
}

/// The view opened since `before` ([`open_home`]) made a home view
/// keeping `state` ([`home_state`]): its id, or `None` while it has not
/// opened yet.
pub fn make_home(app: &AppHandle, before: &[String], state: &Value) -> Option<String> {
    let view = open_views(app).into_iter().find(|v| !before.contains(v))?;
    let id = PanelId::new(&view).ok()?;
    if let Err(e) = app.set_instance_payload(&id, state.clone()) {
        log::warn!(target: "helios", "library view {view}: not made the home view: {e}");
    }
    Some(view)
}

/// The culling strip's tab title, the words of its View menu entry
/// (View > Culling strip).
pub fn strip_title() -> helios_core::Message {
    helios_core::Message::new("gui-view-culling-strip", "Culling strip")
}

/// The culling strip the default Compare layout opens under Compare
/// (`layouts/compare.json`): the Results panel's second instance, the
/// first view after the main explorer's.
pub const DEFAULT_STRIP: &str = "helios.vault#2";

/// The culling strips open now.
pub fn open_strips(app: &AppHandle) -> Vec<String> {
    open_views(app)
        .into_iter()
        .filter(|v| {
            PanelId::new(v).is_ok_and(|id| {
                app.instance_payload(&id)
                    .get("strip")
                    .and_then(Value::as_bool)
                    == Some(true)
            })
        })
        .collect()
}

/// What [`QUICK_OPEN_COMMAND`] does for the quick collection `quick`
/// (the caller checked it exists): a new view whose source it is,
/// `{ "view": <id>, "id": <quick> }`.
pub fn open_quick_command(app: &AppHandle, args: &Value, quick: &str) -> Result<Value, String> {
    let Some(view) = open(app, place_arg(args)?, QUICK_OPEN_COMMAND)? else {
        return Err("the panel could not open now: ask again".into());
    };
    let id = PanelId::new(&view).map_err(|e| e.to_string())?;
    let state = serde_json::to_value(ViewState::of_quick(quick)).map_err(|e| e.to_string())?;
    app.set_instance_payload(&id, state)?;
    Ok(json!({ "view": view, "id": quick }))
}

/// The quick-collection panels open now, each with the quick collection
/// it shows.
pub fn quick_views(app: &AppHandle) -> Vec<(String, String)> {
    open_views(app)
        .into_iter()
        .filter_map(|v| {
            let id = PanelId::new(&v).ok()?;
            let state: ViewState = serde_json::from_value(app.instance_payload(&id)).ok()?;
            Some((v, state.quick?))
        })
        .collect()
}

/// What [`CLOSE_COMMAND`] does: closes the view `view` (egui-pop's
/// `workbench.hide` step, as its tab's close button), its payload
/// dropped with it.
pub fn close_command(app: &AppHandle, args: &Value) -> Result<Value, String> {
    let view = args
        .get("view")
        .and_then(Value::as_str)
        .ok_or("`view`: a Library view's id (`helios.vault#<n>`) is missing")?;
    if !is_view(view) {
        return Err(format!(
            "`view`: `{view}` is not a Library view opened as another (`{RESULTS_PANEL}#<n>`)"
        ));
    }
    if !open_views(app).iter().any(|v| v == view) {
        return Err(format!("`view`: no Library view `{view}` is open"));
    }
    let id = PanelId::new(view).map_err(|e| e.to_string())?;
    match app.change_workbench(egui_pop::api::workbench::Change::Hide(id)) {
        Some(egui_pop::api::steps::Outcome::Done(Err(e))) => Err(e),
        Some(egui_pop::api::steps::Outcome::Vetoed { by, reason }) => {
            Err(format!("stopped by `{by}`: {reason}"))
        }
        _ => Ok(json!({ "view": view, "closed": true })),
    }
}

/// What a Library view drawing its photos alone is, for its pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pairs {
    /// A view opened as another (View › New Library).
    View,
    /// The Library window's home view ([`ViewState::home`]).
    Home,
    /// A commander's pane ([`ViewState::pane`]): the second topology of
    /// the Compare panes template.
    Pane,
}

/// The panels a Library view drawing its photos alone is paired with,
/// each an instance of its own placed by the workbench beside it, never
/// a part the view splits off by hand: its Filters on the start side,
/// and for the Library window's home view its Photo details (the
/// Metadata panel) on the end side and its Explore above its Filters, as
/// the main window has them ([`place_explore`]). The Explore comes last,
/// so a home view kept from before it (its Filters and Photo details
/// paired already) gets it once, beside its Filters. A commander's pane has its Filters
/// on the end side, across from the main grid's: the two topologies of
/// the Compare panes template, each its navigator and its display, as a
/// two-pane file manager's sides. A quick collection and a culling strip
/// have none (their source is given them).
pub fn companions(kind: Pairs) -> &'static [(&'static str, egui_pop::model::panels::Area)] {
    use egui_pop::model::panels::Area;
    match kind {
        Pairs::Home => &[
            (FILTERS_PANEL, Area::StartSide),
            (DETAILS_PANEL, Area::EndSide),
            (EXPLORE_PANEL, Area::StartSide),
        ],
        Pairs::Pane => &[(FILTERS_PANEL, Area::EndSide)],
        Pairs::View => &[(FILTERS_PANEL, Area::StartSide)],
    }
}

/// What a panel paired with a Library view keeps: its instance's payload.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionState {
    /// The view whose gallery it filters or inspects (`helios.vault#2`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
}

/// The open instances of `panel` (`<panel>#<n>`), the panel itself left
/// out.
fn instances_of(app: &AppHandle, panel: &str) -> Vec<String> {
    let Ok(kind) = PanelId::new(panel) else {
        return Vec::new();
    };
    app.panel_instances(&kind)
        .into_iter()
        .filter(PanelId::is_instance)
        .map(|p| p.to_string())
        .collect()
}

/// The window holding the panel `id`: an application window's id when
/// docked in its own areas, else the main window's.
fn window_holding(app: &AppHandle, id: &str) -> String {
    let layout = app.layout();
    PanelId::new(id)
        .ok()
        .and_then(|p| layout.window_place(&p).map(|(w, _)| w.to_string()))
        .unwrap_or_else(|| crate::studio_topologies::MAIN_WINDOW.to_string())
}

/// What an instance of a panel paired with views (a Filters or Photo
/// details instance) serves: `None` for the panel itself, which serves
/// the pane in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serves {
    /// The open view it is paired with.
    View(String),
    /// Its view was closed.
    Closed,
    /// No view (just opened, its pairing not told yet, or opened alone
    /// from a tab bar's "+"): it draws nothing of the main gallery's, so
    /// two of its widgets never share one id.
    Nothing,
}

/// The view an instance paired with a view serves ([`Serves`]); `None`
/// for the panel itself.
pub fn companion_view(app: &AppHandle, id: &PanelId) -> Option<Serves> {
    if !id.is_instance() {
        return None;
    }
    let state: CompanionState =
        serde_json::from_value(app.instance_payload(id)).unwrap_or_default();
    Some(match state.view {
        None => Serves::Nothing,
        Some(view) if open_views(app).contains(&view) => Serves::View(view),
        Some(_) => Serves::Closed,
    })
}

/// Whether the open view `view` is the Library window's home view.
pub fn is_home_view(app: &AppHandle, view: &str) -> bool {
    PanelId::new(view).is_ok_and(|id| {
        app.instance_payload(&id)
            .get("home")
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// Draws a Filters, Explore or Photo details instance (`id`): paired with a view,
/// that view's gallery ([`CompanionState`]); its view closed or none, a
/// word saying so. Answers whether it drew (false for the panel itself,
/// which draws the pane in use).
pub fn draw_companion(ui: &mut Ui, app: &AppHandle, id: &PanelId, library: &mut Library) -> bool {
    use egui_pop::core::ui::UiPop as _;
    let kind = id.kind();
    let say = |ui: &mut Ui, m: helios_core::Message| {
        let said = crate::i18n::text(ui.ctx(), m);
        ui.muted(said);
    };
    match companion_view(app, id) {
        None => return false,
        Some(Serves::Closed) => say(
            ui,
            helios_core::Message::new("gui-library-companion-closed", "Its Library view is closed"),
        ),
        Some(Serves::Nothing) => say(
            ui,
            helios_core::Message::new("gui-library-companion-none", "Paired with no Library view"),
        ),
        Some(Serves::View(view)) => {
            if kind.as_str() == FILTERS_PANEL {
                let options = if is_home_view(app, &view) {
                    GalleryOptions::HOME_FILTERS
                } else if is_pane(app, &view) {
                    GalleryOptions::PANE_FILTERS
                } else {
                    GalleryOptions::VIEW_FILTERS
                };
                library.show_as(ui, &options, &view);
            } else if kind.as_str() == EXPLORE_PANEL {
                library.explore_of(ui, &view);
            } else {
                library.details_of(ui, &view);
            }
        }
    }
    true
}

/// A paired panel asked for a view, not open yet: the workbench opens it
/// at its frame's end when asked while the areas are drawn.
#[derive(Debug)]
struct Pairing {
    view: String,
    panel: &'static str,
    /// The panel's instances open before the ask, to tell the new one.
    before: Vec<String>,
    /// The frames waited: past a few, the ask is given up.
    frames: u8,
}

/// The Library views' drawing: each instance's gallery made from its
/// payload the first time it is drawn (new, restored or reopened), and
/// its payload written when its filter, cursor or results change.
#[derive(Default)]
pub struct Views {
    /// Each view's payload as last read or written: one that differs was
    /// set from outside (a restored layout, a reopened view).
    seen: HashMap<String, Value>,
    /// A selection and cursor given back before the photos are read.
    pending: HashMap<String, Kept>,
    /// The quick collection each quick-collection panel shows.
    quick: HashMap<String, String>,
    /// The views laid out in one row (culling strips).
    strips: std::collections::HashSet<String>,
    /// The commander's panes ([`ViewState::pane`]).
    panes: std::collections::HashSet<String>,
    /// The Library window's home views ([`ViewState::home`]).
    homes: std::collections::HashSet<String>,
    /// The tab title last given to each quick-collection panel: its
    /// collection's name, given again only when it changes.
    titled: HashMap<String, String>,
    /// The main view's selection and cursor last given to each linked
    /// view: given again only when they change.
    followed: HashMap<String, Kept>,
    /// The main view's payload as last read or written.
    main_seen: Option<Value>,
    /// The main view's selection and cursor given back before the
    /// photos are read.
    main_pending: Option<Kept>,
    /// Each view's paired panels ([`ViewState::companions`]).
    companions: HashMap<String, BTreeMap<String, String>>,
    /// The paired panel asked and not open yet: one at a time.
    pairing: Option<Pairing>,
}

/// A payload without its link: what restoring a view looks at (a link
/// turned on or off restores nothing).
fn unlinked(payload: &Value) -> Value {
    let mut p = payload.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("link");
    }
    p
}

impl Views {
    /// Whether the view `id` is a home view of the Library window
    /// ([`ViewState::home`]), as last drawn.
    pub fn is_home(&self, id: &str) -> bool {
        self.homes.contains(id)
    }

    /// Draws the Library view `id` in `ui`; `compared`: the photos the
    /// comparison holds, for a culling strip's Space.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        app: &AppHandle,
        id: &PanelId,
        library: &mut Library,
        compared: &[String],
        board: &mut Board,
    ) {
        let key = id.as_str();
        // The views closed since: their galleries go.
        let open = open_views(app);
        let closed: Vec<String> = self
            .seen
            .keys()
            .filter(|k| !open.contains(k))
            .cloned()
            .collect();
        for k in closed {
            // Its paired panels go with it.
            for instance in self.companions.remove(&k).unwrap_or_default().into_values() {
                if let Ok(c) = PanelId::new(&instance)
                    && app.panel_instances(&c.kind()).contains(&c)
                {
                    app.change_workbench(egui_pop::api::workbench::Change::Hide(c));
                }
            }
            self.seen.remove(&k);
            self.pending.remove(&k);
            self.quick.remove(&k);
            self.strips.remove(&k);
            self.panes.remove(&k);
            self.homes.remove(&k);
            self.titled.remove(&k);
            self.followed.remove(&k);
            board.drop_consumer(&k);
            library.forget_gallery(&k);
        }
        let mut payload = app.instance_payload(id);
        // A strip asked while drawing: the first new view drawn is it.
        if payload.is_null()
            && !self.seen.contains_key(key)
            && ui
                .ctx()
                .data_mut(|d| d.remove_temp::<bool>(strip_pending_id()))
                .unwrap_or(false)
        {
            payload = strip_state();
            if let Err(e) = app.set_instance_payload(id, payload.clone()) {
                log::warn!(target: "helios", "library view {key}: not made the strip: {e}");
            }
        }

        if self.seen.get(key).map(unlinked) != Some(unlinked(&payload)) {
            self.restore(key, &payload, library);
        }
        self.pair(ui.ctx(), app, key);
        // Its link: the provider of the photo in view it follows, read
        // from what that provider published (principle 8).
        let link = payload
            .get("link")
            .and_then(Value::as_str)
            .map(String::from);
        let followed = if let Some(l) = link_of(link.as_deref()) {
            Some(board.follow(key, PHOTO_IN_VIEW, &l))
        } else {
            board.drop_consumer(key);
            None
        };
        let given = followed
            .as_ref()
            .and_then(|f| f.provider.as_deref())
            .and_then(|p| board.read(p, PHOTO_IN_VIEW))
            .map(Kept::from_contract);
        if let Some(given) = given {
            if self.followed.get(key) != Some(&given) {
                library.with_gallery(key, |lib| given.apply(lib));
                self.pending.remove(key);
                self.followed.insert(key.to_string(), given);
            }
        } else {
            self.followed.remove(key);
        }
        if let Some(kept) = self.pending.get(key).cloned()
            && kept.ready(library)
        {
            library.with_gallery(key, |lib| kept.apply(lib));
            self.pending.remove(key);
        }
        if !self.quick.contains_key(key) {
            let others: Vec<String> = board
                .open()
                .iter()
                .filter(|p| p.as_str() != key)
                .cloned()
                .collect();
            link_choice(ui, id, link.as_deref(), followed.as_ref(), &others);
        }
        match self.quick.get(key).cloned() {
            Some(quick) => {
                let rect = ui.max_rect();
                if let Some(name) = quick_header(ui, library, &quick) {
                    self.retitle(app, id, name);
                }
                library.show_as(ui, &GalleryOptions::QUICK, key);
                library.quick_drop_target(ui, &quick, rect);
            }
            None if self.strips.contains(key) => {
                let label = crate::i18n::text(
                    ui.ctx(),
                    helios_core::Message::new("gui-library-culling-strip", "Culling filmstrip"),
                );
                // Its tab named after what it is (not "Library 2"), in
                // the words of View > Culling strip.
                let title = crate::i18n::text(ui.ctx(), strip_title());
                self.retitle(app, id, title);
                let strip = library.strip_as(ui, key, &label);
                if strip.is_some_and(|r| r.has_focus()) {
                    let cursor = library.with_gallery(key, |lib| lib.cursor());
                    space_to_compare(ui, cursor, compared);
                }
            }
            None if self.panes.contains(key) => library.show_as(ui, &GalleryOptions::PANE, key),
            None if self.homes.contains(key) => library.show_as(ui, &GalleryOptions::HOME, key),
            None => library.show_as(ui, &GalleryOptions::VIEW, key),
        }
        let mut now = self.state_of(key, library);
        now.link = link;
        let now = serde_json::to_value(&now).unwrap_or(Value::Null);
        if now != payload
            && let Err(e) = app.set_instance_payload(id, now.clone())
        {
            log::warn!(target: "helios", "library view {key} not kept: {e}");
        }
        self.seen.insert(key.to_string(), now);
    }

    /// Keeps the main explorer's selection and cursor as its Results
    /// panel's payload (`id`: `helios.vault`), with the layout as the
    /// other views' are, and gives them back once the photos are read.
    pub fn keep_main(&mut self, app: &AppHandle, id: &PanelId, library: &mut Library) {
        let main = crate::library::MAIN_GALLERY;
        let payload = app.instance_payload(id);
        if self.main_seen.as_ref() != Some(&payload) {
            let state: ViewState = serde_json::from_value(payload.clone()).unwrap_or_default();
            library.with_gallery(main, |lib| {
                lib.set_explorer(state.explorer);
                lib.set_gallery_sort(sort_read(state.sort.as_ref()));
            });
            self.main_pending =
                (state.cursor.is_some() || !state.selection.is_empty()).then_some(Kept {
                    selection: state.selection,
                    cursor: state.cursor,
                });
        }
        if let Some(kept) = self.main_pending.clone()
            && kept.ready(library)
        {
            library.with_gallery(main, |lib| kept.apply(lib));
            self.main_pending = None;
        }
        let kept = match &self.main_pending {
            Some(k) => k.clone(),
            None => library.with_gallery(main, |lib| Kept::of(lib)),
        };
        let (explorer, sort) = library.with_gallery(main, |lib| (lib.explorer(), lib.own_sort()));
        let now = ViewState {
            selection: kept.selection_kept(),
            cursor: kept.cursor,
            explorer,
            sort: sort_kept(sort),
            ..ViewState::default()
        };
        let now = serde_json::to_value(&now).unwrap_or(Value::Null);
        if now != payload
            && let Err(e) = app.set_instance_payload(id, now.clone())
        {
            log::warn!(target: "helios", "the main Library view's selection not kept: {e}");
        }
        self.main_seen = Some(now);
    }

    /// Names a quick-collection panel's tab after its collection (not
    /// "Results 2"), through egui-pop's `pop.panel.retitle`; the title is
    /// kept with the layout. Asked again only when the name changes (a
    /// rename, another language).
    fn retitle(&mut self, app: &AppHandle, id: &PanelId, name: String) {
        if self.titled.get(id.as_str()) == Some(&name) {
            return;
        }
        match app.set_instance_title(id, Some(name.clone())) {
            Ok(()) => {
                self.titled.insert(id.to_string(), name);
            }
            Err(e) => log::warn!(target: "helios", "library view {id}: not titled: {e}"),
        }
    }

    /// Makes the gallery `key` as `payload` says, from nothing.
    fn restore(&mut self, key: &str, payload: &Value, library: &mut Library) {
        library.forget_gallery(key);
        self.pending.remove(key);
        self.quick.remove(key);
        self.strips.remove(key);
        self.panes.remove(key);
        self.homes.remove(key);
        let state: ViewState = serde_json::from_value(payload.clone()).unwrap_or_else(|e| {
            if !payload.is_null() {
                log::warn!(target: "helios", "library view {key}: its kept state is not read: {e}");
            }
            ViewState::default()
        });
        library.with_gallery(key, |lib| {
            if !state.filter.is_empty() {
                lib.set_filter(state.filter.clone());
            }
            if let Some(results) = &state.results {
                lib.set_results(results);
            }
            lib.set_explorer(state.explorer);
            lib.set_gallery_sort(sort_read(state.sort.as_ref()));
        });
        if state.cursor.is_some() || !state.selection.is_empty() {
            self.pending.insert(
                key.to_string(),
                Kept {
                    selection: state.selection,
                    cursor: state.cursor,
                },
            );
        }
        if let Some(quick) = state.quick {
            self.quick.insert(key.to_string(), quick);
        }
        if state.strip {
            self.strips.insert(key.to_string());
        }
        if state.pane {
            self.panes.insert(key.to_string());
        }
        if state.home {
            self.homes.insert(key.to_string());
        }
        // A payload set from outside without them (an agent's, a test's)
        // keeps the panels this view was paired with: only a view never
        // paired (new, or kept from before) is paired again.
        if !state.companions.is_empty() || !self.companions.contains_key(key) {
            self.companions.insert(key.to_string(), state.companions);
        }
    }

    /// Opens the next panel the view `key` is to be paired with and is
    /// not ([`companions`]): a new view's, or one a workspace kept from
    /// before its Filters were a panel of their own (the migration of
    /// the combined view), in the window holding the view. One ask at a
    /// time; the instance it opened, once seen, is told its view.
    fn pair(&mut self, ctx: &egui::Context, app: &AppHandle, key: &str) {
        if let Some(mut p) = self.pairing.take() {
            let opened = instances_of(app, p.panel)
                .into_iter()
                .find(|i| !p.before.contains(i));
            match opened {
                Some(instance) => {
                    let state = CompanionState {
                        view: Some(p.view.clone()),
                    };
                    let payload = serde_json::to_value(state).unwrap_or(Value::Null);
                    if let Ok(id) = PanelId::new(&instance)
                        && let Err(e) = app.set_instance_payload(&id, payload)
                    {
                        log::warn!(target: "helios", "library view {}: {instance} not paired: {e}", p.view);
                    }
                    // A home view's Explore, just opened as a tab of its
                    // area: laid out above its Filters once the drawing
                    // is over ([`place_explore`]).
                    if p.panel == EXPLORE_PANEL && self.homes.contains(&p.view) {
                        ctx.data_mut(|d| {
                            d.get_temp_mut_or_default::<Vec<String>>(explore_pending_id())
                                .push(instance.clone());
                        });
                    }
                    self.companions
                        .entry(p.view)
                        .or_default()
                        .insert(p.panel.to_string(), instance);
                }
                None if p.frames < 8 => {
                    p.frames += 1;
                    self.pairing = Some(p);
                    return;
                }
                None => {
                    log::warn!(target: "helios", "library view {}: its {} did not open", p.view, p.panel);
                    // Given up: kept as asked, not asked again each frame.
                    self.companions
                        .entry(p.view)
                        .or_default()
                        .insert(p.panel.to_string(), String::new());
                }
            }
        }
        if self.quick.contains_key(key) || self.strips.contains(key) {
            return;
        }
        let kind = if self.homes.contains(key) {
            Pairs::Home
        } else if self.panes.contains(key) {
            Pairs::Pane
        } else {
            Pairs::View
        };
        let have = self.companions.get(key);
        let Some(&(panel, area)) = companions(kind)
            .iter()
            .find(|(p, _)| !have.is_some_and(|c| c.contains_key(*p)))
        else {
            return;
        };
        let before = instances_of(app, panel);
        let ask = PanelOpenAsk::new(panel, OpenPlace::Area(area), "helios.library.views")
            .instance("new")
            .origin(window_holding(app, key));
        if let Err(e) = app.open_panel(ask) {
            log::warn!(target: "helios", "library view {key}: its {panel} did not open: {e}");
            self.companions
                .entry(key.to_string())
                .or_default()
                .insert(panel.to_string(), String::new());
            return;
        }
        self.pairing = Some(Pairing {
            view: key.to_string(),
            panel,
            before,
            frames: 0,
        });
    }

    /// What the view `key` keeps now.
    fn state_of(&self, key: &str, library: &mut Library) -> ViewState {
        let pending = self.pending.get(key).cloned();
        let quick = self.quick.get(key).cloned();
        let strip = self.strips.contains(key);
        let pane = self.panes.contains(key);
        let home = self.homes.contains(key);
        let companions = self.companions.get(key).cloned().unwrap_or_default();
        library.with_gallery(key, |lib| {
            let results = lib.results();
            let kept = pending.unwrap_or_else(|| Kept::of(lib));
            ViewState {
                companions,
                filter: lib.filter().clone(),
                selection: kept.selection_kept(),
                cursor: kept.cursor,
                results: (results != ResultsDesc::default()).then_some(results),
                quick,
                link: None,
                strip,
                pane,
                home,
                explorer: lib.explorer(),
                sort: sort_kept(lib.own_sort()),
            }
        })
    }
}

/// A view's selection and cursor, as kept or given back.
#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    selection: Vec<String>,
    cursor: Option<String>,
}

impl Kept {
    /// The gallery in force's.
    fn of(lib: &Library) -> Kept {
        Kept {
            selection: lib.selection(),
            cursor: lib.cursor(),
        }
    }

    /// The selection as kept: none when it is the lone cursor.
    fn selection_kept(&self) -> Vec<String> {
        if self.selection.len() == 1 && self.cursor.as_ref() == self.selection.first() {
            Vec::new()
        } else {
            self.selection.clone()
        }
    }

    /// Whether the photos are read: the cursor's, or else the
    /// selection's first.
    fn ready(&self, library: &Library) -> bool {
        self.cursor
            .as_ref()
            .or(self.selection.first())
            .is_some_and(|id| library.holds(id))
    }

    /// What a provider published for the `photo-in-view` contract
    /// ([`photo_in_view`]).
    fn from_contract(value: &Value) -> Kept {
        let ids = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        Kept {
            selection: ids(&value["selection"]),
            cursor: value["photo"].as_str().map(String::from),
        }
    }

    /// Gives it back to the gallery in force; a lone cursor selects
    /// itself.
    fn apply(&self, lib: &mut Library) {
        if self.selection.is_empty() {
            lib.select_ids(&self.cursor.iter().cloned().collect::<Vec<_>>());
        } else {
            lib.select_kept(&self.selection, self.cursor.as_deref());
        }
    }
}

/// One view's answer to [`SELECTION_COMMAND`].
fn selection_of(view: &str, kept: &Kept) -> Value {
    json!({ "view": view, "selection": kept.selection, "cursor": kept.cursor })
}

/// What [`SELECTION_COMMAND`] does: the selection and cursor of the
/// view `view` (`main`: the main explorer's), or of every view.
pub fn selection_command(
    app: &AppHandle,
    library: &mut Library,
    args: &Value,
) -> Result<Value, String> {
    let main = crate::library::MAIN_GALLERY;
    let read =
        |library: &mut Library, gallery: &str| library.with_gallery(gallery, |lib| Kept::of(lib));
    let Some(view) = args.get("view").filter(|v| !v.is_null()) else {
        let mut views = vec![selection_of(main, &read(library, main))];
        for view in open_views(app) {
            views.push(selection_of(&view, &read(library, &view)));
        }
        return Ok(json!({ "views": views }));
    };
    let view = view.as_str().ok_or("`view`: a Library view's id")?;
    if view == main || view == RESULTS_PANEL {
        return Ok(selection_of(main, &read(library, main)));
    }
    if !open_views(app).iter().any(|v| v == view) {
        return Err(format!(
            "`view`: no Library view `{view}` is open (`main` or `{RESULTS_PANEL}#<n>`)"
        ));
    }
    Ok(selection_of(view, &read(library, view)))
}

/// The link at the top of a Library view: whom it follows, shown and
/// changed in one drop-down (egui-pop's combo box, named for screen
/// readers): its own selection, the focus, the main view or another
/// view, pinned (principle 8). A pinned view that closed leaves it
/// following the focus, and the drop-down says so. A choice runs
/// [`LINK_COMMAND`].
fn link_choice(
    ui: &mut Ui,
    id: &PanelId,
    link: Option<&str>,
    followed: Option<&Followed>,
    others: &[String],
) {
    use helios_core::Message;
    let text = |m: Message| crate::i18n::text(ui.ctx(), m);
    let fell_back = followed.is_some_and(|f| f.fell_back);
    let mut options: Vec<(Option<String>, String)> = vec![
        (
            None,
            text(Message::new(
                "gui-library-view-link-own",
                "Its own selection",
            )),
        ),
        (
            Some(FOLLOW_FOCUS.to_string()),
            text(Message::new(
                "gui-library-view-link-focus",
                "Follow the focus",
            )),
        ),
    ];
    for other in others {
        let label = if other == RESULTS_PANEL {
            text(Message::new(
                "gui-library-view-link-main",
                "Follow the main view",
            ))
        } else {
            let n = other.rsplit_once('#').map_or(other.as_str(), |(_, n)| n);
            text(Message::new("gui-library-view-link-view", "Follow view { $n }").with("n", n))
        };
        let value = if other == RESULTS_PANEL {
            LINKED_TO.to_string()
        } else {
            other.clone()
        };
        options.push((Some(value), label));
    }
    if fell_back && let Some(gone) = link {
        options.push((
            Some(gone.to_string()),
            text(Message::new(
                "gui-library-view-link-fell-back",
                "Follow the focus (the view it followed closed)",
            )),
        ));
    }
    let mut current = link.map(String::from);
    let name = text(Message::new("gui-library-view-link", "Selection followed"));
    let picker = format!("library-view-link:{}", id.as_str());
    if helios_ui::choice(ui, &picker, &name, &mut current, &options).changed() {
        crate::dialogs::request(
            ui.ctx(),
            crate::dialogs::Request::Run(
                LINK_COMMAND.into(),
                json!({ "view": id.as_str(), "provider": current }),
                helios_shell::commands::Origin::User,
            ),
        );
    }
}

/// Space in a culling strip (Ctrl+Space toggles the selection, as in
/// the grid): the photo under its `cursor` added to the comparison, or
/// taken out when `compared` holds it, through the Compare commands.
fn space_to_compare(ui: &Ui, cursor: Option<String>, compared: &[String]) {
    let space = ui.input(|i| i.key_pressed(egui::Key::Space) && !i.modifiers.command);
    let Some(photo) = cursor.filter(|_| space) else {
        return;
    };
    let command = if compared.contains(&photo) {
        crate::comparison::REMOVE_COMMAND
    } else {
        crate::comparison::ADD_COMMAND
    };
    crate::dialogs::request(
        ui.ctx(),
        crate::dialogs::Request::Run(
            command.into(),
            json!({ "images": [photo] }),
            helios_shell::commands::Origin::User,
        ),
    );
}

/// What [`LINK_COMMAND`] does: the link kept in the view's payload.
pub fn link_command(app: &AppHandle, args: &Value) -> Result<Value, String> {
    let view = args
        .get("view")
        .and_then(Value::as_str)
        .ok_or("`view`: a Library view's id")?;
    if !open_views(app).iter().any(|v| v == view) {
        return Err(format!(
            "`view`: no Library view `{view}` is open (`{RESULTS_PANEL}#<n>`)"
        ));
    }
    let id = PanelId::new(view).map_err(|e| format!("`view`: {e}"))?;
    let mut payload = app.instance_payload(&id);
    if payload.get("quick").is_some_and(|q| !q.is_null()) {
        return Err(format!(
            "`view`: `{view}` shows a quick collection, which follows no other view"
        ));
    }
    let now = payload
        .get("link")
        .and_then(Value::as_str)
        .map(String::from);
    let provider = match args.get("provider") {
        Some(Value::Null) => None,
        Some(Value::String(p)) if p == LINKED_TO || p == RESULTS_PANEL => {
            Some(LINKED_TO.to_string())
        }
        Some(Value::String(p)) if p == FOLLOW_FOCUS => Some(FOLLOW_FOCUS.to_string()),
        Some(Value::String(p)) if p == view => {
            return Err(format!("`provider`: `{view}` cannot follow itself"));
        }
        Some(Value::String(p)) if open_views(app).contains(p) => Some(p.clone()),
        Some(Value::String(p)) => {
            return Err(format!(
                "`provider`: `{p}` is no display open (`main`, `focus` or `{RESULTS_PANEL}#<n>`)"
            ));
        }
        Some(v) => return Err(format!("`provider`: {v} is not a view's id")),
        None => {
            let linked = match args.get("linked") {
                None | Some(Value::Null) => now.is_none(),
                Some(Value::Bool(b)) => *b,
                Some(v) => return Err(format!("`linked`: {v} is not true or false")),
            };
            linked.then(|| LINKED_TO.to_string())
        }
    };
    if !payload.is_object() {
        payload = json!({});
    }
    if let Some(o) = payload.as_object_mut() {
        match &provider {
            Some(p) => {
                o.insert("link".into(), json!(p));
            }
            None => {
                o.remove("link");
            }
        }
    }
    app.set_instance_payload(&id, payload)?;
    Ok(json!({ "view": view, "linked": provider.is_some(), "provider": provider }))
}

/// A quick-collection panel's head: the collection's name and how many
/// photos it holds, or that it was deleted. The name shown, for the tab.
fn quick_header(ui: &mut Ui, library: &Library, quick: &str) -> Option<String> {
    use egui_pop::core::ui::UiPop as _;
    use helios_core::Message;
    let ctx = ui.ctx().clone();
    let first = helios_vault::collections::QuickCollection {
        id: helios_vault::collections::QUICK.to_string(),
        name: None,
        images: Vec::new(),
    };
    let found = library
        .quick_collection(quick)
        .or((quick == helios_vault::collections::QUICK).then_some(&first));
    let Some(found) = found else {
        ui.muted(crate::i18n::text(
            &ctx,
            Message::new(
                "gui-library-quick-panel-gone",
                "This quick collection was deleted",
            ),
        ));
        return None;
    };
    let name = crate::library::quick_label(&ctx, found);
    let count = library.quick_count_of(quick);
    ui.horizontal(|ui| {
        ui.strong_text(format!("⚡ {name}"));
        ui.muted(crate::i18n::text(
            &ctx,
            Message::new("gui-library-quick-panel-count", "{ $count } photos").with("count", count),
        ));
    });
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home view's Explore opened as a tab beside its Filters (a new
    /// Library window's, or the one added to a window saved before it
    /// had one) goes above them, split at the main window's share; one
    /// the user moved to another group stays there.
    #[test]
    fn a_home_view_s_explore_goes_above_its_filters_once() {
        use egui_pop::model::layout::{Layout, Node, WindowAreas};
        use egui_pop::model::panels::Area;
        let id = |s: &str| PanelId::new(s).unwrap();
        let (explore, filters) = (id("helios.library.explore#2"), id("helios.filters#2"));
        let saved = |start: Node| Layout {
            windows: vec![WindowAreas {
                window: "library".into(),
                areas: vec![
                    (Area::StartSide, start),
                    (Area::Center, Node::tab(id("helios.vault#2"))),
                ],
                folded: Vec::new(),
            }],
            ..Layout::default()
        };
        let mut layout = saved(Node::Tabs {
            panels: vec![filters.clone(), explore.clone()],
            active: 1,
        });
        assert!(split_explore(&mut layout, &explore, &filters));
        let (_, start) = &layout.windows[0].areas[0];
        let Node::Split {
            vertical: true,
            ratio,
            a,
            b,
        } = start
        else {
            panic!("not split: {start:?}");
        };
        assert_eq!(*ratio, crate::workbench::explore_share());
        assert_eq!(**a, Node::tab(explore.clone()));
        assert_eq!(**b, Node::tab(filters.clone()));
        // Done once: the two are no longer tabs of one group.
        assert!(!split_explore(&mut layout, &explore, &filters));

        let apart = Node::Split {
            vertical: false,
            ratio: 0.5,
            a: Box::new(Node::tab(filters.clone())),
            b: Box::new(Node::tab(explore.clone())),
        };
        let mut layout = saved(apart.clone());
        assert!(!split_explore(&mut layout, &explore, &filters));
        assert_eq!(layout.windows[0].areas[0].1, apart);
    }

    #[test]
    fn only_the_results_instances_past_the_first_are_views() {
        assert!(is_view("helios.vault#2"));
        assert!(is_view("helios.vault#12"));
        assert!(!is_view("helios.vault"));
        assert!(!is_view("helios.filters"));
        assert!(!is_view("helios.vault#x"));
        assert!(!is_view("helios.compare#2"));
    }

    #[test]
    fn a_view_s_state_reads_back_and_an_empty_one_is_an_empty_object() {
        assert_eq!(
            serde_json::to_value(ViewState::default()).unwrap(),
            json!({})
        );
        let state = ViewState {
            filter: Filter::parse("rating>=3"),
            cursor: Some("b".into()),
            selection: vec!["a".into(), "b".into()],
            results: None,
            quick: None,
            link: Some(LINKED_TO.into()),
            strip: true,
            pane: false,
            home: false,
            explorer: crate::library::explorer::Explorer::Dates,
            sort: Some(helios_template::SortDesc {
                by: "rating".into(),
                descending: true,
            }),
            companions: BTreeMap::from([(FILTERS_PANEL.into(), "helios.filters#2".into())]),
        };
        let back: ViewState =
            serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
        assert_eq!(back, state);
    }

    #[test]
    fn view_set_without_a_pane_names_none_and_pane_is_read_as_view() {
        // Without `pane`: the arguments as they were, the focused pane's.
        let old = json!({ "sort": "-rating" });
        assert_eq!(pane_as_view(&old).unwrap(), old);
        let view = json!({ "view": "main", "mode": "list" });
        assert_eq!(pane_as_view(&view).unwrap(), view);
        // `pane` is the view's id.
        assert_eq!(
            pane_as_view(&json!({ "pane": SECOND_PANE, "sort": "name" })).unwrap(),
            json!({ "view": SECOND_PANE, "sort": "name" })
        );
        assert_eq!(
            pane_as_view(&json!({ "pane": "main", "view": "main" })).unwrap(),
            json!({ "view": "main" })
        );
        // Two panes named: refused.
        assert!(pane_as_view(&json!({ "pane": "main", "view": SECOND_PANE })).is_err());
        // The sort reads as an order; an unknown key is refused.
        let order = order_of(&sort_arg(&json!("-rating")).unwrap()).unwrap();
        assert_eq!(
            order,
            helios_vault::Order {
                by: helios_vault::Sort::Rating,
                descending: true
            }
        );
        assert!(order_of(&sort_arg(&json!("colour")).unwrap()).is_err());
        // Kept and read back.
        assert_eq!(sort_read(sort_kept(Some(order)).as_ref()), Some(order));
    }

    #[test]
    fn a_lone_cursor_is_not_kept_as_a_selection_too() {
        let lone = Kept {
            selection: vec!["b".into()],
            cursor: Some("b".into()),
        };
        assert!(lone.selection_kept().is_empty());
        let several = Kept {
            selection: vec!["a".into(), "c".into()],
            cursor: Some("c".into()),
        };
        assert_eq!(several.selection_kept(), ["a", "c"]);
        let elsewhere = Kept {
            selection: vec!["a".into()],
            cursor: Some("c".into()),
        };
        assert_eq!(elsewhere.selection_kept(), ["a"]);
    }

    #[test]
    fn a_quick_collection_panel_s_state_is_scoped_to_it() {
        let state = ViewState::of_quick("picks");
        assert_eq!(state.filter.text, "collection:picks");
        let kept = serde_json::to_value(&state).unwrap();
        assert_eq!(kept["quick"], "picks");
        let back: ViewState = serde_json::from_value(kept).unwrap();
        assert_eq!(back, state);
    }
}
