//! The node-to-node link (`docs/design/network-backup.md`, section 11;
//! `docs/design/node-client-split.md`): the other nodes this vault knows,
//! and the link to each, run on the node's own threads.
//!
//! - `nodes.add` (`name`, `reach`, `token`, `fingerprint`?) pairs with a
//!   node: it reaches it, presents the node's pairing token, records the
//!   vault id it answers and keeps the token as the node's secret (in the
//!   vault's `nodes/secrets`, never listed nor replicated). Over TLS it
//!   also pins the certificate the node presented (or checks the one
//!   given): every later link requires it.
//! - `nodes.list` lists the known nodes, offline ones included: name,
//!   reach, vault id, version, state, last seen, latency, the supports
//!   they published (none yet) and the latest status record each
//!   answered (`status`, `crate::status`; `null` from a node older than
//!   the record).
//! - `nodes.join` (`library_id`) makes this node one of another node's
//!   library, before it has exchanged with any; `nodes.library` shows
//!   this node's library id and documents; `nodes.sync` (`id`) exchanges
//!   the library documents with a known node now (`crate::shared`).
//! - `nodes.remove` (`id`) forgets one, its secret and its tunnel.
//! - `nodes.grant.set` (`id`, `private`?, `requests`?) grants a known
//!   node this node's private data, or withdraws it: the private
//!   crossable bus facts (`crate::bus_link`) go only to a node granted
//!   them, unless the person turned on `nodes.private_without_grant`.
//!   `requests` lists the requests of the closed list the node may ask
//!   this one (`crate::cross_requests`: cancel a job, answer a decision).
//!   Kept on the known node's record (`grants.private`,
//!   `grants.requests`), shown by `nodes.list`.
//! - `nodes.request` (`id`, `request`, `input`?) asks a linked node one
//!   of those requests over the bus link: its answer, or the refusal's
//!   plain reason (`not_granted`, `unknown_request`, `offline`,
//!   `not_found`, `answered`). The target checks its own grants.
//! - `nodes.ping` (`id`) reaches one now: `online`, `state` (`online`,
//!   `offline`, `refused`), `latency_ms`, `version`, `vault_id`, its
//!   `status` record, the `address` that answered, and the reason when
//!   it is not online. A known node's addresses are hints
//!   ([`ADDRESSES`]): tried in order, the one that answers leads the list
//!   from then on; a link it makes to this node adds the address it
//!   comes from ([`heard_from`]). The record
//!   is published as the fact `helios.nodes.status`. A node answering another vault id
//!   than the one recorded is refused.
//! - `nodes.hello` (`token`) is what another node asks this one: it
//!   answers this vault's id, version, status record (`status`) and crossable bus points
//!   (`crossable`: `[{point, version, private}]`, `crate::bus_link`) to
//!   the right pairing token only. A ping keeps the list on the known
//!   node's record.
//! - `nodes.pairing` answers this node's own vault id, pairing token and
//!   TLS certificate fingerprint, to give once to the node that adds it.
//! - `nodes.add {enrol: PATH}` pairs with a one-time enrolment file
//!   instead, and `nodes.enrolment.create`, `nodes.enrol` and
//!   `nodes.listen.set` are [`crate::enrol`]'s.
//!
//! A node is reached by the transport driver of its reach's scheme
//! (`crate::link`): a socket here, a tunnel of the system `ssh` kept open
//! between calls, or TLS (`crate::tls`). A link that fails is closed and
//! opened again on the next ping, so a node that went away is seen
//! offline, then online again once it is back. [`watch`] pings every
//! known node on a period, on a thread of its own.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use helios_inspect::reach::Reach;
use helios_inspect::transport::new_token;
use helios_vault::{ChangeMark, Store, Vault};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};
use crate::link::{self, Channel, LinkError, LinkState, Peer};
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

/// Grants a known node this node's private data, or withdraws it.
pub const GRANT_SET: &str = "nodes.grant.set";

/// Asks a linked node one of the requests of the closed list
/// (`crate::cross_requests`), over the bus link.
pub const REQUEST: &str = "nodes.request";

/// Another node, presenting this node's pairing token, says it is going
/// away (stopping, its machine powering off): it is marked [`ASLEEP`].
pub const GOODBYE: &str = "nodes.goodbye";

/// The commands, in [`specs`]' order, without [`crate::enrol::IDS`].
pub const IDS: &[&str] = &[
    ADD, LIST, REMOVE, PING, HELLO, PAIRING, JOIN, LIBRARY, SYNC, GOODBYE, GRANT_SET, REQUEST,
];

/// The format of a known node's document.
pub const FORMAT: u64 = 1;

/// Whether `id` is one of the commands run here.
pub fn handles(id: &str) -> bool {
    IDS.contains(&id)
        || crate::enrol::IDS.contains(&id)
        || crate::broker::IDS.contains(&id)
        || crate::members::IDS.contains(&id)
        || crate::conflicts::IDS.contains(&id)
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
                false,
            ),
            (
                "reach",
                json!({ "type": "string",
                        "description": "a socket path, ssh://[user@]host[:port]/path/node.sock, \
                                        or tls://host:port" }),
                false,
            ),
            (
                "token",
                json!({ "type": "string", "minLength": 1,
                        "description": "the node's pairing token (`nodes.pairing` on that node)" }),
                false,
            ),
            (
                "enrol",
                json!({ "type": "string", "minLength": 1,
                        "description": "an enrolment file from that node \
                                        (`nodes.enrolment.create`), in place of name, \
                                        reach and token: the node is enrolled and joins \
                                        this node's library in the same step" }),
                false,
            ),
            (
                "exchange",
                json!({ "type": "boolean",
                        "description": "with `enrol`: whether the first library exchange \
                                        runs in the same step (default true); false \
                                        leaves it to `nodes.sync`, so a caller follows \
                                        it, and retries it, as a step of its own" }),
                false,
            ),
            (
                "fingerprint",
                json!({ "type": "string", "pattern": "^[0-9a-f]{64}$",
                        "description": "over TLS, the node's certificate fingerprint \
                                        (`nodes.pairing` on that node): checked at once \
                                        rather than taken on the first link" }),
                false,
            ),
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
        spec(GOODBYE, "Hear that a paired node is going away").params(object(&[
            token("this node's pairing token"),
            (
                "vault_id",
                json!({ "type": "string", "minLength": 1, "description": "the vault id of the node going away" }),
                true,
            ),
        ])),
        spec(GRANT_SET, "Grant a known node this node's private data, or withdraw it")
            .params(object(&[
                id(),
                (
                    "private",
                    json!({ "type": "boolean",
                            "description": "whether the node gets this node's private \
                                            facts (paths, people, places) over the bus; \
                                            kept as it was when not given" }),
                    false,
                ),
                (
                    "requests",
                    json!({ "type": "array",
                            "items": { "type": "string",
                                       "enum": crate::cross_requests::REQUESTS
                                           .iter().map(|(k, _)| *k).collect::<Vec<_>>() },
                            "description": "the requests the node may ask this one over \
                                            the bus (helios.job.cancel, \
                                            helios.decision.answer); the list replaces the \
                                            one granted before, kept when not given" }),
                    false,
                ),
            ])),
        spec(REQUEST, "Ask a linked node a request it granted this node")
            .params(object(&[
                id(),
                (
                    "request",
                    json!({ "type": "string", "minLength": 1,
                            "description": "helios.job.cancel, helios.decision.answer, or \
                                            helios.node.granted (which of them the node \
                                            granted this one)" }),
                    true,
                ),
                (
                    "input",
                    json!({ "type": "object",
                            "description": "the request's input: {id} for a job, \
                                            {node, values} for a decision" }),
                    false,
                ),
            ])),
    ]
    .into_iter()
    .chain(crate::enrol::specs())
    .chain(crate::broker::specs())
    .chain(crate::members::specs())
    .chain(crate::conflicts::specs())
    .collect()
}

