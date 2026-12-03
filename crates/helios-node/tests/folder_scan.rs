//! The declared folders' scan (`helios_node::folder_scan`): a headless
//! node imports a folder's photos in place, writes nothing under it,
//! imports nothing twice, picks up a new file, skips a duplicate and
//! reads a modified file again; its scans run on a thread, asked for or
//! on their schedule, or on the files the folder watch saw touched. A file
//! read once and left out (a duplicate, a copy's source) is not read
//! again; a scan leaves one import record per folder.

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
use helios_node::node_config::{Folder, FolderImport, ScanTerms};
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
            power_aware: helios_node_core::power_aware::PowerAware::off(),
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
            every: Some(Duration::from_hours(6)),
            workers: 2,
            watch: false,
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

/// A small PNG of its own content (`n`), lossless: two `n` never give one
/// file.
fn tiny(path: &Path, n: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let img = image::RgbImage::from_fn(4, 4, |x, y| {
        image::Rgb([(n >> 8) as u8, n as u8, (x * 4 + y) as u8])
    });
    img.save(path).unwrap();
}

/// The import history's records of `folder`.
fn records(vault: &Vault<SqliteStore>, folder: &Path) -> usize {
    helios_library::import_history::list(vault, None)
        .unwrap()
        .iter()
        .filter(|r| r.sources == [folder.to_path_buf()])
        .count()
}

#[test]
fn skipped_duplicates_are_known_by_their_stat_and_not_hashed_again() {
    let p = Place::new("known-duplicates");
    let folder = p.0.join("archive");
    for n in 0..700 {
        tiny(&folder.join(format!("{}/{n}.png", n % 10)), n);
    }
    // 300 exact copies of photos of the folder, elsewhere in it.
    for n in 0..300 {
        std::fs::copy(
            folder.join(format!("{}/{n}.png", n % 10)),
            folder.join(format!("copies/{n}.png")),
        )
        .or_else(|_| {
            std::fs::create_dir_all(folder.join("copies"))?;
            std::fs::copy(
                folder.join(format!("{}/{n}.png", n % 10)),
                folder.join(format!("copies/{n}.png")),
            )
        })
        .unwrap();
    }
    let node = node(&p);
    let vault = node.vault().clone();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms {
            workers: 2,
            ..ScanTerms::default()
        },
    );
    scanner.settle = Duration::ZERO;

    let first = scanner.scan();
    assert_eq!(first.seen, 1000, "{first:?}");
    assert_eq!(first.hashed, 1000, "{first:?}");
    assert_eq!(first.imported, 700, "{first:?}");
    assert_eq!(first.duplicates, 300, "{first:?}");
    assert_eq!(first.failed, 0, "{first:?}");
    // One record for the folder, the two workers' reports summed.
    assert_eq!(records(&vault, &folder), 1);
    let record = &helios_library::import_history::list(&vault, None).unwrap()[0];
    assert_eq!(record.counts.added, 700);
    assert_eq!(record.counts.skipped, 300);

    // The second scan reads nothing: the duplicates are known sightings.
    let second = scanner.scan();
    assert_eq!(second.hashed, 0, "{second:?}");
    assert_eq!(second.known, 1000, "{second:?}");
    assert_eq!(second.candidates, 0, "{second:?}");
    assert_eq!(records(&vault, &folder), 1, "nothing imported, no record");

    // A duplicate whose modification time changed is read again.
    let touched = folder.join("copies/7.png");
    std::fs::File::options()
        .write(true)
        .open(&touched)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_hours(1))
        .unwrap();
    let third = scanner.scan();
    assert_eq!((third.candidates, third.hashed), (1, 1), "{third:?}");
    assert_eq!(third.duplicates, 1, "{third:?}");
    assert_eq!(scanner.scan().hashed, 0, "known again");
    node.stop();
}

