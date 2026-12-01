//! Enrolment by a one-time file (`docs/design/network-backup.md`,
//! section 11, "Enrolment"), and the `listen` role of a node.
//!
//! **On the listening node**, `nodes.enrolment.create` (`out`, `valid_s`?,
//! `uses`?, `name`?, `addresses`?), or `helios-node --vault FILE enrol
//! --out FILE`, writes a JSON file readable by its user only
//! ([`FILE_FORMAT`], [`FILE_VERSION`]): the node's name and vault id, the
//! addresses it listens on, its TLS certificate fingerprint, a random
//! enrolment token, the expiry and the number of uses (1 by default). The
//! node keeps the token's SHA-256 alone (`nodes/enrolments`), with the
//! uses left and the file's path; the token is never printed, logged nor
//! answered by the command.
//!
//! **On the PC**, `nodes.add {enrol: PATH}` ([`add_enrolled`]) reads the
//! file, dials its addresses over TLS with the file's fingerprint pinned,
//! so the token never reaches a node presenting another certificate, and
//! presents the token (`nodes.enrol`, answered on the control channel
//! next to `nodes.hello`). The listener checks it, joins the PC's library
//! and consumes one use; at 0 it deletes its copy of the file. The PC
//! records the node (pinned, with the node's pairing token as its
//! secret), then deletes the file it was given when it lies in the temp
//! folder, and otherwise answers its path (`file.left`) so the GUI can
//! offer to delete it.
//!
//! Each refusal says why: the file expired, the token was used already,
//! the fingerprint does not match, the node belongs to another library
//! already, or the file's format version is unknown.
//!
//! **Library membership** is the shared library's (`crate::shared`):
//! the PC sends [`shared::library_id`], and the listener
//! [`shared::join`]s it, unless it belongs to another library already
//! ([`shared::belongs`]: it joined one, enrolled with one, or exchanged)
//! or knows other nodes. Its answer names its library, as
//! `nodes.pairing` does.
//!
//! **The `listen` role** is separate from enrolment: enrolling gives no
//! role. Each node's option is kept on its record (`listen`, for a known
//! node) and in `nodes/self` (key `listen`, for this node), seeded from
//! the `--listen` the node starts with ([`seed_listen`]), and set with
//! `nodes.listen.set {node, on}` (`node`: `self` or a known node's id).
//! Starting or stopping the listener when the option changes is not done
//! here: the node reads it at start.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use helios_inspect::reach::Reach;
use helios_inspect::transport::new_token;
use helios_vault::nodes::LISTEN_KEY;
use helios_vault::{Store, Vault};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::commands::{CommandSpec, Need, object};
use crate::link::{self, Channel, LinkState, Peer};
use crate::shared;

/// Writes an enrolment file.
pub const CREATE: &str = "nodes.enrolment.create";
/// Answers a node presenting an enrolment token.
pub const ENROL: &str = "nodes.enrol";
/// Sets a node's `listen` role option.
pub const LISTEN_SET: &str = "nodes.listen.set";

/// The commands, in [`specs`]' order.
pub const IDS: &[&str] = &[CREATE, ENROL, LISTEN_SET];

