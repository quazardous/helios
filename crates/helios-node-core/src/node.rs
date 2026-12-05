//! The local node: the vault's owner. The desktop embeds it in its
//! process (docs/design/node-client-split.md, choice A); `helios-node
//! --vault` runs it headless.
//!
//! The node opens the vault ([`LocalNode::open`]), saves it on its own
//! schedule (a flush every [`FLUSH_EVERY`] on a thread of its own, with
//! or without a window), and closes it when it stops. The windows are its
//! clients: the desktop connects one ([`LocalNode::connect`]) as it
//! starts, and that client disconnects when the GUI ends (eframe's
//! `on_exit`). Quitting is asked of the node ([`Link::quit`], by the
//! shell's lifetime policy); the node stops once it is asked to and its
//! last client is gone: a last flush, then the vault is shut down (marked
//! closed cleanly, later writes refused).
//!
//! The node runs the work that outlives a window ([`NodeJobs`], adopted
//! with [`Link::adopt`]): the exports, the backups and the health check
//! ([`crate::jobs`]). A window starts such work and
//! watches it through the jobs API (the Queue panel, the jobs centre);
//! closing it leaves the work running. The node's stop waits for that
//! work, or cancels it first when the quit was confirmed as cancelling
//! the running jobs ([`Link::quit_cancelling_jobs`]), before its last
//! flush.
//!
//! The node watches the machine's volumes ([`LocalNode::watch_volumes`],
//! [`crate::volumes`]): cards and disks coming and going are
//! published on its bus, with or without a window, for its clients and
//! its jobs (a backup disk plugged in) to hear.
//!
//! The node keeps the person's and the libraries' settings layers
//! ([`LocalNode::settings`], [`crate::settings`]): its clients read and
//! write them through it, and hear their changes on its bus.
//!
//! A remote node's life is its own: its clients quitting does not stop
//! it. Only the embedded node follows the desktop's quit.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use helios_core::{Bus, Message};
use helios_storage::Volumes;
use helios_vault::{Store, Vault};

use crate::settings::NodeSettings;
use crate::volumes::VolumeWatch;

/// How often the node flushes the vault, whatever the windows do.
pub const FLUSH_EVERY: Duration = Duration::from_secs(5);

