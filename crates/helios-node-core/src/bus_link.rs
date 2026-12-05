//! The bus channel between nodes (`docs/design/federated-bus.md`, slices
//! F0 and F1): a linked node's **crossable** facts, carried by bus-bridge
//! over the node link's [`Channel::Bus`] stream, whatever driver opened it
//! (`local`, `ssh`, `tls`).
//!
//! - **What crosses.** Only the points marked crossable
//!   ([`helios_core::FactDecl::crossable`], [`helios_core::CROSSABLE`]);
//!   a point relayable between the processes of one machine but not
//!   crossable stays on this node. The link serves the bus through
//!   [`CrossableBus`], a view of it whose relay sends and takes in the
//!   crossable entries only, and answers only the asks of the closed
//!   list of requests this node granted the asking node
//!   (`crate::cross_requests`, slice F3; [`Mesh::ask`] asks them). Facts
//!   taken in are read-only: they are journaled and heard here with the
//!   linked node's origin, never sent on again.
//! - **Private facts.** A point marked crossable with private data
//!   ([`helios_core::FactDecl::crossable_private`], [`helios_core::PRIVATE`])
//!   is sent only to a linked node this node granted private data
//!   (`nodes.grant.set {id, private: true}`, kept on the known node's
//!   record), or to every linked node when the person turned on
//!   [`PRIVATE_WITHOUT_GRANT`] (off by default). Both are read again
//!   whenever a private fact is about to cross, so a grant withdrawn
//!   stops the next one; a fact withheld is not queued for later.
//!   A public point may still carry a private field (a job's current
//!   item, a file name): [`REDACTED`] names them, and they are left out
//!   of the fact sent to a node that would not get private facts, the
//!   rest of it crossing.
//! - **Who is on the other end.** bus-bridge checks its peer by the Unix
//!   user id, which means nothing between machines. Here the node is
//!   checked by the link before bus-bridge sees the stream, in a
//!   handshake of two JSON lines each way:
//!   1. the dialing node presents the serving node's pairing token
//!      (`{"token"}`); the serving node answers its vault id
//!      (`{"vault_id"}`), which the dialing node compares with the one it
//!      paired with (over TLS, the certificate is pinned already);
//!   2. the dialing node says who it is (`{"from", "from_token"}`: its
//!      vault id and its own pairing token); the serving node accepts
//!      only a node it knows with that vault id and that token as its
//!      secret (`{"accepted": true}`), so both nodes must have paired
//!      with each other.
//!
//!   Either side refuses with `{"refused": code, "message"}` and closes:
//!   `unpaired` (the wrong token), `unknown` (a node not paired here),
//!   `vault` (another vault than the one paired with), `linked` (the two
//!   nodes are linked the other way already: see "One link per pair").
//! - **Origin.** A fact taken in carries the origin `node:<vault id>`
//!   ([`origin`]), the vault id coming from this node's own record of
//!   the peer (its known node, checked by the handshake), never from
//!   what the peer writes: bus-bridge sets the link's configured origin
//!   on every entry taken in.
//!
//! - **One link per pair, opened by the node.** A node serving its bus
//!   channel also dials every node it knows ([`Links`]), so two nodes
//!   paired both ways would link twice. Of the two links, the one dialed
//!   by the smaller vault id is kept ([`Mesh`]): the other side refuses
//!   the second (`linked`) or drops its own, and dials again only once
//!   the kept link is gone. Two nodes dialing each other at once (one
//!   started again) can each answer the other before their own link is
//!   up: both are looked at again while they last, and the same one is
//!   dropped on each side ([`Mesh`]). A node that can be reached one way only (a
//!   PC behind a router) is still linked, by the node that reaches it.
//! - **Gentle.** A peer that cannot be reached is dialed again after a
//!   growing wait ([`Backoff`]: 1 s, doubling, at most a minute), and the
//!   known nodes are read again on a slow period, never in a busy loop.
//!   On the sending side, progress facts about one job are merged (the
//!   latest of a batch is sent) and capped per link and per second
//!   ([`Thinning`]); what is held back is counted, never queued.
//! - **Closed at shutdown.** [`Links::close`] (the node's stop, before its
//!   vault closes) ends the dialing, drops every link both ways and
//!   refuses new ones.
//!
//! bus-bridge is used as published, with its peer policy `any` on these
//! streams only: the check it would make (a user id) is replaced by the
//! handshake above, done before the stream is handed to it. A stream of
//! the node link has one reader and writer at a time (a TLS stream
//! cannot be split), so a pump thread moves its bytes to and from
//! in-memory pipes that bus-bridge reads and writes ([`TICK`]).

use std::any::{Any, TypeId};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bus_bridge::bus_contract::{
    Altered, AnyInput, AnyListener, AnyLocalListener, AnyValue, Bus, CloneFn, Collected,
    FailureSink, FreshFn, ListenOpts, ListenerInfo, PendingRun, PendingWaker, PointInfo, PointKey,
    PointSpec, Provided, Refused,
};
use bus_bridge::bus_contract_crossing::{
    Answer, Authority, BusCrossing as _, Cursor, IngestError, Origin, Relay, RelayedAnswer,
    RelayedAsk, RelayedEntry, Resumed,
};
use bus_bridge::transport::{Accept, Dial, Stream};
use bus_bridge::{Config, Endpoint, LinkStats, PeerPolicy};
use helios_inspect::reach::Reach;
use helios_vault::{Store, Vault};
use serde_json::{Value, json};

use crate::cross_requests::{Answerers, Code, Refusal};
use crate::link::{self, CONTROL_TIMEOUT, Channel, Duplex, LinkState, Peer};

/// How long the pump's read of a link stream waits before it looks for
/// bytes to write: the most a fact waits on an idle link.
pub const TICK: Duration = Duration::from_millis(10);

/// How long the handshake may take, each way.
const HANDSHAKE: Duration = CONTROL_TIMEOUT;

/// The longest handshake line taken.
const MAX_LINE: usize = 4096;

/// The socket of the bus channel beside the command socket `command`
/// (`<command socket>.bus`), for the `local` and `ssh` drivers.
pub fn socket_of(command: &Path) -> PathBuf {
    let mut path = command.as_os_str().to_owned();
    path.push(".bus");
    PathBuf::from(path)
}

/// The origin of the facts taken in from the node of vault `vault_id`.
pub fn origin(vault_id: &str) -> Origin {
    Origin::process(format!("node:{vault_id}"))
}

// ---------------------------------------------------------------------
// Private data between nodes.

/// The setting that lets this node's private crossable facts reach every
/// linked node, granted or not (off by default).
pub const PRIVATE_WITHOUT_GRANT: &str = "nodes.private_without_grant";

/// Whether this node's private crossable facts may go to `node`, read
/// now: a call before each private fact that crosses.
pub type PrivateGate = Arc<dyn Fn() -> bool + Send + Sync>;

/// Whether the person turned on [`PRIVATE_WITHOUT_GRANT`] in their
/// settings layer, kept in `vault`.
pub fn private_without_grant<S: Store>(vault: &Vault<S>) -> bool {
    let Ok(Some(text)) = vault.config_layer(crate::settings::USER) else {
        return false;
    };
    let mut config = helios_config::Config::new(crate::settings::schema());
    let _ = config.load_str_lenient(helios_config::Layer::User, &text);
    config.toggle(PRIVATE_WITHOUT_GRANT)
}

/// Whether this node sends its private crossable facts to the known node
/// `node`: granted on its record ([`crate::nodes::grants_private`]), or
/// [`PRIVATE_WITHOUT_GRANT`] on. A node not known gets none.
pub fn sends_private<S: Store>(vault: &Vault<S>, node: &str) -> bool {
    match vault.known_node(node) {
        Ok(Some(doc)) => crate::nodes::grants_private(&doc) || private_without_grant(vault),
        _ => false,
    }
}

/// The [`PrivateGate`] of the link to the known node `node`.
pub fn private_gate<S: Store + Send + 'static>(vault: Arc<Vault<S>>, node: String) -> PrivateGate {
    Arc::new(move || sends_private(&vault, &node))
}

/// The private fields of public crossable points, by kind: left out of
/// the facts sent to a linked node not granted private data. A job's
/// title and counts cross; the file it is on does not.
pub const REDACTED: &[(&str, &[&str])] = helios_core::jobs::PRIVATE_FIELDS;

/// `text` (a fact's JSON) without the fields `fields`, when it holds any
/// of them; `None` when there was nothing to take out.
fn redacted(text: &str, fields: &[&str]) -> Option<String> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object_mut()?;
    let before = object.len();
    for field in fields {
        object.remove(*field);
    }
    (object.len() != before).then(|| value.to_string())
}

// ---------------------------------------------------------------------
// The crossable view of a bus.

// ---------------------------------------------------------------------
// What a node says it speaks (`nodes.hello`).

/// The crossable points of this process's node bus, as `nodes.hello`
/// lists them ([`advertise`]).
static ADVERTISED: Mutex<Vec<Value>> = Mutex::new(Vec::new());

/// The crossable points of `bus`, each `{point, version, private}`,
/// sorted by point: what the other side of a link can expect to hear.
pub fn crossable_points_of(bus: &dyn Bus) -> Vec<Value> {
    let mut points: Vec<Value> = bus
        .points()
        .into_iter()
        .filter(|p| p.declared && helios_core::is_crossable(&p.facets))
        .map(|p| {
            json!({
                "point": p.id,
                "version": p.version,
                "private": helios_core::is_private(&p.facets),
            })
        })
        .collect();
    points.sort_by(|a, b| a["point"].as_str().cmp(&b["point"].as_str()));
    points
}

/// Records `bus`'s crossable points as the ones this node answers in
/// `nodes.hello` ([`crossable_points`]); done by [`service`].
pub fn advertise(bus: &dyn Bus) {
    *ADVERTISED.lock().unwrap_or_else(PoisonError::into_inner) = crossable_points_of(bus);
}

/// The crossable points this node answers in `nodes.hello`: none until
/// its bus channel is served ([`advertise`]).
pub fn crossable_points() -> Value {
    Value::Array(
        ADVERTISED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    )
}

// ---------------------------------------------------------------------
// Thinning what a link sends.

/// The facts merged on a link's sending side: of each kind, the field
/// whose value names what the fact is about (a job's `id`). In one batch
/// read from the journal, only the latest of each is sent.
pub const MERGED_KINDS: &[(&str, &str)] = &[(helios_core::jobs::PROGRESS, "id")];

/// The most facts of a merged kind ([`MERGED_KINDS`]) one link sends in a
/// second; past it they are dropped (and counted), never queued. The
/// other facts are rare (a decision, an export) and always go, counted
/// against it all the same.
pub const FACTS_PER_SECOND: usize = 100;

/// What a link's sending side held back so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Thinned {
    /// Facts merged into a later one about the same thing.
    pub merged: u64,
    /// Facts dropped over [`FACTS_PER_SECOND`].
    pub dropped: u64,
}

