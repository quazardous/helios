//! The node of `helios-node --vault`: one [`LocalNode`] owns the vault
//! (the same node the desktop embeds, `helios_node_core`), and the
//! process's other users of it (the settings' layers, the edit, the
//! workflow runs) borrow its handle instead of opening the file again.
//!
//! As it opens, the node starts the work that outlives a window, as the
//! desktop's does: it watches the machine's volumes, runs the backups
//! (a backup disk of the strategy plugged in starts one) and keeps the
//! health check's schedule, each run a job on the node's jobs (`helios.job.*`
//! on its bus). Without a window, the check's inputs keep a windowless
//! node's defaults ([`HealthInputs::checks`]: no cards, no snapshots).
//!
//! Imports done through the node ([`Importer`], the control endpoint's
//! `library.import`) publish their report on its bus
//! ([`Imported`], `helios.library.imported`); the node hears it and starts the
//! strategy's after-import backup, as the desktop does after its imports.
//!
//! The saved sources that import on their own (a card when plugged in, a
//! folder when new files appear) are imported by the node once asked
//! ([`VaultNode::run_automatic_imports`], [`crate::auto_import`]).
//!
//! [`VaultNode::stop`] is the process's end (SIGTERM, Ctrl-C): the
//! automatic imports stop (one under way cancelled), the volume watch
//! stops, running backups are cancelled (the copy under way
//! is recorded first), a health run under way ends, then the vault is
//! flushed and marked closed cleanly.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use helios_core::jobs::Jobs;
use helios_core::{Bus, Envelope, Event};
use helios_health::Findings;
use helios_health::runner::{Runner, Schedule};
use helios_library::auto_import::Timing;
use helios_library::import::{self, Report};
use helios_node_core::health::HealthInputs;
use helios_node_core::job_promises::JobPromises;
use helios_node_core::jobs::{Backups, Health};
use helios_node_core::node::{FLUSH_EVERY, Link, LocalNode};
use helios_node_core::settings::NodeSettings;
use helios_node_core::volumes::VolumeWatch;
use helios_storage::Volumes;
use helios_storage::strategy::Trigger;
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;
use serde_json::Value;

use crate::auto_import::AutoImports;
use crate::folder_scan::{FolderScans, Scanner};
use crate::node_config::{Folder, ScanTerms};

/// How often the node looks whether a health run is due (the desktop's
/// pace).
pub const HEALTH_CLOCK: Duration = Duration::from_secs(10);

/// Who publishes the node's own events on its bus.
pub const SOURCE: &str = "node";

/// An import done through the node ended: the node's after-import
/// backup starts on it.
pub use helios_node_core::endpoint::Imported;

/// What the after-import backup needs of an [`Imported`] event's
/// payload: what came in, and whether the import was cancelled.
fn imported(payload: &Value) -> Report {
    let count = |key: &str| payload[key].as_u64().unwrap_or(0);
    Report {
        added: count("added"),
        located: count("located"),
        cancelled: payload["cancelled"].as_bool().unwrap_or(false),
        ..Report::default()
    }
}

/// Imports into the node's vault, each announced on its bus
/// ([`Imported`]). A handle: the control endpoint keeps one.
#[derive(Clone)]
pub struct Importer {
    vault: Arc<Vault<SqliteStore>>,
    jobs: Jobs,
    bus: Arc<Bus>,
    link: Link,
    promises: Arc<helios_node_core::promises::Promises<SqliteStore>>,
}

impl Importer {
    /// The node's promises (`promises.*`), imports by rule among them.
    pub fn promises(&self) -> &Arc<helios_node_core::promises::Promises<SqliteStore>> {
        &self.promises
    }

    /// The node's vault, for its library commands ([`crate::library`]).
    pub fn vault(&self) -> &Arc<Vault<SqliteStore>> {
        &self.vault
    }

    /// The node's bus.
    pub fn bus(&self) -> &Arc<Bus> {
        &self.bus
    }

