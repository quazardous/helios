//! The backup job end to end, on temporary folders standing for disks:
//! verified copies recorded and counted, never overwriting, never written
//! to a card or a volume without a role, paused while the destination is
//! unplugged, run after an import, and a card safe to format only once
//! its photos meet the strategy.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_library::backup;
use helios_library::import::{self, Options, Placement};
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind, Volumes, detect,
    levels, registry,
};
use helios_vault::{ImageId, MemoryStore, Presence, Vault};
use serde_json::Value;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-backup-{name}-{}", std::process::id()));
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

/// The volumes plugged in, changed by the test.
#[derive(Default)]
struct Plugged(Mutex<Vec<Volume>>);

impl Volumes for Plugged {
    fn volumes(&self) -> Vec<Volume> {
        self.0.lock().unwrap().clone()
    }
}

impl Plugged {
    fn pull(&self, id: &str) {
        self.0.lock().unwrap().retain(|v| v.id.as_str() != id);
    }

    fn plug(&self, v: Volume) {
        self.0.lock().unwrap().push(v);
    }
}

fn disk(id: &str, mount: &Path, roles: &[Role]) -> Volume {
    std::fs::create_dir_all(mount).unwrap();
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        kind: VolumeKind::External,
        mount: Some(mount.to_path_buf()),
        roles: roles.iter().copied().collect(),
        ..detect::weak(id, Some(1_000_000))
    }
}

/// Records the volumes in the registry with their roles.
fn register(vault: &Vault<MemoryStore>, volumes: &[Volume]) {
    registry::record(vault, volumes, "studio", 10, None).unwrap();
    for v in volumes {
        registry::save(vault, v).unwrap();
    }
}

fn photo(path: &Path, seed: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = (0..20_000u32)
        .map(|i| (i as u8).wrapping_mul(seed))
        .collect();
    std::fs::write(path, bytes).unwrap();
}

fn import_into(
    vault: &Vault<MemoryStore>,
    jobs: &Jobs,
    sources: &[PathBuf],
    library: &Path,
) -> import::Report {
    let options = Options {
        placement: Placement::Copy {
            into: Some(library.to_path_buf()),
        },
        signals: false,
        ..Options::default()
    };
    import::import(vault, jobs, sources, &options, 100, &mut |_: &Value| {}).unwrap()
}

/// The world of a test: a library disk, a backup disk, photos imported.
struct World {
    p: Place,
    vault: Vault<MemoryStore>,
    bus: Arc<Bus>,
    jobs: Jobs,
    plugged: Plugged,
    backup: Volume,
}

fn world(name: &str, photos: u8) -> World {
    let p = Place::new(name);
    let vault = Vault::new(MemoryStore::default());
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let lib = disk("uuid:lib", &p.join("libdisk"), &[Role::Library]);
    let backup = disk("uuid:a", &p.join("A"), &[Role::Storage]);
    register(&vault, &[lib.clone(), backup.clone()]);
    let plugged = Plugged::default();
    plugged.plug(lib);
    plugged.plug(backup.clone());
    for k in 0..photos {
        photo(&p.join(&format!("roll/p{k}.raf")), k + 1);
    }
    if photos > 0 {
        import_into(&vault, &jobs, &[p.join("roll")], &p.join("libdisk/Library"));
    }
    World {
        p,
        vault,
        bus,
        jobs,
        plugged,
        backup,
    }
}

fn library_strategy(vault: &Vault<MemoryStore>, triggers: &[Trigger]) -> Strategy {
    let s = Strategy {
        triggers: triggers.iter().copied().collect::<BTreeSet<_>>(),
        ..Strategy::default()
    };
    strategy::save(vault, &Scope::Library, Some(&s)).unwrap();
    s
}

fn status_of(vault: &Vault<MemoryStore>, id: &ImageId) -> strategy::BackupStatus {
    let s = strategy::load(vault, &Scope::Library).unwrap();
    let all = strategy::statuses(vault, &registry::known(vault).unwrap(), s.as_ref()).unwrap();
    all[id].0
}