/// The sending side's merge and cap, one per link.
#[derive(Debug)]
pub struct Thinning {
    kinds: HashMap<String, String>,
    cap: usize,
    window: Mutex<(Instant, usize)>,
    merged: std::sync::atomic::AtomicU64,
    dropped: std::sync::atomic::AtomicU64,
}

impl Default for Thinning {
    fn default() -> Self {
        Self::new(MERGED_KINDS, FACTS_PER_SECOND)
    }
}

impl Thinning {
    /// Merging the kinds `kinds` (kind, field), at most `cap` facts of
    /// them a second.
    pub fn new(kinds: &[(&str, &str)], cap: usize) -> Self {
        Self {
            kinds: kinds
                .iter()
                .map(|(k, f)| ((*k).to_string(), (*f).to_string()))
                .collect(),
            cap,
            window: Mutex::new((Instant::now(), 0)),
            merged: std::sync::atomic::AtomicU64::new(0),
            dropped: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// What it held back so far.
    pub fn thinned(&self) -> Thinned {
        Thinned {
            merged: self.merged.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }

    /// What a merged entry is about: its kind and the value of its field.
    fn key_of(&self, entry: &RelayedEntry) -> Option<(String, String)> {
        let field = self.kinds.get(&entry.kind)?;
        let value: Value = serde_json::from_str(&entry.text).ok()?;
        let about = value.get(field.as_str())?;
        Some((entry.kind.clone(), about.to_string()))
    }

    /// Thins a batch about to be sent, at `now`: of the merged kinds,
    /// only the latest entry about each thing stays, and those over the
    /// cap of the current second are dropped. The order of what stays is
    /// kept.
    pub fn thin(&self, entries: &mut Vec<RelayedEntry>, now: Instant) {
        if entries.is_empty() {
            return;
        }
        let keys: Vec<Option<(String, String)>> = entries.iter().map(|e| self.key_of(e)).collect();
        let mut latest: HashMap<&(String, String), usize> = HashMap::new();
        for (i, key) in keys.iter().enumerate() {
            if let Some(key) = key {
                latest.insert(key, i);
            }
        }
        let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if now.duration_since(window.0) >= Duration::from_secs(1) {
            *window = (now, 0);
        }
        let (mut merged, mut dropped) = (0u64, 0u64);
        let mut i = 0;
        entries.retain(|_| {
            let at = i;
            i += 1;
            match &keys[at] {
                Some(key) if latest.get(key) != Some(&at) => {
                    merged += 1;
                    false
                }
                Some(_) if window.1 >= self.cap => {
                    dropped += 1;
                    false
                }
                // A fact without a key is kept and counted, never merged or dropped.
                None | Some(_) => {
                    window.1 += 1;
                    true
                }
            }
        });
        self.merged.fetch_add(merged, Ordering::Relaxed);
        self.dropped.fetch_add(dropped, Ordering::Relaxed);
    }
}

/// The points a link does not cross because the two nodes declare them
/// at another major version (`crate::compat`), each with its plain
/// reason and how many of its entries were refused. Set when the link's
/// handshake is done, read for every entry: an entry on such a point is
/// neither sent nor taken in, and never dropped unsaid (logged at its
/// point's first refusal, counted in [`Mesh::status`]).
#[derive(Debug, Default)]
pub struct Refusing {
    points: Mutex<Vec<RefusedPoint>>,
}

/// A point a link refuses ([`Refusing`]).
#[derive(Clone, Debug)]
struct RefusedPoint {
    clash: crate::compat::PointClash,
    count: u64,
}

impl Refusing {
    /// The points not crossed from now on: those of `found` (none when
    /// compatible). `peer` names the other node in the log.
    pub fn set(&self, peer: &str, found: &crate::compat::Compat) {
        let mut points = self.points.lock().unwrap_or_else(PoisonError::into_inner);
        *points = found
            .clashes()
            .iter()
            .map(|clash| RefusedPoint {
                clash: clash.clone(),
                count: 0,
            })
            .collect();
        for p in points.iter() {
            log::warn!(target: "helios::node", "bus link with {peer}: {}: its entries are not crossed", p.clash.reason());
        }
    }

    /// Why an entry of `kind` is not crossed, counted; None when it may
    /// cross.
    pub fn refuses(&self, kind: &str) -> Option<String> {
        let mut points = self.points.lock().unwrap_or_else(PoisonError::into_inner);
        let p = points.iter_mut().find(|p| p.clash.point == kind)?;
        p.count += 1;
        if p.count == 1 {
            log::warn!(target: "helios::node", "bus link: an entry refused: {}", p.clash.reason());
        }
        Some(p.clash.reason())
    }

    /// The points refused, each `{point, here, there, reason, refused}`
    /// (`refused`: how many entries).
    pub fn status(&self) -> Vec<Value> {
        self.points
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|p| {
                json!({
                    "point": p.clash.point,
                    "here": p.clash.here,
                    "there": p.clash.there,
                    "reason": p.clash.reason(),
                    "refused": p.count,
                })
            })
            .collect()
    }
}

/// How a declared point crosses: not at all, or crossable, private or
/// not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossing {
    Stays,
    Crosses { private: bool },
}

/// A bus seen by a link between nodes: every call goes to the bus it
/// wraps, except its relay, which sends and takes in the crossable
/// entries only ([`helios_core::is_crossable`]), sends the private ones
/// only through its [`PrivateGate`], and answers only the requests of
/// the closed list granted to the asker ([`CrossableBus::with_requests`]).
pub struct CrossableBus {
    inner: Arc<dyn Bus>,
    /// How each declared point crosses, by id; read again from the bus
    /// when an unknown id comes.
    kinds: Mutex<HashMap<String, Crossing>>,
    /// Whether private crossable facts may be sent; `None`: never.
    private: Option<PrivateGate>,
    /// The merge and cap of what it sends.
    thinning: Arc<Thinning>,
    /// The requests of the closed list it answers, and what the asking
    /// node is granted (read on this node, by the asker's vault id);
    /// `None`: it answers none.
    requests: Option<(Answerers, GrantedFn)>,
    /// The points the other node declares at another major: not crossed.
    refusing: Arc<Refusing>,
}

/// The requests this node grants the node of a vault id, read now.
pub type GrantedFn = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// The [`GrantedFn`] of `vault`: its known nodes' records.
pub fn granted_fn<S: Store + Send + 'static>(vault: Arc<Vault<S>>) -> GrantedFn {
    Arc::new(move |vault_id| crate::cross_requests::granted_to(&vault, vault_id))
}

impl CrossableBus {
    /// The crossable view of `bus` (which must offer the crossing
    /// contract's relay to be served). It sends no private fact; see
    /// [`CrossableBus::with_private`].
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            inner: bus,
            kinds: Mutex::new(HashMap::new()),
            private: None,
            thinning: Arc::new(Thinning::default()),
            requests: None,
            refusing: Arc::default(),
        }
    }

    /// The same view, not crossing the points `refusing` names (set once
    /// the link's handshake compared the two nodes, `crate::compat`).
    #[must_use]
    pub fn with_refusing(mut self, refusing: Arc<Refusing>) -> Self {
        self.refusing = refusing;
        self
    }

    /// The points it does not cross.
    pub fn refusing(&self) -> &Arc<Refusing> {
        &self.refusing
    }

    /// The same view, answering the requests of the closed list that
    /// `answerers` runs, to a node `granted` says was granted them
    /// (`crate::cross_requests`).
    #[must_use]
    pub fn with_requests(mut self, answerers: Answerers, granted: GrantedFn) -> Self {
        self.requests = Some((answerers, granted));
        self
    }

    /// The same view, thinning what it sends with `thinning`.
    #[must_use]
    pub fn with_thinning(mut self, thinning: Arc<Thinning>) -> Self {
        self.thinning = thinning;
        self
    }

    /// The merge and cap of what it sends.
    pub fn thinning(&self) -> &Arc<Thinning> {
        &self.thinning
    }

    /// The same view, sending its private crossable facts whenever `gate`
    /// says so at the time.
    #[must_use]
    pub fn with_private(mut self, gate: PrivateGate) -> Self {
        self.private = Some(gate);
        self
    }

    fn crossing(&self, kind: &str) -> Crossing {
        let mut kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&crossing) = kinds.get(kind) {
            return crossing;
        }
        *kinds = self
            .inner
            .points()
            .into_iter()
            .filter(|p| p.declared)
            .map(|p| {
                let crossing = if helios_core::is_crossable(&p.facets) {
                    Crossing::Crosses {
                        private: helios_core::is_private(&p.facets),
                    }
                } else {
                    Crossing::Stays
                };
                (p.id.to_string(), crossing)
            })
            .collect();
        kinds.get(kind).copied().unwrap_or(Crossing::Stays)
    }

    /// Whether the point `kind` crosses between nodes.
    pub fn crosses(&self, kind: &str) -> bool {
        matches!(self.crossing(kind), Crossing::Crosses { .. })
    }

    /// Whether the point `kind` crosses with private data
    /// ([`helios_core::FactDecl::crossable_private`]).
    pub fn is_private(&self, kind: &str) -> bool {
        self.crossing(kind) == Crossing::Crosses { private: true }
    }

    fn relay_of(&self) -> Option<&dyn Relay> {
        self.inner.relay()
    }
}

impl std::fmt::Debug for CrossableBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CrossableBus").finish_non_exhaustive()
    }
}

