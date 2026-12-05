//! A focus: the work the main window's studio topologies hold.
//!
//! A focus is a topology (`docs/design/ergonomics.md`, principle 11):
//! the panels serving one work intention and what they work on, apart
//! from the windows showing them. This holds the work of the topologies
//! the main window is the home of: the workspace (its layout, its places
//! and modes, its sub-workspaces), the views and their selection (the
//! library's grid, the comparison of photos side by side), and the
//! Darkroom's edit (the open image's viewport, its parameters, masks,
//! graph, scopes, decisions and history), the Queue and Workshops
//! panels. What the window itself needs to render (its viewport id,
//! named rectangles, scale, screenshots, title) is its
//! [`WindowState`](super::window_state::WindowState).
//!
//! The import focus is another, in an OS window of its own
//! (`super::import_window::ImportFocus`, through egui-pop's application
//! windows). Another focus of this kind (a library or an editing window)
//! is made with [`Focus::new`] on the same core: its viewport renders on
//! the core's engine, so no photo is loaded twice.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use egui_pop::model::ids::PanelId;
use helios_core::Engine;

use super::{workshop_edit, workspace_edit};
use crate::host::Workspace;
use crate::workbench::Contents;

/// The work of the main window's topologies (see the module's docs).
pub(super) struct Focus {
    /// What each of the window's panels draws.
    pub(super) contents: Contents,
    /// The scopes of the image shown.
    pub(super) scopes: Rc<RefCell<crate::scopes::Scopes>>,
    /// The library as this window shows it: its grid, filter and
    /// selection, over the catalogue the host gives.
    pub(super) library: Rc<RefCell<crate::library::Library>>,
    /// The comparison: its photos, the active one, its zoom and pan (the
    /// Compare place names its photos; the Compare panel draws it).
    pub(super) comparison: Rc<RefCell<crate::comparison::Comparison>>,
    /// The other Compares' comparisons (`helios.compare#<n>`), by
    /// instance: each its own, kept in its instance's payload.
    pub(super) compares: Rc<RefCell<BTreeMap<String, crate::comparison::Comparison>>>,
    /// The workspace opens in Compare (its template says so): the place
    /// is entered once the stack is read, when it shows the root.
    pub(super) open_in_compare: bool,
    /// The Compare panel was seen shown in the Compare place: closed
    /// there, Compare is left.
    pub(super) compare_panel_shown: bool,
    /// The album a rename form was opened for (`library.collection.rename`
    /// without `id` renames it).
    pub(super) album_renamed: Option<String>,
    /// The quick collection a new name was asked for, for the form's
    /// answer.
    pub(super) quick_renamed: Option<String>,
    /// The missing folder whose Find Missing Folder… form is open.
    pub(super) missing_folder: Option<String>,
    /// The quick collection an album name was asked for (saved as an
    /// album), for the form's answer.
    pub(super) quick_saved: Option<String>,
    /// The smart album a rules form was opened for
    /// (`library.collection.rules` without `id` sets its rules).
    pub(super) album_ruled: Option<String>,
    /// The rule editor open on a smart album's rules ("Edit the
    /// rules…"), drawn over this window.
    pub(super) rule_editor: Option<crate::rule_editor::RuleEditor>,
    /// The open image's decisions, and the Decisions panel's cards.
    pub(super) decisions: Rc<RefCell<crate::decisions::Decisions>>,
    /// Where the workspace imports from, and how (its template's): shared
    /// with `library.changed`'s listener `library.stacks`, which proposes
    /// stacks after an import when it says so.
    pub(super) import_source: Rc<RefCell<Option<helios_template::ImportDesc>>>,
    /// What the imports leave the Library, shared with the shell's
    /// listeners of their ends.
    pub(super) imports: Rc<RefCell<super::import::Imports>>,
    pub(super) viewport: Rc<RefCell<crate::viewport::Viewport>>,
    /// The library's image being opened in the viewport, while its large
    /// thumbnail is awaited (the loupe's first frame).
    pub(super) opening: Option<String>,
    /// The display surfaces: the one focused last
    /// ([`crate::display_surfaces`]).
    pub(super) surfaces: crate::display_surfaces::Surfaces,
    /// A photo `photo.show` sends to the Image, for the host to open.
    pub(super) show_in_image: Option<String>,
    /// The photo a "Show in" question is about (the `ask` strategy),
    /// and the photos it carries (the Image shows the first, Compare
    /// them all).
    pub(super) show_asked: Option<(String, Vec<String>)>,
    /// A small render of what the viewport shows, for the scopes and the
    /// navigator.
    pub(super) preview: Rc<crate::preview::Preview>,
    /// The state last asked of the panels following the photo
    /// (`panel.state`).
    pub(super) photo_panels: crate::photo_panels::PhotoPanels,
    pub(super) params: Rc<RefCell<crate::params::Params>>,
    /// The Masks panel: the selected module's mask network as a tree.
    pub(super) mask_tree: Rc<RefCell<crate::mask_tree::MaskTree>>,
    /// The Graph panel: the workspace's network in egui-pop's editor.
    pub(super) graph: Rc<RefCell<crate::graph::GraphPanel>>,
    /// The workspace open, whose layout egui-pop keeps.
    pub(super) workspace: Workspace,
    /// egui-pop saved the layout it changed (`layout.changed`): the copy
    /// kept with the workspace's state follows at the shell's next turn
    /// (`helios.layout-copy`).
    pub(super) layout_copy_due: Rc<std::cell::Cell<bool>>,
    /// The workspace's state, as edited (`workspace_edit`).
    pub(super) edit: Option<workspace_edit::Edited>,
    /// The Queue panel: the selected node's queue.
    pub(super) queue_panel: Rc<RefCell<crate::queue::QueuePanel>>,
    /// The image's compare and mask tool, kept with their modes.
    pub(super) follow: crate::contexts::Follow,
    /// The workspace's sub-workspaces, for their place: read again by
    /// `workspace.applied`'s `contexts.subworkspaces` listener.
    pub(super) subworkspaces: crate::contexts::Subworkspaces,
    /// egui-pop's workspace keymap layer as the workspace's keys last
    /// loaded it (keys, command, clause): a difference is a change made
    /// in the shortcuts editor. Kept by `workspace.applied`'s
    /// `workspace.keys` listener.
    pub(super) keys_loaded: Rc<RefCell<Vec<(String, String, String)>>>,
    /// Helios's status bar items, published when what they say changes.
    pub(super) status_items: crate::status_items::Items,
    /// What the open photo's edit changed from its defaults, as last
    /// passed through `edit.changed` (`crate::edit_marks`): the Modules
    /// and Parameters panels and the status bar show it.
    pub(super) edit_marks: Rc<RefCell<crate::edit_marks::Marks>>,
    /// What the listeners of `values.changed` left to the shell
    /// ([`super::Shell::values_heard`]).
    pub(super) values_due: Rc<crate::values_changed::Due>,
    /// The palettes a new layout gathered at the workbench's end edge
    /// (their group's first panel), moved off the end side bar once the
    /// areas are drawn ([`super::Shell::place_palettes`]).
    pub(super) palettes_to_place: Option<PanelId>,
    /// The workshops' aims this session (see `workshop_edit`).
    pub(super) workshop_aims: workshop_edit::Aims,
    /// The Workshops panel (experimental).
    pub(super) workshops: Rc<RefCell<crate::workshops::Panel>>,
    /// The Darkroom place was entered and its topology checked against
    /// its template since ([`super::darkroom_topology`]): reset once the
    /// place is left.
    pub(super) darkroom_laid: bool,
}

