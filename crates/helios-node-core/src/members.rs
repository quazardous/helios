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
//! **Admission makes a member, the member document only describes it.**
//! A node is a member when an admission chain reaches it
//! ([`Roll`]): an admission record (`nodes/admissions`, the `admission`
//! documents of the exchange) names the admitted vault id, the
//! fingerprint of its certificate, the member that admits it and when,
//! and is signed by that member (`crate::signed`). The admitting member
//! must be a member itself, back to the library's **root**: its founder,
//! the node that minted the library, whose own admission is the only
//! self-admission taken. Each node pins the root once ([`root`]): the
//! founder pins itself at its first admission, a node enrolling into a
//! library pins the root its enroller names, and a node that joined
//! with `nodes.join` pins the first root its exchange brings. Records
//! are append-only: a record is never written over, and a removal is a
//! record of its own (`act: remove`), written by a member, that wins
//! over any admission. The member documents (name, addresses, `signs`)
//! merge by last writer and pin nothing: the certificate a member is
//! held to is the one its admission names.
//!
//! **Trust is transitive through the library only.** A member learned
//! from another member is trusted because an admission chain says so,
//! and the records come only through the authenticated exchange, each
//! checked against its admitter's certificate. Each write is signed by
//! its writer (`crate::signed`) and checked against the certificate the
//! admissions pin for it.
//!
//! A member learned this way becomes a known node of its own here
//! ([`settle`]): `member: true`, its certificate pinned, its first
//! address as its reach, and no pairing token. A member that listens on
//! no address (a PC behind a router) is recorded with no reach: it is
//! reached through a listening node it calls in at (`crate::broker`),
//! by a brokered link or a relay, for the exchange and the bus link. Its object link presents
//! this node's certificate in place of a token (`crate::objects`), which
//! the other side accepts from a current member's pinned certificate.
//!
//! **Removal** (`nodes.remove` of a member) writes a removal record, and
//! a removal in place of the member's document, which the exchange
//! carries everywhere. A removal is final: a later write naming the member again is refused,
//! the removed member's own writes are refused ([`refused_writer`]), its
//! exchanges refused, and each node forgets its known record (its link,
//! its token and its grants with it).
//!
//! **A member's vault id is bound to its certificate** ([`bind`]). Over
//! TLS, a request naming a member's vault id (`from`) is taken only from
//! a link presenting the certificate the admissions pin for that id,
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

use std::collections::{BTreeMap, BTreeSet};

use helios_vault::nodes::{ADMISSIONS, MEMBERS};
use helios_vault::shared::{STATE, STATE_KEY};
use helios_vault::{Store, Vault};
use serde_json::{Value, json};

/// An admission record's act: a node admitted.
pub const ADMIT: &str = "admit";
/// An admission record's act: a node removed.
pub const REMOVE: &str = "remove";
/// The refusal code of an admission record that is not taken.
pub const CODE: &str = "admission";

/// The key of the record of `act` on `member` by `by`.
pub fn record_key(member: &str, by: &str, act: &str) -> String {
    format!("{member}\t{by}\t{act}")
}

/// Why an admission record, written by `writer` under `key`, is not
/// well formed: `None` when it is. Its key names its member, its writer
/// and its act, and its value repeats them; an admission names a
/// certificate fingerprint.
pub fn malformed(key: &str, writer: &str, value: &Value) -> Option<String> {
    let mut parts = key.split('\t');
    let (Some(member), Some(by), Some(act), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Some(format!(
            "admission record `{key}` has no member, writer and act"
        ));
    };
    if member.is_empty() || by != writer || (act != ADMIT && act != REMOVE) {
        return Some(format!(
            "admission record `{key}` is not an act of its writer {writer}"
        ));
    }
    if value["member"] != member || value["by"] != by || value["act"] != act {
        return Some(format!(
            "admission record `{key}` says another act than its key"
        ));
    }
    if act == ADMIT {
        let fingerprint = value["fingerprint"].as_str().unwrap_or_default();
        if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("admission record `{key}` names no certificate"));
        }
    }
    None
}

