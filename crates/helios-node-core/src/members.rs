//! The library's member nodes (`docs/design/federated-bus.md`, slice F2:
//! join once).
//!
//! A node joins the library once, by enrolment with any member
//! (`crate::enrol`); the member records it in the library's membership,
//! one document per vault id in `nodes/members`: its `name`, the
//! `fingerprint` of its certificate, the `addresses` it listens on, who
//! added it and when. The membership is library-wide data: it travels
//! with the library exchange (`member` documents, `crate::shared`), the
//! last writer winning per member.
//!
//! **Trust is transitive through the library only.** A member learned
//! from another member is trusted because the membership says so, and
//! the membership comes only through the authenticated exchange: from a
//! node paired with this one (its pairing token, its pinned
//! certificate), or from a member presenting the certificate the
//! membership pins for it. Each write is signed by its writer
//! (`crate::signed`) and checked against the certificate the membership
//! pins for it.
//!
//! A member learned this way becomes a known node of its own here
//! ([`settle`]): `member: true`, its certificate pinned, its first
//! address as its reach, and no pairing token. Its object link presents
//! this node's certificate in place of a token (`crate::objects`), which
//! the other side accepts from a current member's pinned certificate.
//!
//! **Removal** (`nodes.remove` of a member) writes a removal in place of
//! the member's document, which the exchange carries everywhere. A
//! removal is final: a later write naming the member again is refused,
//! the removed member's own writes are refused ([`refused_writer`]), its
//! exchanges refused, and each node forgets its known record (its link,
//! its token and its grants with it).
//!
//! **A member's vault id is bound to its certificate** ([`bind`]). Over
//! TLS, a request naming a member's vault id (`from`) is taken only from
//! a link presenting the certificate the membership pins for that id,
//! and a link presenting a member's certificate acts under that member's
//! vault id only; a mismatch is refused with `code: identity`. Each node
//! presents its certificate on its TLS links for this. The Unix sockets
//! (this machine's, guarded by its file permissions) bind nothing.
//!
//! **Relayed writes** ([`relay_refused`]): a write in an exchange names
//! its writer, which is either the node exchanging (bound as above) or a
//! node whose write it relays. A relayed write keeps its original writer
//! and is taken only when that writer is a current member of the library
//! (once the library has members at all), and when the relaying node's
//! own version vector (`seen`) says it holds that write. Its signature
//! (`crate::signed`) is checked against the writer's pinned certificate,
//! so a live member relays the others' writes but cannot make one up in
//! their name. A member's own document says `signs: true` (written by
//! the member itself): from then on its unsigned writes are refused.

use helios_vault::nodes::MEMBERS;
use helios_vault::{Store, Vault};
use serde_json::{Value, json};

/// Lists the library's members.
pub const LIST: &str = "nodes.members";

/// The commands of this module.
pub const IDS: &[&str] = &[LIST];

/// Whether a member document is a removal.
pub fn is_removal(doc: &Value) -> bool {
    doc["removed"] == true
}

/// Every member document, by vault id, removals included.
///
/// # Errors
/// The vault's.
pub fn all<S: Store>(vault: &Vault<S>) -> Result<Vec<(String, Value)>, String> {
    vault.shared_documents(MEMBERS)
}

/// Whether `vault_id` was removed from the library.
pub fn removed<S: Store>(vault: &Vault<S>, vault_id: &str) -> bool {
    !vault_id.is_empty()
        && all(vault).is_ok_and(|docs| {
            docs.iter()
                .any(|(id, doc)| id == vault_id && is_removal(doc))
        })
}

/// The current member whose pinned certificate is `fingerprint`: its
/// vault id.
pub fn by_fingerprint<S: Store>(vault: &Vault<S>, fingerprint: &str) -> Option<String> {
    if fingerprint.is_empty() {
        return None;
    }
    all(vault).ok()?.into_iter().find_map(|(id, doc)| {
        (!is_removal(&doc) && doc["fingerprint"] == fingerprint).then_some(id)
    })
}

/// The fingerprint the membership pins for current member `vault_id`.
pub fn pinned<S: Store>(vault: &Vault<S>, vault_id: &str) -> Option<String> {
    if vault_id.is_empty() {
        return None;
    }
    all(vault).ok()?.into_iter().find_map(|(id, doc)| {
        let fingerprint = doc["fingerprint"].as_str().unwrap_or_default();
        (id == vault_id && !is_removal(&doc) && !fingerprint.is_empty())
            .then(|| fingerprint.to_string())
    })
}

/// How a request reached this node, for [`bind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller<'a> {
    /// A Unix socket of this machine, or a vault of this process: no
    /// certificate, nothing to bind.
    Local,
    /// A TLS link, with the fingerprint of the certificate it presented.
    Tls(Option<&'a str>),
}

