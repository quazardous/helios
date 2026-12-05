//! The tree service, `helios.trees`: the trees the explorer's tabs show,
//! built once by the node for every view, kept current from the bus,
//! and read by the panels (`trees.sources`, `trees.get`).
//!
//! - **One snapshot per (kind, source).** A kind is a tree's shape
//!   (`physical` today: sources, volumes, folders); a source is where its
//!   data comes from: `local` (this computer), or `node:<vault id>` for
//!   another node, whose places reach this vault replicated
//!   (`helios-node:<vault id>/…`), so its last tree is always here, the
//!   node asleep or not.
//! - **Built off the panels' frames**, from one flat scan of the
//!   copies counted up their folders ([`helios_vault::Vault::folders`]),
//!   the known nodes and the vault's change mark, on a thread of its own:
//!   first when a tree is first asked for (never at start: the gallery's
//!   first read has the vault to itself), then after the library changed
//!   (the vault's
//!   contents, locations, a file changed outside, an import), once the
//!   changes are quiet for [`Timing::quiet`] and never later than
//!   [`Timing::late`] after the first.
//! - **A node online or offline** (`helios.node.peer.online`,
//!   `.offline`) changes only that source's state, with no scan.
//! - **Said on the bus**: each snapshot built anew, or whose state
//!   changed, is said as [`Changed`] (`helios.trees.changed`), a
//!   view-tier fact: the panels' reads of it are then read again.
//!
//! A snapshot is flat and parent-indexed ([`TreeNode`]), in display
//! order, with a `version` that moves only when its nodes changed. The
//! panels map it to their rows; they never count.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use helios_core::{Bus, Event};
use helios_vault::{REMOTE, Store, Vault, VolumeFolders};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};

/// The sources of a kind of tree, in their fixed order.
pub const SOURCES: &str = "trees.sources";
/// One source's tree of a kind.
pub const GET: &str = "trees.get";
/// The commands, in [`specs`]' order.
pub const IDS: &[&str] = &[SOURCES, GET];

/// The physical tree: each source's volumes and their folders.
pub const PHYSICAL: &str = "physical";
/// The kinds of tree served.
pub const KINDS: &[&str] = &[PHYSICAL];

/// This computer's source.
pub const LOCAL: &str = "local";
/// Another node's source: `node:<vault id>`.
pub const NODE: &str = "node:";

/// Who publishes the service's facts.
pub const BUS_SOURCE: &str = "trees";

/// The vault's facts that change the physical tree: photos in or out,
/// their copies' places, a file changed outside Helios, an import.
pub const REBUILT_BY: &[&str] = &[
    helios_vault::LIBRARY_CHANGED,
    helios_vault::LOCATIONS_CHANGED,
    helios_vault::changed::CHANGED_OUTSIDE,
    crate::endpoint::Imported::KIND,
];

/// How long [`GET`] waits for the first build before answering a
/// pending tree.
const FIRST_BUILD: Duration = Duration::from_secs(5);

/// Whether `id` is one of the commands run here.
pub fn handles(id: &str) -> bool {
    IDS.contains(&id)
}

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let kind = || {
        (
            "kind",
            json!({ "type": "string", "enum": KINDS, "description": "the kind of tree" }),
            true,
        )
    };
    vec![
        CommandSpec::new(SOURCES, "List the sources of a kind of tree", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[kind()])),
        CommandSpec::new(GET, "Read one source's tree of a kind", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[
                kind(),
                (
                    "source",
                    json!({ "type": "string",
                            "description": "`local`, or `node:<vault id>` for another node" }),
                    true,
                ),
            ])),
    ]
}

/// Where a source's tree stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No tree yet: the first build has not ended.
    #[default]
    Pending,
    /// The tree is the library's as it is now.
    Fresh,
    /// The tree shown is out of date: the library changed and the tree
    /// is built again.
    Refreshing,
}

/// A tree was built anew, or its source's state changed: the reads of
/// it are out of date.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub kind: String,
    pub source: String,
    /// The snapshot's version now.
    pub version: u64,
    pub state: State,
    /// Whether its source is reached now.
    pub online: bool,
}

impl Event for Changed {
    const KIND: &'static str = "helios.trees.changed";
}

/// What a node of a tree is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// The source itself, the tree's root.
    Source,
    /// A volume of the source (or the copies on none).
    Volume,
    /// A folder.
    Folder,
}

