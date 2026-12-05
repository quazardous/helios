//! A photo of the library opened full size (the Image, the darkroom) and
//! the warm-up of the photos near it ask the photo-access layer for the
//! original (`photo.get`), as the desktop asks its node: here the real
//! layer service runs in the test's process, with a fake node driver
//! (`cloudy`) or the real volume driver over a card not plugged in.
//!
//! - A photo held only on `cloudy`: its 1024 px thumbnail comes first,
//!   drawn while the original comes, then the original opens.
//! - A photo on an unplugged card: the darkroom says the layer's reason
//!   over the greyed thumbnail, by name and symbol.
//! - A photo whose 1024 px thumbnail is slow to come: a loader in the
//!   picture's corner while it is pending, gone once it is drawn or
//!   refused.
//! - A local raw whose develop is slow: the loader shows while it is
//!   developed, nothing asked of the layer, and goes once it ends,
//!   failed or not.
//! - The loader as a ring: it fills as the bytes of the 1024 px
//!   thumbnail come (the layer's `coming` facts), the busy pip while
//!   their size is not known; then, for a develop, it fills again from
//!   empty, in another tone, as its stages end.
//! - The warm-up: one batched ask; a photo at hand is warmed from the
//!   file the layer gives, a node-only one has its original fetched.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::host::Settle as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::model::commands::Origin as PopOrigin;
use helios_core::ContentHash;
use helios_gui::contexts::{self, Opened};
use helios_gui::remote_original::{self, NodeSource, Opening};
use helios_gui::{Shell, headless, helios_panels};
use helios_node_core::photo_access::drivers::{FileDriver, Places};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
    Serving, Tier, command,
};
use helios_vault::storage::VolumeId;
use helios_vault::{ImageId, Location, Presence};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-photo-open-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("photos")).unwrap();
    dir
}

fn image(name: &str) -> ImageId {
    ImageId(ContentHash::of(name.as_bytes()))
}

fn copy(path: &str, volume: Option<&str>, presence: Presence) -> Location {
    Location {
        path: PathBuf::from(path),
        size: 0,
        modified: 0,
        last_verified: 0,
        volume: volume.map(|v| VolumeId(v.into())),
        rel_path: None,
        presence,
    }
}

/// The node `cloudy` holding the photos on another node: its 1024 px
/// thumbnail is served at once, its original once the test says `go`.
struct Cloudy {
    large: PathBuf,
    original: PathBuf,
    go: Mutex<Option<Receiver<()>>>,
    /// The renditions served, in order.
    served: Mutex<Vec<Rendition>>,
}

impl Driver for Cloudy {
    fn id(&self) -> &'static str {
        "node"
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        copies
            .iter()
            .filter(|c| c.is_remote())
            .map(|copy| Offer {
                driver: "node".into(),
                photo: photo.hex(),
                copy: copy.clone(),
                renditions: vec![Rendition::Thumb1024],
                cost: Cost {
                    tier: Tier::LanNode,
                    first_byte_ms: 5,
                    bytes: 20_000_000,
                },
                available: Availability::Yes,
            })
            .collect()
    }

    fn serve(&self, _: &Offer, want: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        self.served.lock().unwrap().push(want);
        match want {
            Rendition::Thumb1024 => Ok(Handle::Path {
                path: self.large.clone(),
            }),
            Rendition::Original => {
                if let Some(go) = self.go.lock().unwrap().take() {
                    let _ = go.recv_timeout(Duration::from_secs(30));
                }
                Ok(Handle::Path {
                    path: self.original.clone(),
                })
            }
            _ => Err(ServeError::Failed(Reason::NoCopy)),
        }
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 2 }
    }
}

fn cloudy(dir: &Path) -> (Arc<Cloudy>, Sender<()>) {
    let (go, wait) = channel();
    let driver = Cloudy {
        large: dir.join("nas.1024.jpg"),
        original: dir.join("nas.cr3"),
        go: Mutex::new(Some(wait)),
        served: Mutex::default(),
    };
    (Arc::new(driver), go)
}

/// Ann's card, not plugged in.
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

/// The places of this machine's disk: no card.
struct Disk;

impl Places for Disk {
    fn order(&self) -> helios_vault::ReadOrder {
        helios_vault::ReadOrder::default()
    }

