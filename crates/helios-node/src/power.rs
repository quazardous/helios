//! A node on a machine that powers itself off when idle (a NAS whose
//! script reads the disks' activity, then runs `poweroff`): what the node
//! tells such a script, and the file it keeps for it.
//!
//! - **Busy** ([`Work::busy`]): the node does real work, a job running
//!   (a backup received or verified, a scan, an import, a health run), a
//!   promise at work, or an object transfer, served or sent
//!   ([`helios_node_core::objects::transfers`]), or a catalogue snapshot
//!   taken or placed ([`helios_node_core::catalogue::Snapshots::busy`]),
//!   or a power-aware batch running
//!   ([`helios_node_core::power_aware::PowerAware::running`]). Clients
//!   connected and pings are not work.
//! - **The power-aware mode** (`[power] aware`, off by default) is shown
//!   in the same entity (`power_aware`): on or off, its window, whether
//!   deferred work may run now and why, the clients connected, and what
//!   is deferred.
//! - **`helios-node status --busy`** ([`ask_busy`]) asks the running node
//!   through its local socket (the inspect entity [`ENTITY`]): exit 0
//!   while it is busy, 1 when it is idle or no node answers.
//! - **The busy flag** ([`keep_flag`], `[power] busy_flag` in the node's
//!   config file): a file that exists only while the node is busy, removed
//!   once idle, at start-up when a crash left it, and as the node stops.
//!
//! Looking costs no disk write: the flag thread reads what runs in memory
//! (and the vault's open promises, a read) once a second, and writes only
//! the flag file, only when busy turns to idle or back.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use helios_core::Describe;
use helios_core::jobs::Jobs;
use helios_inspect::transport::{Address, request_within};
use helios_node_core::catalogue::Snapshots;
use helios_node_core::power_aware::PowerAware;
use helios_node_core::promises::Promises;
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

/// The inspect entity that says whether the node is busy.
pub const ENTITY: &str = "power";

/// How often the busy flag is brought up to date.
pub const FLAG_EVERY: Duration = Duration::from_secs(1);

/// How long `status --busy` waits for the node's answer.
pub const ASK_WITHIN: Duration = Duration::from_secs(5);

/// What the node is doing, as a power-off script reads it.
#[derive(Clone)]
pub struct Work {
    jobs: Jobs,
    promises: Option<Arc<Promises<SqliteStore>>>,
    snapshots: Option<Arc<Snapshots<SqliteStore>>>,
    power_aware: PowerAware,
}

impl Work {
    pub fn new(jobs: Jobs, promises: Option<Arc<Promises<SqliteStore>>>) -> Self {
        Self {
            jobs,
            promises,
            snapshots: None,
            power_aware: PowerAware::off(),
        }
    }

    /// Counts a power-aware batch running as work, and shows the mode.
    #[must_use]
    pub fn with_power_aware(mut self, power_aware: PowerAware) -> Self {
        self.power_aware = power_aware;
        self
    }

    /// Counts the catalogue's snapshots, taken or placed, as work.
    #[must_use]
    pub fn with_snapshots(mut self, snapshots: Option<Arc<Snapshots<SqliteStore>>>) -> Self {
        self.snapshots = snapshots;
        self
    }

    /// The running jobs' ids, the object transfers, whether a promise is
    /// at work, and whether a catalogue snapshot is taken or placed.
    fn now(&self) -> (Vec<String>, usize, bool, bool) {
        (
            self.jobs.running(),
            helios_node_core::objects::transfers(),
            self.promises.as_ref().is_some_and(|p| p.working()),
            self.snapshots.as_ref().is_some_and(|s| s.busy()),
        )
    }

    /// Whether the node does real work now.
    pub fn busy(&self) -> bool {
        let (jobs, transfers, promises, snapshot) = self.now();
        !jobs.is_empty() || transfers > 0 || promises || snapshot || self.power_aware.running()
    }
}