/// Runs command `id` (params already checked against its schema) on
/// `vault`.
///
/// # Errors
/// The vault's refusal, an unknown node, or a node that cannot be paired.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    let text = |key: &str| params[key].as_str().unwrap_or_default();
    match id {
        ADD if params["enrol"].is_string() => {
            // `exchange: false`: the first exchange is left to the caller
            // (`nodes.sync`), which follows it as a step of its own.
            let exchange = params["exchange"].as_bool().unwrap_or(true);
            crate::enrol::add_enrolled(vault, Path::new(text("enrol")), exchange)
        }
        ADD => {
            for key in ["name", "reach", "token"] {
                if text(key).is_empty() {
                    return Err(format!("`{key}` is needed, or an `enrol` file"));
                }
            }
            add(
                vault,
                text("name"),
                text("reach"),
                text("token"),
                params["fingerprint"].as_str(),
            )
        }
        LIST => {
            let nodes: Vec<Value> = vault
                .known_nodes()?
                .into_iter()
                .map(|(id, mut doc)| {
                    // The latest record a ping learned, over the one
                    // recorded; `null`: none (a node older than it).
                    doc["status"] = crate::status::learned(&id)
                        .or_else(|| doc.get("status").cloned())
                        .unwrap_or(Value::Null);
                    doc["id"] = json!(id);
                    doc
                })
                .collect();
            // This node's own, for a table of the whole network: its
            // version and status record, as its `nodes.hello` gives them
            // (a record that cannot be read is left out).
            let status = crate::status::record(vault).unwrap_or(Value::Null);
            Ok(json!({
                "nodes": nodes,
                "self": { "version": env!("CARGO_PKG_VERSION"), "status": status },
            }))
        }
        REMOVE => {
            let id = text("id");
            let Some(doc) = vault.known_node(id)? else {
                return Err(format!("no known node `{id}`"));
            };
            vault.set_known_node(id, None)?;
            crate::status::learn(id, None);
            link::registry().close(id);
            // A member of the library leaves it everywhere: the removal
            // travels with the library exchange (`crate::members`), and
            // this node takes it out of its own exchange at once
            // (`crate::shared::retire_member`, called by the removal).
            let member =
                crate::members::remove(vault, doc["vault_id"].as_str().unwrap_or_default())?;
            Ok(json!({ "removed": id, "member": member }))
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
            hello_answer(vault)
        }
        PAIRING => {
            let identity = identity(vault)?;
            let fingerprint = crate::tls::certificate(vault)?.fingerprint;
            Ok(json!({
                "vault_id": identity["vault_id"],
                "token": identity["pairing"],
                "fingerprint": fingerprint,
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
                "refused": synced.refused,
            }))
        }
        GOODBYE => {
            let identity = identity(vault)?;
            if !same(
                identity["pairing"].as_str().unwrap_or_default(),
                text("token"),
            ) {
                return Err("this node is not paired with the token presented".into());
            }
            asleep(vault, text("vault_id"))
        }
        GRANT_SET => {
            let id = text("id");
            let Some(mut doc) = vault.known_node(id)? else {
                return Err(format!("no known node `{id}`"));
            };
            if let Some(private) = params["private"].as_bool() {
                doc["grants"]["private"] = json!(private);
            }
            if let Some(requests) = params.get("requests").filter(|r| !r.is_null()) {
                doc["grants"]["requests"] = json!(crate::cross_requests::checked_grant(requests)?);
            }
            if doc["grants"]["private"].is_null() {
                doc["grants"]["private"] = json!(false);
            }
            vault.set_known_node(id, Some(&doc))?;
            Ok(json!({ "id": id, "grants": doc["grants"] }))
        }
        REQUEST => request(vault, text("id"), text("request"), &params["input"]),
        other if crate::enrol::IDS.contains(&other) => crate::enrol::run(vault, other, params),
        other if crate::broker::IDS.contains(&other) => crate::broker::run(vault, other, params),
        other if crate::members::IDS.contains(&other) => crate::members::run(vault, other, params),
        other if crate::conflicts::IDS.contains(&other) => {
            crate::conflicts::run(vault, other, params)
        }
        other => Err(format!("no command `{other}` here")),
    }
}

/// What [`HELLO`] answers: this vault's id, version, crossable bus
/// points and status record (`crate::status`). Given to the right pairing token, or over TLS to a current
/// member of the library presenting its pinned certificate
/// (`crate::link::answer_control_as`).
pub(crate) fn hello_answer<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    // What it is (`crate::status`): a record that cannot be read is left
    // out, never a refused hello.
    let status = crate::status::record(vault).unwrap_or_else(|e| {
        log::warn!(target: "helios::node", "nodes.hello: no status record: {e}");
        Value::Null
    });
    Ok(json!({
        "vault_id": identity(vault)?["vault_id"],
        "version": env!("CARGO_PKG_VERSION"),
        "crossable": crate::bus_link::crossable_points(),
        "status": status,
    }))
}

