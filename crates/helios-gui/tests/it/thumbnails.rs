//! The library's thumbnails through the cache: an offline photo shows its
//! cached thumbnail, a file with no preview its placeholder, and the fast
//! 8-bit read looks like the old floating-point path.
#![expect(
    clippy::disallowed_methods,
    reason = "photo access: a test's own fixture files, not library photos"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::host::Settle as _;
use egui::vec2;
use helios_gui::library::Entry;
use helios_gui::{Shell, headless, helios_panels};
use helios_thumbs::{Key, SMALL, ThumbCache};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-gui-thumbs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A JPEG of a photo-like picture: gradients and a few edges.
fn picture_jpeg(path: &Path, w: u32, h: u32) {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let edge = if (x / 97 + y / 61) % 2 == 0 { 40 } else { 0 };
        image::Rgb([
            (x * 200 / w) as u8 + edge,
            (y * 200 / h) as u8 + edge,
            (((x * 3 + y) / 13) % 180) as u8 + edge,
        ])
    });
    img.save_with_format(path, image::ImageFormat::Jpeg)
        .unwrap();
}

#[test]
fn an_offline_photo_shows_its_cached_thumbnail_and_a_file_without_preview_its_placeholder() {
    let dir = scratch("library");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    // "off" was seen before: its thumbnail is cached, its volume is gone.
    let cached = helios_thumbs::Rgb8 {
        width: SMALL,
        height: 170,
        pixels: vec![150; (SMALL * 170 * 3) as usize],
    };
    cache.put(&Key::preview("off"), SMALL, &cached).unwrap();
    let junk = dir.join("junk.orf");
    std::fs::write(&junk, [3u8; 5000]).unwrap();
    let entries = vec![
        Entry {
            id: "off".into(),
            name: "off.cr2".into(),
            presence: helios_vault::Presence::Offline,
            ..Entry::default()
        },
        Entry {
            id: "junk".into(),
            name: "junk.orf".into(),
            ..Entry::default()
        },
    ];
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries);
    let files = vec![("junk".to_string(), junk)];
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache),
        helios_gui::thumbnails::Files::new(&files),
    );
    let mut h = headless::harness(shell, vec2(1024.0, 700.0));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.settle();
        let s = h.state();
        let library = s.library();
        if library.has_thumbnail("off") && library.has_thumbnail("junk") {
            break;
        }
        assert!(Instant::now() < deadline, "thumbnails within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = h.state();
    let library = s.library();
    assert!(
        !library.has_placeholder("off"),
        "the cached thumbnail shows"
    );
    assert!(
        library.has_placeholder("junk"),
        "no preview: the placeholder"
    );
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The photo-access layer in process, as the node runs it, over one
/// photo whose copies are `copies` and the drivers `drivers`; the pool
/// asks it as the desktop asks its node (`photo.get`).
mod layer {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use helios_node_core::photo_access::{
        Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
        Serving, Tier, command,
    };
    use helios_vault::{ImageId, Location, Presence};

    /// The node `cloudy` holding the photo: its published thumbnail is
    /// `thumb` while it is online.
    pub struct Cloudy {
        pub thumb: Mutex<Option<PathBuf>>,
    }

    impl Driver for Cloudy {
        fn id(&self) -> &'static str {
            "node"
        }

        fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
            let online = self.thumb.lock().unwrap().is_some();
            copies
                .iter()
                .filter(|c| c.is_remote())
                .map(|copy| Offer {
                    driver: "node".into(),
                    photo: photo.hex(),
                    copy: copy.clone(),
                    renditions: vec![Rendition::Thumb256],
                    cost: Cost {
                        tier: Tier::LanNode,
                        first_byte_ms: 5,
                        bytes: 12_000,
                    },
                    available: if online {
                        Availability::Yes
                    } else {
                        Availability::No {
                            reason: Reason::NodeOffline {
                                node: "cloudy".into(),
                                since: None,
                            },
                        }
                    },
                })
                .collect()
        }

        fn serve(&self, _: &Offer, want: Rendition, _: &Serving) -> Result<Handle, ServeError> {
            match (want, self.thumb.lock().unwrap().clone()) {
                (Rendition::Thumb256, Some(path)) => Ok(Handle::Path { path }),
                _ => Err(ServeError::Failed(Reason::NoCopy)),
            }
        }

        fn limits(&self) -> Limits {
            Limits { per_target: 2 }
        }
    }

    /// A copy of the photo at `path`.
    pub fn copy(path: &str, volume: Option<&str>, presence: Presence) -> Location {
        Location {
            path: PathBuf::from(path),
            size: 0,
            modified: 0,
            last_verified: 0,
            volume: volume.map(|v| helios_vault::storage::VolumeId(v.into())),
            rel_path: None,
            presence,
        }
    }

    /// The layer over `copies` and `drivers`, and the pool's source asking
    /// it.
    pub fn source(
        copies: Vec<Location>,
        drivers: Vec<Arc<dyn Driver>>,
    ) -> Arc<helios_gui::thumbnails::LayerSource> {
        let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
            Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
        let facts = Arc::new(helios_core::Bus::new());
        let service = Service::new(Arc::new(move |_| Ok(copies.clone())), hooks, facts);
        service.listen().unwrap();
        for driver in drivers {
            service.add_driver(driver).unwrap();
        }
        Arc::new(helios_gui::thumbnails::LayerSource::new(
            Arc::new(move |params| command::run(&service, command::GET, &params, "test")),
            None,
        ))
    }
}

