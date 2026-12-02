//! The temporary support end to end, on temporary folders standing for
//! disks: an import over the library folder's quota sends whole virtual
//! folders to temp and never fails; one within quota touches no temp;
//! placement pushes the photos waiting on temp first, temp is emptied once
//! they meet their minimum elsewhere, and only then is the card safe to
//! format; below the temp disk's floor the import pauses.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_library::import::{self, Options, Placement};
use helios_library::temp::{Folder, Kind, Spool};
use helios_library::{backup, temp};
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind, detect, levels,
    registry,
};
use helios_vault::{MemoryStore, Vault};
use serde_json::Value;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("helios-temp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn disk(id: &str, mount: &Path, roles: &[Role], terms: Option<SupportTerms>) -> Volume {
    std::fs::create_dir_all(mount).unwrap();
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        kind: VolumeKind::External,
        mount: Some(mount.to_path_buf()),
        roles: roles.iter().copied().collect(),
        support: terms,
        ..detect::weak(id, None)
    }
}

/// A small JPEG, padded to about 10 kB with bytes of its own, dated by
/// its modification time on day `day` of June 2024 (a picture is dated so
/// when it has no raw's capture time).
fn photo(path: &Path, seed: u8, day: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[seed; 8 * 8 * 3], 8, 8, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes.extend((0..10_000u32).map(|i| (i as u8).wrapping_mul(seed) ^ seed));
    std::fs::write(path, bytes).unwrap();
    // 2024-06-01 12:00 UTC, then a day per `day`.
    let at =
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_717_243_200 + u64::from(day - 1) * 86_400);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// A laptop: a library disk with `quota` bytes, a temp folder (floor
/// `floor`), a card of three folders' worth of photos (three days, two
/// photos each).
struct Laptop {
    p: Place,
    vault: Vault<MemoryStore>,
    bus: Arc<Bus>,
    jobs: Jobs,
    lib: Volume,
    card: PathBuf,
    spool: PathBuf,
}

fn laptop(name: &str, quota: u64, floor: u64) -> Laptop {
    let p = Place::new(name);
    let vault = Vault::new(MemoryStore::default());
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let lib = disk(
        "uuid:lib",
        &p.join("libdisk"),
        &[Role::Library],
        Some(SupportTerms {
            quota: Some(quota),
            ..SupportTerms::default()
        }),
    );
    registry::record(&vault, std::slice::from_ref(&lib), "laptop", 10, None).unwrap();
    registry::save(&vault, &lib).unwrap();
    let spool = p.join("spool");
    Spool {
        folders: vec![Folder {
            path: spool.clone(),
            kind: Kind::Large,
            quota: None,
        }],
        floor,
    }
    .save(&vault)
    .unwrap();
    let card = p.join("EOS_DIGITAL");
    for day in 1..=3u32 {
        for k in 0..2u8 {
            let seed = u8::try_from(day).unwrap() * 10 + k + 1;
            photo(
                &card.join(format!("DCIM/100CANON/d{day}-{k}.jpg")),
                seed,
                day,
            );
        }
    }
    Laptop {
        p,
        vault,
        bus,
        jobs,
        lib,
        card,
        spool,
    }
}

impl Laptop {
    fn library(&self) -> PathBuf {
        self.p.join("libdisk/Library")
    }

    fn options(&self, cancel: Option<Arc<AtomicBool>>) -> Options {
        Options {
            placement: Placement::Copy {
                into: Some(self.library()),
            },
            signals: false,
            mounted: Some(vec![self.lib.clone()]),
            cancel,
            ..Options::default()
        }
    }

    fn import(&self) -> import::Report {
        import::import(
            &self.vault,
            &self.jobs,
            std::slice::from_ref(&self.card),
            &self.options(None),
            100,
            &mut |_: &Value| {},
        )
        .unwrap()
    }
}