/// This node's crossable points, as its `nodes.hello` lists them.
fn own_points() -> Vec<Value> {
    crate::bus_link::crossable_points()
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Whether a known node's record is a member learned through the
/// library (`crate::members`), with no pairing token of its own.
pub fn is_learned_member(doc: &Value) -> bool {
    doc["member"] == true
}

/// How long [`REQUEST`] waits for the linked node's answer.
pub const REQUEST_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Asks the known node `id` (its id here, or its vault id) the request
/// `kind` with `input` over this
/// node's bus link to it ([`REQUEST`]): its answer, or the refusal's
/// plain reason, `<code>: <message>` (`not_granted`, `unknown_request`,
/// `offline`, `not_found`, `answered`...).
fn request<S: Store>(
    vault: &Vault<S>,
    id: &str,
    kind: &str,
    input: &Value,
) -> Result<Value, String> {
    // The known node's id, or its vault id (what a desktop reads in a
    // linked node's facts, `node:<vault id>`).
    let doc = match vault.known_node(id)? {
        Some(doc) => doc,
        None => vault
            .known_nodes()?
            .into_iter()
            .find(|(_, doc)| doc["vault_id"] == id)
            .map(|(_, doc)| doc)
            .ok_or_else(|| format!("no known node `{id}`"))?,
    };
    let vault_id = doc["vault_id"].as_str().unwrap_or_default();
    let own = identity(vault)?;
    let input = if input.is_null() {
        json!({})
    } else {
        input.clone()
    };
    let asked = crate::bus_link::mesh_of(own["vault_id"].as_str().unwrap_or_default())
        .ok_or_else(|| {
            crate::cross_requests::Refusal::new(
                crate::cross_requests::Code::Offline,
                "this node serves no bus links",
            )
        })
        .and_then(|mesh| mesh.ask(vault_id, kind, &input, REQUEST_WITHIN));
    asked
        .map(|answer| json!({ "id": id, "request": kind, "answer": answer }))
        .map_err(|refused| refused.reason())
}

/// Whether a known node's record grants it this node's private data
/// ([`GRANT_SET`]).
pub fn grants_private(doc: &Value) -> bool {
    doc["grants"]["private"] == true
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

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn add<S: Store>(
    vault: &Vault<S>,
    name: &str,
    reach: &str,
    token: &str,
    fingerprint: Option<&str>,
) -> Result<Value, String> {
    let reach = Reach::parse(reach)?;
    let id = format!("node-{}", &new_token()[..16]);
    let started = Instant::now();
    let peer = Peer {
        id: &id,
        reach: &reach,
        pin: fingerprint,
        client: None,
    };
    let (hello, presented) = match hello(&peer, token) {
        Ok(found) => found,
        Err(failed) => {
            link::registry().close(&id);
            return Err(format!("cannot pair with {reach}: {}", failed.reason()));
        }
    };
    let latency = started.elapsed();
    let vault_id = hello["vault_id"].as_str().unwrap_or_default().to_string();
    let own = identity(vault)?;
    let refuse = |why: String| {
        link::registry().close(&id);
        Err(why)
    };
    if matches!(reach, Reach::Tls { .. }) && presented.is_none() {
        return refuse(format!("{reach} presented no certificate"));
    }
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
    let mut doc = json!({
        "format": FORMAT,
        "name": name,
        "reach": reach.to_string(),
        "addresses": [reach.to_string()],
        "vault_id": vault_id,
        "version": hello["version"],
        "added_at": at,
        "last_seen": at,
        "state": "online",
        "latency_ms": latency.as_millis(),
        "supports": [],
        "status": hello.get("status").cloned().unwrap_or(Value::Null),
        "crossable": hello.get("crossable").cloned().unwrap_or(json!([])),
    });
    // Whether the two understand each other (`crate::compat`): kept on
    // the record, an incompatible point not crossed.
    let found = crate::compat::of_hello(&own_points(), &hello);
    crate::compat::said(&id, &Value::Null, &found);
    found.apply(&mut doc);
    crate::status::learn(&id, Some(doc["status"].clone()));
    if let Some(presented) = presented {
        // Pinned: every later link requires this certificate.
        doc["fingerprint"] = json!(presented);
    }
    vault.set_node_secret(&id, token)?;
    vault.set_known_node(&id, Some(&doc))?;
    let mut answer = doc;
    answer["id"] = json!(id);
    Ok(answer)
}

/// Pings known node `id`, recording what was found.
///
/// The vault is written only when what is known of the node changes (its
/// state, reason or version) or its last sighting is older than
/// [`SEEN_EVERY`]: a node pinging peers with nothing else to do writes
/// nothing, so a machine that powers itself off when its disks are quiet
/// can. A node that said it went to sleep ([`GOODBYE`]) and does not
/// answer stays `asleep`, with no reason: not a fault.
fn ping<S: Store>(vault: &Vault<S>, id: &str) -> Result<Value, String> {
    let Some(mut doc) = vault.known_node(id)? else {
        return Err(format!("no known node `{id}`"));
    };
    let before = doc.clone();
    // A record from before the hints keeps its one address as the list.
    if doc.get(ADDRESSES).is_none() && !addresses(&doc).is_empty() {
        doc[ADDRESSES] = json!(addresses(&doc));
    }
    let (reach, pin) = reach_of(&doc)?;
    let secret = vault.node_secret(id)?;
    // A member learned through the library has no token: it presents
    // this node's certificate instead (`crate::members`).
    let client = match &secret {
        None if is_learned_member(&doc) => Some(crate::tls::certificate(vault)?),
        _ => None,
    };
    let token = secret.unwrap_or_default();
    let started = Instant::now();
    // Its addresses are hints, tried in order (the last good one first):
    // the first that answers as the vault it was paired with wins. When
    // none does, the first one's failure is the one told.
    let tries: Vec<Reach> = if reach.is_some() {
        addresses(&doc)
            .iter()
            .filter_map(|a| Reach::parse(a).ok())
            .collect()
    } else {
        Vec::new()
    };
    let mut reached: Option<(String, Result<Value, Failed>)> = None;
    for (n, reach) in tries.iter().enumerate() {
        if n > 0 {
            // The link the address before left behind, if any.
            link::registry().close(id);
        }
        let tried = pin_for(reach, &doc).and_then(|pin| {
            hello_as(
                &Peer {
                    id,
                    reach,
                    pin: pin.as_deref(),
                    client: None,
                },
                &token,
                client.as_ref(),
            )
            .map(|(hello, _)| hello)
        });
        let answered = matches!(&tried, Ok(hello) if hello["vault_id"] == doc["vault_id"]);
        if answered || reached.is_none() {
            reached = Some((reach.to_string(), tried));
        }
        if answered {
            break;
        }
    }
    let (address, found) = reached.unwrap_or_else(|| {
        let none = pin
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|_| Err(Failed::Offline(NO_ADDRESS.into())));
        (String::new(), none)
    });
    let latency = started.elapsed();
    let mut answer = json!({ "id": id });
    let now = now_ms();
    match found {
        Ok(hello) if hello["vault_id"] == doc["vault_id"] => {
            // The address that answered leads the list from now on.
            reached_at(&mut doc, &address);
            answer["address"] = json!(address);
            doc["state"] = json!("online");
            doc["last_seen"] = json!(now);
            doc["latency_ms"] = json!(latency.as_millis());
            doc["version"] = hello["version"].clone();
            // What its bus speaks: its crossable points and their
            // versions (none from a node older than the list).
            doc["crossable"] = hello.get("crossable").cloned().unwrap_or(json!([]));
            // Whether the two still understand each other
            // (`crate::compat`), told when it changes.
            let found = crate::compat::of_hello(&own_points(), &hello);
            crate::compat::said(id, &before, &found);
            found.apply(&mut doc);
            if let Some(fields) = doc.as_object_mut() {
                fields.remove("reason");
                fields.remove(REACHABLE_VIA);
            }
            answer["latency_ms"] = json!(latency.as_millis());
            answer["version"] = hello["version"].clone();
            answer["crossable"] = doc["crossable"].clone();
            if let Some(compat) = doc.get(crate::compat::KEY) {
                answer[crate::compat::KEY] = compat.clone();
            }
            answer["vault_id"] = hello["vault_id"].clone();
            // What it says it is (`crate::status`; `null` from a node
            // older than the record): kept in memory, recorded with the
            // document's next write, published as a fact.
            let status = hello.get("status").cloned().unwrap_or(Value::Null);
            doc["status"] = status.clone();
            crate::status::learn(id, Some(status.clone()));
            answer["status"] = status.clone();
            if let Some(bus) = vault.bus() {
                bus.publish(
                    "node",
                    None,
                    &crate::status::StatusLearned {
                        id: id.to_string(),
                        vault_id: doc["vault_id"].as_str().unwrap_or_default().to_string(),
                        latency_ms: u64::try_from(latency.as_millis()).unwrap_or(u64::MAX),
                        status,
                    },
                );
            }
        }
        Ok(hello) => {
            link::registry().close(id);
            doc["state"] = json!("refused");
            doc["reason"] = json!(format!(
                "it answers vault {}, not the vault {} it was paired with",
                hello["vault_id"].as_str().unwrap_or("?"),
                doc["vault_id"].as_str().unwrap_or("?"),
            ));
            answer["vault_id"] = hello["vault_id"].clone();
        }
        Err(Failed::Offline(_)) if doc["state"] == ASLEEP => {
            link::registry().close(id);
        }
        Err(failed) => {
            link::registry().close(id);
            doc["state"] = json!(failed.state());
            doc["reason"] = json!(failed.reason());
            // Not reached directly: perhaps through a listening node it
            // calls in at (`crate::broker`).
            let via = matches!(failed, Failed::Offline(_))
                .then(|| crate::broker::reachable_through(vault, id))
                .flatten();
            match via {
                // A node that listens nowhere is reached that way only:
                // through a listening node it calls in at, it is online.
                Some(via) if reach.is_none() => {
                    doc["state"] = json!("online");
                    doc["last_seen"] = json!(now);
                    if let Some(fields) = doc.as_object_mut() {
                        fields.remove("reason");
                    }
                    doc[REACHABLE_VIA] = json!(via);
                }
                Some(via) => doc[REACHABLE_VIA] = json!(via),
                None => {
                    if let Some(fields) = doc.as_object_mut() {
                        fields.remove(REACHABLE_VIA);
                    }
                }
            }
        }
    }
    if worth_writing(&before, &doc, now) {
        vault.set_known_node(id, Some(&doc))?;
    } else {
        // The sighting answered is the one recorded, as `nodes.list` shows.
        doc["last_seen"] = before["last_seen"].clone();
    }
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
    if let Some(via) = doc.get(REACHABLE_VIA) {
        answer[REACHABLE_VIA] = via.clone();
    }
    Ok(answer)
}

/// The key of a known node's record naming the listening node through
/// which it was reached at the last ping, when it was not reached
/// directly: it called in there lately (`crate::broker`). Copies go to
/// it through that node; [`helios_library::backup::reachable`] counts it
/// reachable.
pub const REACHABLE_VIA: &str = helios_library::backup::REACHABLE_VIA;

/// How stale a known node's recorded last sighting may grow before a
/// ping that changes nothing else writes it again.
pub const SEEN_EVERY: Duration = Duration::from_hours(1);

/// The state of a known node that said it was going away (its machine
/// stopping or powering off): offline, and expected so.
pub const ASLEEP: &str = "asleep";

/// Whether a known node's document `after` must be written over `before`
/// at `now`: something but its latency, last sighting and status record changed, or the
/// recorded sighting is older than [`SEEN_EVERY`].
fn worth_writing(before: &Value, after: &Value, now: u64) -> bool {
    let strip = |doc: &Value| {
        let mut doc = doc.clone();
        if let Some(fields) = doc.as_object_mut() {
            fields.remove("latency_ms");
            fields.remove("last_seen");
            // Uptime and free space move at every ping: the latest is
            // kept in memory (`crate::status::learn`).
            fields.remove("status");
        }
        doc
    };
    if strip(before) != strip(after) {
        return true;
    }
    if before["last_seen"] == after["last_seen"] {
        return false;
    }
    let seen = before["last_seen"].as_u64().unwrap_or(0);
    let every = u64::try_from(SEEN_EVERY.as_millis()).unwrap_or(u64::MAX);
    now.saturating_sub(seen) >= every
}

/// Tells every known node this one last saw online that it is going away
/// (`nodes.goodbye`, on its control channel): each marks it [`ASLEEP`], a
/// normal state. They are told side by side, all within `within`; one
/// that does not answer by then is left as it is.
pub fn say_goodbye<S: Store>(vault: &Vault<S>, within: Duration) -> usize {
    let Ok(own) = identity(vault) else { return 0 };
    let vault_id = own["vault_id"].clone();
    let nodes = vault.known_nodes().unwrap_or_default();
    let (sent, told) = std::sync::mpsc::channel();
    let mut asked = 0;
    for (id, doc) in nodes {
        if doc["state"] != "online" {
            continue;
        }
        let Ok((Some(reach), Ok(pin))) = reach_of(&doc) else {
            continue;
        };
        let token = vault.node_secret(&id).ok().flatten().unwrap_or_default();
        let (sent, vault_id) = (sent.clone(), vault_id.clone());
        let spawned = std::thread::Builder::new()
            .name("helios-node-goodbye".into())
            .spawn(move || {
                let peer = Peer {
                    id: &id,
                    reach: &reach,
                    pin: pin.as_deref(),
                    client: None,
                };
                let said = goodbye(&peer, &token, &vault_id);
                link::registry().close(&id);
                let _ = sent.send((id, said));
            });
        if spawned.is_ok() {
            asked += 1;
        }
    }
    drop(sent);
    let deadline = Instant::now() + within;
    let mut ok = 0;
    for _ in 0..asked {
        let left = deadline.saturating_duration_since(Instant::now());
        match told.recv_timeout(left) {
            Ok((_, Ok(()))) => ok += 1,
            Ok((id, Err(failed))) => {
                log::info!(target: "helios::node", "node {id} not told of the stop: {}", failed.reason());
            }
            Err(_) => {
                log::info!(target: "helios::node", "a linked node not told of the stop within {} s", within.as_secs());
                break;
            }
        }
    }
    ok
}

/// Marks the known node holding vault `vault_id` [`ASLEEP`]: what
/// [`GOODBYE`] does on the node told.
fn asleep<S: Store>(vault: &Vault<S>, vault_id: &str) -> Result<Value, String> {
    let Some((id, mut doc)) = vault
        .known_nodes()?
        .into_iter()
        .find(|(_, d)| !vault_id.is_empty() && d["vault_id"] == vault_id)
    else {
        // A node that pairs one way only is not known here: nothing to mark.
        return Ok(json!({ "known": false }));
    };
    doc["state"] = json!(ASLEEP);
    if let Some(fields) = doc.as_object_mut() {
        fields.remove("reason");
    }
    vault.set_known_node(&id, Some(&doc))?;
    shared::follow_link(vault, vault_id, false)?;
    Ok(json!({ "known": true, "id": id }))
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
    /// The way the copy went: the node's own reach, a temporary listener
    /// a listening node brokered, or that node's relay
    /// (`crate::broker`).
    pub route: crate::broker::Route,
    /// The listening node it went through, for a brokered or relayed
    /// copy.
    pub via: Option<String>,
}

/// The key of a known node's record listing the addresses it may be at,
/// in the order they are dialed: the last one that answered first (also
/// its `reach`), then the hints learned since (a link it made to this
/// node, `heard_from`; its LAN announce). Its identity is its pinned key,
/// never an address: an address is only where to try.
pub const ADDRESSES: &str = "addresses";

/// How many addresses a known node keeps: the oldest hint goes beyond.
pub const ADDRESSES_KEEP: usize = 4;

/// Known node `doc`'s addresses, in the order they are dialed: its
/// `reach` first, then [`ADDRESSES`], each once, at most
/// [`ADDRESSES_KEEP`].
pub fn addresses(doc: &Value) -> Vec<String> {
    let reach = doc["reach"].as_str();
    let hints = doc[ADDRESSES]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut list: Vec<String> = Vec::new();
    for address in reach.into_iter().chain(hints) {
        if !address.is_empty() && !list.iter().any(|a| a == address) {
            list.push(address.to_string());
        }
    }
    list.truncate(ADDRESSES_KEEP);
    list
}

/// Records that known node `doc` answered at `address`: it becomes its
/// `reach` and leads [`ADDRESSES`].
fn reached_at(doc: &mut Value, address: &str) {
    if address.is_empty() {
        return;
    }
    let mut list = addresses(doc);
    list.retain(|a| a != address);
    list.insert(0, address.to_string());
    list.truncate(ADDRESSES_KEEP);
    doc["reach"] = json!(address);
    doc[ADDRESSES] = json!(list);
}

/// Adds `address` to known node `doc`'s hints, right after the address
/// that answered last (or as its reach, for a node with none): whether
/// the list changed. A full list drops its oldest hint.
pub fn add_hint(doc: &mut Value, address: &str) -> bool {
    let mut list = addresses(doc);
    if address.is_empty() || list.iter().any(|a| a == address) {
        return false;
    }
    if list.is_empty() {
        doc["reach"] = json!(address);
    }
    list.insert(usize::from(!list.is_empty()), address.to_string());
    list.truncate(ADDRESSES_KEEP);
    doc[ADDRESSES] = json!(list);
    true
}

/// A link came in from `ip` presenting the certificate `fingerprint`:
/// when that is a known node's pinned key, the address it would be
/// reached at from there (its TLS port, the one recorded) is added to its
/// hints. Written only when the list changes, logged then.
pub(crate) fn heard_from<S: Store>(vault: &Vault<S>, fingerprint: &str, ip: std::net::IpAddr) {
    if fingerprint.is_empty() {
        return;
    }
    let Ok(known) = vault.known_nodes() else {
        return;
    };
    let Some((id, mut doc)) = known
        .into_iter()
        .find(|(_, d)| d["fingerprint"].as_str() == Some(fingerprint))
    else {
        return;
    };
    let Some(port) = addresses(&doc).iter().find_map(|a| match Reach::parse(a) {
        Ok(Reach::Tls { port, .. }) => Some(port),
        _ => None,
    }) else {
        // Reached over ssh, here, or listening nowhere: its address is
        // not where it calls from.
        return;
    };
    let address = Reach::Tls {
        host: ip.to_string(),
        port,
    }
    .to_string();
    if add_hint(&mut doc, &address) {
        match vault.set_known_node(&id, Some(&doc)) {
            Ok(()) => {
                log::info!(target: "helios::node", "node {id}: a link came from {address}, kept as a hint");
            }
            Err(e) => {
                log::warn!(target: "helios::node", "node {id}: hint {address} not kept: {e}");
            }
        }
    }
}

/// The certificate fingerprint known node `doc`'s links at `reach`
/// require (`Err` over TLS for a node paired without one: refused).
fn pin_for(reach: &Reach, doc: &Value) -> PinOf {
    match (reach, doc["fingerprint"].as_str()) {
        (Reach::Tls { .. }, None) => Err(Failed::Refused(
            "it was paired with no certificate fingerprint: add it again".into(),
        )),
        (_, pin) => Ok(pin.map(str::to_string)),
    }
}

/// A known node's reach, and the certificate fingerprint its links
/// require (`Err` for a TLS node paired without one: it is refused).
/// No reach for a member learned through the library that listens on
/// no address ([`listens_nowhere`]): it is reached through a listening
/// node only (`crate::broker`).
fn reach_of(doc: &Value) -> Result<(Option<Reach>, PinOf), String> {
    let pin = doc["fingerprint"].as_str().map(str::to_string);
    if listens_nowhere(doc) {
        let pin = match pin {
            Some(pin) => Ok(Some(pin)),
            None => Err(Failed::Refused(
                "a member learned with no certificate fingerprint".into(),
            )),
        };
        return Ok((None, pin));
    }
    let reach = Reach::parse(doc["reach"].as_str().unwrap_or_default())?;
    let pin = pin_for(&reach, doc);
    Ok((Some(reach), pin))
}

/// The certificate fingerprint a known node's links require, or why it
/// is refused ([`reach_of`]).
type PinOf = Result<Option<String>, Failed>;

/// Whether known node `doc` is a member learned through the library
/// that listens on no address: no reach of its own, reached through a
/// listening node it calls in at (`crate::broker`).
pub fn listens_nowhere(doc: &Value) -> bool {
    is_learned_member(doc) && doc["reach"].as_str().is_none_or(str::is_empty)
}

/// Why a node that listens nowhere is not dialed directly.
pub(crate) const NO_ADDRESS: &str =
    "it listens on no address: it is reached through a listening node";

/// The object service of a known node, through its transport driver.
pub(crate) struct PeerLink {
    id: String,
    /// None for a node that listens nowhere ([`listens_nowhere`]).
    reach: Option<Reach>,
    pub(crate) pin: Option<String>,
    /// This node's certificate, presented over TLS: the remote binds the
    /// vault id this node claims to it (`crate::members::bind`), and a
    /// member learned through the library takes it in place of a pairing
    /// token.
    client: Option<crate::tls::NodeCertificate>,
}

impl objects::Link for PeerLink {
    fn open(&self) -> Result<Box<dyn objects::Duplex>, objects::Refused> {
        let Some(reach) = &self.reach else {
            return Err(objects::Refused {
                code: "offline".into(),
                message: NO_ADDRESS.into(),
            });
        };
        let peer = Peer {
            id: &self.id,
            reach,
            pin: self.pin.as_deref(),
            client: self.client.as_ref(),
        };
        link::registry()
            .driver(reach)
            .and_then(|driver| driver.open(&peer, Channel::Objects))
            .map(|opened| opened.stream)
            .map_err(|e| objects::Refused {
                code: if e.state == LinkState::Refused {
                    "refused".into()
                } else {
                    "offline".into()
                },
                message: e.reason,
            })
    }
}

/// The known node `remote`'s object link and pairing token.
fn remote_of<S: Store>(vault: &Vault<S>, remote: &str) -> Result<(PeerLink, String), String> {
    let doc = vault
        .known_node(remote)?
        .ok_or_else(|| format!("no known node `{remote}`"))?;
    let (reach, pin) = reach_of(&doc)?;
    let pin = pin.map_err(|f| format!("{remote}: {}", f.reason()))?;
    let token = match vault.node_secret(remote)? {
        Some(token) => token,
        // A member learned through the library: no token, this node's
        // certificate instead, checked against the membership there.
        None if is_learned_member(&doc) && pin.is_some() => String::new(),
        None => return Err(format!("node `{remote}` was never paired")),
    };
    // Over TLS this node always presents its certificate, so the remote
    // can bind the vault id it claims (`crate::members::bind`).
    let client = if matches!(reach, Some(Reach::Tls { .. })) {
        Some(crate::tls::certificate(vault)?)
    } else {
        None
    };
    Ok((
        PeerLink {
            id: remote.to_string(),
            reach,
            pin,
            client,
        },
        token,
    ))
}

/// The known node `remote`'s object service, as reached from here, and
/// its pairing token.
pub(crate) fn object_link<S: Store>(
    vault: &Vault<S>,
    remote: &str,
) -> Result<(PeerLink, String), String> {
    remote_of(vault, remote)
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
    let before = doc.clone();
    if doc["state"] != "online" {
        doc["state"] = json!("online");
        if let Some(fields) = doc.as_object_mut() {
            fields.remove("reason");
        }
    }
    let now = now_ms();
    doc["last_seen"] = json!(now);
    if worth_writing(&before, &doc, now) {
        vault.set_known_node(id, Some(&doc))?;
    }
    shared::follow_link(vault, doc["vault_id"].as_str().unwrap_or_default(), true).map(drop)
}

/// Closes `remote`'s links when `refused` says it is gone, so the next
/// call opens them again.
pub(crate) fn object_link_failed(remote: &str, refused: &objects::Refused) {
    if refused.code == "offline" {
        link::registry().close(remote);
    }
}

/// Sends `file` to the known node `remote`, as a copy on its storage
/// place `support` at `path` (the photo's path relative to its source
/// root, which the node mirrors there): the copy it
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
    let _transfer = objects::Transfer::begin();
    let hash = helios_library::import::hash_file(file)?;
    let (socket, token) = crate::broker::routed(vault, remote)?;
    let refused = |e: objects::Refused| {
        if e.code == "offline" {
            link::registry().close(remote);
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
    let (route, via) = socket
        .route()
        .unwrap_or((crate::broker::Route::Direct, None));
    crate::broker::count(route);
    crate::broker::note_route(vault, remote, route, via.as_deref())?;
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
        route,
        via,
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
/// to `progress` after each write; a write once `stop` says so fails.
struct Counting<'a, W> {
    to: W,
    held: u64,
    progress: &'a mut dyn FnMut(u64),
    stop: &'a dyn Fn() -> bool,
}

/// What a fetch whose bytes are not the object asked fails with.
pub const MISMATCH: &str = "the bytes received do not hash to";

/// What a fetch stopped by its caller fails with ([`fetch_until`]).
pub const STOPPED: &str = "the fetch was stopped";

impl<W: std::io::Write> std::io::Write for Counting<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if (self.stop)() {
            return Err(std::io::Error::other(STOPPED));
        }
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
    fetch_until(vault, remote, hash, part, progress, &|| false)
}

/// [`fetch_with`], stopped before its next write once `stop` says so:
/// it then fails, the part keeping what came (the caller removes it).
///
/// # Errors
/// As [`fetch`].
pub fn fetch_until<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    hash: &ImageId,
    part: &Path,
    progress: &mut dyn FnMut(u64),
    stop: &dyn Fn() -> bool,
) -> Result<u64, String> {
    let _transfer = objects::Transfer::begin();
    let (socket, token) = crate::broker::routed(vault, remote)?;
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
        stop,
    };
    let size = objects::get(&socket, &token, hash, offset, &mut counting).map_err(|e| {
        if e.code == "offline" {
            link::registry().close(remote);
        }
        format!("{remote}: {e}")
    })?;
    if let Some((route, _)) = socket.route() {
        crate::broker::count(route);
    }
    to.sync_all().map_err(|e| e.to_string())?;
    drop(to);
    if helios_library::import::hash_file(part)? != *hash {
        let _ = std::fs::remove_file(part);
        return Err(format!(
            "{remote}: {MISMATCH} {}: the part was removed",
            hash.hex()
        ));
    }
    Ok(size)
}

