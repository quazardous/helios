//! The sorts of the Library (`docs/design/library.md`, L3), driven as a
//! user drives them: the toolbar's sort menu and direction button sort
//! the pane they are in (`library.view.set`), kept with that pane in the
//! layout; an agent's `library.sort` sorts the library (the order the
//! vault reads the photos in), kept with the workspace. Neither is an
//! undo step, and the window reopened on the workspace sorts the same.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use egui_pop::model::ids::PanelId;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_template::SortDesc;
use helios_template::workspace::Files;
use helios_vault::capture::CAPTURED;
use helios_vault::fields::RATING;
use helios_vault::{Image, ImageId, Location, Order, Sort, Store};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-sort-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// Three photos: their file name, when they were taken, their stars.
const PHOTOS: [(u8, &str, u64, i64); 3] = [
    (1, "c.jpg", 100, 1),
    (2, "a.jpg", 300, 5),
    (3, "b.jpg", 200, 3),
];

/// A vault file holding [`PHOTOS`], each at its path under `dir`.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for (n, name, taken, stars) in PHOTOS {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store
            .put_location(&id(n), &Location::seen(dir.join(name), 10, 1, 1))
            .unwrap();
        store
            .set_field(&id(n), CAPTURED, Some(&json!(taken)))
            .unwrap();
        store
            .set_field(&id(n), RATING, Some(&json!(stars)))
            .unwrap();
    }
    path
}

/// A workspace made from a built-in template under `root`.
fn workspace(root: &Path) -> (PathBuf, PathBuf) {
    let config = root.join("config");
    let shell = Shell::new(helios_panels(), None);
    let catalogue = templates::catalogue(&shell.template_panels(), shell.specs());
    let created = templates::create_workspace(
        &templates::find("helios.import-cull-dedupe").unwrap(),
        &catalogue,
        &root.join("work"),
        &config,
    )
    .unwrap();
    (config, created.workspace)
}

/// A window on the workspace, its library filled from the vault at
/// `path`.
fn window(
    config: &Path,
    workspace: &Path,
    path: &Path,
) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let mut shell = Shell::builder(helios_panels(), Some(config.join("ui")))
        .workspace(workspace)
        .build();
    shell.load_layout().unwrap();
    shell.open_workspace(config, workspace).unwrap();
    let persist = Persist::new(
        SqliteStore::open(path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    (h, persist)
}

/// The file names the grid shows, in order.
fn grid(h: &Harness<'_, Shell>) -> Vec<String> {
    let library = h.state().library();
    library
        .shown()
        .iter()
        .map(|id| library.entry(id).unwrap().name.clone())
        .collect()
}

/// A few frames, the host's turn between them (as the desktop's loop).
fn settle(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64) {
    for i in 0..3 {
        h.settle();
        persist.frame_settled(h.state_mut(), at + f64::from(i));
    }
    h.settle();
}

/// The main Library pane's own sort, as its state in the layout keeps it.
fn pane_kept(h: &Harness<'_, Shell>) -> Value {
    h.state()
        .app()
        .handle()
        .instance_payload(&PanelId::new("helios.vault").unwrap())["sort"]
        .clone()
}

/// The library's sort, as the workspace keeps it.
fn kept(config: &Path, workspace: &Path) -> Option<SortDesc> {
    Files::new(config, workspace)
        .load()
        .unwrap()
        .bundle
        .template
        .library
        .and_then(|l| l.sort)
}

#[test]
fn the_pane_s_sort_is_the_layout_s_and_the_library_s_the_workspace_s() {
    let root = temp("scenario");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = window(&config, &ws, &path);
    // By capture time, oldest first: the default.
    assert_eq!(h.state().library().sort(), Order::asc(Sort::Captured));
    assert_eq!(
        h.state().library().gallery_sort(),
        Order::asc(Sort::Captured)
    );
    assert_eq!(grid(&h), ["c.jpg", "b.jpg", "a.jpg"]);
    assert_eq!(kept(&config, &ws), None, "the default is not written");
    let steps =
        |h: &Harness<'static, Shell>| h.state().values().lock().unwrap().all_undo_steps().len();
    let before = steps(&h);

    // The toolbar's menu, as a user picks in it, in the library: it
    // sorts the pane, the library's sort left as it is.
    h.state_mut()
        .run("view.library", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    h.settle();
    h.get_by_label("Sort by").click();
    h.settle();
    h.get_by_label("File name").click();
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(h.state().library().gallery_sort(), Order::asc(Sort::Name));
    assert_eq!(h.state().library().sort(), Order::asc(Sort::Captured));
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.jpg"]);
    // The direction button turns it around.
    h.get_by_label("Ascending: oldest, smallest or A first")
        .click();
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(h.state().library().gallery_sort(), Order::desc(Sort::Name));
    assert_eq!(grid(&h), ["c.jpg", "b.jpg", "a.jpg"]);
    // Kept with the pane in the layout, not with the workspace.
    assert_eq!(pane_kept(&h), json!({ "by": "name", "descending": true }));
    assert_eq!(kept(&config, &ws), None, "a pane's sort is the layout's");

    // An agent sorts the library by stars, in the library's direction
    // (ascending): the pane it works in shows the library's sort again.
    h.state_mut()
        .run(
            "library.sort",
            json!({ "by": "rating" }),
            Origin::Agent("test".into()),
        )
        .unwrap();
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(h.state().library().sort(), Order::asc(Sort::Rating));
    assert_eq!(h.state().library().gallery_sort(), Order::asc(Sort::Rating));
    assert_eq!(grid(&h), ["c.jpg", "b.jpg", "a.jpg"]);
    assert_eq!(pane_kept(&h), Value::Null, "the pane's own sort dropped");
    // A sort it does not know changes nothing.
    h.state_mut()
        .run("library.sort", json!({ "by": "colour" }), Origin::User)
        .unwrap();
    settle(&mut h, &mut persist, 25.0);
    assert_eq!(h.state().library().sort(), Order::asc(Sort::Rating));

    // A sort is view state: kept with the workspace, never an undo step.
    assert_eq!(steps(&h), before, "no sort is an undo step");
    assert_eq!(
        kept(&config, &ws),
        Some(SortDesc {
            by: "rating".into(),
            descending: false,
        })
    );
    drop((h, persist));

    // The window opened again on the workspace sorts as it was left.
    let (h, persist) = window(&config, &ws, &path);
    assert_eq!(h.state().library().sort(), Order::asc(Sort::Rating));
    assert_eq!(h.state().library().gallery_sort(), Order::asc(Sort::Rating));
    assert_eq!(grid(&h), ["c.jpg", "b.jpg", "a.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}
