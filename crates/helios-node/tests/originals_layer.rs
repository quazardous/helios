//! Calibration, the workshops, the camera looks put at import and the
//! workflow source read each photo's original through the photo-access
//! layer (`photo_access::originals`): here the real layer service, with
//! the real local disk and volume drivers and a fake node driver
//! (`cloudy`), over a photo here, photos held only by `cloudy` and a photo
//! on Ann's card, not plugged in.
//!
//! - **Interactive** (calibration, a workshop's photo): a node-only photo
//!   is fetched, at most two at a time; the card's photo answers the
//!   layer's reason ("On Ann's card, unplugged").
//! - **Background or batch** (the camera looks at import, the workflow
//!   source): a node-only photo is never fetched, and is passed over with
//!   the layer's reason, as the card's is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use helios_core::{Bus, Message, Params, Value as Param};
use helios_node::workflow::extract::ImageSource;
use helios_node::workflow::library_source::LibraryPreviews;
use helios_node_core::calibrate::{self, Photo};
use helios_node_core::photo_access::drivers::{FileDriver, Places};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Layer, Limits, Offer, Rendition, ServeError, Service,
    Serving, Tier, background_original, originals,
};
use helios_node_core::workshops;
use helios_vault::storage::VolumeId;
use helios_vault::{Change, Changes, ImageId, Location, MemoryStore, Presence, Vault};
use serde_json::json;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-node-originals-layer-{name}-{}",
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

/// The node `cloudy`: it offers every remote copy and serves it as a file
/// written in `dir`, slowly, counting its serves and the most it ran at
/// once. Its own limit is wide, so only the consumers' bound holds them.
struct Cloudy {
    dir: PathBuf,
    served: AtomicUsize,
    running: AtomicUsize,
    most: AtomicUsize,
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

    fn serve(&self, offer: &Offer, _: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        self.served.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(150));
        let path = self.dir.join(format!("fetched-{}.jpg", offer.photo));
        std::fs::write(&path, b"fetched from cloudy").unwrap();
        self.running.fetch_sub(1, Ordering::SeqCst);
        Ok(Handle::Path { path })
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 16 }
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

/// A library of a photo here, `on_cloudy` photos held only by `cloudy`
/// and one on Ann's card, unplugged, with the real layer over their
/// copies.
struct Rig {
    vault: Vault<MemoryStore>,
    layer: Arc<Service>,
    cloudy: Arc<Cloudy>,
    here: (ImageId, PathBuf),
    on_cloudy: Vec<ImageId>,
    card: ImageId,
}

fn rig(name: &str, on_cloudy: usize) -> Rig {
    let dir = temp(name);
    let vault = Vault::new(MemoryStore::default());
    let mut copies = BTreeMap::new();
    let mut import = |stem: &str, located: Option<Location>| {
        let file = dir.join(format!("{stem}.jpg"));
        std::fs::write(&file, format!("photo {stem}")).unwrap();
        let id = vault.import_file(&file, 1).unwrap();
        let located =
            located.unwrap_or_else(|| copy(file.to_str().unwrap(), None, Presence::Present));
        copies.insert(id.hex(), vec![located]);
        (id, file)
    };
    let here = import("here", None);
    let on_cloudy: Vec<ImageId> = (0..on_cloudy)
        .map(|i| {
            let remote = format!("helios-node:nas/uuid:p/2026/b{i}.nef");
            import(
                &format!("cloudy-{i}"),
                Some(copy(&remote, None, Presence::Present)),
            )
            .0
        })
        .collect();
    let card = import(
        "card",
        Some(copy(
            "/media/ann/DCIM/c.nef",
            Some("uuid:card"),
            Presence::Offline,
        )),
    )
    .0;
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
    let cloudy = Arc::new(Cloudy {
        dir: dir.clone(),
        served: AtomicUsize::new(0),
        running: AtomicUsize::new(0),
        most: AtomicUsize::new(0),
    });
    layer.add_driver(cloudy.clone()).unwrap();
    Rig {
        vault,
        layer,
        cloudy,
        here,
        on_cloudy,
        card,
    }
}

