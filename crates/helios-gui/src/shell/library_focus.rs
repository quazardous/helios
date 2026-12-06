//! The Library focus in a window of its own: Window › Library (and its
//! key) opens it, or brings it to the front when it is open.
//!
//! It is a home window: its middle is its centre dock
//! (`WindowSpec::centre_dock`), where a Results instance, its home view
//! ([`crate::library_views::ViewState::home`]), opens the first time,
//! with the window's areas around it (start, end, bottom) for any
//! panel. Each panel is dragged, closed and docked again there as in the
//! main window, and egui-pop keeps the window's areas with the layout.
//!
//! The home view shows the same Library as the main window's Library
//! panel (the browse sections, the filter and facets, the albums, the
//! marks, the grid and its stacks), not a copy: one
//! [`crate::library::Library`], so the photos and their marks are the
//! same in both windows. Its gallery is its own (the instance's id): its
//! search, filter, album or folder and selection, and a command (a key,
//! a menu, an agent's) acts on the gallery with the input. It is the
//! core of the window's topology wherever it is moved to. The window is
//! opened as the other foci's are ([`super::focus_window`]); its size and
//! place are kept by egui-pop and it opens again at the next start when
//! it was open at the last quit.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Context as Egui, Rect};
use egui_pop::api::AppHandle;
use egui_pop::api::windows::WindowId;
use helios_core::Message;
use serde_json::{Value, json};

use super::Shell;
use super::focus_window::{FocusWindow, WindowFocus};
use crate::library::Library;

/// The command opening the focus (Window › Library).
pub const COMMAND: &str = "library.window";

/// The focus's OS window: its id, under which egui-pop keeps its size
/// (`appWindow == 'library'`, `window: "library"` for agents).
pub const WINDOW: &str = "library";

/// The focus's window (`focus_window`).
pub(super) static FRAME: FocusWindow = FocusWindow {
    window: WINDOW,
    embedded: "helios.library.embedded",
    min_size: egui::vec2(560.0, 400.0),
    max_default_size: egui::vec2(1400.0, 900.0),
    share: 0.85,
    centre_dock: true,
};

/// The focus's state, shared by the shell and the window's content.
#[derive(Default)]
pub(crate) struct LibraryWindow {
    open: bool,
    /// The OS window opened for it, not seen closed since.
    shown: Option<WindowId>,
    /// The main window's Library, the one this window shows.
    library: Option<Rc<RefCell<Library>>>,
    /// Where the window drew the Library last, in its points.
    drawn: Option<Rect>,
    /// The window's last pass had input: the main window's pass takes
    /// what it asked of the Library.
    touched: bool,
    /// The window's last pass asked a read of the host (the virtual
    /// folders as their tree shows): the main window's pass takes it.
    reads_asked: bool,
    /// The Library's stamp ([`Library::stamp`]) when the window last drew
    /// it: the main window's pass wakes the window only when it moved.
    drawn_stamp: Option<u64>,
    /// Where its home view is since the window opened: one opens in its
    /// centre once per opening, when none is open
    /// ([`Shell::library_window_frame`]).
    home: HomeStep,
}

/// The Library window's home view since the window opened.
#[derive(Default)]
enum HomeStep {
    /// To look for, once the window is shown.
    #[default]
    Due,
    /// Asked and not open yet: the views open before the ask, and what
    /// it keeps ([`crate::library_views::make_home`]).
    Asked(Vec<String>, Value),
    /// Open, or there already.
    Done,
}

/// The focus: its state shared with the window's content.
#[derive(Default)]
pub(super) struct LibraryFocus {
    pub(super) state: Rc<RefCell<LibraryWindow>>,
}

fn window_title() -> Message {
    Message::new("gui-library-window", "Library")
}

impl LibraryWindow {
    /// Whether the window, open, has something new to draw: the Library
    /// moved since it drew it, thumbnails or renders wait to be taken, or
    /// its own input asked the main window's pass something.
    fn has_news(&self) -> bool {
        if !self.open {
            return false;
        }
        if self.touched {
            return true;
        }
        let Some(library) = &self.library else {
            return false;
        };
        library
            .try_borrow()
            .is_ok_and(|l| self.drawn_stamp != Some(l.stamp()) || l.arrivals_waiting())
    }
}

impl WindowFocus for LibraryWindow {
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
        crate::i18n::text(ctx, window_title())
    }

    fn window_ui(&mut self, _ui: &mut egui::Ui) {
        // A centre-dock window: its panels are its content.
    }

    fn asks_main_pass(&self) -> bool {
        // The Library's asks (reads, writes, imports) are taken by the
        // main window's pass. A pass without input asks it only for a
        // read its drawing asked (the virtual folders read again after
        // photos came or went): the main pass takes the ask, so the two windows never
        // wake each other in a loop.
        self.touched || self.reads_asked
    }
}