#[test]
fn a_copy_folder_scanned_twice_copies_nothing_the_second_time() {
    let p = Place::new("copy-twice");
    let folder = p.0.join("incoming");
    let library = p.0.join("library");
    std::fs::create_dir_all(&library).unwrap();
    for n in 0..5 {
        tiny(&folder.join(format!("{n}.png")), n);
    }
    let node = node(&p);
    let vault = node.vault().clone();
    vault.set_library_folder(&library).unwrap();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder {
            path: folder.clone(),
            import: FolderImport::Copy,
            storage: None,
        }],
        ScanTerms::default(),
    );
    scanner.settle = Duration::ZERO;
    let first = scanner.scan();
    assert_eq!((first.hashed, first.imported), (5, 5), "{first:?}");
    let copies = tree(&library).len();

    let second = scanner.scan();
    assert_eq!(second.known, 5, "{second:?}");
    assert_eq!(second.hashed, 0, "{second:?}");
    assert_eq!(second.imported, 0, "{second:?}");
    assert_eq!(tree(&library).len(), copies, "nothing copied again");
    assert_eq!(records(&vault, &folder), 1);
    node.stop();
}

/// Scans of `folder` on their thread, every and watch as given, a short
/// settle.
fn scans(node: &VaultNode, folder: &Path, every: Option<Duration>, watch: bool) -> FolderScans {
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(folder)],
        ScanTerms {
            every,
            workers: 1,
            watch,
        },
    );
    scanner.settle = Duration::from_millis(500);
    let scans = FolderScans::start(scanner);
    assert!(
        until(Duration::from_secs(30), || scans.status().scans >= 1),
        "the scan at start ended in 30 s"
    );
    // The files written just before still settling at start are looked
    // at again once they settle: wait for that too, so the test's own
    // files are scanned alone.
    assert!(
        until(Duration::from_secs(30), || {
            let s = scans.status();
            !s.running && s.last.is_some_and(|l| l.settling == 0)
        }),
        "the files settling at start imported in 30 s"
    );
    scans
}

#[test]
fn watched_a_new_file_is_imported_once_it_settles_without_the_schedule() {
    let p = Place::new("watch-on");
    let folder = p.0.join("incoming");
    tiny(&folder.join("first.png"), 1);
    let node = node(&p);
    let vault = node.vault().clone();
    // No schedule: only the watch can bring the new file in.
    let scans = scans(&node, &folder, None, true);
    assert!(scans.status().watching, "the folder is watched");
    assert_eq!(scans.status().every_s, None);

    let new = folder.join("later/new.png");
    tiny(&new, 2);
    // Imported, and the scan that imported it ended: its counts are the
    // last ones (the vault has the file before the scan ends).
    assert!(
        until(Duration::from_secs(20), || vault
            .at_path(&new)
            .unwrap()
            .is_some()
            && !scans.status().running),
        "the new file imported once it settled"
    );
    let last = scans.status().last.unwrap();
    assert_eq!(last.seen, 1, "only the touched file listed: {last:?}");
    assert_eq!(last.imported, 1, "{last:?}");
    assert_eq!(last.settling, 0, "{last:?}");
    scans.stop();
    node.stop();
}

#[test]
fn with_watch_and_schedule_off_a_file_waits_for_scan_now() {
    let p = Place::new("watch-off");
    let folder = p.0.join("fed-by-helios");
    tiny(&folder.join("first.png"), 1);
    let node = node(&p);
    let vault = node.vault().clone();
    let scans = scans(&node, &folder, None, false);
    assert!(!scans.status().watching);
    let started = scans.status().scans;

    let dropped = folder.join("dropped.png");
    tiny(&dropped, 2);
    // Well past the settle: nothing scans on its own.
    std::thread::sleep(Duration::from_secs(2));
    assert!(vault.at_path(&dropped).unwrap().is_none(), "not imported");
    assert_eq!(scans.status().scans, started);

    scans.run(helios_node::folder_scan::NOW).unwrap();
    assert!(
        until(Duration::from_secs(30), || vault
            .at_path(&dropped)
            .unwrap()
            .is_some()),
        "imported on library.scan.now"
    );
    scans.stop();
    node.stop();
}

