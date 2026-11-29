//! The declared folders' scan (`helios_node::folder_scan`): a headless
//! node imports a folder's photos in place, writes nothing under it,
//! imports nothing twice, picks up a new file, skips a duplicate and
//! reads a modified file again; its scans run on a thread, asked for or
//! on their schedule.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::until;

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_health::runner::Schedule;
use helios_node::folder_scan::{FolderScans, Scanner};
use helios_node::node_config::{Folder, ScanTerms};
use helios_node::vault_node::{Options, VaultNode};
use helios_storage::{Volume, Volumes};
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-folder-scan-{name}-{}", std::process::id()));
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

/// A node on a fresh vault under `p`, with no volume and no health run.
fn node(p: &Place) -> VaultNode {
    let file = p.0.join("vault.db");
    let vault = Vault::new(SqliteStore::open(&file).unwrap());
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let volumes: Arc<dyn Volumes> = Arc::new(Vec::<Volume>::new());
    VaultNode::start(
        vault,
        &file,
        bus,
        &jobs,
        Options {
            volumes,
            schedule: Schedule::new(
                Instant::now() + Duration::from_hours(1),
                Duration::from_hours(1),
                Duration::from_hours(1),
            ),
            clock: Duration::from_secs(1),
            hooks: Arc::new(egui_pop_hooks::Kernel::new()),
        },
    )
}

/// A small JPEG of its own content (`seed`), `side` pixels square.
fn photo(path: &Path, seed: u8, side: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let img = image::RgbImage::from_fn(side, side, |x, y| {
        image::Rgb([
            (x as u8).wrapping_mul(seed),
            (y as u8).wrapping_add(seed),
            seed,
        ])
    });
    img.save(path).unwrap();
}

/// Every entry under `root` (itself included): kind, size and
/// modification time, to the nanosecond.
fn tree(root: &Path) -> BTreeMap<PathBuf, (bool, u64, u128)> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let meta = std::fs::metadata(&dir).unwrap();
        let mtime = |m: &std::fs::Metadata| {
            m.modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        };
        out.insert(dir.clone(), (true, 0, mtime(&meta)));
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                dirs.push(path);
            } else {
                out.insert(path, (false, meta.len(), mtime(&meta)));
            }
        }
    }
    out
}

#[test]
fn a_declared_folder_is_imported_in_place_and_never_written() {
    let p = Place::new("in-place");
    let folder = p.0.join("archive");
    let (a, b, c) = (
        folder.join("a.jpg"),
        folder.join("2024/b.jpg"),
        folder.join("2024/trip/c.jpg"),
    );
    photo(&a, 3, 16);
    photo(&b, 5, 16);
    photo(&c, 7, 16);
    std::fs::write(folder.join("notes.txt"), "not a photo").unwrap();
    let node = node(&p);
    let vault = node.vault().clone();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms::default(),
    );
    scanner.settle = Duration::ZERO;

    let before = tree(&folder);
    let first = scanner.scan();
    assert_eq!(first.folders, 1);
    assert_eq!(first.seen, 3, "the three photos, not the text file");
    assert_eq!(first.candidates, 3);
    assert_eq!(first.imported, 3, "{first:?}");
    assert_eq!(first.failed, 0, "{first:?}");
    // Each photo's location is the original file, where it is.
    for f in [&a, &b, &c] {
        let (id, at) = vault
            .at_path(f)
            .unwrap()
            .unwrap_or_else(|| panic!("{} not in the vault", f.display()));
        assert_eq!(&at.path, f);
        assert!(at.present());
        assert!(vault.holds(&id).unwrap(), "{} in the library", f.display());
    }
    // Nothing written, renamed or touched under the folder.
    assert_eq!(tree(&folder), before, "the folder is as it was");

    // A second scan reads nothing: every file is known by its stat.
    let second = scanner.scan();
    assert_eq!(second.seen, 3);
    assert_eq!(second.known, 3, "{second:?}");
    assert_eq!(second.candidates, 0, "{second:?}");
    assert_eq!(second.imported, 0);

    // A new file is picked up.
    let d = folder.join("2025/d.jpg");
    photo(&d, 11, 16);
    let third = scanner.scan();
    assert_eq!((third.candidates, third.imported), (1, 1), "{third:?}");
    assert!(vault.at_path(&d).unwrap().is_some());

    // A duplicate of a photo the library holds is left out.
    let dup = folder.join("copies/a-again.jpg");
    std::fs::create_dir_all(dup.parent().unwrap()).unwrap();
    std::fs::copy(&a, &dup).unwrap();
    let fourth = scanner.scan();
    assert_eq!(fourth.candidates, 1, "{fourth:?}");
    assert_eq!(fourth.duplicates, 1, "{fourth:?}");
    assert_eq!(fourth.imported, 0, "{fourth:?}");

    // A modified file is read again: its new content is the photo there.
    let (old, _) = vault.at_path(&b).unwrap().unwrap();
    photo(&b, 13, 24);
    let fifth = scanner.scan();
    assert!(fifth.candidates >= 1, "{fifth:?}");
    assert_eq!(fifth.imported, 1, "{fifth:?}");
    let (new, at) = vault.at_path(&b).unwrap().unwrap();
    assert_ne!(new, old, "the new content is read");
    assert_eq!(at.size, std::fs::metadata(&b).unwrap().len());

    // Still nothing of Helios's under the folder: only the test's files.
    let after = tree(&folder);
    let ours: Vec<&PathBuf> = after.keys().filter(|k| !before.contains_key(*k)).collect();
    let expected: Vec<PathBuf> = vec![
        folder.join("2025"),
        d.clone(),
        folder.join("copies"),
        dup.clone(),
    ];
    for path in &ours {
        assert!(expected.contains(path), "{} written", path.display());
    }
    node.stop();
}

#[test]
fn the_scans_run_at_start_and_when_asked_with_their_status() {
    let p = Place::new("thread");
    let folder = p.0.join("incoming");
    photo(&folder.join("one.jpg"), 17, 16);
    let mut node = node(&p);
    let vault = node.vault().clone();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms {
            every: Duration::from_hours(6),
            workers: 2,
        },
    );
    scanner.settle = Duration::ZERO;
    let scans = FolderScans::start(scanner);
    assert!(
        until(Duration::from_secs(30), || scans.status().scans >= 1),
        "the scan at start ended in 30 s"
    );
    assert_eq!(scans.status().last.unwrap().imported, 1);
    assert!(vault.at_path(&folder.join("one.jpg")).unwrap().is_some());

    photo(&folder.join("two.jpg"), 19, 16);
    let answer = scans.run(helios_node::folder_scan::NOW).unwrap();
    assert_eq!(answer["asked"], true);
    assert!(
        until(Duration::from_secs(30), || scans.status().scans >= 2),
        "the scan asked for ended in 30 s"
    );
    let status = scans.run(helios_node::folder_scan::STATUS).unwrap();
    assert_eq!(status["last"]["imported"], 1, "{status}");
    assert_eq!(status["last"]["known"], 1, "{status}");
    assert_eq!(status["workers"], 2);
    assert_eq!(status["running"], false);
    scans.stop();
    // A node handle for its config's folders: none when there are none.
    assert!(
        node.run_folder_scans(Vec::new(), ScanTerms::default())
            .is_none()
    );
    node.stop();
}
