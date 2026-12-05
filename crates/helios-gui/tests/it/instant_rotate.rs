//! Rotate shows at once: the pictures the Library holds turn in place on
//! the frame of the press, before the vault writes the turn, and nothing
//! is asked again of the node holding the photo (a slow node never
//! answers here). A refused write turns them back; undo and redo turn
//! them as fast; a local photo turns the same way.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_pop::api::history::{Answer, Request};
use egui_pop::model::commands::Origin as PopOrigin;
use helios_core::{Bus, ContentHash};
use helios_gui::library_history::LIBRARY;
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_vault::rotation::{ROTATION, quarter_turns};
use helios_vault::{Image, ImageId, Location, Store};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-instant-rotate-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// A vault of three photos, upright.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in 1..=3u8 {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store
            .put_location(&id(n), &Location::seen(location(dir, n), 10, 1, 1))
            .unwrap();
    }
    path
}

/// Photo `n`'s file: the first on another node, the others here.
fn location(dir: &Path, n: u8) -> PathBuf {
    if n == 1 {
        PathBuf::from(format!("{}nas/photos/{n}.jpg", helios_vault::REMOTE))
    } else {
        dir.join(format!("{n}.jpg"))
    }
}

/// A desktop in the Library over the vault, its history undoing
/// through the vault; the thumbnails asked counted, never answered (a
/// node that does not answer).
struct Desktop {
    h: Harness<'static, Shell>,
    persist: Persist<SqliteStore>,
    asked: Rc<RefCell<Vec<String>>>,
    vault: PathBuf,
    at: f64,
}

fn desktop(root: &Path) -> Desktop {
    let path = vault_file(root);
    let config = root.join("config");
    let probe = Shell::new(helios_panels(), None);
    let catalogue = templates::catalogue(&probe.template_panels(), probe.specs());
    let created = templates::create_workspace(
        &templates::find("helios.import-cull-dedupe").unwrap(),
        &catalogue,
        &root.join("work"),
        &config,
    )
    .unwrap();
    let mut shell = Shell::builder(helios_panels(), Some(config.join("ui")))
        .workspace(&created.workspace)
        .build();
    shell.load_layout().unwrap();
    shell.open_workspace(&config, &created.workspace).unwrap();
    let persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    persist.fill_library(&mut shell).unwrap();
    // Where each photo's file is, as the host tells it.
    shell
        .library_mut()
        .set_files((1..=3u8).map(|n| (id(n).hex(), location(root, n))));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let on_view = asked.clone();
    shell
        .library_mut()
        .set_on_view(move |ids: &[String]| on_view.borrow_mut().extend(ids.iter().cloned()));
    let on_large = asked.clone();
    shell
        .library_mut()
        .set_on_large(move |id: &str| on_large.borrow_mut().push(format!("large {id}")));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    h.state_mut()
        .run("view.library", Value::Null, Origin::User)
        .unwrap();
    h.settle();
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
        asked,
        vault: path,
        at: 0.0,
    };
    d.settle();
    // Each photo's thumbnail, 4 by 2 pixels, and the node's large one.
    let sink = d.h.state().library().thumbnails();
    for n in 1..=3u8 {
        assert!(sink.send_srgb(id(n).hex(), rgb(4, 2)));
    }
    assert!(sink.send_large(id(1).hex(), rgb(8, 4)));
    d.settle();
    d.asked.borrow_mut().clear();
    d
}

/// A picture `w` by `h`.
fn rgb(w: u32, h: u32) -> helios_thumbs::Rgb8 {
    helios_thumbs::Rgb8 {
        width: w,
        height: h,
        pixels: (0..w * h * 3).map(|i| (i % 251) as u8).collect(),
    }
}

impl Desktop {
    /// A few frames, the host's turn between them (as the desktop's loop).
    fn settle(&mut self) {
        for _ in 0..3 {
            self.at += 1.0;
            self.h.run();
            self.persist.frame_settled(self.h.state_mut(), self.at);
        }
        self.h.run();
    }

    /// The user's turn of photos `ns`, and the next frame: the host has
    /// not written it yet.
    fn rotate(&mut self, command: &str, ns: &[u8]) {
        let images: Vec<String> = ns.iter().map(|n| id(*n).hex()).collect();
        self.h
            .state_mut()
            .run(command, json!({ "images": images }), Origin::User)
            .unwrap();
        self.h.step();
    }

