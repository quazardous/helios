//! The library's writes in two lanes: a turn or a mark asked while a slow
//! write runs (sidecars written, held here until the test lets it go) is
//! written before that slow write ends; two writes to the same photo keep
//! the order they were asked in; a refused turn still turns the photos
//! back while the slow write runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use helios_core::{Bus, ContentHash};
use helios_gui::persist::{Held, Persist};
use helios_gui::{Shell, helios_panels};
use helios_node_core::library::{ROTATE, SIDECARS_WRITE};
use helios_vault::fields::RATING;
use helios_vault::rotation::{ROTATION, Turn, quarter_turns};
use helios_vault::{Image, ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("helios-write-lanes-{name}-{}", std::process::id()));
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

/// The library over a vault of three photos, the node's sidecar writes
/// held until the test opens them.
struct Desk {
    shell: Shell,
    persist: Persist<SqliteStore>,
    held: Held,
    at: f64,
}

impl Desk {
    fn new(dir: &Path) -> Self {
        let path = vault_file(dir);
        let mut shell = Shell::new(helios_panels(), None);
        let mut persist = Persist::new(
            SqliteStore::open(&path).unwrap(),
            Arc::new(Bus::new()),
            crate::hooks(),
        );
        persist.fill_library(&mut shell).unwrap();
        let held = persist.hold_calls(SIDECARS_WRITE);
        Self {
            shell,
            persist,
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

    /// Sidecars asked for photo `n`, and the node running them (held).
    fn save_metadata(&mut self, n: u8) {
        self.shell
            .library_mut()
            .save_metadata(Some(vec![hex(n)]))
            .unwrap();
        self.until("the sidecars' write running", |d| {
            d.held.started().iter().any(|m| m == SIDECARS_WRITE)
        });
    }

    fn rotate(&mut self, ns: &[u8]) {
        let images = ns.iter().map(|n| hex(*n)).collect();
        self.shell
            .library_mut()
            .rotate(Some(images), Turn::Right)
            .unwrap();
    }

    /// Photo `n` rated `stars` by the user.
    fn rate(&mut self, n: u8, stars: i64) {
        let at = self
            .shell
            .library()
            .entries
            .iter()
            .position(|e| e.id == hex(n))
            .unwrap();
        self.shell.library_mut().select(at);
        self.shell.library_mut().rate(stars).unwrap();
    }

    fn stored_turns(&self, n: u8) -> u8 {
        let rows = self
            .persist
            .vault()
            .fields_of(&[id(n)], &[ROTATION])
            .unwrap();
        quarter_turns(rows[0].get(ROTATION))
    }

    fn stored_stars(&self, n: u8) -> Option<i64> {
        let rows = self.persist.vault().fields_of(&[id(n)], &[RATING]).unwrap();
        rows[0].get(RATING).and_then(serde_json::Value::as_i64)
    }

    fn shown_turns(&self, n: u8) -> Option<u8> {
        self.shell.library().entry(&hex(n)).map(|e| e.rotation)
    }

    /// The methods the node started, in order, without the reads.
    fn writes_started(&self) -> Vec<String> {
        self.held
            .started()
            .into_iter()
            .filter(|m| m == SIDECARS_WRITE || m == ROTATE)
            .collect()
    }

    /// The sidecars' write let go, and every write answered.
    fn finish(&mut self) {
        self.held.open();
        self.at += 1.0;
        self.persist.frame_settled(&mut self.shell, self.at);
    }
}

#[test]
fn a_turn_and_a_mark_are_written_while_a_slow_write_runs() {
    let dir = temp("pass");
    let mut d = Desk::new(&dir);
    d.save_metadata(1);

    d.rotate(&[2]);
    d.rate(3, 4);
    d.until("the turn and the mark written", |d| {
        d.stored_turns(2) == 1 && d.stored_stars(3) == Some(4)
    });
    assert!(d.persist.busy(), "the sidecars' write still runs");
    assert_eq!(d.writes_started(), [SIDECARS_WRITE, ROTATE]);
    assert_eq!(d.shown_turns(2), Some(1));
    assert_eq!(d.shell.library().entry(&hex(3)).map(|e| e.rating), Some(4));

    d.finish();
    assert!(!d.persist.busy());
    assert_eq!((d.stored_turns(2), d.stored_stars(3)), (1, Some(4)));
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writes_to_the_same_photo_keep_their_order() {
    let dir = temp("order");
    let mut d = Desk::new(&dir);
    d.save_metadata(1);

    // Photo 1's turn waits for its sidecars; photo 2's goes by.
    d.rotate(&[1]);
    d.rotate(&[2]);
    d.until("photo 2 turned", |d| d.stored_turns(2) == 1);
    d.frames(20);
    assert_eq!(d.stored_turns(1), 0, "waits behind the sidecars");
    assert_eq!(d.shown_turns(1), Some(1), "shown turned meanwhile");
    // A second turn of photo 1 stays behind the first.
    d.rotate(&[1]);
    d.frames(5);
    assert_eq!(d.shown_turns(1), Some(2));

    d.finish();
    assert_eq!(d.stored_turns(1), 2);
    assert_eq!(d.shown_turns(1), Some(2));
    assert_eq!(
        d.writes_started(),
        [SIDECARS_WRITE, ROTATE, ROTATE, ROTATE],
        "photo 2's turn first, then photo 1's two, after the sidecars began"
    );
    // Undo still takes back the newest ask first: the steps in the order
    // asked, not the order their writes ended.
    let at: Vec<f64> = d
        .shell
        .library_history()
        .line()
        .undo
        .iter()
        .map(|s| s.at)
        .collect();
    assert_eq!(at.len(), 3, "one step a turn");
    assert!(at.is_sorted(), "{at:?}");
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_turn_turns_back_while_a_slow_write_runs() {
    let dir = temp("refused");
    let mut d = Desk::new(&dir);
    // Photo 3 goes from the vault behind the library's back: the turn of
    // 2 and 3 fails whole.
    let mut other = SqliteStore::open(&dir.join("vault.db")).unwrap();
    assert!(other.remove_location(&dir.join("3.jpg")).unwrap());
    assert!(other.remove_image(&id(3)).unwrap());
    drop(other);
    d.save_metadata(1);

    d.rotate(&[2, 3]);
    assert_eq!(d.shown_turns(2), Some(1), "shown at once");
    d.until("photo 2 turned back", |d| {
        d.writes_started().contains(&ROTATE.to_string()) && d.shown_turns(2) == Some(0)
    });
    assert!(d.persist.busy(), "the sidecars' write still runs");
    assert_eq!(d.stored_turns(2), 0, "refused");

    d.finish();
    assert_eq!(d.shown_turns(2), Some(0));
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}
