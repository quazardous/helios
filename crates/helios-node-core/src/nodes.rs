//! The node-to-node link (`docs/design/network-backup.md`, section 11;
//! `docs/design/node-client-split.md`): the other nodes this vault knows,
//! and the link to each, run on the node's own threads.
//!
//! - `nodes.add` (`name`, `reach`, `token`) pairs with a node: it reaches
//!   it, presents the node's pairing token, records the vault id it
//!   answers and keeps the token as the node's secret (in the vault's
//!   `nodes/secrets`, never listed nor replicated).
//! - `nodes.list` lists the known nodes, offline ones included: name,
//!   reach, vault id, version, state, last seen and the supports they
//!   published (none yet).
//! - `nodes.join` (`library_id`) makes this node one of another node's
//!   library, before it has exchanged with any; `nodes.library` shows
//!   this node's library id and documents; `nodes.sync` (`id`) exchanges
//!   the library documents with a known node now (`crate::shared`).
//! - `nodes.remove` (`id`) forgets one, its secret and its tunnel.
//! - `nodes.ping` (`id`) reaches one now: `online`, `state` (`online`,
//!   `offline`, `refused`), `latency_ms`, `version`, `vault_id`, and the
//!   reason when it is not online. A node answering another vault id
//!   than the one recorded is refused.
//! - `nodes.hello` (`token`) is what another node asks this one: it
//!   answers this vault's id and version to the right pairing token only.
//! - `nodes.pairing` answers this node's own vault id and pairing token,
//!   to give once to the node that adds it.
//!
//! A reach over SSH (`helios_inspect::reach`) is linked by a tunnel of
//! the system `ssh`, kept open between calls; a link that fails is closed
//! and opened again on the next ping, so a node that went away is seen
//! offline, then online again once it is back. [`watch`] pings every
//! known node on a period, on a thread of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use helios_inspect::reach::{Reach, Tunnel};
use helios_inspect::transport::{self, Address, new_token};
use helios_vault::{Store, Vault};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};
use crate::{objects, shared};
use helios_vault::ImageId;

/// Pairs with a node and records it.
pub const ADD: &str = "nodes.add";
/// Lists the known nodes.
pub const LIST: &str = "nodes.list";
/// Forgets a known node.
pub const REMOVE: &str = "nodes.remove";
/// Reaches a known node now.
pub const PING: &str = "nodes.ping";
/// Answers another node presenting this node's pairing token.
pub const HELLO: &str = "nodes.hello";
/// This node's vault id and pairing token.
pub const PAIRING: &str = "nodes.pairing";
/// Makes this node one of another node's library.
pub const JOIN: &str = "nodes.join";
/// This node's shared library: its id and documents.
pub const LIBRARY: &str = "nodes.library";
/// Exchanges the library documents with a known node now.
pub const SYNC: &str = "nodes.sync";

/// The commands, in [`specs`]' order.
pub const IDS: &[&str] = &[ADD, LIST, REMOVE, PING, HELLO, PAIRING, JOIN, LIBRARY, SYNC];

/// The format of a known node's document.
pub const FORMAT: u64 = 1;

/// How long a ping waits for an answer, ssh's start included.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Whether `id` is one of the commands run here.
pub fn handles(id: &str) -> bool {
    IDS.contains(&id)
}

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let spec = |id: &str, label: &str| CommandSpec::new(id, label, "Nodes").needs(Need::Vault);
    let id = || {
        (
            "id",
            json!({ "type": "string", "description": "the known node's id" }),
            true,
        )
    };
    let token = |description: &str| {
        (
            "token",
            json!({ "type": "string", "minLength": 1, "description": description }),
            true,
        )
    };
    vec![
        spec(ADD, "Pair with another node and keep it known").params(object(&[
            (
                "name",
                json!({ "type": "string", "minLength": 1, "description": "the node's name, as shown" }),
                true,
            ),
            (
                "reach",
                json!({ "type": "string",
                        "description": "a socket path, or ssh://[user@]host[:port]/path/node.sock" }),
                true,
            ),
            token("the node's pairing token (`nodes.pairing` on that node)"),
        ])),
        spec(LIST, "List the known nodes")
            .params(object(&[]))
            .read_only(),
        spec(REMOVE, "Forget a known node").params(object(&[id()])),
        spec(PING, "Reach a known node now").params(object(&[id()])),
        spec(HELLO, "Answer a paired node")
            .params(object(&[token("this node's pairing token")]))
            .read_only(),
        spec(PAIRING, "Show this node's vault id and pairing token")
            .params(object(&[]))
            .read_only(),
        spec(JOIN, "Make this node one of another node's library").params(object(&[(
            "library_id",
            json!({ "type": "string", "minLength": 1,
                    "description": "the library's id (`nodes.pairing` on one of its nodes)" }),
            true,
        )])),
        spec(LIBRARY, "Show this node's shared library")
            .params(object(&[]))
            .read_only(),
        spec(SYNC, "Exchange the library documents with a known node now")
            .params(object(&[id()])),
    ]
}

