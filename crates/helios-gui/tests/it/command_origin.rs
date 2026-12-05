//! Commands carry their origin (`docs/design/ergonomics.md`, principle
//! 3): a command a window asks (a menu's item, a panel's request) runs
//! in the main window's pass, yet acts in the window, the topology and
//! the panel it was asked from (`helios_gui::command_origin`). Asked from
//! the Library window it acts on that window's topology, whatever the main
//! window focused last; its undo walks that topology's history.

use egui::vec2;
use egui_kittest::Harness;
use egui_pop::api::windows::WindowId;
use helios_gui::dialogs::{Request, request_from};
use helios_gui::library::Entry;
use helios_gui::shell::{LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use helios_vault::{Changes, DocumentChange};
use serde_json::{Value, json};

use crate::view_undo::{EV, focus, follow, set, temp, value, window};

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

/// The viewport the Library window is drawn in.
fn library_viewport(h: &Harness<'_, Shell>) -> egui::ViewportId {
    h.state()
        .app()
        .handle()
        .window_viewport(&WindowId::new(LIBRARY_WINDOW))
        .expect("the Library window is open")
}

/// `command` asked from the window drawn in `viewport`, as its menu
/// asks it: queued with that window, run in the main window's pass.
fn ask_from(h: &mut Harness<'_, Shell>, viewport: egui::ViewportId, command: &str, args: Value) {
    let ctx = h.ctx.clone();
    request_from(
        &ctx,
        viewport,
        Request::Run(command.into(), args, Origin::User),
    );
    h.run_steps(3);
}

#[test]
fn a_command_from_the_library_window_acts_on_its_topology_while_the_main_window_has_focus() {
    use egui_pop::model::ids::PanelId;
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries());
    let mut h = headless::harness(shell, vec2(1600.0, 1000.0));
    h.run();
    h.state_mut()
        .run(LIBRARY_WINDOW_COMMAND, Value::Null, Origin::User)
        .unwrap();
    h.run_steps(4);
    // The Library window's gallery on b.
    let home = h
        .state()
        .library_home_view()
        .expect("the Library window's home view is open");
    h.state()
        .app()
        .handle()
        .set_instance_payload(
            &PanelId::new(&home).unwrap(),
            json!({ "home": true, "cursor": "b" }),
        )
        .unwrap();
    h.run_steps(3);
    // The main window's gallery on a, the one the user worked in last.
    {
        let mut library = h.state().library_mut();
        library.with_gallery(helios_gui::library::MAIN_GALLERY, |l| l.select(0));
        library.focus_gallery(helios_gui::library::MAIN_GALLERY);
    }
    let library_window = library_viewport(&h);
    ask_from(&mut h, library_window, "vault.rate", json!({ "stars": 4 }));
    {
        let library = h.state().library();
        assert_eq!(library.entries[1].rating, 4, "the window's photo, b");
        assert_eq!(library.entries[0].rating, 0, "not the main window's a");
        assert_eq!(
            library.focused_gallery(),
            helios_gui::library::MAIN_GALLERY,
            "the gallery the user worked in is kept"
        );
    }
    let origin = h.state().last_command_origin();
    assert_eq!(origin["window"], LIBRARY_WINDOW);
    let topology = origin["topology"].as_str().expect("the window's topology");
    let topologies = h.state().studio_topologies();
    let held = topologies["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == topology)
        .expect("a live topology");
    assert_eq!(held["home"], LIBRARY_WINDOW, "the Library window's own");
    // The same command from the main window: its gallery's photo.
    ask_from(
        &mut h,
        egui::ViewportId::ROOT,
        "vault.rate",
        json!({ "stars": 2 }),
    );
    let library = h.state().library();
    assert_eq!(library.entries[0].rating, 2, "the main window's a");
    assert_eq!(library.entries[1].rating, 4);
}

/// One step of the library's history (an album's document changed).
fn album_changed() -> Changes {
    Changes {
        images: Vec::new(),
        documents: vec![DocumentChange {
            ns: "albums".into(),
            key: "trip".into(),
            before: None,
            after: Some(json!({ "name": "Trip" })),
        }],
    }
}

#[test]
fn undo_from_a_topology_undoes_that_topology_s_last_step() {
    let root = temp("command-origin-undo");
    let (mut h, _persist) = window(&root);
    let ev0 = value(&h, EV);
    // A step of the library's, then the image's edit, the newest, the
    // main window's focus on it.
    let library = h.state().library_history();
    library.set_apply(std::sync::Arc::new(|_, _| {
        Ok(helios_vault::Replayed::default())
    }));
    library
        .record(
            helios_gui::library_history::import_label(1),
            album_changed(),
            1.0,
        )
        .expect("a library step");
    focus(&mut h, "helios.viewport");
    set(&h, EV, 1.0, None);
    follow(&mut h);
    assert_eq!(
        egui_pop::api::history::last_focused(h.state().app().handle()),
        Some(helios_gui::history::scope_id(
            helios_values::HistoryScope::Image
        )),
        "the main window focused the image's edit last"
    );
    // The Library window's Edit › Undo: its topology's history.
    h.state_mut()
        .run(LIBRARY_WINDOW_COMMAND, Value::Null, Origin::User)
        .unwrap();
    follow(&mut h);
    let library_window = library_viewport(&h);
    ask_from(&mut h, library_window, "edit.undo", Value::Null);
    follow(&mut h);
    let line = library.line();
    assert!(line.undo.is_empty(), "the library's step undone");
    assert_eq!(line.redo.len(), 1);
    assert_eq!(
        value(&h, EV),
        Some(1.0),
        "the image's newer edit left alone"
    );
    // The main window's Edit › Undo: the image's edit, as before.
    ask_from(&mut h, egui::ViewportId::ROOT, "edit.undo", Value::Null);
    follow(&mut h);
    assert_eq!(value(&h, EV), ev0, "the main window's own history");
    assert_eq!(library.line().redo.len(), 1, "the library's untouched");
    let _ = std::fs::remove_dir_all(&root);
}
