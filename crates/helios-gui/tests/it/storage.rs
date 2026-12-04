//! The Storage page (the Settings app's Storage and Backup scopes) and
//! offline photos, over a temporary vault and fake
//! volumes: the page lists an online and an offline volume, and saves a
//! new name and a role; a photo on an unplugged disk shows its unplugged-disk
//! badge and says which disk to plug in; plugging it in clears the badge.
//! With a backup strategy: the import window's strategy line, each photo's
//! backup badge and the `backup:` filters, and a card short of its backups
//! said safe to format once a backup job ends.
//!
//! These need a whole shell (the Library, the import window, the health
//! check, the desktop's dialogs). The Storage page's tests that need
//! none of them run without the shell, on the feature host
//! (`src/shell/storage_tests.rs`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable as _};
use helios_core::Bus;
use helios_gui::persist::Persist;
use helios_gui::shell::{NodeStorage, STORAGE_COMMAND};
use helios_gui::{Shell, headless, helios_panels};
use helios_library::backup;
use helios_library::import::{self, Options, Placement};
use helios_shell::commands::Origin;
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, Volume, VolumeId, VolumeKind, Volumes, detect, registry, scan,
};
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;
use serde_json::json;

/// Volumes plugged in and out by the test, read as slowly as it says
/// (a network drive's free space).
#[derive(Default)]
struct Plugged(Mutex<Vec<Volume>>, Mutex<Duration>);

impl Volumes for Plugged {
    fn volumes(&self) -> Vec<Volume> {
        let slow = *self.1.lock().unwrap();
        std::thread::sleep(slow);
        self.0.lock().unwrap().clone()
    }
}

impl Plugged {
    fn set(&self, volumes: &[&Volume]) {
        *self.0.lock().unwrap() = volumes.iter().map(|v| (*v).clone()).collect();
    }
}

fn disk(id: &str, name: &str, mount: &Path) -> Volume {
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: name.into(),
        label: Some(name.into()),
        kind: VolumeKind::External,
        capacity: Some(1_000_000_000),
        free: Some(400_000_000),
        mount: Some(mount.to_path_buf()),
        ..detect::weak(name, None)
    }
}

/// When the first scan ran: noon of 1970-01-11 (UTC), that day in the
/// time zones within twelve hours of it.
const FIRST: u64 = 86_400 * 10 + 43_200;
const DAY: u64 = 86_400;

/// A fresh folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("helios-gui-storage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A vault with one photo on the "Backup" disk, two disks known (the
/// "Studio" disk and "Backup"), and a shell over it.
struct World {
    dir: PathBuf,
    vault: Arc<Vault<SqliteStore>>,
    persist: Persist<SqliteStore>,
    plugged: Arc<Plugged>,
    link: Arc<NodeStorage>,
    studio: Volume,
    backup: Volume,
    photo: String,
}

