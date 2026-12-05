//! The Settings app's reads through egui-pop's read kernel
//! (`egui_pop::api::reads`): the Storage page's "In use" (`cache.stats`)
//! and "Volumes" (`library.volumes`, `library.backupStrategy`), the
//! Health page's findings (`health.findings`) and the accounts
//! (`import.accounts`) are read
//! away from the frame, kept by command and arguments, shown at once
//! from what was last read and read again in the background; a refresh
//! never blanks them.
//!
//! - The transport ([`RegistryReads`]) calls the read-only command's own
//!   handler from Helios's registry on the kernel's thread, so the
//!   command stays the one place its answer is written (agents and the
//!   palette run the same).
//! - Each read's policy ([`POLICIES`]): how long it stays fresh, and
//!   which node events make it out of date.
//! - Invalidation: the node-event relay's listener `reads` (on
//!   `storage.*`, `library.*`, `helios.volume.*` and `cache.*`) hands each node
//!   fact to the kernel at every frame; `helios.node.resync` (a hole in a node's
//!   events) makes every value out of date. The storage link's own
//!   changes (an edit saved, a read after a scan) reach it as
//!   `storage.volumes.changed` ([`Shell::read_fact`]); the health check's
//!   `health.*` and the accounts' `account.*` the same way. Nothing calls
//!   the Settings app's `refresh`: a read follows its events.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui_pop::api::reads::{ReadKernel, ReadPolicy, ReadTransport};
use helios_shell::commands::{Origin, Registry};
use serde_json::Value;

use super::Shell;
use crate::node_events::NodeEvent;

/// The reads the kernel serves: each command, how long its value stays
/// fresh (`None`: until an event), and the events that make it out of
/// date.
pub const POLICIES: &[(&str, Option<Duration>, &[&str])] = &[
    // The caches' sizes move all the time: short, read again while shown.
    (
        crate::caches::STATS_COMMAND,
        Some(Duration::from_secs(5)),
        &["cache.*"],
    ),
    // The volumes: free space read again now and then; a disk coming or
    // going, a scan or an edit says so at once.
    // The health check's findings change only when a run starts or ends
    // or a finding is ignored, each said as `health.*`.
    (super::health::FINDINGS, None, &["health.*"]),
    // The update check's state changes when a check starts or ends, said
    // as `update.*`; "checked 5 minutes ago" moves on by itself.
    (
        super::updates::STATE,
        Some(Duration::from_mins(1)),
        &["update.*"],
    ),
    // The accounts: removed or signed out here, said as `account.*`; a
    // sign-in's progress (connecting, connected) is read again now and
    // then while shown.
    (
        super::accounts_admin::ACCOUNTS,
        Some(Duration::from_secs(2)),
        &["account.*"],
    ),
];

/// Every read policy: the desktop's own ([`POLICIES`]) and the feature
/// crates' (storage's).
fn policies()
-> impl Iterator<Item = &'static (&'static str, Option<Duration>, &'static [&'static str])> {
    POLICIES.iter().chain(helios_storage_ui::READ_POLICIES)
}

/// Reads a read-only command through its handler in Helios's registry,
/// held only to take the handler.
pub struct RegistryReads {
    registry: Arc<Mutex<Registry>>,
}

impl RegistryReads {
    pub fn new(registry: Arc<Mutex<Registry>>) -> Self {
        Self { registry }
    }
}

impl ReadTransport for RegistryReads {
    fn serves(&self, command: &str) -> bool {
        policies().any(|(c, _, _)| *c == command)
    }

    fn read(&self, command: &str, args: &Value) -> Result<Value, String> {
        let handler = self
            .registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reader(command)
            .ok_or_else(|| format!("no read-only command `{command}`"))?;
        handler(args, &Origin::User)
    }
}

