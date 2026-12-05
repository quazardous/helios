//! What belongs to the main window as a window: how it renders and what
//! its pictures need, apart from the studio topologies it shows.
//!
//! A focus used to hold both a window's render state and the work done
//! in it (`docs/design/ergonomics.md`, principle 11: a focus is a
//! topology, windows are containers only). The work (the workspace, the
//! views and their selection, the edit's parameters, graph, masks,
//! scopes, decisions and history) is the topologies' and lives in
//! [`super::focus::Focus`]; the window keeps only what any window would
//! have whatever it shows: its viewport id, its named rectangles and
//! scale, its screenshots and recording, its title, zen mode's choice
//! and the image's own surface.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Rect;

use super::Shot;
use crate::snapshot::Recorder;

/// The main window's render state (see the module's docs).
pub(super) struct WindowState {
    /// The window: `ViewportId::ROOT` for the main window. Its display
    /// surfaces, title bar and pictures are keyed by it.
    pub(super) window: egui::ViewportId,
    /// Why the tab dragged last frame may not go where it is, as the
    /// workbench's drop hint said it: said when the tab is let go there.
    pub(super) drag_refusal: Option<String>,
    /// What held the screen last frame (the Settings app, its wizard,
    /// the focus screen): logged when it changes.
    pub(super) screen: super::trace::Screen,
    pub(super) rects: BTreeMap<String, Rect>,
    /// The window of each named rectangle drawn outside this one (a
    /// detached panel's).
    pub(super) rect_windows: BTreeMap<String, egui::ViewportId>,
    pub(super) pixels_per_point: f32,
    /// The screen's own scale, as of the last frame (none before it).
    pub(super) native_scale: Option<f32>,
    pub(super) shots: VecDeque<Shot>,
    /// The pictures asked by name, waiting for a frame that draws their
    /// target (see `Shell::take_pictures`).
    pub(super) pictures: Vec<super::Picture>,
    /// The screenshots asked for, as the window hands them back, oldest
    /// first: each answers the oldest of `shots`.
    pub(super) screenshots: Arc<Mutex<VecDeque<Arc<egui::ColorImage>>>>,
    pub(super) recording: Option<(String, Recorder)>,
    /// The workspace's name, which the window's title shows.
    pub(super) title: String,
    /// The panel zen mode shows when none is named, as the shell found it
    /// last frame ([`crate::display_surfaces::zen_choice`]), read by
    /// Helios's listener of `pop.zen.panel`.
    pub(super) zen_choice: Arc<Mutex<Option<String>>>,
    /// Zen mode's title as the shell found it last frame
    /// ([`crate::plugins::zen_label`]), read by Helios's listener of
    /// `pop.command.label`.
    pub(super) zen_label: Arc<Mutex<Option<String>>>,
    /// The image's own surface (Wayland), following the Wide-gamut
    /// preview setting.
    pub(super) image_surface: crate::display::ImageSurfaceSwitch,
}

impl WindowState {
    /// The state of the window drawn in `window`, before its first frame.
    pub(super) fn new(window: egui::ViewportId) -> WindowState {
        WindowState {
            window,
            drag_refusal: None,
            screen: super::trace::Screen::default(),
            rects: BTreeMap::new(),
            rect_windows: BTreeMap::new(),
            pixels_per_point: 1.0,
            native_scale: None,
            shots: VecDeque::new(),
            pictures: Vec::new(),
            screenshots: Arc::default(),
            recording: None,
            title: String::new(),
            zen_choice: Arc::default(),
            zen_label: Arc::default(),
            image_surface: crate::display::ImageSurfaceSwitch::default(),
        }
    }
}
