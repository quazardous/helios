//! The Storage page (the Settings app's Storage and Backup scopes) run
//! without the desktop, on the feature host (`helios_feature_host`): its
//! commands, its link to a node over a temporary vault and fake volumes,
//! its points on the application's bus, nothing else. The tests that
//! need the Library, the import window, the health check or the
//! desktop's dialogs stay on a whole desktop (helios-gui's
//! `tests/it/storage.rs`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use egui_pop::api::AppHandle;
use egui_pop::api::admin::model::Manifest;
use egui_pop::api::bus::bus_contract::Bus as ContractBus;
use egui_pop::egui::{self, vec2};
use helios_core::Message;
use helios_feature_host::{self as feature_host, Feature, Hosted, ReadPolicies, Register};
use helios_inspect::client::Client;
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, Volume, VolumeId, VolumeKind, Volumes, detect, registry, scan,
};
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;
use serde_json::json;

use helios_storage_ui::admin::{
    STRATEGY as BACKUP_STRATEGY_COMMAND, VOLUME_ROLE as VOLUME_ROLE_COMMAND,
    VOLUMES as VOLUMES_COMMAND, register_commands,
};
use helios_storage_ui::{NodeStorage, StorageLink, StoragePage, settings};

/// Add a node's enrolment field asks for its file by its task, and names
/// its filter by what it holds, not by its extension.
#[test]
fn the_enrolment_picker_says_its_task_and_its_filter() {
    use egui_pop::api::admin::model::Item;
    let w = settings::add_node_wizard(&|m: Message| m.english);
    let file = w
        .steps
        .iter()
        .flat_map(|s| &s.groups)
        .flat_map(|g| &g.items)
        .find_map(|i| match i {
            Item::Field(f) if f.draft_key() == Some(settings::ENROL_KEY) => f.input.file.clone(),
            _ => None,
        })
        .expect("the enrolment field chooses a file");
    assert_eq!(file.title, "Choose an enrolment file");
    assert_eq!(file.filter_name, "Enrolment files");
    assert_eq!(file.extensions, ["enrol"]);
    assert!(!file.folder && !file.save);
}

/// "Add a node" is a small wizard (`docs/design/ergonomics.md`,
/// "Wizards"): two steps, no summary, opened as a sheet from its page.
#[test]
fn adding_a_node_is_a_small_wizard() {
    let w = settings::add_node_wizard(&|m: Message| m.english);
    let small = helios_ui::small_wizard::SmallWizard::new(w).unwrap();
    assert_eq!(small.id(), settings::ADD_NODE_WIZARD);
    let open = helios_ui::small_wizard::open_args(settings::ADD_NODE_WIZARD, None);
    assert_eq!(open["sheet"], true);
}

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
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-storage-feature-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The storage feature as the host runs it: the Storage page's state,
/// its link, its commands, its points.
struct Storage {
    page: StoragePage,
    link: Arc<NodeStorage>,
}

impl Feature for Storage {
    fn register(&mut self, register: &mut Register<'_>, i18n: &egui_pop::i18n::I18n) {
        let link: Arc<dyn StorageLink> = self.link.clone();
        register_commands(register, &link, i18n, (&self.page.owners, &self.page.cards));
    }

    /// The Storage and Backup scopes, with their pages and the backup
    /// wizard, as the desktop's manifest places them.
    fn settings(&self, m: Manifest, t: &dyn Fn(Message) -> String) -> Manifest {
        m.scope_at("storage", "Storage", "disc", 40)
            .scope_at("backup", "Backup", "lock", 50)
            .section("storage/volumes", "Volumes", |s| {
                settings::volumes_section(s, t, "library.forgetVolume");
            })
            .section("storage/nodes", "Nodes", |s| {
                settings::nodes_section(s, t);
            })
            .section("backup/strategy", "Strategy", |s| {
                settings::strategy_section(s, t);
            })
            .wizard(settings::backup_wizard(t))
            .wizard(settings::add_node_wizard(t))
    }

    fn reads(&self) -> ReadPolicies {
        helios_storage_ui::READ_POLICIES
    }

    fn connect(&mut self, app: &AppHandle, bus: &dyn ContractBus) {
        if let Some(admin) = app.service(&egui_pop::api::admin::ADMIN) {
            admin.hook(
                settings::CHECK_ENROL,
                settings::check_enrol(|m: Message| {
                    helios_i18n::message(&helios_i18n::I18n::new("en"), &m)
                }),
            );
        }
        helios_storage_ui::read::declare(bus);
        helios_storage_ui::backup_end::declare(bus);
        self.page.attach_link(self.link.clone(), bus);
    }

    fn frame(&mut self, app: &AppHandle) {
        self.page.follow_link(app);
    }
}

type H<'a> = Harness<'a, Hosted<Storage>>;

/// A vault with one photo on the "Backup" disk, two disks known (the
/// "Studio" disk and "Backup"), and the storage feature over it.
struct World {
    dir: PathBuf,
    vault: Arc<Vault<SqliteStore>>,
    _library: helios_node_core::desktop::Library<SqliteStore>,
    _node: Arc<Client>,
    plugged: Arc<Plugged>,
    link: Arc<NodeStorage>,
    studio: Volume,
}

/// The desktop's node, its first library exchange (`nodes.sync`) held
/// back while `slow` says so: a node slow to answer.
struct Slow {
    service: Arc<dyn helios_inspect::rpc::Service>,
    slow: Arc<std::sync::atomic::AtomicBool>,
}

impl helios_inspect::rpc::Service for Slow {
    fn call(
        &self,
        method: &str,
        params: serde_json::Value,
        call: &helios_inspect::rpc::Call,
    ) -> Result<serde_json::Value, helios_inspect::rpc::Error> {
        if method == "nodes.sync" && self.slow.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(3));
        }
        self.service.call(method, params, call)
    }
}

impl World {
    fn new(name: &str, size: egui::Vec2) -> (Self, H<'static>) {
        Self::over(name, size, None)
    }

    #[cfg(unix)]
    /// [`World::new`], the node's exchanges slow while `slow` holds (and
    /// each add step given 1 s).
    fn slow(
        name: &str,
        size: egui::Vec2,
        slow: Arc<std::sync::atomic::AtomicBool>,
    ) -> (Self, H<'static>) {
        Self::over(name, size, Some(slow))
    }