impl Describe for Work {
    fn describe(&self) -> Value {
        let (jobs, transfers, promises, snapshot) = self.now();
        json!({
            "busy": !jobs.is_empty()
                || transfers > 0
                || promises
                || snapshot
                || self.power_aware.running(),
            "jobs": jobs,
            "transfers": transfers,
            "promises": promises,
            "snapshot": snapshot,
            "power_aware": self.power_aware.describe(),
        })
    }
}

/// Keeps the busy flag at `path`, on a thread of its own: removed now if
/// a crash left it, then there exactly while `work` is busy.
pub fn keep_flag(work: Work, path: PathBuf) {
    remove_flag(&path);
    let spawned = std::thread::Builder::new()
        .name("helios-node-busy-flag".into())
        .spawn(move || {
            let mut up = false;
            loop {
                let busy = work.busy();
                if busy != up {
                    if busy {
                        raise_flag(&path);
                    } else {
                        remove_flag(&path);
                    }
                    up = busy;
                }
                std::thread::sleep(FLAG_EVERY);
            }
        });
    if let Err(e) = spawned {
        log::warn!(target: "helios::node", "no thread to keep the busy flag on: {e}");
    }
}

fn raise_flag(path: &Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, format!("{}\n", std::process::id())) {
        log::warn!(target: "helios::node", "busy flag {}: {e}", path.display());
    }
}

/// Removes the busy flag at `path`, if it is there.
pub fn remove_flag(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!(target: "helios::node", "busy flag {}: {e}", path.display()),
    }
}

/// Asks the node serving inspect requests at `address` whether it is
/// busy: `Ok(true)` while it works, `Ok(false)` when idle, the reason
/// when no node answers.
///
/// # Errors
/// No node at `address`, or an answer without the [`ENTITY`].
pub fn ask_busy(address: &Address) -> Result<bool, String> {
    let request = json!({ "cmd": "describe", "entity": ENTITY });
    let answer = request_within(address, &request, ASK_WITHIN)
        .map_err(|e| format!("no node answers at {address}: {e}"))?;
    answer["describe"]["busy"]
        .as_bool()
        .ok_or_else(|| format!("the node at {address} does not say whether it is busy: {answer}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_with_no_job_and_no_transfer_is_idle_and_one_with_a_job_is_busy() {
        let jobs = Jobs::new(Arc::new(helios_core::Bus::new()));
        let work = Work::new(jobs.clone(), None);
        // Transfers are counted process-wide: other tests may run one.
        if helios_node_core::objects::transfers() == 0 {
            assert!(!work.busy());
            assert_eq!(work.describe()["busy"], false);
        }
        let job = jobs.start(helios_core::jobs::Start::new("scan", "Scan", "import"));
        assert!(work.busy(), "a running job is work");
        assert_eq!(work.describe()["jobs"], json!(["scan"]));
        job.finished();
        assert!(jobs.running().is_empty(), "an ended job is not work");
    }

    #[test]
    fn the_power_aware_mode_shows_in_the_entity_off_by_default() {
        let jobs = Jobs::new(Arc::new(helios_core::Bus::new()));
        let off = Work::new(jobs.clone(), None).describe();
        assert_eq!(off["power_aware"]["enabled"], false);
        assert_eq!(off["power_aware"]["open"], "off");
        let on = Work::new(jobs, None)
            .with_power_aware(PowerAware::new(
                helios_node_core::power_aware::Terms {
                    enabled: true,
                    ..Default::default()
                },
                Box::new(|| 12 * 60),
            ))
            .describe();
        assert_eq!(on["power_aware"]["enabled"], true);
        assert_eq!(on["power_aware"]["open"], "closed", "{on}");
        assert_eq!(on["power_aware"]["window"], "02:00-05:00");
    }

    #[test]
    fn the_flag_left_by_a_crash_is_removed_at_start() {
        let dir = std::env::temp_dir().join(format!("helios-busy-flag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let flag = dir.join("busy");
        std::fs::write(&flag, "1\n").unwrap();
        let jobs = Jobs::new(Arc::new(helios_core::Bus::new()));
        keep_flag(Work::new(jobs, None), flag.clone());
        if helios_node_core::objects::transfers() == 0 {
            assert!(!flag.exists(), "removed at start");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
