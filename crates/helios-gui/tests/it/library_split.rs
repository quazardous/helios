//! Ergonomics S6: a Library view draws its photos alone; its Filters (and
//! for the Library window's home view its Photo details, the Metadata
//! panel) are panel instances of their own paired with it, placed by the
//! workbench, never a column the view splits off by hand. A view kept by
//! a workspace written before (0.95, its Filters drawn inside it) has its
//! Filters opened and paired at its first draw. The left split is the
//! workbench's, so it resizes as any area does; and moving a Library tab
//! (Explore) to another area leaves the Filters driving the grid.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::api::workbench::Change;
use egui_pop::model::ids::PanelId;
use egui_pop::model::layout::Layout;
use egui_pop::model::panels::Area;
use egui_pop::views::library::filter::Filter;
use helios_gui::library::{DETAILS_PANEL, EXPLORE_PANEL, Entry, FILTERS_PANEL};
use helios_gui::library_views::{OPEN_COMMAND, ViewState, open_views};
use helios_gui::shell::{LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};

/// Photos a, b and c.
fn entries() -> Vec<Entry> {
    ["a", "b", "c"]
        .iter()
        .map(|id| Entry {
            id: (*id).to_string(),
            name: format!("{id}.jpg"),
            ..Entry::default()
        })
        .collect()
}

fn harness(layout: Option<Layout>) -> Harness<'static, Shell> {
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries());
    if let Some(layout) = layout {
        shell.set_layout(layout);
    }
    let mut h = headless::harness(shell, vec2(1600.0, 1000.0));
    h.run_steps(3);
    h
}

fn run(h: &mut Harness<'_, Shell>, command: &str, args: Value) {
    h.state_mut().run(command, args, Origin::User).unwrap();
    h.run_steps(3);
}

fn payload(h: &Harness<'_, Shell>, id: &str) -> Value {
    h.state()
        .app()
        .handle()
        .instance_payload(&PanelId::new(id).unwrap())
}

/// The instance of `panel` paired with the view `view`, once open.
fn paired(h: &Harness<'_, Shell>, view: &str, panel: &str) -> Option<String> {
    let id = payload(h, view)["companions"][panel].as_str()?.to_string();
    let app = h.state().app().handle().clone();
    let open = app
        .panel_instances(&PanelId::new(panel).unwrap())
        .iter()
        .any(|p| p.as_str() == id);
    (open && payload(h, &id)["view"] == view).then_some(id)
}

