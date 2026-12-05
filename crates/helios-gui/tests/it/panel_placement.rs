//! Where a panel opens (rule A, `docs/design/ergonomics.md`): Helios
//! answers egui-pop's `pop.panel.home` from the studio topologies. The
//! owner's report: Window › Panels › Notices, asked from the Library
//! window, opened in the main window's bottom area while the main
//! window was closed.

use egui::vec2;
use egui_kittest::Harness;
use egui_pop::api::bus::{OpenPlace, PanelOpenAsk};
use egui_pop::api::windows::WindowId;
use egui_pop::api::workbench::Change;
use egui_pop::model::ids::PanelId;
use egui_pop::model::panels::Area;
use helios_gui::shell::{LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};

const NOTICES: &str = "egui_pop.notices";
const DETAILS: &str = helios_gui::library::DETAILS_PANEL;

/// The shell with the Library window open, in a window of its own.
fn with_library_window() -> Harness<'static, Shell> {
    let mut h = headless::harness(Shell::new(helios_panels(), None), vec2(1280.0, 800.0));
    h.ctx.set_embed_viewports(false);
    h.state_mut().draw_frame(true);
    h.run();
    h.state_mut()
        .run(LIBRARY_WINDOW_COMMAND, Value::Null, Origin::User)
        .unwrap();
    h.run_steps(3);
    h
}

/// The window and area `panel` is docked in (`main` for the main
/// window's areas).
fn place(h: &Harness<'_, Shell>, panel: &str) -> Option<(String, Area)> {
    let layout = h.state().app().handle().layout();
    let p = PanelId::new(panel).unwrap();
    if let Some((w, a)) = layout.window_place(&p) {
        return Some((w.to_string(), a));
    }
    layout.area_of(&p).map(|a| ("main".to_string(), a))
}

fn at(window: &str, area: Area) -> (String, Area) {
    (window.to_string(), area)
}

fn open_from(h: &mut Harness<'_, Shell>, panel: &str, origin: &str) {
    let ask = PanelOpenAsk::new(panel, OpenPlace::Last, "test").origin(origin);
    h.state().app().handle().open_panel(ask).unwrap();
    h.run_steps(2);
}

#[test]
fn notices_opened_from_the_library_window_never_land_in_a_closed_main_window() {
    let mut h = with_library_window();
    let app = h.state().app().handle().clone();
    // Notices shown once in the main window's bottom area, then closed:
    // its remembered place is there.
    open_from(&mut h, NOTICES, "main");
    assert_eq!(place(&h, NOTICES), Some(at("main", Area::Bottom)));
    app.change_workbench(Change::Hide(PanelId::new(NOTICES).unwrap()));
    h.run_steps(2);
    // The main window closed: the Library window moves into it.
    app.close_window(&WindowId::main());
    h.run_steps(3);
    let shown: Vec<String> = app
        .windows()
        .iter()
        .map(|w| w.id.as_str().to_string())
        .collect();
    assert!(!shown.iter().any(|w| w == "main"), "{shown:?}");
    // Window › Panels › Notices, from the Library window: the menu's
    // command, its origin the window it runs in.
    h.state_mut()
        .run(
            "workbench.panel.open",
            json!({ "panel": NOTICES, "place": "last" }),
            Origin::User,
        )
        .unwrap();
    h.run_steps(2);
    assert_eq!(place(&h, NOTICES), Some(at(LIBRARY_WINDOW, Area::Bottom)));
}

#[test]
fn notices_asked_from_the_library_window_open_there_while_the_main_window_shows() {
    let mut h = with_library_window();
    let app = h.state().app().handle().clone();
    open_from(&mut h, NOTICES, "main");
    app.change_workbench(Change::Hide(PanelId::new(NOTICES).unwrap()));
    h.run_steps(2);
    // A panel of no topology: the window it is asked from, not its last
    // place in the main window.
    open_from(&mut h, NOTICES, LIBRARY_WINDOW);
    assert_eq!(place(&h, NOTICES), Some(at(LIBRARY_WINDOW, Area::Bottom)));
}

#[test]
fn a_library_panel_opened_from_the_library_window_lands_in_that_window() {
    let mut h = with_library_window();
    let app = h.state().app().handle().clone();
    // The Commander layout shows Details in the main window's end side.
    assert_eq!(place(&h, DETAILS), Some(at("main", Area::EndSide)));
    // Closed, then the main window closed: its remembered place is in a
    // window no longer shown, so the topology it is asked from wins.
    app.change_workbench(Change::Hide(PanelId::new(DETAILS).unwrap()));
    h.run_steps(2);
    app.close_window(&WindowId::main());
    h.run_steps(3);
    assert_eq!(place(&h, DETAILS), None, "closed");
    open_from(&mut h, DETAILS, LIBRARY_WINDOW);
    assert_eq!(place(&h, DETAILS), Some(at(LIBRARY_WINDOW, Area::EndSide)));
    // A member of the Library window's topology now.
    let topologies = h.state().studio_topologies();
    let window = topologies["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["home"] == LIBRARY_WINDOW)
        .expect("the Library window's topology");
    assert!(
        window["panels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["panel"] == DETAILS && p["window"] == LIBRARY_WINDOW),
        "{topologies}"
    );
}

#[test]
fn a_library_panels_remembered_place_wins_while_its_window_is_open() {
    let mut h = with_library_window();
    let app = h.state().app().handle().clone();
    // Shown in the main window, then closed: remembered there.
    open_from(&mut h, DETAILS, "main");
    assert_eq!(place(&h, DETAILS), Some(at("main", Area::EndSide)));
    app.change_workbench(Change::Hide(PanelId::new(DETAILS).unwrap()));
    h.run_steps(2);
    assert_eq!(place(&h, DETAILS), None);
    // Asked from the Library window: back to its place, the main window
    // being open.
    open_from(&mut h, DETAILS, LIBRARY_WINDOW);
    assert_eq!(place(&h, DETAILS), Some(at("main", Area::EndSide)));
}