    fn volume_name(&self, volume: &VolumeId) -> String {
        volume.as_str().to_string()
    }
}

/// The layer in this process over the photos' `copies` and `drivers`,
/// asked as the desktop asks its node (`photo.get`).
fn layer(
    copies: BTreeMap<String, Vec<Location>>,
    drivers: Vec<Arc<dyn Driver>>,
) -> Arc<NodeSource> {
    let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
    let facts = Arc::new(helios_core::Bus::new());
    let service = Service::new(
        Arc::new(move |id: &ImageId| {
            Ok::<_, String>(copies.get(&id.hex()).cloned().unwrap_or_default())
        }),
        hooks,
        facts,
    );
    service.listen().unwrap();
    for driver in drivers {
        service.add_driver(driver).unwrap();
    }
    Arc::new(NodeSource::of_ask(
        Arc::new(move |params| command::run(&service, command::GET, &params, "test")),
        20.0,
    ))
}

fn window(dir: &Path) -> Harness<'static, Shell> {
    let mut shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    shell.load_layout().unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    h
}

/// The darkroom open on photo `id` being opened.
fn darkroom(h: &mut Harness<'static, Shell>, dir: &Path, id: &str) {
    contexts::open(
        h.state().app().handle(),
        &Opened::File(dir.join("photo.png")),
        &PopOrigin::User,
    );
    h.state_mut().open_from_library(Some(id));
    h.settle();
}