/// Runs command `id` (params already checked against its schema) on
/// `vault`.
///
/// # Errors
/// The vault's refusal, an unknown node, or a node that cannot be paired.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    let text = |key: &str| params[key].as_str().unwrap_or_default();
    match id {
        ADD => add(vault, text("name"), text("reach"), text("token")),
        LIST => {
            let nodes: Vec<Value> = vault
                .known_nodes()?
                .into_iter()
                .map(|(id, mut doc)| {
                    doc["id"] = json!(id);
                    doc
                })
                .collect();
            Ok(json!({ "nodes": nodes }))
        }
        REMOVE => {
            let id = text("id");
            if vault.known_node(id)?.is_none() {
                return Err(format!("no known node `{id}`"));
            }
            vault.set_known_node(id, None)?;
            links().close(id);
            links().close_objects(id);
            Ok(json!({ "removed": id }))
        }
        PING => ping(vault, text("id")),
        HELLO => {
            let identity = identity(vault)?;
            if !same(
                identity["pairing"].as_str().unwrap_or_default(),
                text("token"),
            ) {
                return Err("this node is not paired with the token presented".into());
            }
            Ok(json!({
                "vault_id": identity["vault_id"],
                "version": env!("CARGO_PKG_VERSION"),
            }))
        }
        PAIRING => {
            let identity = identity(vault)?;
            Ok(json!({
                "vault_id": identity["vault_id"],
                "token": identity["pairing"],
                "library_id": shared::library_id(vault)?,
            }))
        }
        JOIN => shared::join(vault, text("library_id")),
        LIBRARY => shared::summary(vault),
        SYNC => {
            let synced = shared::sync(vault, text("id"), None)?;
            Ok(json!({
                "id": text("id"),
                "received": synced.received,
                "sent": synced.sent,
                "thumbs": synced.thumbs,
            }))
        }
        other => Err(format!("no command `{other}` here")),
    }
}

/// This vault's identity, minted the first time.
pub(crate) fn identity<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    vault.node_identity(|| json!({ "vault_id": new_token()[..32], "pairing": new_token() }))
}

/// Compares two tokens in a time that does not depend on where they
/// differ.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && !a.is_empty()
        && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn add<S: Store>(vault: &Vault<S>, name: &str, reach: &str, token: &str) -> Result<Value, String> {
    let reach = Reach::parse(reach)?;
    let id = format!("node-{}", &new_token()[..16]);
    let started = Instant::now();
    let answer = links().hello(&id, &reach, token);
    let hello = match answer {
        Ok(hello) => hello,
        Err(failed) => {
            links().close(&id);
            return Err(format!("cannot pair with {reach}: {}", failed.reason()));
        }
    };
    let latency = started.elapsed();
    let vault_id = hello["vault_id"].as_str().unwrap_or_default().to_string();
    let own = identity(vault)?;
    let refuse = |why: String| {
        links().close(&id);
        Err(why)
    };
    if vault_id.is_empty() {
        return refuse(format!("{reach} answered no vault id"));
    }
    if own["vault_id"] == vault_id {
        return refuse(format!("{reach} is this node's own vault"));
    }
    if let Some((known, _)) = vault
        .known_nodes()?
        .into_iter()
        .find(|(_, d)| d["vault_id"] == vault_id)
    {
        return refuse(format!("{reach} is known already, as `{known}`"));
    }
    let at = now_ms();
    let doc = json!({
        "format": FORMAT,
        "name": name,
        "reach": reach.to_string(),
        "vault_id": vault_id,
        "version": hello["version"],
        "added_at": at,
        "last_seen": at,
        "state": "online",
        "latency_ms": latency.as_millis(),
        "supports": [],
    });
    vault.set_node_secret(&id, token)?;
    vault.set_known_node(&id, Some(&doc))?;
    let mut answer = doc;
    answer["id"] = json!(id);
    Ok(answer)
}

