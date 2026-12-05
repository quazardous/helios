//! Where the grid's cells' thumbnails stand while they are fetched:
//! queued (waiting their turn) or loading, as the photo-access layer says
//! it (`helios.photo.pending`, the desktop's `photo.pending`), never
//! guessed.
//!
//! - **Read from the layer:** a poller asks the layer, while the grid
//!   waits on thumbnails, which of them are queued and which run
//!   ([`Poller`]), and keeps its answer here ([`States`]). An ask the
//!   desktop made and the layer does not know yet counts as queued
//!   ([`crate::renditions`]).
//! - **Shown past a delay:** a thumbnail that comes within
//!   [`SHOW_AFTER`] shows nothing, as the "writing" symbol of a photo
//!   operation; past it, its cell shows a symbol of the icon registry,
//!   its plain words in its tooltip and accessible name, no text on
//!   screen ([`Fetch`]).
//! - **Gone on the answer:** the thumbnail drawn, or the layer's reason
//!   why not (the existing warning, `crate::no_picture`), the state is
//!   forgotten ([`States::forget`]).
//!
//! One registry per process, as [`crate::renditions`]: the desktop has
//! one node, so one layer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use helios_core::Message;
use helios_node_core::photo_access::{Pending, PendingState, Rendition};
use serde_json::json;

/// How long a fetch runs before its cell says so: a fast one shows
/// nothing.
pub const SHOW_AFTER: Duration = Duration::from_millis(300);

/// How often the layer is asked while the grid waits on thumbnails.
pub const POLL_EVERY: Duration = Duration::from_millis(250);

/// The rendition the grid's cells draw.
const CELL: Rendition = Rendition::Thumb256;

/// Where a cell's thumbnail stands, past [`SHOW_AFTER`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetch {
    /// Waiting its turn: other fetches go first.
    Queued,
    /// Being fetched or rendered.
    Loading,
}

impl Fetch {
    /// Its symbol, an icon of the registry.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Queued => "phosphor:hourglass",
            Self::Loading => "phosphor:circle-notch",
        }
    }

    /// Its plain words: the tooltip and the accessible name.
    pub fn words(self) -> Message {
        match self {
            Self::Queued => Message::new(
                "gui-cell-fetch-queued",
                "Waiting its turn: its thumbnail is fetched after the photos ahead of it",
            ),
            Self::Loading => Message::new("gui-cell-fetch-loading", "Fetching its thumbnail…"),
        }
    }
}

/// What a cell shows of its fetch now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// No fetch of it under way.
    Nothing,
    /// A fetch under way, not shown yet: look again after this long.
    Soon(Duration),
    /// A fetch under way past the delay.
    Shown(Fetch),
}

/// The layer's word on the grid's fetches, by photo.
#[derive(Default)]
pub struct States {
    heard: Mutex<Heard>,
}

#[derive(Default)]
struct Heard {
    /// Photo id (hex) → whether its fetch runs (else queued), and since
    /// when the layer has said it is under way.
    layer: HashMap<String, (bool, Instant)>,
    /// The photos the layer named and no longer names, and when it
    /// stopped: ended while the desktop's ask of them still waits (a
    /// batch answers once every photo of it is done).
    ended: HashMap<String, Instant>,
}

/// The process's registry ([`States`]).
pub fn states() -> &'static States {
    static STATES: OnceLock<States> = OnceLock::new();
    STATES.get_or_init(States::default)
}

