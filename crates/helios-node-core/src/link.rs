//! The transports between nodes (`docs/protocol.md`, "Linking nodes";
//! `docs/design/network-backup.md`, section 11): one [`Transport`] driver
//! per reach scheme, kept in a [`Registry`]. A driver opens a byte stream
//! to a remote node's control service (where `nodes.hello` is answered)
//! or to its object service (`crate::objects`), and keeps the state of
//! its link to each node. The callers (`crate::nodes`, `crate::objects`)
//! know only the trait.
//!
//! Drivers:
//!
//! - `local`: a Unix socket on this machine (Unix only: Windows named
//!   pipes are not served, nor is the object socket there);
//! - `ssh`: the same socket on another machine, forwarded by the system
//!   `ssh` (`helios_inspect::reach::Tunnel`), one tunnel per node and
//!   channel, kept open between calls;
//! - `tls`: the node's TLS port (`crate::tls`), the remote certificate
//!   pinned by its SHA-256 fingerprint.
//!
//! Channels: [`Channel::Control`], [`Channel::Objects`] and
//! [`Channel::Bus`] (the crossable bus facts, `crate::bus_link`), each its
//! own stream, so a large object never delays a fact.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use helios_inspect::reach::{Reach, Tunnel};
use serde_json::{Value, json};

use crate::objects;

/// A byte stream to another node's service, whatever carries it.
pub trait Duplex: Read + Write + Send {}

impl<T: Read + Write + Send> Duplex for T {}

/// How long a control request waits for an answer, a tunnel's start
/// included.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);

/// The service a stream goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// The node's control requests (`nodes.hello`): one JSON-RPC line,
    /// one answer line.
    Control,
    /// The node's object frames (`crate::objects`).
    Objects,
    /// The node's crossable bus facts, bus-bridge frames after a
    /// handshake of its own (`crate::bus_link`).
    Bus,
}

impl Channel {
    /// The name in a TLS stream's first line.
    pub fn name(self) -> &'static str {
        match self {
            Channel::Control => "control",
            Channel::Objects => "objects",
            Channel::Bus => "bus",
        }
    }

    /// A read or a write on this channel's streams waits this long while
    /// the stream opens (a TLS handshake, the channel line).
    pub fn timeout(self) -> Duration {
        match self {
            Channel::Control | Channel::Bus => CONTROL_TIMEOUT,
            Channel::Objects => objects::IDLE,
        }
    }

    /// A read on this channel's streams waits this long once it is open:
    /// [`Channel::timeout`], except for the bus channel, whose stream is
    /// read and written by one pump in turn (`crate::bus_link`), so a read
    /// with nothing to read gives way after a tick.
    pub fn read_timeout(self) -> Duration {
        match self {
            Channel::Bus => crate::bus_link::TICK,
            other => other.timeout(),
        }
    }
}

/// The state of a driver's link to one node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// Being opened, or never opened yet.
    Connecting,
    /// The last stream opened.
    Up,
    /// Not reached (no answer, no route, the tunnel ended).
    Down,
    /// Reached, and refused (a certificate other than the one pinned).
    Refused,
}

impl LinkState {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkState::Connecting => "connecting",
            LinkState::Up => "up",
            LinkState::Down => "down",
            LinkState::Refused => "refused",
        }
    }
}

/// Why a stream did not open: [`LinkState::Down`] or
/// [`LinkState::Refused`], and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkError {
    pub state: LinkState,
    pub reason: String,
}

impl LinkError {
    pub fn down(reason: impl Into<String>) -> Self {
        Self {
            state: LinkState::Down,
            reason: reason.into(),
        }
    }

    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            state: LinkState::Refused,
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

/// The node a stream goes to.
#[derive(Clone, Copy, Debug)]
pub struct Peer<'a> {
    /// The known node's id (a pairing's provisional one while it pairs):
    /// what the driver keys its links and states by.
    pub id: &'a str,
    pub reach: &'a Reach,
    /// The certificate fingerprint pinned when it was paired; `None`
    /// while pairing (the certificate is not trusted yet).
    pub pin: Option<&'a str>,
    /// This node's certificate, presented to the peer by a transport that
    /// can (TLS): a member of the library acts under the vault id its
    /// certificate is pinned for (`crate::members::bind`).
    pub client: Option<&'a crate::tls::NodeCertificate>,
}

