//! The opt-in "power-aware" mode of a node on a machine that powers
//! itself off when idle (a NAS): while no client is connected, the node
//! defers its non-urgent background work, and runs it in one batch when a
//! client connects or in a daily window (nightly by default).
//!
//! - **Off by default** ([`Terms::enabled`]): a node not told behaves as
//!   before, everything run as soon as it is due ([`PowerAware::off`]).
//! - **Non-urgent work** ([`Deferred`]): the daily full volume pass, and
//!   the library publish with its thumbnail catch-up after a write (the
//!   hourly sightings of volumes and known nodes wake one), and the
//!   declared folders' scheduled import scan (`[scan] every`). Urgent work is
//!   never asked here and always runs at once: a client's request, a
//!   backup received, a watched folder's change scan, a volume mounted or
//!   unmounted.
//! - **A client connected** is a bus link up with another node, either
//!   way ([`crate::bus_link::Mesh::linked`]): a desktop running Helios
//!   keeps one to its nodes while it runs. Looking reads memory only.
//! - **The window** ([`Window`], `02:00-05:00` local time by default):
//!   while it lasts, deferred work runs as if a client were connected.
//! - **The batch.** When a client connects or the window opens, the work
//!   deferred so far runs once ([`PowerAware::tick`]): the full pass on
//!   the ticking thread, the publish at the link watch's next round.
//! - **Logs.** The first deferral of each kind logs one line (what, and
//!   why); the batch logs one line with each kind and how many times it
//!   was deferred, and one when it ends.
//! - **Busy.** While the batch's full pass runs, [`PowerAware::running`]
//!   says so: the node's busy answer (`helios-node status --busy`) counts
//!   it as work; the publish is a job of its own already.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How often [`PowerAware::start`] looks whether a client connected or
/// the window opened.
pub const TICK: Duration = Duration::from_secs(5);

/// A kind of non-urgent work the node defers while no client is
/// connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Deferred {
    /// The daily full volume pass (`helios_storage::scan`).
    FullScan,
    /// The library publish after a write, with the thumbnail catch-up
    /// that follows it (`crate::nodes::watch_with`).
    Publish,
    /// The declared folders' scheduled import scan (`[scan] every`,
    /// `helios-node`'s `folder_scan`).
    FolderScan,
}

impl Deferred {
    /// Its name in the logs and the status record.
    pub fn name(self) -> &'static str {
        match self {
            Deferred::FullScan => "full-scan",
            Deferred::Publish => "publish",
            Deferred::FolderScan => "folder-scan",
        }
    }

    fn what(self) -> &'static str {
        match self {
            Deferred::FullScan => "the daily full volume pass",
            Deferred::Publish => "the library publish and its thumbnail catch-up",
            Deferred::FolderScan => "the declared folders' scheduled scan",
        }
    }
}

/// The daily window deferred work runs in, in local time: from `start`
/// (minutes after midnight) for `length` minutes, crossing midnight if
/// it must.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub start: u32,
    pub length: u32,
}

impl Default for Window {
    /// Nightly: 02:00 to 05:00.
    fn default() -> Self {
        Self {
            start: 2 * 60,
            length: 3 * 60,
        }
    }
}

impl Window {
    /// Reads `HH:MM-HH:MM` (local time; the end may be past midnight).
    ///
    /// # Errors
    /// Not of that form, a time out of range, or an empty window.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || format!("{text:?}: expected HH:MM-HH:MM, e.g. 02:00-05:00");
        let (from, to) = text.trim().split_once('-').ok_or_else(bad)?;
        let minutes = |t: &str| -> Result<u32, String> {
            let (h, m) = t.trim().split_once(':').ok_or_else(bad)?;
            let h: u32 = h.parse().map_err(|_| bad())?;
            let m: u32 = m.parse().map_err(|_| bad())?;
            if h > 23 || m > 59 {
                return Err(bad());
            }
            Ok(h * 60 + m)
        };
        let (start, end) = (minutes(from)?, minutes(to)?);
        if start == end {
            return Err(format!("{text:?}: the window is empty"));
        }
        Ok(Self {
            start,
            length: (end + 24 * 60 - start) % (24 * 60),
        })
    }

    /// Whether `minute` (after midnight) is inside.
    pub fn holds(&self, minute: u32) -> bool {
        (minute + 24 * 60 - self.start) % (24 * 60) < self.length
    }
}