    fn over(
        name: &str,
        size: egui::Vec2,
        slow: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> (Self, H<'static>) {
        let dir = folder(name);
        let (a, b) = (dir.join("studio"), dir.join("backup"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let file = b.join("photo.jpg");
        std::fs::write(&file, b"not really a jpeg, enough for the vault").unwrap();
        let library = helios_node_core::desktop::Library::on_store(
            SqliteStore::open(&dir.join("vault.db")).unwrap(),
            Arc::new(helios_core::Bus::new()),
        );
        let vault = library.vault().clone();
        let service: Arc<dyn helios_inspect::rpc::Service> = Arc::new(library.service("test"));
        let service: Arc<dyn helios_inspect::rpc::Service> = match &slow {
            Some(slow) => Arc::new(Slow {
                service,
                slow: slow.clone(),
            }),
            None => service,
        };
        let node = Arc::new(Client::in_process(service));
        vault.import_file(&file, 1).unwrap();
        let studio = disk("uuid:studio", "Studio", &a);
        let backup = disk("uuid:backup", "Backup", &b);
        let plugged = Arc::new(Plugged::default());
        plugged.set(&[&studio, &backup]);
        scan::scan(&vault, &plugged.volumes(), "studio-pc", FIRST, None).unwrap();
        let link = NodeStorage::new(&node, plugged.clone(), "test");
        let link = Arc::new(if slow.is_some() {
            link.with_step_limit(Duration::from_secs(1))
        } else {
            link
        });
        assert!(
            link.settle(Duration::from_secs(10)),
            "read through the node"
        );
        let feature = Storage {
            page: StoragePage::default(),
            link: link.clone(),
        };
        let h = feature_host::harness(feature, size);
        assert!(link.settle(Duration::from_secs(10)));
        let world = Self {
            dir,
            vault,
            _library: library,
            _node: node,
            plugged,
            link,
            studio,
        };
        (world, h)
    }

    /// Plugs in `volumes` (the others out) and scans, as the background
    /// scan does; the Storage page reads them again.
    fn plug(&mut self, h: &mut H<'_>, volumes: &[&Volume], now: u64) {
        self.plugged.set(volumes);
        scan::scan(&self.vault, &self.plugged.volumes(), "studio-pc", now, None).unwrap();
        refresh_volumes(h);
        self.settle(h);
    }

    /// Waits for the Storage link's reads through the node, then shows
    /// them as a frame does.
    fn settle(&self, h: &mut H<'_>) {
        assert!(
            self.link.settle(Duration::from_secs(10)),
            "the node answers"
        );
        h.run();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The volumes read again, as a scan's `library.changed` asks.
fn refresh_volumes(h: &mut H<'_>) {
    let bus = h.state().handle().bus();
    h.state().feature.page.refresh_volumes(&*bus);
}

/// Steps frames until `done` holds, for ten seconds at most.
fn until(h: &mut H<'_>, what: &str, done: impl Fn(&H<'_>) -> bool) {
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

/// Steps frames until the Settings app's reads have landed and the
/// frames have settled, for ten seconds at most. A read answers on its
/// own thread: one landing in the middle of a bare `h.run()` asks for
/// more frames than its step budget, a race the host's load decides.
fn settle_reads(h: &mut H<'_>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let idle = reads(h).in_flight() == 0;
        if h.try_run().is_ok() && idle && reads(h).in_flight() == 0 {
            return;
        }
        assert!(Instant::now() < deadline, "the reads never settled");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn known(vault: &Vault<SqliteStore>, id: &str) -> Volume {
    registry::known(vault)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == id)
        .unwrap()
}

/// Runs a command as the user does.
fn run(h: &mut H<'_>, id: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    h.state_mut().run(id, args)
}

/// The Studio disk's row: its name, edited in place.
fn studio_row(h: &H<'_>) -> bool {
    h.query(
        By::new()
            .role(egui::accesskit::Role::TextInput)
            .value("Studio"),
    )
    .is_some()
}

/// The read kernel the Settings app reads through.
fn reads(h: &H<'_>) -> Arc<egui_pop::api::reads::ReadKernel> {
    h.state()
        .handle()
        .service(&egui_pop::api::admin::ADMIN)
        .and_then(|a| a.reads())
        .expect("the read kernel")
}

/// The page's values are read away from the frame (the read kernel, the
/// storage link's thread): with the volumes slow to read, opening the
/// page does not wait for them, and a disk unplugged updates its row
/// while the rows read before stay on the page.
#[test]
fn the_page_draws_its_labels_at_once_and_a_refresh_never_blanks_it() {
    let (world, mut h) = World::new("kernel", vec2(1600.0, 900.0));
    h.run();
    *world.plugged.1.lock().unwrap() = Duration::from_millis(1500);
    let started = Instant::now();
    run(&mut h, "admin.open", json!({ "path": "storage/volumes" })).unwrap();
    h.step();
    h.step();
    assert!(
        started.elapsed() < Duration::from_millis(1200),
        "the frame waited for the volumes: {:?}",
        started.elapsed()
    );
    // Its labels, drawn from the page's declaration whatever was read.
    until(&mut h, "the labels", |h| {
        h.query_all_by_label("Volumes").next().is_some()
            && h.query_all_by_label("Space").next().is_some()
    });
    until(&mut h, "the rows", |h| {
        studio_row(h) && h.query_by_label_contains("2 online, 0 offline").is_some()
    });
    // The backup disk goes: its row says so, the page never blanks
    // while the volumes are read again.
    let studio = world.studio.clone();
    world.plugged.set(&[&studio]);
    scan::scan(
        &world.vault,
        std::slice::from_ref(&studio),
        "studio-pc",
        FIRST + DAY,
        None,
    )
    .unwrap();
    refresh_volumes(&mut h);
    assert!(world.link.settle(Duration::from_secs(10)));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        h.step();
        assert!(studio_row(&h), "a refresh blanked the volumes");
        assert!(
            h.query_all_by_label("Volumes").next().is_some(),
            "nor its status's label"
        );
        if h.query_by_label_contains("1 online, 1 offline").is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the unplugged disk never showed");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        h.query_by_label_contains("Last seen 1970-01-11 on studio-pc")
            .is_some(),
        "the backup disk's row is updated"
    );
    assert!(reads(&h).fetches() >= 2, "read again after the event");
}

/// Backup › Strategy edits the strategy in place: turned on, then one
/// of its triggers off, each saved at once.
#[test]
fn the_strategy_is_edited_in_the_settings_app() {
    let (world, mut h) = World::new("strategy", vec2(1280.0, 800.0));
    h.run();
    run(&mut h, "admin.open", json!({ "path": "backup/strategy" })).unwrap();
    let on = "Keep verified backup copies of every photo";
    until(&mut h, "the strategy", |h| h.query_by_label(on).is_some());
    h.get_by_label(on).click();
    until(&mut h, "turned on", |_| {
        strategy::load(&world.vault, &Scope::Library)
            .unwrap()
            .is_some()
    });
    until(&mut h, "its parts", |h| {
        h.query_by_label("After each import").is_some()
    });
    h.get_by_label("After each import").click();
    until(&mut h, "the trigger off", |_| {
        strategy::load(&world.vault, &Scope::Library)
            .unwrap()
            .is_some_and(|s| !s.triggers.contains(&Trigger::OnImport))
    });
}

#[test]
fn the_storage_scope_reads_the_volumes_and_the_strategy_from_commands() {
    let (mut world, mut h) = World::new("admin", vec2(1280.0, 900.0));
    let studio = world.studio.clone();
    world.plug(&mut h, &[&studio], FIRST + DAY);

    // Declared read-only to egui-pop: what the Settings app may read.
    let app = h.state().handle().clone();
    let spec = |id: &str| {
        app.command(&egui_pop::model::ids::CommandId::new(id).unwrap())
            .unwrap()
    };
    assert!(spec(VOLUMES_COMMAND).read_only);
    assert!(spec(BACKUP_STRATEGY_COMMAND).read_only);
    assert!(!spec(VOLUME_ROLE_COMMAND).read_only);

    // The volumes as rows: online first, with their state's tone.
    let answer = run(&mut h, VOLUMES_COMMAND, json!(null)).unwrap();
    let rows = answer["volumes"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().filter_map(|r| r["name"].as_str()).collect();
    assert_eq!(names, ["Studio", "Backup"]);
    assert_eq!(rows[0]["state"], "online");
    assert_eq!(rows[1]["state"], "offline");
    assert!(rows[1]["tone"].is_null());
    assert_eq!(rows[1]["photos"], 1);

    // A role given through its command is saved.
    run(
        &mut h,
        VOLUME_ROLE_COMMAND,
        json!({ "volume": "uuid:studio", "role": "storage" }),
    )
    .unwrap();
    assert!(world.link.settle(Duration::from_secs(10)));
    assert!(
        known(&world.vault, "uuid:studio")
            .roles
            .contains(&Role::Storage)
    );

    // The strategy: none, then the default one, its disk plugged in.
    let none = run(&mut h, BACKUP_STRATEGY_COMMAND, json!(null)).unwrap();
    assert_eq!(none["set"], false);
    strategy::save(&world.vault, &Scope::Library, Some(&Strategy::default())).unwrap();
    refresh_volumes(&mut h);
    world.settle(&mut h);
    let set = run(&mut h, BACKUP_STRATEGY_COMMAND, json!(null)).unwrap();
    assert_eq!(set["copies"], 1);
    assert_eq!(set["online"], 1, "the studio disk takes copies now");
    assert_eq!(set["summary"]["tone"], "success");

    // The Settings app's Storage scope shows the table from the command.
    run(&mut h, "admin.open", json!({ "path": "storage/volumes" })).unwrap();
    until(&mut h, "the volume table", |h| {
        studio_row(h) && h.query_by_label("offline").is_some()
    });
    h.run();
}

/// The backup wizard, opened by "Set up backups…" on Backup › Strategy:
/// Next waits for the disks to copy to, the off-site step comes only for
/// two copies or more, and finishing sets the whole strategy through
/// `library.setUpBackups`.
#[test]
fn the_backup_wizard_sets_up_the_strategy() {
    use egui::accesskit::Role as A11y;
    use egui_kittest::kittest::NodeT as _;

    let (mut world, mut h) = World::new("wizard", vec2(1280.0, 900.0));
    let studio = world.studio.clone();
    world.plug(&mut h, &[&studio], FIRST + DAY);
    run(&mut h, "admin.open", json!({ "path": "backup/strategy" })).unwrap();
    until(&mut h, "the strategy page", |h| {
        h.query_by_label("Set up backups…").is_some()
    });
    h.get_by_label("Set up backups…").click();
    until(&mut h, "the wizard", |h| {
        h.query_by_role_and_label(A11y::ListItem, "Step 1 of 5, Copies")
            .is_some()
    });
    // Two copies by default: Next, then the disks are required.
    h.get_by_label("Next").click();
    until(&mut h, "the disks step", |h| {
        h.query_all_by_label("Copy to: required.").next().is_some()
    });
    assert!(h.get_by_label("Next").accesskit_node().is_disabled());
    let state = |h: &mut H<'_>, cmd: &str, args: serde_json::Value| {
        let out = run(h, cmd, args);
        settle_reads(h);
        out
    };
    assert_eq!(
        state(&mut h, "admin.wizard.next", json!({})).unwrap_err(),
        "Copy to: required."
    );
    // One copy: no off-site step.
    let s = state(
        &mut h,
        "admin.wizard.set",
        json!({ "values": { "destination": "storage", "copies": 1 } }),
    )
    .unwrap();
    assert_eq!(s["count"], 3, "{s}");
    let s = state(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "copies", "value": 3 }),
    )
    .unwrap();
    assert_eq!(s["count"], 4);
    let s = state(&mut h, "admin.wizard.next", json!({})).unwrap();
    assert_eq!(s["step"], "off-site");
    state(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "offSite", "value": true }),
    )
    .unwrap();
    state(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "onConnect", "value": false }),
    )
    .unwrap();
    let s = state(&mut h, "admin.wizard.go", json!({ "step": "summary" })).unwrap();
    assert_eq!(s["canFinish"], true);
    until(&mut h, "the summary", |h| {
        h.query_by_role_and_label(A11y::Group, "Copy to: Any storage place")
            .is_some()
    });
    // Finishing is the button's click, as a user does it: the toast the
    // refused Next left in the corner keeps off the footer.
    let app = h.state().handle().clone();
    let toasts = app.service(&egui_pop::api::toasts::TOASTS).unwrap();
    assert!(!toasts.shown().is_empty(), "the refused Next's toast");
    h.get_by_label("Use this strategy").click();
    until(&mut h, "the strategy saved", |_| {
        strategy::load(&world.vault, &Scope::Library)
            .unwrap()
            .is_some()
    });
    let s = strategy::load(&world.vault, &Scope::Library)
        .unwrap()
        .unwrap();
    assert_eq!(s.copies, 3);
    assert!(s.off_site_required);
    assert_eq!(s.destinations, [strategy::Destination::Role(Role::Storage)]);
    assert!(s.triggers.contains(&Trigger::OnImport));
    assert!(!s.triggers.contains(&Trigger::OnConnect));
    // Opened from the Settings app: back on its page.
    assert!(egui_pop::api::admin::is_open(&app));
    // An agent finishes the same wizard with its command.
    state(
        &mut h,
        "admin.wizard.open",
        json!({ "id": "backup.setup", "values": { "copies": 1, "destination": "storage" } }),
    )
    .unwrap();
    let s = state(&mut h, "admin.wizard.go", json!({ "step": "summary" })).unwrap();
    assert_eq!(s["canFinish"], true, "{s}");
    let done = state(&mut h, "admin.wizard.finish", json!({})).unwrap();
    assert_eq!(done["command"], "library.setUpBackups", "{done}");
    until(&mut h, "the strategy set again", |_| {
        strategy::load(&world.vault, &Scope::Library)
            .unwrap()
            .is_some_and(|s| s.copies == 1)
    });
    let s = strategy::load(&world.vault, &Scope::Library)
        .unwrap()
        .unwrap();
    assert_eq!(s.destinations, [strategy::Destination::Role(Role::Storage)]);
    assert!(!s.off_site_required);
}

