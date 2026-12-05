//! The layer's scheduler of the fetches waiting for a driver: one for
//! every consumer, not one per view (the design note, section 4.3).
//!
//! A fetch that is not at hand waits for a slot of its driver
//! ([`super::Limits`]); the scheduler says which waiting fetch takes the
//! next slot. Each is ranked by its [`Class`], then its place in its
//! class, then the order it was asked:
//!
//! 1. [`Class::Visible`]: a photo a view shows now, in the view's order;
//!    an ask for a photo shown now that names no view ([`Purpose::Show`],
//!    a display of one photo) comes first of all.
//! 2. [`Class::Ahead`]: the next screen in the scroll direction, nearest
//!    first ([`Purpose::Near`] asks too).
//! 3. [`Class::View`]: the rest of a view's photos.
//! 4. [`Class::Background`]: background work ([`Purpose::Fill`]).
//!
//! Views say what they show with [`Visible`] (`helios.photo.visible`): a
//! declaration of interest, debounced by the view. Each one re-ranks the
//! waiting fetches, and drops those a view asked whose photo is in no
//! view's sight any more (it scrolled away before its fetch started, or
//! it was the rest of the view): the asker hears
//! [`super::Reason::Queued`] and asks again later, at the tail of its own
//! queue, so a view's threads are never held by photos out of sight.
//! A fetch already running is never dropped: it finishes, and its result
//! is cached. A fetch asked by no view (Compare, the loupe, an export) is
//! ranked, never dropped.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::{Purpose, Ticket};

/// The way a view scrolled last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Not scrolled yet (its first screen), or no direction known.
    #[default]
    Still,
    /// Towards the end of its order.
    Forward,
    /// Towards its start.
    Backward,
}

/// What a view shows: `helios.photo.visible`'s input. A view that shows
/// nothing any more (closed) says so with no `ids`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visible {
    /// The view (`library.grid`).
    pub view: String,
    /// The photos it shows now, their ids in hex, in its order.
    pub ids: Vec<String>,
    /// The next screen in the scroll direction, nearest first.
    #[serde(default)]
    pub ahead: Vec<String>,
    #[serde(default)]
    pub direction: Direction,
}

/// How soon a waiting fetch is wanted, first first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Shown now.
    Visible,
    /// The next screen in the scroll direction.
    Ahead,
    /// The rest of a view.
    View,
    /// Background work.
    Background,
}

/// Where a waiting fetch stands in the queue: its class and its place in
/// it, then the order it was asked. Smaller is sooner.
pub type Rank = (Class, usize, u64);

/// A fetch the scheduler knows, from its ask to its end.
#[derive(Clone, Debug)]
struct Fetch {
    photo: String,
    purpose: Purpose,
    /// Asked by a view only: dropped when it leaves every view's sight.
    by_view: bool,
    /// The order it was asked.
    seq: u64,
    /// The driver whose slot it waits for, once it waits for one.
    on: Option<String>,
    /// Being served: no longer ranked, never dropped.
    running: bool,
}

/// The scheduler's state: the views' declarations and the fetches not
/// ended. It does no I/O and holds no lock: the service holds it.
#[derive(Debug, Default)]
pub struct Scheduler {
    views: BTreeMap<String, Visible>,
    /// Each photo in a view's sight: its best class and place there.
    sight: HashMap<String, (Class, usize)>,
    fetches: BTreeMap<Ticket, Fetch>,
    seq: u64,
}

impl Scheduler {
    /// A fetch `ticket` of `photo` starts, asked for `purpose`, by a view
    /// (`by_view`) or not.
    pub fn asked(&mut self, ticket: &Ticket, photo: &str, purpose: Purpose, by_view: bool) {
        self.seq += 1;
        self.fetches.insert(
            ticket.clone(),
            Fetch {
                photo: photo.to_string(),
                purpose,
                by_view,
                seq: self.seq,
                on: None,
                running: false,
            },
        );
    }

    /// Fetch `ticket` is asked again (the same photo and rendition, by
    /// another view or consumer): one fetch, ranked by its most urgent
    /// ask, and never dropped once a consumer outside the views asks it.
    pub fn joined(&mut self, ticket: &Ticket, purpose: Purpose, by_view: bool) {
        if let Some(fetch) = self.fetches.get_mut(ticket) {
            fetch.purpose = fetch.purpose.min(purpose);
            fetch.by_view &= by_view;
        }
    }

