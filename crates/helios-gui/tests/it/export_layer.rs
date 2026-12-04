//! An export asks the photo-access layer for each photo's original
//! (`photo.get`), as the desktop asks its node: here the real layer
//! service runs behind the node's endpoint in the test's process, with
//! the real local disk and volume drivers and a fake node driver
//! (`cloudy`).
//!
//! - A photo here, one held only on `cloudy` and one on a card not
//!   plugged in: two files come out; the card's photo fails with the
//!   layer's reason, the others go on.
//! - Cancelling the batch while a photo comes from `cloudy` cancels its
//!   fetch: the node link stops, no part file is left, nothing written.
//! - Photos held only on `cloudy` are fetched two at a time at most.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use helios_core::jobs::Jobs;
use helios_core::{Bus, Engine, Image, Region};
use helios_export::Format;
use helios_export::batch::{Clash, Line, Settings, Summary};
use helios_gui::export::Exporter;
use helios_gui::export_originals::AT_ONCE;
use helios_gui::shell::ExportAsk;
use helios_inspect::client::Client;
use helios_node_core::endpoint::VaultService;
use helios_node_core::photo_access::drivers::{FileDriver, Places};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
    Serving, Tier,
};
use helios_vault::storage::VolumeId;
use helios_vault::{ImageId, Location, MemoryStore, Presence, Vault};

const LONG: Duration = Duration::from_mins(1);

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-export-layer-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["photos", "nas", "parts", "out"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    dir
}

/// A small picture written as a PNG file.
fn picture(path: &Path, shade: f32) {
    let image = Image::from_fn(Region::sized(24, 16), 4, |x, y, c| {
        if c == 3 {
            1.0
        } else {
            (shade + (x + y) as f32 / 200.0).min(1.0)
        }
    });
    let bytes = helios_export::encode(&image, &Format::Png { bits: 8 }).unwrap();
    std::fs::write(path, bytes).unwrap();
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

/// The node `cloudy`: it serves each photo's original from `nas/<id>.png`,
/// writing a part file first, as the node link does; held while the test
/// has not said `go`, cancelled when the layer says so.
struct Cloudy {
    dir: PathBuf,
    go: Mutex<Option<Receiver<()>>>,
    /// Told when a serve starts, its part file written.
    started: Mutex<Sender<String>>,
    /// How long each serve takes once released.
    takes: Duration,
    running: AtomicUsize,
    most: AtomicUsize,
    saw_cancel: AtomicBool,
}

impl Cloudy {
    fn new(dir: &Path, held: bool, takes: Duration) -> (Arc<Self>, Sender<()>, Receiver<String>) {
        let (go, wait) = channel();
        let (started, heard) = channel();
        let driver = Self {
            dir: dir.to_path_buf(),
            go: Mutex::new(held.then_some(wait)),
            started: Mutex::new(started),
            takes,
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
            saw_cancel: AtomicBool::new(false),
        };
        (Arc::new(driver), go, heard)
    }

    fn fetch(&self, photo: &str, job: &Serving) -> Result<Handle, ServeError> {
        let part = self.dir.join("parts").join(format!("{photo}.part"));
        std::fs::write(&part, b"the first bytes").unwrap();
        // Told once its part file exists: a test that heard `started`
        // finds it.
        let _ = self.started.lock().unwrap().send(photo.to_string());
        let held = self.go.lock().unwrap().take();
        let until = Instant::now() + LONG;
        loop {
            if job.is_cancelled() {
                self.saw_cancel.store(true, Ordering::SeqCst);
                let _ = std::fs::remove_file(&part);
                return Err(ServeError::Cancelled);
            }
            let released = held
                .as_ref()
                .is_none_or(|h| h.recv_timeout(Duration::from_millis(10)).is_ok());
            if released || Instant::now() > until {
                break;
            }
        }
        std::thread::sleep(self.takes);
        let _ = std::fs::remove_file(&part);
        Ok(Handle::Path {
            path: self.dir.join("nas").join(format!("{photo}.png")),
        })
    }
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
                renditions: Vec::new(),
                cost: Cost {
                    tier: Tier::LanNode,
                    first_byte_ms: 5,
                    bytes: 20_000_000,
                },
                available: Availability::Yes,
            })
            .collect()
    }

    fn serve(&self, offer: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError> {
        if !want.is_original() {
            return Err(ServeError::Failed(Reason::NoCopy));
        }
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let served = self.fetch(&offer.photo, job);
        self.running.fetch_sub(1, Ordering::SeqCst);
        served
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        // More than the export's bound: the bound measured is the export's.
        Limits { per_target: 8 }
    }
}

