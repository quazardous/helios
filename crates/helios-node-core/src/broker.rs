//! Links brokered by a listening node (`docs/design/network-backup.md`,
//! slice B8; `docs/protocol.md`, "Links brokered by a listening node"):
//! how two nodes that do not listen (two PCs) reach each other through
//! one that does (a NAS, `nodes.listen.set`).
//!
//! - **Calling in.** A node that does not listen keeps one control
//!   stream open to each listening node it knows, and long-polls it
//!   ([`WAIT`], at most [`WAIT_MAX`] a call): that is how the listener
//!   can ask it anything. [`call_in`] runs it.
//! - **The brokered direct link.** The dialing node asks the listener
//!   ([`BROKER`], mode `direct`) for a link to the target's vault id. The
//!   listener hands the target an offer through its pending wait; the
//!   target, if it knows the dialing node, opens a **temporary listener**
//!   (a TLS port of its own, its objects only, a short-lived ticket,
//!   [`LINK_TTL`]) and answers its addresses and ticket ([`OFFER`]). The
//!   listener passes them on, and the dialing node dials the target
//!   directly, the target's certificate pinned to the fingerprint it
//!   recorded when it paired: the listener cannot pass for the target.
//! - **The relay.** When the direct dial fails (NAT, a firewall), the
//!   dialing node asks a relay ticket ([`BROKER`], mode `relay`) and
//!   opens the listener's `relay` channel with it; the listener offers
//!   the target the same, the target dials the listener back, and the
//!   listener pumps the bytes between the two streams as they come,
//!   storing nothing. Inside, the dialing node runs TLS again with the
//!   target, pinned: the listener sees only ciphertext.
//! - **Routes.** [`Routed`] is the object link of a known node through
//!   which copies go: direct first, then brokered, then relayed, through
//!   each listening node known. Each copy says the route it took
//!   (`nodes::Copy::route`); [`routes`] counts them, and the known node's
//!   record keeps the last one (`route`, shown by `nodes.list`).
//!
//! Every object request still carries the target's pairing token
//! (`crate::objects`), so the listener, which never holds it, cannot
//! write to the target. Losing the listener loses nothing: a copy cut
//! mid-way resumes from what the target's part file holds, and counts
//! only once verified.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use helios_inspect::reach::Reach;
use helios_inspect::transport::new_token;
use helios_vault::{Store, Vault};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};
use crate::link::{self, Channel, Duplex, Peer};
use crate::{nodes, objects, tls};

/// Asks a listening node for a link to a node that does not listen.
pub const BROKER: &str = "nodes.link.broker";
/// A node that does not listen calls in at a listening one and waits
/// for link offers.
pub const WAIT: &str = "nodes.link.wait";
/// The target's answer to a link offer: its temporary listener, or why
/// not.
pub const OFFER: &str = "nodes.link.offer";

/// The commands, in [`specs`]' order.
pub const IDS: &[&str] = &[BROKER, WAIT, OFFER];

/// The longest a [`WAIT`] waits: below the control channel's read
/// timeout ([`link::CONTROL_TIMEOUT`]).
pub const WAIT_MAX: Duration = Duration::from_secs(8);
/// A target that called in within this is reachable through the
/// listener.
pub const CALLED_IN: Duration = Duration::from_secs(30);
/// How long the listener waits for the target's answer to an offer, or
/// for it to join a relay.
pub const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// How long a relay ticket lasts.
pub const RELAY_TTL: Duration = Duration::from_mins(2);
/// How long a target's temporary listener and its ticket last, by
/// default.
pub const LINK_TTL: Duration = Duration::from_mins(2);
/// How long the dialing node waits for each address of a temporary
/// listener before it turns to the relay.
pub const DIRECT_DIAL: Duration = Duration::from_secs(3);
/// The first and the longest pause before calling in again after a
/// failure.
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_mins(1);
/// How often a temporary listener looks for a connection or its end.
const ACCEPT_POLL: Duration = Duration::from_millis(50);
/// The relay pump's read wait while bytes flow, and while both ends are
/// quiet: a relay at rest wakes a few times a second, no more.
const PUMP_BUSY: Duration = Duration::from_millis(1);
const PUMP_QUIET: Duration = Duration::from_millis(100);
/// Bytes having moved within this keeps the pump on [`PUMP_BUSY`].
const PUMP_RECENT: Duration = Duration::from_millis(200);
/// The longest answer line read on a relay or a temporary listener.
const MAX_LINE: u64 = 64 * 1024;

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let spec = |id: &str, label: &str| CommandSpec::new(id, label, "Nodes").needs(Need::Vault);
    let text = |key: &'static str, description: &str, required: bool| {
        (
            key,
            json!({ "type": "string", "minLength": 1, "description": description }),
            required,
        )
    };
    let token = || text("token", "the listening node's pairing token", true);
    vec![
        spec(
            BROKER,
            "Ask a listening node for a link to a node that does not listen",
        )
        .params(object(&[
            token(),
            text("from", "the vault id of the node asking", true),
            text("to", "the vault id of the node to reach", true),
            (
                "mode",
                json!({ "type": "string", "enum": ["direct", "relay"],
                        "description": "direct: the target opens a temporary listener and \
                                        answers its addresses and ticket (the default); \
                                        relay: a ticket for the listener's relay channel" }),
                false,
            ),
        ])),
        spec(WAIT, "Call in at a listening node and wait for link offers").params(object(&[
            token(),
            text("vault_id", "the vault id of the node calling in", true),
            (
                "wait_ms",
                json!({ "type": "integer", "minimum": 0, "maximum": 8000,
                        "description": "how long to wait for an offer, 8000 at most" }),
                false,
            ),
        ])),
        spec(
            OFFER,
            "Answer a link offer with a temporary listener, or refuse it",
        )
        .params(object(&[
            token(),
            text("vault_id", "the vault id of the node answering", true),
            text("session", "the offer's session", true),
            (
                "addresses",
                json!({ "type": "array", "items": { "type": "string" },
                        "description": "the temporary listener's tls://HOST:PORT; an \
                                        unspecified host is replaced by the address the \
                                        answer came from" }),
                false,
            ),
            text("ticket", "the temporary listener's ticket", false),
            (
                "expires_at",
                json!({ "type": "integer", "minimum": 0,
                        "description": "when the temporary listener closes (ms)" }),
                false,
            ),
            text(
                "refused",
                "why the node refuses the link, in place of a listener",
                false,
            ),
        ])),
    ]
}