/// The Storage page reaches the vault through the desktop's node, off
/// the frame: while another writer holds the vault file locked, a role
/// given, a strategy set and the volumes read again cost no frame; once it
/// lets go, they are kept and shown.
#[test]
fn a_vault_held_locked_does_not_delay_the_storage_pages_frames() {
    use helios_vault::Store as _;

    let (world, mut h) = World::new("held", vec2(1280.0, 800.0));
    h.run();

    // Another writer holds the vault's file.
    let mut other = SqliteStore::open(&world.dir.join("vault.db")).unwrap();
    other.begin().unwrap();
    other
        .set_document("library/elsewhere", "held", Some(&json!(true)))
        .unwrap();
    let started = Instant::now();
    run(
        &mut h,
        VOLUME_ROLE_COMMAND,
        json!({ "volume": "uuid:studio", "role": "storage" }),
    )
    .unwrap();
    run(
        &mut h,
        "library.setUpBackups",
        json!({ "copies": 1, "destination": "storage" }),
    )
    .unwrap();
    refresh_volumes(&mut h);
    let bus = h.state().handle().bus();
    h.state().feature.page.refresh_backups(&*bus);
    for _ in 0..3 {
        h.run();
    }
    let slowest = started.elapsed();
    assert!(
        world.link.busy(),
        "the writes wait for the vault, not the frame"
    );
    within(
        "the frames with the vault held",
        slowest,
        Duration::from_secs(1),
    );
    // Shown at once all the same.
    let page = &h.state().feature.page;
    assert!(page.strategy().is_some());
    assert!(
        page.volumes()
            .iter()
            .any(|v| v.id.as_str() == "uuid:studio" && v.roles.contains(&Role::Storage)),
        "{:?}",
        page.volumes()
    );

    // Let go: kept.
    other.rollback().unwrap();
    drop(other);
    world.settle(&mut h);
    assert!(
        known(&world.vault, "uuid:studio")
            .roles
            .contains(&Role::Storage)
    );
    assert!(
        strategy::load(&world.vault, &Scope::Library)
            .unwrap()
            .is_some()
    );
}

