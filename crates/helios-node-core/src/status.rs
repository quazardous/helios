//! What a node says it is (`docs/protocol.md`, "A node's status
//! record"): its kind (headless or desktop), Helios version, system,
//! uptime, its safe folders with their space, and its health. A node
//! answers it in `nodes.hello` (`status`); the node that pings keeps the
//! latest of each known node ([`crate::nodes`]), shows it in
//! `nodes.list` and publishes it as the fact [`STATUS`].
//!
//! A node older than the record answers none: `nodes.list` then says
//! `status: null`, which a window shows as unknown.
//!
//! The record's parts that live in memory (the kind, the health check's
//! runner, the jobs) are told once by whoever starts the node
//! ([`set_kind`], [`follow_health`], [`follow_jobs`]): the process-wide
//! source, like the crossable points `nodes.hello` lists
//! (`crate::bus_link::advertise`).

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use helios_core::jobs::Jobs;
use helios_health::Level;
use helios_health::runner::Runner;
use helios_vault::{Store, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The fact a node publishes when it learns a known node's status record.
pub const STATUS: &str = "helios.nodes.status";

/// The record's format: a field added keeps it, a field changed bumps it.
pub const FORMAT: u64 = 1;

/// The most running job ids a record lists.
pub const JOBS_LISTED: usize = 10;

/// What runs the node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `helios-node`, with no window (a NAS, a server).
    Headless,
    /// The desktop, its node embedded.
    Desktop,
}

impl Kind {
    /// Its name in the record.
    pub fn name(self) -> &'static str {
        match self {
            Self::Headless => "headless",
            Self::Desktop => "desktop",
        }
    }
}

#[derive(Default)]
struct Source {
    kind: Option<Kind>,
    health: Option<Runner>,
    jobs: Option<Jobs>,
}

static SOURCE: Mutex<Source> = Mutex::new(Source {
    kind: None,
    health: None,
    jobs: None,
});

fn source() -> std::sync::MutexGuard<'static, Source> {
    SOURCE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// When this process's node started, as the record's uptime counts it.
fn started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// Says what runs this process's node; its uptime counts from here.
pub fn set_kind(kind: Kind) {
    started();
    source().kind = Some(kind);
}

/// The health check whose last run the record tells.
pub fn follow_health(runner: Runner) {
    source().health = Some(runner);
}

/// The jobs whose running ones the record lists.
pub fn follow_jobs(jobs: Jobs) {
    source().jobs = Some(jobs);
}

/// This node's system: its name (`linux`, `macos`, `windows`), its
/// distribution or release when known, and its architecture.
pub fn os() -> Value {
    json!({
        "name": std::env::consts::OS,
        "version": os_version(),
        "arch": std::env::consts::ARCH,
    })
}