/// Runs command `id` here (another node asks it over the control
/// channel: [`answer`]).
///
/// # Errors
/// As [`answer`].
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    answer(vault, id, params, None)
}

/// Answers a broker request another node sent on the control channel,
/// from `peer` (the address its stream came from, when known).
///
/// # Errors
/// A plain reason: the wrong token, this node does not listen, the
/// target has not called in, refused or did not answer.
pub fn answer<S: Store>(
    vault: &Vault<S>,
    method: &str,
    params: &Value,
    peer: Option<SocketAddr>,
) -> Result<Value, String> {
    let text = |key: &str| params[key].as_str().unwrap_or_default().to_string();
    let identity = nodes::identity(vault)?;
    if !nodes::same(
        identity["pairing"].as_str().unwrap_or_default(),
        &text("token"),
    ) {
        return Err("this node is not paired with the token presented".into());
    }
    if crate::enrol::listen_of(vault)?["on"] != true {
        return Err(
            "this node does not broker links: its listen option is off (nodes.listen.set)".into(),
        );
    }
    let me = identity["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    match method {
        WAIT => wait(&me, &text("vault_id"), params["wait_ms"].as_u64()),
        BROKER => broker(
            &me,
            &text("from"),
            &text("to"),
            params["mode"].as_str().unwrap_or("direct"),
        ),
        OFFER => offer(&me, params, peer),
        other => Err(format!("no command `{other}` here")),
    }
}

// The listener's side: who called in, the offers waiting, the relays.

#[derive(Default)]
struct Board {
    /// The nodes that called in, by vault id.
    targets: HashMap<String, Target>,
    /// The direct links being brokered, by session.
    sessions: HashMap<String, Session>,
    /// The relay tickets given, by ticket.
    relays: HashMap<String, Relay>,
    /// The relayed connections waiting for their target, by id: its
    /// stream once it dialed back.
    joins: HashMap<String, Option<tls::Served>>,
}

struct Target {
    seen: Instant,
    offers: Vec<Value>,
}

struct Session {
    to: String,
    answer: Option<Result<Value, String>>,
}

struct Relay {
    from: String,
    to: String,
    expires: Instant,
}

impl Board {
    fn purge(&mut self) {
        let now = Instant::now();
        self.relays.retain(|_, r| r.expires > now);
        self.targets
            .retain(|_, t| now.duration_since(t.seen) < CALLED_IN * 4);
    }

    fn offer_to(&mut self, to: &str, offer: Value) {
        self.targets
            .entry(to.to_string())
            .or_insert_with(|| Target {
                seen: Instant::now(),
                offers: Vec::new(),
            })
            .offers
            .push(offer);
    }
}

/// The boards of the listening vaults of this process, by vault id.
struct Boards {
    boards: Mutex<HashMap<String, Board>>,
    changed: Condvar,
}

fn boards() -> &'static Boards {
    static BOARDS: OnceLock<Boards> = OnceLock::new();
    BOARDS.get_or_init(|| Boards {
        boards: Mutex::new(HashMap::new()),
        changed: Condvar::new(),
    })
}

fn lock() -> MutexGuard<'static, HashMap<String, Board>> {
    boards()
        .boards
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Changes listener `me`'s board, and wakes whoever waits on it.
fn change<T>(me: &str, f: impl FnOnce(&mut Board) -> T) -> T {
    let mut all = lock();
    let board = all.entry(me.to_string()).or_default();
    board.purge();
    let out = f(board);
    drop(all);
    boards().changed.notify_all();
    out
}

