//! The Darkroom is a studio topology from its template
//! (`helios_gui::panel_registry::DARKROOM_TEMPLATE`): entering the place
//! builds it in the main window, the image its core, the film strip its
//! navigator, the Modules, History and Parameters its inspectors;
//! leaving gives the window back to the Library. A command asked from a
//! window holding only Darkroom panels (a detached Modules) is the
//! Darkroom's, and its undo walks the edit, not the library's history
//! the main window focused last.

use std::path::{Path, PathBuf};

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_pop::model::commands::Origin as PopOrigin;
use egui_pop::model::ids::PanelId;
use helios_gui::contexts::{self, Opened};
use helios_gui::dialogs::{Request, request_from};
use helios_gui::panel_registry::DARKROOM_TEMPLATE;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use helios_vault::{Changes, DocumentChange};
use serde_json::{Value, json};

use crate::view_undo::{EV, follow, set, value};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-darkroom-topology-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("photos")).unwrap();
    dir
}

/// A window on the workspace `photos` of `dir`, in the Library.
fn library(dir: &Path) -> Harness<'static, Shell> {
    let mut shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    shell.load_layout().unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    run(&mut h, "view.library", Value::Null);
    h
}

fn run(h: &mut Harness<'static, Shell>, command: &str, args: Value) {
    h.state_mut().run(command, args, Origin::User).unwrap();
    h.settle();
}

/// The Darkroom on a file of `dir`.
fn enter(h: &mut Harness<'static, Shell>, dir: &Path) {
    let photo = dir.join("photo.png");
    std::fs::write(&photo, b"a test fixture, not read").unwrap();
    contexts::open(
        h.state().app().handle(),
        &Opened::File(photo),
        &PopOrigin::User,
    );
    h.settle();
    assert_eq!(place(h), "helios.darkroom");
}

fn place(h: &Harness<'_, Shell>) -> String {
    h.state().app().handle().context().get("place").to_string()
}

/// The live topologies of `template`.
fn of(h: &Harness<'_, Shell>, template: &str) -> Vec<Value> {
    h.state().studio_topologies()["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["template"] == template)
        .cloned()
        .collect()
}

#[test]
fn entering_the_darkroom_builds_its_topology_from_the_template_and_leaving_gives_back_the_library()
{
    let dir = temp("enter");
    let mut h = library(&dir);
    assert!(of(&h, "darkroom").is_empty(), "no Darkroom in the Library");
    assert_eq!(of(&h, "library").len(), 1);
    enter(&mut h, &dir);
    let darkroom = of(&h, "darkroom");
    assert_eq!(darkroom.len(), 1, "{darkroom:?}");
    let n = &darkroom[0];
    assert_eq!(n["id"], "darkroom#1");
    assert_eq!(n["home"], "main");
    assert_eq!(n["core"], DARKROOM_TEMPLATE.core(), "the image its core");
    // Its panels are the template's, in its order, with its roles.
    let panels: Vec<(&str, &str)> = n["panels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["panel"].as_str().unwrap(), p["role"].as_str().unwrap()))
        .collect();
    let template: Vec<(&str, &str)> = DARKROOM_TEMPLATE
        .panels
        .iter()
        .map(|p| (p.panel, p.role.as_str()))
        .collect();
    assert_eq!(panels, template);
    // Back: the Library place, its topology, no Darkroom left.
    run(&mut h, "view.library", Value::Null);
    assert_eq!(place(&h), "helios.library");
    assert!(of(&h, "darkroom").is_empty(), "the Darkroom gone");
    assert_eq!(of(&h, "library").len(), 1, "the Library back");
    assert!(
        h.state()
            .app()
            .handle()
            .panel_visible(&PanelId::new(helios_gui::library::RESULTS_PANEL).unwrap()),
        "its photos shown again"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_darkroom_left_with_none_of_its_panels_is_laid_out_again_from_its_template() {
    let dir = temp("empty");
    let mut h = library(&dir);
    enter(&mut h, &dir);
    // Every template panel closed in the Darkroom: its topology goes.
    let app = h.state().app().handle().clone();
    for p in DARKROOM_TEMPLATE.panels {
        app.set_panel_visible(&PanelId::new(p.panel).unwrap(), false);
    }
    h.settle();
    assert!(of(&h, "darkroom").is_empty(), "no panel, no topology");
    // Out and back in: the template lays them out in their areas.
    run(&mut h, "view.library", Value::Null);
    enter(&mut h, &dir);
    let layout = h.state().layout();
    for p in DARKROOM_TEMPLATE.panels {
        let id = PanelId::new(p.panel).unwrap();
        assert!(app.panel_visible(&id), "{} shown", p.panel);
        assert_eq!(layout.area_of(&id), Some(p.area), "{} in its area", p.panel);
    }
    assert_eq!(of(&h, "darkroom").len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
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
fn undo_from_a_detached_darkroom_panel_walks_the_edit_not_the_library() {
    let root = crate::view_undo::temp("darkroom-topology-undo");
    let (mut h, _persist) = crate::view_undo::window(&root);
    let photo = root.join("photos").join("a.png");
    contexts::open(
        h.state().app().handle(),
        &Opened::File(photo),
        &PopOrigin::User,
    );
    follow(&mut h);
    assert_eq!(place(&h), "helios.darkroom");
    let ev0 = value(&h, EV);
    // The image's edit, then a step of the library's, the newest, the
    // main window's focus on the film strip (the library's history).
    set(&h, EV, 1.0, None);
    follow(&mut h);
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
    // The Modules in a window of their own: still the Darkroom's.
    crate::view_undo::run(&mut h, "helios.modules.detach", Value::Null);
    let modules = PanelId::new("helios.modules").unwrap();
    let viewport = egui_pop::api::workbench::window_id(&modules);
    assert_eq!(
        h.state().app().handle().window_panel(viewport),
        Some(modules),
        "the Modules detached"
    );
    crate::view_undo::focus(&mut h, "helios.filmstrip");
    assert_eq!(
        egui_pop::api::history::last_focused(h.state().app().handle()),
        Some(helios_gui::library_history::LIBRARY),
        "the main window focused the library's history last"
    );
    // Its Edit › Undo: the Darkroom's history, the edit.
    let ctx = h.ctx.clone();
    request_from(
        &ctx,
        viewport,
        Request::Run("edit.undo".into(), Value::Null, Origin::User),
    );
    follow(&mut h);
    let origin = h.state().last_command_origin();
    assert_eq!(origin["window"], "helios.modules");
    assert_eq!(origin["topology"], "darkroom#1");
    assert_eq!(value(&h, EV), ev0, "the edit undone");
    assert_eq!(library.line().undo.len(), 1, "the library's step kept");
    // The main window's Edit › Undo: the library's, as it focused.
    request_from(
        &ctx,
        egui::ViewportId::ROOT,
        Request::Run("edit.undo".into(), Value::Null, Origin::User),
    );
    follow(&mut h);
    assert!(library.line().undo.is_empty(), "the library's step undone");
    let _ = std::fs::remove_dir_all(&root);
}
