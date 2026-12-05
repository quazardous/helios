//! A photo's original for the consumers that read the file itself
//! (calibration, the workshops, the camera looks put at import, the
//! workflow source), asked of the layer: they never pick a copy.
//!
//! - **Interactive** ([`fetch`]: a command someone runs on chosen
//!   photos, a calibration, a workshop's photo): a copy at hand is read in
//!   place; one held only by another node is fetched, at most [`AT_ONCE`]
//!   at a time in this process (the bound of Compare and export), the
//!   others waiting their turn; one that cannot come says why in the
//!   layer's words ("On Ann's card, unplugged").
//! - **Background or batch** ([`super::background_original`]: the camera
//!   looks at import, the workflow source, the backfills): only the file
//!   at hand now, never a fetch from another node, which would move a
//!   whole node's library over the link and wake its disks.
//! - **At hand only** ([`here`]): what is here now, for a reader that
//!   only names the file (calibration's offer), with the reason when it
//!   is not.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use helios_core::Message;
use helios_vault::ImageId;

use super::points::{Answers, Ask, RenditionGet};
use super::service::Waited;
use super::{Answer, Handle, NotHere, Purpose, Reason, Rendition, Service};

/// How many originals interactive consumers fetch from other nodes at
/// once, in this process: Compare's and export's bound.
pub const AT_ONCE: usize = 2;

/// How long an interactive consumer waits for an original fetched from
/// another node.
pub const FETCH_WAIT: Duration = Duration::from_mins(10);

/// Where a consumer reads its photos' originals: the node's layer
/// ([`Layer`]), none ([`NoLayer`]), or a test's files (any closure).
pub trait Originals {
    /// Photo `photo`'s original, fetched from another node when only it
    /// holds one (within [`AT_ONCE`]).
    ///
    /// # Errors
    /// Why it cannot be read now, in the layer's words.
    fn fetch(&self, photo: &ImageId) -> Result<PathBuf, Message>;

    /// Photo `photo`'s original when it is at hand now: no fetch.
    ///
    /// # Errors
    /// Why it is not, in the layer's words.
    fn here(&self, photo: &ImageId) -> Result<PathBuf, Message>;
}

/// The node's layer, asked by `asker` (a command, a surface); a node
/// without one reads no photo, as [`NoLayer`].
pub struct Layer<'a> {
    service: Option<&'a Service>,
    asker: &'a str,
}

impl<'a> Layer<'a> {
    pub fn new(service: Option<&'a Service>, asker: &'a str) -> Self {
        Self { service, asker }
    }
}

impl Originals for Layer<'_> {
    fn fetch(&self, photo: &ImageId) -> Result<PathBuf, Message> {
        match self.service {
            Some(service) => fetch(service, photo, self.asker),
            None => NoLayer.fetch(photo),
        }
    }

    fn here(&self, photo: &ImageId) -> Result<PathBuf, Message> {
        match self.service {
            Some(service) => here(service, photo),
            None => NoLayer.here(photo),
        }
    }
}

/// No layer (a node started without one): no photo is read.
pub struct NoLayer;

impl Originals for NoLayer {
    fn fetch(&self, _: &ImageId) -> Result<PathBuf, Message> {
        Err(no_layer())
    }

    fn here(&self, _: &ImageId) -> Result<PathBuf, Message> {
        Err(no_layer())
    }
}

/// A test's files: both reads ask the closure.
impl<F> Originals for F
where
    F: Fn(&ImageId) -> Result<PathBuf, Message>,
{
    fn fetch(&self, photo: &ImageId) -> Result<PathBuf, Message> {
        self(photo)
    }

    fn here(&self, photo: &ImageId) -> Result<PathBuf, Message> {
        self(photo)
    }
}

fn no_layer() -> Message {
    Message::new(
        "photo-no-layer",
        "This node runs no photo access layer: no photo can be read",
    )
}

