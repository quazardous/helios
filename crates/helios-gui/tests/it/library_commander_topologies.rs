//! Ergonomics S6, part 2: the Commander (the Compare panes template) is
//! two Library topologies side by side, as a two-pane file manager's
//! sides. The main grid with Explore and the main Filters is one; the
//! second grid, a commander's pane, with Filters of its own is the
//! other. F5 copies and F6 moves from the topology the user works in (the
//! focused panel's) to the other; Tab hands the keyboard to the other
//! side, which becomes the source. A Compare panes layout saved before
//! the pane had its own Filters gets them at its first draw.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::model::ids::PanelId;
use egui_pop::model::layout::Layout;
use egui_pop::model::panels::Area;
use helios_gui::library::commander::{COPY_COMMAND, MOVE_COMMAND};
use helios_gui::library::{EXPLORE_PANEL, Entry, FILTERS_PANEL, MAIN_GALLERY, RESULTS_PANEL};
use helios_gui::library_views::{SECOND_PANE, SECOND_PANE_FILTERS};
use helios_gui::studio_topologies::chip_id;
use helios_gui::{Shell, headless, helios_panels};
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
    let mut h = headless::harness(shell, vec2(1800.0, 1000.0));
    h.run_steps(3);
    h
}

/// Switches to the Compare panes template, as Window › Studio does.
fn panes(h: &mut Harness<'static, Shell>) {
    let app = h.state().app().handle().clone();
    assert!(egui_pop::api::arrangements::switch(&app, helios_gui::PANES).ok());
    h.run_steps(4);
}

fn payload(h: &Harness<'_, Shell>, id: &str) -> Value {
    h.state()
        .app()
        .handle()
        .instance_payload(&PanelId::new(id).unwrap())
}

/// The live topology whose core is `core`.
fn topology(h: &Harness<'_, Shell>, core: &str) -> Option<Value> {
    h.state().studio_topologies()["topologies"]
        .as_array()?
        .iter()
        .find(|n| n["core"] == core)
        .cloned()
}

/// The panels of the topology whose core is `core`.
fn members(h: &Harness<'_, Shell>, core: &str) -> Vec<String> {
    topology(h, core).map_or_else(Vec::new, |n| {
        n["panels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["panel"].as_str().unwrap().to_string())
            .collect()
    })
}

/// Albums `trip` and `best`; the main grid shows `trip`, the second
/// pane `best`; b selected in both.
fn two_albums(h: &mut Harness<'static, Shell>) {
    let album = |id: &str, name: &str, images: &[&str]| helios_vault::collections::Album {
        kind: helios_vault::collections::ALBUM,
        id: id.into(),
        name: name.into(),
        images: images.iter().map(|i| (*i).to_string()).collect(),
        rules: None,
        set: None,
        count: None,
    };
    h.state().library_mut().set_albums(vec![
        album("trip", "Trip", &["a", "b"]),
        album("best", "Best", &["b", "c"]),
    ]);
    for (gallery, id) in [(MAIN_GALLERY, "trip"), (SECOND_PANE, "best")] {
        h.state().library_mut().with_gallery(gallery, |l| {
            l.set_collection(Some(id));
            l.select_ids(&["b".to_string()]);
        });
    }
    h.run_steps(3);
}

/// Gives the keyboard to the panel `id`, as a click in it does.
fn focus(h: &mut Harness<'static, Shell>, id: &str) {
    let app = h.state().app().handle().clone();
    app.focus_panel(&PanelId::new(id).unwrap());
    h.run_steps(3);
}

/// Runs `command` as the palette does: its answer, from the history
/// when the shell queued it for its frame.
fn answer(h: &mut Harness<'static, Shell>, command: &str) -> Value {
    let out = h
        .state_mut()
        .run(command, json!({}), helios_shell::commands::Origin::User)
        .unwrap();
    h.run_steps(4);
    if out.get("queued") == Some(&Value::Bool(true)) {
        return last(h, command);
    }
    out
}

/// The result of the last run of `command`.
fn last(h: &Harness<'_, Shell>, command: &str) -> Value {
    h.state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == command)
        .unwrap_or_else(|| panic!("{command} never ran"))
        .result
        .unwrap()
}

#[test]
fn the_commander_opens_as_two_topologies_each_with_its_navigator() {
    let mut h = harness(None);
    panes(&mut h);
    let first = topology(&h, RESULTS_PANEL).expect("the main grid's topology");
    let second = topology(&h, SECOND_PANE).expect("the second pane's topology");
    assert_ne!(first["id"], second["id"]);
    assert_eq!(first["home"], "main");
    assert_eq!(second["home"], "main", "both sides in the main window");
    let left = members(&h, RESULTS_PANEL);
    for panel in [RESULTS_PANEL, EXPLORE_PANEL, FILTERS_PANEL] {
        assert!(left.iter().any(|p| p == panel), "{panel} in {left:?}");
    }
    assert!(!left.iter().any(|p| p == SECOND_PANE_FILTERS), "{left:?}");
    assert_eq!(members(&h, SECOND_PANE), [SECOND_PANE, SECOND_PANE_FILTERS]);
    // The second pane's Filters: on the end side, paired with it, its
    // topology's chip on both.
    let layout = h.state().layout();
    assert_eq!(
        layout.area_of(&PanelId::new(SECOND_PANE_FILTERS).unwrap()),
        Some(Area::EndSide)
    );
    assert_eq!(payload(&h, SECOND_PANE_FILTERS)["view"], SECOND_PANE);
    let name = format!("StudioTopology Library {}", second["index"]);
    for host in [SECOND_PANE, SECOND_PANE_FILTERS] {
        let chip = egui_pop::core::indicator::find(&h.ctx, &chip_id(host))
            .unwrap_or_else(|| panic!("a topology chip on {host}"));
        assert_eq!(chip.name.as_deref(), Some(name.as_str()), "{host}");
    }
    // Each side's navigator drives its own grid: the second pane's
    // Filters filter it alone.
    h.state()
        .library_mut()
        .with_gallery(SECOND_PANE, |l| l.set_collection(Some("x")));
    h.run_steps(3);
    let rect = h.state().target_rect(SECOND_PANE_FILTERS).unwrap();
    assert!(
        h.query_all_by_label("Album: x")
            .any(|n| rect.contains(n.rect().center())),
        "the second pane's restriction in its own Filters"
    );
    assert_eq!(
        h.state().library().collection(),
        None,
        "the main grid's own"
    );
}

