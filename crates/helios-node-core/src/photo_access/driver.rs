//! The drivers: each one way to reach a photo's bytes (the design note,
//! section 4).
//!
//! The layer asks every driver what it can **offer** for a photo's copies
//! (no I/O beyond a stat), ranks the offers ([`rank`]) and has the best
//! one **served**, off the asking thread, as a job that reports progress
//! and can be cancelled ([`Serving`]). A failure moves on to the next
//! offer. Every driver passes the contract suite
//! ([`super::contract::check`]).

use std::cmp::Ordering;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use helios_vault::{ImageId, Location};
use serde::{Deserialize, Serialize};

use super::{Handle, Reason, Rendition};

/// How far a copy is, cheapest first: the ranking's main key after
/// availability and renditions served at the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// The cache service: already here.
    Cache,
    /// A disk of this machine (the library folder, a library volume).
    LocalDisk,
    /// A removable volume, mounted (a card, a camera).
    Card,
    /// Another node on the local network.
    LanNode,
    /// Another node farther away.
    RemoteNode,
    /// A connector's account (a cloud service).
    Connector,
}

/// What serving an offer costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    pub tier: Tier,
    /// The time to the first byte, estimated, in milliseconds.
    pub first_byte_ms: u32,
    /// The bytes to move to serve it (0 for a local copy read in place).
    pub bytes: u64,
}

/// Whether an offer's copy can be reached now, from the availability
/// facts (a volume mounted, a node online): never found by a timeout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "available", rename_all = "snake_case")]
pub enum Availability {
    Yes,
    /// Not now, and why ([`Reason::NodeOffline`],
    /// [`Reason::VolumeUnplugged`]…).
    No {
        reason: Reason,
    },
}

impl Availability {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Yes)
    }
}

/// What one driver can serve of one copy of a photo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// The driver that offers it ([`Driver::id`]).
    pub driver: String,
    /// The photo, its id in hex.
    pub photo: String,
    /// The copy it reads.
    pub copy: Location,
    /// The renditions it serves at the source, without moving the
    /// original (a node's published thumbnail, a provider's sized image).
    /// The original itself is always offered.
    pub renditions: Vec<Rendition>,
    pub cost: Cost,
    pub available: Availability,
}

impl Offer {
    /// Whether it serves `want` at the source, the original not moved.
    pub fn serves_at_source(&self, want: Rendition) -> bool {
        want.is_original() || self.renditions.contains(&want)
    }
}

/// Orders `offers` for `want`, best first: available first; then a
/// rendition served at the source before one derived from the original;
/// then the tier; then the time to the first byte. The sort is stable,
/// so offers equal on all of these keep the drivers' own order (the
/// local drivers rank theirs by `ReadOrder`).
pub fn rank(offers: &mut [Offer], want: Rendition) {
    offers.sort_by(|a, b| compare(a, b, want));
}

fn compare(a: &Offer, b: &Offer, want: Rendition) -> Ordering {
    let key = |o: &Offer| {
        (
            !o.available.is_available(),
            !o.serves_at_source(want),
            o.cost.tier,
            o.cost.first_byte_ms,
        )
    };
    key(a).cmp(&key(b))
}

/// How many [`Driver::serve`] calls may run at once on one target (a
/// disk, a node, an account).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub per_target: usize,
}

/// Progress, from 0 to `total` bytes (`total` 0 while unknown).
pub type Progress = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// A serve's job, as the layer hands it to the driver: where to report
/// progress, and whether it was cancelled.
#[derive(Clone)]
pub struct Serving {
    cancelled: Arc<AtomicBool>,
    progress: Progress,
}

impl std::fmt::Debug for Serving {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Serving")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl Default for Serving {
    fn default() -> Self {
        Self::new(Arc::new(|_, _| {}))
    }
}

impl Serving {
    /// A job reporting its progress to `progress`.
    pub fn new(progress: Progress) -> Self {
        Self {
            cancelled: Arc::default(),
            progress,
        }
    }

