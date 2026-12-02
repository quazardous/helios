//! Helios's backup and library health checks over a temporary library,
//! fake volumes and no window: the registry runs as the desktop's does
//! and each case checks the findings' level, message, fix command and
//! arguments. What the Health page shows of them (a finding's line, a fix
//! opening the Storage page) stays in `helios-gui`'s `tests/it/health.rs`.
//!
//! Moved from the GUI harness (docs/testing-strategy.md, "Kittests check
//! what is on screen"): the same cases and checks, a run of the checks
//! instead of a window per case.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use helios_health::{Context, Finding, Gather, Level, Registry};
use helios_library::health::{Database, State};
use helios_storage::health::backup::Backup;
use helios_storage::strategy::{self, Scope, Strategy};
use helios_storage::{Identity, Role, Volume, VolumeId, VolumeKind, detect, registry, scan};
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;
use serde_json::json;

/// When the first scan ran.
const FIRST: u64 = 86_400 * 10 + 43_200;
const DAY: u64 = 86_400;
const GB: u64 = 1_000_000_000;

fn disk(id: &str, name: &str, mount: &Path) -> Volume {
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: name.into(),
        label: Some(name.into()),
        kind: VolumeKind::External,
        capacity: Some(1000 * GB),
        free: Some(500 * GB),
        mount: Some(mount.to_path_buf()),
        ..detect::weak(name, None)
    }
}

/// A library (`library.db` in a temporary folder) with one photo on the
/// "Backup" disk (its role set, its copy not verified yet), and the
/// "Studio" disk; both seen at `FIRST`.
struct Library {
    dir: PathBuf,
    file: PathBuf,
    vault: Arc<Vault<SqliteStore>>,
    studio: Volume,
    backup: Volume,
}

impl Library {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "helios-library-health-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b) = (dir.join("studio"), dir.join("backup"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let photo = b.join("photo.jpg");
        std::fs::write(&photo, b"not really a jpeg, enough for the vault").unwrap();
        let file = dir.join("library.db");
        let vault = Arc::new(Vault::new(SqliteStore::open(&file).unwrap()));
        vault.import_file(&photo, 1).unwrap();
        let studio = disk("uuid:studio", "Studio", &a);
        let mut backup = disk("uuid:backup", "Backup", &b);
        scan::scan(&vault, &[studio.clone(), backup.clone()], "pc", FIRST, None).unwrap();
        backup.roles.insert(Role::Storage);
        registry::save(&vault, &backup).unwrap();
        Self {
            dir,
            file,
            vault,
            studio,
            backup,
        }
    }

    fn strategy(&self, strategy: Option<&Strategy>) {
        strategy::save(&self.vault, &Scope::Library, strategy).unwrap();
    }

    /// What a run reads with `mounted` plugged in at `now`.
    fn context(&self, mounted: &[&Volume], now: u64) -> Facts {
        let mounted: Vec<Volume> = mounted.iter().map(|v| (*v).clone()).collect();
        Facts {
            volumes: mounted.clone(),
            library: Some(self.dir.clone()),
            vault: Some(self.file.clone()),
            backup: Some(Backup::read(&self.vault, &mounted, now).unwrap()),
            database: Some(database(&self.file)),
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a run's modules read, fixed by the test (each module gathers its
/// own in the application).
struct Facts {
    volumes: Vec<Volume>,
    library: Option<PathBuf>,
    vault: Option<PathBuf>,
    backup: Option<Backup>,
    database: Option<Database>,
}

impl Facts {
    /// The storage, library and backup checks over these facts, in the
    /// desktop's order, run once.
    fn run(&self) -> Vec<Finding> {
        let mut r = Registry::new(Arc::new(egui_pop_hooks::Kernel::new()));
        helios_storage::health::register(
            &mut r,
            &Gather::fixed(helios_storage::health::Disks {
                volumes: self.volumes.clone(),
                library: self.library.clone(),
            }),
        );
        helios_library::health::register(
            &mut r,
            &Gather::fixed(State {
                volumes: self.volumes.clone(),
                library: self.library.clone(),
                library_folder: None,
                vault: self.vault.clone(),
                changed_outside: None,
                raw_jpeg_pairs: None,
                database: self.database.clone(),
            }),
        );
        helios_storage::health::backup::register(&mut r, &Gather::fixed(self.backup.clone()));
        r.run(&Context::default())
    }
}

/// What the node reads of the database `file`, as its health inputs do.
fn database(file: &Path) -> Database {
    Database {
        opens: helios_vault_sqlite::health::opens(file),
        problems: helios_vault_sqlite::health::quick_check(file),
    }
}

fn finding<'a>(found: &'a [Finding], id: &str) -> Option<&'a Finding> {
    found.iter().find(|f| f.id == id)
}