/// Read again (a change, a node's `storage.*` event), the Storage page
/// never goes blank: frame by frame its rows stay, marked "Refreshing…"
/// while they are read, and are replaced in place.
#[test]
fn a_refresh_never_blanks_the_page() {
    let (world, mut h) = World::new("refresh", vec2(1600.0, 900.0));
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/volumes" })).unwrap();
    until(&mut h, "the page", studio_row);
    let admin = h
        .state()
        .handle()
        .service(&egui_pop::api::admin::ADMIN)
        .unwrap();
    for round in 0..3 {
        refresh_volumes(&mut h);
        admin.refresh();
        for frame in 0..8 {
            h.step();
            assert!(
                studio_row(&h),
                "round {round}, frame {frame}: the rows left the page"
            );
        }
        world.settle(&mut h);
        assert!(studio_row(&h));
    }
    until(&mut h, "the mark gone", |h| {
        h.query_by_label_contains("Refreshing").is_none()
    });
}

/// Checks that `took` is under `budget`: fails over it, or warns on a
/// machine shared with other jobs (`HELIOS_SHARED_MACHINE`), as the
/// integration tests' `wall_clock::within` does.
fn within(what: &str, took: Duration, budget: Duration) {
    if took < budget {
        return;
    }
    let message = format!("{what}: took {took:?}, over {budget:?}");
    let shared =
        std::env::var_os("HELIOS_SHARED_MACHINE").is_some_and(|v| !v.is_empty() && v != "0");
    if shared {
        eprintln!("warning (shared machine, budget not enforced): {message}");
    } else {
        panic!("{message}");
    }
}

// --- Storage › Nodes ---------------------------------------------------

/// Milliseconds since the epoch.
fn now_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// An enrolment file for a node named NAS at `address`, expiring at
/// `expires_at`, written at `path`.
fn enrolment_file(path: &Path, address: &str, expires_at: u64) {
    std::fs::write(
        path,
        json!({
            "format": "helios-enrolment",
            "version": 1,
            "name": "NAS",
            "vault_id": "v-nas",
            "addresses": [address],
            "fingerprint": "ab".repeat(32),
            "token": "a-secret-token-never-shown",
            "expires_at": expires_at,
            "uses": 1,
        })
        .to_string(),
    )
    .unwrap();
}

/// The draft of the wizard running, as its commands answer it.
fn wizard(h: &mut H<'_>, id: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let out = run(h, id, args);
    settle_reads(h);
    out
}