/// The files under `dir`, by path relative to it, hidden folders left out.
fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                todo.push(path);
            } else {
                out.push(path.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    out.sort();
    out
}

/// Each folder's photos are about 20.6 kB: 45 kB of room takes two.
const ROOM_FOR_TWO: u64 = 45_000;

#[test]
fn an_import_over_quota_sends_whole_folders_to_temp_and_never_fails() {
    let l = laptop("overflow", ROOM_FOR_TWO, 0);
    let report = l.import();
    assert_eq!((report.added, report.failed), (6, 0), "{report:?}");
    assert_eq!(report.temp, 2, "{report:?}");
    // Two whole folders local, the third whole on temp.
    assert_eq!(
        files_under(&l.library()),
        [
            "2024/2024-06-01/d1-0.jpg",
            "2024/2024-06-01/d1-1.jpg",
            "2024/2024-06-02/d2-0.jpg",
            "2024/2024-06-02/d2-1.jpg",
        ]
    );
    assert_eq!(
        files_under(&l.spool),
        ["2024/2024-06-03/d3-0.jpg", "2024/2024-06-03/d3-1.jpg"]
    );
    let spool = Spool::load(&l.vault).unwrap();
    assert_eq!(temp::waiting(&l.vault, &spool).unwrap().len(), 2);
    // The card keeps the only other copy of the photos on temp.
    let card = &report.cards[0];
    assert_eq!((card.missing, card.waiting), (0, 2), "{card:?}");
    assert!(!card.safe_to_format);
    assert!(
        card.said().contains("waiting to leave this machine"),
        "{}",
        card.said()
    );
}

#[test]
fn an_import_within_quota_touches_no_temp() {
    let l = laptop("within", 1_000_000, 0);
    let report = l.import();
    assert_eq!((report.added, report.temp), (6, 0), "{report:?}");
    assert_eq!(files_under(&l.library()).len(), 6);
    assert!(!l.spool.exists(), "no temp folder made");
}

fn default_rule() -> levels::Rule {
    use helios_storage::SupportClass::{Normal, Protected};
    levels::Rule {
        name: "Default".into(),
        query: String::new(),
        minimum: vec![
            levels::Alternative::of(&[(Normal, 2)]),
            levels::Alternative::of(&[(Protected, 1)]),
        ],
        target: vec![levels::Alternative::of(&[(Protected, 1)])],
        contents: levels::LevelContents::default(),
    }
}

#[derive(Default)]
struct Plugged(Vec<Volume>);

impl helios_storage::Volumes for Plugged {
    fn volumes(&self) -> Vec<Volume> {
        self.0.clone()
    }
}

#[test]
fn placement_pushes_the_photos_on_temp_first_then_temp_empties_and_the_card_is_safe() {
    let l = laptop("leave", ROOM_FOR_TWO, 0);
    let report = l.import();
    let card = report.cards[0].clone();
    assert_eq!(report.temp, 2);
    let nas = disk(
        "uuid:nas",
        &l.p.join("NAS"),
        &[Role::Storage],
        Some(SupportTerms {
            quota: None,
            class: SupportClass::Protected,
            preferred: false,
        }),
    );
    let plugged = Plugged(vec![l.lib.clone(), nas.clone()]);
    registry::record(&l.vault, &plugged.0, "laptop", 20, None).unwrap();
    helios_storage::scan::scan(&l.vault, &plugged.0, "laptop", 20, None).unwrap();
    for v in &plugged.0 {
        registry::save(&l.vault, v).unwrap();
    }
    let s = Strategy {
        triggers: [Trigger::ByHand].into(),
        rules: vec![default_rule()],
        ..Strategy::default()
    };
    strategy::save(&l.vault, &Scope::Library, Some(&s)).unwrap();
    // The photos waiting on temp are placed first.
    let spool = Spool::load(&l.vault).unwrap();
    let waiting = temp::waiting(&l.vault, &spool).unwrap();
    let known = registry::merged(&l.vault, &plugged.0).unwrap();
    let plan = backup::plan(&l.vault, &known, &s).unwrap();
    let [(to, ids)] = plan.minimum.as_slice() else {
        panic!("one support: {plan:?}")
    };
    assert_eq!(to, &nas.id);
    assert_eq!(ids.len(), 6, "{plan:?}");
    let mut first: Vec<_> = ids[..2].to_vec();
    first.sort();
    let mut expected = waiting.clone();
    expected.sort();
    assert_eq!(first, expected, "the photos on temp go first");
    // Still on temp: the card is not safe.
    let before = import::card_safety(
        &l.vault,
        &card.root,
        &card.path,
        &card.label,
        card.files.clone(),
    )
    .unwrap();
    assert!(!before.safe_to_format, "{before:?}");
    let reports = backup::run(&l.vault, &l.jobs, &plugged, Trigger::ByHand, 500, None).unwrap();
    assert_eq!(reports[0].copied, 6, "{reports:?}");
    // Each met its minimum on the NAS: temp is emptied, nothing asked.
    assert!(
        files_under(&l.spool).is_empty(),
        "{:?}",
        files_under(&l.spool)
    );
    assert!(temp::waiting(&l.vault, &spool).unwrap().is_empty());
    let after = import::card_safety(
        &l.vault,
        &card.root,
        &card.path,
        &card.label,
        card.files.clone(),
    )
    .unwrap();
    assert!(after.safe_to_format, "{after:?}");
}

#[test]
fn below_the_temp_floor_the_import_pauses_and_can_be_cancelled() {
    let l = laptop("floor", ROOM_FOR_TWO, u64::MAX / 2);
    let cancel = Arc::new(AtomicBool::new(false));
    let options = l.options(Some(cancel.clone()));
    let (report, paused) = std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            import::import(
                &l.vault,
                &l.jobs,
                std::slice::from_ref(&l.card),
                &options,
                100,
                &mut |_: &Value| {},
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut paused = None;
        while paused.is_none() && std::time::Instant::now() < deadline {
            paused = l
                .bus
                .since(0)
                .into_iter()
                .find(|e| e.kind == "helios.job.paused")
                .map(|e| e.payload.clone());
            std::thread::sleep(Duration::from_millis(20));
        }
        // Never hang: stopped either way.
        cancel.store(true, Ordering::SeqCst);
        (running.join().unwrap(), paused)
    });
    let paused = paused.expect("the import paused");
    assert!(
        paused["reason"]
            .as_str()
            .is_some_and(|r| r.contains("temporary disk is nearly full")),
        "{paused}"
    );
    // Paused, not failed: cancelled before any file.
    let report = report.unwrap();
    assert!(report.cancelled, "{report:?}");
    assert_eq!((report.files, report.temp), (0, 0), "{report:?}");
    assert!(files_under(&l.spool).is_empty());
}