#[test]
fn f5_copies_from_the_focused_side_to_the_other() {
    let mut h = harness(None);
    panes(&mut h);
    two_albums(&mut h);
    // The main grid focused: b goes to the second pane's album.
    focus(&mut h, RESULTS_PANEL);
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let out = last(&h, COPY_COMMAND);
    assert_eq!(out["done"], true, "{out}");
    assert_eq!(out["to"], json!({ "kind": "album", "id": "best" }));
    // The second side focused (its grid): the other way.
    focus(&mut h, SECOND_PANE);
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let out = last(&h, COPY_COMMAND);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "trip" }), "{out}");
    // Its Filters focused, the command run from the palette: the source
    // is still the second side's topology.
    focus(&mut h, SECOND_PANE_FILTERS);
    let out = answer(&mut h, COPY_COMMAND);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "trip" }), "{out}");
    // The main Explore focused: the first side's.
    focus(&mut h, EXPLORE_PANEL);
    let out = answer(&mut h, COPY_COMMAND);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "best" }), "{out}");
}

#[test]
fn f6_moves_from_the_focused_side_out_of_its_album() {
    let mut h = harness(None);
    panes(&mut h);
    two_albums(&mut h);
    focus(&mut h, SECOND_PANE);
    h.key_press(egui::Key::F6);
    h.run_steps(4);
    let out = last(&h, MOVE_COMMAND);
    assert_eq!(out["done"], true, "{out}");
    assert_eq!(out["images"], 1);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "trip" }));
    assert_eq!(out["from"], json!({ "kind": "album", "id": "best" }));
}

#[test]
fn tab_switches_the_side_and_so_the_source() {
    let mut h = harness(None);
    panes(&mut h);
    two_albums(&mut h);
    focus(&mut h, RESULTS_PANEL);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(
        h.state().focused().as_deref(),
        Some(SECOND_PANE),
        "Tab gave the keyboard to the other side"
    );
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let out = last(&h, COPY_COMMAND);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "trip" }), "{out}");
    // Back.
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(h.state().focused().as_deref(), Some(RESULTS_PANEL));
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let out = last(&h, COPY_COMMAND);
    assert_eq!(out["to"], json!({ "kind": "album", "id": "best" }), "{out}");
}

/// A Compare panes layout saved before the second pane had Filters of
/// its own (its kept state without paired panels, no `helios.filters#2`):
/// loaded, the pane gets its Filters on the end side, paired with it and
/// a member of its topology; saved again and loaded, no second one.
#[test]
fn an_old_saved_commander_layout_migrates() {
    let mut h = harness(None);
    panes(&mut h);
    let mut layout = h.state().layout();
    drop(h);
    assert!(layout.remove(&PanelId::new(SECOND_PANE_FILTERS).unwrap()));
    let mut saved: Value = serde_json::from_str(&layout.to_json()).unwrap();
    let instances = saved["instances"].as_array_mut().unwrap();
    instances.retain(|i| i["id"] != SECOND_PANE_FILTERS);
    for i in instances.iter_mut() {
        if i["id"] == SECOND_PANE {
            i["payload"] = json!({ "pane": true, "cursor": "b" });
        }
    }
    let old = Layout::from_json(&saved.to_string()).expect("the old layout reads");

    let mut h = harness(Some(old));
    let mut filters = None;
    for _ in 0..12 {
        filters = payload(&h, SECOND_PANE)["companions"][FILTERS_PANEL]
            .as_str()
            .filter(|f| !f.is_empty())
            .map(String::from);
        if filters
            .as_deref()
            .is_some_and(|f| payload(&h, f)["view"] == SECOND_PANE)
        {
            break;
        }
        h.run_steps(1);
    }
    let filters = filters.expect("the second pane's Filters paired");
    h.run_steps(3);
    assert_eq!(payload(&h, SECOND_PANE)["cursor"], "b", "its state kept");
    assert_eq!(
        h.state().layout().area_of(&PanelId::new(&filters).unwrap()),
        Some(Area::EndSide),
        "across from the main Filters"
    );
    assert!(members(&h, SECOND_PANE).contains(&filters));
    // Saved again and loaded: the same one, no second.
    let saved = h.state().layout().to_json();
    drop(h);
    let mut h = harness(Some(Layout::from_json(&saved).unwrap()));
    h.run_steps(6);
    let count = h
        .state()
        .app()
        .handle()
        .panel_instances(&PanelId::new(FILTERS_PANEL).unwrap())
        .iter()
        .filter(|p| p.is_instance())
        .count();
    assert_eq!(count, 1, "migrated once");
    assert_eq!(
        payload(&h, SECOND_PANE)["companions"][FILTERS_PANEL],
        filters.as_str()
    );
}
