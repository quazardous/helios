//! The Library's virtual folders over a vault: an import places each
//! photo in the folder mirroring its own, a library made before gets the
//! tree once, and the `library.vfolder.*` commands change only the
//! Library, each undone and redone.

use std::path::{Path, PathBuf};

use helios_core::ContentHash;
use helios_core::jobs::Jobs;
use helios_library::import::{self, Options};
use helios_library::vfolders::{self, run};
use helios_vault::vfolders::ROOT;
use helios_vault::{Image, ImageId, Location, MemoryStore, Store, Vault};
use serde_json::{Value, json};

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-vfolders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A small picture, its pixels made from `seed`: each seed another
/// content.
fn picture(path: &Path, seed: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(16, 12, |x, y| {
        image::Rgb([seed, (x * 9) as u8 ^ seed, (y * 13) as u8])
    })
    .save(path)
    .unwrap();
}

fn paths(vault: &Vault<MemoryStore>) -> Vec<(String, usize, usize)> {
    let tree = vault.vfolder_tree().unwrap();
    let mut out: Vec<(String, usize, usize)> = tree
        .subtree(ROOT)
        .into_iter()
        .skip(1)
        .map(|id| {
            let e = vault.vfolder_entry(id).unwrap();
            (e.path, e.direct, e.recursive)
        })
        .collect();
    out.sort();
    out
}

fn ok(vault: &Vault<MemoryStore>, command: &str, args: Value) -> (Value, helios_vault::Changes) {
    run(vault, command, &args).unwrap_or_else(|e| panic!("{command} {args}: {e}"))
}

