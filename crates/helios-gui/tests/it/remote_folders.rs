//! A library spread over two nodes: this computer and a NAS, `cloudy`,
//! whose photos sit on its ZFS volume and in folders on no volume known.
//! Explore's Physical tree names the NAS by its name with the node glyph,
//! its volume by its name, and its folders from the volume or the NAS's
//! disk, never with the node's key (`helios-node:<vault id>/…`). A click
//! on one of its folders scopes the grid, with no error; so does
//! `library.browse` with the folder's key or `{node, volume, path}`.
//! Offline, the NAS's row is struck and dimmed, its tip saying since
//! when, its folders still listed and dimmed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_storage::{Identity, Volume, VolumeKind};
use helios_vault::storage::VolumeId;
use helios_vault::{Image, ImageId, Location, Presence, Store, Vault};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

/// The NAS's vault id.
const NAS: &str = "26c3ae0d5f1e4b7a";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-remote-folders-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// A place on the NAS as the exchange records it.
fn on_nas(support: &str, path: &str, online: bool) -> Location {
    let key = format!("helios-node:{NAS}/{support}/{path}");
    Location {
        volume: Some(VolumeId(support.into())),
        rel_path: Some(PathBuf::from(path)),
        presence: if online {
            Presence::Present
        } else {
            Presence::Offline
        },
        ..Location::seen(PathBuf::from(key), 10, 1, 1)
    }
}

