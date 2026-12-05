//! The work of a Darkroom topology: one photo's edit as its panels see
//! it (`docs/design/ergonomics.md`, principle 11).
//!
//! The image's viewport, the small render the scopes and the navigator
//! follow, the scopes, the Parameters and Masks panels' state, the
//! photo's decisions and what its edit changed from its defaults: what
//! the Darkroom's panels draw, gathered apart from the rest of the
//! focus so a Darkroom topology carries its own
//! ([`crate::panel_registry::DARKROOM_TEMPLATE`]).
//!
//! The edit's values themselves (its parameters and their undo) are the
//! process's value store's, which holds one photo's values at a time:
//! the store is the turn of the Darkroom topology active
//! ([`crate::darkrooms`]). Each topology keeps its work here, the others
//! drawing theirs as they left it; giving the turn to another one is a
//! photo switch (`image.open`), which keeps each photo's undo
//! ([`helios_values::Store::park_image`]).

use std::cell::RefCell;
use std::rc::Rc;

/// The work of one Darkroom topology (see the module's docs): its
/// handles, shared with the panels drawing it.
#[derive(Clone)]
pub(super) struct DarkroomWork {
    /// The image shown, rendering on the core's engine.
    pub(super) viewport: Rc<RefCell<crate::viewport::Viewport>>,
    /// A small render of what the viewport shows, for the scopes and the
    /// navigator.
    pub(super) preview: Rc<crate::preview::Preview>,
    /// The scopes of the image shown.
    pub(super) scopes: Rc<RefCell<crate::scopes::Scopes>>,
    /// The Parameters panel: the selected module's controls.
    pub(super) params: Rc<RefCell<crate::params::Params>>,
    /// The Masks panel: the selected module's mask network as a tree.
    pub(super) mask_tree: Rc<RefCell<crate::mask_tree::MaskTree>>,
    /// The open image's decisions, and the Decisions panel's cards.
    pub(super) decisions: Rc<RefCell<crate::decisions::Decisions>>,
    /// What the open photo's edit changed from its defaults, as last
    /// passed through `edit.changed` (`crate::edit_marks`): the Modules
    /// and Parameters panels and the status bar show it.
    pub(super) edit_marks: Rc<RefCell<crate::edit_marks::Marks>>,
    /// The library's image being opened in the viewport, while its large
    /// thumbnail is awaited (the loupe's first frame).
    pub(super) opening: Option<String>,
    /// The library's photo it edits (hex id), once one was opened in it.
    pub(super) photo: Option<String>,
    /// The controls' contexts and the image-state router it was made
    /// with, which another Darkroom's work shares ([`DarkroomWork::another`]).
    controls: helios_controls::commands::SharedContexts,
    states: helios_node_core::image_states::ImageStates,
}

impl DarkroomWork {
    /// A Darkroom's work on `viewport` (made with
    /// [`super::focus::viewport_on`], on the core's engine), its
    /// controls and image states the core's.
    pub(super) fn new(
        viewport: Rc<RefCell<crate::viewport::Viewport>>,
        controls: helios_controls::commands::SharedContexts,
        states: helios_node_core::image_states::ImageStates,
    ) -> DarkroomWork {
        let preview = Rc::new(crate::preview::Preview::new(
            viewport.borrow().engine().clone(),
            states.clone(),
        ));
        DarkroomWork {
            viewport,
            preview,
            scopes: Rc::default(),
            params: Rc::new(RefCell::new(crate::params::Params::new(controls.clone()))),
            mask_tree: Rc::default(),
            decisions: Rc::default(),
            edit_marks: Rc::default(),
            opening: None,
            photo: None,
            controls,
            states,
        }
    }

    /// Another Darkroom's work, on a viewport of its own rendering on the
    /// same engine (no photo is loaded twice), its panels told `app`.
    pub(super) fn another(&self, app: &egui_pop::api::AppHandle) -> DarkroomWork {
        let viewport = super::focus::viewport_on(self.viewport.borrow().engine());
        let mut work = DarkroomWork::new(viewport, self.controls.clone(), self.states.clone());
        // The decisions follow the photo the store holds, the active
        // Darkroom's: one book, on the bus once.
        work.decisions = self.decisions.clone();
        work.params.borrow_mut().set_app(app.clone());
        work.mask_tree.borrow_mut().set_app(app.clone());
        work
    }
}