#[test]
fn an_import_places_each_photo_in_the_folder_mirroring_its_own() {
    let p = Place::new("import");
    let japan = p.0.join("Japan");
    picture(&japan.join("2019/Kyoto/a.png"), 1);
    picture(&japan.join("2019/Kyoto/b.png"), 2);
    picture(&japan.join("2019/c.png"), 3);
    let alone = p.0.join("alone.png");
    picture(&alone, 4);
    let vault = Vault::new(MemoryStore::default());
    let jobs = Jobs::new(std::sync::Arc::default());
    let report = import::import(
        &vault,
        &jobs,
        &[japan.clone(), alone],
        &Options::default(),
        1000,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.added, 4);
    assert_eq!(
        paths(&vault),
        vec![
            ("Japan".into(), 0, 3),
            ("Japan/2019".into(), 1, 3),
            ("Japan/2019/Kyoto".into(), 2, 2),
        ]
    );
    // A file imported alone is at the root; the root holds them all.
    let root = vault.vfolder_entry(ROOT).unwrap();
    assert_eq!((root.direct, root.recursive), (1, 4));
    // The import's undo unlinks its photos and takes its folders back;
    // its redo puts them again. No file is touched.
    vault.revert(&report.changes).unwrap();
    assert!(paths(&vault).is_empty());
    assert_eq!(vault.vfolder_entry(ROOT).unwrap().recursive, 0);
    vault.replay(&report.changes).unwrap();
    assert_eq!(paths(&vault).len(), 3);
    assert_eq!(vault.vfolder_entry(ROOT).unwrap().recursive, 4);
    assert!(japan.join("2019/Kyoto/a.png").is_file());
    // Imported again: nothing new, no folder twice.
    let again = import::import(
        &vault,
        &jobs,
        &[japan],
        &Options::default(),
        1001,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(again.added, 0);
    assert_eq!(paths(&vault).len(), 3);
}

fn image(n: u8) -> Image {
    Image {
        id: ImageId(ContentHash([n; 32])),
        size: 100,
        partial: ContentHash([n + 1; 32]),
    }
}

/// A library made before virtual folders: its photos get the tree of
/// their copies' folders once, relative to the library folder, else to
/// their volume, else from the disk's root; a second opening adds nothing.
#[test]
fn a_library_made_before_gets_its_tree_once() {
    let mut store = MemoryStore::default();
    let library = PathBuf::from("/photos/library");
    let at = |n: u8, path: &str, rel: Option<&str>| {
        let mut l = Location::seen(PathBuf::from(path), 100, 5, 7);
        if let Some(rel) = rel {
            l.volume = Some(helios_vault::storage::VolumeId("disk-1".into()));
            l.rel_path = Some(PathBuf::from(rel));
        }
        (image(n), l)
    };
    for (img, l) in [
        at(1, "/photos/library/2019/Kyoto/a.nef", None),
        at(2, "/media/card/Trips/Nara/b.nef", Some("Trips/Nara/b.nef")),
        at(3, "/home/me/loose/c.jpg", None),
    ] {
        store.add_to_library(&img).unwrap();
        store.put_location(&img.id, &l).unwrap();
    }
    let vault = Vault::new(store);
    vault.set_library_folder(&library).unwrap();
    assert_eq!(vfolders::seed(&vault).unwrap(), 3);
    assert_eq!(
        paths(&vault),
        vec![
            ("2019".into(), 0, 1),
            ("2019/Kyoto".into(), 1, 1),
            ("Trips".into(), 0, 1),
            ("Trips/Nara".into(), 1, 1),
            ("home".into(), 0, 1),
            ("home/me".into(), 0, 1),
            ("home/me/loose".into(), 1, 1),
        ]
    );
    assert_eq!(vfolders::seed(&vault).unwrap(), 0, "idempotent");
    assert_eq!(paths(&vault).len(), 7);
}

/// The commands: list with counts, create, rename, move (refusing a
/// cycle), add as aliases, remove, delete (refusing photos unless they
/// are unlinked), photos paged; each change undone and redone.
#[test]
fn the_vfolder_commands_change_only_the_library_and_are_undone() {
    let mut store = MemoryStore::default();
    for n in 1..=3 {
        store.add_to_library(&image(n)).unwrap();
    }
    let vault = Vault::new(store);
    let hex = |n: u8| image(n).id.hex();
    let (made, create) = ok(&vault, vfolders::CREATE, json!({ "name": "Japan" }));
    let japan = made["folder"]["id"].as_u64().unwrap();
    ok(
        &vault,
        vfolders::CREATE,
        json!({ "parent": "Japan", "name": "Kyoto" }),
    );
    ok(&vault, vfolders::CREATE, json!({ "name": "Best" }));
    let (_, add) = ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": "Japan/Kyoto", "images": [hex(1), hex(2)] }),
    );
    ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": "Best", "images": [hex(2)] }),
    );
    ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": japan, "images": [hex(3)] }),
    );
    let (list, _) = ok(&vault, vfolders::LIST, json!({}));
    let rows: Vec<(String, u64, u64)> = list["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap().to_string(),
                f["direct"].as_u64().unwrap(),
                f["recursive"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![("Japan".into(), 1, 3), ("Best".into(), 1, 1)],
        "{list}"
    );
    assert_eq!(list["folder"]["recursive"], 3);
    // Photos, recursive by default, paged.
    let (page, _) = ok(
        &vault,
        vfolders::PHOTOS,
        json!({ "folder": "Japan", "limit": 2 }),
    );
    assert_eq!(
        (
            page["total"].as_u64(),
            page["images"].as_array().unwrap().len()
        ),
        (Some(3), 2)
    );
    let (own, _) = ok(
        &vault,
        vfolders::PHOTOS,
        json!({ "folder": "Japan", "recursive": false }),
    );
    assert_eq!(own["images"], json!([hex(3)]));
    // A cycle is refused, nothing changed.
    let cycle = run(
        &vault,
        vfolders::MOVE,
        &json!({ "folder": "Japan", "into": "Japan/Kyoto" }),
    )
    .unwrap_err();
    assert!(cycle.contains("below it"), "{cycle}");
    let (_, moved) = ok(
        &vault,
        vfolders::MOVE,
        json!({ "folder": "Japan/Kyoto", "into": "Best" }),
    );
    assert!(vault.vfolder_tree().unwrap().at("Best/Kyoto").is_some());
    vault.revert(&moved).unwrap();
    assert!(vault.vfolder_tree().unwrap().at("Japan/Kyoto").is_some());
    let (_, renamed) = ok(
        &vault,
        vfolders::RENAME,
        json!({ "folder": "Japan/Kyoto", "name": "Kyōto" }),
    );
    assert!(vault.vfolder_tree().unwrap().at("Japan/Kyōto").is_some());
    vault.revert(&renamed).unwrap();
    // Delete: refused while it holds photos, unless they are unlinked.
    let held = run(&vault, vfolders::DELETE, &json!({ "folder": "Best" })).unwrap_err();
    assert!(held.contains("unlink"), "{held}");
    let (_, deleted) = ok(
        &vault,
        vfolders::DELETE,
        json!({ "folder": "Best", "photos": "unlink" }),
    );
    assert!(vault.vfolder_tree().unwrap().at("Best").is_none());
    assert_eq!(vault.images().unwrap().len(), 3, "the photos stay");
    vault.revert(&deleted).unwrap();
    assert_eq!(vault.vfolders_of(&image(2).id).unwrap().len(), 2);
    // Remove, undone; add undone.
    let (_, removed) = ok(
        &vault,
        vfolders::REMOVE,
        json!({ "folder": "Japan/Kyoto", "images": [hex(1)] }),
    );
    assert!(vault.vfolders_of(&image(1).id).unwrap().is_empty());
    vault.revert(&removed).unwrap();
    assert_eq!(vault.vfolders_of(&image(1).id).unwrap().len(), 1);
    vault.revert(&add).unwrap();
    assert!(vault.vfolders_of(&image(1).id).unwrap().is_empty());
    vault.replay(&add).unwrap();
    assert_eq!(vault.vfolders_of(&image(1).id).unwrap().len(), 1);
    // A creation is not undone while the folder holds what came since:
    // kept.
    let kept = vault.revert(&create).unwrap();
    assert_eq!((kept.folders, kept.folders_kept), (0, 1));
    assert!(vault.vfolder_tree().unwrap().at("Japan").is_some());
    assert!(run(&vault, "library.vfolder.nope", &json!({})).is_err());
}