fn as_relay(bus: &dyn Any) -> Option<&(dyn Relay + 'static)> {
    bus.downcast_ref::<CrossableBus>()
        .map(|b| b as &(dyn Relay + 'static))
}

static AS_RELAY: bus_bridge::bus_contract::Cast<dyn Relay> = as_relay;

impl Relay for CrossableBus {
    fn cursor(&self) -> Cursor {
        self.relay_of().map_or(Cursor::START, Relay::cursor)
    }

    fn resume(&self, from: Cursor, limit: usize) -> Resumed {
        let Some(relay) = self.relay_of() else {
            return Resumed::new(Vec::new(), from);
        };
        let mut resumed = relay.resume(from, limit);
        // The gate is read once per batch, and only when a private fact is
        // in it: nothing more to do on an idle link.
        let mut private_ok = None;
        let mut private =
            || *private_ok.get_or_insert_with(|| self.private.as_ref().is_some_and(|gate| gate()));
        resumed
            .entries
            .retain_mut(|e| match self.crossing(&e.kind) {
                Crossing::Stays => false,
                // The other node means another payload by it: not sent,
                // said and counted ([`Refusing`]).
                _ if self.refusing.refuses(&e.kind).is_some() => false,
                Crossing::Crosses { private: false } => {
                    if let Some((_, fields)) = REDACTED.iter().find(|(k, _)| *k == e.kind)
                        && !private()
                        && let Some(text) = redacted(&e.text, fields)
                    {
                        e.text = text;
                    }
                    true
                }
                Crossing::Crosses { private: true } => private(),
            });
        self.thinning.thin(&mut resumed.entries, Instant::now());
        resumed
    }

    fn ingest(&self, origin: &Origin, entry: RelayedEntry) -> Result<u64, IngestError> {
        if !self.crosses(&entry.kind) {
            return Err(IngestError::NotRelayable { kind: entry.kind });
        }
        if let Some(reason) = self.refusing.refuses(&entry.kind) {
            return Err(IngestError::Refused {
                kind: entry.kind,
                reason,
            });
        }
        match self.relay_of() {
            Some(relay) => relay.ingest(origin, entry),
            None => Err(IngestError::NotRelayable { kind: entry.kind }),
        }
    }

    /// A linked node's request: answered only for one of the closed list
    /// this node granted the asker, the asker being the link's origin
    /// (`node:<vault id>`, from this node's own record of the peer),
    /// never something the ask says.
    fn answer(&self, origin: &Origin, ask: RelayedAsk) -> RelayedAnswer {
        let vault_id = origin
            .process
            .strip_prefix("node:")
            .filter(|_| origin.agent.is_none())
            .unwrap_or_default();
        let answered = match &self.requests {
            Some((answerers, granted)) => {
                answerers.answer(&granted(vault_id), &ask.kind, &ask.input)
            }
            None => Answerers::default().answer(&[], &ask.kind, &ask.input),
        };
        let answer = match answered {
            Ok(value) => Answer::Done {
                value: value.to_string(),
            },
            Err(refusal) => Answer::refused(refusal.reason()),
        };
        RelayedAnswer::to(&ask, answer)
    }

    fn add_authority(&self, authority: Authority) {
        if let Some(relay) = self.relay_of() {
            relay.add_authority(authority);
        }
    }
}

impl Bus for CrossableBus {
    fn declare_point(&self, point: PointKey, spec: PointSpec) -> Result<(), Refused> {
        self.inner.declare_point(point, spec)
    }

    fn listen_any(
        &self,
        point: PointKey,
        id: String,
        opts: ListenOpts,
        run: AnyListener,
    ) -> Result<(), Refused> {
        self.inner.listen_any(point, id, opts, run)
    }

    fn listen_local_any(
        &self,
        point: PointKey,
        id: String,
        opts: ListenOpts,
        run: AnyLocalListener,
    ) -> Result<(), Refused> {
        self.inner.listen_local_any(point, id, opts, run)
    }

    fn run_pending(&self) -> Vec<PendingRun> {
        self.inner.run_pending()
    }

    fn add_pending_waker(&self, wake: PendingWaker) {
        self.inner.add_pending_waker(wake);
    }

    fn unlisten(&self, point: &str, id: &str) -> bool {
        self.inner.unlisten(point, id)
    }

    fn forget(&self, owner: &str) -> usize {
        self.inner.forget(owner)
    }

    fn alter_any(
        &self,
        point: PointKey,
        input: AnyInput,
        value: AnyValue,
        clone: CloneFn,
    ) -> Altered<AnyValue> {
        self.inner.alter_any(point, input, value, clone)
    }

    fn collect_any(&self, point: PointKey, input: AnyInput, fresh: FreshFn) -> Collected<AnyValue> {
        self.inner.collect_any(point, input, fresh)
    }

    fn add_failure_sink(&self, sink: FailureSink) {
        self.inner.add_failure_sink(sink);
    }

    fn points(&self) -> Vec<PointInfo> {
        self.inner.points()
    }

    fn listeners(&self, point: &str) -> Option<Vec<ListenerInfo>> {
        self.inner.listeners(point)
    }

    fn capability(&self, contract: TypeId) -> Option<Provided<'_>> {
        if contract == TypeId::of::<dyn Relay>() {
            return self
                .relay_of()
                .is_some()
                .then(|| Provided::new::<dyn Relay>(self, &AS_RELAY));
        }
        self.inner.capability(contract)
    }
}

// ---------------------------------------------------------------------
// A link stream as bus-bridge's `Stream`.

/// One way of a piped connection: bytes, and whether it is closed.
#[derive(Default)]
struct Pipe {
    state: Mutex<(VecDeque<u8>, bool)>,
    changed: Condvar,
}

impl Pipe {
    fn lock(&self) -> std::sync::MutexGuard<'_, (VecDeque<u8>, bool)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        self.lock().1 = true;
        self.changed.notify_all();
    }

    fn closed(&self) -> bool {
        self.lock().1
    }

    fn push(&self, bytes: &[u8]) {
        self.lock().0.extend(bytes);
        self.changed.notify_all();
    }

    fn take(&self) -> Vec<u8> {
        self.lock().0.drain(..).collect()
    }
}

/// bus-bridge's end of a link stream, whose bytes a pump thread moves
/// ([`pipe`]).
struct Piped {
    incoming: Arc<Pipe>,
    outgoing: Arc<Pipe>,
}

impl Read for Piped {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut state = self.incoming.lock();
        loop {
            if !state.0.is_empty() {
                let n = buf.len().min(state.0.len());
                for (slot, byte) in buf.iter_mut().zip(state.0.drain(..n)) {
                    *slot = byte;
                }
                return Ok(n);
            }
            if state.1 {
                return Ok(0);
            }
            state = self
                .incoming
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Write for Piped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.outgoing.closed() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.outgoing.push(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Piped {
    fn try_clone_stream(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(Piped {
            incoming: self.incoming.clone(),
            outgoing: self.outgoing.clone(),
        }))
    }

    fn shutdown(&self) {
        self.incoming.close();
        self.outgoing.close();
    }
}

fn timed_out(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

/// Hands `stream` (its reads timing out after [`TICK`]) to a pump thread,
/// and gives bus-bridge's end of it.
fn pipe(mut stream: Box<dyn Duplex>) -> io::Result<Piped> {
    let (incoming, outgoing) = (Arc::new(Pipe::default()), Arc::new(Pipe::default()));
    let (inp, out) = (incoming.clone(), outgoing.clone());
    std::thread::Builder::new()
        .name("helios-bus-link".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            while !inp.closed() && !out.closed() {
                let bytes = out.take();
                if !bytes.is_empty()
                    && stream
                        .write_all(&bytes)
                        .and_then(|()| stream.flush())
                        .is_err()
                {
                    break;
                }
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => inp.push(&buf[..n]),
                    Err(e) if timed_out(&e) => {}
                    Err(_) => break,
                }
            }
            inp.close();
            out.close();
        })?;
    Ok(Piped { incoming, outgoing })
}

// ---------------------------------------------------------------------
// The handshake.

/// Writes one JSON line.
fn write_line(stream: &mut dyn Duplex, value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

/// Reads one JSON line, a byte at a time so nothing past it is taken,
/// waiting through the stream's short read timeouts until `deadline`.
fn read_line(stream: &mut dyn Duplex, deadline: Instant) -> io::Result<Value> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the link closed during its handshake",
                ));
            }
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) if line.len() < MAX_LINE => line.push(byte[0]),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a handshake line is too long",
                ));
            }
            Err(e) if timed_out(&e) && Instant::now() < deadline => {}
            Err(e) => return Err(e),
        }
    }
    serde_json::from_slice(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// A refusal line, sent before closing.
fn refusal(code: &str, message: &str) -> Value {
    json!({ "refused": code, "message": message })
}

/// Why a handshake failed: the refusal's code (`unpaired`, `unknown`,
/// `vault`, `link`) and message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandshakeError {
    pub code: String,
    pub message: String,
}

impl HandshakeError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }

    fn link(e: impl std::fmt::Display) -> Self {
        Self::new("link", e.to_string())
    }

    fn of(answer: &Value) -> Option<Self> {
        let code = answer["refused"].as_str()?;
        Some(Self::new(
            code,
            answer["message"].as_str().unwrap_or_default(),
        ))
    }
}

impl std::fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// What one side of the handshake says it speaks, with its vault id:
/// its Helios version and crossable points (`own_points`), which the
/// other side compares with its own (`crate::compat`). A node older than
/// the check reads past them.
fn speaks(vault_id: &Value, own_points: &[Value]) -> Value {
    json!({
        "vault_id": vault_id,
        "version": crate::compat::OWN_VERSION,
        "crossable": own_points,
    })
}

/// What the serving side's handshake found: the id here and the vault id
/// of the known node that dialed, what `admit` gave for it, and what the
/// dialing node said it speaks.
type Accepted<T> = (String, String, T, Value);

/// The serving side's handshake on `stream`: the id here and the vault id
/// of the known node that dialed, with what `admit` gave for it, or the
/// refusal sent. `admit` refuses a node already linked the other way
/// (`linked`, [`Mesh::admit`]). Each side says what it speaks
/// (`own_points` here, [`speaks`]).
fn accept_handshake<S: Store, T>(
    vault: &Vault<S>,
    stream: &mut dyn Duplex,
    caller: crate::members::Caller<'_>,
    own_points: &[Value],
    admit: impl FnOnce(&str) -> Option<T>,
) -> Result<Accepted<T>, HandshakeError> {
    let deadline = Instant::now() + HANDSHAKE;
    let identity = crate::nodes::identity(vault).map_err(|e| HandshakeError::new("vault", e))?;
    let refuse = |stream: &mut dyn Duplex, code: &str, message: &str| {
        let _ = write_line(stream, &refusal(code, message));
        Err(HandshakeError::new(code, message))
    };
    let hello = read_line(stream, deadline).map_err(HandshakeError::link)?;
    let token = hello["token"].as_str().unwrap_or_default();
    // A member of the library presenting the certificate the membership
    // pins for it needs no token: a member learned through the library
    // has none.
    let member = match caller {
        crate::members::Caller::Tls(Some(presented)) => {
            crate::members::by_fingerprint(vault, presented)
        }
        _ => None,
    };
    if member.is_none()
        && !crate::nodes::same(identity["pairing"].as_str().unwrap_or_default(), token)
    {
        return refuse(
            stream,
            "unpaired",
            "this node is not paired with the token presented",
        );
    }
    write_line(stream, &speaks(&identity["vault_id"], own_points)).map_err(HandshakeError::link)?;
    let who = read_line(stream, deadline).map_err(HandshakeError::link)?;
    let from = who["from"].as_str().unwrap_or_default();
    let from_token = who["from_token"].as_str().unwrap_or_default();
    if let Err(e) = crate::members::bind(vault, caller, from) {
        return refuse(stream, "identity", &e);
    }
    let known = vault
        .known_nodes()
        .map_err(|e| HandshakeError::new("vault", e))?
        .into_iter()
        .find(|(_, doc)| !from.is_empty() && doc["vault_id"] == from);
    let paired = match &known {
        // Its certificate, bound to `from` above, is its credential.
        Some(_) if member.as_deref() == Some(from) => true,
        Some((id, _)) => vault
            .node_secret(id)
            .map_err(|e| HandshakeError::new("vault", e))?
            .is_some_and(|secret| crate::nodes::same(&secret, from_token)),
        None => false,
    };
    let Some((id, _)) = known.filter(|_| paired) else {
        return refuse(
            stream,
            "unknown",
            "this node has not paired with the node dialing: pair both ways",
        );
    };
    let Some(admitted) = admit(from) else {
        return refuse(
            stream,
            "linked",
            "this node is linked with the node dialing already, the other way",
        );
    };
    write_line(stream, &json!({ "accepted": true })).map_err(HandshakeError::link)?;
    let from = from.to_string();
    Ok((id, from, admitted, who))
}