/// Asks the known node `remote` for rendition `rendition` of photo
/// `photo`, made there at the source from the original it holds
/// (`objects.rendition`), and writes it to `file` (through a part file
/// beside it, renamed once complete and checked): its size. The original
/// does not move.
///
/// # Errors
/// The node cannot be reached (`offline` in the message), refused, the
/// link was cut, or the file cannot be written (the part removed).
pub fn rendition<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    photo: &ImageId,
    rendition: &str,
    file: &Path,
) -> Result<u64, String> {
    let _transfer = objects::Transfer::begin();
    let (socket, token) = crate::broker::routed(vault, remote)?;
    let part = file.with_extension("part");
    let mut to = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let got = objects::rendition(&socket, &token, photo, rendition, &mut to).map_err(|e| {
        if e.code == "offline" {
            link::registry().close(remote);
        }
        format!("{remote}: {e}")
    });
    let size = match got.and_then(|size| to.sync_all().map(|()| size).map_err(|e| e.to_string())) {
        Ok(size) => size,
        Err(e) => {
            drop(to);
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    drop(to);
    if let Some((route, _)) = socket.route() {
        crate::broker::count(route);
    }
    std::fs::rename(&part, file).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("{}: {e}", file.display())
    })?;
    Ok(size)
}

/// Pings every known node every `every`, on a thread of its own, until
/// the vault is dropped or the watch is stopped ([`LinkWatch::stop`]);
/// with each node found online, exchanges the library documents
/// (`shared::sync_telling`) and fetches its photos' thumbnails into
/// `thumbs`, when given, between the exchange's rounds. Before each
/// round, the thumbnails of the photos this node imported since are
/// rendered into its own cache (`thumbs`' parent) and published
/// (`shared::render_thumbnails`).
///
/// Replication is gentle (`shared::Pace`): this node's own changes are
/// published every round, but a node whose exchanges bring nothing is
/// exchanged with less and less often (twice the wait after each quiet
/// one, up to 16 periods), and no exchange starts while the machine is
/// busy (its load above 0.75 of its CPUs), for at most
/// [`shared::MAX_BUSY_SKIP`] in a row.
pub fn watch<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    every: Duration,
    thumbs: Option<PathBuf>,
) -> LinkWatch {
    watch_with(vault, every, thumbs, Watching::default())
}