#[test]
fn a_file_settling_at_start_is_imported_once_it_settles_without_watch_or_schedule() {
    let p = Place::new("settling-at-start");
    let folder = p.0.join("incoming");
    // Written just before the node starts (a package's smoke test, a
    // copy that ends as the service starts): still settling at the scan
    // at start.
    let fresh = folder.join("fresh.png");
    tiny(&fresh, 3);
    let node = node(&p);
    let vault = node.vault().clone();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms {
            every: None,
            workers: 1,
            watch: false,
        },
    );
    scanner.settle = Duration::from_secs(3);
    let scans = FolderScans::start(scanner);
    assert!(
        until(Duration::from_secs(30), || scans.status().scans >= 1),
        "the scan at start ended in 30 s"
    );
    let first = scans.status().last.unwrap();
    assert_eq!(first.settling, 1, "still settling at start: {first:?}");
    assert_eq!(first.imported, 0, "{first:?}");
    // No watch, no schedule, no scan asked: the scan at start looks at
    // it again once it settled, not at the next full scan.
    assert!(
        until(Duration::from_secs(30), || vault
            .at_path(&fresh)
            .unwrap()
            .is_some()
            && !scans.status().running),
        "the file settling at start imported once it settled"
    );
    let last = scans.status().last.unwrap();
    assert_eq!(last.seen, 1, "only the settled file listed: {last:?}");
    assert_eq!(last.imported, 1, "{last:?}");
    assert_eq!(
        scans.status().scans,
        2,
        "one scan at start, one for the file"
    );
    scans.stop();
    node.stop();
}

/// A file the scan cannot read is counted failed and kept with its
/// reason, in the scan's status, for `helios report scan`.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_kept_with_its_reason() {
    use std::os::unix::fs::PermissionsExt as _;
    let p = Place::new("failure");
    let folder = p.0.join("archive");
    photo(&folder.join("a.jpg"), 3, 16);
    // A photo nobody may read: listed, its import fails.
    let locked = folder.join("broken.jpg");
    photo(&locked, 5, 16);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        // Run as root: every file is readable, nothing to fail.
        return;
    }
    let node = node(&p);
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms::default(),
    );
    scanner.settle = Duration::ZERO;
    let counts = scanner.scan();
    assert_eq!(counts.failed, 1, "{counts:?}");
    assert_eq!(counts.imported, 1, "{counts:?}");
    assert_eq!(counts.failures.len(), 1, "{counts:?}");
    assert_eq!(
        counts.failures[0].path,
        folder.join("broken.jpg").display().to_string()
    );
    assert!(!counts.failures[0].reason.is_empty());
    let status = serde_json::to_value(scanner.status()).unwrap();
    assert_eq!(
        status["last"]["failures"][0]["path"],
        folder.join("broken.jpg").display().to_string()
    );
    assert!(status["current"].is_null(), "no scan running");
    node.stop();
}

