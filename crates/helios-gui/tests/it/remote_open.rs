//! A photo whose file is on another node, opened full size: while its
//! original comes, the viewport says so over the photo ("Fetching from
//! cloudy… 42%", the icon's accessible name and tooltip), then the photo
//! is shown; its node offline, the viewport says "On cloudy, offline".
//! Nothing pops up.
//!
//! The fetch itself (the object link, the cache, its limit) is the
//! node-link driver's, tested in `helios-node-core`; here a source of the test's
//! own stands behind `remote_original::OriginalSource`, the seam the
//! desktop fills with its node's client (`NodeSource`, the node's
//! `photo.get`): the two-node fixture (an ssh stand-in, two
//! vaults) is not reachable from a kittest.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::host::Settle as _;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_pop::model::commands::Origin as PopOrigin;
use helios_core::ContentHash;
use helios_gui::contexts::{self, Opened};
use helios_gui::remote_original::{Fetch, OriginalSource};
use helios_node_core::photo_access::Reason;

/// Where a fetch is: its file, or why not (coming while it comes).
type Step = Result<PathBuf, Reason>;

/// Whether it still comes.
fn coming(step: &Step) -> bool {
    matches!(step, Err(Reason::Coming { .. }))
}
use helios_gui::{Shell, headless, helios_panels};
use helios_vault::ImageId;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-remote-open-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("photos")).unwrap();
    dir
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

/// The darkroom open on the photo being fetched.
fn darkroom(h: &mut Harness<'static, Shell>, dir: &Path, id: &str) {
    contexts::open(
        h.state().app().handle(),
        &Opened::File(dir.join("photo.png")),
        &PopOrigin::User,
    );
    h.state_mut().open_from_library(Some(id));
    h.settle();
}

/// A node `cloudy`: its original comes in two halves, the second once
/// the test says `go`; or the node is offline.
struct Cloudy {
    file: PathBuf,
    go: Mutex<Option<Receiver<()>>>,
    offline: bool,
}

impl OriginalSource for Cloudy {
    fn node(&self, _: &ImageId) -> Option<String> {
        Some("cloudy".into())
    }

    fn original(&self, _: &ImageId, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, String> {
        if self.offline {
            return Err("on cloudy, offline".into());
        }
        progress(42, 100);
        if let Some(go) = self.go.lock().unwrap().take() {
            let _ = go.recv_timeout(Duration::from_secs(30));
        }
        progress(100, 100);
        Ok(self.file.clone())
    }
}

fn cloudy(dir: &Path, offline: bool) -> (Arc<Cloudy>, Sender<()>) {
    let (go, wait) = channel();
    let source = Cloudy {
        file: dir.join("fetched.cr3"),
        go: Mutex::new(Some(wait)),
        offline,
    };
    (Arc::new(source), go)
}

/// Frames until the fetch is at `done` or past a deadline: where it is.
fn follow_until(
    h: &mut Harness<'static, Shell>,
    fetch: &mut Fetch,
    done: &dyn Fn(&Step, &Harness<'static, Shell>) -> bool,
) -> Step {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let step = fetch.follow(&h.ctx.clone(), &mut h.state().viewport_mut());
        h.step();
        if done(&step, h) || Instant::now() > deadline {
            return step;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

const ID: &str = "abababababababababababababababababababababababababababababababab";

fn image() -> ImageId {
    ImageId(ContentHash([0xab; 32]))
}

#[test]
fn a_photo_on_another_node_says_its_fetch_then_shows() {
    let dir = temp("fetch");
    let mut h = window(&dir);
    darkroom(&mut h, &dir, ID);
    let (source, go) = cloudy(&dir, false);
    let mut fetch = Fetch::start(source, ID, image());

    let progress = "Fetching from cloudy… 42%";
    let _ = follow_until(&mut h, &mut fetch, &|_, h| {
        h.query_all_by_label(progress).next().is_some()
    });
    // Two nodes say it: the notice's icon, and its bar with the value.
    let mut named: Vec<_> = h
        .query_all_by_label(progress)
        .map(|n| (n.accesskit_node().role(), n.accesskit_node().value()))
        .collect();
    named.sort_by_key(|(role, _)| format!("{role:?}"));
    assert_eq!(
        named,
        vec![
            (Role::Image, None),
            (Role::ProgressIndicator, Some("42%".to_string())),
        ],
        "the viewport says the fetch and how far it is"
    );
    assert!(
        h.state()
            .target_rect(helios_gui::viewport::NOTICE_TARGET)
            .is_ok()
    );

    go.send(()).unwrap();
    let step = follow_until(&mut h, &mut fetch, &|s, _| !coming(s));
    assert_eq!(step, Ok(dir.join("fetched.cr3")));
    // The desktop opens the file fetched (main.rs); here the viewport is
    // given an image of its own.
    let mut g = helios_core::Graph::new();
    let src = g.add_source(
        "source",
        helios_core::Image::from_fn(helios_core::Region::sized(64, 48), 4, |_, _, _| 0.5),
    );
    h.state_mut().set_view_source(g, src, "image").unwrap();
    for _ in 0..4 {
        h.step();
    }
    assert!(h.query_by_label_contains("Fetching from").is_none());
    assert!(h.query_by_label("No image").is_none(), "the photo is shown");
    assert!(h.state().target_rect("viewport.display").is_ok());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_photo_on_an_offline_node_says_so_in_place_of_the_image() {
    let dir = temp("offline");
    let mut h = window(&dir);
    darkroom(&mut h, &dir, ID);
    let (source, _go) = cloudy(&dir, true);
    let mut fetch = Fetch::start(source, ID, image());

    let step = follow_until(&mut h, &mut fetch, &|s, _| !coming(s));
    assert!(
        matches!(&step, Err(Reason::NodeOffline { node, .. }) if node == "cloudy"),
        "{step:?}"
    );
    h.settle();
    assert!(
        h.query_by_label("On cloudy, offline").is_some(),
        "the struck cloud over the photo, named by its reason"
    );
    assert!(h.query_by_label("No image").is_none());
    let notice = h.state().viewport().notice().cloned().unwrap();
    assert!(notice.greyed, "its thumbnail greyed behind");
    assert_eq!(notice.icon, "phosphor:cloud-slash", "a struck cloud");
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