/// Waits until `ready` gives something from listener `me`'s board, or
/// `until`.
fn wait_until<T>(
    me: &str,
    until: Instant,
    mut ready: impl FnMut(&mut Board) -> Option<T>,
) -> Option<T> {
    let mut all = lock();
    loop {
        if let Some(found) = ready(all.entry(me.to_string()).or_default()) {
            return Some(found);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        all = boards()
            .changed
            .wait_timeout(all, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

fn wait(me: &str, vault_id: &str, wait_ms: Option<u64>) -> Result<Value, String> {
    if vault_id.is_empty() {
        return Err("`vault_id` is needed".into());
    }
    let max = u64::try_from(WAIT_MAX.as_millis()).unwrap_or(u64::MAX);
    let until = Instant::now() + Duration::from_millis(wait_ms.unwrap_or(max).min(max));
    let offers = wait_until(me, until, |board| {
        let target = board
            .targets
            .entry(vault_id.to_string())
            .or_insert_with(|| Target {
                seen: Instant::now(),
                offers: Vec::new(),
            });
        target.seen = Instant::now();
        (!target.offers.is_empty()).then(|| std::mem::take(&mut target.offers))
    })
    .unwrap_or_default();
    change(me, |board| {
        if let Some(target) = board.targets.get_mut(vault_id) {
            target.seen = Instant::now();
        }
    });
    Ok(json!({ "offers": offers }))
}

fn broker(me: &str, from: &str, to: &str, mode: &str) -> Result<Value, String> {
    if from.is_empty() || to.is_empty() {
        return Err("`from` and `to` are needed".into());
    }
    if from == to {
        return Err("a node does not link to itself".into());
    }
    if to == me {
        return Err("this node listens: dial it directly".into());
    }
    let called = change(me, |board| {
        board
            .targets
            .get(to)
            .is_some_and(|t| t.seen.elapsed() < CALLED_IN)
    });
    if !called {
        return Err(format!(
            "node {to} has not called in at this node within {} s: it is offline, or does \
             not use this node as its broker",
            CALLED_IN.as_secs()
        ));
    }
    match mode {
        "relay" => {
            let ticket = new_token();
            change(me, |board| {
                board.relays.insert(
                    ticket.clone(),
                    Relay {
                        from: from.to_string(),
                        to: to.to_string(),
                        expires: Instant::now() + RELAY_TTL,
                    },
                );
            });
            Ok(json!({
                "mode": "relay",
                "ticket": ticket,
                "expires_at": nodes::now_ms() + ms(RELAY_TTL),
            }))
        }
        "direct" => {
            let session = new_token()[..16].to_string();
            change(me, |board| {
                board.sessions.insert(
                    session.clone(),
                    Session {
                        to: to.to_string(),
                        answer: None,
                    },
                );
                board.offer_to(
                    to,
                    json!({ "kind": "link", "session": session, "from": from }),
                );
            });
            let answered = wait_until(me, Instant::now() + ANSWER_WAIT, |board| {
                board
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.answer.take())
            });
            change(me, |board| board.sessions.remove(&session));
            match answered {
                None => Err(format!(
                    "node {to} did not answer the link offer within {} s",
                    ANSWER_WAIT.as_secs()
                )),
                Some(Err(why)) => Err(format!("node {to} refused the link: {why}")),
                Some(Ok(mut link)) => {
                    link["mode"] = json!("direct");
                    Ok(link)
                }
            }
        }
        other => Err(format!("no link mode `{other}`: direct or relay")),
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// An address the dialing node can use: an unspecified host is the one
/// the target's answer came from.
fn reachable(address: &str, peer: Option<SocketAddr>) -> String {
    match (tls::parse_listen(address), peer) {
        (Ok(addr), Some(peer)) if addr.ip().is_unspecified() => {
            format!("tls://{}", SocketAddr::new(peer.ip(), addr.port()))
        }
        _ => address.to_string(),
    }
}

fn offer(me: &str, params: &Value, peer: Option<SocketAddr>) -> Result<Value, String> {
    let vault_id = params["vault_id"].as_str().unwrap_or_default().to_string();
    let session = params["session"].as_str().unwrap_or_default().to_string();
    let answer = if let Some(why) = params["refused"].as_str() {
        Err(why.to_string())
    } else {
        let addresses: Vec<String> = params["addresses"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|address| reachable(address, peer))
                    .collect()
            })
            .unwrap_or_default();
        if addresses.is_empty() {
            Err("it gave no address".to_string())
        } else {
            Ok(json!({
                "addresses": addresses,
                "ticket": params["ticket"],
                "expires_at": params["expires_at"],
            }))
        }
    };
    change(me, |board| match board.sessions.get_mut(&session) {
        Some(s) if s.to == vault_id => {
            s.answer = Some(answer);
            Ok(json!({ "answered": session }))
        }
        _ => Err(format!(
            "no link session `{session}` for this node: it ended"
        )),
    })
}

/// The relay channel of a listening node's TLS port: a dialing node's
/// stream (`side: from`), joined to the target's (`side: to`) once it
/// dialed back, the bytes pumped between them as they come.
pub(crate) fn relay_channel<S: Store>(vault: &Vault<S>, mut stream: tls::Served, line: &Value) {
    let Ok(identity) = nodes::identity(vault) else {
        return;
    };
    let me = identity["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let ticket = line["ticket"].as_str().unwrap_or_default().to_string();
    match line["side"].as_str() {
        Some("to") => {
            let conn = line["conn"].as_str().unwrap_or_default().to_string();
            change(&me, move |board| {
                if board.relays.contains_key(&ticket)
                    && let Some(slot) = board.joins.get_mut(&conn)
                    && slot.is_none()
                {
                    *slot = Some(stream);
                } else {
                    log::info!(target: "helios::node", "a relay join came for no relay waiting");
                }
            });
        }
        Some("from") => {
            let relay = change(&me, |board| {
                board
                    .relays
                    .get(&ticket)
                    .map(|r| (r.from.clone(), r.to.clone()))
            });
            let Some((from, to)) = relay else {
                refuse(&mut stream, "the relay ticket is unknown or expired");
                return;
            };
            let conn = new_token()[..16].to_string();
            change(&me, |board| {
                board.joins.insert(conn.clone(), None);
                board.offer_to(
                    &to,
                    json!({ "kind": "relay", "ticket": ticket, "conn": conn, "from": from }),
                );
            });
            let joined = wait_until(&me, Instant::now() + ANSWER_WAIT * 2, |board| {
                board.joins.get_mut(&conn).and_then(Option::take)
            });
            change(&me, |board| board.joins.remove(&conn));
            let Some(target) = joined else {
                refuse(
                    &mut stream,
                    &format!(
                        "node {to} did not join the relay within {} s",
                        (ANSWER_WAIT * 2).as_secs()
                    ),
                );
                return;
            };
            if write_line(&mut stream, &json!({ "ok": true })).is_err() {
                return;
            }
            let moved = pump(stream, target);
            RELAYED.fetch_add(moved, Ordering::Relaxed);
        }
        other => log::info!(target: "helios::node", "a relay stream with no side: {other:?}"),
    }
}

/// The bytes this process relayed, in all.
static RELAYED: AtomicU64 = AtomicU64::new(0);

/// The bytes this process relayed between two other nodes: passed on as
/// they came, never stored.
pub fn relayed() -> u64 {
    RELAYED.load(Ordering::Relaxed)
}

fn refuse(stream: &mut tls::Served, why: &str) {
    log::info!(target: "helios::node", "relay refused: {why}");
    let _ = write_line(stream, &json!({ "ok": false, "error": why }));
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

fn write_line(to: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

/// Pumps the bytes between `a` and `b` until one ends or both stay
/// quiet for [`objects::IDLE`]: the bytes moved. One thread, one buffer:
/// nothing is kept.
fn pump(mut a: tls::Served, mut b: tls::Served) -> u64 {
    let mut buffer = vec![0u8; 64 * 1024];
    let mut moved = 0u64;
    let mut last = Instant::now();
    let mut from_a = true;
    loop {
        let (from, to) = if from_a {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let wait = if last.elapsed() < PUMP_RECENT {
            PUMP_BUSY
        } else {
            PUMP_QUIET
        };
        if from.sock.set_read_timeout(Some(wait)).is_err() {
            break;
        }
        match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if to
                    .write_all(&buffer[..n])
                    .and_then(|()| to.flush())
                    .is_err()
                {
                    break;
                }
                moved += n as u64;
                last = Instant::now();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                from_a = !from_a;
                if last.elapsed() > objects::IDLE {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    for end in [&mut a, &mut b] {
        end.conn.send_close_notify();
        let _ = end.flush();
    }
    moved
}

// The dialing node's side.

/// The way a copy reached its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The node's own reach.
    Direct,
    /// A temporary listener of the node, its address given by a
    /// listening node.
    Brokered,
    /// Through a listening node's relay.
    Relay,
}

impl Route {
    pub fn as_str(self) -> &'static str {
        match self {
            Route::Direct => "direct",
            Route::Brokered => "brokered",
            Route::Relay => "relay",
        }
    }

    fn index(self) -> usize {
        match self {
            Route::Direct => 0,
            Route::Brokered => 1,
            Route::Relay => 2,
        }
    }
}

static ROUTES: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Counts one transfer that went by `route`.
pub(crate) fn count(route: Route) {
    ROUTES[route.index()].fetch_add(1, Ordering::Relaxed);
}

/// The object transfers of this process by route: `direct`, `brokered`,
/// `relay`.
pub fn routes() -> Value {
    json!({
        "direct": ROUTES[0].load(Ordering::Relaxed),
        "brokered": ROUTES[1].load(Ordering::Relaxed),
        "relay": ROUTES[2].load(Ordering::Relaxed),
    })
}

/// A listening node known here, and how to reach it.
#[derive(Clone)]
struct Listener {
    id: String,
    reach: Reach,
    pin: Option<String>,
    token: String,
}

impl Listener {
    fn peer(&self) -> Peer<'_> {
        Peer {
            id: &self.id,
            reach: &self.reach,
            pin: self.pin.as_deref(),
        }
    }

    /// One control request, on a stream of its own.
    fn request(&self, method: &str, mut params: Value) -> Result<Value, String> {
        params["token"] = json!(self.token);
        let opened = link::registry()
            .driver(&self.reach)
            .and_then(|driver| driver.open(&self.peer(), Channel::Control))
            .map_err(|e| e.reason)?;
        let answer = link::request(
            opened.stream,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        )
        .map_err(|e| e.to_string())?;
        rpc_result(&answer)
    }
}

fn rpc_result(answer: &Value) -> Result<Value, String> {
    match answer.get("error") {
        Some(error) => Err(error["message"].as_str().unwrap_or("refused").to_string()),
        None => Ok(answer["result"].clone()),
    }
}

/// The listening nodes this vault knows (`listen` on their record), but
/// `except`: those not refused, with a pairing token.
fn listeners<S: Store>(vault: &Vault<S>, except: &str) -> Result<Vec<Listener>, String> {
    let mut found = Vec::new();
    for (id, doc) in vault.known_nodes()? {
        if id == except || doc["listen"] != true || doc["state"] == "refused" {
            continue;
        }
        let Ok(reach) = Reach::parse(doc["reach"].as_str().unwrap_or_default()) else {
            continue;
        };
        let Some(token) = vault.node_secret(&id)? else {
            continue;
        };
        found.push(Listener {
            id,
            reach,
            pin: doc["fingerprint"].as_str().map(str::to_string),
            token,
        });
    }
    Ok(found)
}

/// A route found to a node, kept while its ticket lasts.
#[derive(Clone)]
enum Chosen {
    Brokered {
        via: String,
        address: String,
        ticket: String,
        until: Instant,
    },
    Relay {
        via: Listener,
        ticket: String,
        until: Instant,
    },
}

impl Chosen {
    fn until(&self) -> Instant {
        match self {
            Chosen::Brokered { until, .. } | Chosen::Relay { until, .. } => *until,
        }
    }
}

fn chosen() -> MutexGuard<'static, HashMap<String, Chosen>> {
    static CHOSEN: OnceLock<Mutex<HashMap<String, Chosen>>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// When a ticket answered with `expires_at` (ms) ends, a second early.
fn until_of(expires_at: &Value) -> Instant {
    let left = expires_at
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(nodes::now_ms())
        .saturating_sub(1000);
    Instant::now() + Duration::from_millis(left)
}

/// The object link of a known node, by the first route that answers:
/// its own reach, then a temporary listener brokered by each listening
/// node known, then that node's relay.
pub struct Routed {
    direct: nodes::PeerLink,
    remote: String,
    pin: Option<String>,
    from: String,
    to: String,
    listeners: Vec<Listener>,
    last: Mutex<Option<(Route, Option<String>)>>,
}

impl Routed {
    /// The route the last stream opened took, and the listening node it
    /// went through.
    pub fn route(&self) -> Option<(Route, Option<String>)> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn took(&self, route: Route, via: Option<&str>) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((route, via.map(str::to_string)));
    }

    fn open_chosen(&self, chosen: &Chosen, pin: &str) -> Result<Box<dyn Duplex>, String> {
        match chosen {
            Chosen::Brokered {
                via,
                address,
                ticket,
                ..
            } => {
                let stream = dial_brokered(address, pin, ticket).map_err(|e| e.reason)?;
                self.took(Route::Brokered, Some(via));
                Ok(stream)
            }
            Chosen::Relay { via, ticket, .. } => {
                let stream = open_relay(via, pin, ticket)?;
                self.took(Route::Relay, Some(&via.id));
                Ok(stream)
            }
        }
    }

    /// A stream through `listener`: brokered, or relayed when the
    /// brokered addresses do not answer.
    fn through(&self, listener: &Listener, pin: &str) -> Result<Box<dyn Duplex>, String> {
        let link = listener.request(
            BROKER,
            json!({ "from": self.from, "to": self.to, "mode": "direct" }),
        )?;
        let ticket = link["ticket"].as_str().unwrap_or_default().to_string();
        let until = until_of(&link["expires_at"]);
        let mut failed = Vec::new();
        for address in link["addresses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            match dial_brokered(address, pin, &ticket) {
                Ok(stream) => {
                    chosen().insert(
                        self.remote.clone(),
                        Chosen::Brokered {
                            via: listener.id.clone(),
                            address: address.to_string(),
                            ticket,
                            until,
                        },
                    );
                    self.took(Route::Brokered, Some(&listener.id));
                    return Ok(stream);
                }
                Err(e) => failed.push(format!("{address}: {}", e.reason)),
            }
        }
        // The direct dial failed (NAT, a firewall): the relay.
        let failed = failed.join(", ");
        let relay = listener
            .request(
                BROKER,
                json!({ "from": self.from, "to": self.to, "mode": "relay" }),
            )
            .map_err(|e| format!("brokered: {failed}; relay: {e}"))?;
        let ticket = relay["ticket"].as_str().unwrap_or_default().to_string();
        let stream = open_relay(listener, pin, &ticket)
            .map_err(|e| format!("brokered: {failed}; relay: {e}"))?;
        chosen().insert(
            self.remote.clone(),
            Chosen::Relay {
                via: listener.clone(),
                ticket,
                until: until_of(&relay["expires_at"]),
            },
        );
        self.took(Route::Relay, Some(&listener.id));
        Ok(stream)
    }
}

impl objects::Link for Routed {
    fn open(&self) -> Result<Box<dyn Duplex>, objects::Refused> {
        let offline = |message: String| objects::Refused {
            code: "offline".into(),
            message,
        };
        // A route found earlier, while its ticket lasts.
        let kept = chosen().get(&self.remote).cloned();
        if let (Some(kept), Some(pin)) = (kept, self.pin.as_deref()) {
            if kept.until() > Instant::now()
                && let Ok(stream) = self.open_chosen(&kept, pin)
            {
                return Ok(stream);
            }
            chosen().remove(&self.remote);
        }
        let direct = match self.direct.open() {
            Ok(stream) => {
                self.took(Route::Direct, None);
                return Ok(stream);
            }
            Err(e) => e,
        };
        // Refused (another certificate): no other route makes it right.
        let Some(pin) = self.pin.as_deref() else {
            return Err(direct);
        };
        if direct.code != "offline" || self.listeners.is_empty() || self.to.is_empty() {
            return Err(direct);
        }
        let mut why = vec![format!("direct: {}", direct.message)];
        for listener in &self.listeners {
            match self.through(listener, pin) {
                Ok(stream) => return Ok(stream),
                Err(e) => why.push(format!("through {}: {e}", listener.id)),
            }
        }
        Err(offline(why.join("; ")))
    }
}

/// The object link of the known node `remote` by every route
/// ([`Routed`]), and its pairing token.
///
/// # Errors
/// No such node, or never paired.
pub fn routed<S: Store>(vault: &Vault<S>, remote: &str) -> Result<(Routed, String), String> {
    let (direct, token) = nodes::object_link(vault, remote)?;
    let doc = vault.known_node(remote)?.unwrap_or_default();
    let own = nodes::identity(vault)?;
    Ok((
        Routed {
            pin: direct.pin.clone(),
            direct,
            remote: remote.to_string(),
            from: own["vault_id"].as_str().unwrap_or_default().to_string(),
            to: doc["vault_id"].as_str().unwrap_or_default().to_string(),
            listeners: listeners(vault, remote)?,
            last: Mutex::new(None),
        },
        token,
    ))
}

/// Records on known node `remote`'s record the route its last copy took
/// (`route`: `{path, via}`), when it changed.
pub(crate) fn note_route<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    route: Route,
    via: Option<&str>,
) -> Result<(), String> {
    let Some(mut doc) = vault.known_node(remote)? else {
        return Ok(());
    };
    let noted = json!({ "path": route.as_str(), "via": via });
    if doc["route"] != noted {
        doc["route"] = noted;
        vault.set_known_node(remote, Some(&doc))?;
    }
    Ok(())
}

/// Dials a temporary listener at `address`, pinned to `pin`, with its
/// `ticket`: a stream to the node's objects.
///
/// # Errors
/// Not reached within [`DIRECT_DIAL`], or another certificate.
pub fn dial_brokered(
    address: &str,
    pin: &str,
    ticket: &str,
) -> Result<Box<dyn Duplex>, link::LinkError> {
    let reach = Reach::parse(address).map_err(link::LinkError::down)?;
    tls::dial(
        &reach,
        Some(pin),
        &json!({ "channel": "objects", "ticket": ticket }),
        DIRECT_DIAL,
        Channel::Objects,
    )
    .map(|opened| opened.stream)
}

/// A temporary listener's objects as an object link (`crate::objects`):
/// its address, the target's fingerprint and the ticket.
pub struct BrokeredLink {
    pub address: String,
    pub pin: String,
    pub ticket: String,
}

impl objects::Link for BrokeredLink {
    fn open(&self) -> Result<Box<dyn Duplex>, objects::Refused> {
        dial_brokered(&self.address, &self.pin, &self.ticket).map_err(|e| objects::Refused {
            code: "offline".into(),
            message: e.reason,
        })
    }
}

/// Reads one JSON line, a byte at a time (what follows is the inner
/// TLS), at most [`MAX_LINE`] bytes.
fn read_json_line(stream: &mut impl Read) -> Result<Value, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) if (line.len() as u64) < MAX_LINE => line.push(byte[0]),
            Ok(_) => return Err("the listener closed the relay".into()),
            Err(e) => return Err(format!("the relay: {e}")),
        }
    }
    serde_json::from_slice(&line).map_err(|e| format!("the relay answered no JSON: {e}"))
}