/// The nodes the library knows are listed with their state as an icon
/// named by its words (online; offline since a day) and their listen
/// role.
#[test]
fn the_nodes_list_says_each_state_and_role() {
    let (world, mut h) = World::new("nodes-list", vec2(1600.0, 900.0));
    let node = |name: &str, state: &str, listen: bool| {
        json!({
            "format": helios_node_core::nodes::FORMAT,
            "name": name,
            "reach": "tls://192.0.2.1:7443",
            "vault_id": format!("v-{name}"),
            "state": state,
            "last_seen": FIRST * 1000,
            "listen": listen,
            "supports": [],
        })
    };
    // The NAS says what it is (`nodes.hello`'s status record): headless,
    // an older Helios, two health warnings, one safe folder.
    let mut nas = node("NAS", "online", true);
    nas["status"] = json!({
        "format": 1,
        "kind": "headless",
        "version": "0.1.0-old",
        "os": { "name": "linux", "version": "Fedora Linux 42", "arch": "x86_64" },
        "uptime_s": 7200,
        "folders": [{
            "id": "uuid:photos", "name": "photos", "used": 500_000_000_000_u64,
            "free": 1_000_000_000_000_u64, "capacity": 4_000_000_000_000_u64,
            "quota": 2_000_000_000_000_u64, "class": "protected", "preferred": true,
        }],
        "health": { "ran": true, "level": "warning", "attention": 2, "last_run": null, "running": false },
        "jobs": { "running": 0, "ids": [] },
    });
    world.vault.set_known_node("node-nas", Some(&nas)).unwrap();
    world
        .vault
        .set_known_node("node-attic", Some(&node("Attic", "offline", false)))
        .unwrap();
    world.link.refresh();
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    until(&mut h, "both nodes", |h| {
        h.query_by_label("NAS").is_some() && h.query_by_label("Attic").is_some()
    });
    settle_reads(&mut h);
    // The state column is an icon cell named by its words: an image for
    // screen readers and agents, its words the tooltip.
    let online = h.query_by_label("Online").expect("the NAS is online");
    assert_eq!(
        online.accesskit_node().role(),
        egui::accesskit::Role::Image,
        "the NAS's state is an icon"
    );
    assert!(h.query_by_label("Listens").is_some(), "the NAS listens");
    let offline = h
        .query_by_label_contains("Offline since 1970-01-1")
        .expect("the attic is offline since its last day seen");
    assert_eq!(
        offline.accesskit_node().role(),
        egui::accesskit::Role::Image,
        "the attic's state is an icon"
    );
    assert!(h.query_by_label("Add a node…").is_some());
    // What the NAS is, each a symbol named by its plain words.
    for (label, what) in [
        ("Headless node (a server, a NAS)", "its kind"),
        (
            "Helios 0.1.0-old: this computer runs",
            "its version, warned",
        ),
        ("Health: 2 warnings", "its health"),
    ] {
        let cell = h
            .query_by_label_contains(label)
            .unwrap_or_else(|| panic!("the NAS shows {what}"));
        assert_eq!(
            cell.accesskit_node().role(),
            egui::accesskit::Role::Image,
            "{what} is an icon"
        );
    }
    assert!(
        h.query_by_label_contains("photos: 500 GB used of a 2000 GB quota")
            .is_some(),
        "the NAS's safe folder shows its space"
    );
    // The attic sends no record: its kind, version and health are
    // unknown, not guessed.
    assert_eq!(
        h.query_all_by_label_contains("Unknown: this node does not say")
            .count(),
        3,
        "the attic's kind, version and health are unknown"
    );
    // Nodes are listed: no empty state above them.
    assert!(
        h.query_by_label_contains("Nothing here yet").is_none(),
        "no empty state above a non-empty list"
    );
}

/// A node's "Details" button opens a sheet over the window with its
/// whole status record, a line each named by its label and value, and
/// Escape closes it; all through AccessKit, as a screen reader or an
/// agent would.
#[test]
fn a_nodes_details_sheet_shows_its_whole_record() {
    use egui::accesskit::Role;
    let (world, mut h) = World::new("nodes-detail", vec2(1600.0, 900.0));
    let nas = json!({
        "format": helios_node_core::nodes::FORMAT,
        "name": "NAS",
        "reach": "tls://192.0.2.1:7443",
        "vault_id": "v-NAS",
        "state": "online",
        "last_seen": FIRST * 1000,
        "latency_ms": 12,
        "listen": true,
        "supports": [],
        "status": {
            "format": 1,
            "kind": "headless",
            "version": "0.1.0-old",
            "os": { "name": "linux", "version": "Fedora Linux 42", "arch": "x86_64" },
            "folders": [
                { "id": "uuid:photos", "name": "photos", "used": 500_000_000_000_u64,
                  "quota": 2_000_000_000_000_u64, "class": "protected", "preferred": true },
                { "id": "uuid:spare", "name": "spare", "used": 0,
                  "free": 1_000_000_000_000_u64, "capacity": 4_000_000_000_000_u64 },
            ],
            "health": { "ran": true, "level": "warning", "attention": 2, "last_run": null, "running": false },
        },
    });
    world.vault.set_known_node("node-nas", Some(&nas)).unwrap();
    world.link.refresh();
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    until(&mut h, "the NAS", |h| {
        h.query_by_label("Details: NAS").is_some()
    });
    settle_reads(&mut h);
    assert_eq!(h.query_all_by_role(Role::Dialog).count(), 0);
    h.get_by_label("Details: NAS").click();
    until(&mut h, "the NAS's sheet", |h| {
        h.query_by_label("Status: Online").is_some()
    });
    assert_eq!(h.query_all_by_role(Role::Dialog).count(), 1);
    for line in [
        "Kind: Headless node (a server, a NAS)",
        "System: Fedora Linux 42 (x86_64)",
        "Latency: Answers in 12 ms",
        // Each safe folder on its own line.
        "Safe folders: photos: 500 GB used of a 2000 GB quota (preferred, redundant)\nspare: 1000 GB free of 4000 GB",
    ] {
        assert!(h.query_by_label(line).is_some(), "the sheet shows {line:?}");
    }
    assert!(
        h.query_by_label_contains("Whole record: Headless node")
            .is_some(),
        "the sheet ends with the whole record"
    );
    h.key_press(egui::Key::Escape);
    until(&mut h, "the sheet closed", |h| {
        h.query_all_by_role(Role::Dialog).count() == 0
    });
    assert!(h.query_by_label("Status: Online").is_none());
    // Escape closed the sheet, not the page under it.
    assert!(h.query_by_label("Details: NAS").is_some());
}

