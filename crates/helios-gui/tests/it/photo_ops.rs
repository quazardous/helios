//! The photo operations on the bus and on the photos: the registry lists
//! Rotate with what it declares; a turn written slowly (held here) shows
//! its "writing" symbol on the photo's cell only past its delay, and not
//! once written; a refused turn shows the failed symbol with the node's
//! reason in its tooltip. Each step is said on the bus.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use helios_core::{Bus, ContentHash};
use helios_gui::persist::{Held, Persist};
use helios_gui::photo_ops::{self, Class, Cost, Needs, Preview, RunsOn, Undo};
use helios_gui::{Shell, helios_panels};
use helios_node_core::library::ROTATE;
use helios_vault::rotation::Turn;
use helios_vault::{Image, ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-photo-ops-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

fn hex(n: u8) -> String {
    id(n).hex()
}

/// A vault of three photos, each with its file here.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in 1..=3u8 {
        let file = dir.join(format!("{n}.jpg"));
        std::fs::write(&file, [n; 10]).unwrap();
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store
            .put_location(&id(n), &Location::seen(file, 10, 1, 1))
            .unwrap();
    }
    path
}

/// The library over a vault of three photos, the node's turns held until
/// the test opens them.
struct Desk {
    shell: Shell,
    persist: Persist<SqliteStore>,
    bus: Arc<Bus>,
    held: Held,
    at: f64,
}

impl Desk {
    fn new(dir: &Path) -> Self {
        let path = vault_file(dir);
        let mut shell = Shell::new(helios_panels(), None);
        let bus = Arc::new(Bus::new());
        let mut persist = Persist::new(
            SqliteStore::open(&path).unwrap(),
            bus.clone(),
            crate::hooks(),
        );
        persist.fill_library(&mut shell).unwrap();
        let held = persist.hold_calls(ROTATE);
        Self {
            shell,
            persist,
            bus,
            held,
            at: 0.0,
        }
    }

    /// Host frames until `done`, a few seconds at most.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < deadline, "never: {what}");
            self.frames(1);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.at += 0.1;
            self.persist.frame(&mut self.shell, self.at);
        }
    }

    fn rotate(&mut self, ns: &[u8]) {
        let images = ns.iter().map(|n| hex(*n)).collect();
        self.shell
            .library_mut()
            .rotate(Some(images), Turn::Right)
            .unwrap();
    }

    /// Photo `n`'s operation symbol on its cell: its icon and its words.
    fn symbol(&self, n: u8) -> Option<(String, String)> {
        let ops = ["phosphor:floppy-disk", "phosphor:x-circle"];
        self.shell
            .library()
            .badge_marks_of(&egui::Context::default(), &hex(n))
            .into_iter()
            .find_map(|(icon, said)| {
                icon.filter(|i| ops.contains(&i.as_str()))
                    .map(|i| (i, said))
            })
    }

    /// The operation facts said on the bus, in order: kind and payload.
    fn facts(&self) -> Vec<(&'static str, serde_json::Value)> {
        self.bus
            .since(0)
            .into_iter()
            .filter(|e| e.kind.starts_with("helios.photo.op."))
            .map(|e| (e.kind, e.payload.clone()))
            .collect()
    }

    /// The held turns let go, and every write answered.
    fn finish(&mut self) {
        self.held.open();
        self.at += 1.0;
        self.persist.frame_settled(&mut self.shell, self.at);
    }
}

#[test]
fn the_registry_lists_rotate_with_its_capabilities() {
    let dir = temp("registry");
    let mut d = Desk::new(&dir);
    d.frames(1);
    let ops = photo_ops::list(&*d.shell.app().handle().bus());
    let rotate = ops
        .iter()
        .find(|o| o.id == photo_ops::ROTATE)
        .expect("Rotate declared");
    assert_eq!(
        (
            rotate.class,
            rotate.needs,
            rotate.preview,
            rotate.runs_on,
            rotate.cost,
            rotate.undo
        ),
        (
            Class::Metadata,
            Needs::Catalogue,
            Preview::Texture,
            RunsOn::Library,
            Cost::Instant,
            Undo::LibraryStep
        )
    );
    for op in [
        photo_ops::MARKS,
        photo_ops::SAVE_METADATA,
        photo_ops::EXPORT,
    ] {
        assert!(ops.iter().any(|o| o.id == op), "{op} declared");
    }
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_slow_write_shows_its_symbol_past_the_delay_and_clears_it_once_written() {
    let dir = temp("slow");
    let mut d = Desk::new(&dir);
    let asked = Instant::now();
    d.rotate(&[2]);
    d.until("the turn running", |d| {
        d.held.started().iter().any(|m| m == ROTATE)
    });
    d.frames(2);
    if asked.elapsed() < photo_ops::SHOW_AFTER {
        assert_eq!(d.symbol(2), None, "nothing before the delay");
    }
    std::thread::sleep(photo_ops::SHOW_AFTER);
    d.frames(1);
    let (icon, said) = d.symbol(2).expect("the writing symbol past the delay");
    assert_eq!(icon, "phosphor:floppy-disk");
    assert_eq!(said, "Rotate: writing the catalogue…");
    assert_eq!(d.symbol(1), None, "only on the photo turned");

    d.finish();
    assert_eq!(d.symbol(2), None, "gone once written");
    let facts = d.facts();
    let kinds: Vec<_> = facts.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, [photo_ops::STARTED, photo_ops::DONE]);
    assert_eq!(facts[0].1["op"], photo_ops::ROTATE);
    assert_eq!(facts[0].1["photos"], serde_json::json!([hex(2)]));
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_write_shows_the_failed_symbol_with_its_reason() {
    let dir = temp("failed");
    let mut d = Desk::new(&dir);
    // Photo 3 goes from the vault behind the library's back: the turn of
    // 2 and 3 fails whole.
    let mut other = SqliteStore::open(&dir.join("vault.db")).unwrap();
    assert!(other.remove_location(&dir.join("3.jpg")).unwrap());
    assert!(other.remove_image(&id(3)).unwrap());
    drop(other);

    d.rotate(&[2, 3]);
    d.finish();
    let (icon, said) = d.symbol(2).expect("the failed symbol");
    assert_eq!(icon, "phosphor:x-circle");
    let facts = d.facts();
    let (kind, failed) = facts.last().expect("facts said");
    assert_eq!(*kind, photo_ops::FAILED);
    let reason = failed["reason"].as_str().expect("a reason");
    assert!(!reason.is_empty());
    assert_eq!(said, format!("Rotate failed: {reason}"));
    // Another operation asked on it: the failure goes.
    d.held.open();
    d.rotate(&[2]);
    d.frames(1);
    assert!(
        d.symbol(2).is_none_or(|(i, _)| i != "phosphor:x-circle"),
        "the failure gone once another turn is asked"
    );
    d.persist.frame_settled(&mut d.shell, d.at + 1.0);
    assert_eq!(d.symbol(2), None);
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}