/// A stand-in raw of `IMG_<n>.NEF` and its JPEG `IMG_<n>.JPG` in `dir`,
/// about 10 kB each, the raw dated `raw_at` and the JPEG `jpeg_at`
/// (seconds since the epoch, by modification time: neither has a
/// capture time Helios can read).
fn pair(dir: &Path, n: u8, raw_at: u64, jpeg_at: u64) {
    let raw = dir.join(format!("IMG_{n}.NEF"));
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        &raw,
        (0..10_000u32)
            .map(|i| (i as u8).wrapping_mul(n) ^ 0x5a)
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    let jpeg = dir.join(format!("IMG_{n}.JPG"));
    photo(&jpeg, 100 + n, 1);
    for (path, at) in [(raw, raw_at), (jpeg, jpeg_at)] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at))
            .unwrap();
    }
}

/// 2024-06-01 23:59:59 UTC.
const BEFORE_MIDNIGHT: u64 = 1_717_286_399;

/// A RAW+JPEG pair shot just before midnight, its JPEG written just
/// after: one photo, so one folder, its raw's.
#[test]
fn a_pair_shot_around_midnight_lands_in_one_folder() {
    let l = laptop("midnight", 1_000_000, 0);
    let card = l.p.join("CARD");
    pair(
        &card.join("DCIM/100NIKON"),
        1,
        BEFORE_MIDNIGHT,
        BEFORE_MIDNIGHT + 1,
    );
    let report = import::import(
        &l.vault,
        &l.jobs,
        std::slice::from_ref(&card),
        &l.options(None),
        100,
        &mut |_: &Value| {},
    )
    .unwrap();
    assert_eq!((report.added, report.paired), (2, 1), "{report:?}");
    assert_eq!(
        files_under(&l.library()),
        ["2024/2024-06-01/IMG_1.JPG", "2024/2024-06-01/IMG_1.NEF"]
    );
}

/// Over quota with `keep_folders_together` off, the import splits photo
/// by photo: room for three files takes the first pair whole, and the
/// next pairs go whole to temp, never a raw local and its JPEG on temp.
#[test]
fn an_overflow_import_without_whole_folders_keeps_each_pair_whole() {
    let l = laptop("pairs-overflow", 35_000, 0);
    let card = l.p.join("CARD");
    for n in 1..=3 {
        pair(
            &card.join("DCIM/100NIKON"),
            n,
            BEFORE_MIDNIGHT - 3_600,
            BEFORE_MIDNIGHT - 3_600,
        );
    }
    let options = Options {
        keep_folders_together: false,
        ..l.options(None)
    };
    let report = import::import(
        &l.vault,
        &l.jobs,
        std::slice::from_ref(&card),
        &options,
        100,
        &mut |_: &Value| {},
    )
    .unwrap();
    assert_eq!((report.added, report.paired), (6, 3), "{report:?}");
    assert_eq!(
        files_under(&l.library()),
        ["2024/2024-06-01/IMG_1.JPG", "2024/2024-06-01/IMG_1.NEF"]
    );
    assert_eq!(
        files_under(&l.spool),
        [
            "2024/2024-06-01/IMG_2.JPG",
            "2024/2024-06-01/IMG_2.NEF",
            "2024/2024-06-01/IMG_3.JPG",
            "2024/2024-06-01/IMG_3.NEF",
        ]
    );
}