/// What a link watch is told and asks besides its period
/// ([`watch_with`]).
pub struct Watching {
    /// Whether the machine is busy now: its load average by default
    /// (`shared::Pace::busy_now`).
    pub busy: Box<dyn FnMut(&shared::Pace) -> bool + Send>,
    /// The longest time rounds are skipped in a row while busy.
    pub max_busy_skip: Duration,
    /// Told the photos (ids, hex) whose thumbnails an exchange fetched,
    /// as they come between its rounds: the Library reloads their cells.
    pub arrived: Option<Arrived>,
    /// Where a round that reads the whole library (a publish after a
    /// write) shows as a running job: the node's jobs, so its status
    /// record and the power-off script see it.
    pub jobs: Option<helios_core::jobs::Jobs>,
    /// Told, after each round, the known nodes that came online or went
    /// offline since the last ([`PeerStates`]).
    pub peers: Option<PeersChanged>,
    /// Whether the publish (and its thumbnail catch-up) owed after a
    /// write may run now: a power-aware node defers it while no client
    /// is connected (`crate::power_aware`). None: always.
    pub may_publish: Option<Box<dyn FnMut() -> bool + Send>>,
}

/// Told the known nodes whose state changed ([`Watching::peers`]).
pub type PeersChanged = Box<dyn FnMut(&[PeerChange]) + Send>;