/// What the dialing side needs to open the bus channel to a known node,
/// read from the vault once.
#[derive(Clone, Debug)]
struct Target {
    /// The known node's id here.
    id: String,
    /// None for a member that listens nowhere
    /// (`crate::nodes::listens_nowhere`).
    reach: Option<Reach>,
    pin: Option<String>,
    /// Its pairing token; empty for a member learned through the
    /// library, which takes this node's certificate instead.
    token: String,
    /// The vault id it paired with.
    vault_id: String,
    /// This node's vault id and pairing token.
    own_vault_id: String,
    own_token: String,
    /// This node's certificate, presented over TLS (`crate::members`).
    client: Option<crate::tls::NodeCertificate>,
    /// The listening nodes it is reached through when its own reach
    /// does not answer, or it has none (`crate::broker`).
    via: crate::broker::BusRoutes,
}

impl Target {
    fn of<S: Store>(vault: &Vault<S>, node: &str) -> Result<Self, HandshakeError> {
        let refuse = |e: String| HandshakeError::new("unknown", e);
        let doc = vault
            .known_node(node)
            .map_err(refuse)?
            .ok_or_else(|| refuse(format!("no known node `{node}`")))?;
        let reach = if crate::nodes::listens_nowhere(&doc) {
            None
        } else {
            Some(Reach::parse(doc["reach"].as_str().unwrap_or_default()).map_err(refuse)?)
        };
        let pin = doc["fingerprint"].as_str().map(str::to_string);
        if !matches!(reach, Some(Reach::Local(_) | Reach::Ssh { .. })) && pin.is_none() {
            return Err(refuse(format!(
                "`{node}` was paired with no certificate fingerprint: add it again"
            )));
        }
        let learned = crate::nodes::is_learned_member(&doc) && pin.is_some();
        let token = match vault.node_secret(node).map_err(refuse)? {
            Some(token) => token,
            None if learned => String::new(),
            None => return Err(refuse(format!("node `{node}` was never paired"))),
        };
        let own = crate::nodes::identity(vault).map_err(|e| HandshakeError::new("vault", e))?;
        let client = if matches!(reach, Some(Reach::Tls { .. })) {
            Some(crate::tls::certificate(vault).map_err(|e| HandshakeError::new("vault", e))?)
        } else {
            None
        };
        let via =
            crate::broker::bus_routes(vault, node).map_err(|e| HandshakeError::new("vault", e))?;
        Ok(Self {
            id: node.to_string(),
            via,
            reach,
            pin,
            token,
            vault_id: doc["vault_id"].as_str().unwrap_or_default().to_string(),
            own_vault_id: own["vault_id"].as_str().unwrap_or_default().to_string(),
            // A learned member is not paired: it has no token of ours
            // to check either, only the certificate.
            own_token: if learned {
                String::new()
            } else {
                own["pairing"].as_str().unwrap_or_default().to_string()
            },
            client,
        })
    }

    /// Opens the bus channel and runs the dialing side's handshake,
    /// saying it speaks `own_points` ([`speaks`]): the stream, and what
    /// the serving node said it speaks.
    fn open(&self, own_points: &[Value]) -> Result<(Box<dyn Duplex>, Value), HandshakeError> {
        let direct = match &self.reach {
            Some(reach) => {
                let peer = Peer {
                    id: &self.id,
                    reach,
                    pin: self.pin.as_deref(),
                    client: self.client.as_ref(),
                };
                link::registry()
                    .driver(reach)
                    .and_then(|driver| driver.open(&peer, Channel::Bus))
                    .map(|opened| opened.stream)
                    .map_err(|e| {
                        HandshakeError::new(
                            if e.state == LinkState::Refused {
                                "refused"
                            } else {
                                "offline"
                            },
                            e.reason,
                        )
                    })
            }
            None => Err(HandshakeError::new("offline", crate::nodes::NO_ADDRESS)),
        };
        // Not reached by its own reach: through a listening node.
        let mut stream = match (direct, self.pin.as_deref()) {
            (Ok(stream), _) => stream,
            (Err(e), Some(pin)) if e.code == "offline" => self
                .via
                .open(pin)
                .map_err(|via| HandshakeError::new("offline", format!("{}; {via}", e.message)))?,
            (Err(e), _) => return Err(e),
        };
        let deadline = Instant::now() + HANDSHAKE;
        write_line(&mut *stream, &json!({ "token": self.token })).map_err(HandshakeError::link)?;
        let said = read_line(&mut *stream, deadline).map_err(HandshakeError::link)?;
        if let Some(refused) = HandshakeError::of(&said) {
            return Err(refused);
        }
        let answer = &said;
        if answer["vault_id"] != self.vault_id.as_str() {
            return Err(HandshakeError::new(
                "vault",
                format!(
                    "it answers vault {}, not the vault {} it was paired with",
                    answer["vault_id"].as_str().unwrap_or("?"),
                    self.vault_id
                ),
            ));
        }
        let mut who = speaks(&json!(self.own_vault_id), own_points);
        who["from"] = json!(self.own_vault_id);
        who["from_token"] = json!(self.own_token);
        if let Some(fields) = who.as_object_mut() {
            fields.remove("vault_id");
        }
        write_line(&mut *stream, &who).map_err(HandshakeError::link)?;
        let answer = read_line(&mut *stream, deadline).map_err(HandshakeError::link)?;
        if let Some(refused) = HandshakeError::of(&answer) {
            return Err(refused);
        }
        if answer["accepted"] != true {
            return Err(HandshakeError::link("the node did not accept the link"));
        }
        Ok((stream, said))
    }
}

// ---------------------------------------------------------------------
// The links of a node, both ways.

/// How long a dialer that failed waits before it dials again: `first`,
/// doubling at each failure, at most `max`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(1),
            max: Duration::from_mins(1),
        }
    }
}

impl Backoff {
    /// The wait before a dial that follows `failures` failed ones.
    pub fn delay(&self, failures: u32) -> Duration {
        if failures == 0 {
            return Duration::ZERO;
        }
        let doubled = self
            .first
            .checked_mul(1u32 << (failures - 1).min(16))
            .unwrap_or(self.max);
        doubled.min(self.max)
    }
}

/// How often a node whose link the other side keeps looks again whether
/// that link is still there.
const YIELD_CHECK: Duration = Duration::from_secs(1);

/// How long an ask whose link was dropped under it waits for another
/// link up to the same node ([`Mesh::ask`]).
const SETTLE_WAIT: Duration = Duration::from_secs(2);

/// How often that wait looks again.
const SETTLE_POLL: Duration = Duration::from_millis(20);

/// A link this node dialed, by the known node's id.
struct Outbound {
    vault_id: String,
    link: Arc<NodeBus>,
}

/// A link a node dialed here, while it lasts.
struct Inbound {
    token: u64,
    vault_id: String,
    thinning: Arc<Thinning>,
    /// The points it does not cross ([`Refusing`]).
    refusing: Arc<Refusing>,
    /// Its bus-bridge end, once made: what a request to that node is
    /// asked through when this node did not dial it.
    endpoint: Option<Arc<Endpoint>>,
}

#[derive(Default)]
struct MeshState {
    closing: bool,
    outbound: HashMap<String, Outbound>,
    inbound: Vec<Inbound>,
    next_token: u64,
}

/// This node's bus links with the others, both ways: the ones it dialed
/// ([`Links`]) and the ones it answers ([`Service`]). It keeps one link
/// per pair of nodes (the one dialed by the smaller vault id), and closes
/// them all at once ([`Mesh::close`]).
pub struct Mesh {
    own: String,
    state: Mutex<MeshState>,
    changed: Condvar,
}

impl std::fmt::Debug for Mesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mesh")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

/// An inbound link counted in its [`Mesh`] until dropped.
struct Admitted {
    mesh: Arc<Mesh>,
    token: u64,
}

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut state = self.mesh.lock();
        state.inbound.retain(|i| i.token != self.token);
        drop(state);
        self.mesh.changed.notify_all();
    }
}

