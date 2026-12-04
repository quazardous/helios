//! The originals an export renders from: each item asks the node's
//! photo-access layer for its photo's original (`photo.get`,
//! `helios.photo.rendition.get`), wherever its copy is: a disk here, a
//! card, the cached original, or another node. The export never opens a
//! path of its own choosing.
//!
//! - **At hand:** the layer hands its file at once; it is rendered.
//! - **On another node** (the plan named the node, [`Item::from`]): the
//!   item waits for one of [`AT_ONCE`] places, then asks the layer, which
//!   fetches it; the item follows the fetch and renders the file once it
//!   is here. The scheduler's queue holds the items waiting their turn,
//!   so a batch of a thousand node-only photos never asks a thousand
//!   fetches at once; items at hand never wait for a place.
//! - **Cannot come** (its card unplugged, its node offline, no copy
//!   known): the item fails with the layer's reason, said in its words
//!   ("On Ann's card, unplugged"); the other items go on.
//! - **Cancelled** (the batch or the item): the fetch under way is
//!   cancelled too (`photo.cancel`), so the node link stops and leaves no
//!   part file, and the item ends cancelled.
//!
//! The bound follows Compare's (`crate::compare_originals`): two
//! originals from other nodes at a time.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use helios_export::batch::{Item, Stopped};
use helios_inspect::client::Client;
use helios_node_core::photo_access::command::{CANCEL, GET};
use helios_node_core::photo_access::{Reason, Rendition};
use serde_json::{Value, json};

/// How many originals are fetched from other nodes at once.
pub const AT_ONCE: usize = crate::compare_originals::AT_ONCE;

/// How long one ask waits for an original before the item looks whether
/// it was cancelled, then asks again (the same fetch, joined).
const SLICE_MS: u64 = 200;

/// Calls one of the layer's commands (`photo.get`, `photo.cancel`) with
/// its params: its answer, or why it was refused.
pub type Call = dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync;

/// The places of the fetches from other nodes.
#[derive(Default)]
struct Places {
    taken: Mutex<usize>,
    freed: Condvar,
}

/// One place taken, given back when dropped.
struct Place<'a>(&'a Places);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut taken = self.0.taken.lock().unwrap_or_else(PoisonError::into_inner);
        *taken = taken.saturating_sub(1);
        drop(taken);
        self.0.freed.notify_one();
    }
}

impl Places {
    /// Waits for a place, or `None` once `stopped`.
    fn take(&self, stopped: &Stopped<'_>) -> Option<Place<'_>> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while *taken >= AT_ONCE {
            if stopped() {
                return None;
            }
            taken = self
                .freed
                .wait_timeout(taken, Duration::from_millis(SLICE_MS))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *taken += 1;
        Some(Place(self))
    }
}

/// What the layer answered for one photo.
enum Answered {
    File(PathBuf),
    Coming(Option<String>),
    Not(String),
}

fn answered(answer: &Value, hex: &str) -> Answered {
    let one = &answer["answers"][hex];
    match one["answer"].as_str() {
        Some("ready") => one["handle"]["path"].as_str().map_or_else(
            || Answered::Not(format!("`{GET}` answered no file")),
            |p| Answered::File(PathBuf::from(p)),
        ),
        Some("coming") => Answered::Coming(one["ticket"].as_str().map(str::to_string)),
        Some("unavailable") => match serde_json::from_value::<Reason>(one["reason"].clone()) {
            Ok(reason) => Answered::Not(reason.message().english),
            Err(e) => Answered::Not(format!("`{GET}`: {e}")),
        },
        _ => Answered::Not(format!("`{GET}` answered nothing for {hex}")),
    }
}

/// The export's originals, asked of the node's layer.
pub struct Originals {
    call: Arc<Call>,
    places: Places,
}

impl Originals {
    /// Asks the layer of the node behind `node`.
    pub fn of_node(node: Arc<Client>) -> Self {
        Self::of_call(Arc::new(move |id: &str, params: Value| {
            node.request(id, params).map_err(|e| e.message)
        }))
    }

    /// Asks the layer through `call` (a layer in the same process).
    pub fn of_call(call: Arc<Call>) -> Self {
        Self {
            call,
            places: Places::default(),
        }
    }

    /// The file to render `item` from: its original, as the layer hands
    /// it; fetched from another node within the bound, waited for while
    /// not `stopped`.
    ///
    /// # Errors
    /// The layer's reason (its words), the ask refused, or `cancelled`
    /// once stopped (its fetch cancelled with it).
    pub fn file(&self, item: &Item, stopped: &Stopped<'_>) -> Result<PathBuf, String> {
        let cancelled = || "cancelled".to_string();
        // A node's original waits for its place; one at hand never does.
        let _place = match &item.from {
            Some(_) => Some(self.places.take(stopped).ok_or_else(cancelled)?),
            None => None,
        };
        let params = json!({
            "photos": [item.image],
            "rendition": Rendition::Original.as_str(),
            "purpose": "fill",
            "wait": SLICE_MS,
        });
        loop {
            let answer = (self.call)(GET, params.clone())?;
            match answered(&answer, &item.image) {
                Answered::File(file) => return Ok(file),
                Answered::Not(why) => return Err(why),
                Answered::Coming(ticket) if stopped() => {
                    if let Some(ticket) = ticket {
                        // Stopped: the node link stops, its part file gone.
                        if let Err(e) = (self.call)(CANCEL, json!({ "ticket": ticket })) {
                            log::warn!("export: {}: its fetch not cancelled: {e}", item.name());
                        }
                    }
                    return Err(cancelled());
                }
                Answered::Coming(_) => {}
            }
        }
    }
}