/// Told the photos (ids, hex) whose thumbnails an exchange fetched
/// ([`Watching::arrived`]).
pub type Arrived = Box<dyn FnMut(&[String]) + Send>;

impl Default for Watching {
    fn default() -> Self {
        Self {
            busy: Box::new(shared::Pace::busy_now),
            max_busy_skip: shared::MAX_BUSY_SKIP,
            arrived: None,
            jobs: None,
            peers: None,
            may_publish: None,
        }
    }
}

/// The thumbnails of other nodes' photos came, fetched by the link
/// watch: the Library's cells of these photos can show them now.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ThumbsArrived {
    /// The photos' ids (hex).
    pub photos: Vec<String>,
}

impl helios_core::Event for ThumbsArrived {
    const KIND: &'static str = "helios.node.thumbs.arrived";
}

/// A known node came online: reached by a ping or over its object link.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PeerOnline {
    /// The known node's id.
    pub node: String,
    /// Its name.
    pub name: String,
    /// When this node saw it change, in milliseconds since the epoch.
    pub since: u64,
}

impl helios_core::Event for PeerOnline {
    const KIND: &'static str = "helios.node.peer.online";
}

/// A known node went offline: not reached, refused, or asleep.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PeerOffline {
    /// The known node's id.
    pub node: String,
    /// Its name.
    pub name: String,
    /// Its state, as the known node's document says it (`offline`,
    /// `refused`, `asleep`), and why when it says.
    pub reason: String,
    /// When this node saw it change, in milliseconds since the epoch.
    pub since: u64,
}

impl helios_core::Event for PeerOffline {
    const KIND: &'static str = "helios.node.peer.offline";
}

/// A known node's state change, as [`PeerStates`] tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerChange {
    Online(PeerOnline),
    Offline(PeerOffline),
}

impl PeerChange {
    /// Publishes it on `bus`.
    pub fn publish(&self, bus: &helios_core::Bus) {
        match self {
            Self::Online(online) => bus.publish("node", None, online),
            Self::Offline(offline) => bus.publish("node", None, offline),
        };
    }
}

/// What the known nodes' states were at the last look, to tell what
/// changed: the vault keeps each node's `state` (written by a ping, and
/// by the object link going up or down), and this turns its changes into
/// [`PeerChange`]s. A node with no state yet (never pinged) says
/// nothing; a node forgotten is dropped silently.
#[derive(Debug, Default)]
pub struct PeerStates {
    online: std::collections::BTreeMap<String, bool>,
}

impl PeerStates {
    /// The changes since the last look, given the known nodes now (id
    /// and document) at `now` (milliseconds since the epoch). At the
    /// first look, every node with a state is said.
    pub fn changes(&mut self, nodes: &[(String, Value)], now: u64) -> Vec<PeerChange> {
        let mut changes = Vec::new();
        let mut seen = std::collections::BTreeMap::new();
        for (id, doc) in nodes {
            let Some(state) = doc["state"].as_str() else {
                continue;
            };
            let online = state == "online";
            seen.insert(id.clone(), online);
            if self.online.get(id) == Some(&online) {
                continue;
            }
            let name = doc["name"].as_str().unwrap_or(id).to_string();
            changes.push(if online {
                PeerChange::Online(PeerOnline {
                    node: id.clone(),
                    name,
                    since: now,
                })
            } else {
                let reason = match doc["reason"].as_str() {
                    Some(why) => format!("{state}: {why}"),
                    None => state.to_string(),
                };
                PeerChange::Offline(PeerOffline {
                    node: id.clone(),
                    name,
                    reason,
                    since: now,
                })
            });
        }
        self.online = seen;
        changes
    }
}

/// How long the node's quit waits for its link watch: the exchange in
/// progress, if any, is cut past it (a write it tries once the library
/// closed is refused).
pub const LINKS_STOP: Duration = Duration::from_secs(2);

/// A link watch running ([`watch`]): stopped by the node's quit as one of
/// its jobs (`helios.node.quit.links`), or when the vault is dropped.
#[derive(Clone, Default)]
pub struct LinkWatch(Arc<WatchLife>);

#[derive(Default)]
struct WatchLife {
    /// (stop asked, the thread ended).
    state: std::sync::Mutex<(bool, bool)>,
    changed: std::sync::Condvar,
    /// What the watch does now (the exchange with a node, the library's
    /// publish), said by the node's quit when it is left unfinished.
    doing: std::sync::Mutex<Option<String>>,
}

impl WatchLife {
    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, bool)> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Sleeps `period`, or less when a stop is asked: whether it was.
    fn sleep(&self, period: Duration) -> bool {
        let state = self.lock();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, period, |s| !s.0)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.0
    }

    fn stopping(&self) -> bool {
        self.lock().0
    }

    /// Says what the watch does now; `None` once it is done.
    fn doing(&self, what: Option<String>) {
        *self
            .doing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = what;
    }
}

/// Marks the watch's thread ended as it returns, or panics.
struct Ended(Arc<WatchLife>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.lock().1 = true;
        self.0.changed.notify_all();
    }
}

impl LinkWatch {
    /// Asks the watch to stop: it does between two steps of its round,
    /// an exchange in progress first finished.
    pub fn stop(&self) {
        self.0.lock().0 = true;
        self.0.changed.notify_all();
    }