impl Mesh {
    /// The links of the node of vault `own`.
    pub fn new(own: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            own: own.into(),
            state: Mutex::new(MeshState::default()),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MeshState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether it is closing: no link is opened any more.
    pub fn closing(&self) -> bool {
        self.lock().closing
    }

    /// Waits `wait`, or less when it closes: whether it is still open.
    fn sleep(&self, wait: Duration) -> bool {
        let state = self.lock();
        if state.closing || wait.is_zero() {
            return !state.closing;
        }
        let (state, _) = self
            .changed
            .wait_timeout_while(state, wait, |s| !s.closing)
            .unwrap_or_else(PoisonError::into_inner);
        !state.closing
    }

    /// Whether the link this node dialed to `vault_id` is up.
    fn outbound_up(state: &MeshState, vault_id: &str) -> bool {
        state
            .outbound
            .values()
            .any(|o| o.vault_id == vault_id && o.link.stats().connected)
    }

    /// How many links the node of `vault_id` dialed here are up.
    fn inbound(state: &MeshState, vault_id: &str) -> usize {
        state
            .inbound
            .iter()
            .filter(|i| i.vault_id == vault_id)
            .count()
    }

    /// Whether this node leaves the dialing to the node of `vault_id`
    /// now: that node's link here is up and it is the one kept.
    fn yields_to(&self, vault_id: &str) -> bool {
        let state = self.lock();
        *self.own > *vault_id && Self::inbound(&state, vault_id) > 0
    }

    /// Admits a link the node of `vault_id` dialed here, sending with
    /// `thinning`: refused while closing, or when this node's own link to
    /// it is up and is the one kept; this node's own link is dropped when
    /// the new one is kept instead.
    fn admit(
        self: &Arc<Self>,
        vault_id: &str,
        thinning: Arc<Thinning>,
        refusing: Arc<Refusing>,
    ) -> Option<Admitted> {
        let mut state = self.lock();
        if state.closing {
            return None;
        }
        let ours_up = Self::outbound_up(&state, vault_id);
        if ours_up && *self.own < *vault_id {
            return None;
        }
        if ours_up {
            for out in state.outbound.values().filter(|o| o.vault_id == vault_id) {
                out.link.endpoint.disconnect();
            }
        }
        state.next_token += 1;
        let token = state.next_token;
        state.inbound.push(Inbound {
            token,
            vault_id: vault_id.to_string(),
            thinning,
            refusing,
            endpoint: None,
        });
        Some(Admitted {
            mesh: self.clone(),
            token,
        })
    }

    /// Whether the link the node of `vault_id` dialed here stays, looked
    /// at again while it lasts (`up`: its bus-bridge handshake is done).
    /// [`Mesh::admit`] decides on the links up when the handshake is
    /// answered, but two nodes dialing each other at once (a node started
    /// again, both dialing) each answer the other before their own link
    /// is up, and both are admitted. Of the two links then up, the one
    /// dialed by the smaller vault id stays: here, this one ends when
    /// this node's own link is kept and up; this node's own link is
    /// dropped when this one is kept and up (and dials again only once
    /// this one is gone, [`Mesh::yields_to`]).
    fn settle(&self, vault_id: &str, up: bool) -> bool {
        let state = self.lock();
        if !Self::outbound_up(&state, vault_id) {
            return true;
        }
        if *self.own < *vault_id {
            return false;
        }
        if up {
            for out in state.outbound.values().filter(|o| o.vault_id == vault_id) {
                out.link.endpoint.disconnect();
            }
        }
        true
    }

    /// Keeps the bus-bridge end of the inbound link `token`, to ask
    /// through it.
    fn attach(&self, token: u64, endpoint: Arc<Endpoint>) {
        if let Some(inbound) = self.lock().inbound.iter_mut().find(|i| i.token == token) {
            inbound.endpoint = Some(endpoint);
        }
    }

    /// The bus-bridge ends of the links up to the node of `vault_id`,
    /// either way, the one kept first: while two links are up between
    /// the same nodes, the one dialed by the larger vault id is about to
    /// be dropped ([`Mesh::settle`]).
    fn endpoints_to(&self, vault_id: &str) -> Vec<Arc<Endpoint>> {
        let state = self.lock();
        let outbound = state
            .outbound
            .values()
            .filter(|o| o.vault_id == vault_id)
            .map(|o| o.link.endpoint.clone());
        let inbound = state
            .inbound
            .iter()
            .filter(|i| i.vault_id == vault_id)
            .filter_map(|i| i.endpoint.clone());
        let mut ends: Vec<Arc<Endpoint>> = if *self.own < *vault_id {
            outbound.chain(inbound).collect()
        } else {
            inbound.chain(outbound).collect()
        };
        ends.retain(|e| e.stats().connected);
        ends
    }

    /// Asks the node of `vault_id` the request `kind` (one of
    /// `crate::cross_requests::REQUESTS`, or
    /// `crate::cross_requests::GRANTED`) with `input`, over the link up
    /// to it either way, waiting at most `deadline`: its answer, or why
    /// not (the target's refusal comes back with its reason).
    ///
    /// Two nodes dialing each other both have two links up for a moment,
    /// until the mesh settles on one: an ask on the link dropped under it
    /// is asked again on another link up (waiting a little for it), so a
    /// settling mesh does not read as the node being offline. An ask the
    /// node was merely too slow to answer is not asked again.
    ///
    /// # Errors
    /// Not a request of the list (refused here before it is sent), no
    /// link up to the node (`offline`), or the target's refusal.
    pub fn ask(
        &self,
        vault_id: &str,
        kind: &str,
        input: &Value,
        deadline: Duration,
    ) -> Result<Value, Refusal> {
        if kind != crate::cross_requests::GRANTED && !crate::cross_requests::is_request(kind) {
            return Err(Refusal::new(
                Code::Unknown,
                format!("`{kind}` is not a request a linked node may ask"),
            ));
        }
        let offline = || Refusal::new(Code::Offline, "no bus link to that node is up");
        let until = Instant::now() + deadline;
        let mut dropped: Vec<Arc<Endpoint>> = Vec::new();
        loop {
            let fresh = || {
                self.endpoints_to(vault_id)
                    .into_iter()
                    .find(|e| !dropped.iter().any(|d| Arc::ptr_eq(d, e)))
            };
            let mut endpoint = fresh();
            // After a dropped link, the kept one may need a moment.
            let wait_until = (Instant::now() + SETTLE_WAIT).min(until);
            while endpoint.is_none() && !dropped.is_empty() && Instant::now() < wait_until {
                if !self.sleep(SETTLE_POLL) {
                    break;
                }
                endpoint = fresh();
            }
            let endpoint = endpoint.ok_or_else(offline)?;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(offline());
            }
            match ask_on(&endpoint, kind, input, left) {
                Err(refusal) if refusal.code == Code::Offline && !endpoint.stats().connected => {
                    log::info!(target: "helios::node", "bus link to {vault_id}: dropped under an ask, asked again on the link kept");
                    dropped.push(endpoint);
                }
                answer => return answer,
            }
        }
    }

    /// The vault ids of the nodes linked now, either way (sorted, once
    /// each): the clients a power-aware node waits for
    /// (`crate::power_aware`). Reads memory only.
    pub fn linked(&self) -> Vec<String> {
        let state = self.lock();
        let mut ids: Vec<String> = state
            .outbound
            .values()
            .filter(|o| o.link.stats().connected)
            .map(|o| o.vault_id.clone())
            .chain(state.inbound.iter().map(|i| i.vault_id.clone()))
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// Closes every link, both ways, and refuses new ones.
    pub fn close(&self) {
        let outbound = {
            let mut state = self.lock();
            state.closing = true;
            std::mem::take(&mut state.outbound)
        };
        self.changed.notify_all();
        for out in outbound.values() {
            out.link.endpoint.close();
        }
        drop(outbound);
        // The links answered here end on their own once they see it
        // closing ([`Service::answer`]); wait a little for them.
        let until = Instant::now() + Duration::from_secs(2);
        let mut state = self.lock();
        while !state.inbound.is_empty() && Instant::now() < until {
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The links now, as the inspect entity [`ENTITY`] shows them.
    pub fn status(&self) -> Value {
        let state = self.lock();
        let mut dialed: Vec<Value> = state
            .outbound
            .iter()
            .map(|(id, out)| {
                let stats = out.link.stats();
                let thinned = out.link.thinned();
                json!({
                    "node": id,
                    "vault_id": out.vault_id,
                    "connected": stats.connected,
                    "connections": stats.connections,
                    "lost": stats.lost,
                    "saturated": stats.saturated,
                    "merged": thinned.merged,
                    "dropped": thinned.dropped,
                    "incompatible": out.link.crossable.refusing().status(),
                })
            })
            .collect();
        dialed.sort_by(|a, b| a["node"].as_str().cmp(&b["node"].as_str()));
        let answered: Vec<Value> = state
            .inbound
            .iter()
            .map(|i| {
                let thinned = i.thinning.thinned();
                json!({
                    "vault_id": i.vault_id,
                    "merged": thinned.merged,
                    "dropped": thinned.dropped,
                    "incompatible": i.refusing.status(),
                })
            })
            .collect();
        json!({
            "vault_id": self.own,
            "closing": state.closing,
            "dialed": dialed,
            "answered": answered,
        })
    }
}

impl helios_core::Describe for Mesh {
    fn describe(&self) -> Value {
        self.status()
    }
}

/// The inspect entity of a node's bus links ([`Mesh::status`]).
pub const ENTITY: &str = "bus_links";

// ---------------------------------------------------------------------
// The two ends.

/// The bus-bridge configuration of a link to the node of vault
/// `vault_id`: its origin, and no user id check (the handshake checked
/// the node).
fn config(name: &str, vault_id: &str) -> Config {
    Config::new(name, origin(vault_id)).peer_policy(PeerPolicy::Any)
}

/// The dialing side's connections: the first one opened by [`connect`]
/// if any, the next ones (reconnections) opened again, handshake
/// included, after the [`Backoff`] of the failures before, and not while
/// the other side's link is the one kept ([`Mesh::yields_to`]).
struct NodeDial<S: Store> {
    vault: Arc<Vault<S>>,
    node: String,
    vault_id: String,
    mesh: Arc<Mesh>,
    backoff: Backoff,
    failures: std::sync::atomic::AtomicU32,
    first: Mutex<Option<Piped>>,
    /// This node's crossable points, said in each handshake.
    own_points: Vec<Value>,
    /// The points not crossed, compared again at each handshake.
    refusing: Arc<Refusing>,
}

/// Compares what the known node `node` said it speaks (`said`, a
/// handshake line) with `own_points`: kept on its record
/// (`crate::compat::note`), and its incompatible points refused on the
/// link from now on.
fn compared<S: Store>(
    vault: &Vault<S>,
    node: &str,
    own_points: &[Value],
    said: &Value,
    refusing: &Refusing,
) {
    let found = crate::compat::note(vault, node, own_points, said).unwrap_or_else(|e| {
        log::warn!(target: "helios::node", "bus link to {node}: its compatibility not kept: {e}");
        crate::compat::of_hello(own_points, said)
    });
    refusing.set(node, &found);
}

impl<S: Store + Send + 'static> NodeDial<S> {
    fn closed() -> io::Error {
        io::Error::new(io::ErrorKind::NotConnected, "the node's links are closed")
    }

    fn failed(&self, e: impl std::fmt::Display) -> io::Error {
        self.failures.fetch_add(1, Ordering::Relaxed);
        io::Error::new(io::ErrorKind::ConnectionRefused, e.to_string())
    }
}

impl<S: Store + Send + 'static> Dial for NodeDial<S> {
    fn dial(&self) -> io::Result<Box<dyn Stream>> {
        if let Some(first) = self
            .first
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            return Ok(Box::new(first));
        }
        let wait = self.backoff.delay(self.failures.load(Ordering::Relaxed));
        if !self.mesh.sleep(wait) {
            return Err(Self::closed());
        }
        while self.mesh.yields_to(&self.vault_id) {
            if !self.mesh.sleep(YIELD_CHECK) {
                return Err(Self::closed());
            }
        }
        let (stream, said) = Target::of(&self.vault, &self.node)
            .and_then(|target| target.open(&self.own_points))
            .map_err(|e| self.failed(e))?;
        compared(
            &self.vault,
            &self.node,
            &self.own_points,
            &said,
            &self.refusing,
        );
        if self.mesh.closing() {
            return Err(Self::closed());
        }
        self.failures.store(0, Ordering::Relaxed);
        Ok(Box::new(pipe(stream)?))
    }
}

/// This node's bus linked to a known node's: its crossable facts come
/// in with the origin `node:<vault id>`, this node's go out. Closed when
/// dropped.
pub struct NodeBus {
    endpoint: Arc<Endpoint>,
    vault_id: String,
    crossable: Arc<CrossableBus>,
}

impl std::fmt::Debug for NodeBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeBus")
            .field("vault_id", &self.vault_id)
            .finish_non_exhaustive()
    }
}

impl NodeBus {
    /// The linked node's vault id: its facts' origin is
    /// `node:<vault id>`.
    pub fn vault_id(&self) -> &str {
        &self.vault_id
    }

    /// The link's counters.
    pub fn stats(&self) -> LinkStats {
        self.endpoint.stats()
    }

    /// What its sending side held back ([`Thinning`]).
    pub fn thinned(&self) -> Thinned {
        self.crossable.thinning().thinned()
    }

    /// The points it does not cross, the two nodes declaring them at
    /// another major ([`Refusing::status`]).
    pub fn incompatible(&self) -> Vec<Value> {
        self.crossable.refusing().status()
    }

    /// The bus-bridge end, for its events.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Asks the linked node the request `kind` with `input`, waiting at
    /// most `deadline` ([`Mesh::ask`], over this link).
    ///
    /// # Errors
    /// Offline, or the target's refusal with its reason.
    pub fn request(&self, kind: &str, input: &Value, deadline: Duration) -> Result<Value, Refusal> {
        ask_on(&self.endpoint, kind, input, deadline)
    }
}