/// What a focus is made with: what the shell wired before egui-pop's
/// application was built, and what the core shares with it.
pub(super) struct Seed {
    pub(super) contents: Contents,
    pub(super) workspace: Workspace,
    pub(super) subworkspaces: crate::contexts::Subworkspaces,
    pub(super) library: Rc<RefCell<crate::library::Library>>,
    pub(super) viewport: Rc<RefCell<crate::viewport::Viewport>>,
    pub(super) controls: helios_controls::commands::SharedContexts,
    /// The image-state router on the core's engine.
    pub(super) states: helios_node_core::image_states::ImageStates,
}

impl Focus {
    /// A focus on `seed`'s workspace, its viewport rendering
    /// on the core's engine (`seed.viewport`, made with
    /// [`viewport_on`]).
    pub(super) fn new(seed: Seed) -> Focus {
        let preview = Rc::new(crate::preview::Preview::new(
            seed.viewport.borrow().engine().clone(),
            seed.states.clone(),
        ));
        Focus {
            contents: seed.contents,
            scopes: Rc::default(),
            library: seed.library,
            comparison: Rc::default(),
            compares: Rc::default(),
            open_in_compare: false,
            compare_panel_shown: false,
            album_renamed: None,
            quick_renamed: None,
            missing_folder: None,
            quick_saved: None,
            album_ruled: None,
            rule_editor: None,
            decisions: Rc::default(),
            import_source: Rc::default(),
            imports: Rc::default(),
            viewport: seed.viewport,
            opening: None,
            surfaces: crate::display_surfaces::Surfaces::default(),
            show_in_image: None,
            show_asked: None,
            preview,
            photo_panels: crate::photo_panels::PhotoPanels::default(),
            params: Rc::new(RefCell::new(crate::params::Params::new(seed.controls))),
            mask_tree: Rc::default(),
            graph: Rc::default(),
            workspace: seed.workspace,
            layout_copy_due: Rc::default(),
            edit: None,
            queue_panel: Rc::default(),
            follow: crate::contexts::Follow::default(),
            subworkspaces: seed.subworkspaces,
            keys_loaded: Rc::default(),
            status_items: crate::status_items::Items::default(),
            edit_marks: Rc::default(),
            values_due: Rc::default(),
            palettes_to_place: None,
            workshop_aims: workshop_edit::Aims::new(),
            workshops: Rc::default(),
            darkroom_laid: false,
        }
    }
}

/// A window's viewport, rendering on the process's engine: every focus's
/// viewport shares the core's engine and render cache.
pub(super) fn viewport_on(engine: &Arc<Engine>) -> Rc<RefCell<crate::viewport::Viewport>> {
    Rc::new(RefCell::new(crate::viewport::Viewport::on_engine(
        engine.clone(),
    )))
}