#[test]
fn a_backup_copy_is_verified_recorded_and_counted() {
    let w = world("verified", 2);
    library_strategy(&w.vault, &[Trigger::ByHand]);
    let ids: Vec<ImageId> = w
        .vault
        .images()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(status_of(&w.vault, &ids[0]).have, 0);
    let reports = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    let [report] = reports.as_slice() else {
        panic!("one destination: {reports:?}")
    };
    assert_eq!((report.copied, report.failed), (2, 0), "{report:?}");
    for id in &ids {
        let locations = w.vault.locations(id).unwrap();
        let library = locations
            .iter()
            .find(|l| l.path.starts_with(w.p.join("libdisk/Library")))
            .unwrap();
        let copy = locations
            .iter()
            .find(|l| l.volume.as_ref() == Some(&w.backup.id))
            .expect("the copy recorded");
        let in_library = library
            .path
            .strip_prefix(w.p.join("libdisk/Library"))
            .unwrap();
        assert_eq!(
            copy.rel_path.as_deref(),
            Some(in_library),
            "mirrored at the photo's folders in the library"
        );
        assert_eq!(
            (copy.presence, copy.last_verified),
            (Presence::Present, 500)
        );
        assert_eq!(import::hash_file(&copy.path).unwrap(), *id);
        let s = status_of(&w.vault, id);
        assert!(s.met() && s.have == 1, "{s:?}");
    }
    // No part file left behind, nothing pending, no job when run again.
    let parts: Vec<_> = walk(&w.p.join("A"))
        .into_iter()
        .filter(|p| p.to_string_lossy().contains(".helios-part"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
    assert!(!w.p.join("A/Helios Backup").exists(), "no backup folder");
    let again = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 600, None).unwrap();
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn a_backup_never_overwrites_a_file() {
    let w = world("overwrite", 1);
    library_strategy(&w.vault, &[Trigger::ByHand]);
    let id = w.vault.images().unwrap()[0].id;
    let library = w.vault.locations(&id).unwrap()[0].path.clone();
    let in_library = library
        .strip_prefix(w.p.join("libdisk/Library"))
        .unwrap()
        .to_path_buf();
    // Another file already at the copy's place.
    let taken = w.p.join("A").join(&in_library);
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"someone else's").unwrap();
    let reports = backup::backup(
        &w.vault,
        &w.jobs,
        &w.plugged,
        &w.backup.id,
        &[id],
        500,
        None,
    )
    .unwrap();
    assert_eq!(reports.copied, 1, "{reports:?}");
    assert_eq!(std::fs::read(&taken).unwrap(), b"someone else's");
    let copy = w
        .vault
        .locations(&id)
        .unwrap()
        .into_iter()
        .find(|l| l.volume.as_ref() == Some(&w.backup.id))
        .unwrap();
    assert_ne!(copy.path, taken);
    assert!(
        copy.path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains(" (2)")
    );
    assert_eq!(import::hash_file(&copy.path).unwrap(), id);
}

#[test]
fn a_backup_is_refused_on_a_card_or_a_volume_without_role() {
    let w = world("refused", 1);
    let id = w.vault.images().unwrap()[0].id;
    let none = disk("uuid:none", &w.p.join("N"), &[]);
    let mut card = disk("uuid:card", &w.p.join("EOS"), &[Role::Storage]);
    card.kind = VolumeKind::Removable;
    card.has_dcim = true;
    std::fs::create_dir_all(w.p.join("EOS/DCIM")).unwrap();
    register(&w.vault, &[none.clone(), card.clone()]);
    w.plugged.plug(none.clone());
    w.plugged.plug(card.clone());
    for v in [&none, &card] {
        let e = backup::backup(&w.vault, &w.jobs, &w.plugged, &v.id, &[id], 500, None);
        assert!(e.is_err(), "{e:?}");
    }
    assert_eq!(walk(&w.p.join("N")), Vec::<std::path::PathBuf>::new());
    assert_eq!(
        walk(&w.p.join("EOS")),
        vec![w.p.join("EOS/DCIM")],
        "nothing written on the card"
    );
    // A strategy naming them by volume finds no destination either.
    let s = Strategy {
        destinations: vec![
            strategy::Destination::Volume(none.id.clone()),
            strategy::Destination::Volume(card.id.clone()),
        ],
        ..Strategy::default()
    };
    strategy::save(&w.vault, &Scope::Library, Some(&s)).unwrap();
    assert!(backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).is_err());
}

/// Waits up to `seconds` for an event `kind` of a backup job on `bus` (not
/// the import that set the test up): its payload.
fn event(bus: &Bus, kind: &str, seconds: u64) -> Option<Value> {
    let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
    while std::time::Instant::now() < deadline {
        if let Some(e) = bus.since(0).into_iter().find(|e| {
            e.kind == kind
                && e.payload["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("backup-"))
        }) {
            return Some(e.payload.clone());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn a_backup_pauses_while_its_destination_is_unplugged() {
    let w = world("pause", 2);
    library_strategy(&w.vault, &[Trigger::ByHand]);
    let ids: Vec<ImageId> = w
        .vault
        .images()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    // Unplugged before it starts: it waits for it.
    w.plugged.pull("uuid:a");
    let cancel = Arc::new(AtomicBool::new(false));
    let (report, paused) = std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            backup::backup(
                &w.vault,
                &w.jobs,
                &w.plugged,
                &w.backup.id,
                &ids,
                500,
                Some(cancel.clone()),
            )
        });
        let paused = event(&w.bus, "helios.job.paused", 30);
        if paused.is_some() {
            // Back, at another mount point.
            let mut back = w.backup.clone();
            back.mount = Some(w.p.join("A2"));
            std::fs::rename(w.p.join("A"), w.p.join("A2")).unwrap();
            w.plugged.plug(back);
        }
        if paused.is_none() || event(&w.bus, "helios.job.finished", 30).is_none() {
            // Never hang: a job that did not pause or end is stopped.
            cancel.store(true, Ordering::SeqCst);
        }
        (running.join().unwrap(), paused)
    });
    let paused = paused.expect("the backup paused");
    assert_eq!(paused["reason"], "Plug in uuid:a to go on");
    let report = report.unwrap();
    assert_eq!((report.copied, report.cancelled), (2, false), "{report:?}");
    assert!(event(&w.bus, "helios.job.resumed", 1).is_some());
    for id in &ids {
        let copy = w
            .vault
            .locations(id)
            .unwrap()
            .into_iter()
            .find(|l| l.volume.as_ref() == Some(&w.backup.id))
            .unwrap();
        assert!(copy.path.starts_with(w.p.join("A2")), "{copy:?}");
    }
}

#[test]
fn a_paused_backup_can_be_cancelled() {
    let w = world("pause-cancel", 1);
    let ids: Vec<ImageId> = w
        .vault
        .images()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    w.plugged.pull("uuid:a");
    let cancel = Arc::new(AtomicBool::new(false));
    let (report, paused, by_job) = std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            backup::backup(
                &w.vault,
                &w.jobs,
                &w.plugged,
                &w.backup.id,
                &ids,
                500,
                Some(cancel.clone()),
            )
        });
        let paused = event(&w.bus, "helios.job.paused", 30);
        // Cancelled through the job; the caller's flag stops it whatever
        // happens, so the test never hangs.
        let by_job = paused
            .as_ref()
            .and_then(|p| p["id"].as_str())
            .map(|id| w.jobs.cancel(id));
        if event(&w.bus, "helios.job.cancelled", 30).is_none() {
            cancel.store(true, Ordering::SeqCst);
        }
        (running.join().unwrap(), paused, by_job)
    });
    assert!(paused.is_some(), "the backup paused");
    assert_eq!(by_job, Some(Ok(())));
    assert!(report.unwrap().cancelled);
}