impl LibraryWindow {
    /// The home view drew its Library in `ui` (`rect`, in its window's
    /// points): what the window's wake and the main window's pass follow
    /// ([`LibraryWindow::has_news`], [`WindowFocus::asks_main_pass`]).
    /// Drawn in an OS window of its own, its asks go to the main pass.
    pub(crate) fn home_drawn(
        &mut self,
        app: &AppHandle,
        ui: &egui::Ui,
        rect: Rect,
        library: &Library,
    ) {
        self.drawn = Some(rect);
        self.touched = ui
            .ctx()
            .input(|i| !i.events.is_empty() || i.pointer.any_down());
        self.reads_asked = library.wants_host_read();
        // What this pass drew, its own changes included.
        self.drawn_stamp = Some(library.stamp());
        if self.asks_main_pass() && ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            super::main_pass::ask(app, WINDOW);
        }
    }
}

impl Shell {
    /// `library.window`: opens the Library focus in its own window, or
    /// brings it to the front.
    pub(super) fn open_library_window(&mut self) {
        self.library_focus.state.borrow_mut().library = Some(self.focus.library.clone());
        super::focus_window::open(self.core.app.handle(), &self.library_focus.state);
    }

    /// Closes the Library focus, as its window's close button does.
    pub fn close_library_window(&mut self) {
        self.library_focus.state.borrow_mut().open = false;
    }

    /// The Library window's home view (a Results instance's id,
    /// `helios.vault#<n>`), once open: its gallery is the window's, for
    /// tests and agents.
    pub fn library_home_view(&self) -> Option<String> {
        crate::library_views::home_views(self.core.app.handle())
            .into_iter()
            .next()
    }

    /// The focus as it is, for tests and agents: open, and where it drew
    /// the Library last (`[x0, y0, x1, y1]`, in its window's points).
    pub fn library_window_state(&self) -> Value {
        let w = self.library_focus.state.borrow();
        let drawn = w.drawn.map(|r| [r.min.x, r.min.y, r.max.x, r.max.y]);
        json!({ "open": w.open, "drawn": drawn })
    }

    /// The live studio topologies, as the bus last heard them
    /// (`helios.panels.topologies`), for tests and agents.
    pub fn studio_topologies(&self) -> Value {
        self.topologies.borrow().to_json()
    }

    /// Each frame of the main window, before the panels are drawn: the
    /// studio topologies seen now (the main window's Library, the Library
    /// window, the Activity and Calibration windows, the Darkroom while
    /// the main window shows it), said on the bus when they changed; the
    /// Library window's chip follows them.
    pub(super) fn studio_topologies_frame(&mut self) {
        let handle = self.core.app.handle().clone();
        let window_open = self.library_focus.state.borrow().open;
        let mut templates = Vec::new();
        if self.activity_focus.state.borrow().is_open() {
            templates.push(&crate::panel_registry::ACTIVITY_TEMPLATE);
        }
        if self.calibration.state.borrow().is_open() {
            templates.push(&crate::panel_registry::CALIBRATION_TEMPLATE);
        }
        if crate::contexts::darkroom(&handle).is_some() {
            templates.push(&crate::panel_registry::DARKROOM_TEMPLATE);
        }
        let mut seen =
            crate::studio_topologies::seen(&handle, window_open.then_some(WINDOW), &templates);
        seen.extend(self.darkroom_window_seen());
        {
            let mut topologies = self.topologies.borrow_mut();
            topologies.update(seen);
            // The topology the user works in: the most recent one.
            if let Some(focused) = handle.focused_panel() {
                topologies.touch(focused.as_str());
            }
            if let Some(data) = topologies.news() {
                handle.publish("helios", None, crate::studio_topologies::TOPOLOGIES, data);
            }
        }
        // Items sent to a Studio that opened since (`send.to`).
        self.deliver_pending_sends();
    }

    /// Whom each consumer of the main window's Library follows, as the
    /// bus last heard it (`helios.panels.links`), for tests and agents.
    pub fn panel_links(&self) -> Value {
        self.contracts.borrow().to_json()
    }