/// The table lists every node of the network: this computer first with
/// its version, and a paired node one release behind with its version,
/// the behind symbol named by its reason, its package, "Ping now", and
/// "How to update" showing the instruction for its package before it is
/// copied; all through AccessKit.
#[test]
fn the_nodes_table_lists_the_network_with_each_version_and_how_to_update() {
    use egui::accesskit::Role;
    let (world, mut h) = World::new("nodes-network", vec2(1800.0, 900.0));
    let own = env!("CARGO_PKG_VERSION");
    let cloudy = json!({
        "format": helios_node_core::nodes::FORMAT,
        "name": "cloudy",
        "reach": "tls://192.0.2.1:7443",
        "vault_id": "v-cloudy",
        "state": "online",
        "last_seen": FIRST * 1000,
        "latency_ms": 12,
        "listen": false,
        "supports": [],
        "status": {
            "format": 1,
            "kind": "headless",
            "version": "0.1.0",
            "package": "node-rpm",
            "os": { "name": "linux", "version": "Fedora Linux 42", "arch": "x86_64" },
        },
        "compat": { "state": "behind", "own": own, "peer": "0.1.0", "points": [] },
    });
    world
        .vault
        .set_known_node("node-cloudy", Some(&cloudy))
        .unwrap();
    world.link.refresh();
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    until(&mut h, "this computer and cloudy", |h| {
        h.query_by_label("This computer").is_some() && h.query_by_label("cloudy").is_some()
    });
    settle_reads(&mut h);
    // This computer, with the version it runs, the reference.
    assert!(h.query_by_label(own).is_some(), "this computer's version");
    let me = h
        .query_by_label_contains("the version the other nodes are compared with")
        .expect("this computer's version state");
    assert_eq!(me.accesskit_node().role(), Role::Image);
    // cloudy, its version and the behind symbol named by its reason.
    assert!(h.query_by_label("0.1.0").is_some(), "cloudy's version");
    let reason = format!("Out of date: cloudy runs 0.1.0, this Helios runs {own}");
    let behind = h
        .query_by_label(&reason)
        .expect("cloudy's behind symbol with its reason");
    assert_eq!(behind.accesskit_node().role(), Role::Image);
    assert_eq!(
        h.query_by_label("RPM package (dnf)")
            .expect("cloudy's package")
            .accesskit_node()
            .role(),
        Role::Image
    );
    assert!(h.query_by_label("12 ms").is_some(), "cloudy's latency");
    // Reached and updated from here: cloudy only, never this computer.
    assert_eq!(h.query_all_by_label("Ping now").count(), 1);
    assert!(
        run(
            &mut h,
            helios_storage_ui::nodes::PING,
            json!({ "id": "self" })
        )
        .is_err()
    );
    assert_eq!(h.query_all_by_label("How to update").count(), 1);
    h.get_by_label("How to update").click();
    let title = format!("Update cloudy to Helios {own}");
    until(&mut h, "the instruction", |h| {
        h.query_by_label(&title).is_some()
    });
    let base = format!("https://github.com/quazardous/helios/releases/download/v{own}");
    assert!(
        h.query_by_label_contains(&format!(
            "Run on cloudy:\nsudo dnf install {base}/helios-node-{own}-1.x86_64.rpm {base}/helios-cli-{own}-1.x86_64.rpm"
        ))
        .is_some(),
        "the dnf line for cloudy's rpm, both packages"
    );
    assert!(
        h.query_all_by_label("Copy")
            .any(|n| n.accesskit_node().role() == Role::Button),
        "copied on the user's go"
    );
    h.key_press(egui::Key::Escape);
    until(&mut h, "the instruction closed", |h| {
        h.query_by_label(&title).is_none()
    });
}

/// With no other node known, the node table lists this computer alone,
/// with no empty state above it or in it.
#[test]
fn the_empty_state_shows_only_for_an_empty_node_list() {
    let (world, mut h) = World::new("nodes-empty", vec2(1600.0, 900.0));
    world.link.refresh();
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    until(&mut h, "this computer alone", |h| {
        h.query_by_label("This computer").is_some()
    });
    assert!(
        h.query_by_label_contains("No other node known yet")
            .is_none(),
        "the table is not empty: this computer is in it"
    );
    settle_reads(&mut h);
    assert!(
        h.query_by_label_contains("Nothing here yet").is_none(),
        "the last add's list says nothing when no add ran"
    );
}

/// The form reads the file as it is chosen: a bad one is refused under
/// the field with its reason; a good one shows the node's name,
/// addresses and short fingerprint, never its token. Add runs off the
/// frame, and the node's refusal (here: nothing answers) is said on
/// Storage › Nodes with its reason.
#[test]
fn the_add_form_shows_the_file_then_the_refusal_with_its_reason() {
    let (world, mut h) = World::new("nodes-refused", vec2(1600.0, 900.0));
    let expired = world.dir.join("old.enrol");
    enrolment_file(&expired, "tls://127.0.0.1:1", 1);
    let fresh = world.dir.join("nas.enrol");
    enrolment_file(&fresh, "tls://127.0.0.1:1", now_ms() + 3_600_000);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    settle_reads(&mut h);
    wizard(
        &mut h,
        "admin.wizard.open",
        json!({ "id": settings::ADD_NODE_WIZARD, "values": { "enrol": expired.to_string_lossy() } }),
    )
    .unwrap();
    assert!(
        h.query_all_by_label("Enrolment file").next().is_some(),
        "the form fills the page"
    );
    let refused = wizard(&mut h, "admin.wizard.next", json!({}));
    assert!(refused.is_err(), "an expired file goes no further");
    until(&mut h, "the reason under the field", |h| {
        h.query_all_by_label_contains("This enrolment file expired")
            .next()
            .is_some()
    });
    wizard(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "enrol", "value": fresh.to_string_lossy() }),
    )
    .unwrap();
    wizard(&mut h, "admin.wizard.next", json!({})).unwrap();
    until(&mut h, "the node the file names", |h| {
        h.query_all_by_label("NAS").next().is_some()
            && h.query_all_by_label_contains("certificate abab abab abab abab")
                .next()
                .is_some()
            && h.query_all_by_label_contains("tls://127.0.0.1:1")
                .next()
                .is_some()
    });
    assert!(
        h.query_all_by_label_contains("a-secret-token")
            .next()
            .is_none(),
        "the token is never shown"
    );
    wizard(&mut h, "admin.wizard.finish", json!({})).unwrap();
    assert!(world.link.settle(Duration::from_secs(20)), "the add ends");
    // The reason in the user's words (the error vocabulary), not the
    // system's English: nothing listens on port 1.
    until(&mut h, "the refusal, with its reason", |h| {
        h.query_all_by_label_contains("NAS was not added: The other computer")
            .next()
            .is_some()
    });
    assert!(
        h.query_all_by_label_contains("cannot enrol with NAS")
            .next()
            .is_none(),
        "the technical chain stays in the log"
    );
    assert!(
        h.query_all_by_label_contains("a-secret-token")
            .next()
            .is_none(),
        "nor in the refusal"
    );
}