/// Pings known node `id`, recording what was found.
fn ping<S: Store>(vault: &Vault<S>, id: &str) -> Result<Value, String> {
    let Some(mut doc) = vault.known_node(id)? else {
        return Err(format!("no known node `{id}`"));
    };
    let reach = Reach::parse(doc["reach"].as_str().unwrap_or_default())?;
    let token = vault.node_secret(id)?.unwrap_or_default();
    let started = Instant::now();
    let found = links().hello(id, &reach, &token);
    let latency = started.elapsed();
    let mut answer = json!({ "id": id });
    match found {
        Ok(hello) if hello["vault_id"] == doc["vault_id"] => {
            doc["state"] = json!("online");
            doc["last_seen"] = json!(now_ms());
            doc["latency_ms"] = json!(latency.as_millis());
            doc["version"] = hello["version"].clone();
            if let Some(fields) = doc.as_object_mut() {
                fields.remove("reason");
            }
            answer["latency_ms"] = json!(latency.as_millis());
            answer["version"] = hello["version"].clone();
            answer["vault_id"] = hello["vault_id"].clone();
        }
        Ok(hello) => {
            links().close(id);
            doc["state"] = json!("refused");
            doc["reason"] = json!(format!(
                "it answers vault {}, not the vault {} it was paired with",
                hello["vault_id"].as_str().unwrap_or("?"),
                doc["vault_id"].as_str().unwrap_or("?"),
            ));
            answer["vault_id"] = hello["vault_id"].clone();
        }
        Err(failed) => {
            links().close(id);
            doc["state"] = json!(failed.state());
            doc["reason"] = json!(failed.reason());
        }
    }
    vault.set_known_node(id, Some(&doc))?;
    shared::follow_link(
        vault,
        doc["vault_id"].as_str().unwrap_or_default(),
        doc["state"] == "online",
    )?;
    answer["online"] = json!(doc["state"] == "online");
    answer["state"] = doc["state"].clone();
    answer["last_seen"] = doc["last_seen"].clone();
    if let Some(reason) = doc.get("reason") {
        answer["reason"] = reason.clone();
    }
    Ok(answer)
}

/// A copy a remote node made and verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    /// The object's hash.
    pub hash: ImageId,
    /// The remote's support holding it.
    pub support: String,
    /// Its path on that support.
    pub path: PathBuf,
    /// Whether the remote held it already (nothing was sent).
    pub already: bool,
    /// The bytes sent: less than the file's size when a cut put resumed.
    pub sent: u64,
}

/// The known node `remote`'s reach and pairing token.
fn remote_of<S: Store>(vault: &Vault<S>, remote: &str) -> Result<(Reach, String), String> {
    let doc = vault
        .known_node(remote)?
        .ok_or_else(|| format!("no known node `{remote}`"))?;
    let reach = Reach::parse(doc["reach"].as_str().unwrap_or_default())?;
    let token = vault
        .node_secret(remote)?
        .ok_or_else(|| format!("node `{remote}` was never paired"))?;
    Ok((reach, token))
}

/// The known node `remote`'s object service, as reached from here, and
/// its pairing token.
pub(crate) fn object_link<S: Store>(
    vault: &Vault<S>,
    remote: &str,
) -> Result<(objects::UnixLink, String), String> {
    let (reach, token) = remote_of(vault, remote)?;
    let socket = links().objects(remote, &reach).map_err(|f| f.reason())?;
    Ok((objects::UnixLink(socket), token))
}