/// Frames until `done`, at most 30 s.
fn wait_for(h: &mut egui_kittest::Harness<'_, Shell>, done: &dyn Fn(&Shell) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.settle();
        if done(h.state()) {
            return;
        }
        assert!(Instant::now() < deadline, "within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A photo held only on another node: the pool asks the photo-access
/// layer, never a path of its own. Its node offline, the cell says so by
/// name (not the bare "JPG" placeholder of an owner report, the NAS's
/// photos); once its node is back and its thumbnail came (the link
/// watch's `helios.node.thumbs.arrived`), the cell shows it, with no
/// restart.
#[test]
fn a_node_photo_reads_its_thumbnail_through_the_photo_access_layer() {
    let dir = scratch("arrived");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let id = helios_vault::ImageId(helios_core::ContentHash::of(b"a NAS photo")).hex();
    let cloudy = Arc::new(layer::Cloudy {
        thumb: std::sync::Mutex::new(None),
    });
    let source = layer::source(
        vec![layer::copy(
            "helios-node:nas/uuid:p/2026/nas.jpg",
            None,
            helios_vault::Presence::Present,
        )],
        vec![cloudy.clone()],
    );
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: id.clone(),
        name: "nas.jpg".into(),
        ..Entry::default()
    }]);
    let loader = helios_gui::thumbnails::start(&shell, Some(cache), source);
    let mut h = headless::harness(shell, vec2(1024.0, 700.0));
    // Its node offline: the placeholder, and why.
    wait_for(&mut h, &|s| s.library().has_placeholder(&id));
    assert!(matches!(
        h.state().library().no_picture(&id),
        Some(helios_node_core::photo_access::Reason::NodeOffline { node, .. }) if node == "cloudy"
    ));
    let badges = h.state().library().badge_marks_of(&h.ctx, &id);
    assert!(
        badges.iter().any(|(_, said)| said == "On cloudy, offline"),
        "the cell's badge names it: {badges:?}"
    );
    // Back, its thumbnail published and fetched.
    let thumb = dir.join("nas.256.jpg");
    picture_jpeg(&thumb, 256, 192);
    *cloudy.thumb.lock().unwrap() = Some(thumb);
    let asked = helios_gui::thumbnails::arrived(h.state_mut(), &loader, std::slice::from_ref(&id));
    assert_eq!(asked, 1);
    wait_for(&mut h, &|s| {
        let library = s.library();
        library.has_thumbnail(&id) && !library.has_placeholder(&id)
    });
    // A photo not in the Library is not asked.
    let other = "cd".repeat(32);
    assert_eq!(
        helios_gui::thumbnails::arrived(h.state_mut(), &loader, &[other]),
        0
    );
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A photo whose one copy is on a card not plugged in: the layer's
/// volume driver says so, and the cell carries the reason (the card's
/// name), not the placeholder alone.
#[test]
fn a_photo_on_an_unplugged_card_says_so_in_its_cell() {
    use helios_node_core::photo_access::drivers::{FileDriver, Places};
    use helios_vault::storage::VolumeId;

    struct Card;
    impl Places for Card {
        fn order(&self) -> helios_vault::ReadOrder {
            let mut order = helios_vault::ReadOrder::default();
            order.sources.insert(VolumeId("uuid:card".into()));
            order
        }
        fn volume_name(&self, _: &VolumeId) -> String {
            "Ann's card".into()
        }
    }

    let dir = scratch("card");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let id = helios_vault::ImageId(helios_core::ContentHash::of(b"a card photo")).hex();
    let source = layer::source(
        vec![layer::copy(
            "/media/card/DCIM/a.jpg",
            Some("uuid:card"),
            helios_vault::Presence::Offline,
        )],
        vec![Arc::new(FileDriver::volume(Arc::new(Card), None))],
    );
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: id.clone(),
        name: "a.jpg".into(),
        ..Entry::default()
    }]);
    let loader = helios_gui::thumbnails::start(&shell, Some(cache), source);
    let mut h = headless::harness(shell, vec2(1024.0, 700.0));
    wait_for(&mut h, &|s| s.library().has_placeholder(&id));
    let library = h.state().library();
    let why = library.no_picture(&id).expect("a reason");
    assert_eq!(why.icon(), "phosphor:plugs");
    assert_eq!(why.message().english, "On Ann's card, unplugged");
    drop(library);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The mean absolute difference of two pictures of one size, per channel.