impl Drop for NodeBus {
    fn drop(&mut self) {
        self.endpoint.close();
    }
}

/// The run that names this process's asks: changes when it starts again.
fn ask_run() -> u64 {
    static RUN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *RUN.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
    })
}

/// Asks `kind` with `input` through `endpoint`, its JSON written as the
/// ask's text: the answer, or why not.
fn ask_on(
    endpoint: &Endpoint,
    kind: &str,
    input: &Value,
    deadline: Duration,
) -> Result<Value, Refusal> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let ask = RelayedAsk::new(
        ask_run(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        kind,
        deadline,
        input.to_string(),
        "",
    );
    match endpoint.ask(ask).map(|a| a.answer) {
        None => Err(Refusal::new(
            Code::Offline,
            "the node did not answer: the link is down or it was too slow",
        )),
        Some(Answer::Done { value }) => Ok(serde_json::from_str(&value).unwrap_or(Value::Null)),
        Some(Answer::Refused { reason, .. }) => Err(Refusal::from_reason(&reason)),
        Some(other) => Err(Refusal::new(
            Code::Unavailable,
            format!("an answer this node cannot read: {other:?}"),
        )),
    }
}

/// The endpoint linking `bus` to the known node `node`, dialing with
/// `first` first if given.
fn dial<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    bus: Arc<dyn Bus>,
    target: &Target,
    mesh: Arc<Mesh>,
    backoff: Backoff,
    first: Option<(Piped, Value)>,
    answerers: &Answerers,
) -> Result<NodeBus, HandshakeError> {
    let own_points = crossable_points_of(&*bus);
    let refusing = Arc::new(Refusing::default());
    let first = first.map(|(piped, said)| {
        compared(vault, &target.id, &own_points, &said, &refusing);
        piped
    });
    let crossable = Arc::new(
        CrossableBus::new(bus)
            .with_private(private_gate(vault.clone(), target.id.clone()))
            .with_requests(answerers.clone(), granted_fn(vault.clone()))
            .with_refusing(refusing.clone()),
    );
    let endpoint = Endpoint::new(
        crossable.clone() as Arc<dyn Bus>,
        config(&target.own_vault_id, &target.vault_id),
    )
    .map_err(|e| HandshakeError::new("bus", e.to_string()))?;
    endpoint.connect(NodeDial {
        vault: vault.clone(),
        node: target.id.clone(),
        vault_id: target.vault_id.clone(),
        mesh,
        backoff,
        failures: std::sync::atomic::AtomicU32::new(0),
        first: Mutex::new(first),
        own_points,
        refusing,
    });
    Ok(NodeBus {
        endpoint: Arc::new(endpoint),
        vault_id: target.vault_id.clone(),
        crossable,
    })
}

/// Links `bus` to the known node `node`'s over its bus channel: opens it
/// once, so a refusal is reported here, then keeps it open (reconnecting
/// after the default [`Backoff`]). This node's private crossable facts go
/// to it only as [`sends_private`] says. A node serving its bus channel
/// links to its known nodes by itself ([`Service::links`]).
///
/// # Errors
/// The node is not known or paired, cannot be reached, or refused the
/// link (the handshake's code).
pub fn connect<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    bus: Arc<dyn Bus>,
    node: &str,
) -> Result<NodeBus, HandshakeError> {
    let target = Target::of(vault, node)?;
    let (stream, said) = target.open(&crossable_points_of(&*bus))?;
    let first = (pipe(stream).map_err(HandshakeError::link)?, said);
    let mesh = Mesh::new(target.own_vault_id.clone());
    dial(
        vault,
        bus,
        &target,
        mesh,
        Backoff::default(),
        Some(first),
        &Answerers::default(),
    )
}

/// An `Accept` that hands over one connection, then ends.
struct Once(Mutex<Option<Piped>>);

impl Accept for Once {
    fn accept(&self, _wait: Duration) -> io::Result<Option<Box<dyn Stream>>> {
        match self.0.lock().unwrap_or_else(PoisonError::into_inner).take() {
            Some(stream) => Ok(Some(Box::new(stream))),
            None => Err(io::Error::other("one connection per link")),
        }
    }
}

/// The serving side of the bus channel: the vault that knows the linked
/// nodes, the bus whose crossable facts they share, and the node's links
/// ([`Mesh`]).
pub struct Service<S: Store> {
    vault: Arc<Vault<S>>,
    bus: Arc<dyn Bus>,
    mesh: Arc<Mesh>,
    /// What runs the requests linked nodes may ask here
    /// (`crate::cross_requests`).
    answerers: Answerers,
}

impl<S: Store> Clone for Service<S> {
    fn clone(&self) -> Self {
        Self {
            vault: self.vault.clone(),
            bus: self.bus.clone(),
            mesh: self.mesh.clone(),
            answerers: self.answerers.clone(),
        }
    }
}

/// The links of each node of this process, by its vault id: what the
/// command `nodes.request` asks through (`crate::nodes`).
static MESHES: Mutex<Vec<(String, std::sync::Weak<Mesh>)>> = Mutex::new(Vec::new());

/// The links of the node of vault `own` in this process, while they last.
pub fn mesh_of(own: &str) -> Option<Arc<Mesh>> {
    let mut meshes = MESHES.lock().unwrap_or_else(PoisonError::into_inner);
    meshes.retain(|(_, m)| m.strong_count() > 0);
    meshes
        .iter()
        .rev()
        .find(|(id, _)| id == own)
        .and_then(|(_, m)| m.upgrade())
}

/// The bus channel of `vault`'s node, sharing `bus`'s crossable facts;
/// `bus`'s crossable points are the ones its `nodes.hello` lists
/// ([`advertise`]).
pub fn service<S: Store>(vault: Arc<Vault<S>>, bus: Arc<dyn Bus>) -> Service<S> {
    advertise(&*bus);
    let own = crate::nodes::identity(&vault)
        .ok()
        .and_then(|i| i["vault_id"].as_str().map(str::to_string))
        .unwrap_or_default();
    let mesh = Mesh::new(own.clone());
    MESHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((own, Arc::downgrade(&mesh)));
    Service {
        vault,
        bus,
        mesh,
        answerers: Answerers::default(),
    }
}

impl<S: Store> Service<S> {
    /// The same service, answering the requests `answerers` runs, to the
    /// linked nodes granted them (`crate::cross_requests`); none
    /// otherwise.
    #[must_use]
    pub fn with_requests(mut self, answerers: Answerers) -> Self {
        self.answerers = answerers;
        self
    }
}

/// How a node links to its known nodes ([`Service::links`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkOptions {
    /// How often the known nodes are read again, for a node added or
    /// removed.
    pub rescan: Duration,
    /// The wait after a failed dial.
    pub backoff: Backoff,
}

impl Default for LinkOptions {
    fn default() -> Self {
        Self {
            rescan: Duration::from_secs(30),
            backoff: Backoff::default(),
        }
    }
}

/// The links a node dials to every node it knows, kept up on a thread of
/// their own; closed by [`Links::close`] or when dropped.
pub struct Links {
    mesh: Arc<Mesh>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for Links {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Links")
            .field("mesh", &self.mesh)
            .finish_non_exhaustive()
    }
}

impl Links {
    /// The node's links, both ways, for their status
    /// ([`Mesh::status`], the inspect entity [`ENTITY`]).
    pub fn mesh(&self) -> &Arc<Mesh> {
        &self.mesh
    }

    /// Closes every link, both ways, and stops dialing: what the node's
    /// stop runs before its vault closes. Once only; later calls do
    /// nothing.
    pub fn close(&self) {
        self.mesh.close();
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        self.close();
    }
}

impl<S: Store + Send + 'static> Service<S> {
    /// The node's links ([`Mesh`]), shared with [`Service::links`].
    pub fn mesh(&self) -> &Arc<Mesh> {
        &self.mesh
    }

    /// Dials every node the vault knows and keeps the links up: a node
    /// added is linked at the next read of the known nodes, a node
    /// removed is unlinked, a link that drops is dialed again after its
    /// [`Backoff`].
    ///
    /// # Errors
    /// No thread for it.
    pub fn links(&self, options: LinkOptions) -> io::Result<Links> {
        let service = self.clone();
        let thread = std::thread::Builder::new()
            .name("helios-bus-dial".into())
            .spawn(move || {
                loop {
                    service.sync(options.backoff);
                    if !service.mesh.sleep(options.rescan) {
                        return;
                    }
                }
            })?;
        Ok(Links {
            mesh: self.mesh.clone(),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Opens a link to each known node not linked yet, and closes the
    /// links of the nodes no longer known.
    fn sync(&self, backoff: Backoff) {
        let known = match self.vault.known_nodes() {
            Ok(known) => known,
            Err(e) => {
                log::warn!(target: "helios::node", "bus links: the known nodes: {e}");
                return;
            }
        };
        let linked: Vec<String> = self.mesh.lock().outbound.keys().cloned().collect();
        let gone: Vec<Outbound> = {
            let mut state = self.mesh.lock();
            let ids: Vec<String> = state
                .outbound
                .keys()
                .filter(|id| !known.iter().any(|(k, _)| k == *id))
                .cloned()
                .collect();
            ids.iter()
                .filter_map(|id| state.outbound.remove(id))
                .collect()
        };
        drop(gone);
        for (id, _) in known.iter().filter(|(id, _)| !linked.contains(id)) {
            let target = match Target::of(&self.vault, id) {
                Ok(target) => target,
                Err(e) => {
                    log::info!(target: "helios::node", "bus link to {id}: {e}");
                    continue;
                }
            };
            match dial(
                &self.vault,
                self.bus.clone(),
                &target,
                self.mesh.clone(),
                backoff,
                None,
                &self.answerers,
            ) {
                Ok(link) => {
                    let mut state = self.mesh.lock();
                    if state.closing {
                        return;
                    }
                    state.outbound.insert(
                        id.clone(),
                        Outbound {
                            vault_id: target.vault_id.clone(),
                            link: Arc::new(link),
                        },
                    );
                }
                Err(e) => log::warn!(target: "helios::node", "bus link to {id}: {e}"),
            }
        }
    }
}

impl<S: Store + Send + 'static> Service<S> {
    /// Answers one connection on `stream` (its reads timing out after
    /// [`TICK`]): the handshake, then the link, until it ends or the
    /// node's links close.
    pub fn answer(&self, stream: Box<dyn Duplex>) {
        self.answer_from(stream, crate::members::Caller::Local);
    }

    /// [`Service::answer`] on a TLS link, `caller` the fingerprint of the
    /// certificate it presented: a member's vault id is bound to it, and
    /// a member learned through the library links on it alone
    /// (`crate::members`).
    pub fn answer_as(&self, stream: Box<dyn Duplex>, caller: Option<&str>) {
        self.answer_from(stream, crate::members::Caller::Tls(caller));
    }

    fn answer_from(&self, mut stream: Box<dyn Duplex>, caller: crate::members::Caller<'_>) {
        let thinning = Arc::new(Thinning::default());
        let refusing = Arc::new(Refusing::default());
        let admit = |from: &str| self.mesh.admit(from, thinning.clone(), refusing.clone());
        let own_points = crossable_points_of(&*self.bus);
        let (node, vault_id, admitted, said) =
            match accept_handshake(&self.vault, &mut *stream, caller, &own_points, admit) {
                Ok(known) => known,
                Err(refused) => {
                    log::info!(target: "helios::node", "bus link refused: {refused}");
                    return;
                }
            };
        compared(&self.vault, &node, &own_points, &said, &refusing);
        let piped = match pipe(stream) {
            Ok(piped) => piped,
            Err(e) => {
                log::warn!(target: "helios::node", "bus link: {e}");
                return;
            }
        };
        let crossable = CrossableBus::new(self.bus.clone())
            .with_private(private_gate(self.vault.clone(), node))
            .with_thinning(thinning.clone())
            .with_requests(self.answerers.clone(), granted_fn(self.vault.clone()))
            .with_refusing(refusing);
        let endpoint = match Endpoint::new(Arc::new(crossable), config(&self.mesh.own, &vault_id)) {
            Ok(endpoint) => Arc::new(endpoint),
            Err(e) => {
                log::warn!(target: "helios::node", "bus link: {e}");
                return;
            }
        };
        self.mesh.attach(admitted.token, endpoint.clone());
        endpoint.accept(Once(Mutex::new(Some(piped))));
        // The link lives as long as its connection: once up, until it
        // drops; never up, until the handshake's time is out. The node's
        // links closing end it too.
        let started = Instant::now();
        while self.mesh.sleep(Duration::from_millis(50)) {
            let stats = endpoint.stats();
            if stats.connections > 0 && !stats.connected {
                break;
            }
            if !self.mesh.settle(&vault_id, stats.connected) {
                log::info!(target: "helios::node", "bus link from {vault_id}: this node's own link to it is kept");
                break;
            }
            if stats.connections == 0 && started.elapsed() > HANDSHAKE {
                break;
            }
        }
        endpoint.close();
    }
}

/// The bus channel served on a Unix socket; stopped when dropped.
pub struct Server {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    /// The socket served.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Serves `service` on the Unix socket `path` ([`socket_of`] the command
/// socket), one thread per connection.
///
/// # Errors
/// Always where there are no Unix sockets: the TLS transport serves the
/// bus channel there (`crate::tls::serve_with`).
#[cfg(not(unix))]
pub fn serve<S: Store + Send + 'static>(service: Service<S>, path: &Path) -> io::Result<Server> {
    let _ = (service, path);
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        crate::objects::NO_UNIX_SOCKET,
    ))
}