/// Photo `photo`'s original at hand now, or why not: the node holding it
/// named when only another node does.
///
/// # Errors
/// The layer's reason, or the node it is on, not fetched.
pub fn here(service: &Service, photo: &ImageId) -> Result<PathBuf, Message> {
    match service.at_hand(photo, Rendition::Original) {
        Ok(handle) => file_of(handle),
        Err(NotHere::Unavailable(reason)) => Err(reason.message()),
        Err(NotHere::On(node)) => Err(Message::new(
            "photo-on-node-not-fetched",
            "On { $node }, not fetched yet",
        )
        .with("node", node)),
    }
}

/// Photo `photo`'s original for an interactive consumer: the file at
/// hand, else fetched from the node holding it once one of [`AT_ONCE`]
/// places is free, waited for up to [`FETCH_WAIT`].
///
/// # Errors
/// The layer's reason: no copy known, its card unplugged, its node
/// offline, the fetch failed, or still coming after [`FETCH_WAIT`].
pub fn fetch(service: &Service, photo: &ImageId, asker: &str) -> Result<PathBuf, Message> {
    let node = match service.at_hand(photo, Rendition::Original) {
        Ok(handle) => return file_of(handle),
        Err(NotHere::Unavailable(reason)) => return Err(reason.message()),
        Err(NotHere::On(node)) => node,
    };
    let _place = FETCHES.take();
    let hex = photo.hex();
    let ask = Ask {
        photos: vec![hex.clone()],
        rendition: Rendition::Original,
        purpose: Purpose::Show,
        asker: asker.to_string(),
        view: None,
    };
    let mut answers = service
        .hooks()
        .alter::<RenditionGet>(ask, Answers::default())
        .value;
    let answer = match answers.answers.remove(&hex) {
        Some(Answer::Coming { ticket }) => match service.wait(&ticket, FETCH_WAIT) {
            Waited::Ended(ended) => ended,
            Waited::Cancelled => Answer::Unavailable {
                reason: Reason::FetchFailed {
                    driver: node.clone(),
                    detail: "cancelled".into(),
                },
            },
            // Asked by no view: never dropped; said as waiting if it were.
            Waited::Dropped => Answer::Unavailable {
                reason: Reason::Queued,
            },
            // Left running: the next ask joins it.
            Waited::Running | Waited::Unknown => Answer::Unavailable {
                reason: Reason::Coming {
                    from: node.clone(),
                    done: 0,
                    total: 0,
                },
            },
        },
        Some(answer) => answer,
        None => Answer::Unavailable {
            reason: Reason::NoCopy,
        },
    };
    match answer {
        Answer::Ready { handle } => file_of(handle),
        Answer::Unavailable { reason } => Err(reason.message()),
        Answer::Coming { .. } => Err(Reason::Coming {
            from: node,
            done: 0,
            total: 0,
        }
        .message()),
    }
}

/// The file a handle names.
fn file_of(handle: Handle) -> Result<PathBuf, Message> {
    match handle {
        Handle::Path { path } => Ok(path),
        other => Err(Reason::Unreadable {
            detail: format!("served as {other:?}, not a file"),
        }
        .message()),
    }
}

/// The places of the fetches from other nodes, in this process.
struct Places {
    taken: Mutex<usize>,
    freed: Condvar,
}

static FETCHES: Places = Places {
    taken: Mutex::new(0),
    freed: Condvar::new(),
};

/// One place taken, given back when dropped.
struct Place(&'static Places);

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = self.0.taken.lock().unwrap_or_else(PoisonError::into_inner);
        *taken = taken.saturating_sub(1);
        drop(taken);
        self.0.freed.notify_one();
    }
}

impl Places {
    /// Waits for a place.
    fn take(&'static self) -> Place {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while *taken >= AT_ONCE {
            taken = self
                .freed
                .wait(taken)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *taken += 1;
        Place(self)
    }
}