#[test]
fn an_import_triggers_a_backup_when_the_strategy_says_so() {
    let w = world("on-import", 0);
    photo(&w.p.join("roll/a.raf"), 3);
    let library = w.p.join("libdisk/Library");
    // Without "on import": nothing.
    library_strategy(&w.vault, &[Trigger::ByHand]);
    let imported = import_into(&w.vault, &w.jobs, &[w.p.join("roll")], &library);
    let none = backup::after_import(&w.vault, &w.jobs, &w.plugged, &imported, 500, None).unwrap();
    assert!(none.is_empty());
    // With it: the new photo is copied.
    library_strategy(&w.vault, &[Trigger::OnImport]);
    photo(&w.p.join("roll2/b.raf"), 5);
    let imported = import_into(&w.vault, &w.jobs, &[w.p.join("roll2")], &library);
    let done = backup::after_import(&w.vault, &w.jobs, &w.plugged, &imported, 500, None).unwrap();
    assert_eq!(done.len(), 1);
    // Both photos were below the strategy: both copied.
    assert_eq!(done[0].copied, 2, "{done:?}");
    // The destination unplugged: no job, no error.
    w.plugged.pull("uuid:a");
    photo(&w.p.join("roll3/c.raf"), 7);
    let imported = import_into(&w.vault, &w.jobs, &[w.p.join("roll3")], &library);
    assert!(
        backup::after_import(&w.vault, &w.jobs, &w.plugged, &imported, 500, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_card_is_safe_to_format_once_its_photos_meet_the_strategy() {
    let w = world("format", 0);
    let card = w.p.join("EOS_DIGITAL");
    photo(&card.join("DCIM/100CANON/a.raf"), 9);
    let library = w.p.join("libdisk/Library");
    library_strategy(&w.vault, &[Trigger::ByHand]);
    let report = import_into(&w.vault, &w.jobs, std::slice::from_ref(&card), &library);
    let [first] = report.cards.as_slice() else {
        panic!("one card: {report:?}")
    };
    assert_eq!((first.missing, first.short, first.want), (0, 1, 1));
    assert!(!first.safe_to_format);
    assert_eq!(
        first.said(),
        "EOS_DIGITAL: in the Library, 1 photo short of its backups: keep the card"
    );
    backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    // Once the backup ended, the card still inserted is safe, computed
    // again from its files and their images.
    let again = helios_library::import::card_safety(
        &w.vault,
        &first.root,
        &first.path,
        &first.label,
        first.files.clone(),
    )
    .unwrap();
    assert!(again.safe_to_format, "{again:?}");
    assert_eq!(
        again.said(),
        "EOS_DIGITAL: safe to format (library + 1 backup, verified)"
    );
    let report = import_into(&w.vault, &w.jobs, std::slice::from_ref(&card), &library);
    assert!(report.cards[0].safe_to_format, "{report:?}");
    assert_eq!(
        report.cards[0].said(),
        "EOS_DIGITAL: safe to format (library + 1 backup, verified)"
    );
    // Without a strategy, the library copy is enough, and the card says
    // it is the only one.
    strategy::save(&w.vault, &Scope::Library, None).unwrap();
    photo(&card.join("DCIM/100CANON/b.raf"), 11);
    let report = import_into(&w.vault, &w.jobs, std::slice::from_ref(&card), &library);
    assert!(report.cards[0].safe_to_format, "{report:?}");
    assert_eq!(
        report.cards[0].said(),
        "EOS_DIGITAL: safe to format (1 copy, in the Library: no backup set up)"
    );
}

/// A photo taken out of the Library counts nowhere: no backup status, no
/// backup to make, and a card holding it is not safe to format. Put back,
/// it counts again.
#[test]
fn a_photo_out_of_the_library_counts_for_no_backup_and_no_card() {
    let w = world("out", 0);
    let card = w.p.join("EOS_DIGITAL");
    photo(&card.join("DCIM/100CANON/a.raf"), 13);
    let library = w.p.join("libdisk/Library");
    let s = library_strategy(&w.vault, &[Trigger::ByHand]);
    let report = import_into(&w.vault, &w.jobs, std::slice::from_ref(&card), &library);
    let [first] = report.cards.as_slice() else {
        panic!("one card: {report:?}")
    };
    let id = first.files[0].1.expect("imported");
    let volumes = registry::known(&w.vault).unwrap();
    let dest = w.backup.clone();
    assert_eq!(
        backup::pending(&w.vault, &volumes, &s, &dest).unwrap(),
        [id]
    );
    let safety = |w: &World| {
        helios_library::import::card_safety(
            &w.vault,
            &first.root,
            &first.path,
            &first.label,
            first.files.clone(),
        )
        .unwrap()
    };
    let out = w.vault.set_in_library(&[id], false, "user", 600).unwrap();
    let statuses = strategy::statuses(&w.vault, &volumes, Some(&s)).unwrap();
    assert!(!statuses.contains_key(&id), "no backup status");
    assert!(
        backup::pending(&w.vault, &volumes, &s, &dest)
            .unwrap()
            .is_empty()
    );
    let none = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 600, None).unwrap();
    assert!(none.is_empty(), "nothing to back up: {none:?}");
    let card_now = safety(&w);
    assert_eq!(card_now.missing, 1);
    assert!(!card_now.safe_to_format);
    // Back in the Library (undo), it counts again.
    w.vault.revert(&out).unwrap();
    assert!(
        strategy::statuses(&w.vault, &volumes, Some(&s))
            .unwrap()
            .contains_key(&id)
    );
    backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 700, None).unwrap();
    assert!(safety(&w).safe_to_format);
}

/// A card imported with an "on import" strategy: one library copy by the
/// verified copy, then the backup copies by the backup job, and the card
/// safe to format.
#[test]
fn a_card_import_makes_the_library_copy_then_the_strategy_s_backups() {
    let w = world("card-on-import", 0);
    let card = w.p.join("EOS_DIGITAL");
    photo(&card.join("DCIM/100CANON/a.raf"), 17);
    photo(&card.join("DCIM/100CANON/b.raf"), 19);
    let library = w.p.join("libdisk/Library");
    library_strategy(&w.vault, &[Trigger::OnImport]);
    let report = import_into(&w.vault, &w.jobs, std::slice::from_ref(&card), &library);
    assert_eq!((report.added, report.copied), (2, 2), "{report:?}");
    let done = backup::after_import(&w.vault, &w.jobs, &w.plugged, &report, 500, None).unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].copied, 2, "{done:?}");
    for (_, id) in &report.cards[0].files {
        let id = id.expect("imported");
        assert!(w.vault.in_library(&id).unwrap());
        // The library copy and the backup copy, each a sighting; the card's
        // file, read by the import, is a sighting too, never a copy: the
        // backups were made from the library copy, and the card safe to
        // format below.
        let sightings = w.vault.sightings(&id).unwrap();
        assert_eq!(sightings.len(), 3, "{sightings:?}");
        assert_eq!(
            sightings
                .iter()
                .filter(|s| s.path.starts_with(&card))
                .count(),
            1,
            "{sightings:?}"
        );
    }
    let card_now = helios_library::import::card_safety(
        &w.vault,
        &report.cards[0].root,
        &report.cards[0].path,
        &report.cards[0].label,
        report.cards[0].files.clone(),
    )
    .unwrap();
    assert!(card_now.safe_to_format, "{card_now:?}");
}