/// A stream opened, its timeouts set.
pub struct Opened {
    pub stream: Box<dyn Duplex>,
    /// The remote certificate's fingerprint, for a transport that has
    /// one (TLS): what pairing pins.
    pub fingerprint: Option<String>,
}

/// One way of reaching another node.
pub trait Transport: Send + Sync {
    /// The reach scheme it serves ([`Reach::scheme`]).
    fn scheme(&self) -> &'static str;

    /// A new stream to `peer`'s `channel`.
    ///
    /// # Errors
    /// The node cannot be reached, or the transport refused it.
    fn open(&self, peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError>;

    /// The state of the link to node `id`, as the last open left it.
    fn state(&self, id: &str) -> LinkState;

    /// Closes what is kept open for node `id` (a tunnel), and forgets
    /// its state.
    fn close(&self, id: &str);
}

/// The drivers, by scheme.
pub struct Registry {
    drivers: HashMap<&'static str, Arc<dyn Transport>>,
}

impl Registry {
    /// No driver.
    pub fn empty() -> Self {
        Self {
            drivers: HashMap::new(),
        }
    }

    /// The drivers Helios ships: `local`, `ssh` and `tls`.
    pub fn standard() -> Self {
        let mut registry = Self::empty();
        registry.register(Arc::new(Local::default()));
        registry.register(Arc::new(Ssh::new(
            std::env::temp_dir().join(format!("helios-links-{}", std::process::id())),
        )));
        registry.register(Arc::new(crate::tls::TlsClient::default()));
        registry
    }

    /// Adds `driver`, replacing the one of its scheme.
    pub fn register(&mut self, driver: Arc<dyn Transport>) {
        self.drivers.insert(driver.scheme(), driver);
    }

    /// The driver of `reach`'s scheme.
    ///
    /// # Errors
    /// No driver serves it.
    pub fn driver(&self, reach: &Reach) -> Result<&dyn Transport, LinkError> {
        self.drivers
            .get(reach.scheme())
            .map(|d| &**d)
            .ok_or_else(|| LinkError::down(format!("no transport for {}", reach.scheme())))
    }

    /// Closes node `id`'s links on every driver.
    pub fn close(&self, id: &str) {
        for driver in self.drivers.values() {
            driver.close(id);
        }
    }
}

/// The registry this process uses.
pub fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::standard)
}

/// Each node's link state, for a driver.
#[derive(Default)]
pub struct States(Mutex<HashMap<String, LinkState>>);

impl States {
    pub fn get(&self, id: &str) -> LinkState {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .copied()
            .unwrap_or(LinkState::Connecting)
    }

    pub fn set(&self, id: &str, state: LinkState) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_string(), state);
    }

    pub fn forget(&self, id: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }

    /// Records what `opened` says of node `id`, and gives it back.
    pub fn record<T>(&self, id: &str, opened: Result<T, LinkError>) -> Result<T, LinkError> {
        self.set(
            id,
            match &opened {
                Ok(_) => LinkState::Up,
                Err(e) => e.state,
            },
        );
        opened
    }
}

/// Where there are no Unix sockets: the `local` and `ssh` drivers are
/// refused, TLS is the transport between nodes.
#[cfg(not(unix))]
fn unix(path: &Path, channel: Channel) -> Result<Opened, LinkError> {
    let _ = (path, channel);
    Err(unsupported())
}

/// The refusal of a Unix-socket driver where there are none.
#[cfg(not(unix))]
fn unsupported() -> LinkError {
    LinkError::refused(format!(
        "unsupported: {}; reach the node over tls://",
        objects::NO_UNIX_SOCKET
    ))
}