/// Binds the vault id a request claims (`claimed`, empty when it claims
/// none) to the certificate its link presented: the member that
/// certificate is pinned for, when it is one.
///
/// # Errors
/// The reason, for a refusal with `code: identity`: the link presents a
/// member's certificate and claims another vault id, or it claims a
/// member's vault id without that member's pinned certificate.
pub fn bind<S: Store>(
    vault: &Vault<S>,
    caller: Caller<'_>,
    claimed: &str,
) -> Result<Option<String>, String> {
    let Caller::Tls(presented) = caller else {
        return Ok(None);
    };
    let presented = presented.filter(|f| !f.is_empty());
    let member = presented.and_then(|f| by_fingerprint(vault, f));
    if let Some(member) = &member
        && !claimed.is_empty()
        && claimed != member
    {
        return Err(format!(
            "this link presents the certificate of member {member}, and claims to be node \
             {claimed}: a member acts under its own vault id only"
        ));
    }
    if let Some(pin) = pinned(vault, claimed)
        && presented != Some(pin.as_str())
    {
        return Err(format!(
            "node {claimed} is a member of this library, pinned to certificate {pin}; \
             this link presents {}: a member acts under its own certificate only",
            presented.unwrap_or("none")
        ));
    }
    Ok(member)
}

/// Why a write of `writer` (its sequence number `seq`), in an exchange
/// with `peer` (the node exchanging, bound by [`bind`]), is refused:
/// `None` when it is taken. `members` lists the library's current
/// members (empty: a library of no membership, where nothing is
/// checked); `peer_seen` is the peer's version vector.
pub fn relay_refused(
    members: &std::collections::BTreeSet<String>,
    writer: &str,
    seq: u64,
    peer: &str,
    peer_seen: &std::collections::BTreeMap<String, u64>,
) -> Option<String> {
    if peer.is_empty() {
        return None;
    }
    if peer_seen.get(writer).copied().unwrap_or(0) < seq {
        return Some(format!(
            "node {peer} sends write {seq} of {writer}, beyond what it says it holds of it"
        ));
    }
    if writer != peer && !members.is_empty() && !members.contains(writer) {
        return Some(format!(
            "node {peer} relays a write of {writer}, which is no member of the library"
        ));
    }
    None
}

/// Whether a write of `writer` is refused here: a removed member's.
pub fn refused_writer<S: Store>(vault: &Vault<S>, writer: &str) -> bool {
    removed(vault, writer)
}

/// Records member `vault_id` (`name`, `fingerprint`, `addresses`), as
/// added by `by`. A member removed stays removed: refused.
///
/// # Errors
/// The member was removed, or the vault's.
pub fn record<S: Store>(
    vault: &Vault<S>,
    vault_id: &str,
    name: &str,
    fingerprint: &str,
    addresses: &[String],
    by: &str,
) -> Result<(), String> {
    if vault_id.is_empty() {
        return Err("a member needs its vault id".into());
    }
    vault.shared_transaction(|tx| {
        let held = tx.document(MEMBERS, vault_id)?;
        if held.as_ref().is_some_and(is_removal) {
            return Err(format!(
                "node {vault_id} was removed from this library: it cannot join it again"
            ));
        }
        let mut doc = json!({
            "name": name,
            "fingerprint": fingerprint,
            "addresses": addresses,
            "added_by": by,
            "added_at": crate::nodes::now_ms(),
        });
        if vault_id == by {
            // A node recording itself signs its writes
            // (`crate::signed`): from now on its unsigned ones are
            // refused everywhere.
            doc["signs"] = json!(true);
        }
        if let Some(held) = &held {
            if held["signs"] == true {
                doc["signs"] = json!(true);
            }
            // The same member again: only what changed is news.
            doc["added_by"] = held["added_by"].clone();
            doc["added_at"] = held["added_at"].clone();
            if name.is_empty() {
                doc["name"] = held["name"].clone();
            }
            if fingerprint.is_empty() {
                doc["fingerprint"] = held["fingerprint"].clone();
            }
            if addresses.is_empty() {
                doc["addresses"] = held["addresses"].clone();
            }
            if *held == doc {
                return Ok(());
            }
        }
        tx.set(MEMBERS, vault_id, Some(&doc))
    })
}

/// Records this node itself as a member: its name, certificate and the
/// addresses it listens on.
///
/// # Errors
/// The vault's.
pub fn record_self<S: Store>(vault: &Vault<S>, name: &str) -> Result<(), String> {
    let own = own_id(vault)?;
    let fingerprint = crate::tls::certificate(vault)?.fingerprint;
    record(
        vault,
        &own,
        name,
        &fingerprint,
        &own_addresses(vault)?,
        &own,
    )
}