impl Rig {
    fn served(&self) -> usize {
        self.cloudy.served.load(Ordering::SeqCst)
    }

    fn fetched(&self, id: &ImageId) -> PathBuf {
        self.cloudy.dir.join(format!("fetched-{}.jpg", id.hex()))
    }
}

/// Calibration's `auto` apply reads each photo's original to know its
/// camera and light: the node-only photo is fetched and read from the
/// fetched file; the card's refuses the apply with the layer's reason,
/// and nothing is written.
#[test]
fn calibration_fetches_a_node_s_original_and_says_why_a_card_s_cannot_come() {
    let rig = rig("calibrate", 1);
    let layer = Layer::new(Some(&rig.layer), "test");
    let read = Mutex::new(Vec::new());
    let photo_of = |path: &Path| {
        read.lock().unwrap().push(path.to_path_buf());
        Ok(Photo {
            camera: "nikon z 6".into(),
            light: Some([0.3457, 0.3585]),
        })
    };
    let apply = |id: &ImageId| {
        calibrate::apply_with(
            &rig.vault,
            &layer,
            &json!({ "images": [id.hex()], "profile": "auto" }),
            "user",
            10,
            &photo_of,
        )
    };
    let cloudy = rig.on_cloudy[0];
    // Read: no profile fits, past the read.
    let refused = apply(&cloudy).unwrap_err();
    assert_eq!(
        refused.key, "calibrate-auto-no-profile",
        "{}",
        refused.english
    );
    assert_eq!(*read.lock().unwrap(), vec![rig.fetched(&cloudy)]);
    assert_eq!(rig.served(), 1, "fetched once");
    let card = apply(&rig.card).unwrap_err();
    assert_eq!(card.key, "photo-reason-volume-unplugged");
    assert_eq!(card.english, "On Ann's card, unplugged");
    assert_eq!(
        read.lock().unwrap().len(),
        1,
        "the card's photo is not read"
    );
    // The photo here is read in place.
    let _ = apply(&rig.here.0);
    assert_eq!(read.lock().unwrap().last(), Some(&rig.here.1));
    assert_eq!(rig.served(), 1);
}

/// Calibration's offer names the file at hand and fetches nothing: the
/// node-only photo and the card's have none, each with its reason.
#[test]
fn calibration_s_offer_fetches_nothing_and_says_why_there_is_no_file() {
    let rig = rig("offer", 1);
    let layer = Layer::new(Some(&rig.layer), "test");
    let offer = |id: &ImageId| {
        calibrate::offer(
            &rig.vault,
            &layer,
            &json!({ "camera": "nikon z 6", "image": id.hex() }),
        )
        .unwrap()
    };
    let here = offer(&rig.here.0);
    assert_eq!(here["path"], json!(rig.here.1.to_string_lossy()));
    assert!(here.get("reason").is_none(), "{here}");
    let cloudy = offer(&rig.on_cloudy[0]);
    assert_eq!(cloudy["path"], serde_json::Value::Null);
    assert_eq!(cloudy["reason"]["english"], "On cloudy, not fetched yet");
    let card = offer(&rig.card);
    assert_eq!(card["path"], serde_json::Value::Null);
    assert_eq!(card["reason"]["english"], "On Ann's card, unplugged");
    assert_eq!(rig.served(), 0, "an offer fetches nothing");
}