/// Opens the library (vault file) at `path` for a node to own, its
/// folder made first (the default library's, on the first launch). A
/// catalogue snapshot whose restore was asked for
/// (`library.catalogue.restore`) is applied first, library-wide
/// (`crate::catalogue::apply_pending`): its library-wide data comes back,
/// this node's own data stays, and the catalogue as it was is kept
/// aside. A restore that fails leaves the catalogue as it was, and says
/// why in the log. A whole-file request left by an older version is
/// applied library-wide too.
pub fn open_library(path: &std::path::Path) -> Result<helios_vault_sqlite::SqliteStore, String> {
    let _step = crate::phases::boot().begin(Message::new("node-boot-vault", "Opening the library"));
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Some(older) = helios_vault_sqlite::snapshot::pending(path) {
        let _ = std::fs::remove_file(helios_vault_sqlite::snapshot::pending_file(path));
        if let Err(e) = crate::catalogue::request_restore(path, &older) {
            log::error!("catalogue restore refused: {e}");
        }
    }
    match crate::catalogue::apply_pending(path, now) {
        Ok(Some(r)) => log::info!(
            "catalogue's library-wide data restored from {}; the catalogue as it was is kept as {}",
            r.from.display(),
            r.aside.display()
        ),
        Ok(None) => {}
        Err(e) => log::error!("catalogue restore refused: {e}"),
    }
    helios_vault_sqlite::SqliteStore::open(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// How long the node's stop waits for one adopter's jobs once asked to
/// stop them, unless it says otherwise ([`NodeJobs::stop_within`]).
pub const JOB_STOP: Duration = Duration::from_secs(2);

/// How long the node's stop waits for all its jobs together once asked
/// to stop them: past it, the jobs not stopped are left (their thread
/// runs on; a write they try after the vault closed is refused) and the
/// library closes all the same.
pub const JOBS_STOP: Duration = Duration::from_secs(10);

/// How long the library's close (its last flush, the clean-shutdown
/// marker, the log checkpointed) is given once the jobs are settled.
pub const LIBRARY_CLOSE: Duration = Duration::from_secs(3);

/// The longest the node's stop takes once it begins, its jobs cancelled
/// (a confirmed quit, the system ending Helios, the host's last word):
/// the jobs' stop, then the library's close. A process deadline that
/// should see the library closed is at least this.
pub const STOP_DEADLINE: Duration = JOBS_STOP.saturating_add(LIBRARY_CLOSE);

/// How long a quit that waits for the running jobs (not cancelling
/// them) waits: past it, they are cancelled as a confirmed quit would,
/// within [`JOBS_STOP`].
pub const WAIT_FOR_JOBS: Duration = Duration::from_mins(10);

/// Work the node runs for its clients, which outlives their windows
/// (exports, backups, the health check): what a quit asks
/// about, and what the node's stop cancels or waits for.
///
/// The node's stop settles each adopter in turn, as a listener of its
/// quit request named after it ([`NodeJobs::name`]'s key,
/// [`crate::node_quit::listener_of`]): [`NodeJobs::cancel_all`], then
/// [`NodeJobs::wait`] up to [`NodeJobs::stop_within`] (and never past
/// [`JOBS_STOP`] for all of them). An adopter whose stop takes longer is
/// cut, reported by name: it never holds the library open.
pub trait NodeJobs: Send + Sync {
    /// What the end splash shows while the node stops them.
    fn name(&self) -> Message {
        Message::new("node-end-jobs", "Stopping background jobs")
    }
    /// The jobs running that a quit would cancel, by id.
    fn running(&self) -> Vec<String>;
    /// Asks every job running to stop; returns without waiting for them
    /// (the node's stop waits, bounded, with [`NodeJobs::wait`]).
    fn cancel_all(&self);
    /// Waits until every job ended, at most `deadline`; whether they did.
    fn wait(&self, deadline: Duration) -> bool;
    /// How long the node's stop waits for them once cancelled.
    fn stop_within(&self) -> Duration {
        JOB_STOP
    }
    /// What is still going on, said when the stop goes past its deadline
    /// (the node's log and its quit report name what was left): the jobs
    /// running by default.
    fn left(&self) -> Vec<String> {
        self.running()
    }
}

/// What the node's stop does with its running jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtQuit {
    /// Waits for them to end.
    Wait,
    /// Cancels them (the quit was confirmed as cancelling them).
    Cancel,
}

/// Where the node's life stands, shared with its clients' links.
#[derive(Debug, Default)]
struct State {
    /// Clients connected (the desktop's GUI is one).
    clients: usize,
    /// Quit was asked: the node stops once no client is left, doing
    /// this with its running jobs.
    quit: Option<AtQuit>,
    /// Stop now, clients or not (the host ending the process).
    force: bool,
    /// The node stopped (its vault shut down, or failing to).
    stopped: bool,
    /// The vault closed cleanly: its clean-shutdown marker written.
    closed: bool,
    /// Flushes done, the last one at the stop included.
    flushes: u64,
}

impl State {
    fn stopping(&self) -> bool {
        self.force || (self.quit.is_some() && self.clients == 0)
    }
}

#[derive(Default)]
struct Life {
    state: Mutex<State>,
    changed: Condvar,
    /// The work the node runs for its clients.
    jobs: Mutex<Vec<Arc<dyn NodeJobs>>>,
    /// The volume watches the node runs, stopped as it stops.
    watches: Mutex<Vec<VolumeWatch>>,
    /// The application's bus, which the node's own quit is asked on
    /// (`helios.node.quit`).
    quit_bus: std::sync::OnceLock<Arc<dyn bus_contract::Bus>>,
    /// What the node's quit did, once it ended.
    quit_ended: crate::node_quit::Kept,
    /// The node's fact bus, where its quit says how it goes.
    facts: std::sync::OnceLock<Arc<Bus>>,
}

impl std::fmt::Debug for Life {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Life")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Life {
    fn update<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let out = f(&mut state);
        self.changed.notify_all();
        out
    }

    fn read<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn jobs(&self) -> Vec<Arc<dyn NodeJobs>> {
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Before the node's quit request: a quit that leaves the running
    /// jobs to finish waits for them, at most [`WAIT_FOR_JOBS`]. The
    /// request then stops what is left, one listener per adopter
    /// ([`crate::node_quit`]).
    fn wait_for_jobs(&self) {
        let waiting = self.read(|s| s.quit == Some(AtQuit::Wait) && !s.force);
        if waiting {
            wait_for_jobs(&self.jobs());
        }
    }
}

/// A quit that leaves the running jobs to finish: waited for, all
/// together at most [`WAIT_FOR_JOBS`].
fn wait_for_jobs(jobs: &[Arc<dyn NodeJobs>]) {
    let until = std::time::Instant::now() + WAIT_FOR_JOBS;
    let step = crate::phases::end()
        .begin(Message::new("node-end-jobs", "Stopping background jobs"))
        .can_skip();
    for j in jobs {
        let running = j.running().len();
        if running == 0 {
            continue;
        }
        crate::quit::mark("the node waits for its running jobs");
        step.why(
            Message::new(
                "node-end-jobs-waiting",
                "Waiting for { $count } running jobs to finish",
            )
            .with("count", running as f64),
        );
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                log::warn!(
                    target: "helios::node",
                    "the running jobs did not finish in {} min: they are cancelled",
                    WAIT_FOR_JOBS.as_secs() / 60
                );
                return;
            }
            if j.wait(left.min(Duration::from_mins(1))) {
                break;
            }
            log::info!(target: "helios::node", "still waiting for running jobs");
        }
    }
}