impl std::fmt::Display for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let end = (self.start + self.length) % (24 * 60);
        write!(
            f,
            "{:02}:{:02}-{:02}:{:02}",
            self.start / 60,
            self.start % 60,
            end / 60,
            end % 60
        )
    }
}

/// The mode's terms, from the node's config (`[power] aware`, `window`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Terms {
    /// Whether non-urgent work waits for a client or the window.
    pub enabled: bool,
    pub window: Window,
}

/// Tells the vault ids of the clients connected now.
pub type Clients = Box<dyn Fn() -> Vec<String> + Send + Sync>;
/// Tells the local minute of the day now.
pub type Clock = Box<dyn Fn() -> u32 + Send + Sync>;
/// Runs one kind of deferred work in a batch, on the calling thread.
type Runner = Arc<dyn Fn() + Send + Sync>;

/// The local minute of the day now (the machine's time zone).
pub fn local_minute() -> u32 {
    use chrono::Timelike as _;
    let now = chrono::Local::now();
    now.hour() * 60 + now.minute()
}

/// Why deferred work may run now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Open {
    /// Not power-aware: nothing is deferred.
    Off,
    /// Clients connected (their vault ids).
    Clients(Vec<String>),
    /// Inside the window.
    Window,
    /// Power-aware, no client, outside the window: deferred.
    Closed,
}

#[derive(Default)]
struct State {
    /// The kinds deferred since their last run, and how many times.
    pending: BTreeMap<Deferred, u64>,
    /// Whether the last tick found the work may run.
    was_open: bool,
    runners: BTreeMap<Deferred, Runner>,
    /// Batches run so far.
    batches: u64,
}

struct Inner {
    terms: Terms,
    clients: Mutex<Option<Clients>>,
    clock: Clock,
    state: Mutex<State>,
    running: AtomicBool,
}

/// The node's power-aware mode, shared by what it defers; cloned cheaply.
#[derive(Clone)]
pub struct PowerAware(Arc<Inner>);

impl std::fmt::Debug for PowerAware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PowerAware")
            .field("terms", &self.0.terms)
            .finish_non_exhaustive()
    }
}

impl Default for PowerAware {
    fn default() -> Self {
        Self::off()
    }
}

impl PowerAware {
    /// Not power-aware: every kind runs when due, as before.
    pub fn off() -> Self {
        Self::new(Terms::default(), Box::new(local_minute))
    }