/// What an enrolment file says it is (`format`).
pub const FILE_FORMAT: &str = "helios-enrolment";
/// The enrolment file's format version this Helios reads and writes.
pub const FILE_VERSION: u64 = 1;
/// How long a file is valid when not said: 24 hours.
pub const DEFAULT_VALID_S: u64 = 24 * 3600;

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let spec = |id: &str, label: &str| CommandSpec::new(id, label, "Nodes").needs(Need::Vault);
    vec![
        spec(CREATE, "Write a one-time enrolment file for this node").params(object(&[
            (
                "out",
                json!({ "type": "string", "minLength": 1,
                        "description": "the file to write (readable by its user only)" }),
                true,
            ),
            (
                "valid_s",
                json!({ "type": "integer", "minimum": 1,
                        "description": "seconds the file is valid (24 hours when not given)" }),
                false,
            ),
            (
                "uses",
                json!({ "type": "integer", "minimum": 1,
                        "description": "how many nodes may enrol with it (1 when not given)" }),
                false,
            ),
            (
                "name",
                json!({ "type": "string", "minLength": 1,
                        "description": "this node's name, as the other node shows it \
                                        (the host name when not given)" }),
                false,
            ),
            (
                "addresses",
                json!({ "type": "array", "items": { "type": "string" },
                        "description": "the tls://host:port addresses to dial \
                                        (the ones this node listens on when not given)" }),
                false,
            ),
        ])),
        spec(ENROL, "Answer a node presenting an enrolment token").params(object(&[
            (
                "token",
                json!({ "type": "string", "minLength": 1, "description": "the enrolment token" }),
                true,
            ),
            (
                "library_id",
                json!({ "type": "string", "minLength": 1,
                        "description": "the library of the node enrolling" }),
                true,
            ),
            (
                "vault_id",
                json!({ "type": "string", "description": "the vault of the node enrolling" }),
                false,
            ),
            (
                "name",
                json!({ "type": "string", "description": "the name of the node enrolling" }),
                false,
            ),
            (
                "fingerprint",
                json!({ "type": "string",
                        "description": "the certificate fingerprint of the node enrolling, \
                                        pinned in the library's membership" }),
                false,
            ),
            (
                "addresses",
                json!({ "type": "array", "items": { "type": "string" },
                        "description": "the tls://host:port addresses the node enrolling \
                                        listens on" }),
                false,
            ),
            (
                "fresh",
                json!({ "type": "boolean",
                        "description": "the node enrolling belongs to no library yet: it \
                                        joins this node's when this node belongs to one" }),
                false,
            ),
        ])),
        spec(LISTEN_SET, "Set whether a node listens for other nodes").params(object(&[
            (
                "node",
                json!({ "type": "string", "minLength": 1,
                        "description": "`self`, or a known node's id" }),
                true,
            ),
            ("on", json!({ "type": "boolean" }), true),
        ])),
    ]
}

/// Runs command `id` (params already checked) on `vault`.
///
/// # Errors
/// The refusal's reason.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    match id {
        CREATE => create(
            vault,
            &Create {
                out: PathBuf::from(params["out"].as_str().unwrap_or_default()),
                valid_s: params["valid_s"].as_u64().unwrap_or(DEFAULT_VALID_S),
                uses: params["uses"].as_u64().unwrap_or(1),
                name: params["name"].as_str().map(str::to_string),
                addresses: params["addresses"].as_array().map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                }),
            },
        ),
        ENROL => answer(vault, params),
        LISTEN_SET => set_listen(
            vault,
            params["node"].as_str().unwrap_or_default(),
            params["on"].as_bool().unwrap_or(false),
        ),
        other => Err(format!("no command `{other}` here")),
    }
}

/// What an enrolment file is made of.
#[derive(Clone, Debug)]
pub struct Create {
    /// The file to write.
    pub out: PathBuf,
    /// Seconds it is valid.
    pub valid_s: u64,
    /// How many nodes may enrol with it.
    pub uses: u64,
    /// This node's name (the host name when `None`).
    pub name: Option<String>,
    /// The addresses to dial (this node's `listen` ones when `None`).
    pub addresses: Option<Vec<String>>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn hash_of(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().fold(String::with_capacity(64), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// This machine's host name, or `helios-node`.
fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "helios-node".into())
}

/// Parses a validity: `90s`, `30m`, `24h`, `7d` or plain seconds.
///
/// # Errors
/// Anything else, or zero.
pub fn parse_valid(text: &str) -> Result<u64, String> {
    let (number, unit) = match text.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (&text[..i], c),
        _ => (text, 's'),
    };
    let factor = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return Err(format!("`{text}`: a validity is 90s, 30m, 24h or 7d")),
    };
    number
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .map(|n| n.saturating_mul(factor))
        .ok_or_else(|| format!("`{text}`: a validity is 90s, 30m, 24h or 7d"))
}