/// A photo held only on `cloudy`, opened full size: the layer answers it
/// coming; its 1024 px thumbnail comes first, while the original is still
/// on its way, then the original arrives and opens.
#[test]
fn a_node_only_photo_shows_its_large_thumbnail_then_its_original() {
    let dir = temp("node");
    let photo = image("a NAS photo");
    let id = photo.hex();
    let (driver, go) = cloudy(&dir);
    let source = layer(
        BTreeMap::from([(
            id.clone(),
            vec![copy(
                "helios-node:nas/uuid:p/2026/nas.cr3",
                None,
                Presence::Present,
            )],
        )]),
        vec![driver.clone()],
    );
    let mut h = window(&dir);
    darkroom(&mut h, &dir, &id);
    let Opening::Fetch(mut fetch) = remote_original::open(source, &id, photo) else {
        panic!("a node-only photo is fetched");
    };
    // Its large thumbnail first, the original held back; the viewport
    // says where the original comes from.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut large = None;
    loop {
        let step = fetch.follow(&h.ctx.clone(), &mut h.state().viewport_mut());
        assert!(
            matches!(step, Err(Reason::Coming { .. })),
            "the original is held back: {step:?}"
        );
        h.step();
        large = large.or_else(|| fetch.take_large());
        if large.is_some()
            && h.query_all_by_label_contains("Fetching from cloudy")
                .next()
                .is_some()
        {
            break;
        }
        assert!(Instant::now() < deadline, "its large thumbnail within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(large, Some(dir.join("nas.1024.jpg")));
    assert_eq!(fetch.node.as_deref(), Some("cloudy"));
    // Then the original.
    go.send(()).unwrap();
    let step = loop {
        let step = fetch.follow(&h.ctx.clone(), &mut h.state().viewport_mut());
        h.step();
        if !matches!(step, Err(Reason::Coming { .. })) {
            break step;
        }
        assert!(Instant::now() < deadline, "its original within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(step, Ok(dir.join("nas.cr3")));
    let served = driver.served.lock().unwrap().clone();
    assert!(
        served.contains(&Rendition::Thumb1024) && served.contains(&Rendition::Original),
        "both asked of cloudy: {served:?}"
    );
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A photo whose one copy is on a card not plugged in, opened in the
/// darkroom: the layer's reason over its greyed thumbnail, by its symbol
/// and words (the grid's `photo-reason-*`), not an error toast.
#[test]
fn the_darkroom_says_an_unplugged_card_photo_s_reason() {
    let dir = temp("card");
    let photo = image("a card photo");
    let id = photo.hex();
    let source = layer(
        BTreeMap::from([(
            id.clone(),
            vec![copy(
                "/media/card/DCIM/a.jpg",
                Some("uuid:card"),
                Presence::Offline,
            )],
        )]),
        vec![Arc::new(FileDriver::volume(Arc::new(Card), None))],
    );
    let mut h = window(&dir);
    darkroom(&mut h, &dir, &id);
    let Opening::Unavailable(reason) = remote_original::open(source, &id, photo) else {
        panic!("a photo on an unplugged card cannot open");
    };
    assert_eq!(
        reason,
        Reason::VolumeUnplugged {
            volume: "Ann's card".into()
        }
    );
    // As the desktop does (main.rs, `open_from_library`).
    let notice = remote_original::unavailable_notice(&reason, |m| h.state().text(m));
    h.state_mut().viewport_mut().set_notice(Some(notice));
    h.settle();
    assert!(
        h.query_by_label("On Ann's card, unplugged").is_some(),
        "the reason over the photo, by name"
    );
    let notice = h.state().viewport().notice().cloned().unwrap();
    assert!(notice.greyed, "its thumbnail greyed behind");
    assert_eq!(notice.icon, "phosphor:plugs");
    assert!(h.state().notices().is_empty(), "no toast");
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The warm-up asks the layer for the photos near, in one batch: the
/// photo on this machine's disk is warmed from the file the layer gives;
/// the one held only on `cloudy` is not warmed now, its original fetched
/// meanwhile; one with no copy is left out.
#[test]
fn the_warm_up_asks_the_layer_for_the_photos_near() {
    let dir = temp("warm");
    let here = dir.join("photos").join("here.jpg");
    std::fs::write(&here, b"a photo here").unwrap();
    let (local, nas, none) = (image("here"), image("on cloudy"), image("nowhere"));
    let (driver, go) = cloudy(&dir);
    go.send(()).unwrap();
    let source = layer(
        BTreeMap::from([
            (
                local.hex(),
                vec![copy(here.to_str().unwrap(), None, Presence::Present)],
            ),
            (
                nas.hex(),
                vec![copy(
                    "helios-node:nas/uuid:p/2026/nas.cr3",
                    None,
                    Presence::Present,
                )],
            ),
        ]),
        vec![
            Arc::new(FileDriver::local(Arc::new(Disk), None)),
            driver.clone(),
        ],
    );
    let photos = [local.hex(), nas.hex(), none.hex(), "not an id".to_string()];
    let near = helios_gui::warm::near(&*source, &photos);
    assert_eq!(near, vec![(local.hex(), here.clone())]);
    // The node-only one: its original asked of cloudy ahead.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !driver.served.lock().unwrap().contains(&Rendition::Original) {
        assert!(Instant::now() < deadline, "its original asked within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A node-link driver stub slow to render: its 1024 px thumbnail served
/// once the test says `go`, or refused when `fails`.
struct Slow {
    large: PathBuf,
    go: Mutex<Option<Receiver<()>>>,
    fails: bool,
}

impl Driver for Slow {
    fn id(&self) -> &'static str {
        "node"
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        copies
            .iter()
            .filter(|c| c.is_remote())
            .map(|copy| Offer {
                driver: "node".into(),
                photo: photo.hex(),
                copy: copy.clone(),
                renditions: vec![Rendition::Thumb1024],
                cost: Cost {
                    tier: Tier::LanNode,
                    first_byte_ms: 5,
                    bytes: 200_000,
                },
                available: Availability::Yes,
            })
            .collect()
    }

    fn serve(&self, _: &Offer, want: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        if let Some(go) = self.go.lock().unwrap().take() {
            let _ = go.recv_timeout(Duration::from_secs(30));
        }
        match want {
            Rendition::Thumb1024 if !self.fails => Ok(Handle::Path {
                path: self.large.clone(),
            }),
            _ => Err(ServeError::Failed(Reason::FetchFailed {
                driver: "node".into(),
                detail: "cloudy refused".into(),
            })),
        }
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 2 }
    }
}

/// The darkroom opening a photo held only on `cloudy`, its thumbnails'
/// pool asking the layer whose node driver is [`Slow`]: the harness, the
/// pool, and the word that lets the 1024 px thumbnail be served.
fn opening_slowly(
    dir: &Path,
    fails: bool,
) -> (
    Harness<'static, Shell>,
    helios_gui::thumbnails::Loader,
    Sender<()>,
    String,
) {
    let large = dir.join("nas.1024.jpg");
    image::RgbImage::from_fn(1024, 683, |x, y| {
        image::Rgb([(x / 5) as u8, (y / 4) as u8, 90])
    })
    .save_with_format(&large, image::ImageFormat::Jpeg)
    .unwrap();
    let (go, wait) = channel();
    let driver = Arc::new(Slow {
        large,
        go: Mutex::new(Some(wait)),
        fails,
    });
    let id = image(&format!("a slow NAS photo {fails}")).hex();
    let copies = BTreeMap::from([(
        id.clone(),
        vec![copy(
            "helios-node:nas/uuid:p/2026/slow.cr3",
            None,
            Presence::Present,
        )],
    )]);
    let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
    let service = Service::new(
        Arc::new(move |id: &ImageId| {
            Ok::<_, String>(copies.get(&id.hex()).cloned().unwrap_or_default())
        }),
        hooks,
        Arc::new(helios_core::Bus::new()),
    );
    service.listen().unwrap();
    service.add_driver(driver).unwrap();
    let ask: Arc<helios_gui::thumbnails::Ask> =
        Arc::new(move |params| command::run(&service, command::GET, &params, "test"));
    let shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    let cache = Arc::new(helios_thumbs::ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache),
        Arc::new(helios_gui::thumbnails::LayerSource::new(ask, None)),
    );
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.state_mut().load_layout().unwrap();
    h.settle();
    darkroom(&mut h, dir, &id);
    (h, loader, go, id)
}

/// The viewport's loader, as drawn at the last frame.
fn loader(h: &Harness<'static, Shell>) -> Option<egui_pop::core::indicator::Record> {
    egui_pop::core::indicator::find(&h.ctx, helios_gui::viewport::LOADER_ID).filter(|r| r.shown)
}

/// Frames until `done` holds, at most 30 s.
fn frames_until(
    h: &mut Harness<'static, Shell>,
    what: &str,
    done: impl Fn(&Harness<'static, Shell>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        if done(h) {
            return;
        }
        assert!(Instant::now() < deadline, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A photo opened while its 1024 px thumbnail is slow to come from its
/// node: the small round loader sits in the picture's corner while the
/// rendition is asked of the photo-access layer, its plain reason in its
/// name and tooltip, no text on screen; it is gone once the rendition is
/// drawn.
#[test]
fn the_loader_shows_while_the_large_thumbnail_is_pending() {
    let dir = temp("slow");
    let (mut h, _pool, go, id) = opening_slowly(&dir, false);
    frames_until(&mut h, "the 1024 px thumbnail asked", |_| {
        helios_gui::renditions::pending().sharpest(&id) == Some(Rendition::Thumb1024)
    });
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    let shown = loader(&h).unwrap();
    assert_eq!(shown.kind, "pip");
    assert_eq!(shown.state, "busy");
    assert_eq!(
        shown.name.as_deref(),
        Some("Loading the full-resolution picture…")
    );
    assert!(
        h.state().viewport().stand_in().is_none(),
        "nothing sharper drawn yet"
    );
    go.send(()).unwrap();
    frames_until(&mut h, "the 1024 px thumbnail drawn", |h| {
        h.state().viewport().stand_in().is_some()
    });
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    assert_eq!(helios_gui::renditions::pending().sharpest(&id), None);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The 1024 px thumbnail refused by its node: the loader goes with the
/// answer, the layer's reason recorded for the displays' warning.
#[test]
fn the_loader_gives_way_when_the_large_thumbnail_fails() {
    let dir = temp("slow-fails");
    let (mut h, _pool, go, id) = opening_slowly(&dir, true);
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    go.send(()).unwrap();
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    assert_eq!(helios_gui::renditions::pending().sharpest(&id), None);
    frames_until(&mut h, "the reason recorded", |h| {
        h.state().library().no_picture(&id).is_some()
    });
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A local raw being developed for the viewer, its develop held by the
/// test: a warm-up of its `decoded` state in flight in the image-state
/// router, which the open (`warm::open`, the open thread's work) joins.
/// Nothing is asked of the photo-access layer. The word sent ends the
/// develop: `true` with a picture, `false` with a failure.
fn developing(
    h: &Harness<'static, Shell>,
    dir: &Path,
    id: &str,
) -> (Sender<bool>, std::thread::JoinHandle<Result<(), String>>) {
    use helios_node_core::image_states::{Compute, Ready, StateError};
    let states = h.state().image_states().clone();
    let bundle = helios_gui::templates::find("helios.develop").expect("built in");
    let path = dir.join("photos/local.nef");
    let key = helios_gui::warm::key(id, &path, &bundle);
    let (started, has_started) = channel();
    let (release, held) = channel::<bool>();
    let (started, held) = (Mutex::new(started), Mutex::new(held));
    let compute: Compute = Arc::new(move || {
        let _ = started.lock().unwrap().send(());
        let developed = held
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or(false);
        if !developed {
            return Err(StateError::Failed("the raw could not be decoded".into()));
        }
        let image = helios_core::Image::new(helios_core::Region::sized(4, 4), 3, vec![0.5; 48]);
        let mut graph = helios_core::Graph::new();
        let node = graph.add_source("source", image);
        Ok(Ready::new(helios_gui::warm::Decoded { graph, node }, 0))
    });
    let warming = states.clone();
    let warm_key = key.clone();
    std::thread::spawn(move || {
        let _ = warming.get_here(
            warm_key,
            helios_core::Priority::Prefetch,
            compute,
            Duration::from_mins(1),
        );
    });
    has_started
        .recv_timeout(Duration::from_secs(30))
        .expect("the develop started");
    let photo = id.to_string();
    let open = std::thread::spawn(move || {
        helios_gui::warm::open(&states, &photo, &path, &bundle).map(|_| ())
    });
    (release, open)
}

/// A local raw opened full size: its original is on this machine, so
/// nothing is asked of the photo-access layer, but its develop takes
/// long. The loader shows while the develop runs, over the raw's
/// embedded preview drawn meanwhile too, and goes once it ends.
#[test]
fn the_loader_shows_while_a_local_raw_is_developed() {
    let dir = temp("develop");
    let id = image("a local raw").hex();
    let mut h = window(&dir);
    darkroom(&mut h, &dir, &id);
    let pending = || helios_gui::renditions::pending().sharpest(&id);
    assert_eq!(pending(), None, "nothing asked of the layer");
    let (release, open) = developing(&h, &dir, &id);
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    assert_eq!(pending(), Some(Rendition::Original), "its develop");
    let shown = loader(&h).unwrap();
    assert_eq!(shown.state, "busy");
    assert_eq!(
        shown.name.as_deref(),
        Some("Loading the full-resolution picture…")
    );
    // The raw's embedded preview drawn meanwhile: not the developed
    // picture, the loader stays over it.
    let preview = helios_core::Image::new(helios_core::Region::sized(8, 6), 3, vec![0.4; 144]);
    let mut graph = helios_core::Graph::new();
    let node = graph.add_source("source", preview);
    h.state_mut().set_first_paint(graph, node).unwrap();
    frames_until(&mut h, "the embedded preview drawn", |h| {
        h.state().viewport().stand_in().is_none() && h.state().viewport().state().tiles_complete()
    });
    h.step();
    assert!(loader(&h).is_some(), "the loader over the embedded preview");
    release.send(true).unwrap();
    open.join().unwrap().expect("developed");
    assert_eq!(pending(), None, "the develop is over");
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A local raw whose develop fails: the loader goes with it, and the
/// failure is said as the desktop says it (the open's error).
#[test]
fn the_loader_gives_way_when_a_local_develop_fails() {
    let dir = temp("develop-fails");
    let id = image("a broken local raw").hex();
    let mut h = window(&dir);
    darkroom(&mut h, &dir, &id);
    let (release, open) = developing(&h, &dir, &id);
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    release.send(false).unwrap();
    let error = open.join().unwrap().expect_err("the develop fails");
    assert!(error.contains("the raw could not be decoded"), "{error}");
    assert_eq!(helios_gui::renditions::pending().sharpest(&id), None);
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    // What the desktop does with the open's error.
    h.state_mut().library_open_failed(&id, &error);
    h.step();
    assert!(
        h.state()
            .notices()
            .iter()
            .any(|n| { n.level == helios_gui::dialogs::Level::Error && n.text.contains(&error) }),
        "the failure said: {:?}",
        h.state().notices()
    );
    assert!(loader(&h).is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The words a [`Trickle`] driver is told: bytes done and total (0: not
/// known), or `None` to serve.
type Word = Option<(u64, u64)>;

/// A node-link driver stub whose 1024 px thumbnail trickles in: each
/// word the test sends is reported as the serve's progress (`done`,
/// `total`, 0 when not known), until `None` serves it.
struct Trickle {
    large: PathBuf,
    words: Mutex<Receiver<Word>>,
}

impl Driver for Trickle {
    fn id(&self) -> &'static str {
        "node"
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        Slow::offers(
            &Slow {
                large: PathBuf::new(),
                go: Mutex::new(None),
                fails: false,
            },
            photo,
            copies,
        )
    }

    fn serve(&self, _: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError> {
        let words = self.words.lock().unwrap();
        while let Ok(Some((done, total))) = words.recv_timeout(Duration::from_secs(30)) {
            job.progress(done, total);
        }
        match want {
            Rendition::Thumb1024 => Ok(Handle::Path {
                path: self.large.clone(),
            }),
            _ => Err(ServeError::Failed(Reason::NoCopy)),
        }
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 2 }
    }
}

/// The darkroom opening a photo held only on `cloudy` whose 1024 px
/// thumbnail trickles in ([`Trickle`]), on the desktop's journaled bus:
/// the layer says its facts on the fact bus behind it, as the desktop's
/// own node does. The harness, the pool, the words for the driver.
fn opening_trickle(
    dir: &Path,
) -> (
    Harness<'static, Shell>,
    helios_gui::thumbnails::Loader,
    Sender<Word>,
    String,
) {
    let large = dir.join("nas.1024.jpg");
    image::RgbImage::from_fn(1024, 683, |x, y| {
        image::Rgb([(x / 5) as u8, (y / 4) as u8, 90])
    })
    .save_with_format(&large, image::ImageFormat::Jpeg)
    .unwrap();
    let (say, words) = channel();
    let driver = Arc::new(Trickle {
        large,
        words: Mutex::new(words),
    });
    let id = image("a trickling NAS photo").hex();
    let copies = BTreeMap::from([(
        id.clone(),
        vec![copy(
            "helios-node:nas/uuid:p/2026/trickle.cr3",
            None,
            Presence::Present,
        )],
    )]);
    let (bus, facts) = crate::conformance::journaled();
    let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
    let service = Service::new(
        Arc::new(move |id: &ImageId| {
            Ok::<_, String>(copies.get(&id.hex()).cloned().unwrap_or_default())
        }),
        hooks,
        facts,
    );
    service.listen().unwrap();
    service.add_driver(driver).unwrap();
    let ask: Arc<helios_gui::thumbnails::Ask> =
        Arc::new(move |params| command::run(&service, command::GET, &params, "test"));
    let shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .bus(bus)
        .build();
    let cache = Arc::new(helios_thumbs::ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache),
        Arc::new(helios_gui::thumbnails::LayerSource::new(ask, None)),
    );
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.state_mut().load_layout().unwrap();
    h.settle();
    darkroom(&mut h, dir, &id);
    (h, loader, say, id)
}

/// Says `word` to the trickling driver, past the layer's coalescing of
/// its `coming` facts so that none is dropped.
fn trickle(say: &Sender<Word>, word: Word) {
    std::thread::sleep(
        helios_node_core::photo_access::service::COMING_EVERY + Duration::from_millis(50),
    );
    say.send(word).unwrap();
}

/// A photo whose 1024 px thumbnail comes slowly from its node: while its
/// size is not known, the busy pip; once it is, a ring in the download's
/// tone whose fraction is the bytes come over the total, named with it,
/// growing to full; gone once the thumbnail is drawn.
#[test]
fn the_loader_ring_fills_as_the_bytes_come() {
    use egui_pop::core::indicator::Tone;
    let dir = temp("trickle");
    let (mut h, _pool, say, id) = opening_trickle(&dir);
    frames_until(&mut h, "the 1024 px thumbnail asked", |_| {
        helios_gui::renditions::pending().sharpest(&id) == Some(Rendition::Thumb1024)
    });
    // Its size not known: the busy pip, never a guessed fraction.
    trickle(&say, Some((5_000, 0)));
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    std::thread::sleep(Duration::from_millis(100));
    h.step();
    let shown = loader(&h).unwrap();
    assert_eq!(shown.state, "busy", "{shown:?}");
    assert_eq!(shown.value, None);
    assert_eq!(
        shown.name.as_deref(),
        Some("Loading the full-resolution picture…")
    );
    // Its size known: the ring, the bytes come over the total.
    let fraction = |h: &Harness<'static, Shell>| loader(h).and_then(|r| r.value);
    trickle(&say, Some((50_000, 200_000)));
    frames_until(&mut h, "a quarter", |h| fraction(h) == Some(0.25));
    let shown = loader(&h).unwrap();
    assert_eq!(shown.state, "progress");
    assert_eq!(shown.tone, Tone::Info, "the download's tone");
    assert_eq!(
        shown.name.as_deref(),
        Some("Loading the full-resolution picture: downloading 25%")
    );
    trickle(&say, Some((150_000, 200_000)));
    frames_until(&mut h, "three quarters", |h| fraction(h) == Some(0.75));
    trickle(&say, Some((200_000, 200_000)));
    frames_until(&mut h, "full", |h| fraction(h) == Some(1.0));
    trickle(&say, None);
    frames_until(&mut h, "the 1024 px thumbnail drawn", |h| {
        h.state().viewport().stand_in().is_some()
    });
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    assert_eq!(helios_gui::renditions::pending().stage(&id), None);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A local raw developed for the viewer, its develop saying its stages:
/// the busy pip until the first is said, then the ring in the develop's
/// tone, its stages done over their number, named with them.
#[test]
fn the_loader_ring_advances_with_the_develop_stages() {
    use egui_pop::core::indicator::Tone;
    use helios_node_core::image_states::{Compute, Ready};
    let dir = temp("develop-stages");
    let id = image("a staged local raw").hex();
    let mut h = window(&dir);
    darkroom(&mut h, &dir, &id);
    let states = h.state().image_states().clone();
    let bundle = helios_gui::templates::find("helios.develop").expect("built in");
    let path = dir.join("photos/staged.nef");
    let key = helios_gui::warm::key(&id, &path, &bundle);
    // The develop's stages, said by the test: `Some(done)` of 2, `None`
    // ends it.
    let (say, words) = channel::<Option<u32>>();
    let words = Mutex::new(words);
    let (started, has_started) = channel();
    let started = Mutex::new(started);
    let photo = id.clone();
    let compute: Compute = Arc::new(move || {
        let _ = started.lock().unwrap().send(());
        while let Ok(Some(done)) = words.lock().unwrap().recv_timeout(Duration::from_secs(30)) {
            helios_gui::renditions::pending().step(&photo, done, 2);
        }
        let image = helios_core::Image::new(helios_core::Region::sized(4, 4), 3, vec![0.5; 48]);
        let mut graph = helios_core::Graph::new();
        let node = graph.add_source("source", image);
        Ok(Ready::new(helios_gui::warm::Decoded { graph, node }, 0))
    });
    let warming = states.clone();
    let warm_key = key.clone();
    std::thread::spawn(move || {
        let _ = warming.get_here(
            warm_key,
            helios_core::Priority::Prefetch,
            compute,
            Duration::from_mins(1),
        );
    });
    // The open joins the develop in flight, as in `developing`.
    has_started
        .recv_timeout(Duration::from_secs(30))
        .expect("the develop started");
    let opened = id.clone();
    let open = std::thread::spawn(move || {
        helios_gui::warm::open(&states, &opened, &path, &bundle).map(|_| ())
    });
    frames_until(&mut h, "the loader", |h| loader(h).is_some());
    assert_eq!(loader(&h).unwrap().state, "busy", "no stage said yet");
    let fraction = |h: &Harness<'static, Shell>| loader(h).and_then(|r| r.value);
    say.send(Some(0)).unwrap();
    frames_until(&mut h, "the ring, empty", |h| fraction(h) == Some(0.0));
    let shown = loader(&h).unwrap();
    assert_eq!(shown.state, "progress");
    assert_eq!(shown.tone, Tone::Accent, "the develop's tone");
    assert_eq!(
        shown.name.as_deref(),
        Some("Loading the full-resolution picture: developing 0/2")
    );
    say.send(Some(1)).unwrap();
    frames_until(&mut h, "half", |h| fraction(h) == Some(0.5));
    assert_eq!(
        loader(&h).unwrap().name.as_deref(),
        Some("Loading the full-resolution picture: developing 1/2")
    );
    say.send(None).unwrap();
    open.join().unwrap().expect("developed");
    frames_until(&mut h, "the loader gone", |h| loader(h).is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