    /// The quarter turns the vault keeps for photo `n`.
    fn stored(&self, n: u8) -> u8 {
        let rows = self
            .persist
            .vault()
            .fields_of(&[id(n)], &[ROTATION])
            .unwrap();
        quarter_turns(rows[0].get(ROTATION))
    }

    /// The size of the thumbnail photo `n`'s cell draws.
    fn thumb(&self, n: u8) -> Option<[usize; 2]> {
        self.h.state().library().thumb_size(&id(n).hex())
    }

    fn texture(&self, n: u8) -> Option<egui::TextureId> {
        self.h.state().library().thumb_texture(&id(n).hex())
    }

    fn history(&mut self, undo: bool) {
        let origin = PopOrigin::User;
        let history = self.h.state().library_history();
        let answer = if undo {
            history.undo(&Request::new(LIBRARY), &origin)
        } else {
            history.redo(&Request::new(LIBRARY), &origin)
        };
        assert!(matches!(answer, Answer::Done(Ok(_))), "{answer:?}");
        self.settle();
    }

    fn nothing_asked(&self) {
        assert!(
            self.asked.borrow().is_empty(),
            "asked again: {:?}",
            self.asked.borrow()
        );
    }
}

#[test]
fn a_node_photo_turns_on_the_next_frame_with_nothing_fetched_and_undo_turns_it_back() {
    let root = temp("node");
    let mut d = desktop(&root);
    assert!(
        d.h.state().library().on_node(&id(1).hex()).is_some(),
        "a node's photo"
    );
    assert_eq!(d.thumb(1), Some([4, 2]));
    let texture = d.texture(1);

    d.rotate("library.rotateRight", &[1]);
    assert_eq!(d.thumb(1), Some([2, 4]), "turned on the next frame");
    assert_eq!(d.texture(1), texture, "in the same texture");
    assert_eq!(
        d.h.state().library().large_thumbnail(&id(1).hex()),
        Some([4, 8])
    );
    assert_eq!(d.stored(1), 0, "not written yet");
    d.settle();
    assert_eq!(d.stored(1), 1, "written in the background");
    assert_eq!(d.thumb(1), Some([2, 4]));
    d.nothing_asked();

    d.history(true);
    assert_eq!(d.stored(1), 0);
    assert_eq!(d.thumb(1), Some([4, 2]), "undo turns it back");
    d.history(false);
    assert_eq!(d.stored(1), 1);
    assert_eq!(d.thumb(1), Some([2, 4]), "redo turns it again");
    assert_eq!(d.texture(1), texture);
    d.nothing_asked();
}

#[test]
fn two_quick_turns_never_show_the_first_again_and_a_local_photo_turns_the_same() {
    let root = temp("quick");
    let mut d = desktop(&root);
    d.rotate("library.rotateLeft", &[2]);
    assert_eq!(d.thumb(2), Some([2, 4]));
    d.rotate("library.rotateLeft", &[2]);
    assert_eq!(d.thumb(2), Some([4, 2]));
    // Each frame the host writes: the photo never shows a quarter turn.
    for _ in 0..6 {
        d.at += 1.0;
        d.h.run();
        d.persist.frame_settled(d.h.state_mut(), d.at);
        assert_eq!(
            d.h.state()
                .library()
                .entry(&id(2).hex())
                .map(|e| e.rotation),
            Some(2)
        );
    }
    d.settle();
    assert_eq!(d.stored(2), 2);
    assert_eq!(d.thumb(2), Some([4, 2]));
    d.nothing_asked();
}

#[test]
fn a_refused_write_turns_the_photos_back() {
    let root = temp("refused");
    let mut d = desktop(&root);
    // Photo 3 goes from the vault behind the window's back: the turn of
    // 2 and 3 fails whole.
    let mut other = SqliteStore::open(&d.vault).unwrap();
    assert!(other.remove_location(&root.join("3.jpg")).unwrap());
    assert!(other.remove_image(&id(3)).unwrap());
    drop(other);

    d.rotate("library.rotateRight", &[2, 3]);
    assert_eq!(d.thumb(2), Some([2, 4]), "shown at once");
    d.settle();
    d.settle();
    assert_eq!(d.stored(2), 0, "refused");
    assert_eq!(
        d.h.state()
            .library()
            .entry(&id(2).hex())
            .map(|e| e.rotation),
        Some(0)
    );
    assert_eq!(d.thumb(2), Some([4, 2]), "turned back");
    d.nothing_asked();
}