/// Writes an enrolment file: what it says, without its token.
///
/// # Errors
/// No address to give, or the file cannot be written (one there already
/// is not replaced).
pub fn create<S: Store>(vault: &Vault<S>, create: &Create) -> Result<Value, String> {
    let addresses = match &create.addresses {
        Some(given) => given.clone(),
        None => listen_of(vault)?["addresses"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    };
    if addresses.is_empty() {
        return Err(
            "this node gives no address to dial: start it with --listen tls://ADDRESS:PORT \
             or give the addresses"
                .into(),
        );
    }
    for address in &addresses {
        match Reach::parse(address)? {
            Reach::Tls { .. } => {}
            _ => {
                return Err(format!(
                    "`{address}`: an enrolment address is tls://host:port"
                ));
            }
        }
    }
    let identity = crate::nodes::identity(vault)?;
    let fingerprint = crate::tls::certificate(vault)?.fingerprint;
    let token = format!("{}{}", new_token(), new_token());
    let at = now_ms();
    let expires_at = at.saturating_add(create.valid_s.saturating_mul(1000));
    let name = create.name.clone().unwrap_or_else(host_name);
    let mut file = json!({
        "format": FILE_FORMAT,
        "version": FILE_VERSION,
        "name": name,
        "vault_id": identity["vault_id"],
        "addresses": addresses,
        "fingerprint": fingerprint,
        "expires_at": expires_at,
        "uses": create.uses,
    });
    let mut text = serde_json::to_vec_pretty(&{
        let mut with = file.clone();
        with["token"] = json!(token);
        with
    })
    .map_err(|e| e.to_string())?;
    text.push(b'\n');
    write_private(&create.out, &text)?;
    let path = std::fs::canonicalize(&create.out).unwrap_or_else(|_| create.out.clone());
    vault.update_enrolment(&hash_of(&token), |_| {
        Ok((
            Some(json!({
                "created_at": at,
                "expires_at": expires_at,
                "uses": create.uses,
                "uses_left": create.uses,
                "file": path.to_string_lossy(),
                "used_by": [],
            })),
            (),
        ))
    })?;
    file["path"] = json!(path.to_string_lossy());
    Ok(file)
}

/// Writes `bytes` to a new file only its user can read.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    // TODO: restrict the file to its user with an ACL on Windows.
    let mut file = options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The listening side: checks the token presented, joins the library of
/// the node enrolling, consumes one use. Answers this node's vault id,
/// version, pairing token (the secret the other node keeps) and `listen`
/// option.
fn answer<S: Store>(vault: &Vault<S>, params: &Value) -> Result<Value, String> {
    let token = params["token"].as_str().unwrap_or_default();
    let library = params["library_id"].as_str().unwrap_or_default();
    let by = params["vault_id"].as_str().unwrap_or_default().to_string();
    let hash = hash_of(token);
    let usable = |doc: &Option<Value>| -> Result<(), String> {
        let Some(doc) = doc else {
            return Err("this enrolment token is unknown to this node".into());
        };
        if doc["uses_left"].as_u64().unwrap_or(0) == 0 {
            return Err("this enrolment token was used already".into());
        }
        if doc["expires_at"].as_u64().unwrap_or(0) <= now_ms() {
            return Err("this enrolment file expired".into());
        }
        Ok(())
    };
    usable(&vault.enrolment(&hash)?)?;
    let before = shared::library_id(vault)?;
    join_on_enrolment(vault, library, params["fresh"] == true)?;
    if shared::library_id(vault)? != before {
        // Joined the library of the node enrolling: its root is the one
        // that node names (`crate::members::root`).
        crate::members::pin_root(vault, &params["root"])?;
    }
    let (left, file) = vault.update_enrolment(&hash, |doc| {
        usable(&doc)?;
        let mut doc = doc.unwrap_or_default();
        let left = doc["uses_left"].as_u64().unwrap_or(1) - 1;
        doc["uses_left"] = json!(left);
        if let Some(used) = doc["used_by"].as_array_mut() {
            used.push(json!(by));
        }
        let file = doc["file"].as_str().map(PathBuf::from);
        Ok((Some(doc), (left, file)))
    })?;
    if left == 0
        && let Some(file) = file
    {
        // Consumed: the listener's copy of the file goes.
        let _ = std::fs::remove_file(file);
    }
    log::info!(target: "helios::node", "a node enrolled (vault {by}); uses left: {left}");
    // Joined once: the node enrolling is a member of the library, its
    // certificate pinned there, and every member learns it by the
    // exchange (`crate::members`).
    let identity = crate::nodes::identity(vault)?;
    let addresses: Vec<String> = params["addresses"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    crate::members::record_self(vault, &host_name())?;
    let fingerprint = params["fingerprint"].as_str().unwrap_or_default();
    crate::members::record(
        vault,
        &by,
        params["name"].as_str().unwrap_or_default(),
        fingerprint,
        &addresses,
        identity["vault_id"].as_str().unwrap_or_default(),
    )?;
    // A member admits the node enrolling with it: a record it signs
    // (`crate::members`). A node that is none yet (it joins the library
    // of the node enrolling) is admitted by that node instead.
    crate::members::admit(vault, &by, fingerprint)?;
    crate::members::settle(vault)?;
    Ok(json!({
        "vault_id": identity["vault_id"],
        "version": env!("CARGO_PKG_VERSION"),
        "pairing": identity["pairing"],
        "listen": listen_of(vault)?["on"],
        "library_id": shared::library_id(vault)?,
        "root": crate::members::root_claim(vault)?,
    }))
}

/// The PC's side of `nodes.add {enrol}`: reads the enrolment file at
/// `path`, enrols with the node it names and records it. With
/// `exchange`, the first library exchange runs at once too; without, it
/// is left to the caller (`nodes.sync`), the answer's `exchanged: false`.
///
/// # Errors
/// The file cannot be read, is of an unknown version, expired, or every
/// address refused or could not be reached (each reason given).
pub fn add_enrolled<S: Store>(
    vault: &Vault<S>,
    path: &Path,
    exchange: bool,
) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{}: not an enrolment file: {e}", path.display()))?;
    if file["format"] != FILE_FORMAT {
        return Err(format!("{}: not an enrolment file", path.display()));
    }
    let version = file["version"].as_u64().unwrap_or(0);
    if version != FILE_VERSION {
        return Err(format!(
            "the enrolment file's format version {version} is unknown: this Helios reads \
             version {FILE_VERSION}"
        ));
    }
    if file["expires_at"].as_u64().unwrap_or(0) <= now_ms() {
        return Err("the enrolment file expired: make a new one on the node".into());
    }
    let text_of = |key: &str| file[key].as_str().unwrap_or_default();
    let (name, vault_id, fingerprint, token) = (
        text_of("name"),
        text_of("vault_id"),
        text_of("fingerprint"),
        text_of("token"),
    );
    if token.is_empty() || fingerprint.len() != 64 || vault_id.is_empty() {
        return Err(format!("{}: an incomplete enrolment file", path.display()));
    }
    if crate::nodes::identity(vault)?["vault_id"] == vault_id {
        return Err("the enrolment file is this node's own".into());
    }
    if let Some((known, _)) = vault
        .known_nodes()?
        .into_iter()
        .find(|(_, d)| d["vault_id"] == vault_id)
    {
        return Err(format!("{name} is known already, as `{known}`"));
    }
    // A node of no library yet joins the node's library when that one
    // belongs to one: joining the library through any of its members.
    let fresh = !shared::belongs(vault)? && vault.known_nodes()?.is_empty();
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": ENROL,
        "params": {
            "token": token,
            "library_id": shared::library_id(vault)?,
            "vault_id": crate::nodes::identity(vault)?["vault_id"],
            "name": host_name(),
            "fingerprint": crate::tls::certificate(vault)?.fingerprint,
            "addresses": crate::members::own_addresses(vault)?,
            "fresh": fresh,
            "root": crate::members::root_claim(vault)?,
            "_meta": { "origin": "remote:node" },
        },
    });
    let mut reasons = Vec::new();
    let addresses: Vec<&str> = file["addresses"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for address in addresses {
        let reach = match Reach::parse(address) {
            Ok(reach @ Reach::Tls { .. }) => reach,
            Ok(_) => {
                reasons.push(format!("{address}: not a tls:// address"));
                continue;
            }
            Err(e) => {
                reasons.push(e);
                continue;
            }
        };
        let id = format!("node-{}", &new_token()[..16]);
        let peer = Peer {
            id: &id,
            reach: &reach,
            pin: Some(fingerprint),
            client: None,
        };
        let started = Instant::now();
        // The pin is checked in the handshake: the token is sent only to
        // the certificate the file names.
        let opened = link::registry()
            .driver(&reach)
            .and_then(|driver| driver.open(&peer, Channel::Control));
        link::registry().close(&id);
        let opened = match opened {
            Ok(opened) => opened,
            Err(e) if e.state == LinkState::Refused => {
                return Err(format!(
                    "{reach}: the certificate does not match the enrolment file's \
                     fingerprint, nothing was sent: {}",
                    e.reason
                ));
            }
            Err(e) => {
                reasons.push(format!("{reach}: offline: {}", e.reason));
                continue;
            }
        };
        let answer = match link::request(opened.stream, &request) {
            Ok(answer) => answer,
            Err(e) => {
                reasons.push(format!("{reach}: offline: {e}"));
                continue;
            }
        };
        if let Some(error) = answer.get("error") {
            return Err(format!(
                "{name} refused the enrolment: {}",
                error["message"].as_str().unwrap_or("refused")
            ));
        }
        let result = &answer["result"];
        if result["vault_id"] != vault_id {
            return Err(format!(
                "{reach} answers vault {}, not the vault {vault_id} the file names",
                result["vault_id"].as_str().unwrap_or("?")
            ));
        }
        let pairing = result["pairing"].as_str().unwrap_or_default();
        let theirs = result["library_id"].as_str().unwrap_or_default();
        if fresh && !theirs.is_empty() && theirs != shared::library_id(vault)? {
            shared::join(vault, theirs)?;
            crate::members::pin_root(vault, &result["root"])?;
        }
        let at = crate::nodes::now_ms();
        let doc = json!({
            "format": crate::nodes::FORMAT,
            "name": name,
            "reach": reach.to_string(),
            "vault_id": vault_id,
            "version": result["version"],
            "added_at": at,
            "last_seen": at,
            "state": "online",
            "latency_ms": started.elapsed().as_millis(),
            "supports": [],
            "fingerprint": fingerprint,
            "listen": result["listen"].as_bool().unwrap_or(false),
            "library_id": result["library_id"],
            "enrolled": true,
        });
        vault.set_node_secret(&id, pairing)?;
        vault.set_known_node(&id, Some(&doc))?;
        crate::members::record_self(vault, &host_name())?;
        crate::members::record(
            vault,
            vault_id,
            name,
            fingerprint,
            &[reach.to_string()],
            crate::nodes::identity(vault)?["vault_id"]
                .as_str()
                .unwrap_or_default(),
        )?;
        // The node enrolled joined this node's library: this node admits
        // it, and hands it the records at once, so it can admit others
        // in turn (`crate::members`).
        let admitted = crate::members::admit(vault, vault_id, fingerprint)?;
        let exchanged = admitted
            && exchange
            && shared::sync(vault, &id, None)
                .inspect_err(|e| {
                    log::warn!(
                        target: "helios::node",
                        "the admission of {vault_id} waits for the next exchange: {e}"
                    );
                })
                .is_ok();
        let mut answer = doc;
        answer["id"] = json!(id);
        answer["exchanged"] = json!(exchanged);
        answer["file"] = if in_temp(path) && std::fs::remove_file(path).is_ok() {
            json!({ "deleted": true })
        } else {
            json!({ "deleted": false, "left": path.to_string_lossy() })
        };
        return Ok(answer);
    }
    if reasons.is_empty() {
        reasons.push("the enrolment file gives no address".into());
    }
    Err(format!("cannot enrol with {name}: {}", reasons.join("; ")))
}