/// Notes that known node `id` could not be reached over its object
/// link: offline, its files offline here until it is reached again.
pub(crate) fn link_down<S: Store>(vault: &Vault<S>, id: &str) -> Result<(), String> {
    let Some(mut doc) = vault.known_node(id)? else {
        return Ok(());
    };
    if doc["state"] == "online" {
        doc["state"] = json!("offline");
        doc["reason"] = json!("its object link is cut");
        vault.set_known_node(id, Some(&doc))?;
    }
    shared::follow_link(vault, doc["vault_id"].as_str().unwrap_or_default(), false).map(drop)
}

/// Notes that known node `id` answered over its object link: online,
/// its files present here.
pub(crate) fn link_up<S: Store>(vault: &Vault<S>, id: &str) -> Result<(), String> {
    let Some(mut doc) = vault.known_node(id)? else {
        return Ok(());
    };
    if doc["state"] != "online" {
        doc["state"] = json!("online");
        if let Some(fields) = doc.as_object_mut() {
            fields.remove("reason");
        }
    }
    doc["last_seen"] = json!(now_ms());
    vault.set_known_node(id, Some(&doc))?;
    shared::follow_link(vault, doc["vault_id"].as_str().unwrap_or_default(), true).map(drop)
}

/// Closes `remote`'s object tunnel when `refused` says it is gone, so the
/// next call opens it again.
pub(crate) fn object_link_failed(remote: &str, refused: &objects::Refused) {
    if refused.code == "offline" {
        links().close_objects(remote);
    }
}

/// Sends `file` to the known node `remote`, as a copy on its support
/// `support` at `path` (`Helios Backup/<path in library>`): the copy it
/// verified and recorded, or the one it held already. A put cut earlier
/// resumes from what the remote's part file holds.
///
/// # Errors
/// The node cannot be reached or refused (its code and message).
pub fn push<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    support: &str,
    path: &Path,
    file: &Path,
) -> Result<Copy, String> {
    let hash = helios_library::import::hash_file(file)?;
    let (reach, token) = remote_of(vault, remote)?;
    let socket = objects::UnixLink(links().objects(remote, &reach).map_err(|f| f.reason())?);
    let refused = |e: objects::Refused| {
        if e.code == "offline" {
            links().close_objects(remote);
        }
        format!("{remote}: {e}")
    };
    let have = objects::have(&socket, &token, &[hash], Some(support)).map_err(refused)?;
    let offset = have["partial"][hash.hex()].as_u64().unwrap_or(0);
    let path_text = path.to_string_lossy();
    let put = objects::Put {
        token: &token,
        hash,
        support,
        path: &path_text,
        offset,
    };
    let done = objects::put(&socket, &put, file).map_err(refused)?;
    let already = done["already"] == json!(true);
    let size = std::fs::metadata(file).map_or(0, |m| m.len());
    let location = &done["location"];
    Ok(Copy {
        hash,
        support: location["support"].as_str().unwrap_or(support).to_string(),
        path: location["path"]
            .as_str()
            .map_or_else(|| path.to_path_buf(), PathBuf::from),
        already,
        sent: if already {
            0
        } else {
            size.saturating_sub(offset)
        },
    })
}

/// Reads the object `hash` from the known node `remote` into the part
/// file `part`, resuming from what it holds, and checks its hash: the
/// object's size.
///
/// # Errors
/// The node cannot be reached, refused, the link was cut (the part keeps
/// what came), or the bytes do not match the hash (the part is removed).
pub fn fetch<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    hash: &ImageId,
    part: &Path,
) -> Result<u64, String> {
    fetch_with(vault, remote, hash, part, &mut |_| {})
}

/// A file written to, counting what it has: the bytes held so far, told
/// to `progress` after each write.
struct Counting<'a, W> {
    to: W,
    held: u64,
    progress: &'a mut dyn FnMut(u64),
}

impl<W: std::io::Write> std::io::Write for Counting<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(buf)?;
        self.held += n as u64;
        (self.progress)(self.held);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