fn mean_difference(a: &egui::ColorImage, b: &egui::ColorImage) -> f64 {
    assert_eq!(a.size, b.size);
    let sum: u64 = a
        .pixels
        .iter()
        .zip(&b.pixels)
        .map(|(p, q)| {
            (0..3)
                .map(|c| u64::from(p.to_array()[c].abs_diff(q.to_array()[c])))
                .sum::<u64>()
        })
        .sum();
    sum as f64 / (a.pixels.len() * 3) as f64
}

#[test]
fn the_fast_8_bit_read_looks_like_the_old_path() {
    let dir = scratch("match");
    let path = dir.join("p.jpg");
    picture_jpeg(&path, 3000, 2000);
    // The old path: decoded whole in floating point, to the working
    // space, scaled, back to sRGB.
    let old = helios_gui::library::thumbnail(&helios_load::load(&path).unwrap().image);
    let new =
        helios_gui::library::rgb_image(&helios_thumbs::read::read(&path, SMALL).unwrap().unwrap());
    let diff = mean_difference(&old, &new);
    eprintln!("mean difference, synthetic JPEG: {diff:.2} levels");
    assert!(diff < 4.0, "mean difference {diff:.2} levels of 255");
    let _ = std::fs::remove_dir_all(&dir);
    // darktable's test raws, when the checkout is there: the same
    // embedded preview through both paths.
    let Some(images) = test_images() else { return };
    for name in ["mire1.cr2", "hlrecovery.arw", "xtransIV.raf"] {
        let raw = images.join(name);
        let Some(preview) = helios_load::preview(&raw).unwrap() else {
            continue;
        };
        let old = helios_gui::library::thumbnail(&preview);
        let new = helios_gui::library::rgb_image(
            &helios_thumbs::read::read(&raw, SMALL).unwrap().unwrap(),
        );
        if old.size != new.size {
            // Another embedded preview (another crop): not comparable.
            eprintln!(
                "{name}: {:?} against {:?}, not compared",
                old.size, new.size
            );
            continue;
        }
        let diff = mean_difference(&old, &new);
        eprintln!("mean difference, {name}: {diff:.2} levels");
        assert!(
            diff < 8.0,
            "{name}: mean difference {diff:.2} levels of 255"
        );
    }
}

fn test_images() -> Option<PathBuf> {
    let dir = std::env::var_os("HELIOS_TEST_IMAGES").map_or_else(
        || {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../darktable/src/tests/integration/images")
        },
        PathBuf::from,
    );
    dir.join("mire1.cr2").is_file().then_some(dir)
}

