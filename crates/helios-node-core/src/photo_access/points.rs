//! The layer's points on the bus (the design note, section 2): the asks,
//! the collect point the drivers answer, and the facts that follow a
//! fetch. Image bytes never go on the bus: answers and facts carry
//! [`Handle`]s.
//!
//! | point | kind | input | value |
//! |---|---|---|---|
//! | [`GET`] | request | [`Ask`] | [`Answers`], one per photo |
//! | [`CANCEL`] | request | [`CancelAsk`] | [`Cancelled`] |
//! | [`VISIBLE`] | request | [`Visible`] | the fetches dropped |
//! | [`PENDING`] | request | [`PendingAsk`] | the fetches not ended, each [`Pending`] |
//! | [`DRIVERS`] | collect | [`DriversAsk`] | each driver's [`Offer`]s |
//!
//! The facts ([`Ready`], [`Coming`], [`Unavailable`]) are declared in the
//! crate's fact table, relayable, so the desktop hears them from its
//! node. A cache hit makes no fact: it is answered in the ask's value.
//! The asks are batched: one ask carries many photos.

use std::collections::BTreeMap;

use bus_contract::{Bus as HookBus, Point, PointDecl, PointId, PointKind, Refused};
use helios_core::Event;
use helios_vault::Location;
use serde::{Deserialize, Serialize};

pub use super::scheduler::{Direction, Visible};
use super::service::Pending;
use super::{Answer, Handle, Offer, Purpose, Reason, Rendition, Ticket};

/// The ask for renditions of photos.
pub const GET: &str = "helios.photo.rendition.get";
/// The ask to cancel a fetch.
pub const CANCEL: &str = "helios.photo.rendition.cancel";
/// What a view shows: the scheduler's declaration of interest.
pub const VISIBLE: &str = "helios.photo.visible";
/// The fetches not ended, queued or running: what a cell shows.
pub const PENDING: &str = "helios.photo.pending";
/// The drivers' offers, collected.
pub const DRIVERS: &str = "helios.photo.drivers";

/// Who publishes the layer's facts.
pub const SOURCE: &str = "photo_access";

/// An ask for one rendition of several photos.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// The photos, their ids in hex.
    pub photos: Vec<String>,
    pub rendition: Rendition,
    #[serde(default)]
    pub purpose: Purpose,
    /// Who asks (a surface, a command, an agent): logs and Activity.
    pub asker: String,
    /// The view whose cells ask it (`library.grid`), if any: such a fetch
    /// is dropped before it starts once its photo leaves every view's
    /// sight ([`VISIBLE`]); one asked by no view is never dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
}

/// The answer to an ask: one per photo asked, by its id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    pub answers: BTreeMap<String, Answer>,
}

impl Answers {
    /// Keeps the answers for the photos `asked` alone: an answer for
    /// another photo is refused, never shown as one asked. The ids
    /// refused, for the log.
    pub fn keep_asked(&mut self, asked: &[String]) -> Vec<String> {
        let refused: Vec<String> = self
            .answers
            .keys()
            .filter(|id| !asked.contains(id))
            .cloned()
            .collect();
        for id in &refused {
            self.answers.remove(id);
        }
        refused
    }
}

/// `helios.photo.rendition.get`: answered at once from the cache and the
/// availability facts, any fetch answered [`Answer::Coming`].
#[derive(Debug)]
pub struct RenditionGet;

impl Point for RenditionGet {
    const ID: PointId = PointId::new(GET);
    const KIND: PointKind = PointKind::Request;
    type Input = Ask;
    type Value = Answers;
}

/// An ask to cancel the fetch `ticket`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelAsk {
    pub ticket: Ticket,
}

/// What a cancel did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cancelled {
    /// The fetch was stopped (or had ended).
    Done,
    /// No fetch has that ticket.
    #[default]
    Unknown,
}

/// `helios.photo.rendition.cancel`.
#[derive(Debug)]
pub struct RenditionCancel;

impl Point for RenditionCancel {
    const ID: PointId = PointId::new(CANCEL);
    const KIND: PointKind = PointKind::Request;
    type Input = CancelAsk;
    type Value = Cancelled;
}

/// `helios.photo.visible`: a view says what it shows (debounced by the
/// view), the scheduler re-ranks the fetches waiting and drops those that
/// left sight before they started. The value: how many were dropped.
#[derive(Debug)]
pub struct PhotoVisible;

impl Point for PhotoVisible {
    const ID: PointId = PointId::new(VISIBLE);
    const KIND: PointKind = PointKind::Request;
    type Input = Visible;
    type Value = usize;
}

/// An ask of the fetches not ended: those of `photos` (every photo when
/// empty), of `rendition` (any when not given).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAsk {
    #[serde(default)]
    pub photos: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendition: Option<Rendition>,
}

/// `helios.photo.pending`: the fetches not ended, each queued (its class
/// and place) or running: what a view's cells and a status bar show, read
/// from the layer, never guessed.
#[derive(Debug)]
pub struct PhotoPending;

impl Point for PhotoPending {
    const ID: PointId = PointId::new(PENDING);
    const KIND: PointKind = PointKind::Request;
    type Input = PendingAsk;
    type Value = Vec<Pending>;
}

/// A photo's copies, as the vault knows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoCopies {
    /// The photo's id in hex.
    pub photo: String,
    pub copies: Vec<Location>,
}

/// What the drivers are asked to offer for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriversAsk {
    pub photos: Vec<PhotoCopies>,
    pub rendition: Rendition,
}

