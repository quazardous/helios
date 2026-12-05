//! The layer's service, in the node (the design note, sections 2 and 4):
//! it answers `helios.photo.rendition.get` and `.cancel`, and has the
//! drivers' offers served.
//!
//! An ask is answered at once, never waiting on I/O: the photos' copies
//! come from the vault, the drivers' offers from `helios.photo.drivers`
//! (a stat at most), ranked by [`super::driver::rank`]. The best offer
//! **at hand** (a cache entry, a local file read in place) answers ready;
//! any other is served on a thread of the service's and answered coming,
//! with a ticket, the end said by the facts `ready` or `unavailable`, and
//! the progress by `coming` (coalesced). A photo with no offer available
//! answers unavailable with the best offer's reason. A serve that fails
//! moves on to the next offer; the same photo and rendition asked again
//! while fetched get the same ticket.
//!
//! A stream ticket ([`Service::stream`]) hands a file's bytes to a client
//! that keeps no copy, a chunk at a time (the CLI's `photo get`).
//!
//! The fetches waiting for a driver's slot are ordered by one
//! [`Scheduler`] for every consumer and driver: the photos the views show
//! first, then the next screen in the scroll direction, then the rest of
//! a view, then background work. A view's declaration
//! (`helios.photo.visible`, [`Service::visible`]) re-ranks them and drops
//! the ones a view asked that left its sight before they started: they
//! end [`Waited::Dropped`], their asker hears [`Reason::Queued`]. What
//! waits and what runs is [`Service::pending`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use bus_contract::{Bus as HookBus, ListenOpts};
use helios_core::Bus;
use helios_vault::{ImageId, Location};

use super::driver::rank;
use super::points::{
    self, Answers, Ask, Cancelled, Coming, DriversAsk, PendingAsk, PhotoCopies, PhotoDrivers,
    PhotoPending, PhotoVisible, Ready, RenditionCancel, RenditionGet, Unavailable,
};
use super::scheduler::{Class, Scheduler, Visible};
use super::{
    Answer, Availability, Driver, Handle, Offer, Purpose, Reason, Rendition, ServeError, Serving,
};
use super::{Ticket, Tier};

/// A photo's copies, as the vault knows them.
pub type Copies = Arc<dyn Fn(&ImageId) -> Result<Vec<Location>, String> + Send + Sync>;

/// The owner of the service's listeners.
pub const OWNER: &str = "helios.photo";

/// How often a fetch's progress is said, at most.
pub const COMING_EVERY: Duration = Duration::from_millis(250);

/// How many ended fetches are kept for [`Service::wait`].
const KEPT: usize = 512;

/// How a fetch stands, for [`Service::wait`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waited {
    /// It ended: ready or unavailable.
    Ended(Answer),
    /// It was cancelled.
    Cancelled,
    /// It was dropped before it started: its photo left every view's
    /// sight ([`Service::visible`]). Asked again when wanted.
    Dropped,
    /// Still under way when the wait ended.
    Running,
    /// No fetch has that ticket (or it ended long ago).
    Unknown,
}

/// A chunk of a stream ticket's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub bytes: Vec<u8>,
    /// The stream's whole size.
    pub total: u64,
    /// The last chunk: the ticket is gone after it.
    pub eof: bool,
}

#[derive(Default)]
struct State {
    /// Same bytes, one fetch: the ticket of each photo and rendition
    /// under way.
    fetching: BTreeMap<(String, Rendition), Ticket>,
    running: BTreeMap<Ticket, Serving>,
    ended: BTreeMap<Ticket, Waited>,
    order: VecDeque<Ticket>,
    streams: BTreeMap<Ticket, PathBuf>,
    /// Where each fetch under way comes from ([`Driver::source`]).
    from: BTreeMap<Ticket, Arc<Mutex<String>>>,
    /// Serves running, by driver.
    busy: BTreeMap<String, usize>,
    /// The order the fetches waiting for a slot take it.
    scheduler: Scheduler,
    /// The fetches dropped by a view's declaration, until they end.
    dropped: BTreeSet<Ticket>,
}

/// A fetch not ended, for a display ([`Service::pending`],
/// `helios.photo.pending`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pending {
    /// The photo, its id in hex.
    pub photo: String,
    pub rendition: Rendition,
    pub ticket: Ticket,
    /// Said flat beside the photo: `"state": "queued"` with its class and
    /// place, or `"state": "running"`.
    #[serde(flatten)]
    pub state: PendingState,
}

/// Where a fetch not ended stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PendingState {
    /// Waiting for a driver's slot: its class, and its place in the queue
    /// of every fetch waiting (0: the next to start).
    Queued { class: Class, place: usize },
    /// Being served.
    Running,
}

/// Where a photo's rendition would come from ([`Service::best`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Best {
    /// The best offer: its copy names the file.
    pub offer: Offer,
    /// Whether it is here now (a file read in place, a cache entry): an
    /// ask answers it ready, no fetch started.
    pub at_hand: bool,
    /// Where it comes from ([`Driver::source`]): a node's name.
    pub from: String,
}

/// Why a rendition is not at hand ([`Service::at_hand`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotHere {
    /// It cannot be read now, and why.
    Unavailable(Reason),
    /// Its best copy is on another node (its name): an ask fetches it.
    On(String),
}

/// The photo-access layer of a node.
pub struct Service {
    copies: Copies,
    hooks: Arc<dyn HookBus>,
    facts: Arc<Bus>,
    drivers: Mutex<Vec<Arc<dyn Driver>>>,
    state: Mutex<State>,
    changed: Condvar,
    next: AtomicU64,
    /// The library's caches, whose owner keeps the originals' quota.
    caches: std::sync::OnceLock<Arc<super::cache::Caches>>,
}

