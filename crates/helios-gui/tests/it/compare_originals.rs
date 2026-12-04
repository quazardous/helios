//! Compare's head renders and the versions strips ask the photo-access
//! layer for the photo's original (`photo.get`), as the desktop asks its
//! node: here the real layer service runs in the test's process, with a
//! fake node driver (`cloudy`) and the real file drivers (this machine's
//! disk, a card not plugged in).
//!
//! - A raw held only on `cloudy`, compared: its pane draws the 1024 px
//!   thumbnail the node renders, "Fetching from cloudy…" over it, while
//!   the original comes; then its head render runs from the original.
//! - A raw on an offline node, compared: the pane and the grid's cell
//!   say so by name, nothing fetched.
//! - A raw on an unplugged card, compared: the pane says the layer's
//!   reason by name and symbol, no error note, no render asked again.
//! - The versions strip: a photo at hand renders at once from the file
//!   the layer gives; a node-only one renders all its versions from one
//!   fetch of its original.
//! - Fetches from other nodes are bounded: two at a time, a few photos
//!   waiting, the oldest set aside past that.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use helios_core::ContentHash;
use helios_gui::compare_originals::{AT_ONCE, Originals, QUEUED_MAX, Ready};
use helios_gui::library::Entry;
use helios_gui::remote_original::{Located, NodeSource, OriginalSource};
use helios_gui::thumbnails::{Ask, LayerSource};
use helios_gui::{Shell, headless, helios_panels};
use helios_node_core::photo_access::drivers::{FileDriver, Places};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
    Serving, Tier, command,
};
use helios_thumbs::ThumbCache;
use helios_vault::storage::VolumeId;
use helios_vault::{ImageId, Location, Presence};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-compare-originals-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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

/// A place on `cloudy`, as the library knows a node-only photo's file.
fn on_cloudy(name: &str) -> String {
    format!("helios-node:nas/uuid:p/2026/{name}")
}

/// A JPEG of a plain picture, `w` × `h`.
fn jpeg(path: &Path, w: u32, h: u32) {
    image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x / 5) as u8, (y / 4) as u8, 90]))
        .save_with_format(path, image::ImageFormat::Jpeg)
        .unwrap();
}