    /// Fetch `ticket` waits for a slot of `driver`.
    pub fn waits(&mut self, ticket: &Ticket, driver: &str) {
        if let Some(fetch) = self.fetches.get_mut(ticket) {
            fetch.on = Some(driver.to_string());
            fetch.running = false;
        }
    }

    /// Fetch `ticket` took its slot: it runs, and is no longer ranked.
    pub fn started(&mut self, ticket: &Ticket) {
        if let Some(fetch) = self.fetches.get_mut(ticket) {
            fetch.on = None;
            fetch.running = true;
        }
    }

    /// Fetch `ticket` ended (or was dropped, or cancelled).
    pub fn ended(&mut self, ticket: &Ticket) {
        self.fetches.remove(ticket);
    }

    /// Whether `ticket` is the first of the fetches waiting for `driver`.
    pub fn is_next(&self, ticket: &Ticket, driver: &str) -> bool {
        self.fetches
            .iter()
            .filter(|(_, f)| !f.running && f.on.as_deref() == Some(driver))
            .min_by_key(|(t, f)| (self.rank_of(f), (*t).clone()))
            .is_some_and(|(t, _)| t == ticket)
    }

    /// Where `ticket` stands, while it is known.
    pub fn rank(&self, ticket: &Ticket) -> Option<Rank> {
        self.fetches.get(ticket).map(|f| self.rank_of(f))
    }

    /// The fetches not running yet, first first: each ticket, photo and
    /// rank.
    pub fn waiting(&self) -> Vec<(Ticket, String, Rank)> {
        let mut out: Vec<_> = self
            .fetches
            .iter()
            .filter(|(_, f)| !f.running)
            .map(|(t, f)| (t.clone(), f.photo.clone(), self.rank_of(f)))
            .collect();
        out.sort_by(|a, b| (a.2, &a.0).cmp(&(b.2, &b.0)));
        out
    }

    /// Whether any fetch not running yet is ranked at `class` or sooner:
    /// background work (an idle prewarm) steps aside while one is.
    pub fn waiting_at(&self, class: Class) -> bool {
        self.fetches
            .values()
            .any(|f| !f.running && self.rank_of(f).0 <= class)
    }

    /// Whether fetch `ticket` waits for a slot (not running yet).
    pub fn is_waiting(&self, ticket: &Ticket) -> bool {
        self.fetches.get(ticket).is_some_and(|f| !f.running)
    }

    /// A view says what it shows: the waiting fetches are re-ranked, and
    /// those a view asked whose photo is in no view's sight now are
    /// dropped (their tickets returned, forgotten here). A running fetch
    /// is never dropped.
    pub fn declare(&mut self, visible: Visible) -> Vec<Ticket> {
        if visible.ids.is_empty() && visible.ahead.is_empty() {
            self.views.remove(&visible.view);
        } else {
            self.views.insert(visible.view.clone(), visible);
        }
        self.sight.clear();
        for view in self.views.values() {
            let classes = [(Class::Visible, &view.ids), (Class::Ahead, &view.ahead)];
            for (class, ids) in classes {
                for (place, id) in ids.iter().enumerate() {
                    let best = self.sight.entry(id.clone()).or_insert((class, place));
                    *best = (*best).min((class, place));
                }
            }
        }
        let dropped: Vec<Ticket> = self
            .fetches
            .iter()
            .filter(|(_, f)| {
                f.by_view
                    && !f.running
                    && f.purpose != Purpose::Fill
                    && !self.sight.contains_key(&f.photo)
            })
            .map(|(t, _)| t.clone())
            .collect();
        for ticket in &dropped {
            self.fetches.remove(ticket);
        }
        dropped
    }

