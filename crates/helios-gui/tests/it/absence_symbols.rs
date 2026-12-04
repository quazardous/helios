//! A photo whose copies are all absent carries a symbol in the Library
//! grid that says why, with a tooltip, not the word "offline": a struck
//! cloud for a copy on another node not reached ("On cloudy, offline
//! since 17:42", from the node's last-seen time), the plugs for a copy on
//! a disk not plugged in ("On Ann's disk, unplugged"). The grid cell's
//! accessible name says the same words as the tooltip.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_storage::{Identity, Volume, VolumeKind};
use helios_vault::storage::VolumeId;
use helios_vault::{Image, ImageId, Location, Presence, Store, Vault};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-absence-symbols-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// When the NAS was last reached: a minute ago, so today's time.
fn last_seen_ms() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    u64::try_from(now.as_millis()).unwrap() - 60_000
}

/// Photo 1 on the NAS node `cloudy` (known, not reached), photo 2 on a
/// USB disk not plugged in, photo 3 at hand.
fn vault_file(dir: &Path, seen: u64) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in [1, 2, 3] {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
    }
    let on_nas = Location {
        presence: Presence::Offline,
        ..Location::seen(PathBuf::from("helios-node:v-nas/photos/a.jpg"), 10, 1, 1)
    };
    let on_usb = Location {
        volume: Some(VolumeId("uuid:usb".into())),
        rel_path: Some(PathBuf::from("b.jpg")),
        presence: Presence::Offline,
        ..Location::seen(dir.join("usb").join("b.jpg"), 10, 1, 1)
    };
    store.put_location(&id(1), &on_nas).unwrap();
    store.put_location(&id(2), &on_usb).unwrap();
    store
        .put_location(&id(3), &Location::seen(dir.join("c.jpg"), 10, 1, 1))
        .unwrap();
    Vault::new(store)
        .set_known_node(
            "n1",
            Some(&json!({
                "name": "cloudy",
                "vault_id": "v-nas",
                "state": "offline",
                "last_seen": seen,
            })),
        )
        .unwrap();
    path
}

fn window(root: &Path, path: &Path) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let config = root.join("config");
    let probe = Shell::new(helios_panels(), None);
    let catalogue = templates::catalogue(&probe.template_panels(), probe.specs());
    let workspace = templates::create_workspace(
        &templates::find("helios.import-cull-dedupe").unwrap(),
        &catalogue,
        &root.join("work"),
        &config,
    )
    .unwrap()
    .workspace;
    let mut shell = Shell::builder(helios_panels(), Some(config.join("ui")))
        .workspace(&workspace)
        .build();
    shell.load_layout().unwrap();
    shell.open_workspace(&config, &workspace).unwrap();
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

#[test]
fn absent_photos_show_a_node_or_a_disk_symbol_named_as_its_tooltip() {
    let root = temp();
    let seen = last_seen_ms();
    let path = vault_file(&root, seen);
    let (mut h, persist) = window(&root, &path);
    h.state_mut().library_mut().set_volumes(&[Volume {
        id: VolumeId("uuid:usb".into()),
        identified_by: Identity::Uuid,
        name: "Ann's disk".into(),
        label: Some("Ann's disk".into()),
        kind: VolumeKind::Removable,
        ..Volume::remote("x", "y", "Ann's disk")
    }]);
    h.settle();

    let time = helios_gui::library::seen_text(seen);
    assert!(
        time.len() == 5 && time.contains(':'),
        "today's last-seen is its time: {time}"
    );
    let on_node = format!("On cloudy, offline since {time}");
    let on_disk = "On Ann's disk, unplugged".to_string();
    let ctx = h.ctx.clone();
    let marks = |n: u8| h.state().library().badge_marks_of(&ctx, &id(n).hex());

    // Each symbol: its registry icon, named by its tooltip's words.
    assert_eq!(
        marks(1),
        vec![(Some("phosphor:cloud-slash".to_string()), on_node.clone())]
    );
    assert_eq!(
        marks(2),
        vec![(Some("phosphor:plugs".to_string()), on_disk.clone())]
    );
    assert!(marks(3).is_empty(), "{:?}", marks(3));

    // The grid's cells say the same words to assistive technology, and no
    // cell says the bare word "offline" any more.
    for said in [&on_node, &on_disk] {
        assert!(
            h.query_by_label_contains(&format!(" · {said}")).is_some(),
            "no cell named with `{said}`"
        );
    }
    assert!(
        h.query_by_label_contains(" · offline").is_none(),
        "a cell still says the word offline"
    );

    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}