/// The design note's default rule: `2 × normal` OR `1 × protected`, then
/// `1 × normal + 1 × protected` OR `2 × protected`.
fn default_rule() -> levels::Rule {
    use helios_storage::SupportClass::{Normal, Protected};
    levels::Rule {
        name: "Default".into(),
        query: String::new(),
        minimum: vec![
            levels::Alternative::of(&[(Normal, 2)]),
            levels::Alternative::of(&[(Protected, 1)]),
        ],
        target: vec![
            levels::Alternative::of(&[(Normal, 1), (Protected, 1)]),
            levels::Alternative::of(&[(Protected, 2)]),
        ],
        contents: levels::LevelContents::default(),
    }
}

/// A protected support (a NAS), with a quota when given.
fn nas(w: &World, quota: Option<u64>) -> Volume {
    Volume {
        support: Some(SupportTerms {
            quota,
            class: SupportClass::Protected,
            preferred: false,
        }),
        ..disk("uuid:nas", &w.p.join("NAS"), &[Role::Storage])
    }
}

fn rules_strategy(w: &World, rules: Vec<levels::Rule>, extra: &[Volume]) {
    let mut all = vec![
        disk("uuid:lib", &w.p.join("libdisk"), &[Role::Library]),
        w.backup.clone(),
    ];
    all.extend(extra.iter().cloned());
    register(&w.vault, &all);
    for v in extra {
        w.plugged.plug(v.clone());
    }
    // A scan ties each library copy to its volume: the original counts.
    helios_storage::scan::scan(&w.vault, &w.plugged.volumes(), "studio", 20, None).unwrap();
    for v in &all {
        registry::save(&w.vault, v).unwrap();
    }
    let s = Strategy {
        triggers: [Trigger::ByHand].into(),
        rules,
        ..Strategy::default()
    };
    strategy::save(&w.vault, &Scope::Library, Some(&s)).unwrap();
}

fn levels_now(w: &World) -> Vec<strategy::RuleCount> {
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let known = registry::known(&w.vault).unwrap();
    strategy::rule_counts(&s, &strategy::photo_levels(&w.vault, &known, &s).unwrap())
}

#[test]
fn placement_goes_to_a_protected_support_first() {
    let w = world("levels-protected", 2);
    let nas = nas(&w, None);
    rules_strategy(&w, vec![default_rule()], std::slice::from_ref(&nas));
    // The original counts: one normal copy each, below the minimum.
    let before = levels_now(&w);
    assert_eq!(
        (before[0].photos, before[0].below_minimum),
        (2, 2),
        "{before:?}"
    );
    let reports = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    // One NAS copy meets the minimum and the target: nothing on disk A.
    let [report] = reports.as_slice() else {
        panic!("one support: {reports:?}")
    };
    assert_eq!(report.destination.as_ref(), Some(&nas.id));
    assert_eq!((report.copied, report.failed), (2, 0), "{report:?}");
    assert_eq!(report.shortfall, None);
    let after = levels_now(&w);
    assert_eq!(
        (after[0].at_target, after[0].below_minimum),
        (2, 0),
        "{after:?}"
    );
    // Nothing left to place.
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    assert!(
        plan.minimum.is_empty() && plan.target.is_empty(),
        "{plan:?}"
    );
}

