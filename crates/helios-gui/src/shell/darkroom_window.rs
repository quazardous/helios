//! A photo edited in a Darkroom of its own, in a window of its own
//! ([`crate::darkrooms::OPEN_IN_NEW_WINDOW`]): a second Darkroom
//! topology, homed in the Darkroom window, beside the main window's.
//!
//! The window is a home window (`WindowSpec::centre_dock`), opened as the
//! other foci's are ([`super::focus_window`]). Its Image (an instance of
//! the Image panel) is its core, its Modules and Parameters (instances
//! too) its inspectors, laid out once per opening when it shows none of
//! them; the user then moves, closes and docks them as anywhere else.
//! Each of these panels draws this Darkroom's work
//! ([`super::darkroom_work::DarkroomWork`]); the Masks, Scopes and
//! Navigator opened as instances there draw it too.
//!
//! Opening a photo there gives this Darkroom the turn at the edit
//! ([`crate::darkrooms`]): the host opens the photo, the main window's
//! Darkroom keeps its image as it left it. Closing the window ends this
//! Darkroom; when it had the turn, the main window's takes it back.

use std::cell::RefCell;
use std::rc::Rc;

use egui::Context as Egui;
use egui_pop::api::AppHandle;
use egui_pop::api::bus::{OpenPlace, PanelOpenAsk};
use egui_pop::api::windows::WindowId;
use egui_pop::model::ids::PanelId;
use egui_pop::model::panels::Area;
use helios_core::Message;
use serde_json::{Value, json};

use super::Shell;
use super::focus_window::{FocusWindow, WindowFocus};
use crate::darkrooms::WINDOW;
use crate::panel_registry::{self, PanelRole};
use crate::studio_topologies::{MAIN_WINDOW, Member, Seen, window_of};

/// The window's frame (`focus_window`).
pub(super) static FRAME: FocusWindow = FocusWindow {
    window: WINDOW,
    embedded: "helios.darkroom.embedded",
    min_size: egui::vec2(480.0, 360.0),
    max_default_size: egui::vec2(1400.0, 900.0),
    share: 0.85,
    centre_dock: true,
};

/// Who opens the window's panels, on the bus.
const OWNER: &str = "helios.darkroom.window";

/// The panels laid out in the window when it shows none of them: the
/// image in its centre, the Modules on its start side, the Parameters on
/// its end side.
const LAID: &[(&str, Area)] = &[
    (crate::display_surfaces::IMAGE, Area::Center),
    (crate::modules::PANEL, Area::StartSide),
    ("helios.params", Area::EndSide),
];

/// The Darkroom panels an instance of which draws the window's Darkroom.
const PANELS: &[&str] = &[
    crate::display_surfaces::IMAGE,
    crate::modules::PANEL,
    "helios.params",
    crate::mask_tree::PANEL,
    "helios.scopes",
    crate::navigator::PANEL,
];

/// The window's state, shared by the shell and the window's content.
#[derive(Default)]
pub(crate) struct DarkroomWindow {
    open: bool,
    /// The OS window opened for it, not seen closed since.
    shown: Option<WindowId>,
    /// Its panels were checked since it opened (laid out when none
    /// was open).
    laid: bool,
}

/// The window's state.
#[derive(Default)]
pub(super) struct DarkroomFocus {
    pub(super) state: Rc<RefCell<DarkroomWindow>>,
}

impl WindowFocus for DarkroomWindow {
    fn is_open(&self) -> bool {
        self.open
    }

    fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    fn shown(&mut self) -> &mut Option<WindowId> {
        &mut self.shown
    }

    fn title(&self, ctx: &Egui) -> String {
        crate::i18n::text(ctx, Message::new("gui-darkroom-window", "Darkroom"))
    }

    fn window_ui(&mut self, _ui: &mut egui::Ui) {
        // A centre-dock window: its panels are its content.
    }

    fn asks_main_pass(&self) -> bool {
        false
    }
}

/// The open instances of the Darkroom panels (`helios.viewport#2`): the
/// window's Darkroom's.
fn instances(app: &AppHandle) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for panel in PANELS {
        let Ok(kind) = PanelId::new(*panel) else {
            continue;
        };
        for p in app.panel_instances(&kind) {
            if p.is_instance() {
                out.push((*panel, p.to_string()));
            }
        }
    }
    out
}

impl Shell {
    /// `darkroom.open_in_new_window`: `photo` opened in the Darkroom
    /// window, which opens (or comes to the front), its Darkroom taking
    /// the turn at the edit.
    pub(super) fn open_darkroom_window(&mut self, args: &Value) -> Result<Value, String> {
        let photo = args
            .get("photo")
            .and_then(Value::as_str)
            .ok_or("`photo` is required: the id of the photo to edit")?;
        helios_vault::ImageId::from_hex(photo)?;
        let app = self.core.app.handle().clone();
        let work = {
            let mut works = self.focus.darkroom_works.borrow_mut();
            let work = works
                .entry(WINDOW.to_string())
                .or_insert_with(|| self.focus.darkroom.another(&app));
            work.photo = Some(photo.to_string());
            work.clone()
        };
        super::focus_window::open(&app, &self.darkroom_window.state);
        if crate::darkrooms::is_active(WINDOW) {
            // It edits already: another photo there.
            self.focus.darkroom = work;
            self.focus.darkroom_open_due = Some(photo.to_string());
        } else {
            crate::darkrooms::ask(WINDOW);
        }
        Ok(json!({ "window": WINDOW, "photo": photo }))
    }