/// A storage folder is the library's storage: a copy another node sends
/// lands at its folders at the source, verified and recorded, and the
/// node's own scan of that folder meets it as a file it knows, the same
/// photo, never a second import; a photo the folder held before is
/// scanned as any other, and a read-only folder is never written.
#[cfg(unix)]
#[test]
fn a_copy_received_into_a_storage_folder_is_the_same_photo_to_its_scan() {
    use helios_node::{nodes, objects};
    use helios_storage::{Identity, Role, VolumeId, VolumeKind, detect};

    let p = Place::new("storage-recv");
    let folder = p.0.join("photo");
    tiny(&folder.join("2023/old.png"), 1);
    let node = node(&p);
    let vault = node.vault().clone();
    // The storage folder as the node's config makes it: a storage place.
    let place = Volume {
        id: VolumeId("folder:nas:photo".into()),
        identified_by: Identity::Uuid,
        kind: VolumeKind::Internal,
        roles: [Role::Storage].into(),
        mount: Some(folder.clone()),
        ..detect::weak("photo", None)
    };
    helios_storage::registry::remember(&*vault, &place, 1).unwrap();
    let server = objects::serve(
        vault.clone(),
        objects::Options {
            thumbs: None,
            volumes: Arc::new(vec![place.clone()]),
            map_dirs: vec![p.0.join("archive")],
            catalogue_kept: 5,
        },
        &p.0.join("o.sock"),
    )
    .unwrap();
    let token = nodes::run(&*vault, nodes::PAIRING, &serde_json::json!({})).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let link = objects::UnixLink(server.path().to_path_buf());
    let sent = p.0.join("pc/2024/Iceland/DSC_0042.png");
    tiny(&sent, 2);
    let id = helios_library::import::hash_file(&sent).unwrap();
    let put = |path: &str| {
        objects::put(
            &link,
            &objects::Put {
                token: &token,
                hash: id,
                support: place.id.as_str(),
                path,
                offset: 0,
            },
            &sent,
        )
    };
    let answer = put("2024/Iceland/DSC_0042.png").unwrap();
    assert_eq!(answer["verified"], true, "{answer}");
    let copy = folder.join("2024/Iceland/DSC_0042.png");
    assert_eq!(helios_library::import::hash_file(&copy).unwrap(), id);
    // No part file left in the storage folder.
    assert!(
        tree(&folder)
            .keys()
            .all(|f| !f.to_string_lossy().contains(".helios-part-")),
        "{:?}",
        tree(&folder)
    );

    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::storage(
            &folder,
            helios_storage::SupportClass::Protected,
        )],
        ScanTerms::default(),
    );
    scanner.settle = Duration::ZERO;
    let first = scanner.scan();
    // The photo it held before is imported; the copy, at most recorded
    // in place where it already is (the same content, the same photo).
    assert!(first.imported >= 1, "the photo it held before: {first:?}");
    assert_eq!(first.duplicates, 0, "{first:?}");
    let locations = vault.locations(&id).unwrap();
    assert_eq!(locations.len(), 1, "one place, the copy: {locations:?}");
    assert_eq!(locations[0].path, copy);
    // Sent again: the same content is the copy already, nothing written.
    let again = put("2024/Iceland/DSC_0042.png").unwrap();
    assert_eq!(again["already"], true, "{again}");
    assert!(!folder.join("2024/Iceland/DSC_0042 (2).png").exists());
    let second = scanner.scan();
    assert_eq!((second.hashed, second.imported), (0, 0), "{second:?}");
    drop(server);
    node.stop();
}

/// A power-aware node with no client connected: the scheduled scan's
/// timer does not fire (its deferral counted), and the batch a client
/// connecting runs imports the file.
#[test]
fn power_aware_the_scheduled_scan_waits_for_the_batch() {
    use helios_node_core::power_aware::{Deferred, PowerAware, Terms, Window};
    let p = Place::new("power-aware");
    let folder = p.0.join("archive");
    tiny(&folder.join("first.png"), 1);
    let node = node(&p);
    let vault = node.vault().clone();
    // Noon, outside the nightly window; no client yet.
    let power = PowerAware::new(
        Terms {
            enabled: true,
            window: Window::default(),
        },
        Box::new(|| 12 * 60),
    );
    let clients: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = clients.clone();
    power.clients_from(move || seen.lock().unwrap().clone());
    let gate = power.clone();
    let mut scanner = Scanner::new(
        node.importer().clone(),
        vec![Folder::in_place(&folder)],
        ScanTerms {
            every: Some(Duration::from_millis(200)),
            workers: 1,
            watch: false,
        },
    )
    .deferring(move || gate.may_run(Deferred::FolderScan));
    scanner.settle = Duration::ZERO;
    let scans = FolderScans::start(scanner);
    let batch = scans.clone();
    power.on_batch(Deferred::FolderScan, move || {
        batch.scan_now();
    });
    assert!(
        until(Duration::from_secs(30), || scans.status().scans >= 1
            && !scans.status().running),
        "the scan at start ran"
    );
    let started = scans.status().scans;
    let dropped = folder.join("dropped.png");
    tiny(&dropped, 2);
    assert!(
        until(Duration::from_secs(10), || {
            power.describe()["deferred"]["folder-scan"]
                .as_u64()
                .is_some_and(|n| n >= 3)
        }),
        "the timer came due and was deferred"
    );
    assert_eq!(scans.status().scans, started, "no scheduled scan ran");
    assert!(vault.at_path(&dropped).unwrap().is_none(), "not imported");

    clients.lock().unwrap().push("desktop".into());
    assert!(power.tick(), "the batch ran");
    assert!(
        until(Duration::from_secs(30), || vault
            .at_path(&dropped)
            .unwrap()
            .is_some()),
        "imported by the batch"
    );
    scans.stop();
    node.stop();
}