/// A listening node writes its enrolment file; the PC adds it through
/// the form: the node shows in the list, and the file, kept outside the
/// temp folder, is offered for deletion, which deletes it.
#[cfg(unix)]
#[test]
fn a_node_added_through_the_form_shows_in_the_list() {
    use helios_node_core::{enrol, nodes, objects, tls};
    let (world, mut h) = World::new("nodes-added", vec2(1600.0, 900.0));
    let nas = Arc::new(Vault::new(helios_vault::MemoryStore::default()));
    let service = objects::service(
        nas.clone(),
        objects::Options {
            thumbs: None,
            volumes: Arc::new(Vec::<Volume>::new()),
            map_dirs: Vec::new(),
            catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
        },
    );
    let server = tls::serve(nas.clone(), service, "127.0.0.1:0".parse().unwrap()).unwrap();
    enrol::seed_listen(&nas, server.addr()).unwrap();
    // Outside the temp folder: the add leaves it, and says so.
    let kept = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("nodes-added-{}", std::process::id()));
    std::fs::create_dir_all(&kept).unwrap();
    // The node writes it on its side and the PC gets a copy (one machine
    // here: the node deletes its own copy once used).
    let written = kept.join("on-the-nas.enrol");
    nodes::run(
        &nas,
        enrol::CREATE,
        &json!({ "out": written.to_string_lossy(), "name": "NAS" }),
    )
    .unwrap();
    let file = kept.join("nas.enrol");
    std::fs::copy(&written, &file).unwrap();
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    settle_reads(&mut h);
    // A small wizard: a sheet over the window, the Nodes page under it,
    // gone through as a person does.
    let state = wizard(
        &mut h,
        helios_ui::small_wizard::open_command(),
        helios_ui::small_wizard::open_args(
            settings::ADD_NODE_WIZARD,
            Some(json!({ "enrol": file.to_string_lossy() })),
        ),
    )
    .unwrap();
    assert!(state["sheet"].is_u64(), "{state}");
    assert_eq!(state["count"], 2, "two steps, no summary: {state}");
    assert_eq!(
        h.query_all_by_role(egui::accesskit::Role::Dialog).count(),
        1
    );
    assert!(egui_pop::api::admin::is_open(h.state().handle()));
    h.get_by_label("Next").click();
    settle_reads(&mut h);
    h.get_by_label("Add").click();
    settle_reads(&mut h);
    assert!(world.link.settle(Duration::from_secs(20)), "the add ends");
    assert_eq!(
        h.query_all_by_role(egui::accesskit::Role::Dialog).count(),
        0,
        "the sheet closed"
    );
    until(&mut h, "the node added and listed", |h| {
        h.query_by_label("NAS added").is_some() && h.query_by_label("Online").is_some()
    });
    assert_eq!(world.vault.known_nodes().unwrap().len(), 1);
    until(&mut h, "the file left, offered for deletion", |h| {
        h.query_by_label("Delete the enrolment file").is_some()
    });
    let path = file.to_string_lossy().to_string();
    run(
        &mut h,
        helios_storage_ui::nodes::DELETE_FILE,
        json!({ "path": path }),
    )
    .unwrap();
    assert!(!file.exists(), "the file is deleted");
    assert!(
        run(
            &mut h,
            helios_storage_ui::nodes::DELETE_FILE,
            json!({ "path": world.dir.join("vault.db").to_string_lossy() }),
        )
        .is_err(),
        "no other file is deleted"
    );
    drop(server);
    let _ = std::fs::remove_dir_all(kept);
}

/// A listening node serving TLS on localhost, and a copy of its
/// enrolment file kept outside the temp folder (`dir`, from `name`).
#[cfg(unix)]
struct Nas {
    vault: Arc<Vault<helios_vault::MemoryStore>>,
    _server: helios_node_core::tls::Server,
    file: PathBuf,
    dir: PathBuf,
}