impl States {
    fn lock(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The layer's answer, `pending`, heard at `now`: it replaces the
    /// last one (a photo it no longer names has ended). Whether what a
    /// cell would show changed.
    pub fn heard(&self, pending: &[Pending], now: Instant) -> bool {
        let mut heard = self.lock();
        let mut next = HashMap::new();
        for p in pending.iter().filter(|p| p.rendition == CELL) {
            let running = p.state == PendingState::Running;
            let since = heard.layer.get(&p.photo).map_or(now, |&(_, since)| since);
            next.insert(p.photo.clone(), (running, since));
        }
        let changed = next.len() != heard.layer.len()
            || next
                .iter()
                .any(|(id, (r, _))| heard.layer.get(id).is_none_or(|(was, _)| was != r));
        let gone: Vec<String> = heard
            .layer
            .keys()
            .filter(|id| !next.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            heard.ended.insert(id, now);
        }
        for id in next.keys() {
            heard.ended.remove(id);
        }
        // An end matters while the desktop's ask of it waits.
        let asks = crate::renditions::pending();
        heard.ended.retain(|id, _| asks.since(id, CELL).is_some());
        heard.layer = next;
        changed
    }

    /// Photos `ids` were answered: their states are forgotten at once,
    /// not at the next poll.
    pub fn forget(&self, ids: &[String]) {
        let mut heard = self.lock();
        for id in ids {
            heard.layer.remove(id);
            heard.ended.remove(id);
        }
    }

    /// Whether the layer named any fetch of the grid's.
    pub fn is_empty(&self) -> bool {
        let heard = self.lock();
        heard.layer.is_empty() && heard.ended.is_empty()
    }

    /// What photo `photo`'s cell shows of its fetch at `now`: the layer's
    /// word, else queued while the desktop's ask of it waits and the
    /// layer has not said it ended since ([`crate::renditions`]); nothing
    /// before [`SHOW_AFTER`].
    pub fn seen(&self, photo: &str, now: Instant) -> Seen {
        let (layer, ended) = {
            let heard = self.lock();
            (
                heard.layer.get(photo).copied(),
                heard.ended.get(photo).copied(),
            )
        };
        let asked = crate::renditions::pending()
            .since(photo, CELL)
            .filter(|asked| ended.is_none_or(|ended| ended < *asked));
        let since = match (layer, asked) {
            (None, None) => return Seen::Nothing,
            (Some((_, a)), Some(b)) => a.min(b),
            (Some((_, a)), None) => a,
            (None, Some(b)) => b,
        };
        let left = SHOW_AFTER.saturating_sub(now.saturating_duration_since(since));
        if !left.is_zero() {
            return Seen::Soon(left);
        }
        Seen::Shown(if layer.is_some_and(|(running, _)| running) {
            Fetch::Loading
        } else {
            Fetch::Queued
        })
    }
}

/// Asks the layer `photo.pending`: its params, its answer or why not.
pub type Ask = crate::thumbnails::Ask;

/// The thread that asks the layer where the grid's fetches stand, every
/// [`POLL_EVERY`] while the grid waits on thumbnails; it stops when
/// dropped.
pub struct Poller {
    stop: Arc<AtomicBool>,
}

impl Poller {
    /// Polls through `ask`, calling `wake` when what a cell shows changed.
    pub fn start(ask: Arc<Ask>, wake: impl Fn() + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("helios-cell-fetch".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(POLL_EVERY);
                    if !crate::renditions::pending().any(CELL) && states().is_empty() {
                        continue;
                    }
                    if poll_once(ask.as_ref()) {
                        wake();
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!(target: "helios::thumbs", "no thread to follow the thumbnails' fetches: {e}");
        }
        Self { stop }
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Asks the layer once and keeps its answer ([`States::heard`]): whether
/// what a cell shows changed. A failed ask keeps the last answer.
pub fn poll_once(ask: &Ask) -> bool {
    let params = json!({ "rendition": CELL.as_str() });
    match ask(params) {
        Ok(answer) => match serde_json::from_value::<Vec<Pending>>(answer["pending"].clone()) {
            Ok(pending) => states().heard(&pending, Instant::now()),
            Err(e) => {
                log::debug!(target: "helios::thumbs", "`photo.pending`: {e}");
                false
            }
        },
        Err(e) => {
            log::debug!(target: "helios::thumbs", "`photo.pending`: {e}");
            false
        }
    }
}

/// `photo.pending` asked of the node behind `node`.
pub fn ask_of(node: Arc<helios_inspect::client::Client>) -> Arc<Ask> {
    use helios_node_core::photo_access::command::PENDING;
    Arc::new(move |params| node.request(PENDING, params).map_err(|e| e.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_node_core::photo_access::{Class, Ticket};

    fn pending(photo: &str, state: PendingState) -> Pending {
        Pending {
            photo: photo.into(),
            rendition: CELL,
            ticket: Ticket(format!("t-{photo}")),
            state,
        }
    }

    const QUEUED: PendingState = PendingState::Queued {
        class: Class::Visible,
        place: 0,
    };

    #[test]
    fn a_cell_shows_its_fetch_past_the_delay_then_nothing() {
        let states = States::default();
        let t0 = Instant::now();
        let id = "cell-fetch-unit-a";
        assert_eq!(states.seen(id, t0), Seen::Nothing);
        assert!(states.heard(&[pending(id, QUEUED)], t0));
        assert!(
            matches!(states.seen(id, t0), Seen::Soon(_)),
            "a fast one shows nothing"
        );
        let later = t0 + SHOW_AFTER;
        assert_eq!(states.seen(id, later), Seen::Shown(Fetch::Queued));
        assert!(!states.heard(&[pending(id, QUEUED)], later), "no change");
        assert!(states.heard(&[pending(id, PendingState::Running)], later));
        assert_eq!(
            states.seen(id, later),
            Seen::Shown(Fetch::Loading),
            "keeps when it was first heard"
        );
        assert!(states.heard(&[], later), "ended");
        assert_eq!(states.seen(id, later), Seen::Nothing);
        states.heard(&[pending(id, PendingState::Running)], later);
        states.forget(&[id.to_string()]);
        assert_eq!(states.seen(id, later + SHOW_AFTER), Seen::Nothing);
    }

    #[test]
    fn an_ask_the_layer_does_not_know_yet_is_queued() {
        let states = States::default();
        let id = "cell-fetch-unit-b".to_string();
        let asking = crate::renditions::pending().ask(std::slice::from_ref(&id), CELL);
        let at = Instant::now() + SHOW_AFTER;
        assert_eq!(states.seen(&id, at), Seen::Shown(Fetch::Queued));
        // The layer runs it, then ends it while the batch still waits on
        // others: nothing, not queued again.
        let now = Instant::now();
        states.heard(&[pending(&id, PendingState::Running)], now);
        assert_eq!(states.seen(&id, at), Seen::Shown(Fetch::Loading));
        states.heard(&[], now);
        assert_eq!(states.seen(&id, at), Seen::Nothing, "ended, its batch not");
        drop(asking);
        assert_eq!(states.seen(&id, at), Seen::Nothing);
    }

    #[test]
    fn the_layer_s_answer_is_read_from_the_command() {
        let id = "cell-fetch-unit-c";
        let ask: Arc<Ask> = Arc::new(move |params| {
            assert_eq!(params["rendition"], "thumb.256");
            Ok(json!({ "pending": [
                { "photo": id, "rendition": "thumb.256", "ticket": "t1", "state": "running" }
            ] }))
        });
        assert!(poll_once(ask.as_ref()));
        assert_eq!(
            states().seen(id, Instant::now() + SHOW_AFTER),
            Seen::Shown(Fetch::Loading)
        );
        states().forget(&[id.to_string()]);
    }
}