/// The library's membership as its admission records make it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roll {
    /// Every node admitted through a chain back to the root, with the
    /// fingerprint its admission pins; the removed ones included.
    pub admitted: BTreeMap<String, String>,
    /// The nodes a member removed, with when.
    pub removed: BTreeMap<String, u64>,
    /// Who admitted each node and when, by the admission taken (the
    /// root: itself, at its own admission when one is held).
    pub admitted_by: BTreeMap<String, (String, u64)>,
    /// Who removed each removed node.
    pub removed_by: BTreeMap<String, String>,
}

impl Roll {
    /// The membership the records make (`(key, value)`, as
    /// `nodes/admissions` holds them) from `root` (vault id,
    /// fingerprint). The root counts by its pin; any other node counts
    /// once a member admitted it, a removed member's admissions counting
    /// only when made before its removal. A removal counts when a member
    /// wrote it, and wins over every admission.
    pub fn of(root: Option<(&str, &str)>, records: &[(String, Value)]) -> Self {
        let Some((root, root_fp)) = root.filter(|(id, fp)| !id.is_empty() && fp.len() == 64) else {
            return Self::default();
        };
        let mut sorted: Vec<&Value> = records
            .iter()
            .filter(|(key, value)| {
                malformed(key, value["by"].as_str().unwrap_or_default(), value).is_none()
            })
            .map(|(_, value)| value)
            .collect();
        // The earliest admission of a node names its certificate.
        sorted.sort_by_key(|value| {
            (
                value["at"].as_u64().unwrap_or(0),
                value["member"].as_str().unwrap_or_default().to_string(),
                value["by"].as_str().unwrap_or_default().to_string(),
            )
        });
        // A removal found late in a pass can void admissions the pass
        // took before it: passes again from the removals found, until
        // they settle.
        let mut removed = BTreeMap::new();
        for _ in 0..16 {
            let roll = Self::pass(root, root_fp, &sorted, &removed);
            if roll.removed == removed {
                return roll;
            }
            removed = roll.removed;
        }
        Self::pass(root, root_fp, &sorted, &removed)
    }

    fn pass(root: &str, root_fp: &str, sorted: &[&Value], known: &BTreeMap<String, u64>) -> Self {
        let mut roll = Self::default();
        roll.admitted.insert(root.to_string(), root_fp.to_string());
        let founded = sorted
            .iter()
            .find(|r| r["act"] == ADMIT && r["member"] == root && r["by"] == root)
            .and_then(|r| r["at"].as_u64())
            .unwrap_or(0);
        roll.admitted_by
            .insert(root.to_string(), (root.to_string(), founded));
        let removed_at =
            |roll: &Self, id: &str| known.get(id).or_else(|| roll.removed.get(id)).copied();
        loop {
            let mut grew = false;
            for record in sorted {
                let member = record["member"].as_str().unwrap_or_default();
                let by = record["by"].as_str().unwrap_or_default();
                let at = record["at"].as_u64().unwrap_or(0);
                if !roll.admitted.contains_key(by) || member == by {
                    continue;
                }
                if removed_at(&roll, by).is_some_and(|removed| removed <= at) {
                    continue;
                }
                if record["act"] == REMOVE {
                    if !roll.removed.contains_key(member) {
                        roll.removed.insert(member.to_string(), at);
                        roll.removed_by.insert(member.to_string(), by.to_string());
                        grew = true;
                    }
                } else if !roll.admitted.contains_key(member) {
                    let fingerprint = record["fingerprint"].as_str().unwrap_or_default();
                    roll.admitted
                        .insert(member.to_string(), fingerprint.to_string());
                    roll.admitted_by
                        .insert(member.to_string(), (by.to_string(), at));
                    grew = true;
                }
            }
            if !grew {
                return roll;
            }
        }
    }