impl World {
    fn new(name: &str) -> (Self, Shell) {
        let dir = folder(name);
        let (a, b) = (dir.join("studio"), dir.join("backup"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let file = b.join("photo.jpg");
        std::fs::write(&file, b"not really a jpeg, enough for the vault").unwrap();
        let persist = Persist::new(
            SqliteStore::open(&dir.join("vault.db")).unwrap(),
            Arc::new(Bus::new()),
            crate::hooks(),
        );
        let vault = persist.vault().clone();
        let photo = vault.import_file(&file, 1).unwrap().hex();
        let studio = disk("uuid:studio", "Studio", &a);
        let backup = disk("uuid:backup", "Backup", &b);
        let plugged = Arc::new(Plugged::default());
        plugged.set(&[&studio, &backup]);
        scan::scan(&vault, &plugged.volumes(), "studio-pc", FIRST, None).unwrap();
        let mut shell = Shell::new(helios_panels(), None);
        let link = Arc::new(NodeStorage::new(persist.node(), plugged.clone(), "test"));
        assert!(
            link.settle(Duration::from_secs(10)),
            "read through the node"
        );
        shell.set_storage(link.clone());
        assert!(link.settle(Duration::from_secs(10)));
        let world = Self {
            dir,
            vault,
            persist,
            plugged,
            link,
            studio,
            backup,
            photo,
        };
        (world, shell)
    }

    /// Plugs in `volumes` (the others out) and scans, as the background
    /// scan does; the library follows as the desktop's frame does.
    fn plug(&mut self, h: &mut Harness<'_, Shell>, volumes: &[&Volume], now: u64) {
        self.plugged.set(volumes);
        scan::scan(&self.vault, &self.plugged.volumes(), "studio-pc", now, None).unwrap();
        let since = h.state().app().handle().last_event();
        self.persist.frame_settled(h.state_mut(), now as f64);
        assert!(locations_changed(h, since), "the scan is heard");
        h.state_mut().refresh_volumes();
        self.persist.fill_library(h.state_mut()).unwrap();
        self.settle(h);
    }

    /// Waits for the Storage link's reads through the node, then shows
    /// them as a frame does.
    fn settle(&self, h: &mut Harness<'_, Shell>) {
        assert!(
            self.link.settle(Duration::from_secs(10)),
            "the node answers"
        );
        h.settle();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Steps frames until `done` holds, for ten seconds at most.
fn until(h: &mut Harness<'_, Shell>, what: &str, done: impl Fn(&Harness<'_, Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never got there: {what}");
}

fn known(vault: &Vault<SqliteStore>, id: &str) -> Volume {
    registry::known(vault)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == id)
        .unwrap()
}

/// The Storage page is the Settings app's Storage scope: `library.storage`
/// opens it on a volume, whose row says when and where it was last seen;
/// a role toggled and a name typed in place are saved, and "Forget…"
/// asks first.
#[test]
fn the_page_lists_online_and_offline_volumes_and_saves_edits() {
    let (mut world, shell) = World::new("page");
    let mut h = headless::harness(shell, vec2(1600.0, 900.0));
    // The backup disk goes: offline, last seen at the first scan.
    let studio = world.studio.clone();
    world.plug(&mut h, &[&studio], FIRST + DAY);
    h.state_mut()
        .run(
            STORAGE_COMMAND,
            json!({ "volume": "uuid:backup" }),
            Origin::User,
        )
        .unwrap();
    until(&mut h, "the page", |h| {
        h.query_by_label_contains("Last seen 1970-01-11 on studio-pc")
            .is_some()
    });
    assert!(h.state().storage_page_open());
    let listed: Vec<(String, bool)> = h
        .state()
        .storage_volumes()
        .iter()
        .map(|v| (v.name.clone(), v.online()))
        .collect();
    assert_eq!(
        listed,
        [("Studio".to_string(), true), ("Backup".to_string(), false)],
        "online first"
    );

    // A role toggled is saved: the first "Storage" checkbox is the
    // studio disk's (listed first).
    h.query_all_by_role_and_label(egui::accesskit::Role::CheckBox, "Storage")
        .next()
        .expect("the studio disk's Storage role")
        .click();
    until(&mut h, "the role saved", |_| {
        known(&world.vault, "uuid:studio")
            .roles
            .contains(&Role::Storage)
    });

    // Renamed: typed in its name field, saved when it loses the focus.
    let name = || {
        By::new()
            .role(egui::accesskit::Role::TextInput)
            .value("Studio")
    };
    until(&mut h, "the table read again", |h| {
        h.query(name()).is_some()
    });
    h.get(name()).focus();
    h.settle();
    h.get(name()).type_text("-SSD");
    h.settle();
    h.key_press(egui::Key::Enter);
    // Where the cursor lands on focus is egui's: the new name holds
    // what was typed.
    until(&mut h, "the name saved", |_| {
        known(&world.vault, "uuid:studio").name.contains("-SSD")
    });
    // Kept by the next scan.
    let studio = world.studio.clone();
    scan::scan(&world.vault, &[studio], "studio-pc", FIRST + 2 * DAY, None).unwrap();
    let saved = known(&world.vault, "uuid:studio");
    assert!(saved.name.contains("-SSD"));
    assert!(saved.roles.contains(&Role::Storage));

    // "Forget…" asks first, naming the disk.
    until(&mut h, "the actions", |h| {
        h.query_all_by_label("Forget…").count() == 2
    });
    h.query_all_by_label("Forget…").nth(1).unwrap().click();
    until(&mut h, "the confirmation", |h| {
        h.query_by_label("Forget what was seen on Backup?")
            .is_some()
    });
    h.state_mut()
        .run(
            "dialog.answer",
            json!({ "answer": "primary" }),
            Origin::User,
        )
        .unwrap();
    until(&mut h, "answered", |h| {
        h.query_by_label("Forget what was seen on Backup?")
            .is_none()
    });
}

/// The Caches page's "In use": its label at once, its value read by the
/// kernel and kept fresh in the background.
#[test]
fn the_caches_in_use_fills_in_from_the_read_kernel() {
    let (_world, shell) = World::new("in-use");
    let mut shell = shell;
    helios_gui::caches::register(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1600.0, 900.0));
    h.settle();
    h.state_mut()
        .run(
            "admin.open",
            json!({ "path": "storage/caches" }),
            Origin::User,
        )
        .unwrap();
    until(&mut h, "the label", |h| {
        h.query_by_label("In use").is_some()
    });
    until(&mut h, "the caches' use", |h| {
        h.query_by_label_contains("Caches hold").is_some()
    });
    let reads = h.state().reads().expect("the read kernel");
    let r = reads.peek(helios_gui::caches::STATS_COMMAND, &json!({}));
    assert!(r.value.is_some(), "kept by the kernel");
}

#[test]
fn an_offline_photo_shows_its_badge_and_plugging_its_disk_in_clears_it() {
    let (mut world2, mut shell) = World::new("badge");
    world2.persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    let photo = world2.photo.clone();
    let badges = |h: &Harness<'_, Shell>| h.state().library().badges_of(&h.ctx, &photo);
    assert!(badges(&h).is_empty(), "present: no badge");

    // Unplugged: the plugs badge named by its disk ("On Backup,
    // unplugged", a symbol with that tooltip, not the word "offline"),
    // its note, the plug-in message.
    let studio = world2.studio.clone();
    world2.plug(&mut h, &[&studio], FIRST + DAY);
    assert_eq!(badges(&h), ["On Backup, unplugged"]);
    let note = h
        .state()
        .library()
        .presence_note(&photo)
        .map(|m| h.state().text(m));
    assert_eq!(
        note.as_deref(),
        Some("On Backup, last seen 1970-01-11 on studio-pc")
    );
    let refused = h
        .state()
        .library()
        .unavailable(&photo)
        .map(|m| h.state().text(m));
    assert_eq!(
        refused.as_deref(),
        Some("Plug in Backup to open this photo (last seen 1970-01-11 on studio-pc)")
    );

    // Plugged in again: present, the badge gone.
    let backup = world2.backup.clone();
    world2.plug(&mut h, &[&studio, &backup], FIRST + 2 * DAY);
    assert!(badges(&h).is_empty(), "plugged in: no badge");
    assert!(h.state().library().unavailable(&photo).is_none());

    // Its file deleted: the "missing" badge.
    std::fs::remove_file(world2.dir.join("backup/photo.jpg")).unwrap();
    world2.plugged.set(&[&studio, &backup]);
    scan::scan(
        &world2.vault,
        &world2.plugged.volumes(),
        "studio-pc",
        FIRST + 3 * DAY,
        None,
    )
    .unwrap();
    let since = h.state().app().handle().last_event();
    world2.persist.frame_settled(h.state_mut(), 0.0);
    assert!(locations_changed(&h, since));
    world2.persist.fill_library(h.state_mut()).unwrap();
    assert_eq!(badges(&h), ["missing"]);
}

/// Whether `library.changed` said where copies are changed (a scan)
/// since the journal's event `since`, the volumes and the Library read
/// again.
fn locations_changed(h: &Harness<'_, Shell>, since: u64) -> bool {
    h.state()
        .app()
        .handle()
        .events_since(since)
        .iter()
        .any(|e| {
            e.name == helios_gui::library_changed::CHANGED
                && e.data["kinds"]
                    .as_array()
                    .is_some_and(|k| k.contains(&json!("locations")))
                && e.data["ran"]
                    .as_array()
                    .is_some_and(|r| r.contains(&json!(helios_gui::library_changed::FILL)))
        })
}

/// Gives the known volume `id` the roles `roles`.
fn give_roles(vault: &Vault<SqliteStore>, id: &str, roles: &[Role]) {
    let mut v = known(vault, id);
    v.roles = roles.iter().copied().collect();
    registry::save(vault, &v).unwrap();
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The import window's strategy line: no strategy offers the Storage
/// page; a strategy names its disks, plugged in or not seen for days.
#[test]
fn the_import_windows_strategy_line_says_what_backups_the_photos_get() {
    let (world, shell) = World::new("line");
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    // None: "No backup set up:", its button opens the Storage page.
    h.state_mut()
        .run("library.importWindow", json!(null), Origin::User)
        .unwrap();
    h.settle();
    assert_eq!(
        h.state().import_backup_line(),
        ("No backup set up:".to_string(), true)
    );
    let _ = h.get_by_label("No backup set up:");
    h.get_by_label("Storage…").click_accesskit();
    until(&mut h, "the Storage page", |h| {
        h.state().storage_page_open()
    });

    // Two copies on any backup disk, both plugged in.
    give_roles(&world.vault, "uuid:studio", &[Role::Storage]);
    give_roles(&world.vault, "uuid:backup", &[Role::Storage]);
    let two = Strategy {
        copies: 2,
        ..Strategy::default()
    };
    strategy::save(&world.vault, &Scope::Library, Some(&two)).unwrap();
    h.state_mut().refresh_volumes();
    world.settle(&mut h);
    assert_eq!(
        h.state().import_backup_line(),
        (
            "2 copies: Backup (plugged in), Studio (plugged in)".to_string(),
            false
        )
    );
    h.settle();
    let _ = h.get_by_label("2 copies: Backup (plugged in), Studio (plugged in)");

    // The studio disk last seen three days ago, unplugged since.
    let (studio, backup) = (world.studio.clone(), world.backup.clone());
    world.plugged.set(&[&studio, &backup]);
    scan::scan(
        &world.vault,
        &world.plugged.volumes(),
        "studio-pc",
        now() - 3 * DAY - 60,
        None,
    )
    .unwrap();
    world.plugged.set(&[&backup]);
    h.state_mut().refresh_volumes();
    world.settle(&mut h);
    assert_eq!(
        h.state().import_backup_line().0,
        "2 copies: Backup (plugged in), Studio (not seen for 3 days)"
    );
}

/// Each photo's backups as a badge in the grid, once the library has a
/// strategy, and the `backup:` filters of the search field.
#[test]
fn photos_show_their_backups_and_the_search_filters_on_them() {
    let (mut world, mut shell) = World::new("backups");
    // A second photo, on the studio disk only.
    let other_file = world.dir.join("studio/other.jpg");
    std::fs::write(&other_file, b"another photo, on the studio disk").unwrap();
    let other = world.vault.import_file(&other_file, 2).unwrap().hex();
    scan::scan(
        &world.vault,
        &world.plugged.volumes(),
        "studio-pc",
        FIRST + 1,
        None,
    )
    .unwrap();
    give_roles(&world.vault, "uuid:backup", &[Role::Storage]);
    world.persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    let photo = world.photo.clone();
    let badges = |h: &Harness<'_, Shell>, id: &str| h.state().library().badges_of(&h.ctx, id);
    // No strategy: no backup badge.
    assert!(badges(&h, &photo).is_empty(), "{:?}", badges(&h, &photo));

    let refresh = |h: &mut Harness<'_, Shell>, world: &World| {
        h.state_mut().refresh_volumes();
        world.persist.fill_library(h.state_mut()).unwrap();
        world.settle(h);
    };
    strategy::save(&world.vault, &Scope::Library, Some(&Strategy::default())).unwrap();
    refresh(&mut h, &world);
    // On the backup disk, not verified; the other on no backup disk.
    assert_eq!(badges(&h, &photo), ["unverified"]);
    assert_eq!(badges(&h, &other), ["no backup"]);

    // Verified: backed up.
    let id = helios_vault::ImageId::from_hex(&photo).unwrap();
    strategy::record_verified(
        &world.vault,
        &id,
        &VolumeId("uuid:backup".into()),
        Path::new("photo.jpg"),
        FIRST + 2,
    )
    .unwrap();
    refresh(&mut h, &world);
    assert_eq!(badges(&h, &photo), ["backed up"]);

    // The filters, run in the vault's query on the host's turn.
    let shown = |h: &mut Harness<'_, Shell>, world: &mut World, typed: &str| {
        h.state()
            .library_mut()
            .set_filter(egui_pop::views::library::filter::Filter::parse(typed));
        world.persist.frame_settled(h.state_mut(), 1.0);
        h.state().library().shown()
    };
    assert_eq!(
        shown(&mut h, &mut world, "backup:met"),
        std::slice::from_ref(&photo)
    );
    assert_eq!(
        shown(&mut h, &mut world, "backup:none"),
        std::slice::from_ref(&other)
    );
    assert_eq!(
        shown(&mut h, &mut world, "backup:short"),
        std::slice::from_ref(&other)
    );

    // Two copies asked: one is short.
    let two = Strategy {
        copies: 2,
        ..Strategy::default()
    };
    strategy::save(&world.vault, &Scope::Library, Some(&two)).unwrap();
    refresh(&mut h, &world);
    assert_eq!(badges(&h, &photo), ["backup short"]);
    let mut short = shown(&mut h, &mut world, "backup:short");
    short.sort();
    let mut both = vec![photo.clone(), other.clone()];
    both.sort();
    assert_eq!(short, both);
    assert!(shown(&mut h, &mut world, "backup:met").is_empty());
}

/// A card left in the reader short of its backups: once a backup job
/// ends with its photos backed up, a toast says it is safe to format.
#[test]
fn a_card_short_of_its_backups_is_said_safe_once_a_backup_ends() {
    let (world, shell) = World::new("card-safe");
    give_roles(&world.vault, "uuid:studio", &[Role::Library]);
    give_roles(&world.vault, "uuid:backup", &[Role::Storage]);
    let one = Strategy {
        triggers: [Trigger::ByHand].into(),
        ..Strategy::default()
    };
    strategy::save(&world.vault, &Scope::Library, Some(&one)).unwrap();
    let card = world.dir.join("EOS_DIGITAL");
    let dcim = card.join("DCIM/100CANON");
    std::fs::create_dir_all(&dcim).unwrap();
    std::fs::write(dcim.join("IMG_0001.JPG"), b"a photo on the card, to copy").unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    let jobs = h.state().jobs();
    let options = Options {
        placement: Placement::Copy {
            into: Some(world.dir.join("studio/Library")),
        },
        signals: false,
        ..Options::default()
    };
    let report = import::import(
        world.vault.as_ref(),
        &jobs,
        std::slice::from_ref(&card),
        &options,
        FIRST + 10,
        &mut |_: &serde_json::Value| {},
    )
    .unwrap();
    assert_eq!(report.cards.len(), 1, "{report:?}");
    assert!(!report.cards[0].safe_to_format, "{report:?}");
    h.state()
        .import_sink()
        .send((json!({}), json!({ "ended": report })))
        .unwrap();
    until(&mut h, "the card waits for its backups", |h| {
        h.state().cards_waiting_for_backups() == ["EOS_DIGITAL"]
    });

    backup::run(
        world.vault.as_ref(),
        &jobs,
        world.plugged.as_ref(),
        Trigger::ByHand,
        FIRST + 20,
        None,
    )
    .unwrap();
    let said = "EOS_DIGITAL is safe to format: every photo has its backups";
    until(&mut h, "the toast", |h| {
        h.state().notes.iter().any(|n| n == said)
    });
    assert!(h.state().cards_waiting_for_backups().is_empty());
}

/// A card's volume mounted at `root`, known by its filesystem's UUID.
fn card_volume(label: &str, root: &Path, uuid: &str) -> Volume {
    let mut v = helios_storage::Card {
        label: label.into(),
        root: root.to_path_buf(),
        capacity: Some(64_000_000_000),
    }
    .volume();
    v.id = VolumeId(format!("uuid:{uuid}"));
    v.identified_by = Identity::Uuid;
    v
}

/// One card list: a backup ends with two cards an import left short of
/// their backups still inserted. In the pass the toast says the first
/// safe to format, the Storage page's card row says it too, the second
/// (its backup copy not verified) is still waiting there and in the list
/// the health check reads, and `card.safe` is on the journal after
/// `backup.ended`, with its listeners in order; the import window's card
/// row draws the same at its paint.
#[test]
fn a_backup_ended_says_a_card_safe_everywhere_from_one_list() {
    use helios_gui::node_volumes::VolumeWatch;
    use helios_gui::shell::VOLUMES_COMMAND;

    let (mut world, mut shell) = World::new("one-card-list");
    give_roles(&world.vault, "uuid:studio", &[Role::Library]);
    give_roles(&world.vault, "uuid:backup", &[Role::Storage]);
    let one = Strategy {
        triggers: [Trigger::ByHand].into(),
        ..Strategy::default()
    };
    strategy::save(&world.vault, &Scope::Library, Some(&one)).unwrap();
    let (a, b) = (world.dir.join("EOS_DIGITAL"), world.dir.join("NIKON_D850"));
    for (card, bytes) in [
        (&a, b"a photo on the first card".as_slice()),
        (&b, b"one on the second"),
    ] {
        let dcim = card.join("DCIM/100CARD");
        std::fs::create_dir_all(&dcim).unwrap();
        std::fs::write(dcim.join("IMG_0001.JPG"), bytes).unwrap();
    }
    let (card_a, card_b) = (
        card_volume("EOS_DIGITAL", &a, "card-a"),
        card_volume("NIKON_D850", &b, "card-b"),
    );
    shell.follow_volumes(VolumeWatch::start(
        world.plugged.clone(),
        Arc::new(Bus::new()),
        shell.app().handle().bus(),
        Duration::from_millis(30),
    ));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    let (studio, backup_disk) = (world.studio.clone(), world.backup.clone());
    world.plug(
        &mut h,
        &[&studio, &backup_disk, &card_a, &card_b],
        FIRST + 5,
    );
    h.state_mut()
        .run("library.importWindow", json!(null), Origin::User)
        .unwrap();
    until(&mut h, "the cards in the import window", |h| {
        h.query_by_label("EOS_DIGITAL").is_some() && h.query_by_label("NIKON_D850").is_some()
    });

    let jobs = h.state().jobs();
    let options = Options {
        placement: Placement::Copy {
            into: Some(world.dir.join("studio/Library")),
        },
        signals: false,
        ..Options::default()
    };
    let report = import::import(
        world.vault.as_ref(),
        &jobs,
        &[a.clone(), b.clone()],
        &options,
        FIRST + 10,
        &mut |_: &serde_json::Value| {},
    )
    .unwrap();
    assert_eq!(report.cards.len(), 2, "{report:?}");
    assert!(report.cards.iter().all(|c| !c.safe_to_format), "{report:?}");
    h.state()
        .import_sink()
        .send((json!({}), json!({ "ended": report })))
        .unwrap();
    until(&mut h, "both cards wait for their backups", |h| {
        h.state().cards_waiting_for_backups() == ["EOS_DIGITAL", "NIKON_D850"]
    });

    let since = h.state().app().handle().last_event();
    backup::run(
        world.vault.as_ref(),
        &jobs,
        world.plugged.as_ref(),
        Trigger::ByHand,
        FIRST + 20,
        None,
    )
    .unwrap();
    // The second card's backup copy is not verified (its check failed or
    // has not run): it is short still.
    let second = report
        .cards
        .iter()
        .find(|c| c.label == "NIKON_D850")
        .and_then(|c| c.files[0].1)
        .expect("the second card's photo imported");
    world
        .vault
        .storage_transaction(|tx| tx.set_verified(&second.hex(), None))
        .unwrap();
    let said = "EOS_DIGITAL is safe to format: every photo has its backups";
    until(&mut h, "the toast", |h| {
        h.state().notes.iter().any(|n| n == said)
    });

    // In that same pass, from the one list: the Storage page's card rows,
    // and the cards the health check reads.
    assert_eq!(h.state().cards_waiting_for_backups(), ["NIKON_D850"]);
    let answer = h
        .state_mut()
        .run(VOLUMES_COMMAND, json!(null), Origin::User)
        .unwrap();
    let row = |id: &str| {
        answer["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("no row {id}: {answer}"))
            .clone()
    };
    assert_eq!(row("uuid:card-a")["card"], "safe", "{answer}");
    assert_eq!(row("uuid:card-a")["backupText"], "safe to format");
    assert_eq!(row("uuid:card-b")["card"], "waiting", "{answer}");
    assert_eq!(row("uuid:card-b")["backupText"], "not safe to format yet");
    assert!(
        !h.state()
            .notes
            .iter()
            .any(|n| n.starts_with("NIKON_D850 is safe"))
    );
    // On the bus: the backup's end, then the card said safe, each with
    // its listeners in their declared order.
    let events = h.state().app().handle().events_since(since);
    let ended = events
        .iter()
        .position(|e| e.name == "helios.backup.ended")
        .expect("helios.backup.ended on the journal");
    let safe = events
        .iter()
        .position(|e| e.name == "helios.card.safe")
        .expect("helios.card.safe on the journal");
    assert!(ended < safe);
    assert_eq!(
        events[ended].data["ran"],
        json!(["helios.storage.backups", "helios.cards.safety"])
    );
    assert_eq!(events[safe].data["cards"], json!(["EOS_DIGITAL"]));
    assert_eq!(
        events[safe].data["ran"],
        json!([
            "helios.cards.toast",
            "helios.storage.cards",
            "helios.health.cards"
        ])
    );

    // The import window's card rows, at their paint: the same.
    h.step();
    // Each card's line, said as its row's description.
    let said = |part: &str| {
        h.query_all(egui_kittest::kittest::by().predicate(|n| {
            n.description().is_some_and(|d| {
                // A state mark (● ○) leads the line.
                let d = d.trim_start_matches(['●', '○']).trim_start();
                d.split(" · ").any(|p| p == part)
            })
        }))
        .count()
    };
    assert_eq!(
        said("safe to format"),
        1,
        "the first card said safe in the import window"
    );
    assert_eq!(said("not safe to format yet"), 1);
}

/// The listeners of `backup.ended`, `card.safe` and `storage.read` as
/// the desktop registers them, in the order they run: a reviewed dump
/// (`tests/bus/backups.txt`). The badges, then the cards checked; the
/// toast, then the Storage page and the health check; the Library
/// showing what storage read.
#[test]
fn the_backup_points_listeners_run_in_a_declared_order() {
    let shell = Shell::new(helios_panels(), None);
    let bus = shell.app().handle().bus();
    assert_eq!(
        helios_gui::backup_end::order(&*bus) + &helios_gui::storage_read::order(&*bus),
        include_str!("../bus/backups.txt")
    );
}