/// Whether `path` lies in the system's temp folder.
fn in_temp(path: &Path) -> bool {
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
    std::fs::canonicalize(path).is_ok_and(|p| p.starts_with(&temp))
}

/// The listener joins `library`, the library of the node enrolling, or
/// keeps its own when the node enrolling is `fresh` (of no library yet:
/// it joins this node's). Refused when both belong to a library already
/// (one joined or enrolled with one, exchanged, or knows other nodes).
fn join_on_enrolment<S: Store>(vault: &Vault<S>, library: &str, fresh: bool) -> Result<(), String> {
    if library.trim().is_empty() {
        return Err("no library to join".into());
    }
    let current = shared::library_id(vault)?;
    if current == library {
        return Ok(());
    }
    let belongs = shared::belongs(vault)? || !vault.known_nodes()?.is_empty();
    if belongs && fresh {
        return Ok(());
    }
    if belongs {
        return Err(format!(
            "this node belongs to another library already ({current})"
        ));
    }
    shared::join(vault, library).map(|_| ())
}

/// This node's `listen` option: `on`, `addresses`.
///
/// # Errors
/// The vault's.
pub fn listen_of<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    Ok(vault
        .node_self(LISTEN_KEY)?
        .unwrap_or_else(|| json!({ "on": false, "addresses": [] })))
}

