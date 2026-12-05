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
    let persist = Persist::new(
        SqliteStore::open(path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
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

/// The Physical tab only shows the tree the node's tree service built:
/// switched to, it shows it on its first frame, and no drawing asks the
/// node to count the folders (`library.folders`) or list its nodes.
#[test]
fn the_physical_tab_shows_the_tree_service_s_tree_and_counts_nothing() {
    let root = temp("service");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    // The host's turns since the start: the trees are read before any
    // tab asks.
    settle(&mut h, &mut persist, 0.5);
    let calls = persist
        .bus()
        .subscribe_kinds(&["helios.control.command"], None);

    h.state_mut()
        .run(
            "library.explorer",
            json!({ "mode": "physical" }),
            Origin::User,
        )
        .unwrap();
    h.settle();
    h.get_by_label("cloudy");
    h.get_by_label("photo-pool, 2");
    settle(&mut h, &mut persist, 1.0);
    let nodes = h.state().library().node_tree().expect("built").to_vec();
    assert_eq!(nodes.len(), 2, "this computer and the NAS");
    let asked: Vec<String> = calls
        .try_iter()
        .filter_map(|e| e.payload["id"].as_str().map(str::to_string))
        .filter(|id| id == "library.folders" || id == "nodes.list")
        .collect();
    assert!(asked.is_empty(), "the drawing asked {asked:?}");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_physical_tree_names_a_remote_node_and_its_volume_never_their_ids() {
    let root = temp("names");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    physical(&mut h, &mut persist);

    let nodes = h.state().library().node_tree().expect("counted").to_vec();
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
    assert_eq!(nas.volumes[0].folders[0].name, "M20 / 20231001");
    assert_eq!(
        nas.volumes[1].folders[0].name,
        "red_leader / nas / photo / Japon / DCIM"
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
    h.get_by_label("M20 / 20231001, 2");
    h.get_by_label("red_leader / nas / photo / Japon / DCIM, 1");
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

    h.get_by_label("red_leader / nas / photo / Japon / DCIM, 1")
        .click();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(errors(&h), Vec::<String>::new());
    assert_eq!(grid(&h), [id(4).hex()]);
    let key = format!("helios-node:{NAS}/node:{NAS}//red_leader/nas/photo/Japon/DCIM");
    assert_eq!(h.state().library().folder(), Some(key));

    // On the volume: its two photos.
    h.get_by_label("M20 / 20231001, 2").click();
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

    let nodes = h.state().library().node_tree().unwrap().to_vec();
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
        "M20 / 20231001, 2",
        "red_leader / nas / photo / Japon / DCIM, 1",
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

/// The owner's NAS as seen on 2026-12-03 (#5705): one `DCIM` reached in
/// three spellings, on two volumes of `cloudy` beside it.
/// - photos 10 to 13 in `112_PANA` to `115_PANA` on the volume mounted
///   at `/`, by their path inside it (`red_leader/nas/…`);
/// - photo 13 again in `115_PANA`, on no volume, by its absolute path
///   (`/red_leader/nas/…`): the same folder, the same photo;
/// - photo 14 in `116_PANA`, on no volume, its leading `/` lost
///   (`red_leader/nas/…`, the data bug of #5704);
/// - photos 2 and 3 on the ZFS volume, `M20/20231001`.
fn owner_vault(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in [2, 3, 10, 11, 12, 13, 14] {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
    }
    let dcim = "red_leader/nas/photo/Japon/DCIM";
    for (n, pana) in [(10, 112), (11, 113), (12, 114), (13, 115)] {
        store
            .put_location(
                &id(n),
                &on_nas("uuid:root", &format!("{dcim}/{pana}_PANA/p{n}.jpg"), true),
            )
            .unwrap();
    }
    let disk = format!("node:{NAS}");
    let loose = [
        (13, format!("/{dcim}/115_PANA/p13.jpg")),
        (14, format!("{dcim}/116_PANA/p14.jpg")),
    ];
    for (n, at) in loose {
        store
            .put_location(&id(n), &on_nas(&disk, &at, true))
            .unwrap();
    }
    for (n, name) in [(2, "M20/20231001/b.jpg"), (3, "M20/20231001/c.jpg")] {
        store
            .put_location(&id(n), &on_nas("uuid:55b9c0de", name, true))
            .unwrap();
    }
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
                "state": "online",
                "last_seen": u64::try_from(seen).unwrap(),
            })),
        )
        .unwrap();
    path
}

/// The owner's window: [`window`], the NAS's root volume known too,
/// last mounted at `/` there.
fn owner_window(root: &Path) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let path = owner_vault(root);
    let (mut h, mut persist) = window(root, &path);
    let volume = |id: &str, name: &str, mount: Option<&str>| Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: name.into(),
        label: Some(name.into()),
        kind: VolumeKind::Internal,
        last_seen: Some(helios_storage::LastSeen {
            at: 1_700_000_000,
            node: NAS.into(),
            mount: mount.map(PathBuf::from),
        }),
        ..Volume::remote("x", "y", name)
    };
    h.state_mut().library_mut().set_volumes(&[
        volume("uuid:root", "System", Some("/")),
        volume("uuid:55b9c0de", "photo-pool", None),
    ]);
    physical(&mut h, &mut persist);
    (h, persist)
}

