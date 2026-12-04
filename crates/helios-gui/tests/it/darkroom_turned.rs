//! A photo turned in the library (`docs/design/library.md`, L9) is shown
//! turned in the darkroom: opened turned, turned again when the library
//! turns it while it is open, back once the turn is undone. The edit is
//! not changed: the turn is the library's. The export side is in
//! `picture_orientation`.
//!
//! The snapshot (`tests/snapshots/darkroom-turned-*.png`) is regenerated
//! by the box's `gui-snapshots` job with `test=darkroom_turned`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use egui::vec2;
use egui_kittest::Harness;
use egui_pop::api::history::{Answer, Request};
use egui_pop::model::commands::Origin as PopOrigin;
use helios_core::{Bus, ContentHash, Engine, Image};
use helios_gui::library_history::LIBRARY;
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_vault::rotation::{ROTATION, Turn, quarter_turns};
use helios_vault::{ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;
use serde_json::json;

const W: u32 = 96;
const H: u32 = 64;
const VIEWPORT: &str = "helios.viewport";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-darkroom-turned-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// A landscape picture, `W x H`, untagged: dark grey, its top rows
/// bright, so a turn shows where they went.
fn picture(dir: &Path) -> PathBuf {
    use image::ImageEncoder as _;
    let img = image::RgbImage::from_fn(W, H, |x, y| {
        if y < H / 4 {
            image::Rgb([240, 230, 200])
        } else {
            image::Rgb([40, 40 + (x / 2) as u8, 60])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
        .write_image(img.as_raw(), W, H, image::ExtendedColorType::Rgb8)
        .unwrap();
    let path = dir.join("landscape.jpg");
    std::fs::write(&path, out).unwrap();
    path
}

/// A vault of two photos of one landscape picture, upright.
fn vault_file(dir: &Path, file: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in 1..=2u8 {
        store
            .add_to_library(&helios_vault::Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store
            .put_location(&id(n), &Location::seen(file.to_path_buf(), 10, 1, 1))
            .unwrap();
    }
    path
}

/// A desktop over the vault, its library's history undoing through it.
struct Desktop {
    h: Harness<'static, Shell>,
    persist: Persist<SqliteStore>,
    file: PathBuf,
    at: f64,
}

fn desktop(root: &Path) -> Desktop {
    let file = picture(root);
    let path = vault_file(root, &file);
    let shell = Shell::new(helios_panels(), None);
    let persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let mut shell = shell;
    persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.step();
    let vault = persist.vault().clone();
    h.state()
        .library_history()
        .set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    let mut d = Desktop {
        h,
        persist,
        file,
        at: 0.0,
    };
    d.settle();
    d
}

impl Desktop {
    /// A few frames, the host's turn between them (as the desktop's loop).
    fn settle(&mut self) {
        for _ in 0..3 {
            self.at += 1.0;
            self.h.step();
            self.persist.frame_settled(self.h.state_mut(), self.at);
        }
        self.h.step();
    }

    /// Opens photo `n` in the darkroom, as the window does: its file
    /// through the "Develop" template's network.
    fn open(&mut self, n: u8) {
        let bundle = templates::find("helios.develop-preview").unwrap();
        let (graph, node) = templates::open_file(&self.file, &bundle).unwrap();
        self.persist
            .open_image(self.h.state_mut(), id(n), graph, node, "output")
            .unwrap();
        self.settle();
    }

    fn rotate(&mut self, command: &str, n: u8) {
        self.h
            .state_mut()
            .run(command, json!({ "images": [id(n).hex()] }), Origin::User)
            .unwrap();
        self.settle();
    }

    fn turns(&self, n: u8) -> u8 {
        let rows = self
            .persist
            .vault()
            .fields_of(&[id(n)], &[ROTATION])
            .unwrap();
        quarter_turns(rows[0].get(ROTATION))
    }

    fn undo(&mut self) {
        let undone = self
            .h
            .state()
            .library_history()
            .undo(&Request::new(LIBRARY), &PopOrigin::User);
        assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
        self.settle();
    }

    fn redo(&mut self) {
        let redone = self
            .h
            .state()
            .library_history()
            .redo(&Request::new(LIBRARY), &PopOrigin::User);
        assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
        self.settle();
    }

    /// The darkroom's image, rendered whole.
    fn shown(&self) -> Image {
        let shown = self.h.state().viewport().shown().expect("an image shown");
        Engine::new(Arc::new(Bus::new()))
            .render(&shown.graph, shown.node, &shown.port, shown.extent)
            .unwrap()
    }

    /// The darkroom's image's size.
    fn size(&self) -> (u32, u32) {
        let r = self.shown().region();
        (r.width, r.height)
    }
}

/// Brightness of the pixel at (x, y) from the image's top-left corner.
fn bright(image: &Image, x: i64, y: i64) -> f32 {
    let r = image.region();
    image.pixel(r.x + x, r.y + y)[0]
}

#[test]
fn a_photo_turned_in_the_library_is_turned_in_the_darkroom() {
    let root = temp("live");
    let mut d = desktop(&root);
    d.open(1);
    assert_eq!(d.size(), (W, H), "upright as stored");
    let upright = d.shown();
    assert!(bright(&upright, 40, 2) > bright(&upright, 40, i64::from(H) - 2));

    // Turned right while open: portrait, the bright top rows now the
    // right-hand columns.
    d.rotate("library.rotateRight", 1);
    assert_eq!(d.turns(1), 1);
    assert_eq!(d.size(), (H, W), "turned right");
    let turned = d.shown();
    let (w, h) = (i64::from(H), i64::from(W));
    assert!(
        bright(&turned, w - 2, h / 2) > 2.0 * bright(&turned, 2, h / 2),
        "the top rows are on the right"
    );
    // The edit is not changed: the turn is the library's.
    let flip =
        d.h.state()
            .viewport()
            .graph()
            .unwrap()
            .find("flip")
            .unwrap();
    let params = d.h.state().viewport().graph().unwrap().params(flip);
    assert_eq!(
        params.unwrap().unwrap().get("orientation"),
        Some(&helios_core::Value::Int(-1))
    );

    // The turn undone and redone: the darkroom follows.
    d.undo();
    assert_eq!((d.turns(1), d.size()), (0, (W, H)), "undone");
    d.redo();
    assert_eq!((d.turns(1), d.size()), (1, (H, W)), "redone");
    drop(d);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_photo_turned_before_it_opens_opens_turned() {
    let root = temp("opened");
    let mut d = desktop(&root);
    d.persist
        .vault()
        .rotate(&[id(2)], Turn::Left, "test", 1)
        .unwrap();
    d.settle();
    d.open(2);
    assert_eq!(d.size(), (H, W), "turned left");
    let turned = d.shown();
    // Turned left: the bright top rows are the left-hand columns.
    assert!(bright(&turned, 2, i64::from(W) / 2) > 2.0 * bright(&turned, i64::from(H) - 2, 48));
    // Another photo of the same file, unturned, opens upright.
    d.open(1);
    assert_eq!(d.size(), (W, H));
    drop(d);
    let _ = std::fs::remove_dir_all(&root);
}

/// The darkroom showing a landscape photo turned right in the library:
/// portrait, its bright top on the right.
#[test]
fn darkroom_turned_snapshot() {
    use crate::shot::Shots as _;
    let root = temp("snapshot");
    let mut d = desktop(&root);
    d.h.state_mut()
        .run(&format!("{VIEWPORT}.focus"), json!(null), Origin::User)
        .unwrap();
    d.open(1);
    d.rotate("library.rotateRight", 1);
    for _ in 0..40 {
        d.h.step();
        let stats = d.h.state().viewport_stats();
        assert!(
            stats.wait_idle(Duration::from_mins(1)),
            "the render thread never answered: {stats:?}"
        );
        d.h.step();
        if helios_gui::engine_source::Stats::get(&stats.tiles) > 0 {
            break;
        }
    }
    let rect = d.h.state().target_rect(VIEWPORT).unwrap();
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(d.h.try_shot_of("darkroom-turned-pop-dark-1x", rect));
    drop(results);
    drop(d);
    let _ = std::fs::remove_dir_all(&root);
}