/// The addresses this node listens on (its `listen` option's).
///
/// # Errors
/// The vault's.
pub fn own_addresses<S: Store>(vault: &Vault<S>) -> Result<Vec<String>, String> {
    Ok(crate::enrol::listen_of(vault)?["addresses"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default())
}

fn own_id<S: Store>(vault: &Vault<S>) -> Result<String, String> {
    Ok(crate::nodes::identity(vault)?["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// Removes member `vault_id` from the library: a removal in place of
/// its document, carried by the exchange, and the member taken out of
/// this node's exchange (`crate::shared::retire_member`). False when it
/// was no member.
///
/// # Errors
/// The vault's.
pub fn remove<S: Store>(vault: &Vault<S>, vault_id: &str) -> Result<bool, String> {
    let by = own_id(vault)?;
    let removed = vault.shared_transaction(|tx| {
        let Some(held) = tx.document(MEMBERS, vault_id)? else {
            return Ok(false);
        };
        if is_removal(&held) {
            return Ok(true);
        }
        tx.set(
            MEMBERS,
            vault_id,
            Some(&json!({
                "removed": true,
                "name": held["name"],
                "fingerprint": held["fingerprint"],
                "removed_by": by,
                "removed_at": crate::nodes::now_ms(),
            })),
        )?;
        Ok(true)
    })?;
    if removed && vault_id != by {
        crate::shared::retire_member(vault, vault_id)?;
    }
    Ok(removed)
}

/// Brings the known nodes in line with the membership: a member not
/// known here becomes a known node (`member: true`, its certificate
/// pinned, its first address as reach, no token); a removed member's
/// known record goes, its link closed. Answers the ids added and
/// removed.
///
/// # Errors
/// The vault's.
pub fn settle<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    let own = own_id(vault)?;
    let known = vault.known_nodes()?;
    let mut added = Vec::new();
    let mut forgot = Vec::new();
    for (vault_id, doc) in all(vault)? {
        if vault_id == own {
            continue;
        }
        let records: Vec<&String> = known
            .iter()
            .filter(|(_, k)| k["vault_id"] == vault_id.as_str())
            .map(|(id, _)| id)
            .collect();
        if is_removal(&doc) {
            // Every node the removal reaches takes the member out of its
            // exchange: its tombstones wait for it no more.
            crate::shared::retire_member(vault, &vault_id)?;
            for id in records {
                vault.set_known_node(id, None)?;
                crate::link::registry().close(id);
                log::info!(
                    target: "helios::node",
                    "node {vault_id} was removed from the library: forgotten as `{id}`"
                );
                forgot.push(id.clone());
            }
            continue;
        }
        if !records.is_empty() {
            continue;
        }
        let fingerprint = doc["fingerprint"].as_str().unwrap_or_default();
        let Some(reach) = doc["addresses"]
            .as_array()
            .and_then(|a| a.iter().find_map(Value::as_str))
        else {
            // A member that listens nowhere: reached through a listening
            // node, or reaching out itself, once it pairs (to come).
            continue;
        };
        if fingerprint.len() != 64 || !reach.starts_with("tls://") {
            continue;
        }
        let id = format!("node-{}", &helios_inspect::transport::new_token()[..16]);
        let at = crate::nodes::now_ms();
        vault.set_known_node(
            &id,
            Some(&json!({
                "format": crate::nodes::FORMAT,
                "name": doc["name"],
                "reach": reach,
                "vault_id": vault_id,
                "added_at": at,
                "state": "offline",
                "supports": [],
                "fingerprint": fingerprint,
                "member": true,
                "learned_from": doc["added_by"],
            })),
        )?;
        log::info!(
            target: "helios::node",
            "node {vault_id} is a member of the library: known as `{id}`"
        );
        added.push(id);
    }
    Ok(json!({ "added": added, "forgot": forgot }))
}

/// The commands' specs.
pub fn specs() -> Vec<crate::commands::CommandSpec> {
    use crate::commands::{CommandSpec, Need, object};
    vec![
        CommandSpec::new(LIST, "List the library's member nodes", "Nodes")
            .needs(Need::Vault)
            .params(object(&[]))
            .read_only(),
    ]
}

/// Runs command `id` on `vault`.
///
/// # Errors
/// The vault's.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, _params: &Value) -> Result<Value, String> {
    match id {
        LIST => {
            let own = own_id(vault)?;
            let members: Vec<Value> = all(vault)?
                .into_iter()
                .map(|(vault_id, mut doc)| {
                    doc["self"] = json!(vault_id == own);
                    doc["vault_id"] = json!(vault_id);
                    doc
                })
                .collect();
            Ok(json!({ "members": members }))
        }
        other => Err(format!("no command `{other}` here")),
    }
}