/// A client's way to the node's life, without its vault's type: what the
/// shell holds to ask the node to quit.
#[derive(Clone, Debug)]
pub struct Link(Arc<Life>);

impl Link {
    /// Asks the node to quit: it stops once its last client is gone.
    pub fn quit(&self) {
        self.0
            .update(|s| s.quit = Some(s.quit.unwrap_or(AtQuit::Wait)));
    }

    /// Asks the node to quit, cancelling its running jobs (the quit
    /// question was answered): it stops once its last client is gone.
    pub fn quit_cancelling_jobs(&self) {
        self.0.update(|s| s.quit = Some(AtQuit::Cancel));
    }

    /// The node runs `jobs` from now on: they outlive the window that
    /// started them, and the node's stop settles them.
    pub fn adopt(&self, jobs: Arc<dyn NodeJobs>) {
        self.0
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(jobs);
    }

    /// The node's jobs running, by id: what a quit would cancel.
    pub fn running_jobs(&self) -> Vec<String> {
        self.0.jobs().iter().flat_map(|j| j.running()).collect()
    }

    /// What the node's quit did (`helios.node.quit`), once it ended.
    pub fn quit_ended(&self) -> Option<crate::node_quit::QuitEnded> {
        self.0.quit_ended.get()
    }

    /// Follows the node's quit from now on: the facts it says as each of
    /// its listeners begins ([`crate::node_quit::ListenerBegan`]) and as
    /// it ends ([`crate::node_quit::QuitEnded`]), kept until read.
    pub fn follow_quit(&self) -> Option<std::sync::mpsc::Receiver<helios_core::Envelope>> {
        use helios_core::Event as _;
        let facts = self.0.facts.get()?;
        Some(facts.subscribe_kinds(
            &[
                crate::node_quit::ListenerBegan::KIND,
                crate::node_quit::QuitEnded::KIND,
            ],
            None,
        ))
    }

    /// The node's quit is asked on `bus`, the application's
    /// (`helios.node.quit`, [`crate::node_quit`]): its jobs' listeners
    /// and the library's close run there, each within its deadline. The
    /// first bus handed is kept; without one, the node's stop leaves its
    /// jobs and closes the library alone. The photo-access layer's points
    /// are declared there too ([`crate::photo_access::points`]).
    pub fn quit_on(&self, bus: Arc<dyn bus_contract::Bus>) {
        crate::node_quit::declare(&*bus);
        crate::photo_access::points::declare(&*bus);
        let _ = self.0.quit_bus.set(bus);
    }

    /// How long the node's stop takes at most with the jobs adopted now:
    /// its quit listeners' declared deadlines plus a margin, under a hard
    /// ceiling ([`crate::node_quit::stop_deadline`]). What a host waits
    /// for the node's stop.
    pub fn stop_deadline(&self) -> Duration {
        crate::node_quit::stop_deadline(&self.0.jobs())
    }