#[test]
fn a_support_at_its_quota_is_skipped_and_the_shortfall_told() {
    let w = world("levels-quota", 2);
    // Room on the NAS for one photo (20 000 bytes each).
    let nas = nas(&w, Some(30_000));
    let full_a = Volume {
        support: Some(SupportTerms {
            quota: Some(0),
            ..SupportTerms::default()
        }),
        ..w.backup.clone()
    };
    rules_strategy(&w, vec![default_rule()], std::slice::from_ref(&nas));
    registry::save(&w.vault, &full_a).unwrap();
    w.plugged.pull("uuid:a");
    w.plugged.plug(full_a);
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    // One photo to the NAS; disk A, at its quota, takes nothing; the other
    // photo stays below its minimum, one copy short.
    assert_eq!(plan.minimum.len(), 1, "{plan:?}");
    assert_eq!(plan.minimum[0].0, nas.id);
    assert_eq!(plan.minimum[0].1.len(), 1);
    assert_eq!(
        plan.shortfall,
        backup::Shortfall {
            photos: 1,
            bytes: 20_000
        }
    );
    let reports = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].shortfall, Some(plan.shortfall));
    // The NAS is full now: by hand, the run says why nothing is copied.
    let err = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 600, None).unwrap_err();
    assert!(err.contains("1 photos below their minimum"), "{err}");
    let counts = levels_now(&w);
    assert_eq!((counts[0].below_minimum, counts[0].at_target), (1, 1));
}

#[test]
fn below_minimum_photos_are_placed_before_any_goes_toward_its_target() {
    use helios_storage::SupportClass::Normal;
    let w = world("levels-order", 2);
    // No protected support: the minimum's `2 × normal` on disk A, and the
    // target (which needs a protected copy) cannot be reached.
    rules_strategy(&w, vec![default_rule()], &[]);
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    assert_eq!(plan.minimum.len(), 1, "{plan:?}");
    assert_eq!(plan.minimum[0].1.len(), 2);
    assert!(plan.target.is_empty());
    assert_eq!(plan.shortfall, backup::Shortfall::default());
    // A favourites rule asking for three normal copies: its photo goes
    // toward its target on a second normal disk, after the minimum pass.
    let b = disk("uuid:b", &w.p.join("B"), &[Role::Storage]);
    let ids: Vec<ImageId> = w
        .vault
        .images()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    w.vault
        .apply(
            &[helios_vault::Command::set(
                ids[0],
                "rating",
                serde_json::json!(5),
            )],
            "user",
            None,
            1,
        )
        .unwrap();
    let favourites = levels::Rule {
        name: "Favourites".into(),
        query: "rating:>=4".into(),
        minimum: default_rule().minimum,
        target: vec![levels::Alternative::of(&[(Normal, 3)])],
        contents: levels::LevelContents::default(),
    };
    rules_strategy(
        &w,
        vec![favourites, default_rule()],
        std::slice::from_ref(&b),
    );
    let counts = levels_now(&w);
    assert_eq!(
        (counts[0].rule.as_str(), counts[0].photos),
        ("Favourites", 1),
        "the first rule matching wins: {counts:?}"
    );
    assert_eq!(counts[1].photos, 1);
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    let placed: usize = plan.minimum.iter().map(|(_, ids)| ids.len()).sum();
    assert_eq!(placed, 2, "both photos to their minimum first: {plan:?}");
    assert_eq!(plan.target.len(), 1, "{plan:?}");
    assert_eq!(plan.target[0].1, vec![ids[0]]);
    backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 700, None).unwrap();
    let counts = levels_now(&w);
    assert_eq!(
        (counts[0].at_target, counts[1].at_minimum),
        (1, 1),
        "{counts:?}"
    );
}

/// A world with a RAW+JPEG pair (`IMG_1.NEF` and `IMG_1.JPG`, made one
/// photo at import) and a lone JPEG (`IMG_2.JPG`), both rated 5, under a
/// favourites rule (`rating:>=4`, the original and one more copy at
/// least) ahead of a default rule asking for the original only. The
/// pair's raw, its JPEG and the lone JPEG.
fn pair_world(name: &str, extra: &[Volume]) -> (World, [ImageId; 3]) {
    pair_world_with(name, extra, levels::LevelContents::default())
}

/// [`pair_world`], its favourites rule asking for `contents`.
fn pair_world_with(
    name: &str,
    extra: &[Volume],
    contents: levels::LevelContents,
) -> (World, [ImageId; 3]) {
    use helios_storage::SupportClass::Normal;
    let w = world(name, 0);
    let roll = w.p.join("roll");
    photo(&roll.join("IMG_1.NEF"), 1);
    photo(&roll.join("IMG_1.JPG"), 2);
    photo(&roll.join("IMG_2.JPG"), 3);
    let report = import_into(&w.vault, &w.jobs, &[roll], &w.p.join("libdisk/Library"));
    assert_eq!((report.added, report.paired), (3, 1), "{report:?}");
    let at = |name: &str| {
        w.vault
            .images()
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .find(|id| {
                w.vault
                    .locations(id)
                    .unwrap()
                    .iter()
                    .any(|l| l.path.ends_with(name))
            })
            .unwrap_or_else(|| {
                let all: Vec<_> = w.vault.all_locations().unwrap();
                panic!("no {name}: {all:?}")
            })
    };
    let raw = at("IMG_1.NEF");
    let files = w.vault.files(&raw).unwrap();
    assert_eq!(files.len(), 2, "{files:?}");
    let ids = [raw, files[1].image, at("IMG_2.JPG")];
    let jpeg_at = w.vault.locations(&ids[1]).unwrap();
    assert!(
        jpeg_at.iter().any(|l| l.path.ends_with("IMG_1.JPG")),
        "{jpeg_at:?}"
    );
    for id in [ids[0], ids[2]] {
        w.vault
            .apply(
                &[helios_vault::Command::set(
                    id,
                    "rating",
                    serde_json::json!(5),
                )],
                "user",
                None,
                1,
            )
            .unwrap();
    }
    let favourites = levels::Rule {
        name: "Favourites".into(),
        query: "rating:>=4".into(),
        minimum: vec![levels::Alternative::of(&[(Normal, 2)])],
        target: vec![levels::Alternative::of(&[(Normal, 2)])],
        contents,
    };
    let original = levels::Rule {
        name: "Default".into(),
        query: String::new(),
        minimum: vec![levels::Alternative::of(&[(Normal, 1)])],
        target: vec![levels::Alternative::of(&[(Normal, 1)])],
        contents: levels::LevelContents::default(),
    };
    rules_strategy(&w, vec![favourites, original], extra);
    (w, ids)
}