    /// The mode on `terms`, reading the time of day from `clock`; no
    /// client is seen until [`PowerAware::clients_from`] says how.
    pub fn new(terms: Terms, clock: Clock) -> Self {
        Self(Arc::new(Inner {
            terms,
            clients: Mutex::new(None),
            clock,
            state: Mutex::new(State::default()),
            running: AtomicBool::new(false),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The terms it runs on.
    pub fn terms(&self) -> Terms {
        self.0.terms
    }

    /// Whether non-urgent work waits for a client or the window.
    pub fn enabled(&self) -> bool {
        self.0.terms.enabled
    }

    /// Reads the clients connected from `clients` (the node's bus links,
    /// once they serve).
    pub fn clients_from(&self, clients: impl Fn() -> Vec<String> + Send + Sync + 'static) {
        *self
            .0
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(clients));
    }

    /// Runs `run` (on the ticking thread) in each batch where `kind` was
    /// deferred. A kind without a runner runs on its own once allowed (the
    /// link watch's next round publishes).
    pub fn on_batch(&self, kind: Deferred, run: impl Fn() + Send + Sync + 'static) {
        self.state().runners.insert(kind, Arc::new(run));
    }

    fn open(&self) -> Open {
        if !self.0.terms.enabled {
            return Open::Off;
        }
        let clients = self
            .0
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|c| c())
            .unwrap_or_default();
        if !clients.is_empty() {
            return Open::Clients(clients);
        }
        if self.0.terms.window.holds((self.0.clock)()) {
            return Open::Window;
        }
        Open::Closed
    }

    /// Whether `kind`, due now, may run: always when the mode is off, a
    /// client is connected or the window is open. Else it is deferred to
    /// the next batch (its first deferral logged) and this says no.
    pub fn may_run(&self, kind: Deferred) -> bool {
        if self.open() != Open::Closed {
            // Running now: no longer owed to a batch.
            self.state().pending.remove(&kind);
            return true;
        }
        let mut state = self.state();
        let times = state.pending.entry(kind).or_insert(0);
        *times += 1;
        if *times == 1 {
            log::info!(
                target: "helios::node",
                "power-aware: no client connected, {} deferred until a client connects or the window {}",
                kind.what(),
                self.0.terms.window
            );
        }
        false
    }

    /// Looks whether a client connected or the window opened since the
    /// last look; if so, runs the work deferred so far, once: the kinds
    /// with a runner here, the others left to run on their own. Whether a
    /// batch ran.
    pub fn tick(&self) -> bool {
        let open = self.open();
        let (pending, runners) = {
            let mut state = self.state();
            let opened = open != Open::Closed && !state.was_open;
            state.was_open = open != Open::Closed;
            if !opened || state.pending.is_empty() {
                return false;
            }
            state.batches += 1;
            let pending = std::mem::take(&mut state.pending);
            let runners: Vec<Runner> = pending
                .keys()
                .filter_map(|k| state.runners.get(k).cloned())
                .collect();
            (pending, runners)
        };
        let why = match &open {
            Open::Clients(c) => format!("a client connected ({})", c.join(", ")),
            Open::Window => format!("the window {} opened", self.0.terms.window),
            Open::Off | Open::Closed => String::new(),
        };
        let works: Vec<String> = pending
            .iter()
            .map(|(k, n)| format!("{} (deferred {n} times)", k.what()))
            .collect();
        log::info!(
            target: "helios::node",
            "power-aware: {why}: running {} deferred works: {}",
            pending.len(),
            works.join(", ")
        );
        let started = Instant::now();
        self.0.running.store(true, Ordering::SeqCst);
        for run in runners {
            run();
        }
        self.0.running.store(false, Ordering::SeqCst);
        log::info!(
            target: "helios::node",
            "power-aware: the batch ended in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        true
    }

    /// Ticks every `every` on a thread of its own, for as long as the
    /// process lives (nothing when the mode is off).
    pub fn start(&self, every: Duration) {
        if !self.enabled() {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("helios-power-aware".into())
            .spawn(move || {
                loop {
                    me.tick();
                    std::thread::sleep(every);
                }
            });
        if let Err(e) = spawned {
            log::warn!(target: "helios::node", "power-aware: no thread to run the batches on: {e}");
        }
    }

    /// Whether a batch's work runs now (the node's busy answer counts it).
    pub fn running(&self) -> bool {
        self.0.running.load(Ordering::SeqCst)
    }

    /// The mode as the node's status record shows it.
    pub fn describe(&self) -> Value {
        let open = self.open();
        let state = self.state();
        let pending: serde_json::Map<String, Value> = state
            .pending
            .iter()
            .map(|(k, n)| (k.name().to_string(), json!(n)))
            .collect();
        json!({
            "enabled": self.0.terms.enabled,
            "window": self.0.terms.window.to_string(),
            "open": match &open {
                Open::Off => "off",
                Open::Clients(_) => "client",
                Open::Window => "window",
                Open::Closed => "closed",
            },
            "clients": match &open {
                Open::Clients(c) => json!(c),
                _ => json!([]),
            },
            "deferred": pending,
            "batches": state.batches,
            "running": self.running(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicUsize};

    /// A mode on, its clients and clock in the test's hands.
    fn aware() -> (PowerAware, Arc<Mutex<Vec<String>>>, Arc<AtomicU32>) {
        let clients: Arc<Mutex<Vec<String>>> = Arc::default();
        // Noon: outside the default window.
        let minute = Arc::new(AtomicU32::new(12 * 60));
        let clock = minute.clone();
        let p = PowerAware::new(
            Terms {
                enabled: true,
                window: Window::default(),
            },
            Box::new(move || clock.load(Ordering::SeqCst)),
        );
        let seen = clients.clone();
        p.clients_from(move || seen.lock().unwrap().clone());
        (p, clients, minute)
    }

    #[test]
    fn a_window_reads_and_holds_its_minutes_across_midnight() {
        let w = Window::parse("23:30-01:00").unwrap();
        assert_eq!(w.to_string(), "23:30-01:00");
        assert!(w.holds(23 * 60 + 45));
        assert!(w.holds(30));
        assert!(!w.holds(60));
        assert!(!w.holds(12 * 60));
        assert_eq!(Window::default().to_string(), "02:00-05:00");
        assert!(Window::parse("02:00").is_err());
        assert!(Window::parse("25:00-03:00").is_err());
        assert!(Window::parse("02:00-02:00").is_err());
    }

    #[test]
    fn off_runs_everything_at_once_and_never_batches() {
        let p = PowerAware::off();
        assert!(p.may_run(Deferred::FullScan));
        assert!(p.may_run(Deferred::Publish));
        assert!(!p.tick());
        assert_eq!(p.describe()["open"], "off");
        assert_eq!(p.describe()["deferred"], json!({}));
    }

    #[test]
    fn with_no_client_work_is_deferred_and_a_client_connecting_runs_it_once() {
        let (p, clients, _) = aware();
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        p.on_batch(Deferred::FullScan, move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!p.may_run(Deferred::FullScan));
        assert!(!p.may_run(Deferred::Publish));
        assert!(!p.may_run(Deferred::Publish));
        assert!(!p.tick(), "no client yet: no batch");
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        let d = p.describe();
        assert_eq!(d["open"], "closed");
        assert_eq!(d["deferred"], json!({"full-scan": 1, "publish": 2}));

        clients.lock().unwrap().push("desktop".into());
        assert!(p.tick(), "a client connected: the batch runs");
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert_eq!(p.describe()["deferred"], json!({}));
        assert_eq!(p.describe()["clients"], json!(["desktop"]));
        assert!(!p.tick(), "still connected: no second batch");
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        // Connected: what comes due runs at once.
        assert!(p.may_run(Deferred::Publish));
        assert_eq!(p.describe()["batches"], 1);
    }

    #[test]
    fn the_window_opening_runs_the_batch() {
        let (p, _, minute) = aware();
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        p.on_batch(Deferred::FullScan, move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!p.may_run(Deferred::FullScan));
        assert!(!p.tick());
        minute.store(2 * 60 + 1, Ordering::SeqCst);
        assert!(p.tick(), "the window opened");
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert_eq!(p.describe()["open"], "window");
        assert!(p.may_run(Deferred::Publish), "inside the window, work runs");
        minute.store(6 * 60, Ordering::SeqCst);
        assert!(!p.may_run(Deferred::FullScan), "after it, deferred again");
    }

    #[test]
    fn a_kind_run_once_allowed_is_not_run_again_by_the_batch() {
        let (p, clients, _) = aware();
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        p.on_batch(Deferred::FullScan, move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!p.may_run(Deferred::FullScan));
        clients.lock().unwrap().push("desktop".into());
        // The work ran on its own before the tick saw the client.
        assert!(p.may_run(Deferred::FullScan));
        assert!(!p.tick(), "nothing left to batch");
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }
}