    /// Each frame of the main window, before the panels are drawn: the
    /// Library's displays (the main Results and each Library view open)
    /// publish their photo in view, said on the bus when it changed
    /// (`helios.contract.photo-in-view`); the panel focused is the last
    /// focused provider; the links are said when they changed. The main
    /// Results always provide: its gallery holds the Library's selection
    /// while its panel is closed too (the Compare focus, whose culling
    /// strip follows it).
    pub(super) fn panel_contracts_frame(&mut self) {
        use crate::panel_contracts::{PHOTO_IN_VIEW, PHOTO_IN_VIEW_FACT};
        let handle = self.core.app.handle().clone();
        let mut providers: Vec<String> = vec![crate::library::RESULTS_PANEL.to_string()];
        providers.extend(crate::library_views::open_views(&handle));
        let mut board = self.contracts.borrow_mut();
        board.set_open(providers.clone());
        if let Some(focused) = handle.focused_panel() {
            board.focus(focused.as_str());
        }
        let mut said = Vec::new();
        if let Ok(mut library) = self.focus.library.try_borrow_mut() {
            for provider in &providers {
                let gallery = crate::library_views::gallery_of(provider);
                if !library.has_gallery(gallery) {
                    continue;
                }
                let value = crate::library_views::photo_in_view(&mut library, gallery);
                if board.publish(provider, PHOTO_IN_VIEW, value.clone()) {
                    said.push(json!({
                        "provider": provider,
                        "photo": value["photo"],
                        "selection": value["selection"],
                    }));
                }
            }
        }
        let links = board.news();
        drop(board);
        for data in said {
            handle.publish("helios", None, PHOTO_IN_VIEW_FACT, data);
        }
        if let Some(data) = links {
            handle.publish("helios", None, crate::panel_contracts::LINKS, data);
        }
    }

    /// Each frame of the main window: the focus's OS window opened or
    /// closed as the focus is.
    pub(super) fn library_window_frame(&mut self, ctx: &Egui) {
        let app = self.core.app.handle().clone();
        FRAME.follow(&app, ctx, &self.library_focus.state);
        self.library_home_frame(&app);
        // Its home view's Explore, paired while drawing: above its
        // Filters, now the drawing is over.
        crate::library_views::place_explore(&app, ctx);
        // Something came in for the window (thumbnails, renders, a read
        // answered, a mark, what its own input asked): it is said on the
        // bus, whose listener, registered for the window, wakes it
        // (`super::window_news`; the main window, where it is drawn,
        // needs no other pass). A main pass that brought nothing (a
        // hover, a drag elsewhere) leaves it idle.
        if self.library_focus.state.borrow().has_news()
            && app
                .window_viewport(&FRAME.id())
                .is_some_and(|v| app.window_group(v) != egui::ViewportId::ROOT)
        {
            super::window_news::say::<super::window_news::LibraryNews>(&std::sync::Arc::downgrade(
                &app.bus(),
            ));
        }
    }
}

impl Shell {
    /// Once per opening of the Library window, when it is shown: a home
    /// view opens in its centre unless one is open already (kept with
    /// the layout, wherever it was moved to). The first one takes the
    /// window's view a workspace written before kept
    /// (`library.views.window`), which then goes.
    fn library_home_frame(&mut self, app: &AppHandle) {
        let (open, step) = {
            let mut w = self.library_focus.state.borrow_mut();
            (w.open, std::mem::take(&mut w.home))
        };
        let step = match step {
            _ if !open => HomeStep::Due,
            HomeStep::Asked(before, state) => {
                match crate::library_views::make_home(app, &before, &state) {
                    Some(_) => HomeStep::Done,
                    None => HomeStep::Asked(before, state),
                }
            }
            HomeStep::Due if app.window_viewport(&FRAME.id()).is_none() => HomeStep::Due,
            HomeStep::Due if crate::library_views::home_views(app).is_empty() => {
                self.open_library_home(app)
            }
            HomeStep::Due | HomeStep::Done => HomeStep::Done,
        };
        self.library_focus.state.borrow_mut().home = step;
    }

    /// Opens a home view in the Library window's centre, keeping the
    /// window's view a workspace written before kept, which then goes.
    fn open_library_home(&mut self, app: &AppHandle) -> HomeStep {
        let old = self
            .workspace_state()
            .and_then(|s| s.bundle.template.library)
            .and_then(|l| l.views.get(crate::library::OLD_WINDOW_GALLERY).cloned());
        let state = {
            let mut library = self.focus.library.borrow_mut();
            crate::library_views::home_state(&mut library, old.as_ref())
        };
        let step = match crate::library_views::open_home(app, WINDOW) {
            Ok(before) => match crate::library_views::make_home(app, &before, &state) {
                Some(_) => HomeStep::Done,
                None => HomeStep::Asked(before, state),
            },
            Err(e) => {
                log::warn!(target: "helios", "the Library window's home view did not open: {e}");
                return HomeStep::Done;
            }
        };
        if old.is_some() {
            self.forget_old_window_view();
        }
        step
    }

    /// Drops the Library window's view a workspace written before the
    /// home view kept (`library.views.window`), now the home view's.
    fn forget_old_window_view(&mut self) {
        let Some(state) = self.workspace_state() else {
            return;
        };
        let mut library = state.bundle.template.library.unwrap_or_default();
        library.views.remove(crate::library::OLD_WINDOW_GALLERY);
        let library = (library != helios_template::LibraryDesc::default()).then_some(library);
        if let Err(e) = self.edit_workspace(
            &json!({ "library": library }),
            &helios_shell::commands::Origin::User,
        ) {
            log::warn!(target: "helios", "the Library window's old view not dropped: {e}");
        }
    }
}