/// A pair's JPEG is not in the Library on its own, so no rule's query
/// takes it: it takes its photo's rule, and the photo's level is the
/// lowest of its files' (copies counted per file). A JPEG-only photo's
/// JPEG is its master, measured and copied like any photo.
#[test]
fn a_pair_s_jpeg_is_measured_by_its_photo_s_rule_and_the_lowest_file_wins() {
    let (w, [raw, jpeg, lone]) = pair_world("pairs-rule", &[]);
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let known = registry::known(&w.vault).unwrap();
    let levels = strategy::photo_levels(&w.vault, &known, &s).unwrap();
    assert_eq!(levels[&jpeg].rule, 0, "the JPEG takes its photo's rule");
    assert_eq!(levels[&jpeg].photo, raw);
    assert_eq!(levels[&lone].rule, 0);
    // Two photos, both favourites: the pair's JPEG is no photo of its own.
    let counts = levels_now(&w);
    assert_eq!((counts[0].photos, counts[1].photos), (2, 0), "{counts:?}");

    // Every file backed up, then the JPEG's copy lost: the raw meets the
    // minimum, the JPEG does not, and so neither does the photo.
    let reports = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    assert_eq!(reports[0].copied, 3, "{reports:?}");
    let counts = levels_now(&w);
    assert_eq!(counts[0].at_target, 2, "{counts:?}");
    let lost: Vec<_> = w
        .vault
        .locations(&jpeg)
        .unwrap()
        .into_iter()
        .filter(|l| l.path.starts_with(w.p.join("A")))
        .map(|l| {
            (
                jpeg,
                l.path.clone(),
                helios_vault::Location {
                    presence: Presence::Missing,
                    ..l
                },
            )
        })
        .collect();
    assert_eq!(lost.len(), 1);
    w.vault.update_locations(&lost).unwrap();
    let known = registry::known(&w.vault).unwrap();
    let levels = strategy::photo_levels(&w.vault, &known, &s).unwrap();
    assert_eq!(levels[&jpeg].state, levels::LevelState::BelowMinimum);
    assert_eq!(levels[&raw].state, levels::LevelState::BelowMinimum);
    assert_eq!(
        levels[&raw].copies.len(),
        2,
        "the raw itself has its copies"
    );
    let counts = levels_now(&w);
    assert_eq!(
        (counts[0].below_minimum, counts[0].at_target),
        (1, 1),
        "{counts:?}"
    );
}

/// Placement puts a photo's files on one support: disk A, preferred, has
/// room for one file only, so the pair goes whole to disk B, never its
/// raw to A and its JPEG to B. Photo by photo (`keep_folders_together`
/// off), the lone JPEG, a photo of one file, takes A; with folders kept
/// whole (the default), it follows the pair to B, their folder's support.
#[test]
fn backup_placement_puts_a_pair_s_files_on_one_support() {
    let p = Place::new("pairs-place-b");
    // Another storage place: not the strategy's preferred destination.
    let b = disk("uuid:b", &p.join("B"), &[Role::Storage]);
    let (w, [raw, jpeg, lone]) = pair_world("pairs-place", std::slice::from_ref(&b));
    let small_a = Volume {
        support: Some(SupportTerms {
            quota: Some(30_000),
            ..SupportTerms::default()
        }),
        ..w.backup.clone()
    };
    registry::save(&w.vault, &small_a).unwrap();
    w.plugged.pull("uuid:a");
    w.plugged.plug(small_a);
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    // Disk A is the strategy's preferred destination; B, a storage
    // place like it, is not named.
    let together = Strategy {
        destinations: vec![strategy::Destination::Volume(VolumeId("uuid:a".into()))],
        ..strategy::load(&w.vault, &Scope::Library).unwrap().unwrap()
    };
    let whole = backup::plan(&w.vault, &known, &together).unwrap();
    for id in [&raw, &jpeg, &lone] {
        let on: Vec<&str> = whole
            .minimum
            .iter()
            .filter(|(_, ids)| ids.contains(id))
            .map(|(v, _)| v.as_str())
            .collect();
        assert_eq!(on, ["uuid:b"], "one folder, one support: {whole:?}");
    }
    assert!(whole.splits.is_empty(), "{whole:?}");
    let s = Strategy {
        keep_folders_together: false,
        ..together
    };
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    let on = |id: &ImageId| -> Vec<&str> {
        plan.minimum
            .iter()
            .filter(|(_, ids)| ids.contains(id))
            .map(|(v, _)| v.as_str())
            .collect()
    };
    assert_eq!(on(&raw), ["uuid:b"], "{plan:?}");
    assert_eq!(on(&jpeg), ["uuid:b"], "{plan:?}");
    assert_eq!(on(&lone), ["uuid:a"], "{plan:?}");
    assert_eq!(plan.shortfall, backup::Shortfall::default());
}

