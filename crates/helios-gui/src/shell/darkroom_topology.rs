//! The Darkroom as a studio topology laid out from its template
//! ([`crate::panel_registry::DARKROOM_TEMPLATE`]): the image its core,
//! the film strip its navigator, the Modules, History and Parameters its
//! inspectors (`docs/design/ergonomics.md`, principles 11 and 12).
//!
//! Its home window is the main window, where the Darkroom place shows
//! it. While the place is entered (under a sub-workspace or a mode too),
//! the topology lives ([`super::Shell::studio_topologies_frame`]):
//! commands, and undo asked from a window holding its panels (a detached
//! Modules), route to it and walk the edit's history
//! ([`crate::command_origin::history_scope_for`]). Leaving the place
//! gives the main window back to the place under it, the Library, and
//! the topology goes.
//!
//! Entering the place applies its arrangement, which keeps what the user
//! arranged there. When that arrangement shows none of the template's
//! panels (all of them closed there, or a layout applied over the whole
//! workbench took them), they open in their areas, once per entering:
//! the Darkroom never shows as an empty window. The user then moves,
//! closes and docks them as anywhere else.

use egui_pop::api::bus::{OpenPlace, PanelOpenAsk};

use super::Shell;
use crate::panel_registry::DARKROOM_TEMPLATE;
use crate::studio_topologies::{MAIN_WINDOW, window_of};

/// Who opens the template's panels, on the bus.
const OWNER: &str = "helios.darkroom";

impl Shell {
    /// Each frame of the main window, before the topologies are seen:
    /// the Darkroom just entered, its template's panels laid out when it
    /// shows none of them (see the module's docs).
    pub(super) fn darkroom_frame(&mut self) {
        let app = self.core.app.handle().clone();
        let state = crate::contexts::state(&app);
        if state.place() != crate::contexts::DARKROOM.as_str() {
            self.focus.darkroom_laid = false;
            return;
        }
        // A mode's arrangement (culling's image-first) shows what it
        // chose: the Darkroom's panels wait for it to end.
        if self.focus.darkroom_laid || !state.modes.is_empty() {
            return;
        }
        self.focus.darkroom_laid = true;
        let layout = app.layout();
        if DARKROOM_TEMPLATE
            .panels
            .iter()
            .any(|p| window_of(&layout, p.panel).is_some())
        {
            return;
        }
        for p in DARKROOM_TEMPLATE.panels {
            let ask =
                PanelOpenAsk::new(p.panel, OpenPlace::Area(p.area), OWNER).origin(MAIN_WINDOW);
            if let Err(e) = app.open_panel(ask) {
                log::warn!(target: "helios", "the Darkroom's {} did not open: {e}", p.panel);
            }
        }
    }
}