/// Runs frames until `view`'s `panel` is paired with it.
fn wait_paired(h: &mut Harness<'_, Shell>, view: &str, panel: &str) -> String {
    for _ in 0..12 {
        if let Some(id) = paired(h, view, panel) {
            return id;
        }
        h.run_steps(1);
    }
    panic!("no {panel} paired with {view}: {}", payload(h, view));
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

/// Whether a node named `label` is drawn inside the panel `panel`.
fn drawn_in(h: &Harness<'_, Shell>, panel: &str, label: &str) -> bool {
    let Ok(rect) = h.state().target_rect(panel) else {
        return false;
    };
    h.query_all_by_label(label)
        .any(|n| rect.contains(n.rect().center()))
}

/// The Library window's home view opens with its Filters on the
/// window's start side and its Photo details (the Metadata panel) on its
/// end side, each an instance paired with it and a member of its
/// topology; the home view draws its photos alone, its Filters show its
/// own restriction.
#[test]
fn the_home_view_s_filters_and_photo_details_are_panels_of_their_own() {
    let mut h = harness(None);
    run(&mut h, LIBRARY_WINDOW_COMMAND, Value::Null);
    let home = h
        .state()
        .library_home_view()
        .expect("the home view is open");
    let filters = wait_paired(&mut h, &home, FILTERS_PANEL);
    let details = wait_paired(&mut h, &home, DETAILS_PANEL);
    h.run_steps(3);
    assert_eq!(
        place(&h, &filters),
        Some((LIBRARY_WINDOW.into(), Area::StartSide))
    );
    assert_eq!(
        place(&h, &details),
        Some((LIBRARY_WINDOW.into(), Area::EndSide))
    );
    assert_eq!(
        place(&h, &home),
        Some((LIBRARY_WINDOW.into(), Area::Center))
    );
    // The home view's own restriction, in its Filters, not in its grid.
    h.state_mut()
        .library_mut()
        .with_gallery(&home, |l| l.set_collection(Some("test")));
    h.run_steps(3);
    assert!(drawn_in(&h, &filters, "Album: test"), "in its Filters");
    assert!(!drawn_in(&h, &home, "Album: test"), "not beside its photos");
    assert!(drawn_in(&h, &home, "b.jpg"), "its photos");
    // The main gallery keeps its own (the embedded window draws over the
    // main window's panels, so their rects tell nothing here).
    assert_eq!(h.state().library().collection(), None);
    // Both members of the window's topology.
    let topologies = h.state().studio_topologies();
    let window = topologies["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["home"] == LIBRARY_WINDOW)
        .expect("the Library window's topology")
        .clone();
    let members: Vec<&str> = window["panels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["panel"].as_str().unwrap())
        .collect();
    assert!(members.contains(&filters.as_str()), "{members:?}");
    assert!(members.contains(&details.as_str()), "{members:?}");
}

/// A 0.95 workspace kept a Library view whose Filters were drawn inside
/// it, beside its photos: loaded, the view gets a Filters instance of
/// its own, paired with it, which draws its filter; asked once, so the
/// next load opens no second one.
#[test]
fn a_0_95_workspace_s_view_gets_its_filters_as_a_panel_of_their_own() {
    // The layout a 0.95 desktop saved: a Library view (`helios.vault#2`),
    // its kept state without paired panels, and no Filters instance.
    let mut h = harness(None);
    run(&mut h, OPEN_COMMAND, json!({ "place": "center" }));
    let view = open_views(h.state().app().handle())
        .pop()
        .expect("a view opened");
    let current = wait_paired(&mut h, &view, FILTERS_PANEL);
    let mut layout = h.state().app().handle().layout();
    let instance = PanelId::new(&current).unwrap();
    assert!(layout.remove(&instance));
    let mut saved: Value = serde_json::from_str(&layout.to_json()).unwrap();
    for i in saved["instances"].as_array_mut().unwrap() {
        if i["id"] == view {
            let state = ViewState {
                cursor: Some("b".into()),
                filter: Filter::parse("collection:test"),
                ..ViewState::default()
            };
            i["payload"] = serde_json::to_value(state).unwrap();
            assert!(i["payload"].get("companions").is_none());
        }
    }
    saved["instances"]
        .as_array_mut()
        .unwrap()
        .retain(|i| i["id"] != current);
    drop(h);
    let old = Layout::from_json(&saved.to_string()).expect("the 0.95 layout reads");
    assert!(
        old.instances
            .iter()
            .all(|i| !i.id.as_str().starts_with(FILTERS_PANEL)),
        "no Filters instance in a 0.95 layout"
    );

    let mut h = harness(Some(old));
    let filters = wait_paired(&mut h, &view, FILTERS_PANEL);
    h.run_steps(3);
    assert_eq!(payload(&h, &view)["cursor"], "b", "its state kept");
    assert_eq!(place(&h, &filters).map(|p| p.1), Some(Area::StartSide));
    assert!(
        drawn_in(&h, &filters, "Album: test"),
        "its Filters draw its filter"
    );
    // Saved again and loaded: the same one, no second.
    let saved = h.state().app().handle().layout().to_json();
    drop(h);
    let mut h = harness(Some(Layout::from_json(&saved).unwrap()));
    h.run_steps(6);
    assert_eq!(paired(&h, &view, FILTERS_PANEL), Some(filters));
    let count = h
        .state()
        .app()
        .handle()
        .panel_instances(&PanelId::new(FILTERS_PANEL).unwrap())
        .iter()
        .filter(|p| p.is_instance())
        .count();
    assert_eq!(count, 1, "migrated once");
}

/// A pointer drag from `from` to `to`, in steps.
fn drag(h: &mut Harness<'_, Shell>, from: egui::Pos2, to: egui::Pos2) {
    use egui::{Event, Modifiers, PointerButton};
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for k in 1..=6_u8 {
        let t = f32::from(k) / 6.0;
        h.event(Event::PointerMoved(from + (to - from) * t));
        h.run_steps(1);
    }
    h.event(button(to, false));
    h.run_steps(3);
}

/// The Library window's left split (its Filters beside its photos) is
/// the workbench's: dragging the edge between them widens the Filters
/// and narrows the photos, as any area resizes.
#[test]
fn the_library_window_s_left_split_resizes() {
    let mut h = harness(None);
    run(&mut h, LIBRARY_WINDOW_COMMAND, Value::Null);
    let home = h.state().library_home_view().unwrap();
    let filters = wait_paired(&mut h, &home, FILTERS_PANEL);
    h.run_steps(3);
    let before = h.state().target_rect(&filters).unwrap();
    let grid = h.state().target_rect(&home).unwrap();
    assert!(before.max.x <= grid.min.x, "{before:?} beside {grid:?}");
    // The edge between the two: the area's resize handle.
    let y = before.center().y;
    let edge = egui::pos2(before.max.x.midpoint(grid.min.x), y);
    drag(&mut h, edge, edge + vec2(80.0, 0.0));
    let after = h.state().target_rect(&filters).unwrap();
    let grid_after = h.state().target_rect(&home).unwrap();
    assert!(
        after.width() > before.width() + 40.0,
        "the Filters widened: {before:?} -> {after:?}"
    );
    assert!(
        grid_after.width() < grid.width() - 40.0,
        "the photos narrowed: {grid:?} -> {grid_after:?}"
    );
}

/// Explore dragged to another area (the end side): the Filters, panels
/// of their own, still drive the grid; nothing was split by hand, so
/// nothing is left behind.
#[test]
fn explore_moved_to_another_area_leaves_the_filters_driving_the_grid() {
    let mut h = harness(None);
    let app = h.state().app().handle().clone();
    app.change_workbench(Change::Move(
        PanelId::new(EXPLORE_PANEL).unwrap(),
        Area::EndSide,
    ));
    h.run_steps(3);
    assert_eq!(
        place(&h, EXPLORE_PANEL),
        Some(("main".into(), Area::EndSide))
    );
    assert!(h.state().target_rect(FILTERS_PANEL).is_ok(), "the Filters");
    // Typed in the Filters' search field: the main gallery's filter.
    let search = h.state().target_rect(FILTERS_PANEL).unwrap();
    h.query_all_by_label("Search images")
        .find(|n| search.contains(n.rect().center()))
        .expect("the Filters' search field")
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("rating>=3".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let filter = h.state().library().filter().clone();
    assert!(
        filter.min_rating == Some(3) || filter.text.contains("rating:>=3"),
        "the Filters drive the main gallery: {filter:?}"
    );
    // An album scoping the grid: its restriction shows in the Filters.
    h.state_mut().library_mut().set_collection(Some("test"));
    h.run_steps(3);
    assert!(drawn_in(&h, FILTERS_PANEL, "Album: test"));
}