/// [`fetch`], telling `progress` the bytes the part holds as they come.
///
/// # Errors
/// As [`fetch`].
pub fn fetch_with<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    hash: &ImageId,
    part: &Path,
    progress: &mut dyn FnMut(u64),
) -> Result<u64, String> {
    let (reach, token) = remote_of(vault, remote)?;
    let socket = objects::UnixLink(links().objects(remote, &reach).map_err(|f| f.reason())?);
    let mut to = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(part)
        .map_err(|e| format!("{}: {e}", part.display()))?;
    let offset = to.metadata().map_or(0, |m| m.len());
    let mut counting = Counting {
        to: &mut to,
        held: offset,
        progress,
    };
    let size = objects::get(&socket, &token, hash, offset, &mut counting).map_err(|e| {
        if e.code == "offline" {
            links().close_objects(remote);
        }
        format!("{remote}: {e}")
    })?;
    to.sync_all().map_err(|e| e.to_string())?;
    drop(to);
    if helios_library::import::hash_file(part)? != *hash {
        let _ = std::fs::remove_file(part);
        return Err(format!(
            "{remote}: the bytes received do not hash to {}: the part was removed",
            hash.hex()
        ));
    }
    Ok(size)
}

/// Pings every known node every `every`, on a thread of its own, until
/// the vault is dropped; with each node found online, exchanges the
/// library documents (`shared::sync`) and fetches its photos' thumbnails
/// into `thumbs`, when given. Before each round, the thumbnails of the
/// photos this node imported since are rendered into its own cache
/// (`thumbs`' parent) and published (`shared::render_thumbnails`).
pub fn watch<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    every: Duration,
    thumbs: Option<PathBuf>,
) {
    let vault: Weak<Vault<S>> = Arc::downgrade(vault);
    std::thread::Builder::new()
        .name("helios-node-links".into())
        .spawn(move || {
            // This node's own thumbnail cache, beside the one of the nodes'.
            let mut own: Option<helios_thumbs::ThumbCache> = None;
            loop {
                std::thread::sleep(every);
                let Some(vault) = vault.upgrade() else { return };
                // Its photos imported since the last round get their
                // thumbnails, published before the exchange.
                if let Some(cache) = thumbs.as_deref().and_then(Path::parent) {
                    if own.is_none() {
                        own = helios_thumbs::ThumbCache::open(cache, helios_thumbs::DEFAULT_LIMIT)
                            .map_err(|e| log::warn!(target: "helios::node", "no thumbnails: {e}"))
                            .ok();
                    }
                    if let Some(own) = &own
                        && let Err(e) = shared::render_thumbnails(&vault, own)
                    {
                        log::warn!(target: "helios::node", "thumbnails: {e}");
                    }
                }
                let ids: Vec<String> = vault
                    .known_nodes()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                for id in ids {
                    match ping(&vault, &id) {
                        Ok(answer) if answer["online"] == json!(true) => {
                            if let Err(e) = shared::sync(&vault, &id, thumbs.as_deref()) {
                                log::warn!(target: "helios::node", "library with node {id}: {e}");
                            }
                        }
                        Ok(_) => {}
                        Err(e) => log::warn!(target: "helios::node", "pinging node {id}: {e}"),
                    }
                }
            }
        })
        .map_or_else(
            |e| log::warn!(target: "helios::node", "no link watch: {e}"),
            drop,
        );
}

/// Why a node did not answer.
enum Failed {
    /// Not reached: ssh failed, the socket is not there, no answer.
    Offline(String),
    /// Reached, and it refused (the wrong token, an older node).
    Refused(String),
}

impl Failed {
    fn state(&self) -> &'static str {
        match self {
            Failed::Offline(_) => "offline",
            Failed::Refused(_) => "refused",
        }
    }

    fn reason(&self) -> String {
        match self {
            Failed::Offline(why) => format!("offline: {why}"),
            Failed::Refused(why) => format!("refused: {why}"),
        }
    }
}

/// The open links, by known node id: one process holds one vault.
struct Links {
    tunnels: Mutex<HashMap<String, Tunnel>>,
    dir: PathBuf,
}

fn links() -> &'static Links {
    static LINKS: OnceLock<Links> = OnceLock::new();
    LINKS.get_or_init(|| Links {
        tunnels: Mutex::new(HashMap::new()),
        dir: std::env::temp_dir().join(format!("helios-links-{}", std::process::id())),
    })
}