    /// The current members, removed ones left out, with their pins.
    pub fn members(&self) -> BTreeMap<String, String> {
        self.admitted
            .iter()
            .filter(|(id, _)| !self.removed.contains_key(*id))
            .map(|(id, fp)| (id.clone(), fp.clone()))
            .collect()
    }

    /// Whether `vault_id` is a current member.
    pub fn is_member(&self, vault_id: &str) -> bool {
        self.admitted.contains_key(vault_id) && !self.removed.contains_key(vault_id)
    }
}

/// The root this node pins for its library (`shared/state`, `root`):
/// its founder's vault id and certificate fingerprint.
pub fn root<S: Store>(vault: &Vault<S>) -> Option<(String, String)> {
    let state = vault
        .shared_documents(STATE)
        .ok()?
        .into_iter()
        .find_map(|(k, d)| (k == STATE_KEY).then_some(d))?;
    root_of_state(&state)
}

/// The root a `shared/state` document pins.
pub fn root_of_state(state: &Value) -> Option<(String, String)> {
    let id = state["root"]["vault_id"].as_str()?;
    let fp = state["root"]["fingerprint"].as_str()?;
    (!id.is_empty() && fp.len() == 64).then(|| (id.to_string(), fp.to_string()))
}

/// The root this node names to a node enrolling with it: the one it
/// pins, or itself when it would found its library (it minted it and
/// pins none).
///
/// # Errors
/// The vault's.
pub fn root_claim<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    if let Some((id, fp)) = root(vault) {
        return Ok(json!({ "vault_id": id, "fingerprint": fp }));
    }
    if crate::shared::joined(vault)? {
        return Ok(Value::Null);
    }
    Ok(json!({
        "vault_id": own_id(vault)?,
        "fingerprint": crate::tls::certificate(vault)?.fingerprint,
    }))
}

/// Pins `claim` (`vault_id`, `fingerprint`) as this node's root, when it
/// pins none yet: what a node enrolling into a library is told.
///
/// # Errors
/// The vault's.
pub fn pin_root<S: Store>(vault: &Vault<S>, claim: &Value) -> Result<(), String> {
    let Some((id, fp)) = root_of_state(&json!({ "root": claim })) else {
        return Ok(());
    };
    vault.shared_transaction(|tx| {
        let mut state = tx.document(STATE, STATE_KEY)?.unwrap_or_else(|| json!({}));
        if root_of_state(&state).is_some() {
            return Ok(());
        }
        state["root"] = json!({ "vault_id": id, "fingerprint": fp });
        tx.set(STATE, STATE_KEY, Some(&state))
    })
}

/// The membership as this node holds it.
pub fn roll<S: Store>(vault: &Vault<S>) -> Roll {
    let records = vault.shared_documents(ADMISSIONS).unwrap_or_default();
    let root = root(vault);
    Roll::of(
        root.as_ref().map(|(i, f)| (i.as_str(), f.as_str())),
        &records,
    )
}

/// Admits node `vault_id`, whose certificate is `fingerprint`: an
/// admission record of this node's, signed. Only a member admits; a
/// node that would found its library (it minted it and pins no root)
/// first admits itself as its root. False when nothing was written: the
/// node is a member already, or this node is none.
///
/// # Errors
/// The vault's, or a node removed.
pub fn admit<S: Store>(
    vault: &Vault<S>,
    vault_id: &str,
    fingerprint: &str,
) -> Result<bool, String> {
    if vault_id.is_empty() || fingerprint.len() != 64 {
        return Ok(false);
    }
    let roll = roll(vault);
    if roll.removed.contains_key(vault_id) {
        return Err(format!(
            "node {vault_id} was removed from this library: it cannot join it again"
        ));
    }
    if roll.admitted.contains_key(vault_id) {
        return Ok(false);
    }
    let own = own_id(vault)?;
    if !roll.is_member(&own) && !found(vault)? {
        return Ok(false);
    }
    write_record(vault, ADMIT, vault_id, Some(fingerprint))?;
    Ok(true)
}