#[test]
fn startup_does_not_wait_for_the_cache_index() {
    let dir = scratch("index");
    let vault_file = dir.join("library.helios");
    // A cache seen before, with one entry.
    let thumbs = helios_thumbs::cache_dir(&vault_file);
    let cached = helios_thumbs::Rgb8 {
        width: SMALL,
        height: 170,
        pixels: vec![120; (SMALL * 170 * 3) as usize],
    };
    ThumbCache::open(&thumbs, 1 << 30)
        .unwrap()
        .put(&Key::preview("seen"), SMALL, &cached)
        .unwrap();
    // Opened as the interface thread opens it: the folder is not listed.
    let cache = helios_gui::thumbnails::open_cache(&vault_file, 1 << 30).unwrap();
    assert!(
        !cache.listed(),
        "the interface thread does not list the cache"
    );
    let entries = vec![Entry {
        id: "seen".into(),
        name: "seen.cr2".into(),
        presence: helios_vault::Presence::Offline,
        ..Entry::default()
    }];
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries);
    let mut h = headless::harness(shell, vec2(1024.0, 700.0));
    // The grid draws with the index not there yet: its cell waits.
    for _ in 0..3 {
        h.step();
    }
    assert!(!h.state().library().has_thumbnail("seen"));
    assert!(!cache.listed());
    // The pool lists it, then the cell fills from it.
    let loader = helios_gui::thumbnails::start(
        h.state(),
        Some(cache.clone()),
        helios_gui::thumbnails::Files::new(&[]),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !h.state().library().has_thumbnail("seen") {
        assert!(Instant::now() < deadline, "the thumbnail within 30 s");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(cache.listed());
    assert!(!h.state().library().has_placeholder("seen"));
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compare_shows_the_large_entry_first() {
    let dir = scratch("large");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let large = helios_thumbs::Rgb8 {
        width: helios_thumbs::LARGE,
        height: 683,
        pixels: vec![100; (helios_thumbs::LARGE * 683 * 3) as usize],
    };
    for id in ["a", "b"] {
        cache
            .put(&Key::preview(id), helios_thumbs::LARGE, &large)
            .unwrap();
    }
    // JPEGs: no render of a head version replaces the large entry.
    let entries: Vec<Entry> = ["a", "b"]
        .iter()
        .map(|id| Entry {
            id: (*id).into(),
            name: format!("{id}.jpg"),
            ..Entry::default()
        })
        .collect();
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries);
    shell
        .library_mut()
        .select_ids(&["a".to_string(), "b".to_string()]);
    let loader =
        helios_gui::thumbnails::start(&shell, Some(cache), helios_gui::thumbnails::Files::new(&[]));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.state_mut()
        .run(
            "helios.compare.focus",
            serde_json::Value::Null,
            helios_shell::commands::Origin::User,
        )
        .expect("the Compare panel");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        let shown = {
            let library = h.state().library();
            (library.large_thumbnail("a"), library.large_thumbnail("b"))
        };
        if let (Some(a), Some(b)) = shown {
            assert_eq!(a[0].max(a[1]), helios_thumbs::LARGE as usize);
            assert_eq!(b[0].max(b[1]), helios_thumbs::LARGE as usize);
            break;
        }
        assert!(Instant::now() < deadline, "the large entries within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_loupe_shows_the_large_entry_until_its_render_is_complete() {
    let dir = scratch("loupe");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let large = helios_thumbs::Rgb8 {
        width: helios_thumbs::LARGE,
        height: 683,
        pixels: vec![100; (helios_thumbs::LARGE * 683 * 3) as usize],
    };
    cache
        .put(&Key::preview("a"), helios_thumbs::LARGE, &large)
        .unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: "a".into(),
        name: "a.jpg".into(),
        ..Entry::default()
    }]);
    let loader =
        helios_gui::thumbnails::start(&shell, Some(cache), helios_gui::thumbnails::Files::new(&[]));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.state_mut()
        .run(
            "helios.viewport.focus",
            serde_json::Value::Null,
            helios_shell::commands::Origin::User,
        )
        .expect("the viewport");
    h.step();
    // Opened from the library: the large entry is drawn, scaled to fit,
    // before anything is rendered (no source given yet).
    h.state_mut().open_from_library(Some("a"));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        if let Some(size) = h.state().viewport().stand_in() {
            assert_eq!(size, [helios_thumbs::LARGE as usize, 683]);
            break;
        }
        assert!(Instant::now() < deadline, "the large entry within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    h.step();
    let display = h.state().target_rect("viewport.display").unwrap();
    let drawn = h
        .state()
        .target_rect("viewport.stand-in")
        .expect("the large entry drawn");
    assert!(
        display.contains_rect(drawn.shrink(0.5)),
        "{drawn:?} in {display:?}"
    );
    let fits = |a: f32, b: f32| (a - b).abs() < 1.0;
    assert!(
        fits(drawn.width(), display.width()) || fits(drawn.height(), display.height()),
        "scaled to fit: {drawn:?} in {display:?}"
    );
    // The image made ready: the large entry stays while its render runs.
    let mut g = helios_core::Graph::new();
    let src = g.add_source(
        "source",
        helios_core::Image::from_fn(helios_core::Region::sized(300, 200), 4, |_, _, _| 0.5),
    );
    h.state_mut().set_view_source(g, src, "image").unwrap();
    h.step();
    assert!(h.state().viewport().stand_in().is_some());
    assert!(h.state().target_rect("viewport.stand-in").is_ok());
    // Then the render replaces it.
    for _ in 0..40 {
        let stats = h.state().viewport_stats();
        assert!(stats.wait_idle(Duration::from_mins(1)), "{stats:?}");
        h.step();
        if h.state().viewport().stand_in().is_none() {
            break;
        }
    }
    assert!(
        h.state().viewport().stand_in().is_none(),
        "the render replaced it"
    );
    assert!(h.state().viewport().state().tiles_complete());
    h.step();
    assert!(h.state().target_rect("viewport.stand-in").is_err());
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cache holding a 256 px entry for each of `n` images (ids `0000…`).
fn warm_cache(dir: &Path, n: usize) -> (Arc<ThumbCache>, Vec<Entry>) {
    let cache = Arc::new(ThumbCache::open(dir, 1 << 30).unwrap());
    let entries = (0..n)
        .map(|i| {
            let shade = (i * 37 % 200) as u8 + 20;
            let rgb = helios_thumbs::Rgb8 {
                width: SMALL,
                height: 170,
                pixels: (0..SMALL * 170 * 3)
                    .map(|p| shade.wrapping_add((p % 251) as u8 / 4))
                    .collect(),
            };
            let id = format!("{i:016x}");
            cache.put(&Key::preview(id.clone()), SMALL, &rgb).unwrap();
            Entry {
                id,
                name: format!("IMG_{i:04}.CR2"),
                ..Entry::default()
            }
        })
        .collect();
    (cache, entries)
}

/// Steps the window until every cell in view has its thumbnail: the frames
/// it took after the one that first drew cells.
fn frames_to_fill(h: &mut egui_kittest::Harness<'_, Shell>) -> (usize, usize) {
    h.state_mut()
        .run(
            "helios.vault.focus",
            serde_json::Value::Null,
            helios_shell::commands::Origin::User,
        )
        .expect("the Library panel");
    let mut first = None;
    for frame in 0..200 {
        h.step();
        let s = h.state();
        let lib = s.library();
        let in_view = lib.in_view();
        if in_view.is_empty() {
            continue;
        }
        let first = *first.get_or_insert(frame);
        if in_view.iter().all(|id| lib.has_thumbnail(id)) {
            assert!(
                in_view.iter().all(|id| !lib.has_placeholder(id)),
                "cached pictures, not placeholders"
            );
            return (frame - first, in_view.len());
        }
    }
    panic!("the cells in view never all had their thumbnail");
}

/// A warm cache shows the cells in view at once: read on the frame that
/// drew them, not after the pool's queue (the owner saw each cell drawn
/// with its name alone, its picture coming later, one after another).
#[test]
fn a_warm_cache_fills_the_cells_in_view_on_the_next_frame() {
    let dir = scratch("warm-frame");
    let (cache, entries) = warm_cache(&dir.join("thumbs"), 400);
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries);
    // No pool: only the frame's read can fill them. Budget wide enough for
    // a screen on a loaded machine: this checks the path, not its speed.
    shell.library_mut().set_thumb_cache(Some(cache));
    shell.library_mut().set_warm_budget(Duration::from_secs(10));
    let mut h = headless::harness(shell, vec2(1920.0, 1080.0));
    let (frames, cells) = frames_to_fill(&mut h);
    assert!(cells >= 4, "a screen of cells ({cells})");
    assert!(
        frames <= 1,
        "{cells} cells filled {frames} frames after drawn"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same through the desktop's path (`thumbnails::start`: the cache
/// opened unlisted, listed by the pool, the pool running), with the
/// frame's default budget: a screen within three frames of being drawn.
#[test]
fn a_warm_cache_fills_a_screen_within_three_frames_with_the_pool() {
    let dir = scratch("warm-pool");
    let (_, entries) = warm_cache(&dir.join("thumbs"), 2000);
    let cache = Arc::new(ThumbCache::open_unlisted(&dir.join("thumbs"), 1 << 30).unwrap());
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries);
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache.clone()),
        helios_gui::thumbnails::Files::new(&[]),
    );
    // The desktop lists the cache while its window opens.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !cache.listed() {
        assert!(Instant::now() < deadline, "listed within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut h = headless::harness(shell, vec2(1920.0, 1080.0));
    let (frames, cells) = frames_to_fill(&mut h);
    assert!(
        frames <= 3,
        "{cells} cells filled {frames} frames after drawn"
    );
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the large-entry tests draw: the one Library
/// every window shares, two comparisons drawn from it, and the large
/// entries it asked of the pool.
struct Surfaces {
    library: helios_gui::library::Library,
    main: helios_gui::comparison::Comparison,
    other: helios_gui::comparison::Comparison,
    /// The viewer opening this photo, after the Compares in each pass.
    opening: Option<String>,
    /// The large entry the viewer was handed.
    stand_in: Option<egui::TextureHandle>,
    asked: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

/// The library holding the JPEGs `ids`, drawing a main Compare on
/// `main`, another Compare on `other` (none: not drawn), and the viewer
/// opening `opening` (taking its large entry as the shell does).
fn surfaces(
    ids: &[&str],
    main: &[&str],
    other: &[&str],
    opening: Option<&str>,
) -> egui_kittest::Harness<'static, Surfaces> {
    let mut library = helios_gui::library::Library::default();
    library.set_entries(
        ids.iter()
            .map(|id| Entry {
                id: (*id).into(),
                name: format!("{id}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    let asked = std::rc::Rc::<std::cell::RefCell<Vec<String>>>::default();
    let log = asked.clone();
    library.set_on_large(move |id| log.borrow_mut().push(id.to_string()));
    let comparison = |photos: &[&str]| {
        let mut c = helios_gui::comparison::Comparison::default();
        c.set_photos(photos.iter().map(|p| (*p).to_string()).collect());
        c
    };
    let state = Surfaces {
        library,
        main: comparison(main),
        other: comparison(other),
        opening: opening.map(str::to_string),
        stand_in: None,
        asked,
    };
    egui_kittest::Harness::builder()
        .with_size(vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, s: &mut Surfaces| {
                ui.columns(2, |cols| {
                    s.library.compare_ui(&mut cols[0], &mut s.main, None);
                    if !s.other.photos().is_empty() {
                        s.library
                            .compare_ui(&mut cols[1], &mut s.other, Some("helios.compare#2"));
                    }
                });
                // The viewer's opening, as the shell follows it.
                if s.stand_in.is_none()
                    && let Some(id) = s.opening.clone()
                {
                    s.stand_in = s.library.take_large(ui.ctx(), &id);
                }
            },
            state,
        )
}

/// Answers each large entry asked since the last call, as the pool does
/// (a while later: the next pass takes it).
fn answer_large(h: &mut egui_kittest::Harness<'static, Surfaces>, answered: &mut usize) {
    let asked: Vec<String> = h.state().asked.borrow()[*answered..].to_vec();
    *answered += asked.len();
    let sink = h.state().library.thumbnails();
    for id in asked {
        let large = helios_thumbs::Rgb8 {
            width: helios_thumbs::LARGE,
            height: 683,
            pixels: vec![100; (helios_thumbs::LARGE * 683 * 3) as usize],
        };
        assert!(sink.send_large(id, large));
    }
}

/// The Library is shared by every window: a Compare drawn in one window
/// (or another Compare, `helios.compare#<n>`) must not free the large
/// entry another one draws. Each surface's large entry is asked once and
/// stays drawn over many passes: no ask again, no fall back to the small
/// thumbnail (before, each Compare kept its own photos' entries alone,
/// freeing the other's, which asked it again: the picture flickered
/// between sharp and blurred, and a window drew a freed texture).
#[test]
fn two_compares_keep_their_large_entries() {
    let mut h = surfaces(&["a", "b"], &["a"], &["b"], None);
    let mut answered = 0;
    for _ in 0..40 {
        h.step();
        answer_large(&mut h, &mut answered);
    }
    let s = h.state();
    let mut asked = s.asked.borrow().clone();
    asked.sort();
    assert_eq!(asked, ["a", "b"], "each large entry asked once");
    assert!(
        s.library.large_thumbnail("a").is_some(),
        "a's large entry kept"
    );
    assert!(
        s.library.large_thumbnail("b").is_some(),
        "b's large entry kept"
    );
}

/// The viewer opening a photo while Compare shows another: the viewer's
/// large entry is asked once and handed to it, not freed by Compare and
/// asked again in a loop; Compare's stays drawn.
#[test]
fn the_viewer_gets_its_large_entry_while_compare_draws_another() {
    let mut h = surfaces(&["a", "b"], &["a"], &[], Some("b"));
    let mut answered = 0;
    for _ in 0..40 {
        h.step();
        answer_large(&mut h, &mut answered);
    }
    let s = h.state();
    let mut asked = s.asked.borrow().clone();
    asked.sort();
    assert_eq!(asked, ["a", "b"], "each large entry asked once");
    assert!(s.stand_in.is_some(), "the viewer drew b's large entry");
    assert!(
        s.library.large_thumbnail("a").is_some(),
        "a's large entry kept"
    );
}

/// A pass of window `window` (egui counts passes per window), drawing a
/// Compare of `cmp` in it; the main window keeps `child` open, as a
/// deferred viewport, while `child` is `Some`.
fn window_pass(
    ctx: &egui::Context,
    library: &mut helios_gui::library::Library,
    cmp: &mut helios_gui::comparison::Comparison,
    window: egui::ViewportId,
    child: Option<egui::ViewportId>,
) {
    let mut input = egui::RawInput {
        viewport_id: window,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(800.0, 600.0),
        )),
        ..egui::RawInput::default()
    };
    let parent = (window != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT);
    input.viewports.insert(
        window,
        egui::ViewportInfo {
            parent,
            ..egui::ViewportInfo::default()
        },
    );
    let mut out = ctx.run_ui(input, |ui| {
        if let Some(child) = child {
            ui.ctx()
                .show_viewport_deferred(child, egui::ViewportBuilder::default(), |_, _| {});
        }
        library.compare_ui(ui, cmp, None);
    });
    // No painter here: the textures uploaded and freed are dropped.
    out.textures_delta.clear();
}

/// The small thumbnails' textures are shared by every window (one
/// Library), while egui counts passes per window. Over the budget, a
/// window must not free a texture another window drew at its last pass:
/// the main window, repainting often, freed the thumbnail a second
/// window idle since its last pass still showed (it flickered back once
/// asked again, and `egui_wgpu` warned of a "Missing texture"). A
/// thumbnail the second window waits for, received by the main window
/// (whichever window draws first drains the arrivals), is kept for it
/// too. Once the second window is closed, its thumbnail is freed.
#[test]
fn a_window_does_not_free_the_thumbnails_another_window_draws() {
    let mut library = helios_gui::library::Library::default();
    library.set_entries(
        ["a", "b"]
            .iter()
            .map(|id| Entry {
                id: (*id).into(),
                name: format!("{id}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    // Any texture is over this budget: only those drawn are kept.
    library.set_texture_budget(1);
    let sink = library.thumbnails();
    library.set_on_view(move |ids| {
        for id in ids {
            let thumb = helios_thumbs::Rgb8 {
                width: 4,
                height: 2,
                pixels: vec![100; 4 * 2 * 3],
            };
            assert!(sink.send_srgb(id.clone(), thumb));
        }
    });
    let comparison = |photo: &str| {
        let mut c = helios_gui::comparison::Comparison::default();
        c.set_photos(vec![photo.to_string()]);
        c
    };
    let (mut main, mut other) = (comparison("a"), comparison("b"));
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let root = egui::ViewportId::ROOT;
    let child = egui::ViewportId::from_hash_of("helios.test.second-window");
    // Each window draws its photo, waiting for its thumbnail.
    window_pass(&ctx, &mut library, &mut main, root, Some(child));
    window_pass(&ctx, &mut library, &mut other, child, None);
    // The main window repaints, receiving b, which the second window,
    // idle, has not drawn yet.
    for pass in 0..10 {
        window_pass(&ctx, &mut library, &mut main, root, Some(child));
        assert!(library.has_thumbnail("a"), "pass {pass}: a, drawn, kept");
        assert!(
            library.has_thumbnail("b"),
            "pass {pass}: b, waited for by the second window, kept"
        );
    }
    window_pass(&ctx, &mut library, &mut other, child, None);
    // The main window repaints, the second one stays as drawn.
    for pass in 0..10 {
        window_pass(&ctx, &mut library, &mut main, root, Some(child));
        assert!(library.has_thumbnail("a"), "pass {pass}: a, drawn, kept");
        assert!(
            library.has_thumbnail("b"),
            "pass {pass}: b, drawn at the second window's last pass, kept"
        );
    }
    // The second window closed: nothing draws b any more.
    for _ in 0..2 {
        window_pass(&ctx, &mut library, &mut main, root, None);
    }
    assert!(library.has_thumbnail("a"), "a, drawn, kept");
    assert!(!library.has_thumbnail("b"), "b, drawn by no window, freed");
}

/// A phone's Ultra HDR JPEG: its colour picture `w`×`h`, then a grey gain
/// map of another ratio appended, in three components (what a reader
/// taking the smallest colour stream large enough took for the picture).
fn ultra_hdr_jpeg(path: &Path, w: u32, h: u32) {
    picture_jpeg(path, w, h);
    let mut bytes = std::fs::read(path).unwrap();
    let gain = image::RgbImage::from_pixel(w / 2, h / 6, image::Rgb([128, 128, 128]));
    let mut map = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::Cursor::new(&mut map), 90)
        .encode_image(&gain)
        .unwrap();
    bytes.extend(map);
    std::fs::write(path, bytes).unwrap();
}

/// A thumbnail made badly once (an older reader showed a phone's Ultra
/// HDR gain map: grey, at its own ratio) is made again from its file by
/// "Regenerate Thumbnails" on the selection: its cell shows its loading
/// state meanwhile, never the old entry, then the picture's shape and
/// colours, stored in the cache in place of the bad one.
#[test]
fn regenerate_thumbnails_makes_a_badly_made_thumbnail_again_from_its_file() {
    use helios_shell::commands::Origin;
    let dir = scratch("regenerate");
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let path = dir.join("PXL_20261112_210057952.jpg");
    ultra_hdr_jpeg(&path, 1200, 900);
    let bad = helios_thumbs::Rgb8 {
        width: SMALL,
        height: 64,
        pixels: vec![128; (SMALL * 64 * 3) as usize],
    };
    cache.put(&Key::preview("pxl"), SMALL, &bad).unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: "pxl".into(),
        name: "PXL_20261112_210057952.jpg".into(),
        ..Entry::default()
    }]);
    let files = vec![("pxl".to_string(), path)];
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache.clone()),
        helios_gui::thumbnails::Files::new(&files),
    );
    let mut h = headless::harness(shell, vec2(1024.0, 700.0));
    wait_for(&mut h, &|s| {
        s.library().thumb_size("pxl") == Some([256, 64])
    });
    // The selection's thumbnails made again.
    h.state_mut().library_mut().select_ids(&["pxl".to_string()]);
    let mut answer = h
        .state_mut()
        .run(
            helios_gui::library::REGENERATE_COMMAND,
            serde_json::json!({}),
            Origin::User,
        )
        .unwrap();
    // A person's command is queued for the shell's frame: its answer is
    // read from the history once the frame ran it.
    if answer == serde_json::json!({ "queued": true }) {
        h.settle();
        answer = h
            .state()
            .history()
            .into_iter()
            .rev()
            .find(|r| r.id == helios_gui::library::REGENERATE_COMMAND)
            .expect("renditions.regenerate ran")
            .result
            .unwrap();
    }
    assert_eq!(answer["regenerating"], 1, "{answer}");
    assert!(h.state().library().regenerating("pxl"));
    assert_eq!(
        h.state().library().thumb_size("pxl"),
        None,
        "its loading state"
    );
    // Drawn while the pool is not told yet: the old entry is not read.
    h.settle();
    assert_eq!(h.state().library().thumb_size("pxl"), None);
    assert_eq!(
        helios_gui::thumbnails::regenerate(h.state_mut(), &loader),
        1
    );
    wait_for(&mut h, &|s| {
        !s.library().regenerating("pxl") && s.library().thumb_size("pxl").is_some()
    });
    assert_eq!(
        h.state().library().thumb_size("pxl"),
        Some([256, 192]),
        "the picture's ratio, not the gain map's"
    );
    let (stored, current) = cache.get_marked(&Key::preview("pxl"), SMALL).unwrap();
    assert!(current);
    assert_eq!((stored.width, stored.height), (256, 192));
    let chroma = stored
        .pixels
        .chunks_exact(3)
        .map(|p| u64::from(p[0].abs_diff(p[1])) + u64::from(p[2].abs_diff(p[1])))
        .sum::<u64>() as f64
        / (stored.pixels.len() / 3) as f64;
    assert!(chroma > 10.0, "the picture's colours: chroma {chroma}");
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}