/// A Unix socket stream, its timeouts set.
#[cfg(unix)]
fn unix(path: &Path, channel: Channel) -> Result<Opened, LinkError> {
    let stream = UnixStream::connect(path)
        .map_err(|e| LinkError::down(format!("{}: {e}", path.display())))?;
    stream
        .set_read_timeout(Some(channel.read_timeout()))
        .and_then(|()| stream.set_write_timeout(Some(channel.timeout())))
        .map_err(|e| LinkError::down(e.to_string()))?;
    Ok(Opened {
        stream: Box::new(stream),
        fingerprint: None,
    })
}

/// The socket of `channel` beside the command socket `socket`.
fn channel_socket(socket: &Path, channel: Channel) -> PathBuf {
    match channel {
        Channel::Control => socket.to_path_buf(),
        Channel::Objects => objects::socket_of(socket),
        Channel::Bus => crate::bus_link::socket_of(socket),
    }
}

/// The `local` driver: a node's sockets on this machine.
#[derive(Default)]
pub struct Local {
    states: States,
}

impl Transport for Local {
    fn scheme(&self) -> &'static str {
        "local"
    }

    fn open(&self, peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError> {
        let Reach::Local(socket) = peer.reach else {
            return Err(LinkError::down(format!(
                "{} is not a local socket",
                peer.reach
            )));
        };
        self.states
            .record(peer.id, unix(&channel_socket(socket, channel), channel))
    }

    fn state(&self, id: &str) -> LinkState {
        self.states.get(id)
    }

    fn close(&self, id: &str) {
        self.states.forget(id);
    }
}

/// The `ssh` driver: a node's sockets on another machine, each forwarded
/// here by a tunnel of the system `ssh`, kept open between calls and
/// opened again once it ended.
pub struct Ssh {
    tunnels: Mutex<HashMap<(String, Channel), Tunnel>>,
    #[cfg_attr(not(unix), allow(dead_code, reason = "no tunnel is opened there"))]
    dir: PathBuf,
    states: States,
}

impl Ssh {
    /// Forwarded sockets go in `dir`, readable by this user only.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            tunnels: Mutex::new(HashMap::new()),
            dir,
            states: States::default(),
        }
    }

    #[cfg(unix)]
    fn here(&self, peer: &Peer<'_>, channel: Channel) -> Result<PathBuf, LinkError> {
        let Reach::Ssh {
            user,
            host,
            port,
            socket,
        } = peer.reach
        else {
            return Err(LinkError::down(format!("{} is not over SSH", peer.reach)));
        };
        let key = (peer.id.to_string(), channel);
        let mut tunnels = self.tunnels.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tunnel) = tunnels.get_mut(&key) {
            if tunnel.alive() {
                return Ok(tunnel.here().to_path_buf());
            }
            tunnels.remove(&key);
        }
        private_dir(&self.dir).map_err(|e| LinkError::down(e.to_string()))?;
        let there = Reach::Ssh {
            user: user.clone(),
            host: host.clone(),
            port: *port,
            socket: channel_socket(socket, channel),
        };
        let name = match channel {
            Channel::Control => format!("{}.sock", peer.id),
            Channel::Objects => format!("{}.objects.sock", peer.id),
            Channel::Bus => format!("{}.bus.sock", peer.id),
        };
        let tunnel = Tunnel::open(&there, &self.dir.join(name), CONTROL_TIMEOUT)
            .map_err(|e| LinkError::down(e.to_string()))?;
        let here = tunnel.here().to_path_buf();
        tunnels.insert(key, tunnel);
        Ok(here)
    }
}

impl Transport for Ssh {
    fn scheme(&self) -> &'static str {
        "ssh"
    }

    fn open(&self, peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError> {
        // No tunnel is opened where there are no Unix sockets to forward.
        #[cfg(not(unix))]
        let opened = {
            let _ = channel;
            Err(unsupported())
        };
        #[cfg(unix)]
        let opened = self.here(peer, channel).and_then(|here| {
            unix(&here, channel).inspect_err(|_| {
                // A tunnel whose socket does not answer is opened again.
                self.tunnels
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&(peer.id.to_string(), channel));
            })
        });
        self.states.record(peer.id, opened)
    }

    fn state(&self, id: &str) -> LinkState {
        self.states.get(id)
    }

    fn close(&self, id: &str) {
        let mut tunnels = self.tunnels.lock().unwrap_or_else(PoisonError::into_inner);
        tunnels.remove(&(id.to_string(), Channel::Control));
        tunnels.remove(&(id.to_string(), Channel::Objects));
        tunnels.remove(&(id.to_string(), Channel::Bus));
        self.states.forget(id);
    }
}