/// Photo 1 on this computer; 2 and 3 on the NAS's ZFS volume (`M20/…`);
/// 4 in a folder of the NAS on no known volume (its absolute path).
fn vault_file(dir: &Path, online: bool) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in 1..=4 {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
    }
    std::fs::create_dir_all(dir.join("here")).unwrap();
    std::fs::write(dir.join("here").join("a.jpg"), b"x").unwrap();
    store
        .put_location(
            &id(1),
            &Location::seen(dir.join("here").join("a.jpg"), 10, 1, 1),
        )
        .unwrap();
    let zfs = "uuid:55b9c0de";
    for (n, name) in [(2, "M20/20231001/b.jpg"), (3, "M20/20231001/c.jpg")] {
        store
            .put_location(&id(n), &on_nas(zfs, name, online))
            .unwrap();
    }
    store
        .put_location(
            &id(4),
            &on_nas(
                &format!("node:{NAS}"),
                "/red_leader/nas/photo/Japon/DCIM/d.jpg",
                online,
            ),
        )
        .unwrap();
    let seen = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        - 60_000;
    Vault::new(store)
        .set_known_node(
            "n1",
            Some(&json!({
                "name": "cloudy",
                "vault_id": NAS,
                "state": if online { "online" } else { "offline" },
                "last_seen": u64::try_from(seen).unwrap(),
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
    let persist = Persist::new(SqliteStore::open(path).unwrap(), Arc::new(Bus::new()));
    persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    h.settle();
    h.state_mut()
        .run("view.library", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    h.state_mut().library_mut().set_volumes(&[Volume {
        id: VolumeId("uuid:55b9c0de".into()),
        identified_by: Identity::Uuid,
        name: "photo-pool".into(),
        label: Some("photo-pool".into()),
        kind: VolumeKind::Internal,
        ..Volume::remote("x", "y", "photo-pool")
    }]);
    h.settle();
    (h, persist)
}

/// A few frames, the host's turn between them (as the desktop's loop).
fn settle(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64) {
    for i in 0..6 {
        h.settle();
        persist.frame_settled(h.state_mut(), at + f64::from(i));
    }
    h.settle();
}

fn physical(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>) {
    h.state_mut()
        .run(
            "library.explorer",
            json!({ "mode": "physical" }),
            Origin::User,
        )
        .unwrap();
    settle(h, persist, 1.0);
    settle(h, persist, 4.0);
}

fn grid(h: &Harness<'_, Shell>) -> Vec<String> {
    let library = h.state().library();
    let mut ids: Vec<String> = library.shown().clone();
    ids.sort();
    ids
}

fn errors(h: &Harness<'_, Shell>) -> Vec<String> {
    h.state()
        .notices()
        .iter()
        .filter(|n| n.level == helios_gui::dialogs::Level::Error)
        .map(|n| n.text.clone())
        .collect()
}

/// Every accessible label of the window, for what no row may say.
fn labels(h: &Harness<'_, Shell>) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![h.root()];
    while let Some(node) = stack.pop() {
        let n = node.accesskit_node();
        for text in [n.label(), n.description(), n.value()]
            .into_iter()
            .flatten()
        {
            out.push(text.clone());
        }
        stack.extend(node.children());
    }
    out
}

#[test]
fn the_physical_tree_names_a_remote_node_and_its_volume_never_their_ids() {
    let root = temp("names");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    physical(&mut h, &mut persist);

    let nodes = h.state().library().node_tree().expect("counted");
    let tops: Vec<_> = nodes
        .iter()
        .map(|n| (n.node.as_deref(), n.name.as_str(), n.online))
        .collect();
    assert_eq!(
        tops,
        [(None, "", true), (Some(NAS), "cloudy", true)],
        "this computer first, then the NAS by its name"
    );
    let nas = &nodes[1];
    let vols: Vec<_> = nas
        .volumes
        .iter()
        .map(|v| (v.id.as_deref(), v.name.as_str(), v.count))
        .collect();
    assert_eq!(
        vols,
        [(Some("uuid:55b9c0de"), "photo-pool", 2), (None, "", 1)]
    );
    // Folders named from the volume, or from the NAS's disk.
    assert_eq!(nas.volumes[0].folders[0].name, "M20/20231001");
    assert_eq!(
        nas.volumes[1].folders[0].name,
        "/red_leader/nas/photo/Japon/DCIM"
    );

    // Shown: the node's row with its glyph, the volume's, the folders'.
    h.get_by_label("This computer");
    let cloudy = h.get_by_label("cloudy");
    assert_eq!(
        cloudy.accesskit_node().description(),
        Some("cloudy: reached".to_string()),
        "reached: its tip, not said unavailable"
    );
    h.get_by_label("photo-pool, 2");
    h.get_by_label("M20/20231001, 2");
    h.get_by_label("/red_leader/nas/photo/Japon/DCIM, 1");
    // No node key, anywhere a person or a screen reader meets it.
    for text in labels(&h) {
        assert!(
            !text.contains("helios-node:") && !text.contains("node:") && !text.contains(NAS),
            "a raw node id shown: {text:?}"
        );
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_click_on_a_remote_folder_scopes_the_grid_with_no_error() {
    let root = temp("click");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    physical(&mut h, &mut persist);
    assert_eq!(grid(&h).len(), 4);

    h.get_by_label("/red_leader/nas/photo/Japon/DCIM, 1")
        .click();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(errors(&h), Vec::<String>::new());
    assert_eq!(grid(&h), [id(4).hex()]);
    let key = format!("helios-node:{NAS}/node:{NAS}//red_leader/nas/photo/Japon/DCIM");
    assert_eq!(h.state().library().folder(), Some(key));

    // On the volume: its two photos.
    h.get_by_label("M20/20231001, 2").click();
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(errors(&h), Vec::<String>::new());
    assert_eq!(grid(&h), [id(2).hex(), id(3).hex()]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn library_browse_scopes_to_a_remote_folder_by_key_or_by_place() {
    let root = temp("browse");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    physical(&mut h, &mut persist);

    h.state_mut()
        .run(
            "library.browse",
            json!({ "folder": { "node": NAS, "volume": "uuid:55b9c0de", "path": "M20" } }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(grid(&h), [id(2).hex(), id(3).hex()]);
    assert_eq!(
        h.state().library().folder().as_deref(),
        Some(format!("helios-node:{NAS}/uuid:55b9c0de/M20").as_str()),
        "the place's key, as a saved scope keeps it"
    );
    // A saved scope's key, as older workspaces hold it.
    h.state_mut()
        .run(
            "library.browse",
            json!({ "folder": format!("helios-node:{NAS}/node:{NAS}//red_leader/nas") }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(grid(&h), [id(4).hex()]);
    // `library.folder` takes the same key, never as this computer's path.
    h.state_mut()
        .run(
            "library.folder",
            json!({ "path": format!("helios-node:{NAS}/uuid:55b9c0de/M20/20231001") }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h, &mut persist, 16.0);
    assert_eq!(grid(&h), [id(2).hex(), id(3).hex()]);
    // A node alone is no folder: one clear refusal.
    let refused = h
        .state_mut()
        .run(
            "library.browse",
            json!({ "folder": format!("helios-node:{NAS}") }),
            Origin::User,
        )
        .unwrap_err();
    assert!(refused.contains("names a node"), "{refused}");
    h.state_mut()
        .run("library.browse", json!({ "folder": null }), Origin::User)
        .unwrap();
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(grid(&h).len(), 4);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_offline_node_is_struck_and_dimmed_its_folders_still_listed() {
    let root = temp("offline");
    let path = vault_file(&root, false);
    let (mut h, mut persist) = window(&root, &path);
    physical(&mut h, &mut persist);

    let nodes = h.state().library().node_tree().unwrap();
    assert!(!nodes[1].online);
    assert!(nodes[1].volumes.iter().all(|v| !v.online));
    let cloudy = h.get_by_label("cloudy");
    let tip = cloudy.accesskit_node().description().unwrap_or_default();
    assert!(
        tip.starts_with("Offline, Unavailable, On cloudy, offline since "),
        "its offline mark said first, then unavailable, the tip saying since when: {tip:?}"
    );
    // Still listed, dimmed (said unavailable).
    for label in [
        "photo-pool, 2",
        "M20/20231001, 2",
        "/red_leader/nas/photo/Japon/DCIM, 1",
    ] {
        let row = h.get_by_label(label);
        let said = row.accesskit_node().description().unwrap_or_default();
        assert!(said.starts_with("Unavailable"), "{label}: {said:?}");
    }
    for text in labels(&h) {
        assert!(
            !text.contains("helios-node:") && !text.contains(NAS),
            "a raw node id shown: {text:?}"
        );
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}
