//! The grid's cells say where their thumbnails' fetches stand, as the
//! photo-access layer says it (`photo.pending`): a fetch held by a slow
//! node shows the queued symbol while another runs, the loading symbol
//! once it runs, and nothing once its thumbnail came; a fetch that failed
//! shows the failed symbol with its reason. Symbols of the icon registry,
//! their words in their tooltips: no text on screen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use helios_gui::cell_fetch::{Ask, Fetch, SHOW_AFTER};
use helios_gui::library::Entry;
use helios_gui::{Shell, headless, helios_panels};
use helios_node_core::photo_access::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Service,
    Serving, Tier, command,
};
use helios_thumbs::ThumbCache;
use helios_vault::{ImageId, Location, Presence};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-cell-fetch-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn jpeg(path: &Path) {
    image::RgbImage::from_fn(256, 192, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .save_with_format(path, image::ImageFormat::Jpeg)
        .unwrap();
}

/// A slow node: one fetch at a time, each held until the test lets one
/// through; then it hands the photo's thumbnail, or fails with `fails`.
struct Slow {
    dir: PathBuf,
    served: Mutex<Vec<String>>,
    gate: Mutex<usize>,
    open: Condvar,
    fails: Option<Reason>,
}

impl Slow {
    fn new(dir: &Path, fails: Option<Reason>) -> Arc<Self> {
        Arc::new(Self {
            dir: dir.to_path_buf(),
            served: Mutex::default(),
            gate: Mutex::new(0),
            open: Condvar::new(),
            fails,
        })
    }

    fn release(&self, n: usize) {
        *self.gate.lock().unwrap() += n;
        self.open.notify_all();
    }
}

impl Driver for Slow {
    fn id(&self) -> &'static str {
        "node"
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        copies
            .iter()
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
                available: Availability::Yes,
            })
            .collect()
    }

    fn serve(&self, offer: &Offer, _: Rendition, _: &Serving) -> Result<Handle, ServeError> {
        self.served.lock().unwrap().push(offer.photo.clone());
        let mut gate = self.gate.lock().unwrap();
        while *gate == 0 {
            gate = self.open.wait(gate).unwrap();
        }
        *gate -= 1;
        if let Some(reason) = &self.fails {
            return Err(ServeError::Failed(reason.clone()));
        }
        let path = self.dir.join(format!("{}.256.jpg", offer.photo));
        jpeg(&path);
        Ok(Handle::Path { path })
    }

    fn source(&self, _: &Offer) -> String {
        "cloudy".into()
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 1 }
    }
}