/// The system's release in words, when it says (Linux's `os-release`).
fn os_version() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/etc/os-release")
            .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
            .ok()?;
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(|v| v.trim().trim_matches('"').to_string())
                .filter(|v| !v.is_empty())
        };
        field("PRETTY_NAME").or_else(|| {
            let name = field("NAME")?;
            Some(match field("VERSION_ID") {
                Some(v) => format!("{name} {v}"),
                None => name,
            })
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The safe folders this node declares (its volumes with support terms,
/// seen on this machine): for each, its id and name, the bytes Helios's
/// copies use there, its free space and size as last seen, its quota,
/// class and preference.
///
/// # Errors
/// The vault's refusal.
pub fn folders<S: Store>(vault: &Vault<S>) -> Result<Vec<Value>, String> {
    let host = helios_storage::node();
    let used = helios_storage::strategy::usage(vault)?;
    Ok(helios_storage::registry::known(vault)?
        .into_iter()
        .filter(|v| {
            let on = v
                .node
                .as_deref()
                .or_else(|| v.last_seen.as_ref().map(|s| s.node.as_str()));
            v.support.is_some() && on.is_none_or(|n| n == host)
        })
        .map(|v| {
            let terms = v.support.clone().unwrap_or_default();
            json!({
                "id": v.id.as_str(),
                "name": v.name,
                "used": used.get(&v.id).copied().unwrap_or(0),
                "free": v.free,
                "capacity": v.capacity,
                "quota": terms.quota,
                "class": terms.class.name(),
                "preferred": terms.preferred,
            })
        })
        .collect())
}

/// The health part of the record: whether a check ran yet, the worst
/// level shown (`ok`, `warning`, `problem`) and how many findings need
/// attention, when the last run ended, whether one is under way. `null`
/// when this node runs no health check.
fn health(runner: &Runner) -> Value {
    let findings = runner.findings();
    let (level, attention) = match findings.worst() {
        Some((Level::Problem, n)) => ("problem", n),
        Some((_, n)) => ("warning", n),
        None => ("ok", 0),
    };
    json!({
        "ran": findings.ran(),
        "level": if findings.ran() { json!(level) } else { Value::Null },
        "attention": attention,
        "last_run": runner.last_ended_ms(),
        "running": runner.running(),
    })
}

/// The package this program runs from (`helios_update::Package::key`):
/// a headless node's or the desktop's, read once from its environment.
fn package(kind: Option<Kind>) -> &'static str {
    static PACKAGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    PACKAGE.get_or_init(|| {
        let program = match kind {
            Some(Kind::Headless) => helios_update::Program::Node,
            _ => helios_update::Program::Desktop,
        };
        helios_update::detect(&helios_update::Snapshot::capture(
            env!("CARGO_PKG_VERSION"),
            program,
        ))
        .key()
    })
}

/// This node's status record, as `nodes.hello` answers it.
///
/// # Errors
/// The vault's refusal.
pub fn record<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    let (kind, health, jobs) = {
        let s = source();
        (
            s.kind,
            s.health.as_ref().map(self::health),
            s.jobs.as_ref().map(Jobs::running),
        )
    };
    let mut running = jobs.unwrap_or_default();
    running.sort();
    let count = running.len();
    running.truncate(JOBS_LISTED);
    Ok(json!({
        "format": FORMAT,
        "kind": kind.map(Kind::name),
        "version": env!("CARGO_PKG_VERSION"),
        "package": package(kind),
        "os": os(),
        "uptime_s": started().elapsed().as_secs(),
        "at": crate::nodes::now_ms(),
        "folders": folders(vault)?,
        "health": health,
        "jobs": { "running": count, "ids": running },
    }))
}

/// The latest status record learned of each known node, by its id here:
/// kept in memory, so a ping that changes nothing else writes nothing
/// (`crate::nodes`), and shown by `nodes.list` over the one recorded.
static LEARNED: Mutex<Option<std::collections::HashMap<String, Value>>> = Mutex::new(None);

/// Keeps `status` as known node `id`'s latest record (`None` forgets it).
pub(crate) fn learn(id: &str, status: Option<Value>) {
    let mut learned = LEARNED.lock().unwrap_or_else(PoisonError::into_inner);
    let map = learned.get_or_insert_with(Default::default);
    match status {
        Some(status) => {
            map.insert(id.to_string(), status);
        }
        None => {
            map.remove(id);
        }
    }
}

/// Known node `id`'s latest record learned in this process, if any.
pub(crate) fn learned(id: &str) -> Option<Value> {
    LEARNED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(id)
        .cloned()
}

/// A known node's status record was learned (a ping it answered): the
/// node's id here, its vault id and the record (`null` from a node older
/// than the record), with the round trip's latency.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusLearned {
    pub id: String,
    pub vault_id: String,
    pub latency_ms: u64,
    pub status: Value,
}

impl helios_core::Event for StatusLearned {
    const KIND: &'static str = STATUS;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_says_the_version_system_and_folders() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let record = record(&vault).unwrap();
        assert_eq!(record["format"], FORMAT);
        assert_eq!(record["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(record["os"]["name"], std::env::consts::OS);
        assert_eq!(record["os"]["arch"], std::env::consts::ARCH);
        assert!(record["uptime_s"].is_u64(), "{record}");
        assert_eq!(record["folders"], json!([]));
    }
}