    /// The bus the node's quit is asked on, once handed
    /// ([`LocalNode::quit_on`]): its listeners, for introspection.
    pub fn quit_bus(&self) -> Option<Arc<dyn bus_contract::Bus>> {
        self.0.quit_bus.get().cloned()
    }

    /// Whether the node was asked to quit.
    pub fn quitting(&self) -> bool {
        self.0.read(|s| s.quit.is_some())
    }

    /// Whether the node stopped (its vault shut down).
    pub fn stopped(&self) -> bool {
        self.0.read(|s| s.stopped)
    }

    /// Whether the node closed its vault cleanly (the clean-shutdown
    /// marker written): what a process ending now may count on.
    pub fn closed(&self) -> bool {
        self.0.read(|s| s.closed)
    }

    /// The node's flushes so far.
    pub fn flushes(&self) -> u64 {
        self.0.read(|s| s.flushes)
    }

    /// Waits until the node stopped, at most `deadline`; whether it did.
    pub fn wait_stopped(&self, deadline: Duration) -> bool {
        let state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(state, deadline, |s| !s.stopped)
            .unwrap_or_else(PoisonError::into_inner);
        state.stopped
    }
}

/// A connected client; dropping it disconnects.
#[derive(Debug)]
pub struct Client(Link);

impl Client {
    /// The node this client is connected to.
    pub fn link(&self) -> &Link {
        &self.0
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        (self.0)
            .0
            .update(|s| s.clients = s.clients.saturating_sub(1));
    }
}

/// The local node, the vault's owner: embedded in the desktop's process,
/// or headless in `helios-node`.
pub struct LocalNode<S: Store + 'static> {
    vault: Arc<Vault<S>>,
    bus: Arc<Bus>,
    link: Link,
    runner: Option<JoinHandle<()>>,
    promises: Arc<crate::promises::Promises<S>>,
    import_watch: crate::import_promise::Watch,
}