const DCIM_ROW: &str = "red_leader / nas / photo / Japon / DCIM, 5";

#[test]
fn the_owner_dcim_spelt_three_ways_is_one_folder_with_its_five_children() {
    let root = temp("owner-dcim");
    let (h, persist) = owner_window(&root);

    let nodes = h.state().library().node_tree().expect("counted").to_vec();
    let nas = &nodes[1];
    let vols: Vec<_> = nas
        .volumes
        .iter()
        .map(|v| (v.id.as_deref(), v.name.as_str(), v.count))
        .collect();
    assert_eq!(
        vols,
        [
            (Some("uuid:root"), "System", 5),
            (Some("uuid:55b9c0de"), "photo-pool", 2)
        ],
        "the folders on no volume placed on the volume mounted at `/`: \
         no `Other folders` beside it, photo 13 counted once"
    );
    let system = &nas.volumes[0];
    assert_eq!(system.folders.len(), 1, "{:#?}", system.folders);
    let dcim = &system.folders[0];
    assert_eq!(
        (dcim.name.as_str(), dcim.count),
        ("red_leader / nas / photo / Japon / DCIM", 5),
        "the chain with no photo of its own compacted down to DCIM"
    );
    assert_eq!(dcim.full, "red_leader/nas/photo/Japon/DCIM", "its tip");
    let chain: Vec<&str> = dcim.chain.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(chain, ["red_leader", "nas", "photo", "Japon", "DCIM"]);
    let panas: Vec<_> = dcim
        .children
        .iter()
        .map(|c| (c.name.as_str(), c.count))
        .collect();
    assert_eq!(
        panas,
        [
            ("112_PANA", 1),
            ("113_PANA", 1),
            ("114_PANA", 1),
            ("115_PANA", 1),
            ("116_PANA", 1)
        ]
    );
    // The volume's other folder, compacted too.
    h.get_by_label("M20 / 20231001, 2");
    h.get_by_label(DCIM_ROW);
    for pana in ["112_PANA, 1", "116_PANA, 1"] {
        h.get_by_label(pana);
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_click_on_the_merged_dcim_through_accesskit_scopes_the_grid_to_it() {
    let root = temp("owner-click");
    let (mut h, mut persist) = owner_window(&root);
    assert_eq!(grid(&h).len(), 7);

    h.get_by_label(DCIM_ROW).click_accesskit();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(errors(&h), Vec::<String>::new());
    let key = format!("helios-node:{NAS}/uuid:root/red_leader/nas/photo/Japon/DCIM");
    assert_eq!(
        h.state().library().folder(),
        Some(key),
        "the folder in the volume's own spelling"
    );
    // The copies recorded in that spelling: 116_PANA's photo is recorded
    // only without its leading `/` (#5704) and joins once that is fixed.
    assert_eq!(
        grid(&h),
        [id(10).hex(), id(11).hex(), id(12).hex(), id(13).hex()]
    );
    // A child scopes to itself.
    h.get_by_label("112_PANA, 1").click_accesskit();
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(grid(&h), [id(10).hex()]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Physical tree of two volumes on the NAS, as drawn
/// (`tests/snapshots/explore-physical-two-volumes-pop-dark-1x.png`,
/// regenerated by the box's `gui-snapshots` job with
/// `test=remote_folders`).
#[test]
fn explore_physical_two_volumes_snapshot() {
    use crate::shot::Shots as _;
    let root = temp("owner-shot");
    let (mut h, persist) = owner_window(&root);
    let rows = [
        "This computer",
        "cloudy",
        "photo-pool, 2",
        DCIM_ROW,
        "116_PANA, 1",
    ];
    let cut = rows
        .iter()
        .map(|label| h.get_by_label(label).rect())
        .reduce(egui::Rect::union)
        .expect("rows");
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(h.try_shot_of("explore-physical-two-volumes-pop-dark-1x", cut.expand(4.0)));
    drop((h, persist, results));
    let _ = std::fs::remove_dir_all(&root);
}

/// One pass of the Library window's own OS window (egui's deferred
/// viewport), as eframe runs it apart from the main window's: no input.
fn window_pass(h: &mut Harness<'static, Shell>, window: egui::ViewportId) -> egui::FullOutput {
    use egui::{Pos2, RawInput, Rect, ViewportId, ViewportInfo};
    let cb = h.output().viewport_output[&window]
        .viewport_ui_cb
        .clone()
        .expect("the window is declared by the main window's last pass");
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
    let mut input = RawInput {
        viewport_id: window,
        screen_rect: Some(rect),
        time: Some(h.ctx.input(|i| i.time) + 1.0 / 60.0),
        ..Default::default()
    };
    input.viewports.insert(
        window,
        ViewportInfo {
            inner_rect: Some(rect),
            ..Default::default()
        },
    );
    input
        .viewports
        .insert(ViewportId::ROOT, ViewportInfo::default());
    let mut out = h.ctx.run_ui(input, |ui| cb(ui));
    // No painter for it (as egui-pop's `MultiWindow`).
    out.textures_delta.clear();
    out
}

/// The accessible names a window's pass drew.
fn drawn(out: &egui::FullOutput) -> Vec<String> {
    out.platform_output
        .accesskit_update
        .iter()
        .flat_map(|u| u.nodes.iter())
        .filter_map(|(_, n)| n.label().map(str::to_string))
        .collect()
}

/// The Physical tree of the Library window, in an OS window of its own,
/// stays when photos come or go (another node's library published again,
/// a scan): its last counts stay drawn while they are counted again, and
/// the window's pass, with no input, asks the main window's pass that
/// counts them (owner report on 0.99: the tree showed a few seconds, then
/// vanished).
#[test]
fn the_library_window_s_physical_tree_stays_when_photos_come_or_go() {
    use egui_pop::api::windows::WindowId;
    use helios_gui::library::explorer::Explorer;
    use helios_gui::shell::{LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND};

    let root = temp("window");
    let path = vault_file(&root, true);
    let (mut h, mut persist) = window(&root, &path);
    h.ctx.set_embed_viewports(false);
    h.state_mut()
        .run(LIBRARY_WINDOW_COMMAND, Value::Null, Origin::User)
        .unwrap();
    h.run_steps(3);
    // The window's home view on the Physical tree, kept with it.
    let home = h.state().library_home_view().expect("the home view");
    let state = json!({ "home": true, "explorer": Explorer::Physical });
    h.state()
        .app()
        .handle()
        .set_instance_payload(&egui_pop::model::ids::PanelId::new(&home).unwrap(), state)
        .unwrap();
    h.run_steps(2);
    let app = h.state().app().handle().clone();
    let win = app
        .window_viewport(&WindowId::new(LIBRARY_WINDOW))
        .expect("the Library's own window");
    let volume = "photo-pool, 2".to_string();

    // Counted once the window draws the tree: its passes and the main
    // window's, the host's turn between them.
    let mut shown = false;
    for i in 0..10 {
        shown = drawn(&window_pass(&mut h, win)).contains(&volume);
        if shown {
            break;
        }
        h.step();
        persist.frame_settled(h.state_mut(), 10.0 + f64::from(i));
    }
    assert!(shown, "the window's Physical tree is counted and drawn");

    // Photos come or go: the library read again by the main window's
    // pass, then the window's pass, with no input, draws it.
    let entries = h.state().library().entries.clone();
    h.state_mut().set_library(entries);
    h.step();
    assert_eq!(app.asks_waiting(), 0, "the main pass took every ask");
    let names = drawn(&window_pass(&mut h, win));
    assert!(
        names.contains(&volume),
        "the tree vanished while its folders are counted again: {names:?}"
    );
    // The window asked the main window's pass, which counts them again.
    assert!(
        app.asks_waiting() > 0,
        "the window's pass asked no main pass: its folders are never counted again"
    );
    h.step();
    persist.frame_settled(h.state_mut(), 30.0);
    h.step();
    assert!(
        drawn(&window_pass(&mut h, win)).contains(&volume),
        "the tree drawn from the new counts"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The search's text, as the field holds it.
fn search_text(h: &Harness<'_, Shell>) -> String {
    h.state().library().filter().text.clone()
}

/// Types `text` in the Filters' search field, as a hand does.
fn type_in_search(h: &mut Harness<'static, Shell>, text: &str) {
    h.get_by_label("Search images").click();
    h.run();
    // The caret at the text's end, wherever the click put it.
    h.key_press(egui::Key::End);
    h.run();
    h.event(egui::Event::Text(text.into()));
    for _ in 0..3 {
        h.run();
    }
}

/// The `folder:` key takes a node's name and a path, a path's end and
/// the stored key: each scopes the grid to the same folder, its count
/// the same, with no error.
#[test]
fn every_folder_form_scopes_the_grid_to_the_same_folder() {
    let root = temp("forms");
    let (mut h, mut persist) = owner_window(&root);
    let key = format!("helios-node:{NAS}/uuid:root/red_leader/nas/photo/Japon/DCIM/112_PANA");
    let mut at = 8.0;
    for form in [
        key.as_str(),
        "cloudy:/red_leader/nas/photo/Japon/DCIM/112_PANA",
        "cloudy:…/DCIM/112_PANA",
        "cloudy:.../112_PANA",
        "Japon/DCIM/112_PANA",
        "112_PANA",
    ] {
        let text = format!("folder:{}", helios_gui::library::quoted(form));
        h.state_mut()
            .library_mut()
            .set_filter(egui_pop::views::library::filter::Filter {
                text: text.clone(),
                ..Default::default()
            });
        settle(&mut h, &mut persist, at);
        at += 4.0;
        assert_eq!(errors(&h), Vec::<String>::new(), "{form}");
        assert_eq!(grid(&h), [id(10).hex()], "{form}: the same photo");
        assert_eq!(
            h.state().library().folder().as_deref(),
            Some(key.as_str()),
            "{form}: the same folder"
        );
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A click in Explore writes the folder's shortest readable form in the
/// search, and nothing the window shows (the field, a chip) holds a
/// node's key; the chip says the node and the folder's last levels.
#[test]
fn explore_writes_the_readable_form_and_no_chip_shows_a_node_key() {
    let root = temp("readable");
    let (mut h, mut persist) = owner_window(&root);
    h.get_by_label("112_PANA, 1").click_accesskit();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(grid(&h), [id(10).hex()]);
    assert_eq!(search_text(&h), "folder:cloudy:…/112_PANA");
    let english = |m: helios_core::Message| helios_i18n::message(&helios_i18n::I18n::new("en"), &m);
    let key = format!("helios-node:{NAS}/uuid:root/red_leader/nas/photo/Japon/DCIM/112_PANA");
    for term in [format!("folder:{key}"), search_text(&h)] {
        let chip = h.state().library().chip_words(&term, &english);
        assert!(!chip.contains("helios-node:"), "{chip}");
        assert!(chip.contains("cloudy › 112_PANA"), "{chip}");
    }
    // The field's text made a chip, as a space after it does.
    type_in_search(&mut h, " ");
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(grid(&h), [id(10).hex()], "the chip keeps the scope");
    for text in labels(&h) {
        assert!(!text.contains("helios-node:"), "a node key shown: {text:?}");
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Typing `folder:` offers the nodes; each `/` offers the folders one
/// level below, from the tree service's tree.
#[test]
fn each_slash_typed_after_folder_offers_the_level_below() {
    let root = temp("complete");
    let (mut h, mut persist) = owner_window(&root);
    let calls = persist
        .bus()
        .subscribe_kinds(&["helios.control.command"], None);
    let cloudy = |h: &Harness<'_, Shell>| h.query_all_by_label("cloudy").count();
    let before = cloudy(&h);
    type_in_search(&mut h, "folder:");
    assert_eq!(
        cloudy(&h),
        before + 1,
        "the NAS offered beside its tree row"
    );
    type_in_search(&mut h, "cloudy:/");
    h.get_by_label("red_leader");
    h.get_by_label("M20");
    type_in_search(&mut h, "red_leader/nas/photo/Japon/DCIM/");
    for pana in ["112_PANA", "113_PANA", "116_PANA"] {
        h.get_by_label(pana);
    }
    settle(&mut h, &mut persist, 8.0);
    let asked: Vec<String> = calls
        .try_iter()
        .filter_map(|e| e.payload["id"].as_str().map(str::to_string))
        .filter(|id| id == "library.folders" || id == "nodes.list")
        .collect();
    assert!(asked.is_empty(), "the completion asked {asked:?}");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}
