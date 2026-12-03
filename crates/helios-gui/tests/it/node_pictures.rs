//! A photo held only on another node, shown in Compare (an owner report,
//! 2026-12-03: a NAS photo showed the "JPG" placeholder in Compare, with
//! no reason anywhere, its node online). Its picture is fetched through
//! its node and shown; while it comes, and whenever it cannot come, the
//! pane says why: a registry symbol named by its plain reason (accessible
//! name and tooltip), and the grid's cell carries the same badge.
//!
//! The node behind the fetch is a source of the test's own, standing
//! behind `remote_original::OriginalSource`, the seam the desktop fills
//! with its node's client (`library.original.fetch`), as `remote_open`
//! does for the darkroom: the node's side (the object link, the cache) is
//! `helios-node-core`'s `tests/shared.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use helios_gui::library::Entry;
use helios_gui::no_picture::NoPicture;
use helios_gui::remote_original::OriginalSource;
use helios_gui::remote_picture::Pictures;
use helios_gui::{Shell, headless, helios_panels};
use helios_thumbs::{Loader, ThumbCache};
use helios_vault::ImageId;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-node-pictures-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A JPEG of a plain picture.
fn jpeg(path: &Path) {
    image::RgbImage::from_fn(640, 480, |x, y| {
        image::Rgb([(x / 3) as u8, (y / 2) as u8, 120])
    })
    .save_with_format(path, image::ImageFormat::Jpeg)
    .unwrap();
}

/// The node `cloudy`: gives the original at `file`, or is offline; its
/// thumbnails are `file` too.
struct Cloudy {
    file: Option<PathBuf>,
}

impl OriginalSource for Cloudy {
    fn node(&self, _: &ImageId) -> Option<String> {
        Some("cloudy".into())
    }