impl<S: Store + 'static> LocalNode<S> {
    /// Opens the vault on `store`, announcing its changes on `bus`, and
    /// starts the node: it flushes every `every` until it stops.
    pub fn open(store: S, bus: Arc<Bus>, every: Duration) -> Self {
        Self::own(Vault::new(store), bus, every)
    }

    /// Takes `vault`, already open (read before the bus existed: the
    /// settings it keeps size the bus), announcing its changes on `bus`
    /// from now on, and starts the node as [`LocalNode::open`] does.
    pub fn own(vault: Vault<S>, bus: Arc<Bus>, every: Duration) -> Self {
        let vault = Arc::new(vault.with_bus(bus.clone()));
        // The node's promises, with the kinds it runs (imports by rule);
        // those a stop or a crash left unsettled are taken up again when
        // their kind resumes, else failed `interrupted` (crate::promises).
        let import_watch = crate::import_promise::Watch::default();
        let promises = Arc::new(crate::import_promise::register_watched(
            crate::promises::Promises::new(
                vault.clone(),
                helios_core::jobs::Jobs::new(bus.clone()),
            ),
            bus.clone(),
            import_watch.clone(),
        ));
        if let Err(e) = promises.recover() {
            log::warn!(target: "helios::node", "promises not recovered: {e}");
        }
        let link = Link(Arc::default());
        let _ = link.0.facts.set(bus.clone());
        let runner = {
            let (vault, life, facts) = (vault.clone(), link.0.clone(), bus.clone());
            std::thread::Builder::new()
                .name("helios-node".into())
                .spawn(move || run(&vault, &life, &facts, every))
                .map_err(|e| log::warn!(target: "helios::node", "no thread to flush on: {e}"))
                .ok()
        };
        Self {
            vault,
            bus,
            link,
            runner,
            promises,
            import_watch,
        }
    }

    /// Where the watch of the node's imports by rule is set: what it
    /// holds from then on hears them (the desktop's undo step, its
    /// panels). An import resumed as the node started is not heard.
    pub fn import_watch(&self) -> crate::import_promise::Watch {
        self.import_watch.clone()
    }

    /// The node's promises: what its endpoints answer `promises.*` and
    /// an import by rule with.
    pub fn promises(&self) -> &Arc<crate::promises::Promises<S>> {
        &self.promises
    }

    /// Watches `volumes` (the machine's: `helios_storage::system()`) on a
    /// thread of the node's, with or without a window: their comings and
    /// goings are published on the node's bus, then passed through their
    /// points on `hooks`, the application's bus ([`crate::volumes`]). The
    /// watch stops as the node stops.
    pub fn watch_volumes(
        &self,
        volumes: Arc<dyn Volumes>,
        hooks: Arc<dyn bus_contract::Bus>,
    ) -> VolumeWatch {
        let watch = VolumeWatch::start(volumes, self.bus.clone(), hooks, crate::volumes::POLL);
        self.link
            .0
            .watches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(watch.clone());
        watch
    }

    /// The node's quit is asked on `bus`, the application's
    /// ([`Link::quit_on`]).
    pub fn quit_on(&self, bus: Arc<dyn bus_contract::Bus>) {
        self.link.quit_on(bus);
    }

    /// Runs the link watch with the nodes this one is paired with
    /// ([`crate::nodes::watch_with`], `watching` as it says, its
    /// `arrived` the node's): every `every`, each online node's library
    /// exchanged and its photos' thumbnails fetched into `thumbs`. The
    /// photos whose thumbnails came are said on the node's bus
    /// ([`crate::nodes::ThumbsArrived`]), and so are the known nodes
    /// coming online or going offline ([`crate::nodes::PeerOnline`],
    /// [`crate::nodes::PeerOffline`]). The node's quit stops it
    /// (`helios.node.quit.links`).
    pub fn watch_links(
        &self,
        every: Duration,
        thumbs: Option<std::path::PathBuf>,
        watching: crate::nodes::Watching,
    ) -> crate::nodes::LinkWatch
    where
        S: Send,
    {
        let bus = self.bus.clone();
        let peers_bus = self.bus.clone();
        let watching = crate::nodes::Watching {
            peers: Some(Box::new(move |changes: &[crate::nodes::PeerChange]| {
                for change in changes {
                    change.publish(&peers_bus);
                }
            })),
            arrived: Some(Box::new(move |photos: &[String]| {
                bus.publish(
                    "node",
                    None,
                    &crate::nodes::ThumbsArrived {
                        photos: photos.to_vec(),
                    },
                );
            })),
            ..watching
        };
        let watch = crate::nodes::watch_with(&self.vault, every, thumbs, watching);
        self.link.adopt(Arc::new(watch.clone()));
        watch
    }

    /// The vault the node owns, for the clients in its process.
    pub fn vault(&self) -> &Arc<Vault<S>> {
        &self.vault
    }

    /// The node's library as the desktop in its process uses it, its
    /// promises the node's.
    pub fn library(&self) -> crate::desktop::Library<S> {
        crate::desktop::Library::on(self.vault.clone(), self.bus.clone())
            .with_promises(self.promises.clone())
    }

    /// The settings layers the node keeps (the person's and the
    /// libraries'), for a client to read and write.
    pub fn settings(&self) -> NodeSettings<S> {
        NodeSettings::new(self.vault.clone(), self.bus.clone())
    }

    /// The node's life, for the shell to ask it to quit.
    pub fn link(&self) -> Link {
        self.link.clone()
    }

    /// Connects a client (a GUI); it disconnects when dropped.
    pub fn connect(&self) -> Client {
        self.link.0.update(|s| s.clients += 1);
        Client(self.link.clone())
    }

    /// Stops the node now, clients or not (the host's last word, as the
    /// process ends): the last flush, the vault shut down. Waits for it.
    pub fn stop(mut self) {
        self.link.0.update(|s| {
            if s.clients > 0 && !s.stopped {
                log::warn!(target: "helios::node", "stopped with {} clients connected", s.clients);
            }
            s.force = true;
        });
        match self.runner.take() {
            Some(runner) => {
                if runner.join().is_err() {
                    log::warn!(target: "helios::node", "its thread stopped (a panic)");
                }
            }
            None => close(&self.vault, &self.link.0, &self.bus),
        }
    }
}

/// The node's thread: a flush every `every`, until it stops; then the
/// last flush and the vault shut down.
fn run<S: Store + 'static>(vault: &Arc<Vault<S>>, life: &Life, facts: &Arc<Bus>, every: Duration) {
    loop {
        let state = life.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (state, _) = life
            .changed
            .wait_timeout_while(state, every, |s| !s.stopping())
            .unwrap_or_else(PoisonError::into_inner);
        if state.stopping() {
            break;
        }
        drop(state);
        match vault.flush() {
            Ok(()) => life.update(|s| s.flushes += 1),
            Err(e) => log::warn!(target: "helios::node", "cannot flush the vault: {e}"),
        }
    }
    close(vault, life, facts);
}

