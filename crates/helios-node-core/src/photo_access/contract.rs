//! The driver contract suite: what every [`Driver`] must hold to (the
//! design note, section 4.1). Each driver's tests build a [`Fixture`]
//! (a photo, one copy the driver can reach and one it cannot) and call
//! [`check`]; the suite runs the same checks for all of them:
//!
//! - a copy that is not available is never served;
//! - a cancel stops the transfer and leaves no part file;
//! - the bytes served match the photo's id, which is their BLAKE3;
//! - the asking thread is never held by a serve: [`Driver::offers`]
//!   answers while a serve of the same driver runs, within a deadline;
//! - each thumbnail the fixture names ([`Fixture::renditions`], such as
//!   `thumb.1024`) is offered at the source for the copy it can reach,
//!   served as a JPEG no larger than its size without the original, never
//!   for the copy it cannot reach, and a cancelled serve of it leaves no
//!   file.

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use helios_core::ContentHash;
use helios_vault::{ImageId, Location};

use super::{Driver, Handle, Rendition, ServeError, Serving};

/// How long [`Driver::offers`] may take while a serve runs.
pub const OFFERS_DEADLINE: Duration = Duration::from_secs(2);

/// How long a serve may take in the suite before it is called stuck.
pub const SERVE_DEADLINE: Duration = Duration::from_secs(10);

/// Reads the bytes a handle names, as the consumer would.
pub type Reader = Box<dyn Fn(&Handle) -> std::io::Result<Vec<u8>> + Send + Sync>;

/// What a driver's contract run needs.
pub struct Fixture {
    /// The photo: its id is its file's BLAKE3.
    pub photo: ImageId,
    /// A copy the driver can reach now.
    pub available: Location,
    /// A copy the driver cannot reach now (its node offline, its volume
    /// unplugged).
    pub unavailable: Location,
    /// The folders a serve may write into: none may hold a file left by a
    /// cancelled serve.
    pub scratch: Vec<PathBuf>,
    /// Reads a handle's bytes ([`read_path`] for drivers that answer
    /// paths).
    pub read: Reader,
    /// The thumbnails the driver serves at the source for the available
    /// copy (`thumb.256`, `thumb.1024`), each checked as above: empty
    /// when the fixture's file is no picture.
    pub renditions: Vec<Rendition>,
}

/// A thumbnail's long side, in pixels.
fn long_side(want: Rendition) -> Option<u32> {
    match want {
        Rendition::Thumb256 => Some(helios_thumbs::SMALL),
        Rendition::Thumb1024 => Some(helios_thumbs::LARGE),
        _ => None,
    }
}

/// Reads a [`Handle::Path`]; any other handle is refused.
///
/// # Errors
/// The file could not be read, or the handle is not a path.
pub fn read_path(handle: &Handle) -> std::io::Result<Vec<u8>> {
    match handle {
        Handle::Path { path } => std::fs::read(path),
        other => Err(std::io::Error::other(format!("not a path: {other:?}"))),
    }
}