    fn rank_of(&self, fetch: &Fetch) -> Rank {
        let (class, place) = match (fetch.purpose, self.sight.get(&fetch.photo)) {
            (Purpose::Fill, _) => (Class::Background, 0),
            (_, Some(&seen)) => seen,
            // Shown now by a display that names no view: first of all.
            (Purpose::Show, None) if !fetch.by_view => (Class::Visible, 0),
            (Purpose::Near, None) => (Class::Ahead, usize::MAX),
            (Purpose::Show, None) => (Class::View, 0),
        };
        (class, place, fetch.seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(n: u32) -> Ticket {
        Ticket(format!("t{n}"))
    }

    fn ids(range: std::ops::Range<u32>) -> Vec<String> {
        range.map(|n| format!("p{n}")).collect()
    }

    fn order(s: &Scheduler) -> Vec<String> {
        s.waiting().into_iter().map(|(_, p, _)| p).collect()
    }

    #[test]
    fn the_visible_come_first_then_ahead_then_the_view_then_background() {
        let mut s = Scheduler::default();
        assert!(
            s.declare(Visible {
                view: "grid".into(),
                ids: vec!["p5".into(), "p4".into()],
                ahead: vec!["p7".into()],
                direction: Direction::Forward,
            })
            .is_empty()
        );
        s.asked(&t(99), "bg", Purpose::Fill, false);
        s.waits(&t(99), "node");
        for n in 0..10 {
            s.asked(&t(n), &format!("p{n}"), Purpose::Show, true);
            s.waits(&t(n), "node");
        }
        let order = order(&s);
        assert_eq!(&order[..3], ["p5", "p4", "p7"]);
        assert_eq!(order.last().map(String::as_str), Some("bg"));
        assert!(s.is_next(&t(5), "node"));
        assert!(s.waiting_at(Class::Visible));
        let mut idle = Scheduler::default();
        idle.asked(&t(1), "bg", Purpose::Fill, false);
        assert!(!idle.waiting_at(Class::View) && idle.waiting_at(Class::Background));
        assert!(!s.is_next(&t(5), "disk"), "another driver's queue");
    }

    #[test]
    fn a_scroll_drops_what_left_sight_before_it_started() {
        let mut s = Scheduler::default();
        s.declare(Visible {
            view: "grid".into(),
            ids: ids(0..3),
            ahead: ids(3..7),
            direction: Direction::Forward,
        });
        for n in 0..10 {
            s.asked(&t(n), &format!("p{n}"), Purpose::Show, true);
            s.waits(&t(n), "node");
        }
        // p0 runs.
        s.started(&t(0));
        let dropped = s.declare(Visible {
            view: "grid".into(),
            ids: ids(7..10),
            direction: Direction::Forward,
            ..Visible::default()
        });
        let mut dropped: Vec<_> = dropped.into_iter().map(|t| t.0).collect();
        dropped.sort();
        assert_eq!(dropped, ["t1", "t2", "t3", "t4", "t5", "t6"]);
        assert_eq!(order(&s), ["p7", "p8", "p9"]);
        assert!(s.rank(&t(0)).is_some(), "the running one is kept");
    }

    #[test]
    fn an_ask_from_outside_the_views_is_ranked_never_dropped() {
        let mut s = Scheduler::default();
        s.asked(&t(1), "loupe", Purpose::Show, false);
        s.waits(&t(1), "node");
        s.asked(&t(2), "cell", Purpose::Show, true);
        s.waits(&t(2), "node");
        let dropped = s.declare(Visible {
            view: "grid".into(),
            ids: vec!["other".into()],
            ..Visible::default()
        });
        assert_eq!(dropped, [t(2)]);
        assert_eq!(order(&s), ["loupe"]);
        // Joined by a consumer outside the views: kept from then on.
        s.asked(&t(3), "both", Purpose::Fill, true);
        s.waits(&t(3), "node");
        s.joined(&t(3), Purpose::Show, false);
        assert!(s.declare(Visible::default()).is_empty());
        assert_eq!(s.rank(&t(3)).map(|r| r.0), Some(Class::Visible));
    }

    #[test]
    fn two_views_share_their_sight() {
        let mut s = Scheduler::default();
        for (view, id) in [("a", "p9"), ("b", "p1")] {
            s.declare(Visible {
                view: view.into(),
                ids: vec![id.into()],
                ..Visible::default()
            });
        }
        for n in [1, 3, 9] {
            s.asked(&t(n), &format!("p{n}"), Purpose::Show, true);
            s.waits(&t(n), "node");
        }
        // View a scrolls: p3 never was in sight, p9 left it.
        let mut dropped = s.declare(Visible {
            view: "a".into(),
            ids: vec!["p5".into()],
            ..Visible::default()
        });
        dropped.sort();
        assert_eq!(dropped, [t(3), t(9)]);
        assert_eq!(order(&s), ["p1"], "still in view b's sight");
        // View b closes: p1 left every sight.
        assert_eq!(
            s.declare(Visible {
                view: "b".into(),
                ..Visible::default()
            }),
            [t(1)]
        );
    }
}
