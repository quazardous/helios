//! A photo held only on another node, in the grid (an owner report,
//! 2026-12-03: a NAS photo showed the "JPG" placeholder with no reason
//! anywhere): with nothing fetching its thumbnail, its cell says it
//! awaits its node, by a registry symbol named by its plain reason.
//! Compare's panes ask the photo-access layer for the original
//! (`compare_originals.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use helios_gui::library::Entry;
use helios_gui::thumbnails::Loader;
use helios_gui::{Shell, headless, helios_panels};
use helios_thumbs::ThumbCache;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-node-pictures-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const ID: &str = "01c2346e790f1f6e79cfb9d63dcb89e0af57eee7958df0300f20368d53b726e7";

/// A library holding one photo, `P1140304.JPG`, seen only on the node
/// `cloudy`, in the grid; its thumbnails read by a pool over an empty
/// cache.
fn library(dir: &Path) -> (Harness<'static, Shell>, Loader) {
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let remote =
        PathBuf::from("helios-node:26c3ae0db812c2e1d416d0a1abff8264/uuid:55b9/photo/P1140304.JPG");
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: ID.into(),
        name: "P1140304.JPG".into(),
        ..Entry::default()
    }]);
    let files = vec![(ID.to_string(), remote)];
    shell.set_image_files(files.iter().cloned());
    shell.library_mut().select_ids(&[ID.to_string()]);
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache),
        helios_gui::thumbnails::Files::new(&files),
    );
    let h = headless::harness(shell, vec2(1280.0, 800.0));
    (h, loader)
}

/// Frames until `done`, at most 30 s.
fn until(
    h: &mut Harness<'static, Shell>,
    what: &str,
    done: &dyn Fn(&Harness<'static, Shell>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        if done(h) {
            return;
        }
        assert!(Instant::now() < deadline, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// With nothing fetching, the grid's cell of a node photo says it awaits
/// its node's thumbnail.
#[test]
fn a_node_photo_in_the_grid_says_it_awaits_its_node() {
    let dir = scratch("grid-awaiting");
    let (mut h, loader) = library(&dir);
    until(&mut h, "the awaiting reason", &|h| {
        matches!(
            h.state().library().no_picture(ID),
            Some(helios_node_core::photo_access::Reason::Awaiting { .. })
        )
    });
    assert!(h.state().library().has_placeholder(ID));
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}
