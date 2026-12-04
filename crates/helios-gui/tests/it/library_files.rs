//! Rename…, Move to Folder… and Find Missing Folder…
//! (`docs/design/library.md`, L15): each command asks what it needs in a
//! form, previews and asks before anything moves, then the node's
//! journaled job moves the photos' files with their sidecars and the bell
//! says it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_vault::{Image, ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-library-files-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// Two photos with files in `dir/in`, the first with darktable's sidecar.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    std::fs::create_dir_all(dir.join("in")).unwrap();
    for (n, name) in [(1, "a.jpg"), (2, "b.jpg")] {
        let file = dir.join("in").join(name);
        std::fs::write(&file, b"jpeg").unwrap();
        store
            .add_to_library(&Image {
                id: id(n),
                size: 4,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store
            .put_location(&id(n), &Location::seen(file, 4, 1, 1))
            .unwrap();
    }
    std::fs::write(dir.join("in/a.jpg.xmp"), b"<x/>").unwrap();
    path
}

fn window(root: &Path, path: &Path) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let config = root.join("config");
    let probe = Shell::new(helios_panels(), None);
    let catalogue = templates::catalogue(&probe.template_panels(), probe.specs());
    let created = templates::create_workspace(
        &templates::find("helios.import-cull-dedupe").unwrap(),
        &catalogue,
        &root.join("work"),
        &config,
    )
    .unwrap();
    let mut shell = Shell::builder(helios_panels(), Some(config.join("ui")))
        .workspace(&created.workspace)
        .build();
    shell.load_layout().unwrap();
    shell.open_workspace(&config, &created.workspace).unwrap();
    let persist = Persist::new(
        SqliteStore::open(path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    h.state_mut()
        .run("view.library", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    h.settle();
    (h, persist)
}

/// A few frames, the host's turn between them (as the desktop's loop).
fn settle(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64) {
    for i in 0..4 {
        h.settle();
        persist.frame_settled(h.state_mut(), at + f64::from(i));
    }
    h.settle();
}

fn notices(h: &Harness<'_, Shell>) -> Vec<String> {
    h.state().notices().iter().map(|n| n.text.clone()).collect()
}

fn title(h: &mut Harness<'static, Shell>) -> String {
    let current = h
        .state_mut()
        .run("dialog.current", Value::Null, Origin::User)
        .unwrap();
    current["title"].as_str().unwrap_or_default().to_string()
}

fn answer(h: &mut Harness<'static, Shell>, answer: Value) {
    h.state_mut()
        .run("dialog.answer", answer, Origin::Agent("t".into()))
        .unwrap();
}

fn select_both(h: &mut Harness<'static, Shell>) {
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
}

#[test]
fn rename_asks_a_pattern_previews_then_renames_with_the_sidecars() {
    let root = temp("rename");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    select_both(&mut h);
    h.state_mut()
        .run("library.renameFiles", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    assert_eq!(title(&mut h), "Rename Files");
    answer(&mut h, json!({ "values": { "pattern": "trip-{seq:2}" } }));
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(title(&mut h), "Rename 2 files?", "previewed, asked");
    assert!(root.join("in/a.jpg").exists(), "nothing moved before yes");
    answer(&mut h, json!({ "answer": "primary" }));
    settle(&mut h, &mut persist, 20.0);
    for there in ["trip-01.jpg", "trip-01.jpg.xmp", "trip-02.jpg"] {
        assert!(root.join("in").join(there).exists(), "{there}");
    }
    assert!(!root.join("in/a.jpg.xmp").exists());
    assert!(
        notices(&h).iter().any(|n| n.contains("2 files renamed")),
        "{:?}",
        notices(&h)
    );
}

#[test]
fn rename_refuses_a_collision_before_anything_moves() {
    let root = temp("collision");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    select_both(&mut h);
    h.state_mut()
        .run(
            "library.renameFiles",
            json!({ "pattern": "same" }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h, &mut persist, 10.0);
    assert!(
        notices(&h).iter().any(|n| n.contains("name collisions")),
        "{:?}",
        notices(&h)
    );
    assert!(root.join("in/a.jpg").exists() && root.join("in/b.jpg").exists());
}

#[test]
fn move_to_folder_asks_the_folder_and_moves_the_sidecars_along() {
    let root = temp("move");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    select_both(&mut h);
    h.state_mut()
        .run("library.moveToFolder", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    assert_eq!(title(&mut h), "Move to Folder");
    let out = root.join("out");
    answer(&mut h, json!({ "values": { "folder": out } }));
    settle(&mut h, &mut persist, 10.0);
    assert!(
        title(&mut h).starts_with("Move 2 files to"),
        "{}",
        title(&mut h)
    );
    answer(&mut h, json!({ "answer": "primary" }));
    settle(&mut h, &mut persist, 20.0);
    assert!(out.join("a.jpg").exists() && out.join("a.jpg.xmp").exists());
    assert!(out.join("b.jpg").exists());
    assert!(
        notices(&h).iter().any(|n| n.contains("2 files moved")),
        "{:?}",
        notices(&h)
    );
}

#[test]
fn find_missing_folder_asks_its_new_place_and_relinks_the_photos() {
    let root = temp("relink");
    let path = vault_file(&root);
    std::fs::rename(root.join("in"), root.join("moved")).unwrap();
    let (mut h, mut persist) = window(&root, &path);
    let from = root.join("in");
    h.state_mut()
        .run(
            "library.findMissingFolder",
            json!({ "from": from }),
            Origin::User,
        )
        .unwrap();
    h.settle();
    assert_eq!(title(&mut h), "Find Missing Folder");
    answer(&mut h, json!({ "values": { "to": root.join("moved") } }));
    settle(&mut h, &mut persist, 10.0);
    assert!(
        notices(&h)
            .iter()
            .any(|n| n.contains("Folder found: 2 photos relinked")),
        "{:?}",
        notices(&h)
    );
}