/// A node of a tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    /// Its parent, by index; `None` for the root.
    pub parent: Option<u32>,
    pub level: Level,
    /// What a click scopes to: a folder's key as the vault counts it
    /// (`/a/b`, `helios-node:<vault id>/<support>/<path>`); a volume's
    /// id (empty: the copies on no known volume); the source's id.
    pub key: String,
    /// Its raw name (the panel words "This computer"); empty when not
    /// known.
    pub label: String,
    /// The photos there or below (a volume's and a source's: summed
    /// over their top folders).
    pub count: u64,
    /// The volume the folder or volume is on, when known.
    pub volume: Option<String>,
}

/// A tree's counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub photos: u64,
    pub folders: u64,
}

/// One source's tree of a kind, as [`GET`] answers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeSnapshot {
    pub kind: String,
    pub source: String,
    pub state: State,
    /// Its source reached now (this computer always is).
    pub online: bool,
    /// When its source was last reached, in milliseconds since the epoch.
    pub last_seen: Option<u64>,
    /// When this tree was built, in milliseconds since the epoch.
    pub as_of: u64,
    /// The vault's change mark it was built at.
    pub mark: Option<(u64, u64)>,
    /// Moves when its nodes change.
    pub version: u64,
    /// The root's index in `nodes`.
    pub root: u32,
    /// Flat, parent-indexed, in display order (parents first).
    pub nodes: Vec<TreeNode>,
    pub counts: Counts,
}

/// A source of a kind, as [`SOURCES`] lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRow {
    pub source: String,
    /// Its name; empty for this computer and a node not known.
    pub name: String,
    pub state: State,
    pub online: bool,
    pub last_seen: Option<u64>,
    pub has_tree: bool,
    /// Its place among the sources: this computer first, then the other
    /// nodes by name; never moved by the order answers came in.
    pub order: u32,
}

/// A node this one knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    /// Its id among the known nodes (what the peer facts name).
    pub id: String,
    pub vault_id: String,
    pub name: String,
    pub online: bool,
    pub last_seen: Option<u64>,
}

/// What a build reads: the folders counted, the known nodes and the
/// vault's change mark.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub folders: VolumeFolders,
    pub nodes: Vec<Known>,
    pub mark: Option<(u64, u64)>,
}

/// Reads a [`Scan`] of `vault`.
///
/// # Errors
/// The vault could not be read.
pub fn scan<S: Store>(vault: &Vault<S>) -> Result<Scan, String> {
    let mark = vault.change_mark().map(|m| (m.0, m.1));
    let folders = vault.folders(&helios_vault::Query::default())?;
    let nodes = vault
        .known_nodes()?
        .into_iter()
        .filter_map(|(id, doc)| {
            let vault_id = doc["vault_id"].as_str()?.to_string();
            Some(Known {
                name: doc["name"].as_str().unwrap_or(&id).to_string(),
                online: doc["state"] == "online",
                last_seen: doc["last_seen"].as_u64(),
                id,
                vault_id,
            })
        })
        .collect();
    Ok(Scan {
        folders,
        nodes,
        mark,
    })
}

/// When a build follows the library's changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Built once the changes were quiet this long.
    pub quiet: Duration,
    /// And never later than this after the first change.
    pub late: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(250),
            late: Duration::from_secs(2),
        }
    }
}

type Scanner = Box<dyn Fn() -> Result<Scan, String> + Send + Sync>;

#[derive(Default)]
struct Held {
    /// By (kind, source).
    trees: BTreeMap<(String, String), Arc<TreeSnapshot>>,
    /// The known nodes, by vault id.
    known: BTreeMap<String, Known>,
    /// A tree was asked for: the first build may run.
    wanted: bool,
    /// The first build ended (well or not).
    built: bool,
    /// The last build's error, if it failed.
    error: Option<String>,
    /// The versions given so far.
    version: u64,
    builds: u64,
}

struct Inner {
    held: Mutex<Held>,
    /// Woken when a tree is first asked for.
    asked: Condvar,
    first: Condvar,
    bus: Arc<Bus>,
    scan: Scanner,
}

