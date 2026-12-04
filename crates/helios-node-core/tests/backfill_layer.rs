//! The culling and capture backfills read each photo's original through
//! the photo-access layer (`photo_access::background_original`): here the
//! real layer service, with the real local disk and volume drivers and a
//! fake node driver (`cloudy`).
//!
//! - A photo here is read from its file.
//! - A photo held only on `cloudy` is not fetched for a background run:
//!   the node driver is never asked to serve, and the run's log says why
//!   once.
//! - A photo on a card not plugged in is passed over with the layer's
//!   reason ("On Ann's card, unplugged"), said once in the run's log.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use helios_core::Bus;
use helios_core::jobs::{self, Jobs};
use helios_library::capture::{self, Reader};
use helios_library::cull::{self, Measurer};
use helios_library::signals::Signals;
use helios_node_core::photo_access::drivers::{FileDriver, Places};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
    Serving, Tier, background_original,
};
use helios_vault::storage::VolumeId;
use helios_vault::{ImageId, Location, MemoryStore, Presence, Vault};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-node-backfill-layer-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

/// The node `cloudy`: it offers every remote copy and counts the serves
/// it is asked for, which a background run never asks.
#[derive(Default)]
struct Cloudy {
    served: AtomicUsize,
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

    fn serve(&self, _: &Offer, _: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        self.served.fetch_add(1, Ordering::SeqCst);
        Err(ServeError::Failed(Reason::NoCopy))
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 2 }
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

/// A library of three photos (one here, one only on `cloudy`, one on
/// Ann's card, unplugged) and the real layer over their copies.
struct Rig {
    vault: Vault<MemoryStore>,
    layer: Arc<Service>,
    cloudy: Arc<Cloudy>,
    here: PathBuf,
    bus: Arc<Bus>,
}

fn rig(name: &str) -> Rig {
    let dir = temp(name);
    let bus = Arc::new(Bus::new());
    let vault = Vault::new(MemoryStore::default()).with_bus(bus.clone());
    let mut copies = BTreeMap::new();
    let mut here = PathBuf::new();
    for (i, at) in ["here", "cloudy", "card"].into_iter().enumerate() {
        let file = dir.join(format!("{at}.jpg"));
        std::fs::write(&file, format!("photo {i}")).unwrap();
        let id = vault.import_file(&file, 1).unwrap();
        let located = match at {
            "here" => {
                here.clone_from(&file);
                copy(file.to_str().unwrap(), None, Presence::Present)
            }
            "cloudy" => copy("helios-node:nas/uuid:p/2026/b.nef", None, Presence::Present),
            _ => copy(
                "/media/ann/DCIM/c.nef",
                Some("uuid:card"),
                Presence::Offline,
            ),
        };
        copies.insert(id.hex(), vec![located]);
    }
    let hooks: Arc<dyn bus_contract::Bus> = Arc::new(egui_pop_hooks::Kernel::new());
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
    let cloudy = Arc::new(Cloudy::default());
    layer.add_driver(cloudy.clone()).unwrap();
    Rig {
        vault,
        layer,
        cloudy,
        here,
        bus,
    }
}

/// The lines the jobs on `bus` logged so far.
fn logged(heard: &std::sync::mpsc::Receiver<helios_core::Envelope>) -> Vec<String> {
    heard
        .try_iter()
        .filter(|e| e.kind == jobs::LOG)
        .filter_map(|e| e.payload["text"].as_str().map(str::to_string))
        .collect()
}

/// A cull measurer noting the files it reads.
#[derive(Default)]
struct Noting(Mutex<Vec<PathBuf>>);

impl Measurer for Noting {
    fn measure(&self, path: &Path) -> Result<Signals, String> {
        self.0.lock().unwrap().push(path.to_path_buf());
        Ok(Signals::default())
    }
}

impl Reader for Noting {
    fn read(&self, path: &Path) -> Result<helios_vault::capture::Capture, String> {
        self.0.lock().unwrap().push(path.to_path_buf());
        Ok(helios_vault::capture::Capture::default())
    }
}

#[test]
fn cull_measures_the_photo_here_and_says_why_it_passed_the_others() {
    let rig = rig("cull");
    for id in rig.vault.images().unwrap() {
        rig.vault.set_signals(&id.id, None).unwrap();
    }
    let heard = rig.bus.subscribe();
    let noting = Noting::default();
    let original = |id: &ImageId| background_original(&rig.layer, id);
    let done = cull::backfill(
        &rig.vault,
        &Jobs::new(rig.bus.clone()),
        &noting,
        &original,
        None,
    )
    .unwrap();
    assert_eq!((done.measured, done.missing), (1, 2), "{done:?}");
    assert_eq!(*noting.0.lock().unwrap(), vec![rig.here.clone()]);
    assert_eq!(
        rig.cloudy.served.load(Ordering::SeqCst),
        0,
        "nothing fetched"
    );
    let lines = logged(&heard);
    for said in [
        "not measured, On Ann's card, unplugged: 1 photo",
        "not measured, On cloudy, not fetched for a background run: 1 photo",
    ] {
        assert!(lines.iter().any(|l| l == said), "{said:?} in {lines:?}");
    }
}

#[test]
fn capture_reads_the_photo_here_and_keeps_the_others_from_the_catalogue() {
    let rig = rig("capture");
    let heard = rig.bus.subscribe();
    let noting = Noting::default();
    let original = |id: &ImageId| background_original(&rig.layer, id);
    let done = capture::backfill(
        &rig.vault,
        &Jobs::new(rig.bus.clone()),
        &noting,
        &original,
        None,
    )
    .unwrap();
    assert_eq!((done.read, done.kept), (1, 2), "{done:?}");
    assert_eq!(*noting.0.lock().unwrap(), vec![rig.here.clone()]);
    assert_eq!(
        rig.cloudy.served.load(Ordering::SeqCst),
        0,
        "nothing fetched"
    );
    let lines = logged(&heard);
    for said in [
        "not read from a file, On Ann's card, unplugged: 1 photo",
        "not read from a file, On cloudy, not fetched for a background run: 1 photo",
    ] {
        assert!(lines.iter().any(|l| l == said), "{said:?} in {lines:?}");
    }
}

/// The layer's answer for each photo of the rig, as a background run
/// reads it: the file here, the card's reason, and the node not fetched.
#[test]
fn a_background_original_is_a_file_at_hand_or_the_layers_words() {
    let rig = rig("words");
    let mut said: Vec<Result<PathBuf, String>> = rig
        .vault
        .images()
        .unwrap()
        .iter()
        .map(|i| background_original(&rig.layer, &i.id))
        .collect();
    said.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(
        said,
        vec![
            Err("On Ann's card, unplugged".to_string()),
            Err("On cloudy, not fetched for a background run".to_string()),
            Ok(rig.here.clone()),
        ]
    );
}