/// The node's quit (`helios.node.quit`, [`crate::node_quit`]): its jobs
/// settled one listener per adopter, each within its deadline, then the
/// vault shut down (flushed, marked clean, closed to writes), last. What
/// it did is said on `facts` for the node's clients.
fn close<S: Store + 'static>(vault: &Arc<Vault<S>>, life: &Life, facts: &Arc<Bus>) {
    for watch in life
        .watches
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .drain(..)
    {
        watch.stop();
    }
    life.wait_for_jobs();
    let cancelling = life.read(|s| s.quit != Some(AtQuit::Wait) || s.force);
    let Some(bus) = life.quit_bus.get().cloned() else {
        // No application bus handed: no request to settle the jobs with
        // deadlines; they are left (what they wrote is in the vault, a
        // later write is refused) and the library closes.
        log::warn!(target: "helios::node", "no bus for the node's quit: its jobs are left");
        let done = vault.shut_down();
        finish(life, &done);
        return;
    };
    // The vault's close says how it went here: the request keeps only
    // whether its listener did its part.
    let closed: Arc<Mutex<Option<Result<(), String>>>> = Arc::default();
    {
        let (vault, closed) = (vault.clone(), closed.clone());
        // Its row on the end splash is the client's, from the node's
        // facts (`node_quit::ListenerBegan`), like the jobs' rows.
        crate::node_quit::listen(&*bus, facts, &life.jobs(), move || {
            let done = vault.shut_down();
            *closed.lock().unwrap_or_else(PoisonError::into_inner) = Some(done.clone());
            done
        });
    }
    let ended = crate::node_quit::ask(&*bus, facts, crate::node_quit::NodeQuitAsk { cancelling });
    // The library's close must run: a bus that did not run it (a listener
    // refused, which none of the node's does) is not trusted with it.
    let done = closed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_else(|| vault.shut_down());
    life.quit_ended.set(ended);
    finish(life, &done);
}