/// The tree service: its snapshots in memory, kept by a thread of its
/// own, which ends with it.
pub struct Trees {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Trees {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trees")
            .field("builds", &self.builds())
            .finish_non_exhaustive()
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The source a folder key is on: `node:<vault id>` for another node's
/// place, else this computer's.
fn source_of(key: &str) -> String {
    match key.strip_prefix(REMOTE) {
        Some(rest) => format!("{NODE}{}", rest.split('/').next().unwrap_or(rest)),
        None => LOCAL.to_string(),
    }
}

/// The nearest folder above `key` among `known`: the key cut at its last
/// separator, without it, then with it (a root keeps it: `/`, `C:\`).
fn parent_of(key: &str, known: &HashMap<&str, u32>) -> Option<u32> {
    let mut rest = key;
    loop {
        let trimmed = rest.trim_end_matches(['/', '\\']);
        let cut = trimmed.rfind(['/', '\\'])?;
        let (bare, with) = (&trimmed[..cut], &trimmed[..=cut]);
        if let Some(&i) = known.get(bare).or_else(|| known.get(with)) {
            return Some(i);
        }
        if bare.is_empty() {
            return None;
        }
        rest = bare;
    }
}

/// One source's physical tree: its root, its volumes and their folders.
fn physical_nodes(source: &str, name: &str, on: &VolumeFolders) -> (Vec<TreeNode>, Counts) {
    let mut nodes = vec![TreeNode {
        parent: None,
        level: Level::Source,
        key: source.to_string(),
        label: name.to_string(),
        count: 0,
        volume: None,
    }];
    let mut counts = Counts::default();
    for (volume, folders) in on {
        let id = volume.as_ref().map(|v| v.0.clone());
        let at = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
        nodes.push(TreeNode {
            parent: Some(0),
            level: Level::Volume,
            key: id.clone().unwrap_or_default(),
            label: String::new(),
            count: 0,
            volume: id.clone(),
        });
        let first = nodes.len();
        let index: HashMap<&str, u32> = folders
            .keys()
            .enumerate()
            .map(|(i, k)| (k.as_str(), u32::try_from(first + i).unwrap_or(u32::MAX)))
            .collect();
        let mut total = 0;
        for (key, n) in folders {
            let parent = parent_of(key, &index);
            if parent.is_none() {
                total += n;
            }
            nodes.push(TreeNode {
                parent: Some(parent.unwrap_or(at)),
                level: Level::Folder,
                key: key.clone(),
                label: key
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_string(),
                count: *n,
                volume: id.clone(),
            });
        }
        counts.folders += folders.len() as u64;
        nodes[at as usize].count = total;
        nodes[0].count += total;
    }
    counts.photos = nodes[0].count;
    (nodes, counts)
}

impl Inner {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, tree: &TreeSnapshot) {
        self.bus.publish(
            BUS_SOURCE,
            None,
            &Changed {
                kind: tree.kind.clone(),
                source: tree.source.clone(),
                version: tree.version,
                state: tree.state,
                online: tree.online,
            },
        );
    }

    /// Scans and builds every tree; says those that changed.
    fn build(&self) {
        let scanned = (self.scan)();
        let mut said = Vec::new();
        {
            let mut held = self.held();
            held.builds += 1;
            held.built = true;
            match scanned {
                Err(e) => {
                    log::warn!(target: "helios::node", "trees: {e}");
                    held.error = Some(e);
                }
                Ok(scan) => {
                    held.error = None;
                    held.known = scan
                        .nodes
                        .iter()
                        .map(|k| (k.vault_id.clone(), k.clone()))
                        .collect();
                    // Each folder to its source; this computer always has
                    // a tree, empty or not.
                    let mut by: BTreeMap<String, VolumeFolders> = BTreeMap::new();
                    by.entry(LOCAL.to_string()).or_default();
                    for (volume, folders) in scan.folders {
                        for (key, n) in folders {
                            by.entry(source_of(&key))
                                .or_default()
                                .entry(volume.clone())
                                .or_default()
                                .insert(key, n);
                        }
                    }
                    let as_of = now_ms();
                    let gone: Vec<(String, String)> = held
                        .trees
                        .keys()
                        .filter(|(kind, source)| kind == PHYSICAL && !by.contains_key(source))
                        .cloned()
                        .collect();
                    for key in gone {
                        held.trees.remove(&key);
                    }
                    for (source, on) in by {
                        let known = source
                            .strip_prefix(NODE)
                            .and_then(|vault| held.known.get(vault));
                        let name = known.map(|k| k.name.clone()).unwrap_or_default();
                        let (online, last_seen) = match known {
                            Some(k) => (k.online, k.last_seen),
                            None => (source == LOCAL, None),
                        };
                        let (nodes, counts) = physical_nodes(&source, &name, &on);
                        let key = (PHYSICAL.to_string(), source.clone());
                        let before = held.trees.get(&key).cloned();
                        let same = before.as_ref().is_some_and(|t| t.nodes == nodes);
                        let version = match &before {
                            Some(t) if same => t.version,
                            _ => {
                                held.version += 1;
                                held.version
                            }
                        };
                        let tree = TreeSnapshot {
                            kind: PHYSICAL.to_string(),
                            source,
                            state: State::Fresh,
                            online,
                            last_seen,
                            as_of,
                            mark: scan.mark,
                            version,
                            root: 0,
                            nodes,
                            counts,
                        };
                        let changed = before.is_none_or(|t| {
                            !same
                                || t.state != tree.state
                                || t.online != tree.online
                                || t.last_seen != tree.last_seen
                        });
                        if changed {
                            said.push(tree.clone());
                        }
                        held.trees.insert(key, Arc::new(tree));
                    }
                }
            }
        }
        // Said before the first build is told ended: whoever waited for
        // it hears its facts after it.
        for tree in &said {
            self.publish(tree);
        }
        self.first.notify_all();
    }