/// Serves `service` on the Unix socket `path` ([`socket_of`] the command
/// socket), one thread per connection.
///
/// # Errors
/// The socket cannot be bound.
#[cfg(unix)]
pub fn serve<S: Store + Send + 'static>(service: Service<S>, path: &Path) -> io::Result<Server> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("helios-bus-links".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stream.set_nonblocking(false).is_err()
                                || stream.set_read_timeout(Some(TICK)).is_err()
                                || stream
                                    .set_write_timeout(Some(Channel::Bus.timeout()))
                                    .is_err()
                            {
                                continue;
                            }
                            let service = service.clone();
                            let _ = std::thread::Builder::new()
                                .name("helios-bus-link".into())
                                .spawn(move || service.answer(Box::new(stream)));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?
    };
    Ok(Server {
        path: path.to_path_buf(),
        stop,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_vault::MemoryStore;

    fn entry(seq: u64, kind: &str, text: &str) -> RelayedEntry {
        RelayedEntry::new(seq, kind, text)
    }

    fn seqs(entries: &[RelayedEntry]) -> Vec<u64> {
        entries.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn progress_facts_of_one_batch_are_merged_to_the_latest_per_job() {
        let thinning = Thinning::new(&[("job.progress", "id")], 100);
        let mut batch = vec![
            entry(1, "job.progress", r#"{"id":"a","done":1}"#),
            entry(2, "job.progress", r#"{"id":"b","done":1}"#),
            entry(3, "decision.waiting", r#"{"id":"a"}"#),
            entry(4, "job.progress", r#"{"id":"a","done":2}"#),
            entry(5, "job.progress", r#"{"id":"a","done":3}"#),
            // Not JSON, or without the field: never merged.
            entry(6, "job.progress", "not json"),
            entry(7, "job.progress", r#"{"done":9}"#),
            entry(8, "job.progress", r#"{"done":9}"#),
        ];
        thinning.thin(&mut batch, Instant::now());
        // b's only one, the other kind, a's latest, the unkeyed ones: in
        // their order.
        assert_eq!(seqs(&batch), [2, 3, 5, 6, 7, 8]);
        assert_eq!(
            thinning.thinned(),
            Thinned {
                merged: 2,
                dropped: 0
            }
        );
        // A job's id may be a number: merged by its value all the same.
        let mut batch = vec![
            entry(9, "job.progress", r#"{"id":7,"done":1}"#),
            entry(10, "job.progress", r#"{"id":7,"done":2}"#),
        ];
        thinning.thin(&mut batch, Instant::now());
        assert_eq!(seqs(&batch), [10]);
        assert_eq!(thinning.thinned().merged, 3);
    }

    #[test]
    fn a_link_sends_at_most_its_cap_of_progress_a_second_and_counts_the_rest() {
        let thinning = Thinning::new(&[("job.progress", "id")], 3);
        let start = Instant::now();
        let progress = |seq: u64| entry(seq, "job.progress", &format!(r#"{{"id":"j{seq}"}}"#));
        // Two other facts count against the cap but always go.
        let mut batch = vec![
            entry(1, "decision.waiting", "{}"),
            progress(2),
            entry(3, "decision.waiting", "{}"),
            progress(4),
            progress(5),
        ];
        thinning.thin(&mut batch, start);
        assert_eq!(seqs(&batch), [1, 2, 3]);
        assert_eq!(thinning.thinned().dropped, 2);
        // Within the same second, the other facts still go, progress not.
        let mut batch = vec![progress(6), entry(7, "decision.waiting", "{}")];
        thinning.thin(&mut batch, start + Duration::from_millis(500));
        assert_eq!(seqs(&batch), [7]);
        assert_eq!(thinning.thinned().dropped, 3);
        // A new second, a new allowance.
        let mut batch = vec![progress(8), progress(9)];
        thinning.thin(&mut batch, start + Duration::from_millis(1001));
        assert_eq!(seqs(&batch), [8, 9]);
        assert_eq!(
            thinning.thinned(),
            Thinned {
                merged: 0,
                dropped: 3
            }
        );
    }

    /// A node's bus with the job facts declared, as the node binary has it.
    fn jobs_bus() -> (Arc<helios_core::Bus>, Arc<egui_pop_hooks::Kernel>) {
        use egui_pop_hooks::Kernel;
        let facts = Arc::new(helios_core::Bus::new());
        facts.declare([helios_core::jobs::FACTS]);
        let (kernel, journal) = helios_core::BusJournal::attach(
            facts.clone(),
            |j| Kernel::new().with_journal(j.clone()).with_relay(j),
            Kernel::declaration,
        );
        let refused = journal.declare(&*kernel, [helios_core::jobs::FACTS]);
        assert!(refused.is_empty(), "{refused:?}");
        (facts, kernel)
    }

    #[test]
    fn a_fast_jobs_progress_is_merged_and_capped_on_a_link_its_items_kept_home() {
        use helios_core::jobs::{Jobs, Progress, Start};
        let (facts, kernel) = jobs_bus();
        let jobs = Jobs::new(facts);
        // Three jobs, each 200 steps of progress in one burst, each step
        // naming the file it is on.
        let running: Vec<_> = (0..3)
            .map(|j| {
                jobs.start(
                    Start::new(&format!("import-{j}"), "Import 200 photos", "import").total(200),
                )
            })
            .collect();
        for n in 1..=200u64 {
            for job in &running {
                job.progress(
                    Progress::new()
                        .counts(n, 200)
                        .item(&format!("IMG_{n:04}.NEF")),
                );
            }
        }
        running[0].log("IMG_0001.NEF: imported");
        // A cap of five facts a second on this link: the three starts
        // count against it and always go, leaving room for two progress.
        let view =
            CrossableBus::new(kernel).with_thinning(Arc::new(Thinning::new(MERGED_KINDS, 5)));
        let sent = view.resume(Cursor::START, 10_000).entries;
        let kinds: Vec<&str> = sent.iter().map(|e| e.kind.as_str()).collect();
        // The three starts; of 600 progress facts, the latest of each job,
        // the third over the cap; the log stays home (private).
        let progress: Vec<Value> = sent
            .iter()
            .filter(|e| e.kind == helios_core::jobs::PROGRESS)
            .map(|e| serde_json::from_str(&e.text).unwrap())
            .collect();
        assert_eq!(
            kinds
                .iter()
                .filter(|k| **k == helios_core::jobs::STARTED)
                .count(),
            3,
            "{kinds:?}"
        );
        assert_eq!(progress.len(), 2, "{kinds:?}");
        assert!(!kinds.contains(&helios_core::jobs::LOG), "{kinds:?}");
        assert_eq!(
            view.thinning().thinned(),
            Thinned {
                merged: 597,
                dropped: 1
            }
        );
        for p in &progress {
            assert_eq!(p["done"], 200, "{p}");
            assert_eq!(p["total"], 200, "{p}");
            assert!(p.get("item").is_none(), "the file stays home: {p}");
        }

        // Granted private data, the file crosses, and so does the log.
        let (facts, kernel) = jobs_bus();
        let jobs = Jobs::new(facts);
        let job = jobs.start(Start::new("import-9", "Import 1 photo", "import").total(1));
        job.progress(Progress::new().counts(1, 1).item("IMG_0001.NEF"));
        job.log("IMG_0001.NEF: imported");
        let view = CrossableBus::new(kernel).with_private(Arc::new(|| true));
        let sent = view.resume(Cursor::START, 100).entries;
        let p = sent
            .iter()
            .find(|e| e.kind == helios_core::jobs::PROGRESS)
            .unwrap();
        assert!(p.text.contains("IMG_0001.NEF"), "{}", p.text);
        assert!(sent.iter().any(|e| e.kind == helios_core::jobs::LOG));
    }

    #[test]
    fn the_job_progress_fact_is_merged_by_default_and_the_backoff_grows_to_its_cap() {
        assert!(
            MERGED_KINDS.contains(&(helios_core::jobs::PROGRESS, "id")),
            "{MERGED_KINDS:?}"
        );
        let backoff = Backoff::default();
        let waits: Vec<u64> = (0..10).map(|f| backoff.delay(f).as_secs()).collect();
        assert_eq!(waits, [0, 1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(backoff.delay(u32::MAX), backoff.max);
    }

    #[test]
    fn of_two_links_between_two_nodes_the_one_dialed_by_the_smaller_vault_id_is_kept() {
        let thinning = || Arc::new(Thinning::default());
        // Node "b" is dialed by "a" (smaller): admitted, and "b" leaves
        // the dialing to it while it is up.
        let b = Mesh::new("b");
        let from_a = b.admit("a", thinning(), Arc::default()).expect("admitted");
        assert!(b.yields_to("a"));
        drop(from_a);
        assert!(!b.yields_to("a"));
        // Node "a" dialed by "c" (larger): admitted when "a" has no link
        // of its own up, and "a" still dials it (its link is the one kept).
        let a = Mesh::new("a");
        let from_c = a.admit("c", thinning(), Arc::default()).expect("admitted");
        assert!(!a.yields_to("c"));
        let status = a.status();
        assert_eq!(status["answered"][0]["vault_id"], "c", "{status}");
        assert_eq!(
            a.linked(),
            vec!["c".to_string()],
            "a link answered is a client"
        );
        drop(from_c);
        assert_eq!(a.status()["answered"], json!([]));
        assert!(a.linked().is_empty(), "its link gone, no client");
        // Closing: nothing more admitted.
        a.close();
        assert!(a.closing());
        assert!(a.admit("c", thinning(), Arc::default()).is_none());
        assert!(!a.sleep(Duration::from_secs(5)));
    }

    /// Hands over one in-memory connection, then none.
    struct OneMemory(Mutex<Option<bus_bridge::transport::memory::MemoryStream>>);

    impl OneMemory {
        fn take(&self) -> Option<Box<dyn Stream>> {
            let stream = self.0.lock().unwrap().take()?;
            Some(Box::new(stream))
        }
    }

    impl Dial for OneMemory {
        fn dial(&self) -> io::Result<Box<dyn Stream>> {
            self.take()
                .ok_or_else(|| io::Error::other("one connection only"))
        }
    }

    impl Accept for OneMemory {
        fn accept(&self, _wait: Duration) -> io::Result<Option<Box<dyn Stream>>> {
            Ok(self.take())
        }
    }

    fn bus() -> Arc<dyn Bus> {
        let facts = Arc::new(helios_core::Bus::new());
        let (kernel, _journal) = helios_core::BusJournal::attach(
            facts,
            |j| {
                egui_pop_hooks::Kernel::new()
                    .with_journal(j.clone())
                    .with_relay(j)
            },
            egui_pop_hooks::Kernel::declaration,
        );
        kernel
    }

    /// The link `mesh` dialed to the node of `peer`, up, as the outbound
    /// link of its known node `node`; the other end is returned.
    fn dialed(mesh: &Mesh, node: &str, peer: &str) -> Endpoint {
        let (near, far) = bus_bridge::transport::memory::connection();
        let crossable = Arc::new(CrossableBus::new(bus()));
        let endpoint =
            Endpoint::new(crossable.clone() as Arc<dyn Bus>, config(&mesh.own, peer)).unwrap();
        let other = Endpoint::new(bus(), config(peer, &mesh.own)).unwrap();
        other.accept(OneMemory(Mutex::new(Some(far))));
        endpoint.connect(OneMemory(Mutex::new(Some(near))));
        assert!(endpoint.wait_connected(Duration::from_secs(5)));
        mesh.lock().outbound.insert(
            node.to_string(),
            Outbound {
                vault_id: peer.to_string(),
                link: Arc::new(NodeBus {
                    endpoint: Arc::new(endpoint),
                    vault_id: peer.to_string(),
                    crossable,
                }),
            },
        );
        other
    }

    #[test]
    fn two_links_admitted_at_once_between_two_nodes_settle_on_the_one_dialed_by_the_smaller_id() {
        let thinning = || Arc::new(Thinning::default());
        // Each node answered the other's link before its own was up (a
        // node started again, both dialing at once): both admitted.
        let (a, b) = (Mesh::new("a"), Mesh::new("b"));
        let from_b = a.admit("b", thinning(), Arc::default()).expect("admitted");
        let from_a = b.admit("a", thinning(), Arc::default()).expect("admitted");
        let _a_to_b = dialed(&a, "node-b", "b");
        let _b_to_a = dialed(&b, "node-a", "a");
        let up = |mesh: &Mesh| mesh.status()["dialed"][0]["connected"] == true;
        assert!(up(&a) && up(&b));
        // "a" dialed the link kept: it ends the one "b" dialed, and its
        // own stays up.
        assert!(!a.settle("b", true));
        assert!(up(&a));
        // "b" keeps the one "a" dialed, once that one is up, and drops
        // its own; it dials again only once the kept one is gone.
        assert!(b.settle("a", false));
        assert!(up(&b), "not dropped before the kept link is up");
        assert!(b.settle("a", true));
        let deadline = Instant::now() + Duration::from_secs(5);
        while up(&b) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!up(&b), "{}", b.status());
        assert!(b.yields_to("a"));
        drop((from_a, from_b));
        assert!(!b.yields_to("a"));
        // A link from a node this node has no link to stays.
        assert!(a.settle("c", true));
        assert!(b.settle("c", true));
    }

    #[test]
    fn of_two_links_up_a_request_goes_first_over_the_one_kept() {
        // "b" answered the link "a" dialed (the one kept) and has its own
        // link to "a" up too, about to be dropped: a request goes over
        // the kept one, the other only once that one is gone.
        let b = Mesh::new("b");
        let from_a = b
            .admit("a", Arc::new(Thinning::default()), Arc::default())
            .expect("admitted");
        let _b_to_a = dialed(&b, "node-a", "a");
        let scratch = Mesh::new("b");
        let _far_a = dialed(&scratch, "node-a", "a");
        let kept = scratch.lock().outbound.remove("node-a").unwrap().link;
        b.attach(from_a.token, kept.endpoint.clone());
        let ends = b.endpoints_to("a");
        assert_eq!(ends.len(), 2);
        assert!(Arc::ptr_eq(&ends[0], &kept.endpoint));
        kept.endpoint.close();
        let deadline = Instant::now() + Duration::from_secs(5);
        while kept.endpoint.stats().connected && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ends = b.endpoints_to("a");
        assert_eq!(ends.len(), 1);
        assert!(!Arc::ptr_eq(&ends[0], &kept.endpoint));
        // On "a", the kept link is its own.
        let a = Mesh::new("a");
        let from_b = a
            .admit("b", Arc::new(Thinning::default()), Arc::default())
            .expect("admitted");
        let _a_to_b = dialed(&a, "node-b", "b");
        let _far_b = dialed(&scratch, "node-b", "b");
        let other = scratch.lock().outbound.remove("node-b").unwrap().link;
        a.attach(from_b.token, other.endpoint.clone());
        let ends = a.endpoints_to("b");
        assert_eq!(ends.len(), 2);
        assert!(!Arc::ptr_eq(&ends[0], &other.endpoint));
    }

    #[test]
    fn a_request_is_answered_for_the_link_s_origin_only_and_of_the_closed_list_only() {
        use crate::cross_requests::{GRANTED, JOB_CANCEL, Refusal};
        let answerers =
            Answerers::default().on(JOB_CANCEL, |input| Ok(json!({ "cancelling": input["id"] })));
        // This node granted the cancel to the node of vault "pc" only.
        let granted: GrantedFn = Arc::new(|vault_id| {
            if vault_id == "pc" {
                vec![JOB_CANCEL.to_string()]
            } else {
                Vec::new()
            }
        });
        let view = CrossableBus::new(bus()).with_requests(answerers, granted);
        let ask = |origin: &Origin, kind: &str, input: &str| match view
            .answer(
                origin,
                RelayedAsk::new(1, 1, kind, Duration::from_secs(1), input, ""),
            )
            .answer
        {
            Answer::Done { value } => Ok(serde_json::from_str::<Value>(&value).unwrap()),
            Answer::Refused { reason, .. } => Err(Refusal::from_reason(&reason).code),
            other => panic!("{other:?}"),
        };
        let input = r#"{"id":"import-1"}"#;
        assert_eq!(
            ask(&origin("pc"), JOB_CANCEL, input).unwrap()["cancelling"],
            "import-1"
        );
        // Another node, whatever its input claims: the link's origin
        // decides.
        let claim = r#"{"id":"import-1","from":"pc","grants":{"requests":["helios.job.cancel"]}}"#;
        assert_eq!(
            ask(&origin("laptop"), JOB_CANCEL, claim).unwrap_err(),
            Code::NotGranted
        );
        // An agent's session on the link, or an origin that is not a
        // node's, is granted nothing.
        assert_eq!(
            ask(&origin("pc").agent("bot"), JOB_CANCEL, input).unwrap_err(),
            Code::NotGranted
        );
        assert_eq!(
            ask(&Origin::process("pc"), JOB_CANCEL, input).unwrap_err(),
            Code::NotGranted
        );
        // Outside the closed list: refused, granted or not.
        assert_eq!(
            ask(&origin("pc"), "helios.library.delete", "{}").unwrap_err(),
            Code::Unknown
        );
        assert_eq!(
            ask(&origin("pc"), GRANTED, "").unwrap(),
            json!({ "requests": [JOB_CANCEL] })
        );
        // A view with no requests answers none.
        assert_eq!(
            match CrossableBus::new(bus())
                .answer(
                    &origin("pc"),
                    RelayedAsk::new(1, 2, JOB_CANCEL, Duration::from_secs(1), input, "")
                )
                .answer
            {
                Answer::Refused { reason, .. } => Refusal::from_reason(&reason).code,
                other => panic!("{other:?}"),
            },
            Code::NotGranted
        );
    }

    #[test]
    fn private_facts_go_to_a_node_granted_them_or_to_all_with_the_switch() {
        let vault = Vault::new(MemoryStore::default());
        vault
            .set_known_node("node-nas", Some(&json!({ "vault_id": "v-nas" })))
            .unwrap();
        // Off by default, and never to a node not known.
        assert!(!private_without_grant(&vault));
        assert!(!sends_private(&vault, "node-nas"));
        assert!(!sends_private(&vault, "node-gone"));
        // Granted, then withdrawn.
        let grant = |private: bool| {
            crate::nodes::run(
                &vault,
                crate::nodes::GRANT_SET,
                &json!({ "id": "node-nas", "private": private }),
            )
            .unwrap()
        };
        assert_eq!(grant(true)["grants"]["private"], true);
        assert!(sends_private(&vault, "node-nas"));
        // The grant keeps the rest of the record.
        let doc = vault.known_node("node-nas").unwrap().unwrap();
        assert_eq!(doc["vault_id"], "v-nas");
        grant(false);
        assert!(!sends_private(&vault, "node-nas"));
        // The person's switch: every known node, still not an unknown one.
        vault
            .set_config_layer(
                crate::settings::USER,
                Some("[nodes]\nprivate_without_grant = true\n"),
            )
            .unwrap();
        assert!(private_without_grant(&vault));
        assert!(sends_private(&vault, "node-nas"));
        assert!(!sends_private(&vault, "node-gone"));
        // A grant for a node not known is refused.
        assert!(
            crate::nodes::run(
                &vault,
                crate::nodes::GRANT_SET,
                &json!({ "id": "node-gone", "private": true }),
            )
            .is_err()
        );
    }
}
