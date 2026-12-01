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
//! membership pins for it. Nothing is signed apart: the exchange's
//! authentication is the signature, and a write names its writer.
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
        if let Some(held) = &held {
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
/// its document, carried by the exchange. False when it was no member.
///
/// # Errors
/// The vault's.
pub fn remove<S: Store>(vault: &Vault<S>, vault_id: &str) -> Result<bool, String> {
    let by = own_id(vault)?;
    vault.shared_transaction(|tx| {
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
    })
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
            .and_then(|a| a.iter().filter_map(Value::as_str).next())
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