#[test]
fn list_all_gives_the_whole_tree_each_folder_before_its_own() {
    let mut store = MemoryStore::default();
    for n in 1..=2 {
        store.add_to_library(&image(n)).unwrap();
    }
    let vault = Vault::new(store);
    let hex = |n: u8| image(n).id.hex();
    ok(&vault, vfolders::CREATE, json!({ "name": "Japan" }));
    ok(
        &vault,
        vfolders::CREATE,
        json!({ "parent": "Japan", "name": "Kyoto" }),
    );
    ok(&vault, vfolders::CREATE, json!({ "name": "Best" }));
    ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": "Japan/Kyoto", "images": [hex(1), hex(2)] }),
    );
    let (list, changes) = ok(&vault, vfolders::LIST, json!({ "all": true }));
    assert!(changes.is_empty(), "a read changes nothing");
    let rows: Vec<(String, u64)> = list["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().to_string(),
                f["recursive"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Japan".into(), 2),
            ("Japan/Kyoto".into(), 2),
            ("Best".into(), 0)
        ],
        "{list}"
    );
    // Below a folder: only what it holds.
    let (below, _) = ok(
        &vault,
        vfolders::LIST,
        json!({ "parent": "Japan", "all": true }),
    );
    assert_eq!(below["folders"].as_array().unwrap().len(), 1, "{below}");
}

#[test]
fn list_with_photos_gives_each_folder_its_own_photos_not_those_below() {
    let mut store = MemoryStore::default();
    for n in 1..=3 {
        store.add_to_library(&image(n)).unwrap();
    }
    let vault = Vault::new(store);
    let hex = |n: u8| image(n).id.hex();
    ok(&vault, vfolders::CREATE, json!({ "name": "Japan" }));
    ok(
        &vault,
        vfolders::CREATE,
        json!({ "parent": "Japan", "name": "Kyoto" }),
    );
    ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": "Japan", "images": [hex(1)] }),
    );
    ok(
        &vault,
        vfolders::ADD,
        json!({ "folder": "Japan/Kyoto", "images": [hex(2), hex(3)] }),
    );
    let (list, _) = ok(
        &vault,
        vfolders::LIST,
        json!({ "all": true, "photos": true }),
    );
    let own = |i: usize| -> Vec<String> {
        let mut v: Vec<String> = list["folders"][i]["photos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_string())
            .collect();
        v.sort();
        v
    };
    assert_eq!(own(0), vec![hex(1)], "{list}");
    let mut kyoto = vec![hex(2), hex(3)];
    kyoto.sort();
    assert_eq!(own(1), kyoto, "{list}");
    // Not asked: no photos listed.
    let (plain, _) = ok(&vault, vfolders::LIST, json!({ "all": true }));
    assert!(plain["folders"][0].get("photos").is_none(), "{plain}");
}