/// The node `cloudy`: its thumbnails served at once (the 1024 px one it
/// renders at the source), its originals once the test says `go` (each
/// at `dir/<photo>.nef`).
struct Cloudy {
    large: PathBuf,
    dir: PathBuf,
    go: Mutex<Option<Receiver<()>>>,
    /// The renditions served, in order.
    served: Mutex<Vec<Rendition>>,
    /// Not reached: every offer says so.
    offline: bool,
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
                renditions: vec![Rendition::Thumb256, Rendition::Thumb1024],
                cost: Cost {
                    tier: Tier::LanNode,
                    first_byte_ms: 5,
                    bytes: 20_000_000,
                },
                available: if self.offline {
                    Availability::No {
                        reason: Reason::NodeOffline {
                            node: "cloudy".into(),
                            since: None,
                        },
                    }
                } else {
                    Availability::Yes
                },
            })
            .collect()
    }

    fn serve(&self, offer: &Offer, want: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        self.served.lock().unwrap().push(want);
        match want {
            Rendition::Thumb256 | Rendition::Thumb1024 => Ok(Handle::Path {
                path: self.large.clone(),
            }),
            Rendition::Original => {
                let go = self.go.lock().unwrap().take();
                if let Some(go) = go {
                    let _ = go.recv_timeout(Duration::from_secs(30));
                }
                Ok(Handle::Path {
                    path: self.dir.join(format!("{}.nef", offer.photo)),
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
    let large = dir.join("nas.1024.jpg");
    jpeg(&large, 1024, 683);
    let (go, wait) = channel();
    let driver = Cloudy {
        large,
        dir: dir.to_path_buf(),
        go: Mutex::new(Some(wait)),
        served: Mutex::default(),
        offline: false,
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

/// The layer in this process over the photos' `copies` and `drivers`:
/// `photo.get` asked as the desktop asks its node.
fn layer(copies: BTreeMap<String, Vec<Location>>, drivers: Vec<Arc<dyn Driver>>) -> Arc<Ask> {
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
    Arc::new(move |params| command::run(&service, command::GET, &params, "test"))
}

/// A window comparing `photo` (named `name`, its file known at `file`),
/// its thumbnails read by a pool asking the layer behind `ask`.
fn compare(
    dir: &Path,
    photo: &str,
    name: &str,
    file: &str,
    ask: &Arc<Ask>,
) -> (Harness<'static, Shell>, helios_gui::thumbnails::Loader) {
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(vec![Entry {
        id: photo.into(),
        name: name.into(),
        ..Entry::default()
    }]);
    shell.set_image_files([(photo.to_string(), PathBuf::from(file))]);
    shell.library_mut().select_ids(&[photo.to_string()]);
    let loader = helios_gui::thumbnails::start(
        &shell,
        Some(cache),
        Arc::new(LayerSource::new(ask.clone(), None)),
    );
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.state_mut()
        .run(
            "helios.compare.focus",
            serde_json::Value::Null,
            helios_shell::commands::Origin::User,
        )
        .expect("the Compare panel");
    (h, loader)
}

/// Frames, Compare's originals followed at each (as the desktop does,
/// `render_compare`), until `done` holds of what they made ready, at
/// most 30 s; all the renders made ready on the way.
fn until(
    h: &mut Harness<'static, Shell>,
    originals: &mut Originals,
    what: &str,
    done: &dyn Fn(&Harness<'static, Shell>, &Ready) -> bool,
) -> Ready {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut all = Ready::default();
    loop {
        let ready = originals.follow(&mut h.state().library_mut());
        all.heads.extend(ready.heads);
        all.versions.extend(ready.versions);
        all.busy = ready.busy;
        h.step();
        if done(h, &all) {
            return all;
        }
        assert!(Instant::now() < deadline, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A raw held only on `cloudy`, compared: the layer's 1024 px thumbnail
/// is drawn with "Fetching from cloudy…" over it while the original is
/// held back; then the head render is asked from the original's file.
#[test]
fn a_node_only_raw_in_compare_shows_its_large_thumbnail_then_renders_its_original() {
    let dir = temp("node");
    let photo = image("a NAS raw").hex();
    let (driver, go) = cloudy(&dir);
    let ask = layer(
        BTreeMap::from([(
            photo.clone(),
            vec![copy(&on_cloudy("nas.nef"), None, Presence::Present)],
        )]),
        vec![driver.clone()],
    );
    let (mut h, loader) = compare(&dir, &photo, "nas.nef", &on_cloudy("nas.nef"), &ask);
    let mut originals = Originals::new(Arc::new(NodeSource::of_ask(ask, 20.0)));
    let early = until(&mut h, &mut originals, "the large thumbnail", &|h, _| {
        h.state().library().large_thumbnail(&photo).is_some()
            && h.query_all_by_label_contains("Fetching from cloudy")
                .next()
                .is_some()
    });
    assert!(early.heads.is_empty(), "no render before the original");
    assert!(early.busy, "the original still on its way");
    assert_eq!(
        h.state().library().large_thumbnail(&photo),
        Some([1024, 683]),
        "the node's 1024 px thumbnail, not a placeholder"
    );
    assert_eq!(
        h.state().library().no_picture(&photo),
        Some(&Reason::Coming {
            from: "cloudy".into(),
            done: 0,
            total: 0
        })
    );
    go.send(()).unwrap();
    let late = until(&mut h, &mut originals, "the head render", &|_, r| {
        !r.heads.is_empty()
    });
    let (id, size, file) = &late.heads[0];
    assert_eq!(id, &photo);
    assert!(*size >= 256);
    assert_eq!(file, &dir.join(format!("{photo}.nef")), "its original");
    assert_eq!(
        h.state().library().no_picture(&photo),
        None,
        "no reason left"
    );
    let served = driver.served.lock().unwrap().clone();
    let at = |r| served.iter().position(|s| *s == r);
    assert!(
        at(Rendition::Thumb1024) < at(Rendition::Original) && at(Rendition::Original).is_some(),
        "its 1024 px thumbnail first: {served:?}"
    );
    assert!(h.state().library().notes.is_empty(), "no error note");
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A raw held only on `cloudy`, offline, compared: the pane and the
/// grid's cell say so, by name; nothing is fetched.
#[test]
fn a_node_only_raw_on_an_offline_node_says_so_in_compare() {
    let dir = temp("offline");
    let photo = image("an offline NAS raw").hex();
    let (driver, _go) = cloudy(&dir);
    let driver = Arc::new(Cloudy {
        large: driver.large.clone(),
        dir: dir.clone(),
        go: Mutex::default(),
        served: Mutex::default(),
        offline: true,
    });
    let ask = layer(
        BTreeMap::from([(
            photo.clone(),
            vec![copy(&on_cloudy("nas.nef"), None, Presence::Present)],
        )]),
        vec![driver.clone()],
    );
    let (mut h, loader) = compare(&dir, &photo, "nas.nef", &on_cloudy("nas.nef"), &ask);
    let mut originals = Originals::new(Arc::new(NodeSource::of_ask(ask, 20.0)));
    until(&mut h, &mut originals, "the offline reason", &|h, _| {
        h.query_by_label("On cloudy, offline").is_some()
    });
    assert!(matches!(
        h.state().library().no_picture(&photo),
        Some(Reason::NodeOffline { node, .. }) if node == "cloudy"
    ));
    let badges = h.state().library().badge_marks_of(&h.ctx, &photo);
    assert!(
        badges.iter().any(|(icon, said)| icon.as_deref()
            == Some(
                Reason::NodeOffline {
                    node: String::new(),
                    since: None
                }
                .icon()
            )
            && said == "On cloudy, offline"),
        "the grid's cell says it too: {badges:?}"
    );
    assert!(driver.served.lock().unwrap().is_empty(), "nothing fetched");
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A raw whose one copy is on a card not plugged in, compared: the pane
/// says the layer's reason (`photo-reason-*`) by name and symbol, no
/// error note, and its render is not asked again each frame.
#[test]
fn an_unplugged_card_raw_in_compare_says_the_layer_s_reason() {
    let dir = temp("card");
    let photo = image("a card raw").hex();
    let file = "/media/card/DCIM/a.nef";
    let ask = layer(
        BTreeMap::from([(
            photo.clone(),
            vec![copy(file, Some("uuid:card"), Presence::Offline)],
        )]),
        vec![Arc::new(FileDriver::volume(Arc::new(Card), None))],
    );
    let (mut h, loader) = compare(&dir, &photo, "a.nef", file, &ask);
    let source = Arc::new(Counting {
        inner: Arc::new(NodeSource::of_ask(ask, 20.0)),
        located: Mutex::default(),
    });
    let mut originals = Originals::new(source.clone());
    let ready = until(&mut h, &mut originals, "the card's reason", &|h, _| {
        h.state().library().no_picture(&photo).is_some()
            && h.query_by_label("On Ann's card, unplugged").is_some()
    });
    // Frames on: its render is not asked again.
    for _ in 0..5 {
        let more = originals.follow(&mut h.state().library_mut());
        assert!(more.heads.is_empty());
        h.step();
    }
    assert!(ready.heads.is_empty(), "nothing to render");
    assert_eq!(
        h.state().library().no_picture(&photo),
        Some(&Reason::VolumeUnplugged {
            volume: "Ann's card".into()
        })
    );
    assert_eq!(
        source.located.lock().unwrap().len(),
        1,
        "its original asked once, not again each frame"
    );
    assert!(h.state().library().notes.is_empty(), "no error note");
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The versions strip: the photo on this machine's disk renders its
/// version at once from the file the layer gives; the node-only one's
/// two versions wait for one fetch of its original, then both render
/// from it.
#[test]
fn the_versions_strip_renders_from_the_layer_s_original() {
    let dir = temp("versions");
    let here = dir.join("here.nef");
    std::fs::write(&here, b"a raw here").unwrap();
    let (local, nas) = (image("here").hex(), image("on cloudy").hex());
    let (driver, go) = cloudy(&dir);
    let ask = layer(
        BTreeMap::from([
            (
                local.clone(),
                vec![copy(here.to_str().unwrap(), None, Presence::Present)],
            ),
            (
                nas.clone(),
                vec![copy(&on_cloudy("nas.nef"), None, Presence::Present)],
            ),
        ]),
        vec![
            Arc::new(FileDriver::local(Arc::new(Disk), None)),
            driver.clone(),
        ],
    );
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_image_files([
        (local.clone(), here.clone()),
        (nas.clone(), PathBuf::from(on_cloudy("nas.nef"))),
    ]);
    let source = Arc::new(Counting {
        inner: Arc::new(NodeSource::of_ask(ask, 20.0)),
        located: Mutex::default(),
    });
    let mut originals = Originals::new(source.clone());
    {
        let mut library = shell.library_mut();
        library.ask_version_render(&local, "v1", 64);
        library.ask_version_render(&nas, "v1", 64);
        library.ask_version_render(&nas, "v2", 64);
    }
    let first = originals.follow(&mut shell.library_mut());
    let jobs: Vec<_> = first
        .versions
        .iter()
        .map(|j| (j.id.clone(), j.version.clone(), j.path.clone()))
        .collect();
    assert_eq!(jobs, vec![(local.clone(), "v1".to_string(), here.clone())]);
    assert!(first.busy, "the node-only one is on its way");
    go.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut nas_jobs = Vec::new();
    while nas_jobs.len() < 2 {
        let ready = originals.follow(&mut shell.library_mut());
        nas_jobs.extend(ready.versions);
        assert!(Instant::now() < deadline, "its versions within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut got: Vec<_> = nas_jobs
        .iter()
        .map(|j| (j.id.clone(), j.version.clone(), j.path.clone()))
        .collect();
    got.sort();
    let original = dir.join(format!("{nas}.nef"));
    assert_eq!(
        got,
        vec![
            (nas.clone(), "v1".into(), original.clone()),
            (nas.clone(), "v2".into(), original),
        ]
    );
    let asked: Vec<ImageId> = source.located.lock().unwrap().clone();
    assert_eq!(
        asked.iter().filter(|p| p.hex() == nas).count(),
        1,
        "one ask of its original for both versions: {asked:?}"
    );
    assert!(
        driver.served.lock().unwrap().contains(&Rendition::Original),
        "fetched from cloudy"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A source counting the photos whose original was asked.
struct Counting {
    inner: Arc<NodeSource>,
    located: Mutex<Vec<ImageId>>,
}

impl OriginalSource for Counting {
    fn original(
        &self,
        photo: &ImageId,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, String> {
        self.inner.original(photo, progress)
    }

    fn locate(&self, photo: &ImageId) -> Located {
        self.located.lock().unwrap().push(*photo);
        self.inner.locate(photo)
    }

    fn large(&self, photo: &ImageId) -> Result<PathBuf, String> {
        self.inner.large(photo)
    }

    fn node(&self, photo: &ImageId) -> Option<String> {
        self.inner.node(photo)
    }
}

/// Many node-only photos' versions asked at once (a grid of version
/// cells): two originals are asked of the layer at a time, a few photos
/// wait, the oldest past that are set aside, asked again only if drawn
/// again. No unbounded fetch from the node.
#[test]
fn fetches_of_originals_from_a_node_are_bounded() {
    let dir = temp("bounded");
    let (driver, _go) = cloudy(&dir);
    let photos: Vec<String> = (0..AT_ONCE + QUEUED_MAX + 3)
        .map(|i| image(&format!("nas {i}")).hex())
        .collect();
    let copies = photos
        .iter()
        .map(|p| {
            let place = on_cloudy(&format!("{p}.nef"));
            (p.clone(), vec![copy(&place, None, Presence::Present)])
        })
        .collect();
    let ask = layer(copies, vec![driver]);
    let source = Arc::new(Counting {
        inner: Arc::new(NodeSource::of_ask(ask, 20.0)),
        located: Mutex::default(),
    });
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_image_files(
        photos
            .iter()
            .map(|p| (p.clone(), PathBuf::from(on_cloudy(&format!("{p}.nef"))))),
    );
    let mut originals = Originals::new(source.clone());
    for p in &photos {
        shell.library_mut().ask_version_render(p, "v1", 64);
    }
    let ready = originals.follow(&mut shell.library_mut());
    assert!(ready.versions.is_empty() && ready.busy);
    assert_eq!(
        source.located.lock().unwrap().len(),
        AT_ONCE,
        "two originals asked at a time"
    );
    // The oldest past the queue were set aside: drawn again, asked again;
    // those waiting are still on their way.
    let mut library = shell.library_mut();
    for p in &photos {
        library.ask_version_render(p, "v1", 64);
    }
    let again: Vec<String> = library
        .take_version_requests()
        .into_iter()
        .map(|(p, _, _)| p)
        .collect();
    let set_aside = photos.len() - AT_ONCE - QUEUED_MAX;
    assert_eq!(again, photos[AT_ONCE..AT_ONCE + set_aside].to_vec());
    drop(library);
    let _ = std::fs::remove_dir_all(&dir);
}