/// Runs the contract on `driver`: `Ok`, or every broken rule.
///
/// # Errors
/// The rules `driver` breaks, one line each.
pub fn check(driver: Arc<dyn Driver>, fixture: &Fixture) -> Result<(), Vec<String>> {
    let mut broken = Vec::new();
    let id = driver.id().to_string();
    if id.is_empty() {
        broken.push("its id is empty".to_string());
    }
    if driver.limits().per_target == 0 {
        broken.push("its limits allow no serve at all".to_string());
    }
    let offers = driver.offers(
        &fixture.photo,
        &[fixture.unavailable.clone(), fixture.available.clone()],
    );
    for offer in &offers {
        if offer.driver != id {
            broken.push(format!("an offer names driver `{}`", offer.driver));
        }
        if offer.photo != fixture.photo.hex() {
            broken.push(format!("an offer names photo `{}`", offer.photo));
        }
    }
    let Some(good) = offers
        .iter()
        .find(|o| o.copy.path == fixture.available.path)
    else {
        broken.push("the available copy is not offered".to_string());
        return Err(broken);
    };
    if !good.available.is_available() {
        broken.push("the available copy is offered as unavailable".to_string());
    }
    let bad = offers
        .iter()
        .find(|o| o.copy.path == fixture.unavailable.path);
    if let Some(bad) = bad {
        if bad.available.is_available() {
            broken.push("the unavailable copy is offered as available".to_string());
        }
        // Even asked, it is never served.
        match serve(&driver, bad, &Serving::default()) {
            Some(Err(ServeError::Failed(_))) => {}
            Some(Ok(_)) => broken.push("the unavailable copy was served".to_string()),
            other => broken.push(format!("the unavailable copy: {other:?}")),
        }
    }

    // The bytes match the photo's id.
    match serve(&driver, good, &Serving::default()) {
        Some(Ok(handle)) => match (fixture.read)(&handle) {
            Ok(bytes) if ImageId(ContentHash::of(&bytes)) == fixture.photo => {}
            Ok(_) => broken.push("the bytes served do not match the photo's id".to_string()),
            Err(e) => broken.push(format!("the handle served cannot be read: {e}")),
        },
        other => broken.push(format!("the available copy was not served: {other:?}")),
    }

    // A cancel, after the first progress, leaves no part file.
    let before = files(&fixture.scratch);
    let itself: Arc<OnceLock<Serving>> = Arc::default();
    let cancels = Arc::clone(&itself);
    let job = Serving::new(Arc::new(move |_, _| {
        if let Some(job) = cancels.get() {
            job.cancel();
        }
    }));
    let _ = itself.set(job.clone());
    match serve(&driver, good, &job) {
        Some(Err(ServeError::Cancelled)) => {}
        other => broken.push(format!("a cancelled serve ended {other:?}")),
    }
    let left: Vec<_> = files(&fixture.scratch)
        .into_iter()
        .filter(|f| !before.contains(f))
        .collect();
    if !left.is_empty() {
        broken.push(format!("a cancelled serve left {left:?}"));
    }

    // The asking thread is never held by a serve: offers answer while
    // one runs (held at its first progress).
    let (started, wait_started) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let job = Serving::new(Arc::new(move |_, _| {
        let _ = started.send(());
        let _ = held.lock().map(|h| h.recv_timeout(SERVE_DEADLINE).ok());
    }));
    let (offer, running) = (good.clone(), Arc::clone(&driver));
    let serving = std::thread::spawn(move || running.serve(&offer, Rendition::Original, &job));
    if wait_started.recv_timeout(SERVE_DEADLINE).is_err() {
        broken.push("a serve reported no progress".to_string());
    } else {
        let (said, heard) = mpsc::channel();
        let (asking, photo, copies) = (
            Arc::clone(&driver),
            fixture.photo,
            vec![fixture.available.clone()],
        );
        std::thread::spawn(move || {
            let _ = said.send(asking.offers(&photo, &copies).len());
        });
        if heard.recv_timeout(OFFERS_DEADLINE).is_err() {
            broken.push("offers waited on a running serve".to_string());
        }
    }
    // Released, and every later progress passes at once.
    drop(release);
    let _ = serving.join();

    for &want in &fixture.renditions {
        check_rendition(&driver, fixture, good, bad, want, &mut broken);
    }

    if broken.is_empty() {
        Ok(())
    } else {
        Err(broken)
    }
}