/// A grid of the photos `names`, each with one copy on the slow node,
/// its thumbnails asked of the layer as the desktop asks its node; and
/// the layer's `photo.pending`, as the poller asks it.
fn grid(
    dir: &Path,
    names: &[&str],
    node: Arc<Slow>,
) -> (
    Harness<'static, Shell>,
    helios_gui::thumbnails::Loader,
    Arc<Ask>,
    Vec<String>,
) {
    let copy = Location {
        path: PathBuf::from("helios-node:nas/uuid:p/2026/photo.jpg"),
        size: 0,
        modified: 0,
        last_verified: 0,
        volume: None,
        rel_path: None,
        presence: Presence::Present,
    };
    let hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus> =
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new());
    let service = Service::new(
        Arc::new(move |_| Ok(vec![copy.clone()])),
        hooks,
        Arc::new(helios_core::Bus::new()),
    );
    service.listen().unwrap();
    service.add_driver(node).unwrap();
    let ids: Vec<String> = names
        .iter()
        .map(|n| {
            ImageId(helios_core::ContentHash::of(
                format!("cell fetch {n}").as_bytes(),
            ))
            .hex()
        })
        .collect();
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(
        ids.iter()
            .zip(names)
            .map(|(id, n)| Entry {
                id: id.clone(),
                name: format!("{n}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    let asked = service.clone();
    let source = Arc::new(helios_gui::thumbnails::LayerSource::new(
        Arc::new(move |params| command::run(&asked, command::GET, &params, "test")),
        None,
    ));
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    let loader = helios_gui::thumbnails::start(&shell, Some(cache), source);
    let pending: Arc<Ask> =
        Arc::new(move |params| command::run(&service, command::PENDING, &params, "test"));
    let h = headless::harness(shell, vec2(1024.0, 700.0));
    (h, loader, pending, ids)
}

/// The fetch symbol photo `id`'s cell shows: its icon and its words.
fn fetch_mark(h: &Harness<'static, Shell>, id: &str) -> Option<(String, String)> {
    h.state()
        .library()
        .badge_marks_of(&h.ctx, id)
        .into_iter()
        .filter_map(|(icon, said)| Some((icon?, said)))
        .find(|(icon, _)| [Fetch::Queued.icon(), Fetch::Loading.icon()].contains(&icon.as_str()))
}

/// Frames, the layer asked each time as the poller asks it, until `done`,
/// at most 30 s.
fn until(
    h: &mut Harness<'static, Shell>,
    pending: &Ask,
    what: &str,
    done: &dyn Fn(&Harness<'static, Shell>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        helios_gui::cell_fetch::poll_once(pending);
        h.step();
        if done(h) {
            return;
        }
        assert!(Instant::now() < deadline, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_held_fetch_shows_queued_then_loading_then_nothing() {
    let dir = scratch("held");
    let node = Slow::new(&dir, None);
    let (mut h, loader, pending, ids) = grid(&dir, &["first", "second"], node.clone());
    // One runs on the node, the other waits its turn.
    until(&mut h, pending.as_ref(), "one served", &|_| {
        node.served.lock().unwrap().len() == 1
    });
    let running = node.served.lock().unwrap()[0].clone();
    let waiting = ids.iter().find(|id| **id != running).unwrap().clone();
    std::thread::sleep(SHOW_AFTER);
    until(
        &mut h,
        pending.as_ref(),
        "the queued and loading symbols",
        &|h| {
            fetch_mark(h, &waiting).is_some_and(|(icon, _)| icon == Fetch::Queued.icon())
                && fetch_mark(h, &running).is_some_and(|(icon, _)| icon == Fetch::Loading.icon())
        },
    );
    let (_, said) = fetch_mark(&h, &waiting).unwrap();
    assert!(said.starts_with("Waiting its turn"), "its tooltip: {said}");
    // The first comes: its cell shows no symbol (its batch's answer
    // waits on the other), and the second runs.
    node.release(1);
    until(
        &mut h,
        pending.as_ref(),
        "the first done, the second loading",
        &|h| {
            fetch_mark(h, &running).is_none()
                && fetch_mark(h, &waiting).is_some_and(|(icon, _)| icon == Fetch::Loading.icon())
        },
    );
    // The second comes: both thumbnails, no symbol.
    node.release(1);
    until(
        &mut h,
        pending.as_ref(),
        "both thumbnails, no symbol",
        &|h| {
            let library = h.state().library();
            ids.iter()
                .all(|id| library.has_thumbnail(id) && fetch_mark(h, id).is_none())
        },
    );
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_fetch_shows_the_failed_symbol_with_its_reason() {
    let dir = scratch("failed");
    let reason = Reason::FetchFailed {
        driver: "node".into(),
        detail: "the link to cloudy broke".into(),
    };
    let node = Slow::new(&dir, Some(reason.clone()));
    let (mut h, loader, pending, ids) = grid(&dir, &["broken"], node.clone());
    let id = ids[0].clone();
    until(&mut h, pending.as_ref(), "its fetch running", &|_| {
        node.served.lock().unwrap().len() == 1
    });
    node.release(1);
    until(&mut h, pending.as_ref(), "the failed symbol", &|h| {
        h.state().library().no_picture(&id).is_some()
    });
    let marks = h.state().library().badge_marks_of(&h.ctx, &id);
    let said = helios_gui::i18n::text(&h.ctx, helios_gui::no_picture::words(&reason));
    assert!(
        marks
            .iter()
            .any(|(icon, words)| icon.as_deref() == Some(reason.icon()) && *words == said),
        "the failed symbol, its reason in its tooltip ({said}): {marks:?}"
    );
    assert!(said.contains("the link to cloudy broke"), "{said}");
    assert!(fetch_mark(&h, &id).is_none(), "no fetch symbol: {marks:?}");
    drop(h);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}