/// This machine's places: its disk, and Ann's card, not plugged in.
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

/// Where each photo of the test is.
enum At {
    Here,
    Cloudy,
    Card,
}

/// A library of photos (`name`, where it is), its node's endpoint running
/// the real layer with the local, volume and `cloudy` drivers, and an
/// exporter over it whose lines the test hears.
struct Rig {
    exporter: Exporter,
    jobs: Jobs,
    lines: Receiver<Line>,
    ids: Vec<ImageId>,
    out: PathBuf,
}

fn rig(dir: &Path, photos: &[(&str, At)], cloudy: Arc<Cloudy>, workers: usize) -> Rig {
    let bus = Arc::new(Bus::new());
    let vault = Arc::new(Vault::new(MemoryStore::default()).with_bus(bus.clone()));
    let mut copies = BTreeMap::new();
    let mut ids = Vec::new();
    for (i, (name, at)) in photos.iter().enumerate() {
        let file = dir.join("photos").join(format!("{name}.png"));
        picture(&file, i as f32 / 10.0);
        let id = vault.import_file(&file, 1).unwrap();
        let hex = id.hex();
        let here = copy(file.to_str().unwrap(), None, Presence::Present);
        let located = match at {
            At::Here => here,
            At::Cloudy => {
                std::fs::copy(&file, dir.join("nas").join(format!("{hex}.png"))).unwrap();
                copy(
                    &format!("helios-node:nas/uuid:p/2026/{name}.png"),
                    None,
                    Presence::Present,
                )
            }
            At::Card => copy(
                &format!("/media/ann/DCIM/{name}.png"),
                Some("uuid:card"),
                Presence::Offline,
            ),
        };
        copies.insert(hex, vec![located]);
        ids.push(id);
    }
    let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
    let layer = Service::new(
        Arc::new(move |id: &ImageId| {
            Ok::<_, String>(copies.get(&id.hex()).cloned().unwrap_or_default())
        }),
        hooks,
        Arc::new(Bus::new()),
    );
    layer.listen().unwrap();
    layer
        .add_driver(Arc::new(FileDriver::local(Arc::new(Card), None)))
        .unwrap();
    layer
        .add_driver(Arc::new(FileDriver::volume(Arc::new(Card), None)))
        .unwrap();
    layer.add_driver(cloudy).unwrap();
    let jobs = Jobs::new(bus.clone());
    let node = VaultService::new(vault, bus, jobs.clone(), "test").with_photos(layer);
    let node = Arc::new(Client::in_process(Arc::new(node)));
    let (said, lines) = channel();
    let exporter = Exporter::with_engine(
        node,
        jobs.clone(),
        said,
        || {},
        workers,
        Arc::new(Engine::new(Arc::new(Bus::new()))),
    );
    Rig {
        exporter,
        jobs,
        lines,
        ids,
        out: dir.join("out"),
    }
}

impl Rig {
    /// Exports every photo as PNG: the batch's job id.
    fn export(&self) -> String {
        let ask = ExportAsk {
            images: self.ids.iter().map(ImageId::hex).collect(),
            settings: Settings {
                output: Format::Png { bits: 8 }.into(),
                folder: self.out.clone(),
                pattern: "{stem}".into(),
                clash: Clash::default(),
            },
            open_label: "Open folder".into(),
            origin: None,
        };
        self.exporter
            .run(&helios_template::workspace::blank(), &ask)
            .unwrap()
    }