impl Links {
    /// Where `reach` is reached from here: its socket, or the tunnel's,
    /// opened when there is none or it ended.
    fn socket(&self, id: &str, reach: &Reach) -> Result<PathBuf, Failed> {
        if let Reach::Local(path) = reach {
            return Ok(path.clone());
        }
        let mut tunnels = self.tunnels.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tunnel) = tunnels.get_mut(id) {
            if tunnel.alive() {
                return Ok(tunnel.here().to_path_buf());
            }
            tunnels.remove(id);
        }
        private_dir(&self.dir).map_err(|e| Failed::Offline(e.to_string()))?;
        let tunnel = Tunnel::open(reach, &self.dir.join(format!("{id}.sock")), TIMEOUT)
            .map_err(|e| Failed::Offline(e.to_string()))?;
        let here = tunnel.here().to_path_buf();
        tunnels.insert(id.to_string(), tunnel);
        Ok(here)
    }

    /// Where `reach`'s object socket is reached from here
    /// (`objects::socket_of`), through a tunnel of its own over SSH.
    fn objects(&self, id: &str, reach: &Reach) -> Result<PathBuf, Failed> {
        let objects = match reach {
            Reach::Local(path) => Reach::Local(objects::socket_of(path)),
            Reach::Ssh {
                user,
                host,
                port,
                socket,
            } => Reach::Ssh {
                user: user.clone(),
                host: host.clone(),
                port: *port,
                socket: objects::socket_of(socket),
            },
        };
        self.socket(&format!("{id}.objects"), &objects)
    }

    fn close_objects(&self, id: &str) {
        self.close(&format!("{id}.objects"));
    }

    fn close(&self, id: &str) {
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }

    /// Asks the node at `reach` its `nodes.hello` with `token`.
    fn hello(&self, id: &str, reach: &Reach, token: &str) -> Result<Value, Failed> {
        let socket = self.socket(id, reach)?;
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": HELLO,
            "params": { "token": token, "_meta": { "origin": "remote:node" } },
        });
        let answer = transport::request_within(&Address::Unix(socket), &request, TIMEOUT)
            .map_err(|e| Failed::Offline(e.to_string()))?;
        if let Some(error) = answer.get("error") {
            return Err(Failed::Refused(
                error["message"].as_str().unwrap_or("refused").to_string(),
            ));
        }
        Ok(answer["result"].clone())
    }
}

/// Makes `dir`, readable by this user only.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::validate;
    use helios_vault::MemoryStore;

    #[test]
    fn every_nodes_command_is_declared_once_with_a_schema_its_example_fits() {
        let ids: Vec<String> = specs().iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, IDS);
        let examples = [
            json!({ "name": "nas", "reach": "ssh://nas/srv/node.sock", "token": "t" }),
            json!({}),
            json!({ "id": "node-1" }),
            json!({ "id": "node-1" }),
            json!({ "token": "t" }),
            json!({}),
            json!({ "library_id": "lib" }),
            json!({}),
            json!({ "id": "node-1" }),
        ];
        for (spec, example) in specs().iter().zip(examples) {
            validate(&spec.params, &example)
                .unwrap_or_else(|e| panic!("{}: its example does not fit: {e}", spec.id));
        }
    }

    #[test]
    fn hello_answers_the_pairing_token_only() {
        let vault = Vault::new(MemoryStore::default());
        let pairing = run(&vault, PAIRING, &json!({})).unwrap();
        let token = pairing["token"].as_str().unwrap();
        let hello = run(&vault, HELLO, &json!({ "token": token })).unwrap();
        assert_eq!(hello["vault_id"], pairing["vault_id"]);
        assert!(run(&vault, HELLO, &json!({ "token": "wrong" })).is_err());
        assert!(run(&vault, HELLO, &json!({ "token": "" })).is_err());
        assert_eq!(
            run(&vault, PAIRING, &json!({})).unwrap(),
            pairing,
            "minted once"
        );
    }

    #[test]
    fn a_node_that_cannot_be_reached_is_not_added() {
        let vault = Vault::new(MemoryStore::default());
        let err = run(
            &vault,
            ADD,
            &json!({ "name": "nas", "reach": "/nonexistent/helios/node.sock", "token": "t" }),
        )
        .unwrap_err();
        assert!(err.contains("offline"), "{err}");
        assert!(
            run(&vault, LIST, &json!({})).unwrap()["nodes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