impl Service {
    /// The layer over `copies`, its drivers heard on `hooks`, its facts
    /// said on `facts`; it answers the asks once [`Service::listen`]s.
    pub fn new(copies: Copies, hooks: Arc<dyn HookBus>, facts: Arc<Bus>) -> Arc<Self> {
        points::declare(&*hooks);
        Arc::new(Self {
            copies,
            hooks,
            facts,
            drivers: Mutex::default(),
            state: Mutex::default(),
            changed: Condvar::new(),
            next: AtomicU64::new(1),
            caches: std::sync::OnceLock::new(),
        })
    }

    /// Serves a library whose caches are `caches` (set once; a second
    /// call is ignored): their owner's quota is the one `photo.get`'s
    /// `cache_max` sets.
    pub fn set_caches(&self, caches: Arc<super::cache::Caches>) {
        let _ = self.caches.set(caches);
    }

    /// Answers `helios.photo.rendition.get`, `.cancel` and
    /// `helios.photo.visible` on its bus.
    ///
    /// # Errors
    /// The bus refused a listener (one of the same id already there).
    pub fn listen(self: &Arc<Self>) -> Result<(), String> {
        let me: Weak<Self> = Arc::downgrade(self);
        self.hooks
            .listen::<RenditionGet>(
                format!("{}.service", points::GET),
                ListenOpts::new().owner(OWNER),
                move |ask, answers| {
                    if let Some(me) = me.upgrade() {
                        *answers = me.ask(ask);
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())?;
        let me: Weak<Self> = Arc::downgrade(self);
        self.hooks
            .listen::<RenditionCancel>(
                format!("{}.service", points::CANCEL),
                ListenOpts::new().owner(OWNER),
                move |ask, done| {
                    if let Some(me) = me.upgrade() {
                        *done = me.cancel(&ask.ticket);
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())?;
        let me: Weak<Self> = Arc::downgrade(self);
        self.hooks
            .listen::<PhotoVisible>(
                format!("{}.service", points::VISIBLE),
                ListenOpts::new().owner(OWNER),
                move |visible, dropped| {
                    if let Some(me) = me.upgrade() {
                        *dropped += me.visible(visible.clone());
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())?;
        let me: Weak<Self> = Arc::downgrade(self);
        self.hooks
            .listen::<PhotoPending>(
                format!("{}.service", points::PENDING),
                ListenOpts::new().owner(OWNER),
                move |ask, pending| {
                    if let Some(me) = me.upgrade() {
                        pending.extend(me.pending_for(ask));
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())
    }

    /// Adds `driver`: it offers on `helios.photo.drivers` (a cache offer
    /// only for what it holds) and serves what the service picks of it.
    ///
    /// # Errors
    /// The bus refused its listener (a driver of the same id already
    /// there).
    pub fn add_driver(&self, driver: Arc<dyn Driver>) -> Result<(), String> {
        let offers = driver.clone();
        self.hooks
            .listen::<PhotoDrivers>(
                format!("{}.{}", points::DRIVERS, driver.id()),
                ListenOpts::new().owner(OWNER),
                move |ask, out| {
                    for photo in &ask.photos {
                        let Ok(id) = ImageId::from_hex(&photo.photo) else {
                            continue;
                        };
                        out.extend(offers.offers(&id, &photo.copies).into_iter().filter(|o| {
                            o.cost.tier != Tier::Cache || o.renditions.contains(&ask.rendition)
                        }));
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())?;
        self.lock_drivers().push(driver);
        Ok(())
    }

    /// The bus it answers on.
    pub fn hooks(&self) -> &Arc<dyn HookBus> {
        &self.hooks
    }

    /// The library's caches, when it has them.
    pub fn caches(&self) -> Option<&Arc<super::cache::Caches>> {
        self.caches.get()
    }

    /// Where fetch `ticket` comes from (a node's name), while it runs.
    pub fn from(&self, ticket: &Ticket) -> Option<String> {
        let from = self.lock().from.get(ticket).cloned()?;
        let said = from.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Some(said)
    }

    fn lock_drivers(&self) -> MutexGuard<'_, Vec<Arc<dyn Driver>>> {
        self.drivers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn driver(&self, id: &str) -> Option<Arc<dyn Driver>> {
        self.lock_drivers().iter().find(|d| d.id() == id).cloned()
    }

    /// Answers `ask`, each photo at once: ready, coming or unavailable.
    pub fn ask(self: &Arc<Self>, ask: &Ask) -> Answers {
        let mut answers = BTreeMap::new();
        let mut asked = Vec::new();
        for hex in &ask.photos {
            let copies = ImageId::from_hex(hex).and_then(|id| (self.copies)(&id));
            match copies {
                Ok(copies) if !copies.is_empty() => asked.push(PhotoCopies {
                    photo: hex.clone(),
                    copies,
                }),
                Ok(_) => {
                    answers.insert(hex.clone(), unavailable(Reason::NoCopy));
                }
                Err(e) => {
                    log::debug!(target: "helios::node", "photo access: {hex}: {e}");
                    answers.insert(hex.clone(), unavailable(Reason::NoCopy));
                }
            }
        }
        let want = ask.rendition;
        let collected = self.hooks.collect::<PhotoDrivers>(DriversAsk {
            photos: asked.clone(),
            rendition: want,
        });
        for failure in &collected.failures {
            log::warn!(target: "helios::node", "photo access: {failure}");
        }
        let mut offers: BTreeMap<String, Vec<Offer>> = BTreeMap::new();
        for offer in collected.parts.into_iter().flat_map(|(_, o)| o) {
            offers.entry(offer.photo.clone()).or_default().push(offer);
        }
        for photo in asked {
            let mut mine = offers.remove(&photo.photo).unwrap_or_default();
            rank(&mut mine, want);
            let answer = self.answer(&photo.photo, want, mine, ask);
            answers.insert(photo.photo, answer);
        }
        // Offers for photos not asked: refused, never served in place of
        // the photo asked.
        for (photo, stray) in &offers {
            for offer in stray {
                log::warn!(
                    target: "helios::node",
                    "photo access: refused {}'s offer for {photo}, not asked by {}",
                    offer.driver,
                    ask.asker
                );
            }
        }
        let mut answers = Answers { answers };
        for stray in answers.keep_asked(&ask.photos) {
            log::warn!(target: "helios::node", "photo access: refused an answer for {stray}, not asked by {}", ask.asker);
        }
        answers
    }

    /// Where photo `photo`'s `want` would come from, asked without
    /// serving it and without starting any fetch (an export's plan names
    /// each file and says which ones a node must send, before any is
    /// asked): the best offer, or why none can serve it now.
    ///
    /// # Errors
    /// The layer's reason: no copy known, or the best copy not reachable
    /// now (its node offline, its card unplugged).
    pub fn best(&self, photo: &ImageId, want: Rendition) -> Result<Best, Reason> {
        let copies = match (self.copies)(photo) {
            Ok(copies) if !copies.is_empty() => copies,
            Ok(_) => return Err(Reason::NoCopy),
            Err(e) => {
                log::debug!(target: "helios::node", "photo access: {}: {e}", photo.hex());
                return Err(Reason::NoCopy);
            }
        };
        let collected = self.hooks.collect::<PhotoDrivers>(DriversAsk {
            photos: vec![PhotoCopies {
                photo: photo.hex(),
                copies,
            }],
            rendition: want,
        });
        let mut offers: Vec<Offer> = collected.parts.into_iter().flat_map(|(_, o)| o).collect();
        rank(&mut offers, want);
        let offer = offers.into_iter().next().ok_or(Reason::NoCopy)?;
        if let Availability::No { reason } = &offer.available {
            return Err(reason.clone());
        }
        let driver = self.driver(&offer.driver);
        let at_hand = driver
            .as_ref()
            .is_some_and(|d| d.at_hand(&offer, want).is_some());
        let from = driver.map_or_else(|| offer.driver.clone(), |d| d.source(&offer));
        Ok(Best {
            offer,
            at_hand,
            from,
        })
    }

    /// Photo `photo`'s `want` when it is at hand now (a file read in
    /// place, a card's while it is plugged in, a cache entry), for a
    /// background run that fetches nothing: no serve, no fetch started.
    ///
    /// # Errors
    /// [`NotHere::Unavailable`] with the layer's reason (no copy known,
    /// its card unplugged, its node offline), or [`NotHere::On`] when the
    /// best copy is on another node, which an ask would fetch.
    pub fn at_hand(&self, photo: &ImageId, want: Rendition) -> Result<Handle, NotHere> {
        let best = self.best(photo, want).map_err(NotHere::Unavailable)?;
        self.driver(&best.offer.driver)
            .and_then(|d| d.at_hand(&best.offer, want))
            .ok_or(NotHere::On(best.from))
    }

    /// One photo's answer, from its ranked offers.
    fn answer(
        self: &Arc<Self>,
        photo: &str,
        want: Rendition,
        offers: Vec<Offer>,
        ask: &Ask,
    ) -> Answer {
        let Some(best) = offers.first() else {
            return unavailable(Reason::NoCopy);
        };
        if let Availability::No { reason } = &best.available {
            return unavailable(reason.clone());
        }
        if let Some(handle) = self
            .driver(&best.driver)
            .and_then(|d| d.at_hand(best, want))
        {
            return Answer::Ready { handle };
        }
        let usable = offers
            .into_iter()
            .filter(|o| o.available.is_available())
            .collect();
        Answer::Coming {
            ticket: self.fetch(photo, want, usable, ask.purpose, ask.view.is_some()),
        }
    }

    /// Starts serving `offers` in turn, or joins the fetch under way (one
    /// fetch however many views and consumers ask it), asked for
    /// `purpose`, by a view (`by_view`) or not.
    fn fetch(
        self: &Arc<Self>,
        photo: &str,
        want: Rendition,
        offers: Vec<Offer>,
        purpose: Purpose,
        by_view: bool,
    ) -> Ticket {
        let mut state = self.lock();
        if let Some(ticket) = state.fetching.get(&(photo.to_string(), want)).cloned()
            && !state.dropped.contains(&ticket)
        {
            state.scheduler.joined(&ticket, purpose, by_view);
            drop(state);
            self.changed.notify_all();
            return ticket;
        }
        let ticket = Ticket(format!(
            "photo-{}",
            self.next.fetch_add(1, Ordering::Relaxed)
        ));
        let first = offers
            .first()
            .and_then(|o| self.driver(&o.driver).map(|d| d.source(o)))
            .unwrap_or_default();
        let from = Arc::new(Mutex::new(first));
        let job = Serving::new(self.progress(&ticket, photo, want, &from));
        state
            .fetching
            .insert((photo.to_string(), want), ticket.clone());
        state.running.insert(ticket.clone(), job.clone());
        state.from.insert(ticket.clone(), from.clone());
        state.scheduler.asked(&ticket, photo, purpose, by_view);
        drop(state);
        let (me, t, p) = (Arc::clone(self), ticket.clone(), photo.to_string());
        let spawned = std::thread::Builder::new()
            .name("helios-photo-fetch".into())
            .spawn(move || {
                let outcome = me.serve(&t, &offers, want, &job, &from);
                me.end(&t, &p, want, outcome);
            });
        if let Err(e) = spawned {
            let reason = Reason::FetchFailed {
                driver: "photo access".into(),
                detail: format!("no thread: {e}"),
            };
            self.end(&ticket, photo, want, Some(Err(reason)));
        }
        ticket
    }

    /// The progress of fetch `ticket`, said as `coming` facts at most
    /// every [`COMING_EVERY`].
    fn progress(
        &self,
        ticket: &Ticket,
        photo: &str,
        want: Rendition,
        from: &Arc<Mutex<String>>,
    ) -> super::driver::Progress {
        let (facts, ticket, photo, from) = (
            self.facts.clone(),
            ticket.clone(),
            photo.to_string(),
            from.clone(),
        );
        let last: Mutex<Option<Instant>> = Mutex::default();
        Arc::new(move |done, total| {
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if last.is_some_and(|at| at.elapsed() < COMING_EVERY) {
                return;
            }
            *last = Some(Instant::now());
            let from = from.lock().unwrap_or_else(PoisonError::into_inner).clone();
            facts.publish(
                points::SOURCE,
                None,
                &Coming {
                    ticket: ticket.clone(),
                    photo: photo.clone(),
                    rendition: Some(want),
                    from,
                    done,
                    total,
                },
            );
        })
    }

    /// Serves the first of `offers` that gives a handle: `None` once
    /// cancelled (or dropped), else the handle or the last offer's reason.
    fn serve(
        &self,
        ticket: &Ticket,
        offers: &[Offer],
        want: Rendition,
        job: &Serving,
        from: &Mutex<String>,
    ) -> Option<Result<Handle, Reason>> {
        let mut last = Reason::NoCopy;
        for offer in offers {
            let Some(driver) = self.driver(&offer.driver) else {
                continue;
            };
            *from.lock().unwrap_or_else(PoisonError::into_inner) = driver.source(offer);
            if !self.take(&*driver, ticket, job) {
                return None;
            }
            let served = if job.is_cancelled() {
                Err(ServeError::Cancelled)
            } else {
                driver.serve(offer, want, job)
            };
            self.give(driver.id());
            match served {
                Ok(handle) => return Some(Ok(handle)),
                Err(ServeError::Cancelled) => return None,
                Err(ServeError::Failed(reason)) => {
                    if reason.logged() {
                        log::info!(
                            target: "helios::node",
                            "photo access: {} by {}: {reason:?}, next copy",
                            offer.photo,
                            offer.driver
                        );
                    }
                    last = reason;
                }
            }
        }
        Some(Err(last))
    }

    /// Waits until `driver` serves fewer than its limit and fetch
    /// `ticket` is the first of those waiting for it in the scheduler's
    /// order, then takes the slot: `false` when the fetch was cancelled or
    /// dropped meanwhile (no slot taken).
    fn take(&self, driver: &dyn Driver, ticket: &Ticket, job: &Serving) -> bool {
        let limit = driver.limits().per_target.max(1);
        let mut state = self.lock();
        state.scheduler.waits(ticket, driver.id());
        loop {
            if job.is_cancelled() || state.scheduler.rank(ticket).is_none() {
                return false;
            }
            let busy = state.busy.get(driver.id()).copied().unwrap_or(0);
            if busy < limit && state.scheduler.is_next(ticket, driver.id()) {
                break;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.scheduler.started(ticket);
        *state.busy.entry(driver.id().to_string()).or_default() += 1;
        true
    }

    fn give(&self, driver: &str) {
        let mut state = self.lock();
        if let Some(n) = state.busy.get_mut(driver) {
            *n = n.saturating_sub(1);
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Ends fetch `ticket`: its fact said, its waiters woken.
    fn end(
        &self,
        ticket: &Ticket,
        photo: &str,
        want: Rendition,
        outcome: Option<Result<Handle, Reason>>,
    ) {
        let dropped = outcome.is_none() && self.lock().dropped.remove(ticket);
        let waited = match outcome {
            Some(Ok(handle)) => {
                self.facts.publish(
                    points::SOURCE,
                    None,
                    &Ready {
                        ticket: ticket.clone(),
                        photo: photo.to_string(),
                        rendition: want,
                        handle: handle.clone(),
                    },
                );
                Waited::Ended(Answer::Ready { handle })
            }
            Some(Err(reason)) => {
                self.facts.publish(
                    points::SOURCE,
                    None,
                    &Unavailable {
                        ticket: Some(ticket.clone()),
                        photo: photo.to_string(),
                        rendition: want,
                        reason: reason.clone(),
                    },
                );
                Waited::Ended(unavailable(reason))
            }
            // Dropped: no fact, nothing failed; its asker asks again.
            None if dropped => Waited::Dropped,
            None => Waited::Cancelled,
        };
        let mut state = self.lock();
        let key = (photo.to_string(), want);
        if state.fetching.get(&key) == Some(ticket) {
            state.fetching.remove(&key);
        }
        state.scheduler.ended(ticket);
        state.running.remove(ticket);
        state.from.remove(ticket);
        state.ended.insert(ticket.clone(), waited);
        state.order.push_back(ticket.clone());
        while state.order.len() > KEPT {
            if let Some(old) = state.order.pop_front() {
                state.ended.remove(&old);
            }
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Cancels fetch `ticket`: done (or ended already), or unknown.
    pub fn cancel(&self, ticket: &Ticket) -> Cancelled {
        let state = self.lock();
        if let Some(job) = state.running.get(ticket) {
            job.cancel();
            drop(state);
            // A fetch waiting for its slot stops waiting.
            self.changed.notify_all();
            return Cancelled::Done;
        }
        if state.ended.contains_key(ticket) {
            Cancelled::Done
        } else {
            Cancelled::Unknown
        }
    }

    /// A view says what it shows (`helios.photo.visible`): the fetches
    /// waiting are re-ranked, and those a view asked whose photo left
    /// every view's sight are dropped before they start (they end
    /// [`Waited::Dropped`]); a running one finishes. How many were
    /// dropped.
    pub fn visible(&self, visible: Visible) -> usize {
        let mut state = self.lock();
        let dropped = state.scheduler.declare(visible);
        for ticket in &dropped {
            if let Some(job) = state.running.get(ticket) {
                job.cancel();
            }
            state.dropped.insert(ticket.clone());
        }
        drop(state);
        self.changed.notify_all();
        dropped.len()
    }

    /// The fetches not ended, each photo and rendition's: queued with its
    /// class and place, or running. What a cell or a status bar shows.
    pub fn pending(&self) -> Vec<Pending> {
        let state = self.lock();
        let places: BTreeMap<Ticket, (usize, Class)> = state
            .scheduler
            .waiting()
            .into_iter()
            .enumerate()
            .map(|(place, (ticket, _, rank))| (ticket, (place, rank.0)))
            .collect();
        state
            .fetching
            .iter()
            .filter(|(_, t)| !state.dropped.contains(*t))
            .map(|((photo, rendition), ticket)| Pending {
                photo: photo.clone(),
                rendition: *rendition,
                ticket: ticket.clone(),
                state: places
                    .get(ticket)
                    .map_or(PendingState::Running, |&(place, class)| {
                        PendingState::Queued { class, place }
                    }),
            })
            .collect()
    }

    /// The fetches not ended that `ask` names: its photos' (every photo
    /// when it names none), of its rendition (any when it names none).
    pub fn pending_for(&self, ask: &PendingAsk) -> Vec<Pending> {
        self.pending()
            .into_iter()
            .filter(|p| ask.photos.is_empty() || ask.photos.contains(&p.photo))
            .filter(|p| ask.rendition.is_none_or(|r| r == p.rendition))
            .collect()
    }

    /// Whether any fetch waiting for a slot is ranked at `class` or
    /// sooner (one lock, no I/O): background work, an idle prewarm, steps
    /// aside while the views' photos wait.
    pub fn waiting_at(&self, class: Class) -> bool {
        self.lock().scheduler.waiting_at(class)
    }

    /// Where photo `photo`'s `want` stands, while a fetch of it is not
    /// ended ([`Service::pending`]).
    pub fn pending_of(&self, photo: &str, want: Rendition) -> Option<PendingState> {
        self.pending()
            .into_iter()
            .find(|p| p.photo == photo && p.rendition == want)
            .map(|p| p.state)
    }

    /// Waits up to `within` for fetch `ticket` to end: for a client that
    /// cannot hear the facts (the CLI).
    pub fn wait(&self, ticket: &Ticket, within: Duration) -> Waited {
        let until = Instant::now() + within;
        let mut state = self.lock();
        loop {
            if let Some(ended) = state.ended.get(ticket) {
                return ended.clone();
            }
            if !state.running.contains_key(ticket) {
                return Waited::Unknown;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Waited::Running;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A stream ticket on the file `path`: its bytes read by chunks
    /// ([`Service::read`]), no copy kept.
    pub fn stream(&self, path: PathBuf) -> Ticket {
        let ticket = Ticket(format!(
            "stream-{}",
            self.next.fetch_add(1, Ordering::Relaxed)
        ));
        self.lock().streams.insert(ticket.clone(), path);
        ticket
    }

    /// At most `max` bytes of stream `ticket` from byte `at`; the ticket is
    /// gone after its last chunk.
    ///
    /// # Errors
    /// No stream has that ticket, or its file cannot be read.
    pub fn read(&self, ticket: &Ticket, at: u64, max: usize) -> Result<Chunk, String> {
        let path = self
            .lock()
            .streams
            .get(ticket)
            .cloned()
            .ok_or_else(|| format!("no stream `{}`", ticket.0))?;
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut file = std::fs::File::open(&path).map_err(failed)?;
        let total = file.metadata().map_err(failed)?.len();
        file.seek(SeekFrom::Start(at)).map_err(failed)?;
        let mut bytes = Vec::with_capacity(max.min(1 << 20));
        file.take(max as u64)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        let eof = at + bytes.len() as u64 >= total;
        if eof {
            self.lock().streams.remove(ticket);
        }
        Ok(Chunk { bytes, total, eof })
    }
}

fn unavailable(reason: Reason) -> Answer {
    Answer::Unavailable { reason }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use helios_core::ContentHash;
    use helios_vault::Presence;

    use super::super::drivers::tests::{CARD, copy, fixed, folder};
    use super::super::drivers::{CacheDriver, FileDriver};
    use helios_core::Event as _;

    use super::super::Purpose;
    use super::*;

    struct Rig {
        service: Arc<Service>,
        hooks: Arc<dyn HookBus>,
        facts: Arc<Bus>,
        copies: Arc<Mutex<BTreeMap<String, Vec<Location>>>>,
        originals: PathBuf,
    }

    fn rig(name: &str) -> Rig {
        let dir = folder(&format!("service-{name}"));
        let caches = super::super::cache::Caches::at(&dir);
        let originals = caches.originals();
        std::fs::create_dir_all(&originals).unwrap();
        let thumbs =
            Arc::new(helios_thumbs::ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
        let copies: Arc<Mutex<BTreeMap<String, Vec<Location>>>> = Arc::default();
        let known = copies.clone();
        let hooks: Arc<dyn HookBus> = Arc::new(egui_pop_hooks::Kernel::new());
        let facts = Arc::new(Bus::new());
        let service = Service::new(
            Arc::new(move |id: &ImageId| {
                Ok(known
                    .lock()
                    .unwrap()
                    .get(&id.hex())
                    .cloned()
                    .unwrap_or_default())
            }),
            hooks.clone(),
            facts.clone(),
        );
        service.listen().unwrap();
        let drivers: [Arc<dyn Driver>; 3] = [
            Arc::new(CacheDriver::new(Some(thumbs.clone()), Some(caches))),
            Arc::new(FileDriver::local(fixed(), Some(thumbs.clone()))),
            Arc::new(FileDriver::volume(fixed(), Some(thumbs))),
        ];
        for d in drivers {
            service.add_driver(d).unwrap();
        }
        Rig {
            service,
            hooks,
            facts,
            copies,
            originals,
        }
    }

    impl Rig {
        /// A photo of `bytes`, written at each of `at` (`None`: not
        /// written, its copy said `presence`).
        fn photo(&self, bytes: &[u8], at: &[(&Path, Option<&str>, Presence)]) -> String {
            let hex = ImageId(ContentHash::of(bytes)).hex();
            let copies = at
                .iter()
                .map(|(path, volume, presence)| {
                    if *presence == Presence::Present {
                        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                        std::fs::write(path, bytes).unwrap();
                    }
                    copy(path, *volume, *presence)
                })
                .collect();
            self.copies.lock().unwrap().insert(hex.clone(), copies);
            hex
        }

        /// Asked on the bus, as any consumer asks.
        fn get(&self, photos: &[&str], rendition: Rendition) -> BTreeMap<String, Answer> {
            let ask = Ask {
                photos: photos.iter().map(|p| (*p).to_string()).collect(),
                rendition,
                purpose: Purpose::Show,
                asker: "test".into(),
                view: None,
            };
            self.hooks
                .alter::<RenditionGet>(ask, Answers::default())
                .value
                .answers
        }
    }

    fn path_of(answer: &Answer) -> PathBuf {
        match answer {
            Answer::Ready {
                handle: Handle::Path { path },
            } => path.clone(),
            other => panic!("not ready with a path: {other:?}"),
        }
    }

    #[test]
    fn the_cache_beats_the_disk_which_beats_a_card() {
        let r = rig("rank");
        let dir = r.originals.parent().unwrap().to_path_buf();
        let (disk, card) = (dir.join("lib/a.jpg"), dir.join("card/DCIM/a.jpg"));
        let photo = r.photo(
            b"ranked",
            &[
                (&card, Some(CARD), Presence::Present),
                (&disk, None, Presence::Present),
            ],
        );
        assert_eq!(
            path_of(&r.get(&[&photo], Rendition::Original)[&photo]),
            disk
        );
        // The original fetched once: the cache's copy first.
        let cached = r.originals.join(format!("{photo}.jpg"));
        std::fs::write(&cached, b"ranked").unwrap();
        assert_eq!(
            path_of(&r.get(&[&photo], Rendition::Original)[&photo]),
            cached
        );
        // Neither the cache nor the disk: the card's.
        std::fs::remove_file(&cached).unwrap();
        std::fs::remove_file(&disk).unwrap();
        assert_eq!(
            path_of(&r.get(&[&photo], Rendition::Original)[&photo]),
            card
        );
    }

    #[test]
    fn an_unmounted_card_is_skipped_for_another_copy() {
        let r = rig("unmounted");
        let dir = r.originals.parent().unwrap().to_path_buf();
        let (gone, other) = (dir.join("card-a/a.jpg"), dir.join("card-b/a.jpg"));
        let photo = r.photo(
            b"on two cards",
            &[
                (&gone, Some(CARD), Presence::Offline),
                (&other, Some("uuid:other"), Presence::Present),
            ],
        );
        assert_eq!(
            path_of(&r.get(&[&photo], Rendition::Original)[&photo]),
            other
        );
        // Only on the unplugged card: unavailable, and why.
        let alone = r.photo(b"on one card", &[(&gone, Some(CARD), Presence::Offline)]);
        assert_eq!(
            r.get(&[&alone], Rendition::Original)[&alone],
            Answer::Unavailable {
                reason: Reason::VolumeUnplugged {
                    volume: "Ann's card".into()
                }
            }
        );
    }

    #[test]
    fn a_batched_ask_answers_each_photo_at_once() {
        let r = rig("batch");
        let dir = r.originals.parent().unwrap().to_path_buf();
        let here = r.photo(b"here", &[(&dir.join("a.jpg"), None, Presence::Present)]);
        let away = r.photo(
            b"away",
            &[(&dir.join("card/b.jpg"), Some(CARD), Presence::Offline)],
        );
        let unknown = ImageId(ContentHash::of(b"never imported")).hex();
        let answers = r.get(&[&here, &away, &unknown, "not an id"], Rendition::Original);
        assert_eq!(answers.len(), 4);
        assert_eq!(path_of(&answers[&here]), dir.join("a.jpg"));
        assert!(matches!(
            &answers[&away],
            Answer::Unavailable {
                reason: Reason::VolumeUnplugged { .. }
            }
        ));
        for none in [unknown.as_str(), "not an id"] {
            assert_eq!(
                answers[none],
                Answer::Unavailable {
                    reason: Reason::NoCopy
                }
            );
        }
        // The cache hit made no fact.
        let heard = r.facts.subscribe();
        r.get(&[&here], Rendition::Original);
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn a_thumbnail_comes_then_is_ready_with_its_fact() {
        let r = rig("thumb");
        let dir = r.originals.parent().unwrap().to_path_buf();
        let file = dir.join("lib/pic.png");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 3, y as u8 * 5, 90]))
            .save(&file)
            .unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let photo = ImageId(ContentHash::of(&bytes)).hex();
        r.copies
            .lock()
            .unwrap()
            .insert(photo.clone(), vec![copy(&file, None, Presence::Present)]);
        let broken = r.photo(
            b"no picture",
            &[(&dir.join("lib/x.jpg"), None, Presence::Present)],
        );
        let heard = r.facts.subscribe();
        let answers = r.get(&[&photo, &broken], Rendition::Thumb256);
        let Answer::Coming { ticket } = &answers[&photo] else {
            panic!("{answers:?}");
        };
        let Answer::Coming { ticket: bad } = &answers[&broken] else {
            panic!("{answers:?}");
        };
        let Waited::Ended(Answer::Ready { handle }) =
            r.service.wait(ticket, Duration::from_secs(10))
        else {
            panic!("the thumbnail never came");
        };
        let Waited::Ended(Answer::Unavailable { reason }) =
            r.service.wait(bad, Duration::from_secs(10))
        else {
            panic!("the broken file never ended");
        };
        assert!(
            matches!(reason, Reason::NoPreview | Reason::Unreadable { .. }),
            "{reason:?}"
        );
        // Asked again: the cache's entry, ready at once.
        assert_eq!(
            r.get(&[&photo], Rendition::Thumb256)[&photo],
            Answer::Ready {
                handle: handle.clone()
            }
        );
        let kinds: Vec<String> = heard.try_iter().map(|e| e.kind.to_string()).collect();
        assert!(kinds.iter().any(|k| k == Ready::KIND), "{kinds:?}");
        assert!(kinds.iter().any(|k| k == Unavailable::KIND), "{kinds:?}");
        assert_eq!(r.service.cancel(ticket), Cancelled::Done);
        assert_eq!(r.service.cancel(&Ticket("nope".into())), Cancelled::Unknown);
    }

    #[test]
    fn a_stream_ticket_reads_a_file_by_chunks_then_is_gone() {
        let r = rig("stream");
        let file = r.originals.join("s.bin");
        std::fs::write(&file, b"0123456789").unwrap();
        let ticket = r.service.stream(file);
        let first = r.service.read(&ticket, 0, 4).unwrap();
        assert_eq!(
            (first.bytes.as_slice(), first.total, first.eof),
            (&b"0123"[..], 10, false)
        );
        let last = r.service.read(&ticket, 4, 100).unwrap();
        assert_eq!((last.bytes.as_slice(), last.eof), (&b"456789"[..], true));
        assert!(r.service.read(&ticket, 0, 4).is_err());
    }

    /// A slow node: one serve at a time, each held until the test lets
    /// it go; the photos served, in order, and how many serves ran.
    struct SlowNode {
        served: Mutex<Vec<String>>,
        gate: Mutex<usize>,
        open: Condvar,
    }

    impl SlowNode {
        /// Lets `n` more serves end.
        fn release(&self, n: usize) {
            *self.gate.lock().unwrap() += n;
            self.open.notify_all();
        }
    }

    impl Driver for SlowNode {
        fn id(&self) -> &'static str {
            "slow-node"
        }

        fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
            copies
                .iter()
                .take(1)
                .map(|copy| Offer {
                    driver: self.id().into(),
                    photo: photo.hex(),
                    copy: copy.clone(),
                    renditions: vec![Rendition::Thumb256],
                    cost: super::super::driver::Cost {
                        tier: Tier::LanNode,
                        first_byte_ms: 50,
                        bytes: 0,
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
            Ok(Handle::Path {
                path: PathBuf::from(format!("/cache/{}.jpg", offer.photo)),
            })
        }

        fn source(&self, _: &Offer) -> String {
            "cloudy".into()
        }

        fn limits(&self) -> super::super::Limits {
            super::super::Limits { per_target: 1 }
        }
    }

    /// A layer over the slow node alone, every photo with one copy there;
    /// `n` photos' ids.
    fn slow_rig(n: usize) -> (Arc<Service>, Arc<SlowNode>, Vec<String>) {
        let copy = copy(Path::new("/nas/photo.jpg"), None, Presence::Present);
        let hooks: Arc<dyn HookBus> = Arc::new(egui_pop_hooks::Kernel::new());
        let service = Service::new(
            Arc::new(move |_: &ImageId| Ok(vec![copy.clone()])),
            hooks,
            Arc::new(Bus::new()),
        );
        service.listen().unwrap();
        let node = Arc::new(SlowNode {
            served: Mutex::default(),
            gate: Mutex::new(0),
            open: Condvar::new(),
        });
        service.add_driver(node.clone()).unwrap();
        let ids = (0..n)
            .map(|i| ImageId(ContentHash::of(format!("photo {i}").as_bytes())).hex())
            .collect();
        (service, node, ids)
    }

    /// The grid's ask for thumbnails, on the bus: each photo's ticket.
    fn grid_ask(service: &Service, ids: &[String], view: Option<&str>) -> Vec<Ticket> {
        let ask = Ask {
            photos: ids.to_vec(),
            rendition: Rendition::Thumb256,
            purpose: Purpose::Show,
            asker: "test".into(),
            view: view.map(str::to_string),
        };
        let answers = service
            .hooks()
            .alter::<RenditionGet>(ask, Answers::default())
            .value
            .answers;
        ids.iter()
            .map(|id| match &answers[id] {
                Answer::Coming { ticket } => ticket.clone(),
                other => panic!("not coming: {other:?}"),
            })
            .collect()
    }

    /// Until `done` holds, at most 10 s.
    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The owner's case, headless: a slow node, a grid of 20, a scroll.
    /// After it, the cells now visible are served first, then the next
    /// screen; those that scrolled away before they started are dropped
    /// (their asker hears it and asks again later); the one running
    /// finishes.
    #[test]
    fn after_a_scroll_the_visible_cells_are_served_first_and_the_rest_dropped() {
        let (service, node, ids) = slow_rig(20);
        let declare = |shown: std::ops::Range<usize>, ahead: std::ops::Range<usize>| {
            service.hooks().alter::<PhotoVisible>(
                Visible {
                    view: "library.grid".into(),
                    ids: ids[shown].to_vec(),
                    ahead: ids[ahead].to_vec(),
                    direction: super::super::scheduler::Direction::Forward,
                },
                0,
            )
        };
        declare(0..4, 4..8);
        let tickets = grid_ask(&service, &ids, Some("library.grid"));
        // One runs on the node, nineteen wait for its slot.
        until("one served, the others queued", || {
            let pending = service.pending();
            node.served.lock().unwrap().len() == 1
                && pending
                    .iter()
                    .filter(|p| matches!(p.state, PendingState::Queued { .. }))
                    .count()
                    == 19
        });
        std::thread::sleep(Duration::from_millis(50));
        let running = node.served.lock().unwrap()[0].clone();
        // The user scrolls to the last rows.
        let dropped = declare(16..20, 12..16).value;
        let kept: Vec<&String> = ids[12..20].iter().filter(|id| **id != running).collect();
        assert_eq!(dropped, 19 - kept.len(), "every queued cell out of sight");
        assert!(service.waiting_at(Class::Visible));
        // The next to start is the first cell now visible.
        let first_visible = ids[16..20].iter().find(|id| **id != running).unwrap();
        assert_eq!(
            service.pending_of(first_visible, Rendition::Thumb256),
            Some(PendingState::Queued {
                class: Class::Visible,
                place: 0
            })
        );
        node.release(20);
        for (id, ticket) in ids.iter().zip(&tickets) {
            let waited = service.wait(ticket, Duration::from_secs(10));
            if *id == running || kept.contains(&id) {
                assert!(
                    matches!(waited, Waited::Ended(Answer::Ready { .. })),
                    "{id}: {waited:?}"
                );
            } else {
                assert!(
                    matches!(waited, Waited::Dropped | Waited::Unknown),
                    "{id} scrolled away: {waited:?}"
                );
            }
        }
        let served = node.served.lock().unwrap().clone();
        let mut want = vec![running.clone()];
        want.extend(ids[16..20].iter().filter(|id| **id != running).cloned());
        want.extend(ids[12..16].iter().filter(|id| **id != running).cloned());
        assert_eq!(served, want, "the running one, the visible, then ahead");
        assert!(service.pending().is_empty());
    }

    /// `helios.photo.pending` says, on the bus, which of the photos asked
    /// are queued and which runs: what the grid's cells show, read from
    /// the layer.
    #[test]
    fn the_pending_point_says_queued_and_running_by_photo() {
        let (service, node, ids) = slow_rig(3);
        let tickets = grid_ask(&service, &ids, None);
        until("one served, two queued", || {
            node.served.lock().unwrap().len() == 1 && service.pending().len() == 3
        });
        let running = node.served.lock().unwrap()[0].clone();
        let ask = |photos: Vec<String>, rendition| {
            service
                .hooks()
                .alter::<PhotoPending>(PendingAsk { photos, rendition }, Vec::new())
                .value
        };
        let all = ask(Vec::new(), Some(Rendition::Thumb256));
        assert_eq!(all.len(), 3);
        for p in &all {
            if p.photo == running {
                assert_eq!(p.state, PendingState::Running);
            } else {
                assert!(matches!(p.state, PendingState::Queued { .. }), "{p:?}");
            }
        }
        let one = ask(vec![running.clone()], None);
        assert_eq!(one.len(), 1);
        assert!(ask(Vec::new(), Some(Rendition::Original)).is_empty());
        // Said flat on the wire: `"state": "queued"`, its class and place.
        let wire = serde_json::to_value(&all).unwrap();
        assert!(
            wire.as_array()
                .unwrap()
                .iter()
                .any(|p| p["state"] == "queued" && p["class"].is_string() && p["place"].is_u64()),
            "{wire}"
        );
        let back: Vec<Pending> = serde_json::from_value(wire).unwrap();
        assert_eq!(back, all);
        node.release(3);
        for ticket in &tickets {
            service.wait(ticket, Duration::from_secs(10));
        }
        assert!(ask(Vec::new(), None).is_empty(), "nothing once they end");
    }

    /// The same photo and rendition asked by two views is one fetch, one
    /// serve on the node; its rank is its most urgent ask's.
    #[test]
    fn two_views_asking_the_same_photo_make_one_request() {
        let (service, node, ids) = slow_rig(2);
        // The first photo holds the node's one slot.
        let busy = grid_ask(&service, &ids[..1], None);
        until("the first served", || {
            node.served.lock().unwrap().len() == 1
        });
        let grid = grid_ask(&service, &ids[1..], Some("library.grid"));
        let strip = grid_ask(&service, &ids[1..], Some("compare.strip"));
        assert_eq!(grid, strip, "one ticket for both views");
        assert_eq!(service.pending().len(), 2);
        node.release(2);
        for ticket in busy.iter().chain(&grid) {
            assert!(matches!(
                service.wait(ticket, Duration::from_secs(10)),
                Waited::Ended(Answer::Ready { .. })
            ));
        }
        assert_eq!(*node.served.lock().unwrap(), ids, "each photo served once");
    }
}