/// Opens `listener`'s relay with `ticket`, then TLS inside it to the
/// target, pinned to `pin`: a stream to the target's objects.
fn open_relay(listener: &Listener, pin: &str, ticket: &str) -> Result<Box<dyn Duplex>, String> {
    let opened = tls::dial(
        &listener.reach,
        listener.pin.as_deref(),
        &json!({ "channel": "relay", "side": "from", "ticket": ticket }),
        link::CONTROL_TIMEOUT,
        Channel::Objects,
    )
    .map_err(|e| e.reason)?;
    let mut stream = opened.stream;
    let answer = read_json_line(&mut stream)?;
    if answer["ok"] != true {
        return Err(answer["error"]
            .as_str()
            .unwrap_or("the relay refused")
            .to_string());
    }
    let mut inner = tls::client_over(stream, pin, "the relayed node").map_err(|e| e.reason)?;
    write_line(
        &mut inner,
        &json!({ "channel": "objects", "ticket": ticket }),
    )
    .map_err(|e| format!("the relayed node: {e}"))?;
    Ok(inner)
}

// The target's side: calling in, temporary listeners, relays joined.

/// How a node that does not listen calls in ([`call_in`]).
#[derive(Clone, Debug)]
pub struct CallOptions {
    /// The address a temporary listener binds (its port picked).
    pub bind: IpAddr,
    /// The addresses a temporary listener announces, in place of the
    /// one bound (`tls://HOST:PORT`, the port of the one bound unknown:
    /// for a fixed forward, or a test).
    pub advertise: Option<Vec<String>>,
    /// How long a temporary listener and its ticket last.
    pub ttl: Duration,
    /// How long each call in waits for an offer.
    pub wait: Duration,
}