    /// Waits until the watch's thread ended, at most `deadline`: whether
    /// it did.
    pub fn wait(&self, deadline: Duration) -> bool {
        let state = self.0.lock();
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(state, deadline, |s| !s.1)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.1
    }

    /// Whether the watch's thread ended.
    pub fn ended(&self) -> bool {
        self.0.lock().1
    }
}

impl crate::node::NodeJobs for LinkWatch {
    fn name(&self) -> helios_core::Message {
        helios_core::Message::new(
            "node-end-links",
            "Stopping the exchanges with the other nodes",
        )
    }

    /// None: the watch is the node's own, never a job a quit asks about.
    fn running(&self) -> Vec<String> {
        Vec::new()
    }

    fn cancel_all(&self) {
        self.stop();
    }

    fn wait(&self, deadline: Duration) -> bool {
        LinkWatch::wait(self, deadline)
    }

    fn stop_within(&self) -> Duration {
        LINKS_STOP
    }

    /// What the watch was doing, when it did not stop in time.
    fn left(&self) -> Vec<String> {
        self.0
            .doing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .into_iter()
            .collect()
    }
}

/// [`watch`], with what `watching` says.
pub fn watch_with<S: Store + Send + 'static>(
    vault: &Arc<Vault<S>>,
    every: Duration,
    thumbs: Option<PathBuf>,
    watching: Watching,
) -> LinkWatch {
    let handle = LinkWatch::default();
    let life = handle.0.clone();
    let vault: Weak<Vault<S>> = Arc::downgrade(vault);
    let spawned = std::thread::Builder::new()
        .name("helios-node-links".into())
        .spawn(move || {
            let _ended = Ended(life.clone());
            let Watching {
                mut busy,
                max_busy_skip,
                mut arrived,
                jobs,
                mut peers,
                mut may_publish,
            } = watching;
            let mut states = PeerStates::default();
            // Says the known nodes whose state changed since the last look.
            let mut say_peers = |vault: &Vault<S>| {
                if let Some(peers) = peers.as_mut() {
                    let nodes = vault.known_nodes().unwrap_or_default();
                    let changes = states.changes(&nodes, now_ms());
                    if !changes.is_empty() {
                        peers(&changes);
                    }
                }
            };
            // This node's own thumbnail cache, beside the one of the nodes'.
            let mut own: Option<helios_thumbs::ThumbCache> = None;
            let pace = shared::Pace {
                max_busy_skip,
                ..shared::Pace::new(every)
            };
            // Since when rounds are skipped, the machine busy.
            let mut skipping: Option<Instant> = None;
            // Per node: the exchanges in a row that brought nothing, and
            // when the next one is due.
            let mut quiet: std::collections::BTreeMap<String, (u32, Instant)> =
                std::collections::BTreeMap::new();
            // The vault's state after the last publish: a round over the
            // same rows has nothing to publish and no photo to render.
            let mut settled: Option<ChangeMark> = None;
            loop {
                life.doing(None);
                if life.sleep(every) {
                    return;
                }
                let Some(vault) = vault.upgrade() else { return };
                // A write owes a publish, unless it is deferred: it is
                // owed again on the next round.
                let changed = !unchanged(settled, vault.change_mark())
                    && may_publish.as_mut().is_none_or(|may| may());
                let job = changed.then(|| Publishing::start(jobs.as_ref(), &vault));
                // Published on the rounds after a write: the stamps follow
                // the writes.
                if changed {
                    life.doing(Some("the library's publish".into()));
                }
                let published = if changed {
                    shared::publish(&vault)
                        .map_err(|e| log::warn!(target: "helios::node", "library publish: {e}"))
                        .ok()
                } else {
                    None
                };
                if pace.skip(busy(&pace), Instant::now(), &mut skipping) {
                    // The thumbnails wait: the next round publishes again.
                    if let Some(job) = job {
                        job.end(published, None);
                    }
                    // The object link may have gone up or down meanwhile.
                    say_peers(&vault);
                    continue;
                }
                // Its photos imported since the last round get their
                // thumbnails, published before the exchange.
                let mut rendered = None;
                if changed && let Some(cache) = thumbs.as_deref().and_then(Path::parent) {
                    if own.is_none() {
                        own = helios_thumbs::ThumbCache::open(cache, helios_thumbs::DEFAULT_LIMIT)
                            .map_err(|e| log::warn!(target: "helios::node", "no thumbnails: {e}"))
                            .ok();
                    }
                    if let Some(own) = &own {
                        life.doing(Some("the render of this node's thumbnails".into()));
                        rendered = shared::render_thumbnails(&vault, own)
                            .map_err(|e| log::warn!(target: "helios::node", "thumbnails: {e}"))
                            .ok();
                    }
                }
                if let Some(job) = job {
                    job.end(published, rendered);
                    settled = vault.change_mark();
                }
                let ids: Vec<String> = vault
                    .known_nodes()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                for id in ids {
                    if life.stopping() {
                        return;
                    }
                    let now = Instant::now();
                    let (idle, due) = quiet.get(&id).copied().unwrap_or((0, now));
                    if due > now {
                        continue;
                    }
                    life.doing(Some(format!("the exchange with node {id}")));
                    let pinged = ping(&vault, &id);
                    // The ping wrote the node's state: it is said before
                    // the exchange it opens, so the Library hears the node
                    // online before its photos arrive, not after a long
                    // first exchange.
                    say_peers(&vault);
                    match pinged {
                        Ok(answer) if answer["online"] == json!(true) => {
                            // The thumbnails told as they come, between the
                            // exchange's rounds: a long first exchange fills
                            // the Library as it goes.
                            let mut tell = |came: &[String]| {
                                if let Some(arrived) = arrived.as_mut() {
                                    arrived(came);
                                }
                            };
                            let stop = || life.stopping();
                            let synced = shared::sync_until(
                                &vault,
                                &id,
                                thumbs.as_deref(),
                                &mut tell,
                                &stop,
                            );
                            let idle = match synced {
                                // The node stops: the next exchange goes
                                // on from what this one brought.
                                Err(e) if e == shared::STOPPED => return,
                                Ok(synced) => {
                                    if synced.received + synced.sent + synced.thumbs == 0 {
                                        idle + 1
                                    } else {
                                        0
                                    }
                                }
                                Err(e) => {
                                    log::warn!(target: "helios::node", "library with node {id}: {e}");
                                    idle + 1
                                }
                            };
                            quiet.insert(id, (idle, now + pace.wait(idle).saturating_sub(every)));
                        }
                        Ok(_) => {}
                        Err(e) => log::warn!(target: "helios::node", "pinging node {id}: {e}"),
                    }
                }
                say_peers(&vault);
            }
        });
    if let Err(e) = spawned {
        log::warn!(target: "helios::node", "no link watch: {e}");
        handle.0.lock().1 = true;
    }
    handle
}

/// Whether the vault is as it was when the last publish ended: both
/// marks known and equal. A store that cannot tell is never unchanged.
fn unchanged(settled: Option<ChangeMark>, now: Option<ChangeMark>) -> bool {
    settled.is_some() && settled == now
}

/// The job id of a link-watch round that publishes the library.
pub const PUBLISH_JOB: &str = "library-publish";

/// The kind of [`PUBLISH_JOB`]: background upkeep the node's jobs show
/// (its status record, its busy flag) but no promise mirrors
/// ([`crate::job_promises::QUIET`]). A mirrored promise is a write, which
/// moved the vault's change mark, so every round published again and an
/// idle node never stopped writing.
pub const PUBLISH_KIND: &str = "publish";

/// A link-watch round that reads the whole library (it publishes this
/// node's documents, then renders the thumbnails it lacks): logged at its
/// start and end, with its counts and duration, and a running job while
/// it lasts.
struct Publishing {
    job: Option<helios_core::jobs::Report>,
    started: Instant,
}