    fn original(&self, _: &ImageId, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, String> {
        progress(1, 2);
        self.file
            .clone()
            .ok_or_else(|| "on cloudy, offline".to_string())
    }

    fn thumbnails(&self, photos: &[String]) -> Vec<(String, Result<PathBuf, String>)> {
        photos
            .iter()
            .map(|p| {
                let got = self
                    .file
                    .clone()
                    .ok_or_else(|| "on cloudy, offline".to_string());
                (p.clone(), got)
            })
            .collect()
    }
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
    let loader = helios_gui::thumbnails::start(&shell, Some(cache), &files);
    let h = headless::harness(shell, vec2(1280.0, 800.0));
    (h, loader)
}

/// [`library`], its photo compared alone.
fn compare(dir: &Path) -> (Harness<'static, Shell>, Loader) {
    let (mut h, loader) = library(dir);
    h.state_mut()
        .run(
            "helios.compare.focus",
            serde_json::Value::Null,
            helios_shell::commands::Origin::User,
        )
        .expect("the Compare panel");
    (h, loader)
}

/// Frames (the pictures followed at each, when given) until `done`, at
/// most 30 s.
fn until(
    h: &mut Harness<'static, Shell>,
    mut pictures: Option<&mut Pictures>,
    loader: &Loader,
    what: &str,
    done: &dyn Fn(&Harness<'static, Shell>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(p) = pictures.as_deref_mut() {
            p.follow(&mut h.state().library_mut(), Some(loader));
        }
        h.step();
        if done(h) {
            return;
        }
        assert!(Instant::now() < deadline, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Nothing here fetches it (no node client): the pane does not show a
/// bare placeholder, it says why, and the log says it once.
#[test]
fn a_node_photo_with_no_fetcher_says_why_it_shows_no_picture() {
    let dir = scratch("none");
    let (mut h, loader) = compare(&dir);
    let reason = "On another node: nothing here fetches its picture";
    until(&mut h, None, &loader, "the reason", &|h| {
        h.query_by_label(reason).is_some()
    });
    assert_eq!(
        h.state().library().no_picture(ID),
        Some(&NoPicture::NotHere)
    );
    assert!(h.state().library().large_thumbnail(ID).is_none());
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Its node gives the original: the picture is shown, the reason gone.
#[test]
fn a_node_photo_in_compare_is_fetched_and_shown() {
    let dir = scratch("fetched");
    let original = dir.join("fetched.jpg");
    jpeg(&original);
    let (mut h, loader) = compare(&dir);
    h.state().library_mut().set_fetches_pictures(true);
    let mut pictures = Pictures::new(Arc::new(Cloudy {
        file: Some(original),
    }));
    until(
        &mut h,
        Some(&mut pictures),
        &loader,
        "the fetched picture",
        &|h| h.state().library().large_thumbnail(ID).is_some(),
    );
    let library = h.state().library();
    assert_eq!(library.no_picture(ID), None, "no reason left once shown");
    let [w, ht] = library.large_thumbnail(ID).unwrap();
    assert_eq!(
        (w, ht),
        (640, 480),
        "the original's pixels, not a placeholder"
    );
    drop(library);
    h.step();
    assert!(h.query_by_label_contains("Fetching").is_none());
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Its node offline: the pane and the grid's cell say so, by name.
#[test]
fn a_node_photo_on_an_offline_node_says_so_in_compare() {
    let dir = scratch("offline");
    let (mut h, loader) = compare(&dir);
    h.state().library_mut().set_fetches_pictures(true);
    let mut pictures = Pictures::new(Arc::new(Cloudy { file: None }));
    until(
        &mut h,
        Some(&mut pictures),
        &loader,
        "the offline reason",
        &|h| h.query_by_label("On cloudy, offline").is_some(),
    );
    assert_eq!(
        h.state().library().no_picture(ID),
        Some(&NoPicture::Offline {
            node: "cloudy".into()
        })
    );
    let badges = h.state().library().badge_marks_of(&h.ctx, ID);
    assert!(
        badges.iter().any(|(icon, said)| icon.as_deref()
            == Some(helios_gui::remote_original::OFFLINE_ICON)
            && said == "On cloudy, offline"),
        "the grid's cell says it too: {badges:?}"
    );
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The grid's cell of a node photo: its thumbnail is fetched from its
/// node and shown, not the "JPG" placeholder.
#[test]
fn a_node_photo_in_the_grid_gets_its_thumbnail_from_its_node() {
    let dir = scratch("grid");
    let thumb = dir.join("nodes-thumb.jpg");
    jpeg(&thumb);
    let (mut h, loader) = library(&dir);
    h.state().library_mut().set_fetches_pictures(true);
    let mut pictures = Pictures::new(Arc::new(Cloudy { file: Some(thumb) }));
    until(
        &mut h,
        Some(&mut pictures),
        &loader,
        "the node's thumbnail",
        &|h| {
            let library = h.state().library();
            library.has_thumbnail(ID) && !library.has_placeholder(ID)
        },
    );
    assert_eq!(h.state().library().no_picture(ID), None);
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The grid's cell of a node photo whose node is offline says so (its
/// badge, named), never a bare placeholder.
#[test]
fn a_node_photo_in_the_grid_says_its_node_is_offline() {
    let dir = scratch("grid-offline");
    let (mut h, loader) = library(&dir);
    h.state().library_mut().set_fetches_pictures(true);
    let mut pictures = Pictures::new(Arc::new(Cloudy { file: None }));
    until(
        &mut h,
        Some(&mut pictures),
        &loader,
        "the offline badge",
        &|h| {
            h.state().library().no_picture(ID)
                == Some(&NoPicture::Offline {
                    node: "cloudy".into(),
                })
        },
    );
    assert!(h.state().library().has_placeholder(ID));
    let badges = h.state().library().badge_marks_of(&h.ctx, ID);
    assert!(
        badges.iter().any(|(_, said)| said == "On cloudy, offline"),
        "{badges:?}"
    );
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With nothing fetching, the grid's cell of a node photo says it awaits
/// its node's thumbnail.
#[test]
fn a_node_photo_in_the_grid_says_it_awaits_its_node() {
    let dir = scratch("grid-awaiting");
    let (mut h, loader) = library(&dir);
    until(&mut h, None, &loader, "the awaiting reason", &|h| {
        h.state().library().no_picture(ID) == Some(&NoPicture::Awaiting)
    });
    assert!(h.state().library().has_placeholder(ID));
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}