/// The rules for a thumbnail `want` served at the source.
fn check_rendition(
    driver: &Arc<dyn Driver>,
    fixture: &Fixture,
    good: &super::Offer,
    bad: Option<&super::Offer>,
    want: Rendition,
    broken: &mut Vec<String>,
) {
    let name = want.as_str();
    let Some(long) = long_side(want) else {
        broken.push(format!("{name} is no thumbnail"));
        return;
    };
    if !good.serves_at_source(want) {
        broken.push(format!("{name} is not offered at the source"));
        return;
    }
    if let Some(bad) = bad {
        match serve_as(driver, bad, want, &Serving::default()) {
            Some(Err(ServeError::Failed(_))) => {}
            Some(Ok(_)) => broken.push(format!("the unavailable copy's {name} was served")),
            other => broken.push(format!("the unavailable copy's {name}: {other:?}")),
        }
    }
    // A cancel, after the first progress, leaves no file.
    let before = files(&fixture.scratch);
    let itself: Arc<OnceLock<Serving>> = Arc::default();
    let cancels = Arc::clone(&itself);
    let job = Serving::new(Arc::new(move |_, _| {
        if let Some(job) = cancels.get() {
            job.cancel();
        }
    }));
    let _ = itself.set(job.clone());
    match serve_as(driver, good, want, &job) {
        Some(Err(ServeError::Cancelled)) => {}
        other => broken.push(format!("a cancelled serve of {name} ended {other:?}")),
    }
    let left: Vec<_> = files(&fixture.scratch)
        .into_iter()
        .filter(|f| !before.contains(f))
        .collect();
    if !left.is_empty() {
        broken.push(format!("a cancelled serve of {name} left {left:?}"));
    }
    // Served: a JPEG no larger than its size.
    match serve_as(driver, good, want, &Serving::default()) {
        Some(Ok(handle)) => match (fixture.read)(&handle) {
            Ok(bytes) => match helios_thumbs::read::decode_jpeg(&bytes, u32::MAX) {
                Ok(rgb) if rgb.width.max(rgb.height) <= long && rgb.width > 0 => {}
                Ok(rgb) => broken.push(format!(
                    "{name} served {}×{}, larger than {long} px",
                    rgb.width, rgb.height
                )),
                Err(e) => broken.push(format!("{name} served no JPEG: {e}")),
            },
            Err(e) => broken.push(format!("the {name} served cannot be read: {e}")),
        },
        other => broken.push(format!("{name} was not served: {other:?}")),
    }
}

/// Serves `offer`'s original on its own thread: `None` when it gives no
/// answer within [`SERVE_DEADLINE`].
fn serve(
    driver: &Arc<dyn Driver>,
    offer: &super::Offer,
    job: &Serving,
) -> Option<Result<Handle, ServeError>> {
    serve_as(driver, offer, Rendition::Original, job)
}

/// Serves `want` of `offer` on its own thread: `None` when it gives no
/// answer within [`SERVE_DEADLINE`].
fn serve_as(
    driver: &Arc<dyn Driver>,
    offer: &super::Offer,
    want: Rendition,
    job: &Serving,
) -> Option<Result<Handle, ServeError>> {
    let (tx, rx) = mpsc::channel();
    let (driver, offer, job) = (Arc::clone(driver), offer.clone(), job.clone());
    std::thread::spawn(move || {
        let _ = tx.send(driver.serve(&offer, want, &job));
    });
    rx.recv_timeout(SERVE_DEADLINE).ok()
}