    /// The node's jobs.
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Imports `sources` (`helios_library::import`), the run a job on the
    /// node's jobs, each file's line to `emit`; then announces the report.
    /// Refused once the node is stopping.
    pub fn import(
        &self,
        sources: &[PathBuf],
        options: &import::Options,
        emit: &mut impl FnMut(&Value),
    ) -> Result<Report, String> {
        if self.link.quitting() || self.link.stopped() {
            return Err("the node is stopping: no import starts now".into());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let report = import::import(&self.vault, &self.jobs, sources, options, now, emit)?;
        self.bus
            .publish(SOURCE, None, &Imported { report: &report });
        Ok(report)
    }

    /// One part of an import run in parts (a folder scan's workers):
    /// [`Importer::import`] with no record and no announcement; the
    /// parts' sum goes to [`Importer::imported_in_parts`].
    pub fn import_part(
        &self,
        sources: &[PathBuf],
        options: &import::Options,
        emit: &mut impl FnMut(&Value),
    ) -> Result<Report, String> {
        if self.link.quitting() || self.link.stopped() {
            return Err("the node is stopping: no import starts now".into());
        }
        import::import_unrecorded(&self.vault, &self.jobs, sources, options, now_s(), emit)
    }

    /// An import run in parts ended: one record in the import history
    /// for `sources` (`outcome`: the parts' sum, or why none ran), then,
    /// when it ran, its report announced once.
    pub fn imported_in_parts(
        &self,
        sources: &[PathBuf],
        options: &import::Options,
        outcome: Result<&mut Report, &str>,
    ) {
        let places = options.places();
        let now = now_s();
        let shown = match &outcome {
            Ok(r) => Ok(&**r),
            Err(e) => Err(*e),
        };
        let record = helios_library::import_history::record_on(
            &self.vault,
            sources,
            &places,
            options,
            now,
            shown,
        );
        let record = match record {
            Ok(r) => Some(r.id),
            Err(e) => {
                log::warn!(target: "helios::node", "import history: {e}");
                None
            }
        };
        if let Ok(report) = outcome {
            report.history = record;
            self.bus.publish(SOURCE, None, &Imported { report });
        }
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Hears the imports announced on the bus and starts the after-import
/// backup of each, until stopped.
struct AfterImports {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AfterImports {
    /// How often the listener looks whether it must stop.
    const PACE: Duration = Duration::from_millis(100);

    fn start(heard: Receiver<Envelope>, backups: &Arc<Backups<SqliteStore>>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, backups) = (stop.clone(), Arc::downgrade(backups));
        let thread = std::thread::Builder::new()
            .name("helios-after-import".into())
            .spawn(move || {
                while !stopped.load(Ordering::SeqCst) {
                    match heard.recv_timeout(Self::PACE) {
                        Ok(e) if e.kind == Imported::KIND => {
                            if let Some(backups) = backups.upgrade() {
                                backups.start(Trigger::OnImport, Some(imported(&e.payload)));
                            }
                        }
                        Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| eprintln!("helios-node: no thread for the after-import backups: {e}"))
            .ok();
        Self { stop, thread }
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the node watches and when its health check runs.
pub struct Options {
    /// The volumes of the machine (`helios_storage::system()`).
    pub volumes: Arc<dyn Volumes>,
    /// When the health check runs.
    pub schedule: Schedule,
    /// How often a due health run is looked for.
    pub clock: Duration,
    /// The node's bus (`bus-contract`), where its health checks listen:
    /// the application's choice, built by the node's `main`.
    pub hooks: Arc<dyn bus_contract::Bus>,
    /// The power-aware mode (`[power] aware`): the daily full volume
    /// pass waits for a client or the window. Off by default.
    pub power_aware: helios_node_core::power_aware::PowerAware,
}

impl Options {
    /// The machine's volumes, the desktop's schedule (a run a while after
    /// start, then daily), the health checks on `hooks`.
    pub fn system(hooks: Arc<dyn bus_contract::Bus>) -> Self {
        Self {
            volumes: helios_storage::system(),
            schedule: Schedule::desktop(Instant::now()),
            clock: HEALTH_CLOCK,
            hooks,
            power_aware: helios_node_core::power_aware::PowerAware::off(),
        }
    }
}

/// The vault's owner in `helios-node`, with its jobs running.
pub struct VaultNode {
    node: LocalNode<SqliteStore>,
    watch: VolumeWatch,
    backups: Arc<Backups<SqliteStore>>,
    health: Arc<Health>,
    importer: Importer,
    after_imports: AfterImports,
    auto_imports: Option<AutoImports>,
    folder_scans: Option<FolderScans>,
    photos: Option<Arc<helios_node_core::photo_access::Service>>,
    /// The power-aware mode: the declared folders' scheduled scan waits
    /// for a client or the window.
    power_aware: helios_node_core::power_aware::PowerAware,
}

impl VaultNode {
    /// Takes `vault` (opened on `file`, its settings already read),
    /// announcing its changes on `bus`, and starts the node's jobs, each
    /// run reported on `jobs`.
    pub fn start(
        vault: Vault<SqliteStore>,
        file: &Path,
        bus: Arc<Bus>,
        jobs: &Jobs,
        options: Options,
    ) -> Self {
        // Heard from now on: no import announced before the listener runs.
        let heard = bus.subscribe();
        // The node's jobs mirrored as promises, from the first one.
        let mirrored = bus.subscribe();
        let node = LocalNode::own(vault, bus.clone(), FLUSH_EVERY);
        // Its stop is a request on the application's bus (`helios.node.quit`).
        node.quit_on(options.hooks.clone());
        let link = node.link();
        let watch = node.watch_volumes(options.volumes.clone(), options.hooks.clone());
        let backups = Backups::new(
            node.vault().clone(),
            jobs.clone(),
            options.volumes.clone(),
            |e| eprintln!("helios-node: {e}"),
        )
        .adopted_by(&link);
        // The volumes and where each photo is (present, offline,
        // missing), as the desktop's own node scans them: in full at start
        // and once a day; a volume that comes or goes alone (inside its
        // event, before the listeners that read the locations, the
        // backups' among them); a photo folder when its files change
        // (watched, the unwatched ones hourly). An idle node reads nothing
        // on its own, so a NAS's disks can sleep. A power-aware node
        // defers the daily pass while no client is connected, to its
        // next batch.
        let power = options.power_aware.clone();
        let pace = if power.enabled() {
            let gate = power.clone();
            helios_storage::scan::Pace::default()
                .deferring(move || gate.may_run(helios_node_core::power_aware::Deferred::FullScan))
        } else {
            helios_storage::scan::Pace::default()
        };
        let scanner = node.library().scan_volumes(
            options.volumes.clone(),
            helios_storage::node(),
            pace,
            |outcome| match outcome {
                Ok(report) => log::debug!(target: "helios::node", "volumes scanned: {report:?}"),
                Err(e) => log::warn!(target: "helios::node", "volumes: the scan failed: {e}"),
            },
        );
        let batch = scanner.scan_now_handle();
        power.on_batch(
            helios_node_core::power_aware::Deferred::FullScan,
            move || {
                batch.scan(&helios_storage::scan::Scope::All);
            },
        );
        if let Err(e) = helios_node_core::volumes::listen_scan(&*options.hooks, scanner) {
            eprintln!("helios-node: {}: {e}", helios_node_core::volumes::SCAN);
        }
        backups.follow(&*options.hooks);
        // Every read of a photo's bytes asks its layer on the node's bus.
        let photos = helios_node_core::photo_access::start(
            node.vault().clone(),
            file,
            options.hooks.clone(),
            bus.clone(),
            jobs.clone(),
        )
        .map_err(|e| eprintln!("helios-node: photo access: {e}"))
        .ok();
        let after_imports = AfterImports::start(heard, &backups);
        let importer = Importer {
            vault: node.vault().clone(),
            jobs: jobs.clone(),
            bus,
            link: link.clone(),
            promises: node.promises().clone(),
        };
        let inputs = HealthInputs::new(
            options.volumes,
            Some(node.vault().clone()),
            Some(file.to_path_buf()),
        );
        let runner = Runner::new(
            inputs.checks(options.hooks.clone()),
            helios_health::Context::default,
            Findings::default(),
            options.schedule,
        );
        runner.report_to(jobs.clone());
        let health = Health::adopted_by(runner, &link, options.clock);
        // What this node says it is, in `nodes.hello` (`status`).
        helios_node_core::status::set_kind(helios_node_core::status::Kind::Headless);
        helios_node_core::status::follow_jobs(jobs.clone());
        // Every job of the node's (backups, the health check, imports not
        // started by a promise…) is a promise of its own, seen by
        // `promises.list` and the desktops that connect; an import by rule
        // is its promise already. Adopted last: the other jobs' ends are
        // mirrored before the node stops.
        node.promises().cancel_through(jobs.clone());
        link.adopt(Arc::new(JobPromises::start(node.vault().clone(), mirrored)));
        Self {
            node,
            watch,
            backups,
            health,
            importer,
            after_imports,
            auto_imports: None,
            folder_scans: None,
            photos,
            power_aware: power,
        }
    }

    /// The photo-access layer the node runs, unless its listeners were
    /// refused.
    pub fn photos(&self) -> Option<&Arc<helios_node_core::photo_access::Service>> {
        self.photos.as_ref()
    }

    /// Scans the declared `folders` from now on ([`crate::folder_scan`]):
    /// now, then every `terms.every`, and when asked; their new and
    /// changed photos imported. Once: a second call gives the first
    /// handle. None when there is no folder.
    pub fn run_folder_scans(
        &mut self,
        folders: Vec<Folder>,
        terms: ScanTerms,
    ) -> Option<FolderScans> {
        if self.folder_scans.is_none() && !folders.is_empty() {
            let mut scanner = Scanner::new(self.importer.clone(), folders, terms);
            let power = self.power_aware.clone();
            if power.enabled() {
                let gate = power.clone();
                scanner = scanner.deferring(move || {
                    gate.may_run(helios_node_core::power_aware::Deferred::FolderScan)
                });
            }
            let scans = FolderScans::start(scanner);
            let batch = scans.clone();
            power.on_batch(
                helios_node_core::power_aware::Deferred::FolderScan,
                move || {
                    batch.scan_now();
                },
            );
            self.folder_scans = Some(scans);
        }
        self.folder_scans.clone()
    }

    /// Runs the saved sources' automatic imports from now on, with no
    /// window: a card plugged in (one there now included), new files in a
    /// watched folder, looked at every `timing.poll`
    /// ([`crate::auto_import`]). Once: a second call does nothing.
    pub fn run_automatic_imports(&mut self, timing: Timing) {
        if self.auto_imports.is_some() {
            return;
        }
        self.auto_imports = Some(AutoImports::start(
            self.importer.clone(),
            self.settings(),
            &self.watch,
            timing,
        ));
    }

    /// The vault the node owns, for the process's users of it.
    pub fn vault(&self) -> &Arc<Vault<SqliteStore>> {
        self.node.vault()
    }

    /// The node's life: its jobs, whether it stopped.
    pub fn link(&self) -> Link {
        self.node.link()
    }

    /// The machine's volumes, as the node watches them.
    pub fn watch(&self) -> &VolumeWatch {
        &self.watch
    }

    /// The backups the node runs.
    pub fn backups(&self) -> &Arc<Backups<SqliteStore>> {
        &self.backups
    }

    /// Imports into the vault, each followed by the strategy's
    /// after-import backup.
    pub fn importer(&self) -> &Importer {
        &self.importer
    }

    /// The settings layers the node keeps (`user`, `project/<folder>`),
    /// each change announced on its bus.
    pub fn settings(&self) -> NodeSettings<SqliteStore> {
        self.node.settings()
    }

    /// The health check whose schedule the node keeps.
    pub fn health(&self) -> &Runner {
        self.health.runner()
    }

    /// Stops the node (the process ends): the automatic imports stopped
    /// (one under way cancelled), no import starts a backup any more, the running backups cancelled
    /// (their copy under way recorded), the health check's schedule
    /// stopped, then the vault flushed and marked closed cleanly. Waits
    /// for it.
    pub fn stop(mut self) {
        if let Some(mut auto) = self.auto_imports.take() {
            auto.stop();
        }
        if let Some(scans) = self.folder_scans.take() {
            scans.stop();
        }
        self.after_imports.stop();
        self.node.link().quit_cancelling_jobs();
        self.node.stop();
    }
}