impl Publishing {
    fn start<S: Store>(jobs: Option<&helios_core::jobs::Jobs>, vault: &Vault<S>) -> Self {
        let photos = vault.images().map_or(0, |i| i.len());
        log::info!(target: "helios::node", "library publish: {photos} photos to read");
        let job = jobs.map(|jobs| {
            jobs.start(
                helios_core::jobs::Start::new(PUBLISH_JOB, "Publish the library", PUBLISH_KIND)
                    .total(photos as u64)
                    .not_cancellable(),
            )
        });
        Self {
            job,
            started: Instant::now(),
        }
    }

    /// Ends the round: `published` documents written, `rendered`
    /// thumbnails made (none: that step failed or did not run).
    fn end(self, published: Option<usize>, rendered: Option<usize>) {
        let count = |n: Option<usize>| n.map_or_else(|| "-".to_string(), |n| n.to_string());
        log::info!(
            target: "helios::node",
            "library publish: {} documents written, {} thumbnails made in {:.1} s",
            count(published),
            count(rendered),
            self.started.elapsed().as_secs_f64(),
        );
        if let Some(job) = self.job {
            job.finished();
        }
    }
}

/// Why a node did not answer.
#[derive(Clone)]
enum Failed {
    /// Not reached: ssh failed, the socket is not there, no answer.
    Offline(String),
    /// Reached, and it refused (the wrong token, an older node, another
    /// certificate than the one pinned).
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

impl From<LinkError> for Failed {
    fn from(e: LinkError) -> Self {
        match e.state {
            LinkState::Refused => Failed::Refused(e.reason),
            _ => Failed::Offline(e.reason),
        }
    }
}

/// Asks `peer` its `nodes.hello` with `token`: the answer, and the
/// certificate fingerprint the transport saw (TLS).
fn hello(peer: &Peer<'_>, token: &str) -> Result<(Value, Option<String>), Failed> {
    hello_as(peer, token, None)
}

/// [`hello`], presenting `client` (this node's certificate) over TLS in
/// place of a token, as a member learned through the library does.
fn hello_as(
    peer: &Peer<'_>,
    token: &str,
    client: Option<&crate::tls::NodeCertificate>,
) -> Result<(Value, Option<String>), Failed> {
    let peer = Peer {
        client: client.or(peer.client),
        ..*peer
    };
    let opened = link::registry()
        .driver(peer.reach)
        .and_then(|driver| driver.open(&peer, Channel::Control))?;
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": HELLO,
        "params": { "token": token, "_meta": { "origin": "remote:node" } },
    });
    let answer =
        link::request(opened.stream, &request).map_err(|e| Failed::Offline(e.to_string()))?;
    if let Some(error) = answer.get("error") {
        return Err(Failed::Refused(
            error["message"].as_str().unwrap_or("refused").to_string(),
        ));
    }
    Ok((answer["result"].clone(), opened.fingerprint))
}

/// Tells `peer` (`nodes.goodbye`, with its pairing `token`) that the node
/// of vault `vault_id` is going away.
fn goodbye(peer: &Peer<'_>, token: &str, vault_id: &Value) -> Result<(), Failed> {
    let opened = link::registry()
        .driver(peer.reach)
        .and_then(|driver| driver.open(peer, Channel::Control))?;
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": GOODBYE,
        "params": { "token": token, "vault_id": vault_id,
                    "_meta": { "origin": "remote:node" } },
    });
    let answer =
        link::request(opened.stream, &request).map_err(|e| Failed::Offline(e.to_string()))?;
    match answer.get("error") {
        Some(error) => Err(Failed::Refused(
            error["message"].as_str().unwrap_or("refused").to_string(),
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::validate;
    use helios_vault::MemoryStore;

    #[test]
    fn every_nodes_command_is_declared_once_with_a_schema_its_example_fits() {
        let ids: Vec<String> = specs().iter().map(|s| s.id.clone()).collect();
        let all: Vec<&str> = IDS
            .iter()
            .chain(crate::enrol::IDS)
            .chain(crate::broker::IDS)
            .chain(crate::members::IDS)
            .chain(crate::conflicts::IDS)
            .copied()
            .collect();
        assert_eq!(ids, all);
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
            json!({ "token": "t", "vault_id": "v" }),
            json!({ "id": "node-1", "private": true, "requests": ["helios.job.cancel"] }),
            json!({ "id": "node-1", "request": "helios.job.cancel", "input": { "id": "import-1" } }),
            json!({ "out":"/tmp/nas.enrol", "valid_s": 3600, "uses": 2 }),
            json!({ "token": "t", "library_id": "lib", "vault_id": "v" }),
            json!({ "node": "self", "on": true }),
            json!({ "token": "t", "from": "va", "to": "vb", "to_fingerprint": "ab12",
                    "mode": "relay" }),
            json!({ "token": "t", "vault_id": "vb", "wait_ms": 8000 }),
            json!({ "token": "t", "vault_id": "vb", "session": "s",
                    "addresses": ["tls://0.0.0.0:40001"], "ticket": "k",
                    "expires_at": 1_700_000_000_000u64 }),
            json!({ "token": "t", "vault_id": "vb", "session": "s",
                    "refused": "this node does not know node va" }),
            json!({ "token": "t", "vault_ids": ["vb"] }),
            json!({}),
            json!({ "vault_id": "vb" }),
            json!({}),
            json!({ "id": "conflict-1", "keep": "other" }),
            json!({ "group": "field:rating" }),
        ];
        // The offer has two examples: a listener, a refusal.
        let specs: Vec<_> = specs()
            .into_iter()
            .flat_map(|spec| {
                let twice = spec.id == crate::broker::OFFER;
                std::iter::repeat_n(spec, if twice { 2 } else { 1 })
            })
            .collect();
        assert_eq!(specs.len(), examples.len(), "one example per command");
        for (spec, example) in specs.iter().zip(examples) {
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

    #[test]
    fn peer_states_say_each_change_once() {
        let node = |state: Option<&str>, reason: Option<&str>| {
            let mut doc = json!({ "name": "cloudy" });
            if let Some(state) = state {
                doc["state"] = json!(state);
            }
            if let Some(reason) = reason {
                doc["reason"] = json!(reason);
            }
            doc
        };
        let mut states = PeerStates::default();
        // The first look says each node with a state; a node never
        // pinged says nothing.
        let first = states.changes(
            &[
                ("n1".into(), node(Some("online"), None)),
                ("n2".into(), node(None, None)),
            ],
            10,
        );
        assert_eq!(
            first,
            [PeerChange::Online(PeerOnline {
                node: "n1".into(),
                name: "cloudy".into(),
                since: 10,
            })]
        );
        // Nothing changed: nothing said.
        let same = [("n1".into(), node(Some("online"), None))];
        assert!(states.changes(&same, 20).is_empty());
        // Its object link cut: offline, with why.
        let cut = [(
            "n1".into(),
            node(Some("offline"), Some("its object link is cut")),
        )];
        assert_eq!(
            states.changes(&cut, 30),
            [PeerChange::Offline(PeerOffline {
                node: "n1".into(),
                name: "cloudy".into(),
                reason: "offline: its object link is cut".into(),
                since: 30,
            })]
        );
        // Refused then asleep: still offline, said once.
        assert!(
            states
                .changes(&[("n1".into(), node(Some("refused"), None))], 40)
                .is_empty()
        );
        let back = states.changes(&same, 50);
        assert!(matches!(&back[..], [PeerChange::Online(o)] if o.since == 50));
        // Forgotten, then known again: said again.
        assert!(states.changes(&[], 60).is_empty());
        assert_eq!(states.changes(&same, 70).len(), 1);
    }

    #[test]
    fn peer_changes_go_on_the_bus_as_their_facts() {
        use helios_core::Event as _;
        let bus = helios_core::Bus::new();
        let heard = bus.subscribe_kinds(&[PeerOnline::KIND, PeerOffline::KIND], None);
        PeerChange::Offline(PeerOffline {
            node: "n1".into(),
            name: "cloudy".into(),
            reason: "asleep".into(),
            since: 5,
        })
        .publish(&bus);
        let fact = heard.try_recv().unwrap();
        assert_eq!(fact.kind, "helios.node.peer.offline");
        assert_eq!(
            fact.payload,
            json!({ "node": "n1", "name": "cloudy", "reason": "asleep", "since": 5 })
        );
    }
}