/// `helios.photo.drivers`: each driver adds its offers for the photos
/// asked; the layer ranks them and hard-codes no driver. A collect
/// point: it never crosses processes, and the drivers live in the
/// process that holds the vault.
#[derive(Debug)]
pub struct PhotoDrivers;

impl Point for PhotoDrivers {
    const ID: PointId = PointId::new(DRIVERS);
    const KIND: PointKind = PointKind::Collect;
    type Input = DriversAsk;
    type Value = Vec<Offer>;
}

/// The layer's points.
pub const POINTS: &[PointDecl] = &[
    PointDecl::of::<RenditionGet>(
        "Renditions of photos asked (thumb.256, thumb.1024, preview, original, stream), batched: each photo answered at once, ready with a handle (a path, a cache slot, a stream ticket), coming with a ticket, or unavailable with its reason",
    )
    .fail_closed(),
    PointDecl::of::<RenditionCancel>(
        "A fetch of a rendition cancelled by its ticket: done, or unknown",
    )
    .fail_closed(),
    PointDecl::of::<PhotoVisible>(
        "What a view shows (view, the photos in sight in its order, the next screen in the scroll direction, the direction), debounced: the fetches waiting are re-ranked, those that left sight before they started dropped",
    )
    .fail_closed(),
    PointDecl::of::<PhotoPending>(
        "The fetches not ended of the photos asked (all when none named), of a rendition or any: each queued with its class and place, or running; what a view's cells show",
    )
    .fail_closed(),
    PointDecl::of::<PhotoDrivers>(
        "The photo-access drivers' offers for the copies of the photos asked (renditions served at the source, cost, availability), which the layer ranks",
    ),
];

/// Declares [`POINTS`] on `bus` (once).
pub fn declare(bus: &dyn HookBus) {
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios::node", "photo access: {refused}");
        }
    }
}

/// A fetch ended with its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub ticket: Ticket,
    pub photo: String,
    pub rendition: Rendition,
    pub handle: Handle,
}

impl Event for Ready {
    const KIND: &'static str = "helios.photo.rendition.ready";
}

/// A fetch's progress, coalesced (a few a second at most).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coming {
    pub ticket: Ticket,
    pub photo: String,
    /// The rendition fetched (none from a node that did not say it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendition: Option<Rendition>,
    /// The driver's or the node's name.
    pub from: String,
    pub done: u64,
    /// 0 while unknown.
    pub total: u64,
}

impl Event for Coming {
    const KIND: &'static str = "helios.photo.rendition.coming";
}

/// A fetch ended without bytes, or a photo ready became unavailable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unavailable {
    /// The fetch, when one ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<Ticket>,
    pub photo: String,
    pub rendition: Rendition,
    pub reason: Reason,
}

impl Event for Unavailable {
    const KIND: &'static str = "helios.photo.rendition.unavailable";
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_points_are_helios_s_and_declared_once() {
        let bus = egui_pop_hooks::Kernel::new();
        declare(&bus);
        declare(&bus);
        let ids: Vec<_> = bus.points().into_iter().map(|p| p.id).collect();
        for id in [GET, CANCEL, VISIBLE, PENDING, DRIVERS] {
            assert!(ids.contains(&id), "{id} not declared: {ids:?}");
        }
        for kind in [Ready::KIND, Coming::KIND, Unavailable::KIND] {
            assert!(kind.starts_with("helios.photo.rendition."), "{kind}");
        }
    }

    /// An answer for a photo not asked is refused, never shown as the
    /// photo asked (a wrong photo shown may be rated or deleted).
    #[test]
    fn an_answer_for_a_photo_not_asked_is_refused() {
        let ready = |p: &str| Answer::Ready {
            handle: super::super::Handle::Path { path: p.into() },
        };
        let mut answers = Answers {
            answers: BTreeMap::from([
                ("28cae738".to_string(), ready("/a.jpg")),
                ("2722c069".to_string(), ready("/b.jpg")),
            ]),
        };
        let refused = answers.keep_asked(&["28cae738".to_string()]);
        assert_eq!(refused, ["2722c069"]);
        assert_eq!(
            answers.answers.keys().collect::<Vec<_>>(),
            ["28cae738"],
            "the photo asked alone"
        );
        assert!(answers.keep_asked(&["28cae738".to_string()]).is_empty());
    }

    #[test]
    fn an_ask_reads_with_its_default_purpose() {
        let ask: Ask = serde_json::from_value(json!({
            "photos": ["a", "b"], "rendition": "thumb.1024", "asker": "grid"
        }))
        .unwrap();
        assert_eq!(ask.purpose, Purpose::Fill);
        assert_eq!(ask.rendition, Rendition::Thumb1024);
    }

    #[test]
    fn the_facts_carry_no_bytes() {
        let ready = Ready {
            ticket: Ticket("t".into()),
            photo: "p".into(),
            rendition: Rendition::Original,
            handle: Handle::Path {
                path: "/cache/p".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({ "ticket": "t", "photo": "p", "rendition": "original",
                    "handle": { "handle": "path", "path": "/cache/p" } })
        );
        let gone = Unavailable {
            ticket: None,
            photo: "p".into(),
            rendition: Rendition::Thumb256,
            reason: Reason::NoCopy,
        };
        assert_eq!(
            serde_json::to_value(&gone).unwrap(),
            json!({ "photo": "p", "rendition": "thumb.256", "reason": { "reason": "no_copy" } })
        );
    }
}