    /// Each frame of the main window, before the panels are drawn: the
    /// turn asked by a Darkroom given to it ([`crate::darkrooms`]).
    pub(super) fn darkroom_turn_frame(&mut self) {
        if let Some(home) = crate::darkrooms::take_asked() {
            self.give_darkroom_turn(&home);
        }
    }

    /// The Darkroom homed in `home` takes the turn: the store's values
    /// become its photo's once the host opened it again
    /// ([`Shell::take_darkroom_open`]); the one before keeps its work as
    /// it left it. A Darkroom with no photo yet does not take it.
    pub(super) fn give_darkroom_turn(&mut self, home: &str) {
        let active = crate::darkrooms::active();
        if active == home {
            return;
        }
        let Some(next) = self.focus.darkroom_works.borrow().get(home).cloned() else {
            return;
        };
        let Some(photo) = next.photo.clone() else {
            return;
        };
        let before = std::mem::replace(&mut self.focus.darkroom, next);
        self.focus
            .darkroom_works
            .borrow_mut()
            .insert(active, before);
        crate::darkrooms::set_active(home);
        self.focus.darkroom_open_due = Some(photo);
        log::info!(target: "helios", "the Darkroom in `{home}` takes the edit");
    }

    /// The photo a Darkroom that took the turn edits, for the host to
    /// open again (`image.open` from the photo the store held): taken
    /// once.
    pub fn take_darkroom_open(&mut self) -> Option<String> {
        self.focus.darkroom_open_due.take()
    }

    /// The photo `image` opened in the active Darkroom (the host loaded
    /// its edit): the Darkroom's photo from now on.
    pub fn darkroom_photo_opened(&mut self, image: &str) {
        self.focus.darkroom.photo = Some(image.to_string());
        let active = crate::darkrooms::active();
        if let Some(w) = self.focus.darkroom_works.borrow_mut().get_mut(&active) {
            w.photo = Some(image.to_string());
        }
    }

    /// The Darkroom topologies, for tests and agents: the active one's
    /// home window, and each one's photo by its home window.
    pub fn darkrooms_state(&self) -> Value {
        let works = self.focus.darkroom_works.borrow();
        let photos: serde_json::Map<String, Value> = works
            .iter()
            .map(|(home, w)| (home.clone(), json!(w.photo)))
            .collect();
        json!({ "active": crate::darkrooms::active(), "photos": photos })
    }

    /// Each frame of the main window: the Darkroom window opened or
    /// closed as its state is, its panels laid out once per opening;
    /// closed, its Darkroom ends.
    pub(super) fn darkroom_window_frame(&mut self, ctx: &Egui) {
        let app = self.core.app.handle().clone();
        FRAME.follow(&app, ctx, &self.darkroom_window.state);
        let open = self.darkroom_window.state.borrow().open;
        if !open {
            self.darkroom_window.state.borrow_mut().laid = false;
            if self.focus.darkroom_works.borrow().contains_key(WINDOW) {
                self.end_window_darkroom();
            }
            return;
        }
        if self.darkroom_window.state.borrow().laid || app.window_viewport(&FRAME.id()).is_none() {
            return;
        }
        self.darkroom_window.state.borrow_mut().laid = true;
        if !instances(&app).is_empty() {
            return;
        }
        for (panel, area) in LAID {
            let ask = PanelOpenAsk::new(*panel, OpenPlace::Area(*area), OWNER)
                .instance("new")
                .origin(WINDOW);
            if let Err(e) = app.open_panel(ask) {
                log::warn!(target: "helios", "the Darkroom window's {panel} did not open: {e}");
            }
        }
    }

    /// The Darkroom window closed: its Darkroom ends, the main window's
    /// taking the turn back when it had it.
    fn end_window_darkroom(&mut self) {
        let gone = self.focus.darkroom_works.borrow_mut().remove(WINDOW);
        if gone.is_none() || !crate::darkrooms::is_active(WINDOW) {
            return;
        }
        crate::darkrooms::set_active(MAIN_WINDOW);
        let main = self.focus.darkroom_works.borrow().get(MAIN_WINDOW).cloned();
        if let Some(main) = main {
            self.focus.darkroom_open_due.clone_from(&main.photo);
            self.focus.darkroom = main;
        }
    }

    /// Closes the Darkroom window, as its close button does.
    pub fn close_darkroom_window(&mut self) {
        self.darkroom_window.state.borrow_mut().open = false;
    }

    /// The Darkroom window's topology this frame: its Image instance its
    /// core, the other Darkroom panels' instances its members, wherever
    /// they are docked; none while its window is closed or its Image is.
    pub(super) fn darkroom_window_seen(&self) -> Option<Seen> {
        if !self.darkroom_window.state.borrow().open {
            return None;
        }
        let app = self.core.app.handle();
        let layout = app.layout();
        let members: Vec<Member> = instances(app)
            .into_iter()
            .map(|(panel, id)| Member {
                window: window_of(&layout, &id).unwrap_or_else(|| WINDOW.to_string()),
                role: panel_registry::DARKROOM_TEMPLATE
                    .role_of(panel)
                    .or_else(|| panel_registry::decl(panel).map(|d| d.role))
                    .unwrap_or(PanelRole::Inspector),
                panel: id,
            })
            .collect();
        let core = members
            .iter()
            .find(|m| m.panel.starts_with(crate::display_surfaces::IMAGE))?
            .panel
            .clone();
        Some(Seen {
            template: panel_registry::DARKROOM,
            home: WINDOW.to_string(),
            core,
            members,
        })
    }
}