/// Seeds this node's `listen` option from the address it starts
/// listening on: the address is recorded (an unspecified IP as the host
/// name), and the option turned on the first time only, so a later
/// `nodes.listen.set` stays.
///
/// # Errors
/// The vault's.
pub fn seed_listen<S: Store>(vault: &Vault<S>, addr: std::net::SocketAddr) -> Result<(), String> {
    let address = if addr.ip().is_unspecified() {
        format!("tls://{}:{}", host_name(), addr.port())
    } else {
        format!("tls://{addr}")
    };
    let kept = vault.node_self(LISTEN_KEY)?;
    let mut doc = kept.clone().unwrap_or_else(|| json!({ "on": true }));
    doc["addresses"] = json!([address]);
    if kept.as_ref() != Some(&doc) {
        vault.set_node_self(LISTEN_KEY, Some(&doc))?;
    }
    Ok(())
}

/// `nodes.listen.set`: this node's option (`self`) or a known node's.
fn set_listen<S: Store>(vault: &Vault<S>, node: &str, on: bool) -> Result<Value, String> {
    if node == "self" {
        let mut doc = listen_of(vault)?;
        doc["on"] = json!(on);
        vault.set_node_self(LISTEN_KEY, Some(&doc))?;
        return Ok(json!({ "node": "self", "listen": on }));
    }
    let Some(mut doc) = vault.known_node(node)? else {
        return Err(format!("no known node `{node}`"));
    };
    doc["listen"] = json!(on);
    vault.set_known_node(node, Some(&doc))?;
    Ok(json!({ "node": node, "listen": on }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_vault::MemoryStore;

    #[test]
    fn a_validity_reads_seconds_minutes_hours_and_days() {
        assert_eq!(parse_valid("90s").unwrap(), 90);
        assert_eq!(parse_valid("30m").unwrap(), 1800);
        assert_eq!(parse_valid("24h").unwrap(), 86_400);
        assert_eq!(parse_valid("7d").unwrap(), 604_800);
        assert_eq!(parse_valid("60").unwrap(), 60);
        assert!(parse_valid("0h").is_err());
        assert!(parse_valid("1w").is_err());
        assert!(parse_valid("h").is_err());
    }

    #[test]
    fn a_listener_joins_the_library_enrolling_unless_it_belongs_to_another() {
        let vault = Vault::new(MemoryStore::default());
        let own = shared::library_id(&vault).unwrap();
        join_on_enrolment(&vault, &own, false).unwrap();
        assert!(
            !shared::belongs(&vault).unwrap(),
            "alone in its own library"
        );
        join_on_enrolment(&vault, "lib-a", false).unwrap();
        assert!(shared::belongs(&vault).unwrap());
        join_on_enrolment(&vault, "lib-a", false).unwrap();
        let err = join_on_enrolment(&vault, "lib-b", false).unwrap_err();
        assert!(err.contains("another library"), "{err}");
        // A node of no library yet joins this one's instead.
        join_on_enrolment(&vault, "lib-b", true).unwrap();
        assert_eq!(shared::library_id(&vault).unwrap(), "lib-a");
        assert!(join_on_enrolment(&vault, " ", false).is_err());
    }

    #[test]
    fn the_listen_option_is_seeded_once_and_set_after() {
        let vault = Vault::new(MemoryStore::default());
        assert_eq!(listen_of(&vault).unwrap()["on"], false);
        seed_listen(&vault, "127.0.0.1:7443".parse().unwrap()).unwrap();
        let listen = listen_of(&vault).unwrap();
        assert_eq!(listen["on"], true);
        assert_eq!(listen["addresses"], json!(["tls://127.0.0.1:7443"]));
        run(&vault, LISTEN_SET, &json!({ "node": "self", "on": false })).unwrap();
        seed_listen(&vault, "127.0.0.1:7443".parse().unwrap()).unwrap();
        assert_eq!(
            listen_of(&vault).unwrap()["on"],
            false,
            "a set option stays"
        );
        assert!(run(&vault, LISTEN_SET, &json!({ "node": "node-x", "on": true })).is_err());
    }
}