/// Makes this node its library's root when it would found it: it minted
/// the library, pins no root, and joined none. True when it is the root
/// now.
fn found<S: Store>(vault: &Vault<S>) -> Result<bool, String> {
    let own = own_id(vault)?;
    if let Some((root, _)) = root(vault) {
        return Ok(root == own);
    }
    if crate::shared::joined(vault)? {
        return Ok(false);
    }
    let fingerprint = crate::tls::certificate(vault)?.fingerprint;
    pin_root(
        vault,
        &json!({ "vault_id": own, "fingerprint": fingerprint }),
    )?;
    write_record(vault, ADMIT, &own, Some(&fingerprint))?;
    Ok(true)
}

fn write_record<S: Store>(
    vault: &Vault<S>,
    act: &str,
    member: &str,
    fingerprint: Option<&str>,
) -> Result<(), String> {
    let own = own_id(vault)?;
    let mut value = json!({
        "act": act, "member": member, "by": own, "at": crate::nodes::now_ms(),
    });
    if let Some(fingerprint) = fingerprint {
        value["fingerprint"] = json!(fingerprint);
    }
    crate::shared::write_record(vault, &record_key(member, &own, act), &value)
}

/// Lists the library's members.
pub const LIST: &str = "nodes.members";

/// Removes a member from the library by its vault id: the signed removal
/// record ([`remove`]), then the known nodes follow ([`settle`]).
pub const REMOVE_MEMBER: &str = "nodes.members.remove";

/// The commands of this module.
pub const IDS: &[&str] = &[LIST, REMOVE_MEMBER];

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

/// Whether `vault_id` was removed from the library: a member wrote a
/// removal record of it.
pub fn removed<S: Store>(vault: &Vault<S>, vault_id: &str) -> bool {
    !vault_id.is_empty() && roll(vault).removed.contains_key(vault_id)
}

/// The current member whose admission pins certificate `fingerprint`:
/// its vault id.
pub fn by_fingerprint<S: Store>(vault: &Vault<S>, fingerprint: &str) -> Option<String> {
    if fingerprint.is_empty() {
        return None;
    }
    roll(vault)
        .members()
        .into_iter()
        .find_map(|(id, fp)| (fp == fingerprint).then_some(id))
}