/// Temp empties by whole folders (`keep_folders_together`): the two
/// photos on temp share a virtual folder; once only one of them is safe
/// on the NAS, neither is freed, so the folder is never left half on
/// temp. With the setting off, the safe one goes at once.
#[test]
fn temp_empties_by_whole_folders_unless_the_setting_is_off() {
    let l = laptop("whole-folders", ROOM_FOR_TWO, 0);
    let report = l.import();
    assert_eq!(report.temp, 2, "{report:?}");
    let nas = disk(
        "uuid:nas",
        &l.p.join("NAS"),
        &[Role::Storage],
        Some(SupportTerms {
            quota: None,
            class: SupportClass::Protected,
            preferred: false,
        }),
    );
    let plugged = Plugged(vec![l.lib.clone(), nas.clone()]);
    registry::record(&l.vault, &plugged.0, "laptop", 20, None).unwrap();
    helios_storage::scan::scan(&l.vault, &plugged.0, "laptop", 20, None).unwrap();
    for v in &plugged.0 {
        registry::save(&l.vault, v).unwrap();
    }
    let spool = Spool::load(&l.vault).unwrap();
    let mut waiting = temp::waiting(&l.vault, &spool).unwrap();
    waiting.sort();
    assert_eq!(waiting.len(), 2);
    // Both in one virtual folder.
    let folders = backup::folder_names(&l.vault).unwrap();
    assert_eq!(folders.get(&waiting[0]), folders.get(&waiting[1]));
    assert!(folders.contains_key(&waiting[0]), "{folders:?}");
    // One of the two copied to the NAS by hand.
    let one = backup::backup(
        &l.vault,
        &l.jobs,
        &plugged,
        &nas.id,
        &waiting[..1],
        30,
        None,
    )
    .unwrap();
    assert_eq!(one.copied, 1, "{one:?}");
    let known = registry::merged(&l.vault, &plugged.0).unwrap();
    let together = Strategy {
        triggers: [Trigger::ByHand].into(),
        rules: vec![default_rule()],
        ..Strategy::default()
    };
    assert!(together.keep_folders_together, "on by default");
    assert_eq!(
        temp::release(&l.vault, &spool, &known, &together).unwrap(),
        0,
        "half the folder safe: nothing freed"
    );
    assert_eq!(files_under(&l.spool).len(), 2);
    let apart = Strategy {
        keep_folders_together: false,
        ..together
    };
    // The same freeing with the NAS offline: the quorum then rests on
    // its copy alone, so the strategy frees nothing silently (offline
    // means ask), fresh record or stale.
    let offline = std::collections::BTreeMap::from([(nas.id.clone(), "NAS".to_string())]);
    for now in [60, 60 + 40 * 86_400] {
        let window = helios_storage::quorum::Window::days(now, 30);
        assert_eq!(
            temp::release_with(&l.vault, &spool, &known, &apart, &offline, window).unwrap(),
            0,
            "only the offline NAS keeps it (now {now})"
        );
    }
    assert_eq!(files_under(&l.spool).len(), 2);
    assert_eq!(temp::release(&l.vault, &spool, &known, &apart).unwrap(), 1);
    assert_eq!(files_under(&l.spool).len(), 1);
}

#[test]
fn an_import_short_of_room_purges_the_library_trash_oldest_first() {
    use helios_library::{photo_trash, trash};
    // Six photos of ~10.3 kB to import; three trashed ones already in the
    // library folder take ~31 kB of its 75 kB: ~18 kB short.
    let l = laptop("trash-room", 75_000, 0);
    let bin = l.p.join("bin");
    trash::redirect(Some(bin.clone()));
    let mut trashed = Vec::new();
    for (k, at) in [(1u8, 30u64), (2, 10), (3, 20)] {
        let path = l.library().join(format!("old/o{k}.jpg"));
        photo(&path, 100 + k, 1);
        let id = l.vault.import_file(&path, 5).unwrap();
        photo_trash::trash(&l.vault, &[id], "user", at).unwrap();
        trashed.push(id);
    }
    let report = l.import();
    trash::redirect(None);
    assert_eq!((report.added, report.temp), (6, 0), "{report:?}");
    // The two trashed longest ago went (o2, then o3), deleted for good
    // (no system-trash copy: it would free nothing), each journaled and
    // recorded purged; o1 is still in the trash.
    assert!(!l.library().join("old/o2.jpg").exists());
    assert!(!l.library().join("old/o3.jpg").exists());
    assert!(files_under(&bin).is_empty(), "no system-trash copy");
    assert!(photo_trash::is_purged(&l.vault, &trashed[1]).unwrap());
    assert!(photo_trash::is_purged(&l.vault, &trashed[2]).unwrap());
    let left = photo_trash::list(&l.vault).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].image, trashed[0].hex());
    assert!(l.library().join("old/o1.jpg").exists());
}