/// The node stopped: whether its library closed cleanly.
fn finish(life: &Life, done: &Result<(), String>) {
    if let Err(e) = done {
        log::warn!(target: "helios::node", "cannot close the vault cleanly: {e}");
    }
    life.update(|s| {
        if done.is_ok() {
            s.flushes += 1;
        }
        s.stopped = true;
        s.closed = done.is_ok();
    });
    crate::quit::mark("vault closed by the node");
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_vault_sqlite::SqliteStore;
    use std::time::Instant;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("helios-node-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The database file alone (its log left behind): what a power loss
    /// would keep.
    fn file_alone(dir: &std::path::Path, name: &str) -> SqliteStore {
        let to = dir.join(name);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::copy(dir.join("vault.db"), to.join("vault.db")).unwrap();
        SqliteStore::open(&to.join("vault.db")).unwrap()
    }

    /// With no window at all, the node saves on its own schedule: what a
    /// client wrote reaches the database file at the node's next flush.
    #[test]
    fn the_node_saves_without_any_window() {
        let dir = scratch("schedule");
        let store = SqliteStore::open(&dir.join("vault.db")).unwrap();
        let node = LocalNode::open(store, Arc::new(Bus::new()), Duration::from_millis(20));
        let link = node.link();
        node.vault()
            .set_config_layer("user", Some("a = 1"))
            .unwrap();
        let before = link.flushes();
        let deadline = Instant::now() + Duration::from_secs(10);
        while link.flushes() < before + 2 {
            assert!(Instant::now() < deadline, "no flush in 10 s");
            std::thread::sleep(Duration::from_millis(10));
        }
        let alone = file_alone(&dir, "copy");
        assert_eq!(
            Vault::new(alone).config_layer("user").unwrap().as_deref(),
            Some("a = 1"),
            "in the file, without the log"
        );
        assert!(!link.stopped());
        node.stop();
        assert!(link.stopped());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Quit asked while a client is connected: the vault stays open until
    /// the client disconnects, then the node closes it, cleanly.
    #[test]
    fn the_node_stops_once_quit_and_its_last_client_is_gone() {
        let dir = scratch("quit");
        let store = SqliteStore::open(&dir.join("vault.db")).unwrap();
        // A long schedule: only the stop flushes.
        let node = LocalNode::open(store, Arc::new(Bus::new()), Duration::from_hours(1));
        let link = node.link();
        let client = node.connect();
        link.quit();
        assert!(
            !link.wait_stopped(Duration::from_millis(50)),
            "a client is left"
        );
        node.vault()
            .set_config_layer("user", Some("b = 2"))
            .unwrap();
        drop(client);
        assert!(link.wait_stopped(Duration::from_secs(10)), "stopped");
        assert!(
            node.vault().set_config_layer("user", Some("late")).is_err(),
            "closed to writes"
        );
        node.stop();
        let again = SqliteStore::open(&dir.join("vault.db")).unwrap();
        assert!(!again.report().unclean_shutdown, "closed cleanly");
        assert_eq!(
            Vault::new(again).config_layer("user").unwrap().as_deref(),
            Some("b = 2")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A job whose stop does not end in time: a backup stuck copying to
    /// a slow disk, which neither its cancel nor its wait gets out of
    /// before the test lets it go.
    struct Stuck {
        released: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Stuck {
        fn hold(&self, limit: Duration) -> bool {
            let (released, woken) = &*self.released;
            let held = released.lock().unwrap_or_else(PoisonError::into_inner);
            let (held, _) = woken
                .wait_timeout_while(held, limit, |r| !*r)
                .unwrap_or_else(PoisonError::into_inner);
            *held
        }

        fn release(released: &Arc<(Mutex<bool>, Condvar)>) {
            *released.0.lock().unwrap() = true;
            released.1.notify_all();
        }
    }

    impl NodeJobs for Stuck {
        fn running(&self) -> Vec<String> {
            vec!["backup-1".into()]
        }

        fn cancel_all(&self) {
            self.hold(Duration::from_mins(1));
        }

        fn wait(&self, deadline: Duration) -> bool {
            self.hold(deadline)
        }
    }

    /// The longest the node's stop may take: what the process deadline
    /// a signal gives (helios-gui's `ending::DEADLINE`) is made from.
    const PROCESS_DEADLINE: Duration = STOP_DEADLINE;

    /// A quit confirmed while a job's stop hangs: the node stops the job
    /// within its deadline and still closes the library cleanly, before
    /// the process would be ended.
    #[test]
    fn a_job_stuck_stopping_does_not_keep_the_library_open_past_the_process_deadline() {
        let dir = scratch("stuck-cancel");
        let store = SqliteStore::open(&dir.join("vault.db")).unwrap();
        let node = LocalNode::open(store, Arc::new(Bus::new()), Duration::from_hours(1));
        node.quit_on(Arc::new(egui_pop_hooks::Kernel::new()));
        let link = node.link();
        let released: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        link.adopt(Arc::new(Stuck {
            released: released.clone(),
        }));
        let client = node.connect();
        link.quit_cancelling_jobs();
        drop(client);
        let stopped = link.wait_stopped(PROCESS_DEADLINE);
        Stuck::release(&released);
        assert!(stopped, "the library closed before the process deadline");
        node.stop();
        let again = SqliteStore::open(&dir.join("vault.db")).unwrap();
        assert!(!again.report().unclean_shutdown, "closed cleanly");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The host's last word (`stop`, no quit asked: eframe ending on an
    /// error) with a job that does not end: the stop does not wait for
    /// it without a limit.
    #[test]
    fn the_hosts_stop_does_not_wait_for_a_stuck_job_without_a_limit() {
        let dir = scratch("stuck-stop");
        let store = SqliteStore::open(&dir.join("vault.db")).unwrap();
        let node = LocalNode::open(store, Arc::new(Bus::new()), Duration::from_hours(1));
        node.quit_on(Arc::new(egui_pop_hooks::Kernel::new()));
        let link = node.link();
        let released: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        link.adopt(Arc::new(Stuck {
            released: released.clone(),
        }));
        let (done, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            node.stop();
            let _ = done.send(());
        });
        let in_time = stopped.recv_timeout(PROCESS_DEADLINE).is_ok();
        Stuck::release(&released);
        assert!(in_time, "the stop ended within the process deadline");
        assert!(link.stopped());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