    /// The library changed: the trees shown are out of date until the
    /// next build (said by it).
    fn dirty(&self) {
        for tree in self.held().trees.values_mut() {
            if tree.state == State::Fresh {
                Arc::make_mut(tree).state = State::Refreshing;
            }
        }
    }

    /// A known node came online or went offline: its source's state
    /// only, no scan.
    fn peer(&self, node: &str, online: bool, since: Option<u64>) {
        let said = {
            let mut held = self.held();
            let Some(known) = held.known.values_mut().find(|k| k.id == node) else {
                return;
            };
            known.online = online;
            if online {
                known.last_seen = since.or(known.last_seen);
            }
            let (source, last_seen) = (format!("{NODE}{}", known.vault_id), known.last_seen);
            let mut said = Vec::new();
            for ((_, s), tree) in &mut held.trees {
                if *s == source && (tree.online != online || tree.last_seen != last_seen) {
                    let tree = Arc::make_mut(tree);
                    tree.online = online;
                    tree.last_seen = last_seen;
                    said.push(tree.clone());
                }
            }
            said
        };
        for tree in &said {
            self.publish(tree);
        }
    }
}

impl Trees {
    /// The service on `vault`, its facts heard and said on `bus`, built
    /// once a tree is first asked for and after each change
    /// ([`Timing::default`]).
    pub fn start<S: Store + 'static>(vault: Arc<Vault<S>>, bus: Arc<Bus>) -> Arc<Self>
    where
        Vault<S>: Send + Sync,
    {
        Self::start_with(bus, move || scan(&vault), Timing::default())
    }

    /// The service reading its scans with `scan` (a test's), its facts
    /// heard and said on `bus`, built once a tree is first asked for and
    /// after each change as
    /// `timing` says.
    pub fn start_with(
        bus: Arc<Bus>,
        scan: impl Fn() -> Result<Scan, String> + Send + Sync + 'static,
        timing: Timing,
    ) -> Arc<Self> {
        let heard = bus.subscribe_kinds(
            &[
                REBUILT_BY[0],
                REBUILT_BY[1],
                REBUILT_BY[2],
                REBUILT_BY[3],
                crate::nodes::PeerOnline::KIND,
                crate::nodes::PeerOffline::KIND,
            ],
            None,
        );
        let inner = Arc::new(Inner {
            held: Mutex::default(),
            asked: Condvar::new(),
            first: Condvar::new(),
            bus,
            scan: Box::new(scan),
        });
        let weak = Arc::downgrade(&inner);
        let started = std::thread::Builder::new()
            .name("helios-trees".into())
            .spawn(move || follow(&weak, &heard, timing));
        if let Err(e) = started {
            log::warn!(target: "helios::node", "trees: no thread: {e}");
        }
        Arc::new(Self { inner })
    }

    /// How many builds ran (each one scan).
    pub fn builds(&self) -> u64 {
        self.inner.held().builds
    }

    /// Asks for the first build, if none ran yet, and waits for it, at
    /// most `limit`: whether it ended.
    pub fn wait_built(&self, limit: Duration) -> bool {
        let mut held = self.inner.held();
        if !held.wanted {
            held.wanted = true;
            self.inner.asked.notify_all();
        }
        let (held, _) = self
            .inner
            .first
            .wait_timeout_while(held, limit, |h| !h.built)
            .unwrap_or_else(PoisonError::into_inner);
        held.built
    }