/// A raw and its JPEG renamed apart (`CAM_0001.NEF`, `holiday-001.JPG`)
/// are one shot by their capture time (0.3 s apart) and camera, as their
/// EXIF says (written here: the stand-in files carry none). "Pair
/// RAW+JPEG Files" makes them one photo, and backup placement then puts
/// both files on one support: disk A, preferred, has room for one file
/// only, so the pair goes whole to disk B. Photo by photo
/// (`keep_folders_together` off), the lone JPEG takes A; with folders kept
/// whole (the default), it follows the pair to B, their folder's support.
#[test]
fn backup_placement_puts_a_renamed_pair_s_files_on_one_support() {
    use helios_storage::SupportClass::Normal;
    let p = Place::new("renamed-place-b");
    let b = disk("uuid:b", &p.join("B"), &[Role::Storage]);
    let w = world("renamed-place", 0);
    let roll = w.p.join("roll");
    photo(&roll.join("CAM_0001.NEF"), 1);
    photo(&roll.join("holiday-001.JPG"), 2);
    photo(&roll.join("IMG_2.JPG"), 3);
    let report = import_into(&w.vault, &w.jobs, &[roll], &w.p.join("libdisk/Library"));
    assert_eq!((report.added, report.paired), (3, 0), "{report:?}");
    let at = |name: &str| {
        w.vault
            .images()
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .find(|id| {
                w.vault
                    .locations(id)
                    .unwrap()
                    .iter()
                    .any(|l| l.path.ends_with(name))
            })
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let (raw, jpeg, lone) = (at("CAM_0001.NEF"), at("holiday-001.JPG"), at("IMG_2.JPG"));
    let exif = |taken: f64| {
        serde_json::json!({
            "taken": taken,
            "taken_from": "exif",
            "maker": "NIKON CORPORATION",
            "model": "NIKON Z 8",
        })
        .as_object()
        .unwrap()
        .clone()
    };
    w.vault
        .merge_signals(&[(raw, exif(1_000.0)), (jpeg, exif(1_000.3))], None)
        .unwrap();
    let (paired, _) = helios_library::pairs::pair(&w.vault, None, false, "user", 1).unwrap();
    assert_eq!(paired.len(), 1, "{paired:?}");
    let files = w.vault.files(&raw).unwrap();
    assert_eq!(
        files.iter().map(|f| f.image).collect::<Vec<_>>(),
        [raw, jpeg]
    );
    for id in [raw, lone] {
        w.vault
            .apply(
                &[helios_vault::Command::set(
                    id,
                    "rating",
                    serde_json::json!(5),
                )],
                "user",
                None,
                1,
            )
            .unwrap();
    }
    let favourites = levels::Rule {
        name: "Favourites".into(),
        query: "rating:>=4".into(),
        minimum: vec![levels::Alternative::of(&[(Normal, 2)])],
        target: vec![levels::Alternative::of(&[(Normal, 2)])],
        contents: levels::LevelContents::default(),
    };
    let original = levels::Rule {
        name: "Default".into(),
        query: String::new(),
        minimum: vec![levels::Alternative::of(&[(Normal, 1)])],
        target: vec![levels::Alternative::of(&[(Normal, 1)])],
        contents: levels::LevelContents::default(),
    };
    rules_strategy(&w, vec![favourites, original], std::slice::from_ref(&b));
    let small_a = Volume {
        support: Some(SupportTerms {
            quota: Some(30_000),
            ..SupportTerms::default()
        }),
        ..w.backup.clone()
    };
    registry::save(&w.vault, &small_a).unwrap();
    w.plugged.pull("uuid:a");
    w.plugged.plug(small_a);
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let together = Strategy {
        destinations: vec![strategy::Destination::Volume(VolumeId("uuid:a".into()))],
        ..strategy::load(&w.vault, &Scope::Library).unwrap().unwrap()
    };
    assert!(together.keep_folders_together, "on by default");
    let whole = backup::plan(&w.vault, &known, &together).unwrap();
    for id in [&raw, &jpeg, &lone] {
        let on: Vec<&str> = whole
            .minimum
            .iter()
            .filter(|(_, ids)| ids.contains(id))
            .map(|(v, _)| v.as_str())
            .collect();
        assert_eq!(on, ["uuid:b"], "one folder, one support: {whole:?}");
    }
    assert!(whole.splits.is_empty(), "{whole:?}");
    assert_eq!(whole.shortfall, backup::Shortfall::default());
    let s = Strategy {
        keep_folders_together: false,
        ..together
    };
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    let on = |id: &ImageId| -> Vec<&str> {
        plan.minimum
            .iter()
            .filter(|(_, ids)| ids.contains(id))
            .map(|(v, _)| v.as_str())
            .collect()
    };
    assert_eq!(on(&raw), ["uuid:b"], "{plan:?}");
    assert_eq!(on(&jpeg), ["uuid:b"], "{plan:?}");
    assert_eq!(on(&lone), ["uuid:a"], "{plan:?}");
    assert_eq!(plan.shortfall, backup::Shortfall::default());
}

/// The library folder of [`pair_world`], and its import's files as a
/// card would list them, each with its image.
fn pair_card(w: &World) -> (PathBuf, Vec<(PathBuf, Option<ImageId>)>) {
    // Every file the vault knows: the Library's photos and their files.
    let mut known: Vec<ImageId> = Vec::new();
    for image in w.vault.images().unwrap() {
        known.extend(w.vault.files(&image.id).unwrap().iter().map(|f| f.image));
        known.push(image.id);
    }
    known.dedup();
    let roll = w.p.join("roll");
    let files = ["IMG_1.NEF", "IMG_1.JPG", "IMG_2.JPG"]
        .iter()
        .map(|name| {
            let id = known.iter().copied().find(|id| {
                w.vault
                    .locations(id)
                    .unwrap()
                    .iter()
                    .any(|l| l.path.ends_with(name))
            });
            (roll.join(name), id)
        })
        .collect();
    (w.p.join("libdisk/Library"), files)
}

fn card_of(w: &World) -> helios_library::import::Card {
    let (root, files) = pair_card(w);
    helios_library::import::card_safety(&w.vault, &root, &w.p.join("roll"), "CARD", files).unwrap()
}

/// Copy contents per level (`docs/design/raw-jpeg-pairs.md`, section
/// 6.1): a favourites rule whose minimum asks for the raw only and whose
/// target asks for every file. The minimum places the pair's raw and the
/// lone JPEG (a JPEG-only photo's master, its only original), never the
/// pair's JPEG; the target then places the JPEG.
#[test]
fn a_minimum_of_raw_only_places_the_raw_and_the_target_the_jpeg() {
    let contents = levels::LevelContents {
        minimum: levels::Contents::RawOnly,
        target: levels::Contents::Full,
    };
    let (w, [raw, jpeg, lone]) = pair_world_with("contents-raw-full", &[], contents);
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let levels = strategy::photo_levels(&w.vault, &known, &s).unwrap();
    assert!(!levels[&jpeg].asked.minimum && levels[&jpeg].asked.target);
    assert_eq!(levels[&jpeg].state, levels::LevelState::AtMinimum);
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    let ids = |list: &[(helios_storage::VolumeId, Vec<ImageId>)]| -> Vec<ImageId> {
        list.iter()
            .flat_map(|(_, ids)| ids.iter().copied())
            .collect()
    };
    let minimum = ids(&plan.minimum);
    assert!(
        minimum.contains(&raw) && minimum.contains(&lone),
        "{plan:?}"
    );
    assert!(!minimum.contains(&jpeg), "{plan:?}");
    assert_eq!(ids(&plan.target), [jpeg], "{plan:?}");
}

/// `raw_only` at both levels: the pair's JPEG gets no backup copy, its
/// photo meets its rule through its raw, and the card is safe once the
/// raw and the lone JPEG are backed up, the pair's JPEG kept by its
/// library copy alone and counted apart (section 6.4).
#[test]
fn raw_only_leaves_the_jpeg_out_and_the_card_counts_it_kept_single() {
    let contents = levels::LevelContents {
        minimum: levels::Contents::RawOnly,
        target: levels::Contents::RawOnly,
    };
    let (w, [raw, _jpeg, _lone]) = pair_world_with("contents-raw-only", &[], contents);
    let before = card_of(&w);
    assert!(!before.safe_to_format, "{before:?}");
    assert_eq!((before.short, before.kept_single), (2, 1), "{before:?}");
    let reports = backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    assert_eq!(
        reports[0].copied, 2,
        "the raw and the lone JPEG: {reports:?}"
    );
    let counts = levels_now(&w);
    assert_eq!(counts[0].at_target, 2, "{counts:?}");
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let known = registry::known(&w.vault).unwrap();
    assert_eq!(
        strategy::photo_levels(&w.vault, &known, &s).unwrap()[&raw].state,
        levels::LevelState::AtTarget
    );
    let after = card_of(&w);
    assert!(after.safe_to_format, "{after:?}");
    assert_eq!((after.short, after.kept_single), (0, 1), "{after:?}");
}

/// `jpeg_only`: the pair's JPEG and the lone JPEG are placed, never the
/// pair's raw.
#[test]
fn jpeg_only_places_the_camera_file_and_a_jpeg_only_photo_s_master() {
    let contents = levels::LevelContents {
        minimum: levels::Contents::JpegOnly,
        target: levels::Contents::JpegOnly,
    };
    let (w, [raw, jpeg, lone]) = pair_world_with("contents-jpeg-only", &[], contents);
    let s = strategy::load(&w.vault, &Scope::Library).unwrap().unwrap();
    let known = registry::merged(&w.vault, &w.plugged.volumes()).unwrap();
    let plan = backup::plan(&w.vault, &known, &s).unwrap();
    let minimum: Vec<ImageId> = plan
        .minimum
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    assert!(
        minimum.contains(&jpeg) && minimum.contains(&lone),
        "{plan:?}"
    );
    assert!(!minimum.contains(&raw), "{plan:?}");
    assert!(plan.target.is_empty(), "{plan:?}");
}

/// "Safe to format" judges a card's files by their photo's rule: under
/// `full`, a pair whose JPEG lost its backup copy keeps the card unsafe,
/// even though its raw meets the rule.
#[test]
fn a_card_is_safe_only_when_every_file_its_photo_s_rule_asks_for_is_copied() {
    let (w, [_raw, jpeg, _lone]) = pair_world("contents-card-full", &[]);
    backup::run(&w.vault, &w.jobs, &w.plugged, Trigger::ByHand, 500, None).unwrap();
    let card = card_of(&w);
    assert!(card.safe_to_format, "{card:?}");
    assert_eq!(card.kept_single, 0);
    let lost: Vec<_> = w
        .vault
        .locations(&jpeg)
        .unwrap()
        .into_iter()
        .filter(|l| l.path.starts_with(w.p.join("A")))
        .map(|l| {
            (
                jpeg,
                l.path.clone(),
                helios_vault::Location {
                    presence: Presence::Missing,
                    ..l
                },
            )
        })
        .collect();
    assert_eq!(lost.len(), 1);
    w.vault.update_locations(&lost).unwrap();
    let card = card_of(&w);
    assert!(!card.safe_to_format, "{card:?}");
    assert_eq!(card.short, 1, "{card:?}");
}

/// Every entry under `dir`, folders included, sorted.
fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p.clone());
            }
            out.push(p);
        }
    }
    out.sort();
    out
}