impl Default for CallOptions {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            advertise: None,
            ttl: LINK_TTL,
            wait: WAIT_MAX,
        }
    }
}

/// The calls in running, one thread per listening node: stopped when
/// dropped (each within one wait).
pub struct Caller {
    stop: Arc<AtomicBool>,
    brokers: Vec<String>,
}

impl Caller {
    /// The listening nodes called in at.
    pub fn brokers(&self) -> &[String] {
        &self.brokers
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Calls in at every listening node `vault` knows, each on a thread of
/// its own, answering their offers with `service`: a temporary listener
/// for a node this vault knows, a relay joined.
///
/// # Errors
/// The vault refused, or its certificate cannot be had.
pub fn call_in<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    service: &objects::Service<S>,
    options: &CallOptions,
) -> Result<Caller, String> {
    let own = nodes::identity(vault)?["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let config = tls::server_config(vault).map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let mut brokers = Vec::new();
    for listener in listeners(vault, "")? {
        brokers.push(listener.id.clone());
        let call = Call {
            vault: vault.clone(),
            service: service.clone(),
            config: config.clone(),
            own: own.clone(),
            options: options.clone(),
            stop: stop.clone(),
            listener,
        };
        std::thread::Builder::new()
            .name("helios-node-call-in".into())
            .spawn(move || call.run())
            .map_err(|e| e.to_string())?;
    }
    Ok(Caller { stop, brokers })
}

struct Call<S: Store> {
    vault: Arc<Vault<S>>,
    service: objects::Service<S>,
    config: Arc<ServerConfig>,
    own: String,
    options: CallOptions,
    stop: Arc<AtomicBool>,
    listener: Listener,
}

/// Sleeps `pause`, waking early on `stop`.
fn pause(stop: &AtomicBool, pause: Duration) {
    let until = Instant::now() + pause;
    while !stop.load(Ordering::SeqCst) && Instant::now() < until {
        std::thread::sleep(ACCEPT_POLL.min(until.saturating_duration_since(Instant::now())));
    }
}

/// One request on a control stream kept open.
fn call(
    io: &mut BufReader<Box<dyn Duplex>>,
    method: &str,
    params: &Value,
) -> Result<Value, String> {
    write_line(
        io.get_mut(),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
    )
    .map_err(|e| e.to_string())?;
    let answer = link::read_line(io).map_err(|e| e.to_string())?;
    rpc_result(&answer)
}

impl<S: Store + Send + 'static> Call<S> {
    fn run(self) {
        let mut control: Option<BufReader<Box<dyn Duplex>>> = None;
        let mut backoff = BACKOFF_MIN;
        while !self.stop.load(Ordering::SeqCst) {
            if control.is_none() {
                let opened = link::registry()
                    .driver(&self.listener.reach)
                    .and_then(|driver| driver.open(&self.listener.peer(), Channel::Control));
                match opened {
                    Ok(opened) => control = Some(BufReader::new(opened.stream)),
                    Err(e) => {
                        log::info!(target: "helios::node", "calling in at {}: {}", self.listener.id, e.reason);
                        pause(&self.stop, backoff);
                        backoff = (backoff * 2).min(BACKOFF_MAX);
                        continue;
                    }
                }
            }
            let Some(io) = control.as_mut() else {
                continue;
            };
            let params = json!({
                "token": self.listener.token, "vault_id": self.own,
                "wait_ms": ms(self.options.wait.min(WAIT_MAX)),
            });
            let offers = match call(io, WAIT, &params) {
                Ok(answer) => answer["offers"].as_array().cloned().unwrap_or_default(),
                Err(e) => {
                    log::info!(target: "helios::node", "calling in at {}: {e}", self.listener.id);
                    control = None;
                    pause(&self.stop, backoff);
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            };
            backoff = BACKOFF_MIN;
            for offer in offers {
                match offer["kind"].as_str() {
                    Some("link") => {
                        let answer = self.link_offer(&offer);
                        if let Err(e) = call(io, OFFER, &answer) {
                            log::info!(target: "helios::node", "answering a link offer: {e}");
                            control = None;
                            break;
                        }
                    }
                    Some("relay") => self.join_relay(&offer),
                    other => {
                        log::info!(target: "helios::node", "an offer of no known kind: {other:?}");
                    }
                }
            }
        }
    }

    /// Whether this vault knows the node of vault `vault_id`.
    fn knows(&self, vault_id: &str) -> bool {
        !vault_id.is_empty()
            && self
                .vault
                .known_nodes()
                .unwrap_or_default()
                .iter()
                .any(|(_, doc)| doc["vault_id"] == vault_id)
    }

    /// The answer to a link offer: a temporary listener, or why not.
    fn link_offer(&self, offer: &Value) -> Value {
        let from = offer["from"].as_str().unwrap_or_default();
        let mut answer = json!({
            "token": self.listener.token, "vault_id": self.own, "session": offer["session"],
        });
        if !self.knows(from) {
            answer["refused"] = json!(format!("this node does not know node {from}"));
            return answer;
        }
        match self.temporary() {
            Ok((addr, ticket, expires_at)) => {
                answer["addresses"] = json!(
                    self.options
                        .advertise
                        .clone()
                        .unwrap_or_else(|| vec![format!("tls://{addr}")])
                );
                answer["ticket"] = json!(ticket);
                answer["expires_at"] = json!(expires_at);
            }
            Err(e) => {
                answer["refused"] = json!(format!("it could not open a temporary listener: {e}"));
            }
        }
        answer
    }

    /// Opens a temporary listener: its address, ticket and end (ms). It
    /// closes at its end; a connection taken before goes on.
    fn temporary(&self) -> io::Result<(SocketAddr, String, u64)> {
        let listener = TcpListener::bind((self.options.bind, 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let ticket = new_token();
        let until = Instant::now() + self.options.ttl;
        let expires_at = nodes::now_ms() + ms(self.options.ttl);
        let (service, config, stop, kept) = (
            self.service.clone(),
            self.config.clone(),
            self.stop.clone(),
            ticket.clone(),
        );
        std::thread::Builder::new()
            .name("helios-node-temporary".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) && Instant::now() < until {
                    match listener.accept() {
                        Ok((tcp, _)) => {
                            let (service, config, ticket) =
                                (service.clone(), config.clone(), kept.clone());
                            let _ = std::thread::Builder::new()
                                .name("helios-node-temporary-link".into())
                                .spawn(move || {
                                    if tcp.set_nonblocking(false).is_err()
                                        || tcp.set_read_timeout(Some(objects::IDLE)).is_err()
                                        || tcp.set_write_timeout(Some(objects::IDLE)).is_err()
                                    {
                                        return;
                                    }
                                    if let Ok(stream) = tls::server_over(tcp, config) {
                                        answer_ticketed(stream, &service, &ticket, until);
                                    }
                                });
                        }
                        Err(_) => std::thread::sleep(ACCEPT_POLL),
                    }
                }
                // Dropped here: the port closes.
            })?;
        Ok((addr, ticket, expires_at))
    }

    /// Dials the listener's relay back for `offer`, and answers the
    /// dialing node's objects inside it.
    fn join_relay(&self, offer: &Value) {
        let from = offer["from"].as_str().unwrap_or_default();
        if !self.knows(from) {
            log::info!(target: "helios::node", "a relay offer from node {from}, not known here");
            return;
        }
        let ticket = offer["ticket"].as_str().unwrap_or_default().to_string();
        let line =
            json!({ "channel": "relay", "side": "to", "ticket": ticket, "conn": offer["conn"] });
        let (listener, service, config) = (
            self.listener.clone(),
            self.service.clone(),
            self.config.clone(),
        );
        let _ = std::thread::Builder::new()
            .name("helios-node-relay-join".into())
            .spawn(move || {
                let opened = tls::dial(
                    &listener.reach,
                    listener.pin.as_deref(),
                    &line,
                    link::CONTROL_TIMEOUT,
                    Channel::Objects,
                );
                match opened {
                    Ok(opened) => {
                        if let Ok(stream) = tls::server_over(opened.stream, config) {
                            answer_ticketed(
                                stream,
                                &service,
                                &ticket,
                                Instant::now() + objects::IDLE,
                            );
                        }
                    }
                    Err(e) => {
                        log::info!(target: "helios::node", "joining the relay of {}: {}", listener.id, e.reason);
                    }
                }
            });
    }
}

/// Answers one object request on `stream` when its channel line carries
/// `ticket` before `until`; else refuses it, plainly.
fn answer_ticketed<S: Store, T: Read + Write>(
    mut stream: StreamOwned<ServerConnection, T>,
    service: &objects::Service<S>,
    ticket: &str,
    until: Instant,
) {
    let Some(line) = tls::read_channel_line(&mut stream) else {
        return;
    };
    let presented = line["ticket"].as_str().unwrap_or_default();
    if line["channel"] == "objects" && Instant::now() < until && nodes::same(ticket, presented) {
        service.answer(&mut stream);
    } else {
        log::info!(target: "helios::node", "a link with a wrong or expired ticket was refused");
        // The request read first, so the refusal is not lost to a reset.
        let mut header = Vec::new();
        let _ = BufReader::new(&mut stream)
            .take(MAX_LINE)
            .read_until(b'\n', &mut header);
        let _ = write_line(
            &mut stream,
            &json!({ "ok": false, "code": "ticket",
                     "error": "the link ticket is wrong or expired" }),
        );
    }
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unspecified_host_is_the_one_the_answer_came_from() {
        let peer: SocketAddr = "192.0.2.7:51000".parse().unwrap();
        assert_eq!(
            reachable("tls://0.0.0.0:40001", Some(peer)),
            "tls://192.0.2.7:40001"
        );
        assert_eq!(
            reachable("tls://198.51.100.2:40001", Some(peer)),
            "tls://198.51.100.2:40001"
        );
        assert_eq!(
            reachable("tls://0.0.0.0:40001", None),
            "tls://0.0.0.0:40001"
        );
    }
}
