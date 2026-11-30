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
//!   crossable entries only, and answers no ask (no crossable request
//!   exists yet). Facts taken in are read-only: they are journaled and
//!   heard here with the linked node's origin, never sent on again.
//! - **Private facts.** A point marked crossable with private data
//!   ([`helios_core::FactDecl::crossable_private`], [`helios_core::PRIVATE`])
//!   is sent only to a linked node this node granted private data
//!   (`nodes.grant.set {id, private: true}`, kept on the known node's
//!   record), or to every linked node when the person turned on
//!   [`PRIVATE_WITHOUT_GRANT`] (off by default). Both are read again
//!   whenever a private fact is about to cross, so a grant withdrawn
//!   stops the next one; a fact withheld is not queued for later.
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
//!   `vault` (another vault than the one paired with).
//! - **Origin.** A fact taken in carries the origin `node:<vault id>`
//!   ([`origin`]), the vault id coming from this node's own record of
//!   the peer (its known node, checked by the handshake), never from
//!   what the peer writes: bus-bridge sets the link's configured origin
//!   on every entry taken in.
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

// ---------------------------------------------------------------------
// The crossable view of a bus.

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
/// only through its [`PrivateGate`], and refuses every ask.
pub struct CrossableBus {
    inner: Arc<dyn Bus>,
    /// How each declared point crosses, by id; read again from the bus
    /// when an unknown id comes.
    kinds: Mutex<HashMap<String, Crossing>>,
    /// Whether private crossable facts may be sent; `None`: never.
    private: Option<PrivateGate>,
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
        }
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
        resumed.entries.retain(|e| match self.crossing(&e.kind) {
            Crossing::Stays => false,
            Crossing::Crosses { private: false } => true,
            Crossing::Crosses { private: true } => {
                *private_ok.get_or_insert_with(|| self.private.as_ref().is_some_and(|gate| gate()))
            }
        });
        resumed
    }

    fn ingest(&self, origin: &Origin, entry: RelayedEntry) -> Result<u64, IngestError> {
        if !self.crosses(&entry.kind) {
            return Err(IngestError::NotRelayable { kind: entry.kind });
        }
        match self.relay_of() {
            Some(relay) => relay.ingest(origin, entry),
            None => Err(IngestError::NotRelayable { kind: entry.kind }),
        }
    }

    fn answer(&self, _origin: &Origin, ask: RelayedAsk) -> RelayedAnswer {
        RelayedAnswer::to(
            &ask,
            Answer::refused(format!(
                "`{}` is not a request a linked node may ask",
                ask.kind
            )),
        )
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

/// The serving side's handshake on `stream`: the id here and the vault id
/// of the known node that dialed, or the refusal sent.
fn accept_handshake<S: Store>(
    vault: &Vault<S>,
    stream: &mut dyn Duplex,
) -> Result<(String, String), HandshakeError> {
    let deadline = Instant::now() + HANDSHAKE;
    let identity = crate::nodes::identity(vault).map_err(|e| HandshakeError::new("vault", e))?;
    let refuse = |stream: &mut dyn Duplex, code: &str, message: &str| {
        let _ = write_line(stream, &refusal(code, message));
        Err(HandshakeError::new(code, message))
    };
    let hello = read_line(stream, deadline).map_err(HandshakeError::link)?;
    if !crate::nodes::same(
        identity["pairing"].as_str().unwrap_or_default(),
        hello["token"].as_str().unwrap_or_default(),
    ) {
        return refuse(
            stream,
            "unpaired",
            "this node is not paired with the token presented",
        );
    }
    write_line(stream, &json!({ "vault_id": identity["vault_id"] }))
        .map_err(HandshakeError::link)?;
    let who = read_line(stream, deadline).map_err(HandshakeError::link)?;
    let from = who["from"].as_str().unwrap_or_default();
    let from_token = who["from_token"].as_str().unwrap_or_default();
    let known = vault
        .known_nodes()
        .map_err(|e| HandshakeError::new("vault", e))?
        .into_iter()
        .find(|(_, doc)| !from.is_empty() && doc["vault_id"] == from);
    let paired = match &known {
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
    write_line(stream, &json!({ "accepted": true })).map_err(HandshakeError::link)?;
    Ok((id, from.to_string()))
}

/// What the dialing side needs to open the bus channel to a known node,
/// read from the vault once.
#[derive(Clone, Debug)]
struct Target {
    /// The known node's id here.
    id: String,
    reach: Reach,
    pin: Option<String>,
    /// Its pairing token.
    token: String,
    /// The vault id it paired with.
    vault_id: String,
    /// This node's vault id and pairing token.
    own_vault_id: String,
    own_token: String,
}

impl Target {
    fn of<S: Store>(vault: &Vault<S>, node: &str) -> Result<Self, HandshakeError> {
        let refuse = |e: String| HandshakeError::new("unknown", e);
        let doc = vault
            .known_node(node)
            .map_err(refuse)?
            .ok_or_else(|| refuse(format!("no known node `{node}`")))?;
        let reach = Reach::parse(doc["reach"].as_str().unwrap_or_default()).map_err(refuse)?;
        let pin = doc["fingerprint"].as_str().map(str::to_string);
        if matches!(reach, Reach::Tls { .. }) && pin.is_none() {
            return Err(refuse(format!(
                "`{node}` was paired with no certificate fingerprint: add it again"
            )));
        }
        let token = vault
            .node_secret(node)
            .map_err(refuse)?
            .ok_or_else(|| refuse(format!("node `{node}` was never paired")))?;
        let own = crate::nodes::identity(vault).map_err(|e| HandshakeError::new("vault", e))?;
        Ok(Self {
            id: node.to_string(),
            reach,
            pin,
            token,
            vault_id: doc["vault_id"].as_str().unwrap_or_default().to_string(),
            own_vault_id: own["vault_id"].as_str().unwrap_or_default().to_string(),
            own_token: own["pairing"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Opens the bus channel and runs the dialing side's handshake.
    fn open(&self) -> Result<Box<dyn Duplex>, HandshakeError> {
        let peer = Peer {
            id: &self.id,
            reach: &self.reach,
            pin: self.pin.as_deref(),
        };
        let mut stream = link::registry()
            .driver(&self.reach)
            .and_then(|driver| driver.open(&peer, Channel::Bus))
            .map_err(|e| {
                HandshakeError::new(
                    if e.state == LinkState::Refused {
                        "refused"
                    } else {
                        "offline"
                    },
                    e.reason,
                )
            })?
            .stream;
        let deadline = Instant::now() + HANDSHAKE;
        write_line(&mut *stream, &json!({ "token": self.token })).map_err(HandshakeError::link)?;
        let answer = read_line(&mut *stream, deadline).map_err(HandshakeError::link)?;
        if let Some(refused) = HandshakeError::of(&answer) {
            return Err(refused);
        }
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
        write_line(
            &mut *stream,
            &json!({ "from": self.own_vault_id, "from_token": self.own_token }),
        )
        .map_err(HandshakeError::link)?;
        let answer = read_line(&mut *stream, deadline).map_err(HandshakeError::link)?;
        if let Some(refused) = HandshakeError::of(&answer) {
            return Err(refused);
        }
        if answer["accepted"] != true {
            return Err(HandshakeError::link("the node did not accept the link"));
        }
        Ok(stream)
    }
}

// ---------------------------------------------------------------------
// The two ends.

/// The bus-bridge configuration of a link to the node of vault
/// `vault_id`: its origin, and no user id check (the handshake checked
/// the node).
fn config(name: &str, vault_id: &str) -> Config {
    Config::new(name, origin(vault_id)).peer_policy(PeerPolicy::Any)
}

/// The dialing side's connections: the first one opened by [`connect`],
/// the next ones (reconnections) opened again, handshake included.
struct NodeDial {
    target: Target,
    first: Mutex<Option<Piped>>,
}

impl Dial for NodeDial {
    fn dial(&self) -> io::Result<Box<dyn Stream>> {
        if let Some(first) = self
            .first
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            return Ok(Box::new(first));
        }
        let stream = self
            .target
            .open()
            .map_err(|e| io::Error::new(io::ErrorKind::ConnectionRefused, e.to_string()))?;
        Ok(Box::new(pipe(stream)?))
    }
}

/// This node's bus linked to a known node's: its crossable facts come
/// in with the origin `node:<vault id>`, this node's go out. Closed when
/// dropped.
pub struct NodeBus {
    endpoint: Endpoint,
    vault_id: String,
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

    /// The bus-bridge end, for its events.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

/// Links `bus` to the known node `node`'s over its bus channel: opens it
/// once, so a refusal is reported here, then keeps it open (reconnecting
/// as bus-bridge does). This node's private crossable facts go to it only
/// as [`sends_private`] says.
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
    let first = pipe(target.open()?).map_err(HandshakeError::link)?;
    let vault_id = target.vault_id.clone();
    let crossable =
        CrossableBus::new(bus).with_private(private_gate(vault.clone(), node.to_string()));
    let endpoint = Endpoint::new(Arc::new(crossable), config(&target.own_vault_id, &vault_id))
        .map_err(|e| HandshakeError::new("bus", e.to_string()))?;
    endpoint.connect(NodeDial {
        target,
        first: Mutex::new(Some(first)),
    });
    Ok(NodeBus { endpoint, vault_id })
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
/// nodes, and the bus whose crossable facts they share.
pub struct Service<S: Store> {
    vault: Arc<Vault<S>>,
    bus: Arc<dyn Bus>,
}

impl<S: Store> Clone for Service<S> {
    fn clone(&self) -> Self {
        Self {
            vault: self.vault.clone(),
            bus: self.bus.clone(),
        }
    }
}

/// The bus channel of `vault`'s node, sharing `bus`'s crossable facts.
pub fn service<S: Store>(vault: Arc<Vault<S>>, bus: Arc<dyn Bus>) -> Service<S> {
    Service { vault, bus }
}

impl<S: Store + Send + 'static> Service<S> {
    /// Answers one connection on `stream` (its reads timing out after
    /// [`TICK`]): the handshake, then the link, until it ends.
    pub fn answer(&self, mut stream: Box<dyn Duplex>) {
        let (node, vault_id) = match accept_handshake(&self.vault, &mut *stream) {
            Ok(known) => known,
            Err(refused) => {
                log::info!(target: "helios::node", "bus link refused: {refused}");
                return;
            }
        };
        let own = crate::nodes::identity(&self.vault)
            .ok()
            .and_then(|i| i["vault_id"].as_str().map(str::to_string))
            .unwrap_or_default();
        let piped = match pipe(stream) {
            Ok(piped) => piped,
            Err(e) => {
                log::warn!(target: "helios::node", "bus link: {e}");
                return;
            }
        };
        let crossable = CrossableBus::new(self.bus.clone())
            .with_private(private_gate(self.vault.clone(), node));
        let endpoint = match Endpoint::new(Arc::new(crossable), config(&own, &vault_id)) {
            Ok(endpoint) => endpoint,
            Err(e) => {
                log::warn!(target: "helios::node", "bus link: {e}");
                return;
            }
        };
        endpoint.accept(Once(Mutex::new(Some(piped))));
        // The link lives as long as its connection: once up, until it
        // drops; never up, until the handshake's time is out.
        let started = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let stats = endpoint.stats();
            if stats.connections > 0 && !stats.connected {
                break;
            }
            if stats.connections == 0 && started.elapsed() > HANDSHAKE {
                break;
            }
        }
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
pub fn serve<S: Store + Send + Sync + 'static>(
    service: Service<S>,
    path: &Path,
) -> io::Result<Server> {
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
pub fn serve<S: Store + Send + Sync + 'static>(
    service: Service<S>,
    path: &Path,
) -> io::Result<Server> {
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