    /// Asks the serve to stop: it ends with [`ServeError::Cancelled`] and
    /// leaves no part file.
    pub fn cancel(&self) {
        self.cancelled.store(true, AtomicOrdering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(AtomicOrdering::SeqCst)
    }

    /// Reports `done` of `total` bytes.
    pub fn progress(&self, done: u64, total: u64) {
        (self.progress)(done, total);
    }
}

/// Why a serve gave no handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServeError {
    /// The job was cancelled: nothing to say to a display.
    Cancelled,
    /// It could not be served: why, for the displays.
    Failed(Reason),
}

/// One way to reach a photo's bytes: the cache, a local disk, a
/// removable volume, another node, a connector.
pub trait Driver: Send + Sync {
    /// Its stable id (`cache`, `local`, `volume`, `node`,
    /// `connector:google-photos`).
    fn id(&self) -> &str;

    /// What it can serve of `photo` from `copies`, with no I/O beyond a
    /// stat: it runs on the asking thread. A copy it cannot reach now is
    /// offered as unavailable, with its reason, or not at all.
    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer>;

    /// Serves `want` from `offer`, on a thread of the layer's, never the
    /// asking one. Reports progress and stops when `job` is cancelled,
    /// leaving no part file behind. Never serves an unavailable offer.
    ///
    /// # Errors
    /// [`ServeError::Cancelled`] once cancelled, else
    /// [`ServeError::Failed`] with the reason.
    fn serve(&self, offer: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError>;

    /// The handle of `want` from `offer` when serving it needs no I/O (a
    /// cache entry, a local file read in place), for the ask to answer
    /// ready at once on the asking thread; `None` when it must be served.
    /// The default: always served.
    fn at_hand(&self, offer: &Offer, want: Rendition) -> Option<Handle> {
        let _ = (offer, want);
        None
    }

    /// Where `offer`'s bytes come from, for the displays ("Fetching from
    /// cloudy…"): a node's name, a connector's. The default: its id.
    fn source(&self, offer: &Offer) -> String {
        let _ = offer;
        self.id().to_string()
    }

    /// How many serves may run at once per target.
    fn limits(&self) -> Limits;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(tier: Tier, available: bool, renditions: &[Rendition], ms: u32) -> Offer {
        Offer {
            driver: format!("{tier:?}-{available}-{ms}"),
            photo: "p".into(),
            copy: Location {
                path: "/p".into(),
                size: 1,
                modified: 0,
                last_verified: 0,
                volume: None,
                rel_path: None,
                presence: helios_vault::Presence::Present,
            },
            renditions: renditions.to_vec(),
            cost: Cost {
                tier,
                first_byte_ms: ms,
                bytes: 0,
            },
            available: if available {
                Availability::Yes
            } else {
                Availability::No {
                    reason: Reason::NoCopy,
                }
            },
        }
    }

    #[test]
    fn available_then_served_at_the_source_then_tier_then_first_byte() {
        let thumbs = [Rendition::Thumb256, Rendition::Thumb1024];
        let mut offers = vec![
            offer(Tier::Cache, false, &thumbs, 0),
            offer(Tier::Card, true, &[], 5),
            offer(Tier::LanNode, true, &thumbs, 40),
            offer(Tier::LanNode, true, &thumbs, 20),
            offer(Tier::Connector, true, &thumbs, 300),
        ];
        rank(&mut offers, Rendition::Thumb1024);
        let order: Vec<_> = offers.iter().map(|o| o.driver.as_str()).collect();
        assert_eq!(
            order,
            [
                "LanNode-true-20",
                "LanNode-true-40",
                "Connector-true-300",
                "Card-true-5",
                "Cache-false-0"
            ]
        );
        // The original is served at the source by every copy: the tier wins.
        rank(&mut offers, Rendition::Original);
        assert_eq!(offers[0].driver, "Card-true-5");
        assert_eq!(offers[4].driver, "Cache-false-0");
    }

    #[test]
    fn a_cancelled_job_says_so_and_progress_is_reported() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = Arc::clone(&seen);
        let job = Serving::new(Arc::new(move |d, t| into.lock().unwrap().push((d, t))));
        job.progress(1, 2);
        assert!(!job.is_cancelled());
        job.clone().cancel();
        assert!(job.is_cancelled());
        assert_eq!(*seen.lock().unwrap(), [(1, 2)]);
    }
}