#[test]
fn no_strategy_is_a_warning_and_a_strategy_set_is_fine() {
    let lib = Library::new("none");
    let found = lib.context(&[&lib.studio, &lib.backup], FIRST).run();
    let f = finding(&found, "backup.strategy").unwrap();
    assert_eq!(f.level, Level::Warning);
    assert_eq!(f.message.to_string(), "No backup is set up");
    // Without a strategy, the other backup checks say nothing.
    for id in [
        "backup.met",
        "backup.destinations-seen",
        "backup.unverified",
    ] {
        assert!(finding(&found, id).is_none(), "{id}");
    }

    // Set: fine.
    lib.strategy(Some(&Strategy::default()));
    let found = lib.context(&[&lib.studio, &lib.backup], FIRST).run();
    assert_eq!(finding(&found, "backup.strategy").unwrap().level, Level::Ok);
}

#[test]
fn photos_short_of_their_copies_offer_back_up_now_or_the_storage_page() {
    let lib = Library::new("met");
    lib.strategy(Some(&Strategy::default()));
    // The backup disk plugged in: "Back up now".
    let found = lib.context(&[&lib.studio, &lib.backup], FIRST).run();
    let f = finding(&found, "backup.met").unwrap();
    assert_eq!(f.level, Level::Warning);
    assert_eq!(f.message.to_string(), "Photos short of their backups: 1");
    assert_eq!(f.fix.as_ref().unwrap().command, "library.backupNow");

    // None plugged in: the Storage page.
    let found = lib.context(&[&lib.studio], FIRST).run();
    let f = finding(&found, "backup.met").unwrap();
    assert_eq!(f.fix.as_ref().unwrap().command, "library.storage");

    // Verified: met.
    let photo = lib.vault.images().unwrap()[0].id;
    strategy::record_verified(
        &lib.vault,
        &photo,
        &lib.backup.id,
        Path::new("photo.jpg"),
        FIRST,
    )
    .unwrap();
    let found = lib.context(&[&lib.studio, &lib.backup], FIRST).run();
    assert_eq!(finding(&found, "backup.met").unwrap().level, Level::Ok);
}

#[test]
fn a_backup_disk_away_too_long_asks_to_be_plugged_in() {
    let lib = Library::new("seen");
    lib.strategy(Some(&Strategy::default()));
    // Away 20 days: past the 14 by default.
    let found = lib.context(&[&lib.studio], FIRST + 20 * DAY).run();
    let f = finding(&found, "backup.destinations-seen/uuid:backup").unwrap();
    assert_eq!(f.level, Level::Warning);
    assert_eq!(f.message.to_string(), "Backup was last seen 20 days ago");
    let x = f.fix.as_ref().unwrap();
    assert_eq!(x.command, "library.storage");
    assert_eq!(x.args["volume"], "uuid:backup");
    assert_eq!(x.label.to_string(), "Plug in Backup to back up");

    // Ten days, or a longer setting: fine.
    let found = lib.context(&[&lib.studio], FIRST + 10 * DAY).run();
    assert_eq!(
        finding(&found, "backup.destinations-seen").unwrap().level,
        Level::Ok
    );
    let mut facts = lib.context(&[&lib.studio], FIRST + 20 * DAY);
    facts.backup.as_mut().unwrap().destination_days = 30;
    let found = facts.run();
    assert!(finding(&found, "backup.destinations-seen/uuid:backup").is_none());
}

#[test]
fn the_library_opens_and_its_disk_needs_room() {
    let lib = Library::new("library");
    let found = lib.context(&[&lib.studio, &lib.backup], FIRST).run();
    let f = finding(&found, "library.default").unwrap();
    assert_eq!(f.level, Level::Ok);
    assert_eq!(f.message.to_string(), "The library opens and has room");

    // Its disk at 1 GB free: a warning, the fix on the Storage page.
    let mut home = disk("uuid:home", "Home", &lib.dir);
    home.free = Some(GB);
    let found = lib.context(&[&home], FIRST).run();
    let f = finding(&found, "library.default").unwrap();
    assert_eq!(f.message.to_string(), "The library's disk is almost full");
    let x = f.fix.as_ref().unwrap();
    assert_eq!(x.command, "library.storage");
    assert_eq!(x.args["volume"], "uuid:home");

    // A file that is no library: a problem, its folder offered.
    let mut facts = lib.context(&[&lib.studio], FIRST);
    let bad = lib.dir.join("broken.db");
    std::fs::write(&bad, vec![0x5a; 8192]).unwrap();
    facts.database = Some(database(&bad));
    facts.vault = Some(bad);
    let found = facts.run();
    let f = finding(&found, "library.default").unwrap();
    assert_eq!(f.level, Level::Problem);
    let x = f.fix.as_ref().unwrap();
    assert_eq!(x.command, "library.openFolder");
    assert_eq!(x.args["path"], json!(lib.dir.display().to_string()));
}