/// A workshop run opens the photos someone chose: the node-only one is
/// fetched and its file answered; the card's answers no file and the
/// layer's reason, which the run reports.
#[test]
fn a_workshop_s_photo_is_fetched_from_its_node_or_says_why_not() {
    let rig = rig("workshop", 1);
    let layer = Layer::new(Some(&rig.layer), "test");
    let photo = |id: &ImageId| {
        workshops::run(
            &rig.vault,
            &layer,
            workshops::PHOTO,
            &json!({ "image": id.hex() }),
        )
        .unwrap()
    };
    let cloudy = rig.on_cloudy[0];
    let opened = photo(&cloudy);
    assert_eq!(opened["file"], json!(rig.fetched(&cloudy)));
    assert!(opened.get("reason").is_none(), "{opened}");
    assert_eq!(opened["name"], "cloudy-0.jpg", "{opened}");
    assert_eq!(rig.served(), 1);
    let card = photo(&rig.card);
    assert_eq!(card["file"], serde_json::Value::Null);
    let reason: Message = serde_json::from_value(card["reason"].clone()).unwrap();
    assert_eq!(reason.english, "On Ann's card, unplugged");
    assert_eq!(photo(&rig.here.0)["file"], json!(rig.here.1));
    assert_eq!(rig.served(), 1);
}

/// Four node-only photos asked at once by four interactive readers: at
/// most two are fetched at a time, and each gets its file.
#[test]
fn interactive_reads_fetch_two_originals_at_a_time() {
    let rig = rig("bound", 4);
    let files: Vec<PathBuf> = std::thread::scope(|s| {
        let runs: Vec<_> = rig
            .on_cloudy
            .iter()
            .map(|id| s.spawn(|| originals::fetch(&rig.layer, id, "test").unwrap()))
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let expected: Vec<PathBuf> = rig.on_cloudy.iter().map(|id| rig.fetched(id)).collect();
    assert_eq!(files, expected);
    assert_eq!(rig.served(), 4);
    let most = rig.cloudy.most.load(Ordering::SeqCst);
    assert!(
        (1..=originals::AT_ONCE).contains(&most),
        "{most} fetched at once"
    );
}

/// The camera looks put at import read the file at hand only: the photo
/// here gets its camera's look; the node-only photo is not fetched and
/// the card's is not read, neither gets one.
#[test]
fn the_camera_looks_at_import_read_only_the_files_at_hand() {
    let rig = rig("looks", 1);
    let tone = Params::new().with("tone", Param::List(vec![0.0, 0.0, 1.0, 1.0]));
    let doc = calibrate::look::defaults::document("Test cam", &Params::new(), &tone, 1, 0);
    rig.vault.set_look_default("test cam", Some(&doc)).unwrap();
    let mut changes = Changes {
        images: [rig.here.0, rig.on_cloudy[0], rig.card]
            .into_iter()
            .map(|image| Change {
                image,
                before: None,
                after: rig.vault.rows(&image).unwrap(),
            })
            .collect(),
        ..Changes::default()
    };
    let read = Mutex::new(Vec::new());
    let camera_of = |path: &Path| {
        read.lock().unwrap().push(path.to_path_buf());
        Some("test cam".to_string())
    };
    let original = |id: &ImageId| background_original(&rig.layer, id);
    let put =
        calibrate::look::default_on_import(&rig.vault, &mut changes, 5, &original, &camera_of)
            .unwrap();
    assert_eq!(put, 1);
    assert_eq!(*read.lock().unwrap(), vec![rig.here.1.clone()]);
    assert_eq!(rig.served(), 0, "nothing fetched");
}

/// An extract run is a batch: the photo here is sent; the node-only one
/// is not fetched and the card's not read, each row failing with the
/// layer's reason.
#[test]
fn the_workflow_source_sends_the_files_at_hand_and_says_why_not_the_others() {
    let rig = rig("workflow", 1);
    let source = LibraryPreviews::new(Some(rig.layer.clone()));
    let sent = source.image(&rig.here.0.hex()).unwrap();
    assert_eq!(sent.bytes, b"photo here");
    let Err(cloudy) = source.image(&rig.on_cloudy[0].hex()) else {
        panic!("a node-only photo is sent")
    };
    assert_eq!(cloudy, "On cloudy, not fetched for a background run");
    let Err(card) = source.image(&rig.card.hex()) else {
        panic!("a card's photo is sent")
    };
    assert_eq!(card, "On Ann's card, unplugged");
    source.said();
    assert_eq!(rig.served(), 0, "nothing fetched");
}
