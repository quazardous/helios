//! "Save Metadata to Files" (`docs/design/library.md`, L14): Ctrl+S in
//! the Library writes the selection's marks into each photo's XMP
//! sidecar through the node's `library.sidecars.write`, says it in the
//! bell, and leaves a sidecar changed outside Helios as it is, its photo
//! marked "changed outside".

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_vault::fields::{LABELS, RATING, TAGS, TITLE};
use helios_vault::rotation::ROTATION;
use helios_vault::{Image, ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;
use helios_xmp::metadata;
use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-save-metadata-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// Two photos with files in `dir`, the first marked and turned right.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for (n, name) in [(1, "a.jpg"), (2, "b.jpg")] {
        let file = dir.join(name);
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
    for (field, value) in [
        (RATING, json!(4)),
        (LABELS, json!(["red"])),
        (TAGS, json!(["Places|Lyon"])),
        (TITLE, json!("Quai")),
        (ROTATION, json!(1)),
    ] {
        store.set_field(&id(1), field, Some(&value)).unwrap();
    }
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

#[test]
fn ctrl_s_saves_the_selection_s_metadata_to_its_sidecars() {
    let root = temp("save");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    h.state_mut()
        .run("helios.vault.focus", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    h.key_press_modifiers(Modifiers::CTRL, Key::S);
    settle(&mut h, &mut persist, 10.0);

    let sidecar = root.join("a.jpg.xmp");
    let written = metadata::read(&std::fs::read_to_string(&sidecar).unwrap()).unwrap();
    assert_eq!(written.rating, Some(4));
    assert_eq!(written.labels, ["red"]);
    assert_eq!(written.keywords, ["Places|Lyon"]);
    assert_eq!(written.title.as_deref(), Some("Quai"));
    assert_eq!(written.orientation, Some(6), "turned right");
    assert!(root.join("b.jpg.xmp").exists());
    assert!(
        notices(&h)
            .iter()
            .any(|n| n.contains("Metadata saved to 2 files")),
        "{:?}",
        notices(&h)
    );

    // darktable changes the first sidecar; the next save leaves it.
    let theirs = std::fs::read_to_string(&sidecar)
        .unwrap()
        .replace("xmp:Rating=\"4\"", "xmp:Rating=\"1\"");
    std::fs::write(&sidecar, &theirs).unwrap();
    h.state_mut()
        .run(
            "library.metadata.save",
            json!({ "images": [id(1).hex()] }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), theirs);
    assert!(
        notices(&h)
            .iter()
            .any(|n| n.contains("1 changed outside Helios since the last save")),
        "{:?}",
        notices(&h)
    );
    let marked = persist.vault().changed_outside_images().unwrap();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].0, id(1));
    drop(h);
    let _ = std::fs::remove_dir_all(&root);
}