/// The fingerprint the admissions pin for current member `vault_id`.
pub fn pinned<S: Store>(vault: &Vault<S>, vault_id: &str) -> Option<String> {
    if vault_id.is_empty() {
        return None;
    }
    roll(vault).members().remove(vault_id)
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
    // The node that minted its library founds it: its own admission is
    // the root of every other.
    found(vault)?;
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
    let roll = roll(vault);
    let recorded = roll.is_member(&by)
        && vault_id != by
        && !vault_id.is_empty()
        && !roll.removed.contains_key(vault_id);
    if recorded {
        write_record(vault, REMOVE, vault_id, None)?;
    }
    let removed = vault.shared_transaction(|tx| {
        let Some(held) = tx.document(MEMBERS, vault_id)? else {
            return Ok(recorded);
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
/// known here becomes a known node (`member: true`, the certificate its
/// admission pins, the first address its member document gives as
/// reach, no token); a removed member's known record goes, its link
/// closed, and so does a node known as a member that no admission chain
/// reaches. Answers the ids added and removed.
///
/// # Errors
/// The vault's.
pub fn settle<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    let own = own_id(vault)?;
    let known = vault.known_nodes()?;
    let roll = roll(vault);
    let members = roll.members();
    let docs: BTreeMap<String, Value> = all(vault)?.into_iter().collect();
    let mut added = Vec::new();
    let mut forgot = Vec::new();
    // Every node the removal reaches takes the member out of its
    // exchange: its tombstones wait for it no more.
    for vault_id in roll.removed.keys() {
        if !vault_id.is_empty() && *vault_id != own {
            crate::shared::retire_member(vault, vault_id)?;
        }
    }
    // Removed, or learned as a member and no longer one.
    for (id, record) in &known {
        let vault_id = record["vault_id"].as_str().unwrap_or_default();
        let removed = roll.removed.contains_key(vault_id);
        let unadmitted = record["member"] == true
            && vault.node_secret(id)?.is_none()
            && !members.contains_key(vault_id);
        if vault_id.is_empty() || vault_id == own || !(removed || unadmitted) {
            continue;
        }
        vault.set_known_node(id, None)?;
        crate::link::registry().close(id);
        log::info!(
            target: "helios::node",
            "node {vault_id} is no member of the library: forgotten as `{id}`"
        );
        forgot.push(id.clone());
    }
    let mut seen = BTreeSet::new();
    for (vault_id, fingerprint) in &members {
        if *vault_id == own || !seen.insert(vault_id) {
            continue;
        }
        let doc = docs.get(vault_id).cloned().unwrap_or(Value::Null);
        // Its first TLS address as its reach; a member that listens on
        // none is recorded with no reach, and reached through a
        // listening node it calls in at (`crate::broker`).
        let reach = doc["addresses"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .find(|r| r.starts_with("tls://"))
            })
            .unwrap_or_default();
        if let Some((id, held)) = known
            .iter()
            .find(|(_, k)| k["vault_id"] == vault_id.as_str())
        {
            // Learned listening nowhere, and listening since: its reach.
            if !reach.is_empty() && crate::nodes::listens_nowhere(held) {
                let mut held = held.clone();
                held["reach"] = json!(reach);
                vault.set_known_node(id, Some(&held))?;
            }
            continue;
        }
        let listens = doc["addresses"]
            .as_array()
            .is_some_and(|a| a.iter().any(|r| r.as_str().is_some_and(|r| !r.is_empty())));
        if reach.is_empty() && listens {
            // It listens, over another transport than TLS: not for here.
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
        CommandSpec::new(
            REMOVE_MEMBER,
            "Remove a member node from the library (`vault_id`): a signed removal record the \
             exchange carries to every member; final",
            "Nodes",
        )
        .needs(Need::Vault)
        .params(object(&[(
            "vault_id",
            json!({ "type": "string", "minLength": 1,
                    "description": "the vault id of the member to remove" }),
            true,
        )])),
    ]
}

/// Runs command `id` on `vault`.
///
/// # Errors
/// The vault's; for a removal, no such member, or this node itself.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    match id {
        LIST => {
            let own = own_id(vault)?;
            let roll = roll(vault);
            let mut docs: BTreeMap<String, Value> = all(vault)?.into_iter().collect();
            // A node the admissions make a member, its document not come
            // yet: listed all the same.
            for vault_id in roll.admitted.keys() {
                docs.entry(vault_id.clone()).or_insert_with(|| json!({}));
            }
            let names: BTreeMap<String, Value> = docs
                .iter()
                .map(|(id, doc)| (id.clone(), doc["name"].clone()))
                .collect();
            let members: Vec<Value> = docs
                .into_iter()
                .map(|(vault_id, mut doc)| {
                    doc["admitted"] = json!(roll.is_member(&vault_id));
                    doc["self"] = json!(vault_id == own);
                    if let Some((by, at)) = roll.admitted_by.get(&vault_id) {
                        doc["admitted_by"] = json!(by);
                        doc["admitted_by_name"] = names.get(by).cloned().unwrap_or(Value::Null);
                        doc["admitted_at"] = json!(at);
                    }
                    if let Some(at) = roll.removed.get(&vault_id) {
                        doc["removed"] = json!(true);
                        doc["removed_at"] = json!(at);
                        doc["removed_by"] = json!(roll.removed_by.get(&vault_id));
                    }
                    doc["vault_id"] = json!(vault_id);
                    doc
                })
                .collect();
            Ok(json!({ "members": members }))
        }
        REMOVE_MEMBER => {
            let vault_id = params["vault_id"].as_str().unwrap_or_default();
            if vault_id.is_empty() {
                return Err("`vault_id`: the member to remove".into());
            }
            if vault_id == own_id(vault)? {
                return Err("a node does not remove itself from its library".into());
            }
            if !roll(vault).admitted.contains_key(vault_id)
                && !all(vault)?.iter().any(|(id, _)| id == vault_id)
            {
                return Err(format!("node {vault_id} is no member of this library"));
            }
            let removed = remove(vault, vault_id)?;
            let settled = settle(vault)?;
            Ok(json!({ "vault_id": vault_id, "removed": removed, "forgot": settled["forgot"] }))
        }
        other => Err(format!("no command `{other}` here")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn admit(member: &str, by: &str, at: u64) -> (String, Value) {
        (
            record_key(member, by, ADMIT),
            json!({ "act": ADMIT, "member": member, "by": by, "at": at,
                    "fingerprint": fp(member.chars().next().unwrap()) }),
        )
    }

    fn remove(member: &str, by: &str, at: u64) -> (String, Value) {
        (
            record_key(member, by, REMOVE),
            json!({ "act": REMOVE, "member": member, "by": by, "at": at }),
        )
    }

    #[test]
    fn a_member_counts_only_through_a_chain_back_to_the_root() {
        let root = fp('a');
        let records = vec![
            admit("a", "a", 1),
            // Out of order: c admitted by b, b by the root.
            admit("c", "b", 3),
            admit("b", "a", 2),
            // Self-admitted, and admitted by a node no chain reaches.
            admit("e", "e", 4),
            admit("f", "x", 5),
        ];
        let roll = Roll::of(Some(("a", &root)), &records);
        let members: Vec<String> = roll.members().into_keys().collect();
        assert_eq!(members, ["a", "b", "c"]);
        assert_eq!(roll.members()["c"], fp('c'));
        // No root: nobody.
        assert!(Roll::of(None, &records).members().is_empty());
        // Another root: its chain only.
        let roll = Roll::of(Some(("e", &fp('e'))), &records);
        assert_eq!(roll.members().into_keys().collect::<Vec<_>>(), ["e"]);
    }

    #[test]
    fn a_removal_wins_over_admission() {
        let root = fp('a');
        let records = vec![
            admit("b", "a", 2),
            admit("c", "b", 3),
            admit("d", "b", 9),
            // The root removes b at 5; b admitted c before, d after.
            remove("b", "a", 5),
            // Admitted again after its removal: still removed.
            admit("b", "c", 6),
            // A removal by no member counts for nothing.
            remove("c", "x", 7),
        ];
        let roll = Roll::of(Some(("a", &root)), &records);
        assert!(!roll.is_member("b"));
        assert!(
            roll.is_member("c"),
            "admitted before its admitter's removal"
        );
        assert!(
            !roll.is_member("d"),
            "admitted after its admitter's removal"
        );
        assert!(roll.removed.contains_key("b"));
        assert!(!roll.removed.contains_key("c"));
    }

    #[test]
    fn a_record_whose_value_is_not_its_key_is_malformed() {
        let (key, value) = admit("b", "a", 2);
        assert_eq!(malformed(&key, "a", &value), None);
        // Written by another node than the one its key names.
        assert!(malformed(&key, "c", &value).is_some());
        let mut other = value.clone();
        other["member"] = json!("c");
        assert!(malformed(&key, "a", &other).is_some());
        let mut no_cert = value.clone();
        no_cert["fingerprint"] = json!("zz");
        assert!(malformed(&key, "a", &no_cert).is_some());
        assert!(malformed("b\ta", "a", &value).is_some());
    }
}