/// Makes `dir`, readable by this user only.
#[cfg(unix)]
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// The longest control line taken.
const MAX_LINE: u64 = 64 * 1024;

pub(crate) fn read_line(reader: &mut impl BufRead) -> io::Result<Value> {
    let mut line = Vec::new();
    reader.take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the link closed before an answer",
        ));
    }
    if line.len() as u64 > MAX_LINE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the line is too long",
        ));
    }
    serde_json::from_slice(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Sends one control request on `stream` and reads its answer line.
///
/// # Errors
/// The stream failed, or the answer is not JSON.
pub fn request(stream: Box<dyn Duplex>, request: &Value) -> io::Result<Value> {
    let mut io = BufReader::new(stream);
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    io.get_mut().write_all(&line)?;
    io.get_mut().flush()?;
    read_line(&mut io)
}

/// Answers the control requests on `stream` that a linked node may ask:
/// `nodes.hello`, `nodes.goodbye`, `nodes.enrol` and the link broker's
/// (`crate::broker::IDS`) only, line by line until the stream
/// ends. What a
/// transport serving its own connections (TLS) runs on its control
/// channel: the rest of the node's commands are never reached from
/// another machine this way.
pub fn answer_control<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    stream: impl Read + Write,
) {
    answer_control_from(vault, stream, None);
}

/// [`answer_control`], knowing the address the stream came from (`peer`,
/// for a transport that has one): the link broker's requests
/// (`crate::broker`) are answered too, on a listening node.
pub fn answer_control_from<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    stream: impl Read + Write,
    peer: Option<std::net::SocketAddr>,
) {
    answer_control_as(vault, stream, peer, None);
}

/// [`answer_control_from`], knowing the fingerprint of the certificate
/// the caller presented (`caller`, over TLS): the link broker binds
/// calling in and asking a link to it (`crate::broker`).
pub fn answer_control_as<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    stream: impl Read + Write,
    peer: Option<std::net::SocketAddr>,
    caller: Option<&str>,
) {
    let mut io = BufReader::new(stream);
    while let Ok(request) = read_line(&mut io) {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request["method"].as_str().unwrap_or_default();
        // `nodes.hello`, `nodes.goodbye` and `nodes.enrol` only: a token
        // is all they take.
        let answer = if crate::broker::IDS.contains(&method) {
            match crate::broker::answer(vault, method, &request["params"], peer, caller) {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(message) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32001, "message": message },
                }),
            }
        } else if method == crate::nodes::HELLO
            && request["params"]["token"]
                .as_str()
                .unwrap_or_default()
                .is_empty()
            && caller.is_some_and(|c| crate::members::by_fingerprint(vault, c).is_some())
        {
            // A member of the library, learned through it: its pinned
            // certificate stands for a pairing token (`crate::members`).
            match crate::nodes::hello_answer(vault) {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(message) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32001, "message": message },
                }),
            }
        } else if [
            crate::nodes::HELLO,
            crate::nodes::GOODBYE,
            crate::enrol::ENROL,
        ]
        .contains(&method)
        {
            match crate::nodes::run(vault, method, &request["params"]) {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(message) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32001, "message": message },
                }),
            }
        } else {
            json!({
                "jsonrpc": "2.0", "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("`{method}` is not answered to a linked node"),
                },
            })
        };
        let mut line = serde_json::to_vec(&answer).unwrap_or_default();
        line.push(b'\n');
        if io
            .get_mut()
            .write_all(&line)
            .and_then(|()| io.get_mut().flush())
            .is_err()
        {
            return;
        }
    }
}