    /// `kind`'s sources, in their fixed order.
    ///
    /// # Errors
    /// An unknown kind.
    pub fn sources(&self, kind: &str) -> Result<Vec<SourceRow>, String> {
        known_kind(kind)?;
        self.wait_built(FIRST_BUILD);
        let held = self.inner.held();
        let mut rows: Vec<SourceRow> = held
            .trees
            .iter()
            .filter(|((k, _), _)| k == kind)
            .map(|((_, source), tree)| SourceRow {
                source: source.clone(),
                name: tree
                    .nodes
                    .first()
                    .map(|n| n.label.clone())
                    .unwrap_or_default(),
                state: tree.state,
                online: tree.online,
                last_seen: tree.last_seen,
                has_tree: true,
                order: 0,
            })
            .collect();
        if rows.is_empty() {
            rows.push(SourceRow {
                source: LOCAL.into(),
                name: String::new(),
                state: State::Pending,
                online: true,
                last_seen: None,
                has_tree: false,
                order: 0,
            });
        }
        rows.sort_by(|a, b| {
            (a.source != LOCAL, &a.name, &a.source).cmp(&(b.source != LOCAL, &b.name, &b.source))
        });
        for (i, row) in rows.iter_mut().enumerate() {
            row.order = u32::try_from(i).unwrap_or(u32::MAX);
        }
        Ok(rows)
    }

    /// `source`'s tree of `kind`, once built; `None` before the first
    /// build ends, and for a source with no tree.
    ///
    /// # Errors
    /// An unknown kind.
    pub fn get(&self, kind: &str, source: &str) -> Result<Option<Arc<TreeSnapshot>>, String> {
        known_kind(kind)?;
        self.wait_built(FIRST_BUILD);
        Ok(self
            .inner
            .held()
            .trees
            .get(&(kind.to_string(), source.to_string()))
            .cloned())
    }

    /// Runs command `id` ([`IDS`]).
    ///
    /// # Errors
    /// An unknown command or kind.
    pub fn run(&self, id: &str, params: &Value) -> Result<Value, String> {
        let kind = params["kind"].as_str().unwrap_or(PHYSICAL);
        match id {
            SOURCES => Ok(json!({ "kind": kind, "sources": self.sources(kind)? })),
            GET => {
                let source = params["source"].as_str().unwrap_or(LOCAL);
                Ok(match self.get(kind, source)? {
                    Some(tree) => serde_json::to_value(&*tree).map_err(|e| e.to_string())?,
                    None => json!({ "kind": kind, "source": source, "state": State::Pending }),
                })
            }
            _ => Err(format!("no command `{id}` on the trees")),
        }
    }
}

fn known_kind(kind: &str) -> Result<(), String> {
    if KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(format!("no tree of kind `{kind}`"))
    }
}

/// The service's thread: the first build, then the bus's facts followed
/// until the service is dropped.
fn follow(
    inner: &Weak<Inner>,
    heard: &std::sync::mpsc::Receiver<helios_core::Envelope>,
    timing: Timing,
) {
    use std::sync::mpsc::RecvTimeoutError;
    // No scan before a tree is asked for: a start never adds a query
    // to what the library reads first.
    loop {
        let Some(i) = inner.upgrade() else {
            return;
        };
        let held = i.held();
        let (held, _) = i
            .asked
            .wait_timeout_while(held, Duration::from_millis(500), |h| !h.wanted)
            .unwrap_or_else(PoisonError::into_inner);
        if held.wanted {
            break;
        }
    }
    // The changes heard meanwhile are in the first build's scan.
    while heard.try_recv().is_ok() {}
    match inner.upgrade() {
        Some(i) => i.build(),
        None => return,
    }
    // The first change not built yet, and the last one.
    let mut dirty: Option<(Instant, Instant)> = None;
    loop {
        let wait = dirty.map_or(Duration::from_millis(500), |(first, last)| {
            due(first, last, timing).saturating_duration_since(Instant::now())
        });
        match heard.recv_timeout(wait) {
            Ok(event) => {
                let Some(i) = inner.upgrade() else {
                    return;
                };
                let p = &event.payload;
                let node = p["node"].as_str().unwrap_or_default();
                if event.kind == crate::nodes::PeerOnline::KIND {
                    i.peer(node, true, p["since"].as_u64());
                } else if event.kind == crate::nodes::PeerOffline::KIND {
                    i.peer(node, false, None);
                } else {
                    let now = Instant::now();
                    if dirty.is_none() {
                        i.dirty();
                    }
                    dirty = Some((dirty.map_or(now, |(first, _)| first), now));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some((first, last)) = dirty
            && Instant::now() >= due(first, last, timing)
        {
            let Some(i) = inner.upgrade() else {
                return;
            };
            dirty = None;
            i.build();
        } else if inner.strong_count() == 0 {
            return;
        }
    }
}

/// When a change's build is due: quiet since the last, at the latest
/// `late` after the first.
fn due(first: Instant, last: Instant, timing: Timing) -> Instant {
    (last + timing.quiet).min(first + timing.late)
}

#[cfg(test)]
mod tests;