    /// The failures said, then how the batch ended.
    fn ended(&self) -> (Vec<(String, String)>, Summary) {
        let mut failed = Vec::new();
        loop {
            match self.lines.recv_timeout(LONG).expect("the batch ends") {
                Line::Failed { item, error, .. } => failed.push((item, error)),
                Line::Ended(summary) => return (failed, summary),
            }
        }
    }

    fn written(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// A photo here, one held only on `cloudy` and one on Ann's card, not
/// plugged in: the first two are exported (the second fetched through
/// the layer), the third fails with the layer's reason, said per item.
#[test]
fn a_photo_here_one_on_a_node_and_one_on_an_unplugged_card_export_two_files() {
    let dir = temp("mix");
    let (cloudy, _go, _) = Cloudy::new(&dir, false, Duration::ZERO);
    let rig = rig(
        &dir,
        &[("a", At::Here), ("b", At::Cloudy), ("c", At::Card)],
        cloudy.clone(),
        2,
    );
    rig.export();
    let (failed, summary) = rig.ended();
    assert_eq!(rig.written(), ["a.png", "b.png"], "{failed:?}");
    assert_eq!(
        failed,
        [(
            rig.ids[2].hex()[..12].to_string(),
            "On Ann's card, unplugged".to_string()
        )],
        "the card's photo fails with the layer's reason"
    );
    assert_eq!((summary.written.len(), summary.failed), (2, 1));
    assert!(!summary.interrupted);
    assert_eq!(cloudy.most.load(Ordering::SeqCst), 1, "b came from cloudy");
    assert!(rig.exporter.wait(LONG));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The batch cancelled while a photo comes from `cloudy`: the layer's
/// fetch is cancelled with it, the node link leaves no part file, and
/// nothing is written; the batch ends cancelled.
#[test]
fn cancelling_an_export_stops_the_node_fetch_and_leaves_no_part_file() {
    let dir = temp("cancel");
    let (cloudy, _go, started) = Cloudy::new(&dir, true, Duration::ZERO);
    let rig = rig(&dir, &[("b", At::Cloudy)], cloudy.clone(), 1);
    let batch = rig.export();
    started
        .recv_timeout(LONG)
        .expect("the fetch from cloudy starts");
    assert!(
        dir.join("parts").read_dir().unwrap().next().is_some(),
        "its part file is being written"
    );
    rig.jobs.cancel(&batch).unwrap();
    let (failed, summary) = rig.ended();
    assert!(failed.is_empty(), "{failed:?}");
    assert!(summary.interrupted, "{summary:?}");
    assert_eq!(summary.cancelled, 1, "{summary:?}");
    // The layer's fetch ends on its own thread, soon after.
    let deadline = Instant::now() + LONG;
    while !cloudy.saw_cancel.load(Ordering::SeqCst) || cloudy.running.load(Ordering::SeqCst) > 0 {
        assert!(Instant::now() < deadline, "the node fetch was cancelled");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        dir.join("parts").read_dir().unwrap().next().is_none(),
        "no part file left"
    );
    assert!(rig.written().is_empty(), "nothing written");
    assert!(rig.exporter.wait(LONG));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Photos held only on `cloudy`, exported on four workers: their
/// originals are fetched two at a time at most, every one exported.
#[test]
fn photos_on_a_node_are_fetched_two_at_a_time() {
    let dir = temp("bound");
    let (cloudy, _go, _) = Cloudy::new(&dir, false, Duration::from_millis(150));
    let rig = rig(
        &dir,
        &[
            ("b1", At::Cloudy),
            ("b2", At::Cloudy),
            ("b3", At::Cloudy),
            ("b4", At::Cloudy),
        ],
        cloudy.clone(),
        4,
    );
    rig.export();
    let (failed, summary) = rig.ended();
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(summary.written.len(), 4);
    let most = cloudy.most.load(Ordering::SeqCst);
    assert!(
        (1..=AT_ONCE).contains(&most),
        "{most} fetches at once, {AT_ONCE} at most"
    );
    assert!(rig.exporter.wait(LONG));
    let _ = std::fs::remove_dir_all(&dir);
}