/// The files under `folders`, recursively.
fn files(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo: Vec<PathBuf> = folders.to_vec();
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Write as _;
    use std::path::Path;

    use super::super::{Availability, Cost, Limits, Offer, Reason, Tier};
    use super::*;

    /// How the fake breaks the contract, to show the suite catches it.
    #[derive(Clone, Copy, Default)]
    struct Faults {
        serves_unavailable: bool,
        leaves_part: bool,
        corrupts: bool,
    }

    /// A driver that copies a file into its folder in chunks, as a fetch
    /// would: the copies under `reachable` are available, the others are
    /// offered as unavailable.
    struct Fake {
        reachable: BTreeSet<PathBuf>,
        into: PathBuf,
        faults: Faults,
    }

    impl Driver for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
            copies
                .iter()
                .map(|copy| Offer {
                    driver: "fake".into(),
                    photo: photo.hex(),
                    copy: copy.clone(),
                    renditions: vec![],
                    cost: Cost {
                        tier: Tier::LanNode,
                        first_byte_ms: 10,
                        bytes: copy.size,
                    },
                    available: if self.reachable.contains(&copy.path) {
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

        fn serve(
            &self,
            offer: &Offer,
            _want: Rendition,
            job: &Serving,
        ) -> Result<Handle, ServeError> {
            if !offer.available.is_available() && !self.faults.serves_unavailable {
                return Err(ServeError::Failed(Reason::NodeOffline {
                    node: "cloudy".into(),
                    since: None,
                }));
            }
            let failed = |e: std::io::Error| {
                ServeError::Failed(Reason::FetchFailed {
                    driver: "fake".into(),
                    detail: e.to_string(),
                })
            };
            let bytes = std::fs::read(&offer.copy.path).map_err(failed)?;
            let part = self.into.join(format!("{}.part", offer.photo));
            let done = self.into.join(&offer.photo);
            let mut out = std::fs::File::create(&part).map_err(failed)?;
            let total = bytes.len() as u64;
            for (i, chunk) in bytes.chunks(4).enumerate() {
                if job.is_cancelled() {
                    drop(out);
                    if !self.faults.leaves_part {
                        let _ = std::fs::remove_file(&part);
                    }
                    return Err(ServeError::Cancelled);
                }
                out.write_all(chunk).map_err(failed)?;
                job.progress(((i + 1) * 4).min(bytes.len()) as u64, total);
            }
            if self.faults.corrupts {
                out.write_all(b"!").map_err(failed)?;
            }
            drop(out);
            std::fs::rename(&part, &done).map_err(failed)?;
            Ok(Handle::Path { path: done })
        }

        fn limits(&self) -> Limits {
            Limits { per_target: 2 }
        }
    }

    fn location(path: &Path, size: u64) -> Location {
        Location {
            path: path.to_path_buf(),
            size,
            modified: 0,
            last_verified: 0,
            volume: None,
            rel_path: None,
            presence: helios_vault::Presence::Present,
        }
    }

    /// A fake with `faults` and its fixture, in a folder of its own.
    fn fake(name: &str, faults: Faults) -> (Arc<dyn Driver>, Fixture) {
        let dir = std::env::temp_dir().join(format!(
            "helios-photo-contract-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let into = dir.join("fetched");
        std::fs::create_dir_all(&into).unwrap();
        let bytes = b"a photo's bytes, read in chunks of four".to_vec();
        let here = dir.join("here.jpg");
        std::fs::write(&here, &bytes).unwrap();
        // The unreachable copy's file is there too (a node's mount gone
        // stale): only the driver's availability keeps it from serving.
        let away = dir.join("away.jpg");
        std::fs::write(&away, &bytes).unwrap();
        let driver = Fake {
            reachable: BTreeSet::from([here.clone()]),
            into: into.clone(),
            faults,
        };
        let fixture = Fixture {
            photo: ImageId(ContentHash::of(&bytes)),
            available: location(&here, bytes.len() as u64),
            unavailable: location(&away, bytes.len() as u64),
            scratch: vec![into],
            read: Box::new(read_path),
            renditions: Vec::new(),
        };
        (Arc::new(driver), fixture)
    }

    #[test]
    fn a_fake_driver_passes_the_contract() {
        let (driver, fixture) = fake("good", Faults::default());
        assert_eq!(check(driver, &fixture), Ok(()));
    }

    /// The suite catches each broken rule.
    #[test]
    fn a_broken_driver_fails_it_naming_the_rule() {
        let cases = [
            (
                Faults {
                    serves_unavailable: true,
                    ..Faults::default()
                },
                "the unavailable copy was served",
            ),
            (
                Faults {
                    leaves_part: true,
                    ..Faults::default()
                },
                "a cancelled serve left",
            ),
            (
                Faults {
                    corrupts: true,
                    ..Faults::default()
                },
                "do not match the photo's id",
            ),
        ];
        for (i, (faults, rule)) in cases.into_iter().enumerate() {
            let (driver, fixture) = fake(&format!("broken{i}"), faults);
            let broken = check(driver, &fixture).expect_err(rule);
            assert!(
                broken.iter().any(|b| b.contains(rule)),
                "{rule}: {broken:?}"
            );
        }
    }
}