#[cfg(unix)]
impl Nas {
    fn new(name: &str) -> Self {
        use helios_node_core::{enrol, nodes, objects, tls};
        let vault = Arc::new(Vault::new(helios_vault::MemoryStore::default()));
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(Vec::<Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let server = tls::serve(vault.clone(), service, "127.0.0.1:0".parse().unwrap()).unwrap();
        enrol::seed_listen(&vault, server.addr()).unwrap();
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let written = dir.join("on-the-nas.enrol");
        nodes::run(
            &vault,
            enrol::CREATE,
            &json!({ "out": written.to_string_lossy(), "name": "NAS" }),
        )
        .unwrap();
        let file = dir.join("nas.enrol");
        std::fs::copy(&written, &file).unwrap();
        Nas {
            vault,
            _server: server,
            file,
            dir,
        }
    }
}

#[cfg(unix)]
impl Drop for Nas {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
/// Counts the repaints asked from the Storage link's thread.
fn repaints_from_the_link(h: &H<'_>) -> Arc<std::sync::atomic::AtomicUsize> {
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = asked.clone();
    // Every request, called on the thread that made it (the repaint
    // callback is skipped while a repaint is pending already).
    h.ctx.set_repaint_observer(move |_| {
        if std::thread::current().name() == Some("storage-node") {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    asked
}

/// Owner bug: File › Add a node… with an enrolment file showed "Adding
/// NAS…" until the window focus changed, though the node had accepted at
/// once: the link's thread kept the result and asked for no frame. Each
/// result the link's thread hands back now asks for one, so the node
/// shows with no input.
#[cfg(unix)]
#[test]
fn a_node_added_asks_for_the_frame_that_shows_it() {
    let (world, mut h) = World::new("nodes-woken", vec2(1600.0, 900.0));
    let nas = Nas::new("nodes-woken");
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    settle_reads(&mut h);
    let asked = repaints_from_the_link(&h);
    run(
        &mut h,
        helios_storage_ui::nodes::ADD_ENROLLED,
        json!({ "enrol": nas.file.to_string_lossy() }),
    )
    .unwrap();
    // No frame, no input meanwhile: only the link's thread runs.
    assert!(world.link.settle(Duration::from_secs(20)), "the add ends");
    assert!(
        asked.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the link's thread asked for no frame: the node shows only at the next input"
    );
    until(&mut h, "the node added and listed", |h| {
        h.query_by_label("NAS added").is_some() && h.query_by_label("Online").is_some()
    });
}

#[cfg(unix)]
/// The steps of an add as the jobs centre folds them, from the bus.
fn job_steps(bus: &helios_core::Bus) -> Vec<(String, serde_json::Value)> {
    bus.since(0)
        .iter()
        .filter(|e| e.kind.starts_with("helios.job."))
        .map(|e| (e.kind.to_string(), e.payload.clone()))
        .collect()
}

/// An add whose first exchange is slow: the frames stay short, the node
/// shows at once in its step as an icon named by its words, the step
/// fails at its time limit with its reason, and the add is finished with
/// no new enrolment file once the node answers.
#[cfg(unix)]
#[test]
fn a_slow_first_exchange_fails_its_step_then_the_add_is_finished() {
    let slow = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (world, mut h) = World::slow("nodes-slow", vec2(1600.0, 900.0), slow.clone());
    let jobs_bus = Arc::new(helios_core::Bus::new());
    world
        .link
        .set_jobs(helios_core::jobs::Jobs::new(jobs_bus.clone()));
    let nas = Nas::new("nodes-slow");
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    settle_reads(&mut h);
    run(
        &mut h,
        helios_storage_ui::nodes::ADD_ENROLLED,
        json!({ "enrol": nas.file.to_string_lossy() }),
    )
    .unwrap();
    // The node shows at once in its step, and no frame waits on the node.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen_step = false;
    while world.link.busy() {
        let started = Instant::now();
        h.step();
        within(
            "a frame while the node is slow",
            started.elapsed(),
            Duration::from_millis(500),
        );
        seen_step |= h
            .query_by_label_contains("Joining: First exchange")
            .is_some_and(|n| n.accesskit_node().role() == egui::accesskit::Role::Image);
        assert!(Instant::now() < deadline, "the add never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(seen_step, "the node showed in its step, as an icon");
    until(&mut h, "the step's failure and its reason", |h| {
        h.query_by_label_contains("Not linked yet (First exchange)")
            .is_some()
            && h.query_by_label("Finish adding").is_some()
    });
    // The job: its steps, the failure with the step and its reason.
    let events = job_steps(&jobs_bus);
    let started = &events.first().expect("a job").1;
    let titles: Vec<&str> = started["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["title"].as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "Enrolling",
            "Joining the library",
            "First exchange",
            "Linked"
        ]
    );
    let (kind, failed) = events.last().unwrap();
    assert_eq!(kind, "helios.job.failed");
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("First exchange: ") && e.contains("no answer within")),
        "{failed}"
    );
    // Enrolled once: finished with no new enrolment file.
    assert_eq!(world.vault.known_nodes().unwrap().len(), 1);
    let id = world.vault.known_nodes().unwrap()[0].0.clone();
    slow.store(false, std::sync::atomic::Ordering::SeqCst);
    run(
        &mut h,
        helios_storage_ui::nodes::RESUME_ADD,
        json!({ "id": id }),
    )
    .unwrap();
    assert!(world.link.settle(Duration::from_secs(20)), "the add ends");
    until(&mut h, "the node added and online", |h| {
        h.query_by_label("NAS added").is_some() && h.query_by_label("Online").is_some()
    });
    assert_eq!(
        world.vault.known_nodes().unwrap().len(),
        1,
        "no second node"
    );
    assert_eq!(
        job_steps(&jobs_bus).last().map(|(k, _)| k.as_str()),
        Some("helios.job.finished")
    );
    assert!(nas.vault.known_nodes().is_ok());
}

/// Storage › Nodes lists the library's members from its admission roll:
/// each one's name, its state as an icon whose words (its tooltip and
/// accessible name) say who admitted it and when. "Remove from the
/// library" is offered on the other members only, asks first, then
/// writes the signed removal: the member shows as removed.
#[test]
fn the_members_list_shows_who_admitted_each_and_removes_one() {
    use helios_node_core::members;
    let (world, mut h) = World::new("members", vec2(1600.0, 900.0));
    // This computer founds the library and admits the NAS.
    members::record_self(&*world.vault, "Studio PC").unwrap();
    let own =
        helios_node_core::nodes::run(&*world.vault, helios_node_core::nodes::PAIRING, &json!({}))
            .unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string();
    let nas_fp = "ab".repeat(32);
    assert!(members::admit(&*world.vault, "v-nas", &nas_fp).unwrap());
    members::record(&*world.vault, "v-nas", "NAS", &nas_fp, &[], &own).unwrap();
    world.link.refresh();
    world.settle(&mut h);
    run(&mut h, "admin.open", json!({ "path": "storage/nodes" })).unwrap();
    until(&mut h, "both members", |h| {
        h.query_by_label("NAS").is_some() && h.query_by_label("Studio PC").is_some()
    });
    settle_reads(&mut h);
    let admitted = h
        .query_by_label_contains("Admitted by Studio PC on ")
        .expect("the NAS admitted by this computer");
    assert_eq!(
        admitted.accesskit_node().role(),
        egui::accesskit::Role::Image,
        "the member's state is an icon"
    );
    assert!(
        h.query_by_label_contains("This computer · Founded the library")
            .is_some(),
        "this computer founded it"
    );
    // Offered on the NAS only: never on this computer.
    assert_eq!(h.query_all_by_label("Remove from the library").count(), 1);
    h.get_by_label("Remove from the library").click();
    until(&mut h, "the confirmation", |h| {
        h.query_by_label("Remove this computer from the library?")
            .is_some()
    });
    assert!(
        !members::removed(&*world.vault, "v-nas"),
        "nothing is written before the confirmation"
    );
    h.get_by_label("Remove").click();
    until(&mut h, "the removal written", |_| {
        members::removed(&*world.vault, "v-nas")
    });
    world.link.refresh();
    world.settle(&mut h);
    until(&mut h, "the NAS shown removed", |h| {
        h.query_by_label_contains("Removed from the library on ")
            .is_some()
    });
    assert_eq!(h.query_all_by_label("Remove from the library").count(), 0);
    // This computer cannot be removed from here.
    assert!(
        run(
            &mut h,
            helios_storage_ui::nodes::REMOVE_MEMBER,
            json!({ "vault_id": own }),
        )
        .is_err()
    );
}