/// The kernel over `registry`, with [`POLICIES`].
pub fn kernel(registry: Arc<Mutex<Registry>>) -> Arc<ReadKernel> {
    let k = ReadKernel::new(Arc::new(RegistryReads::new(registry)));
    for (command, fresh, events) in policies() {
        let mut p = ReadPolicy::new().invalidated_by(events);
        p.fresh_for = *fresh;
        k.policy(command, p);
    }
    Arc::new(k)
}

/// The node facts the reads listen to.
pub const LISTENS: &[&str] = &[
    "storage.*",
    "helios.library.*",
    "helios.volume.*",
    "cache.*",
];

/// The reads' listener on the application bus's points, for the
/// desktop's own node's facts.
pub const READS: &str = crate::node_volumes::READS;

/// A volume come or gone, as node `local`'s event.
fn volume_event(change: &crate::node_volumes::Change) -> NodeEvent {
    use crate::node_volumes::{Change, SOURCE};
    use helios_core::Event;
    let (kind, payload) = match change {
        Change::Mounted(m) => (
            crate::node_volumes::Mounted::KIND,
            serde_json::to_value(m).unwrap_or_default(),
        ),
        Change::Unmounted(u) => (
            crate::node_volumes::Unmounted::KIND,
            serde_json::to_value(u).unwrap_or_default(),
        ),
    };
    NodeEvent {
        node: crate::node_events::LOCAL.to_string(),
        event: helios_core::Envelope {
            seq: 0,
            mono_us: 0,
            wall_ms: 0,
            source: SOURCE.to_string(),
            cause: None,
            kind,
            payload,
        },
    }
}

pub use helios_storage_ui::VOLUMES_CHANGED;

impl Shell {
    /// Attaches the read kernel to the Settings app, once.
    pub(super) fn attach_reads(&mut self) {
        let Some(admin) = self.core.app.handle().service(&egui_pop::api::admin::ADMIN) else {
            return;
        };
        if admin.reads().is_none() {
            admin.attach_reads(kernel(self.core.registry.clone()));
        }
        if self.core.reads.is_none() {
            // A remote node's facts come through the node listener table;
            // the desktop's own node's are the application bus's, heard
            // by the same listener as `helios.reads`.
            let listener = self.core.node_events.listen("reads", LISTENS);
            let bus = self.core.app.handle().bus();
            let refused = self.core.node_events.listen_local(
                &*bus,
                READS,
                "helios.reads",
                LISTENS,
                crate::FACTS.iter().copied(),
                listener.hand(),
            );
            for e in refused {
                log::error!(target: "helios", "{READS}: {e}");
            }
            let (hand, events) = (listener.hand(), self.core.node_events.clone());
            let listened =
                crate::node_volumes::listen_both(&*bus, READS, "helios.reads", move |change| {
                    hand(volume_event(change));
                    events.wake_window();
                });
            if let Err(e) = listened {
                log::error!(target: "helios", "{READS}: {e}");
            }
            self.core.reads = Some(listener);
        }
    }

    /// Each frame: the node facts heard since reach the kernel.
    pub(super) fn reads_frame(&self) {
        let Some(listener) = &self.core.reads else {
            return;
        };
        let Some(k) = self.reads() else {
            return;
        };
        for e in listener.try_iter() {
            if e.is_resync() {
                k.invalidate_all();
            } else {
                k.event(e.event.kind);
            }
        }
    }

    /// A fact the reads follow (`storage.volumes.changed`): the values
    /// it makes out of date are read again, shown meanwhile. The
    /// adapter the node-event relay's listener will call.
    pub fn read_fact(&self, name: &str) {
        if let Some(k) = self
            .core
            .app
            .handle()
            .service(&egui_pop::api::admin::ADMIN)
            .and_then(|a| a.reads())
        {
            k.event(name);
        }
    }

    /// The read kernel the Settings app reads through.
    pub fn reads(&self) -> Option<Arc<ReadKernel>> {
        self.core
            .app
            .handle()
            .service(&egui_pop::api::admin::ADMIN)
            .and_then(|a| a.reads())
    }
}
