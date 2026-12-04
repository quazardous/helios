//! One library across paired nodes (`docs/design/network-backup.md`,
//! section 12, "Sharing the library between nodes"): the documents each
//! node publishes, exchanged over the object link, last writer per key.
//!
//! **The documents** (`helios_vault::shared::DOCS`, one per
//! `<kind>\t<key>`):
//!
//! - `support` (a volume id): a support's terms, mirrored from and to
//!   `storage/volumes`; the fields only this machine knows (`mount`,
//!   `free`) stay out, and `owner` names the node it belongs to;
//! - `copy` (`<image>\t<volume>\t<path>`): a copy verified by hash, when,
//!   mirrored from and to `storage/verified`;
//! - `rule` (a scope): a backup strategy, mirrored from and to
//!   `storage/strategies`;
//! - `node` (a vault id): a node's placement preference (`preferred`,
//!   `normal`, `avoid`), mirrored from and to `storage/node_placement`;
//! - `photo` (`<image>\t<vault id>`): a photo a node imported, with its
//!   file's name, size and modification time, where its original is
//!   (`node`, `support`, `path`) and its thumbnail object's hash;
//! - `field` (`<image>\t<field>`): one of a photo's marks, its rating,
//!   pick, reject, colour labels or keywords
//!   (`helios_vault::shared::FIELDS`), mirrored from and to the `fields`
//!   table, with an audit row naming the writer (`sync:<vault id>`);
//! - `album` (a collection id): an album, smart album, set or quick
//!   collection, mirrored from and to `library/collections`;
//! - `stack` (a stack id): a stack, mirrored from and to `stacks`; how
//!   it is shown (`expanded`) stays this node's. Its members merge as an
//!   add-wins set (as an album's do), its top is the last writer's;
//! - `version` (a version id): a version of a photo's edit, the photo it
//!   belongs to (its master) and its parents, added to the `versions`
//!   table once the photo and the parents are known. Named by its
//!   content, a version never changes, so it never conflicts.
//!
//! What replicates is declared in `helios_vault::shared::REPLICATED`,
//! library-wide data only (`helios_vault::scope`).
//!
//! Each document carries its last write: `writer` (the vault id that
//! wrote it), `seq` (that writer's change counter), `at` (ms) and `base`
//! (the write it replaced on its node), and `sig`, its writer's signature
//! (`crate::signed`), checked on receipt. A write wins when its `(at,
//! writer)` is the greater, so a tie goes to the greater vault id, the
//! same on every node; a remote write that wins is journaled
//! (`shared/journal`: who wrote it, when, and through which link it
//! came). A remote write made without seeing the one held here (its
//! `base` is another) is a conflict: resolved by the same rule, both
//! sides kept in `shared/conflicts`.
//!
//! **Publishing.** Before each exchange, a node compares its storage
//! documents, its collections and its Library with what it last
//! published, and writes a document, with its next `seq`, for each that
//! changed. The marks are published incrementally: the field changes
//! recorded in the audit since the last publish (`audit` in
//! `shared/state`), each compared with its document.
//!
//! **The cursor** is a version vector: for each writer, the highest
//! `seq` this vault has seen (`shared/state`, `seen`). An exchange sends
//! the documents whose `seq` is above what the other side has seen of
//! their writer, in `(writer, seq)` order, so a cut batch resumes. A
//! document superseded by another writer's is not sent again: the newer
//! one is.
//!
//! **One library.** Every node of a library shares its library id. A
//! vault mints its own the first time; a node joins another's with
//! [`join`] (`nodes.join`) before it has exchanged with anyone. An
//! exchange between two library ids is refused, both ways.
//!
//! **Photos on another node.** A photo record from another node becomes a
//! photo of this Library whose location is that node's place (a path no
//! file here has, [`REMOTE`]) on its support. Its presence follows the
//! node's link ([`follow_link`]): present while the node is reached,
//! `offline` once it is not, greyed as for an unplugged disk, `offline_on`
//! naming the support. Its thumbnail object is fetched from the node over
//! the object link and kept in this node's thumbnail folder
//! ([`remote_thumb`]), so it is still shown once the node is gone; its
//! original is fetched only when it is opened ([`original`]). A node
//! renders and publishes its own photos' thumbnails
//! ([`render_thumbnails`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use helios_core::ContentHash;
use helios_vault::collections::COLLECTIONS;
use helios_vault::shared::{
    CONFLICTS, DOCS, EDITS, FIELDS, Hlc, JOURNAL, SETS, STATE, STATE_KEY, Seen, SharedTx, Stamp,
    THUMBS, VFOLDER_IDS, VFOLDER_KEYS, concurrent, raise, set, unseen,
};
use helios_vault::storage::{
    NODE_PLACEMENT, STRATEGIES, STRATEGY_FORMAT, VERIFIED, VOLUME_FORMAT, VOLUMES, VolumeId,
};
use helios_vault::vfolders::{FolderId, ROOT, Tree, VFolder};
use helios_vault::{Image, ImageId, Location, Presence, Store, Vault};
use serde_json::{Map, Value, json};

use crate::objects;
use crate::signed::{self, Signer};

/// The object socket's verb for an exchange.
pub const EXCHANGE: &str = "library.exchange";

use helios_vault::nodes::{ADMISSIONS, MEMBERS};
use helios_vault::shared::PURGED_NS;
pub use helios_vault::shared::{
    ADMISSION, ALBUM, COPY, FIELD, MEMBER, NODE, PHOTO, PURGED, RULE, STACK, SUPPORT, VERSION,
    VFOLDER, VLINK,
};
use helios_vault::stacks::STACKS;
use helios_vault::versions::Version;

/// The global key of the virtual root, the same on every node.
const ROOT_KEY: &str = "root";

/// Who a remote write of a field is recorded as in the audit.
pub fn sync_writer(vault_id: &str) -> String {
    format!("sync:{vault_id}")
}

/// Field changes read from the audit per publishing transaction.
const FIELD_PAGE: usize = 2000;

/// The prefix of a location on another node: `helios-node:<vault id>/…`.
pub const REMOTE: &str = helios_vault::REMOTE;

/// A support's fields only the machine it is plugged in knows.
const LOCAL_FIELDS: &[&str] = &["mount", "free", "format"];

/// Bytes of changes one exchange message carries, under the object
/// socket's header cap (`objects::MAX_HEADER`).
const BATCH: usize = 40 * 1024;

/// Rounds one sync makes at most.
const ROUNDS: usize = 256;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn own_vault<S: Store>(vault: &Vault<S>) -> Result<String, String> {
    Ok(crate::nodes::identity(vault)?["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn state_of<S: Store>(tx: &SharedTx<'_, S>) -> Result<Value, String> {
    let mut state = tx.document(STATE, STATE_KEY)?.unwrap_or_else(|| json!({}));
    if state["library_id"].as_str().is_none_or(str::is_empty) {
        state["library_id"] = json!(helios_inspect::transport::new_token()[..32]);
    }
    if !state["seen"].is_object() {
        state["seen"] = json!({});
    }
    Ok(state)
}

fn state<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    vault.shared_transaction(|tx| {
        let state = state_of(tx)?;
        tx.set(STATE, STATE_KEY, Some(&state))?;
        Ok(state)
    })
}

/// Notes that this vault has exchanged with another node of its library:
/// it may no longer join another.
fn exchanged<S: Store>(vault: &Vault<S>) -> Result<(), String> {
    vault.shared_transaction(|tx| {
        let mut state = state_of(tx)?;
        if state["exchanged"] != json!(true) {
            state["exchanged"] = json!(true);
            tx.set(STATE, STATE_KEY, Some(&state))?;
        }
        Ok(())
    })
}

/// This vault's library id, minted the first time.
///
/// # Errors
/// The vault's.
pub fn library_id<S: Store>(vault: &Vault<S>) -> Result<String, String> {
    Ok(state(vault)?["library_id"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// Makes this vault a node of the library `library_id`, before it has
/// exchanged with any other node.
///
/// # Errors
/// An empty id, or a vault that has exchanged already.
pub fn join<S: Store>(vault: &Vault<S>, library_id: &str) -> Result<Value, String> {
    if library_id.trim().is_empty() {
        return Err("no library id to join".into());
    }
    let own = own_vault(vault)?;
    let signer = Signer::of(vault)?;
    vault.shared_transaction(|tx| {
        let mut state = state_of(tx)?;
        if state["library_id"] == library_id {
            return Ok(json!({ "library_id": library_id, "joined": false }));
        }
        let exchanged = state["exchanged"] == json!(true)
            || state["seen"]
                .as_object()
                .is_some_and(|seen| seen.keys().any(|w| *w != own));
        if exchanged {
            return Err(format!(
                "this node shares library {} with other nodes already",
                state["library_id"].as_str().unwrap_or("?")
            ));
        }
        state["library_id"] = json!(library_id);
        state["joined"] = json!(true);
        // The root of the library it minted is not the one it joins
        // (`crate::members::root`), nor are its admissions.
        if let Some(o) = state.as_object_mut() {
            o.remove("root");
        }
        tx.set(STATE, STATE_KEY, Some(&state))?;
        for (key, _) in tx.documents(ADMISSIONS)? {
            tx.set(ADMISSIONS, &key, None)?;
            tx.set(DOCS, &doc_key(ADMISSION, &key), None)?;
        }
        // This node's writes so far were signed for the library it
        // minted: signed again for the one it joins.
        for (doc, mut body) in tx.documents(DOCS)? {
            if body["writer"] == own.as_str() {
                signer.sign(library_id, &mut body)?;
                tx.set(DOCS, &doc, Some(&body))?;
            }
        }
        Ok(json!({ "library_id": library_id, "joined": true }))
    })
}

/// Whether this vault joined the library it holds (`nodes.join`, or an
/// enrolment into another node's library) rather than minting it.
///
/// # Errors
/// The vault's.
pub fn joined<S: Store>(vault: &Vault<S>) -> Result<bool, String> {
    Ok(state(vault)?["joined"] == json!(true))
}

/// Writes admission record `key` (`crate::members`) as this node's,
/// signed: kept as written, never written over. Nothing when it is held
/// already.
///
/// # Errors
/// The vault's, or the key refused to sign.
pub(crate) fn write_record<S: Store>(
    vault: &Vault<S>,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let own = own_vault(vault)?;
    let signer = Signer::of(vault)?;
    vault.shared_transaction(|tx| {
        let doc = doc_key(ADMISSION, key);
        if tx.document(DOCS, &doc)?.is_some() {
            return Ok(());
        }
        let mut state = state_of(tx)?;
        let seq = state["seq"].as_u64().unwrap_or(0) + 1;
        let library = state["library_id"].as_str().unwrap_or_default().to_string();
        let mut body = json!({
            "kind": ADMISSION, "key": key, "value": value,
            "writer": own, "seq": seq, "at": now_ms(), "base": null,
        });
        signer.sign(&library, &mut body)?;
        tx.set(DOCS, &doc, Some(&body))?;
        tx.set(ADMISSIONS, key, Some(value))?;
        state["seq"] = json!(seq);
        raise(&mut state["seen"], &own, seq);
        tx.set(STATE, STATE_KEY, Some(&state))
    })
}

/// Whether this vault belongs to its library already: it joined it, or
/// has exchanged with another of its nodes. A vault that does not is
/// alone in the library it minted, and may still join another.
///
/// # Errors
/// The vault's.
pub fn belongs<S: Store>(vault: &Vault<S>) -> Result<bool, String> {
    let own = own_vault(vault)?;
    let state = state(vault)?;
    Ok(state["joined"] == json!(true)
        || state["exchanged"] == json!(true)
        || state["seen"]
            .as_object()
            .is_some_and(|seen| seen.keys().any(|w| *w != own)))
}

use helios_vault::shared::seen_of;

fn doc_key(kind: &str, key: &str) -> String {
    format!("{kind}\t{key}")
}

/// A write of this node's: the document `kind`/`key` holding `value`,
/// written by `own` at its counter `seq` and clock time `at`, on top of
/// the write `base`.
fn write_doc(
    kind: &str,
    key: &str,
    value: Value,
    own: &str,
    seq: u64,
    at: Hlc,
    base: Value,
) -> Value {
    json!({
        "kind": kind, "key": key, "value": value,
        "writer": own, "seq": seq, "at": at.at, "lc": at.lc, "base": base,
    })
}

fn without(mut value: Value, fields: &[&str]) -> Value {
    if let Some(o) = value.as_object_mut() {
        for field in fields {
            o.remove(*field);
        }
    }
    value
}

/// Whether `path` is a place on another node.
pub fn is_remote(path: &Path) -> bool {
    helios_vault::is_remote(path)
}

/// The node vault id a remote place is on (`helios-node:<vault id>/…`).
pub fn node_of(path: &Path) -> Option<String> {
    helios_vault::Place::parse(&path.to_string_lossy())
        .node
        .filter(|v| !v.is_empty())
}

/// Whether the known node holding vault `vault_id` was reached last time
/// it was asked (`nodes.list`'s `state`).
fn node_online<S: Store>(vault: &Vault<S>, vault_id: &str) -> bool {
    vault.known_nodes().is_ok_and(|nodes| {
        nodes
            .iter()
            .any(|(_, d)| d["vault_id"] == vault_id && d["state"] == "online")
    })
}

/// A remote place's presence while its node is `online` or not.
fn presence_of_link(online: bool) -> Presence {
    if online {
        Presence::Present
    } else {
        Presence::Offline
    }
}

/// Makes the presence of the files on node `vault_id` follow its link:
/// present while it is reached (`online`), offline once it is not, as
/// for a disk plugged in or not. The number of places changed.
///
/// # Errors
/// The vault's.
pub fn follow_link<S: Store>(
    vault: &Vault<S>,
    vault_id: &str,
    online: bool,
) -> Result<usize, String> {
    if vault_id.is_empty() {
        return Ok(0);
    }
    let presence = presence_of_link(online);
    let updates: Vec<_> = vault
        .all_locations()?
        .into_iter()
        .filter(|(_, l)| l.presence != presence && node_of(&l.path).as_deref() == Some(vault_id))
        .map(|(id, old)| {
            let mut location = old.clone();
            location.presence = presence;
            (id, old.path, location)
        })
        .collect();
    // Nothing moved, nothing written: an idle node's pings write nothing.
    if !updates.is_empty() {
        vault.update_locations(&updates)?;
    }
    Ok(updates.len())
}

/// The place a file on node `vault_id` has here.
pub(crate) fn remote_path(vault_id: &str, support: &str, path: &str) -> PathBuf {
    PathBuf::from(helios_vault::Place::remote(vault_id, Some(support), path).key())
}

/// The support a photo on node `vault_id` with no volume is offline on.
fn node_support(vault_id: &str) -> String {
    format!("node:{vault_id}")
}

/// One of this node's documents as it stands: kind, key, value.
type Doc = (String, String, Value);

/// This node's own documents as they stand now, by document key.
fn current<S: Store>(
    library: &[(Image, Vec<Location>)],
    versions: &[Version],
    tx: &SharedTx<'_, S>,
    own: &str,
    published: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Doc>, String> {
    let mut docs = BTreeMap::new();
    for (id, doc) in tx.documents(VOLUMES)? {
        let key = doc_key(SUPPORT, &id);
        let owner = published
            .get(&key)
            .and_then(|d| d["value"]["owner"].as_str())
            .unwrap_or(own)
            .to_string();
        let mut value = without(doc, LOCAL_FIELDS);
        value["owner"] = json!(owner);
        docs.insert(key, (SUPPORT.to_string(), id, value));
    }
    for (image, doc) in tx.documents(VERIFIED)? {
        for (copy, at) in doc.as_object().into_iter().flatten() {
            let key = format!("{image}\t{copy}");
            docs.insert(
                doc_key(COPY, &key),
                (COPY.to_string(), key, json!({ "verified_at": at })),
            );
        }
    }
    for (node, doc) in tx.documents(NODE_PLACEMENT)? {
        docs.insert(doc_key(NODE, &node), (NODE.to_string(), node, doc));
    }
    for (image, doc) in tx.documents(PURGED_NS)? {
        docs.insert(doc_key(PURGED, &image), (PURGED.to_string(), image, doc));
    }
    for (member, doc) in tx.documents(MEMBERS)? {
        docs.insert(doc_key(MEMBER, &member), (MEMBER.to_string(), member, doc));
    }
    for (id, doc) in tx.documents(COLLECTIONS)? {
        docs.insert(doc_key(ALBUM, &id), (ALBUM.to_string(), id, doc));
    }
    for (id, doc) in tx.documents(STACKS)? {
        let value = without(doc, STACK_LOCAL);
        docs.insert(doc_key(STACK, &id), (STACK.to_string(), id, value));
    }
    for version in versions {
        let id = version.id.hex();
        let value = serde_json::to_value(version).map_err(|e| e.to_string())?;
        docs.insert(doc_key(VERSION, &id), (VERSION.to_string(), id, value));
    }
    for (scope, doc) in tx.documents(STRATEGIES)? {
        docs.insert(
            doc_key(RULE, &scope),
            (RULE.to_string(), scope, without(doc, &["format"])),
        );
    }
    let thumbs: BTreeMap<String, String> = tx
        .documents(THUMBS)?
        .into_iter()
        .filter(|(_, d)| d["own"] == json!(true))
        .filter_map(|(hash, d)| Some((d["photo"].as_str()?.to_string(), hash)))
        .collect();
    for (image, locations) in library {
        let Some(original) = locations
            .iter()
            .filter(|l| l.presence != Presence::Missing && !is_remote(&l.path))
            .min_by_key(|l| (l.volume.is_none(), !l.present()))
        else {
            continue;
        };
        let hex = image.id.hex();
        let key = format!("{hex}\t{own}");
        let path = original
            .rel_path
            .as_ref()
            .unwrap_or(&original.path)
            .to_string_lossy()
            .to_string();
        let value = json!({
            "image": hex,
            "name": original.path.file_name().map(|n| n.to_string_lossy().to_string()),
            "size": image.size,
            "partial": image.partial.to_string(),
            "modified": original.modified,
            "node": own,
            "support": original.volume.as_ref().map(VolumeId::as_str),
            "path": path,
            "thumb": thumbs.get(&hex),
        });
        docs.insert(doc_key(PHOTO, &key), (PHOTO.to_string(), key, value));
    }
    Ok(docs)
}

/// Publishes what changed in this node's own documents since it last
/// did: the number of documents written.
///
/// # Errors
/// The vault's.
pub fn publish<S: Store>(vault: &Vault<S>) -> Result<usize, String> {
    let own = own_vault(vault)?;
    let signer = Signer::of(vault)?;
    // Read before the transaction, which holds the store.
    let library = vault
        .images()?
        .into_iter()
        .map(|image| {
            let locations = vault.locations(&image.id)?;
            Ok((image, locations))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut versions = Vec::new();
    for image in vault.images()? {
        versions.extend(vault.versions(&image.id)?);
    }
    vault
        .shared_transaction(|tx| {
            let published: BTreeMap<String, Value> = tx.documents(DOCS)?.into_iter().collect();
            let now = current(&library, &versions, tx, &own, &published)?;
            let mut state = state_of(tx)?;
            let mut seq = state["seq"].as_u64().unwrap_or(0);
            let mut written = 0;
            let library = state["library_id"].as_str().unwrap_or_default().to_string();
            let mut write = |tx: &mut SharedTx<'_, S>, kind: &str, key: &str, value: Value| {
                seq += 1;
                written += 1;
                let doc = doc_key(kind, key);
                let held = published.get(&doc);
                let base = held
                    .and_then(Stamp::of)
                    .map_or(Value::Null, |s| s.as_base());
                let at = tx.tick_clock()?;
                let mut body = write_doc(kind, key, value.clone(), &own, seq, at, base);
                if let Some(list) = member_list(kind) {
                    body["members"] = members_set(held, &value, list, &own, seq);
                }
                signer.sign(&library, &mut body)?;
                tx.set(DOCS, &doc, Some(&body))
            };
            for (doc, (kind, key, value)) in &now {
                if published.get(doc).map(|d| &d["value"]) != Some(value) {
                    write(tx, kind, key, value.clone())?;
                }
            }
            // Gone here: a support or rule forgotten, a photo of this node's
            // no longer in its Library. A copy is never unpublished.
            let suffix = format!("\t{own}");
            for (doc, old) in &published {
                let kind = old["kind"].as_str().unwrap_or_default();
                let key = old["key"].as_str().unwrap_or_default();
                let mine = match kind {
                    SUPPORT | RULE | ALBUM | STACK => true,
                    PHOTO => key.ends_with(&suffix),
                    _ => false,
                };
                if mine && !old["value"].is_null() && !now.contains_key(doc) {
                    write(tx, kind, key, Value::Null)?;
                }
            }
            state["seq"] = json!(seq);
            state["seen"][&own] = json!(seq);
            tx.set(STATE, STATE_KEY, Some(&state))?;
            Ok(written)
        })
        .and_then(|written| Ok(written + publish_fields(vault, &own, &signer)?))
        .and_then(|written| Ok(written + publish_vfolders(vault, &own, &signer)?))
}

/// A stack's fields that stay this node's: how it is shown.
const STACK_LOCAL: &[&str] = &["expanded"];

/// The list of a document whose members merge as a set: an album's
/// images, a stack's members. None for the other kinds.
fn member_list(kind: &str) -> Option<&'static str> {
    match kind {
        ALBUM => Some("images"),
        STACK => Some("members"),
        _ => None,
    }
}

/// An album's or a stack's members as a set ([`set`]), after this node,
/// at `seq`, made it hold `value`'s `list`: from the members `held` had
/// (or its list, written before members merged).
fn members_set(held: Option<&Value>, value: &Value, list: &str, own: &str, seq: u64) -> Value {
    let before = held.map_or(Value::Null, |d| {
        if set::is_set(&d["members"]) {
            d["members"].clone()
        } else {
            d["value"][list].clone()
        }
    });
    let wanted: Vec<String> = value[list]
        .as_array()
        .map(|l| l.iter().map(set::element).collect())
        .unwrap_or_default();
    set::update(&before, &wanted, own, seq)
}

/// A field's value as the vault holds it: a set's elements (none: no
/// value), any other value as it is.
fn field_value(value: &Value) -> Option<Value> {
    if set::is_set(value) {
        let present = set::present(value);
        return (!present.is_empty()).then(|| json!(present));
    }
    Some(value.clone()).filter(|v| !v.is_null())
}

/// Publishes the replicated fields changed since the last publish, read
/// from the audit page by page: the number of documents written. A field
/// whose value is its document's already (a remote write applied here)
/// is not written again.
fn publish_fields<S: Store>(vault: &Vault<S>, own: &str, signer: &Signer) -> Result<usize, String> {
    let mut written = 0;
    loop {
        let after = vault
            .shared_documents(STATE)?
            .into_iter()
            .find(|(k, _)| k == STATE_KEY)
            .and_then(|(_, d)| d["audit"].as_u64())
            .unwrap_or(0);
        let page = vault.audit_after(after, FIELD_PAGE)?;
        let Some(last) = page.last().map(|e| e.seq) else {
            return Ok(written);
        };
        let full = page.len() == FIELD_PAGE;
        let keys: BTreeSet<(ImageId, String)> = page
            .into_iter()
            .filter(|e| FIELDS.contains(&e.field.as_str()))
            .map(|e| (e.image, e.field))
            .collect();
        written += vault.shared_transaction(|tx| {
            let mut state = state_of(tx)?;
            // Another publish moved the cursor meanwhile: read again.
            if state["audit"].as_u64().unwrap_or(0) != after {
                return Ok(0);
            }
            let mut seq = state["seq"].as_u64().unwrap_or(0);
            let mut written = 0;
            let library = state["library_id"].as_str().unwrap_or_default().to_string();
            for (image, field) in &keys {
                // The clock time of the edit, kept when it was made.
                let edit_key = format!("{}\t{field}", image.hex());
                let edited = tx.document(EDITS, &edit_key)?.map(|d| Hlc::of(&d));
                if edited.is_some() {
                    tx.set(EDITS, &edit_key, None)?;
                }
                if !tx.knows(image)? {
                    continue;
                }
                // Read in this transaction: a remote write applied since
                // the page was read is what is compared.
                let mut value = tx.field(image, field)?.unwrap_or(Value::Null);
                let key = format!("{}\t{field}", image.hex());
                let doc = doc_key(FIELD, &key);
                let held = tx.document(DOCS, &doc)?;
                let held_value = held.as_ref().map_or(&Value::Null, |d| &d["value"]);
                if SETS.contains(&field.as_str()) {
                    // A set publishes what this node added and removed.
                    let local = set::present(&if value.is_array() { value } else { json!([]) });
                    if set::present(held_value) == local {
                        continue;
                    }
                    value = set::update(held_value, &local, own, seq + 1);
                } else if held_value == &value {
                    continue;
                }
                let base = held
                    .as_ref()
                    .and_then(Stamp::of)
                    .map_or(Value::Null, |s| s.as_base());
                seq += 1;
                written += 1;
                let at = match edited {
                    Some(at) => at,
                    None => tx.tick_clock()?,
                };
                let mut body = write_doc(FIELD, &key, value, own, seq, at, base);
                signer.sign(&library, &mut body)?;
                tx.set(DOCS, &doc, Some(&body))?;
            }
            state["seq"] = json!(seq);
            state["seen"][own] = json!(seq);
            state["audit"] = json!(last);
            tx.set(STATE, STATE_KEY, Some(&state))?;
            Ok(written)
        })?;
        if !full {
            return Ok(written);
        }
    }
}

/// This node's virtual folder ids by global key, and the key each folder
/// is published under, the entries of folders gone dropped.
struct FolderKeys {
    ids: BTreeMap<String, FolderId>,
    keys: BTreeMap<FolderId, String>,
    /// The keys of folders deleted here, their deletion not published yet
    /// (`helios_vault::shared::retire_folder_key`): named by no folder.
    retired: BTreeSet<String>,
}

impl FolderKeys {
    fn read<S: Store>(tx: &SharedTx<'_, S>) -> Result<Self, String> {
        let mut ids = BTreeMap::new();
        let mut retired = BTreeSet::new();
        for (k, d) in tx.documents(VFOLDER_IDS)? {
            if d["retired"] == json!(true) {
                retired.insert(k);
            } else if let Some(id) = d["local"].as_u64() {
                ids.insert(k, id);
            }
        }
        let keys = tx
            .documents(VFOLDER_KEYS)?
            .into_iter()
            .filter_map(|(id, d)| Some((id.parse().ok()?, d["key"].as_str()?.to_string())))
            .collect();
        Ok(Self { ids, keys, retired })
    }

    /// The local folder a global key names, the root included.
    fn local(&self, key: &str) -> Option<FolderId> {
        if key == ROOT_KEY {
            return Some(ROOT);
        }
        self.ids.get(key).copied()
    }

    /// The key a local folder is published under.
    fn key(&self, id: FolderId) -> Option<&str> {
        if id == ROOT {
            return Some(ROOT_KEY);
        }
        self.keys.get(&id).map(String::as_str)
    }

    fn map<S: Store>(
        &mut self,
        tx: &mut SharedTx<'_, S>,
        key: &str,
        id: FolderId,
    ) -> Result<(), String> {
        self.retired.remove(key);
        self.ids.insert(key.to_string(), id);
        tx.set(VFOLDER_IDS, key, Some(&json!({ "local": id })))?;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.keys.entry(id) {
            entry.insert(key.to_string());
            tx.set(VFOLDER_KEYS, &id.to_string(), Some(&json!({ "key": key })))?;
        }
        Ok(())
    }

    /// Forgets every key of the folders `alive` says are gone.
    fn drop_gone<S: Store>(
        &mut self,
        tx: &mut SharedTx<'_, S>,
        alive: impl Fn(FolderId) -> bool,
    ) -> Result<(), String> {
        let gone: Vec<String> = self
            .ids
            .iter()
            .filter(|(_, id)| !alive(**id))
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            self.ids.remove(&k);
            tx.set(VFOLDER_IDS, &k, None)?;
        }
        let gone: Vec<FolderId> = self.keys.keys().copied().filter(|id| !alive(*id)).collect();
        for id in gone {
            self.keys.remove(&id);
            tx.set(VFOLDER_KEYS, &id.to_string(), None)?;
        }
        Ok(())
    }
}

/// A virtual folder document's value: its parent's key, name, position.
fn folder_doc(keys: &FolderKeys, f: &VFolder) -> Option<Value> {
    let parent = keys.key(f.parent.unwrap_or(ROOT))?;
    let key = keys.key(f.id)?;
    (key != ROOT_KEY).then(|| json!({ "parent": parent, "name": f.name, "position": f.position }))
}

/// A link document's key: the folder's key and the photo.
fn link_doc_key(folder: &str, photo: &ImageId) -> String {
    format!("{folder}\t{}", photo.hex())
}

/// The newest write among `docs`: the one whose stamp beats the others.
fn newest<'a>(docs: impl IntoIterator<Item = &'a Value>) -> Option<&'a Value> {
    docs.into_iter().fold(None, |best: Option<&Value>, d| {
        let (Some(new), Some(held)) = (Stamp::of(d), best.and_then(Stamp::of)) else {
            return best.or(Some(d));
        };
        if new.wins(&held) { Some(d) } else { best }
    })
}

/// The held documents of a kind, by key.
fn docs_of<S: Store>(tx: &SharedTx<'_, S>, kind: &str) -> Result<BTreeMap<String, Value>, String> {
    let prefix = format!("{kind}\t");
    Ok(tx
        .documents(DOCS)?
        .into_iter()
        .filter(|(k, _)| k.starts_with(&prefix))
        .filter_map(|(_, d)| Some((d["key"].as_str()?.to_string(), d)))
        .collect())
}

/// Publishes what changed in this node's virtual folders and their links
/// since it last did, each folder under its global key (minted the first
/// time, `<vault id>:<local id>`): the number of documents written. A
/// folder or link gone here is published deleted (a tombstone), so its
/// removal travels.
fn publish_vfolders<S: Store>(
    vault: &Vault<S>,
    own: &str,
    signer: &Signer,
) -> Result<usize, String> {
    vault.shared_transaction(|tx| {
        let tree = Tree::new(tx.vfolders()?);
        let links: BTreeSet<(FolderId, ImageId)> = tx.vfolder_links()?.into_iter().collect();
        let folders = docs_of(tx, VFOLDER)?;
        let linked = docs_of(tx, VLINK)?;
        let mut keys = FolderKeys::read(tx)?;
        let exists = |id: FolderId| tree.folders.contains_key(&id);
        let mut writes: Vec<(&str, String, Value)> = Vec::new();
        // Gone here: published deleted. A retired key is a folder deleted
        // here, whatever folder holds its old local id now.
        for (k, d) in &folders {
            let gone = keys.retired.contains(k) || keys.local(k).is_some_and(|id| !exists(id));
            if !d["value"].is_null() && gone {
                writes.push((VFOLDER, k.clone(), Value::Null));
            }
        }
        for (k, d) in &linked {
            let Some((folder, photo)) = k.split_once('\t') else {
                continue;
            };
            let Ok(photo) = ImageId::from_hex(photo) else {
                continue;
            };
            let gone = if keys.retired.contains(folder) {
                true
            } else if let Some(id) = keys.local(folder) {
                !exists(id) || (!links.contains(&(id, photo)) && tx.knows(&photo)?)
            } else {
                continue;
            };
            if !d["value"].is_null() && gone {
                writes.push((VLINK, k.clone(), Value::Null));
            }
        }
        keys.drop_gone(tx, exists)?;
        for k in std::mem::take(&mut keys.retired) {
            tx.set(VFOLDER_IDS, &k, None)?;
        }
        // A folder never published gets its key: one no document has
        // held, so a folder never takes a deleted one's.
        for &id in tree.folders.keys().filter(|id| **id != ROOT) {
            if keys.key(id).is_none() {
                let mut key = format!("{own}:{id}");
                let mut n = 1;
                while keys.ids.contains_key(&key) || folders.contains_key(&key) {
                    key = format!("{own}:{id}.{n}");
                    n += 1;
                }
                keys.map(tx, &key, id)?;
            }
        }
        for f in tree.folders.values() {
            let (Some(value), Some(key)) = (folder_doc(&keys, f), keys.key(f.id)) else {
                continue;
            };
            if folders.get(key).map(|d| &d["value"]) != Some(&value) {
                writes.push((VFOLDER, key.to_string(), value));
            }
        }
        for (id, photo) in &links {
            let Some(folder) = keys.key(*id) else {
                continue;
            };
            let key = link_doc_key(folder, photo);
            if linked.get(&key).map(|d| &d["value"]) != Some(&json!(true)) {
                writes.push((VLINK, key, json!(true)));
            }
        }
        if writes.is_empty() {
            return Ok(0);
        }
        let mut state = state_of(tx)?;
        let mut seq = state["seq"].as_u64().unwrap_or(0);
        let library = state["library_id"].as_str().unwrap_or_default().to_string();
        for (kind, key, value) in &writes {
            seq += 1;
            let held = if *kind == VFOLDER {
                folders.get(key)
            } else {
                linked.get(key)
            };
            let base = held
                .and_then(Stamp::of)
                .map_or(Value::Null, |s| s.as_base());
            let at = tx.tick_clock()?;
            let mut body = write_doc(kind, key, value.clone(), own, seq, at, base);
            signer.sign(&library, &mut body)?;
            tx.set(DOCS, &doc_key(kind, key), Some(&body))?;
        }
        state["seq"] = json!(seq);
        state["seen"][own] = json!(seq);
        tx.set(STATE, STATE_KEY, Some(&state))?;
        Ok(writes.len())
    })
}

/// Writes the virtual folder documents that came into the tables: the
/// folders `touched` (by key), the links `linked` (folder key, photo),
/// and the links of `photos` (just known here). A folder whose parent is
/// not here yet waits for it. A folder named as a sibling of its parent
/// here is the same folder: both keys name it. When several keys name
/// one folder or one link, the newest write among them wins. A folder
/// deleted elsewhere goes once it holds nothing; one that still holds a
/// folder or a photo another node added stays (an add wins).
fn settle_vfolders<S: Store>(
    vault: &Vault<S>,
    touched: &BTreeSet<String>,
    linked: &BTreeSet<(String, String)>,
    photos: &BTreeSet<ImageId>,
) -> Result<(), String> {
    if touched.is_empty() && linked.is_empty() && photos.is_empty() {
        return Ok(());
    }
    vault.shared_transaction(|tx| {
        let folders = docs_of(tx, VFOLDER)?;
        let link_docs = docs_of(tx, VLINK)?;
        if folders.is_empty() && link_docs.is_empty() {
            return Ok(());
        }
        let mut tree = Tree::new(tx.vfolders()?);
        // A folder deleted here and not yet published keeps its keys:
        // its next publish says it is gone.
        let mut keys = FolderKeys::read(tx)?;
        // New folders, parents first: made, or the sibling of that name.
        let mut mapped = BTreeSet::new();
        loop {
            let mut progress = false;
            for (k, d) in &folders {
                let v = &d["value"];
                if keys.local(k).is_some() || v.is_null() {
                    continue;
                }
                let (Some(parent), Some(name)) = (
                    v["parent"].as_str().and_then(|p| keys.local(p)),
                    v["name"].as_str().filter(|n| !n.trim().is_empty()),
                ) else {
                    continue;
                };
                let id = if let Some(c) = tree.child(parent, name) {
                    c
                } else {
                    let f = VFolder {
                        id: tree.folders.keys().max().copied().unwrap_or(ROOT) + 1,
                        parent: Some(parent),
                        name: name.to_string(),
                        position: v["position"].as_i64().unwrap_or(0),
                    };
                    tx.put_vfolder(&f)?;
                    let id = f.id;
                    tree = Tree::new(tree.folders.values().cloned().chain([f]).collect());
                    id
                };
                keys.map(tx, k, id)?;
                mapped.insert(k.clone());
                progress = true;
            }
            if !progress {
                break;
            }
        }
        // The links, before the folders that may go once empty.
        let mut by_photo: BTreeMap<&str, Vec<(&str, &Value)>> = BTreeMap::new();
        for (k, d) in &link_docs {
            if let Some((folder, photo)) = k.split_once('\t') {
                by_photo.entry(photo).or_default().push((folder, d));
            }
        }
        let hexes: BTreeSet<String> = photos.iter().map(ImageId::hex).collect();
        let mut wanted: BTreeSet<(FolderId, String)> = BTreeSet::new();
        for (photo, docs) in &by_photo {
            for (folder, _) in docs {
                let touched_link = linked.contains(&((*folder).to_string(), (*photo).to_string()));
                if (touched_link || hexes.contains(*photo) || mapped.contains(*folder))
                    && let Some(id) = keys.local(folder)
                {
                    wanted.insert((id, (*photo).to_string()));
                }
            }
        }
        for (id, photo) in wanted {
            let Ok(image) = ImageId::from_hex(&photo) else {
                continue;
            };
            if !tree.folders.contains_key(&id) || !tx.knows(&image)? {
                continue;
            }
            let docs = by_photo[photo.as_str()]
                .iter()
                .filter(|(f, _)| keys.local(f) == Some(id))
                .map(|(_, d)| *d);
            if let Some(winner) = newest(docs) {
                tx.link_vfolder(id, &image, !winner["value"].is_null())?;
            }
        }
        // The folders: the newest write among the keys naming each.
        let locals: BTreeSet<FolderId> = touched
            .iter()
            .chain(&mapped)
            .filter_map(|k| keys.local(k))
            .filter(|id| *id != ROOT)
            .collect();
        let mut deleted = Vec::new();
        for &id in &locals {
            let Some(current) = tree.folders.get(&id).cloned() else {
                continue;
            };
            let named = folders
                .iter()
                .filter(|(k, _)| keys.local(k) == Some(id))
                .map(|(_, d)| d);
            let Some(winner) = newest(named) else {
                continue;
            };
            let v = &winner["value"];
            if v.is_null() {
                deleted.push(id);
                continue;
            }
            let parent = v["parent"]
                .as_str()
                .and_then(|p| keys.local(p))
                .filter(|p| tree.folders.contains_key(p) && !tree.subtree(id).contains(p))
                .or(current.parent);
            let after = VFolder {
                id,
                parent,
                name: v["name"]
                    .as_str()
                    .filter(|n| !n.trim().is_empty())
                    .map_or_else(|| current.name.clone(), str::to_string),
                position: v["position"].as_i64().unwrap_or(current.position),
            };
            if after != current {
                tx.put_vfolder(&after)?;
                tree = Tree::new(
                    tree.folders
                        .values()
                        .filter(|f| f.id != id)
                        .cloned()
                        .chain([after])
                        .collect(),
                );
            }
        }
        // Deleted: the empty ones go, children before their parent.
        let mut removed = BTreeSet::new();
        loop {
            let held: BTreeSet<FolderId> =
                tx.vfolder_links()?.into_iter().map(|(f, _)| f).collect();
            let Some(at) = deleted
                .iter()
                .position(|id| tree.children(*id).is_empty() && !held.contains(id))
            else {
                break;
            };
            let id = deleted.remove(at);
            tx.remove_vfolder(id)?;
            removed.insert(id);
            tree = Tree::new(
                tree.folders
                    .values()
                    .filter(|f| f.id != id)
                    .cloned()
                    .collect(),
            );
        }
        keys.drop_gone(tx, |id| !removed.contains(&id))
    })
}

/// The documents above what `seen` says of their writers, in
/// `(writer, seq)` order, at most one batch: and whether more are left,
/// and the certificates of the batch's signed writers this node holds
/// (`certificates`, by vault id).
fn changes_since<S: Store>(
    vault: &Vault<S>,
    seen: &BTreeMap<String, u64>,
) -> Result<(Vec<Value>, bool, Value), String> {
    let own = own_vault(vault)?;
    let held = state(vault)?["certs"].clone();
    let mut own_cert = None;
    let mut certificates = json!({});
    let mut docs: Vec<Value> = vault
        .shared_documents(DOCS)?
        .into_iter()
        .map(|(_, d)| d)
        .filter(|d| {
            unseen(
                seen,
                d["writer"].as_str().unwrap_or_default(),
                d["seq"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    docs.sort_by(|a, b| {
        (a["writer"].as_str(), a["seq"].as_u64()).cmp(&(b["writer"].as_str(), b["seq"].as_u64()))
    });
    let mut batch = Vec::new();
    let mut bytes = 0;
    for doc in docs {
        let writer = doc["writer"].as_str().unwrap_or_default();
        // A signed write travels with its writer's certificate, once.
        let cert = if doc["sig"].is_string() && certificates[writer].is_null() {
            if writer == own {
                if own_cert.is_none() {
                    own_cert = Some(signed::hex(&crate::tls::certificate(vault)?.der));
                }
                own_cert.clone()
            } else {
                held[writer].as_str().map(str::to_string)
            }
        } else {
            None
        };
        let size = doc.to_string().len() + cert.as_ref().map_or(0, |c| c.len() + writer.len());
        if !batch.is_empty() && bytes + size > BATCH {
            return Ok((batch, true, certificates));
        }
        bytes += size;
        if let Some(cert) = cert {
            certificates[writer] = json!(cert);
        }
        batch.push(doc);
    }
    Ok((batch, false, certificates))
}

/// A side effect of an applied document that needs the image tables.
enum After {
    Photo(Value),
    Copy(String, Value),
    /// A field of a photo not known here yet: written once its record is.
    Field(ImageId),
    /// A virtual folder (its key) or a link (folder key, photo), written
    /// into the tables once the batch is in.
    VFolder(String),
    VLink(String, String),
    /// A member of the library added or removed: the known nodes follow.
    Member,
    /// A version of a photo's edit, added once its photo and its parents
    /// are known here.
    Version(Value),
    /// A photo purged from the Library trash on another node: this
    /// node's copies go too.
    Purged(String),
}

/// The node an exchange's changes come from, as bound to its link
/// (`crate::members::bind`), and its version vector: what decides which
/// relayed writes are taken (`crate::members::relay_refused`).
struct Sender<'a> {
    vault_id: &'a str,
    seen: BTreeMap<String, u64>,
}

/// What decides whether a write's signature is taken
/// (`crate::signed`): the certificate the admissions pin for each member
/// (`crate::members::Roll`), the writers known to sign, and the
/// certificates at hand.
struct Trust {
    library: String,
    /// The root this node pins, or the one this message brings when it
    /// pins none yet.
    root: Option<(String, String)>,
    /// Whether [`Self::root`] was learned from this message.
    new_root: bool,
    /// The admission records held, with those of this message taken.
    records: Vec<(String, Value)>,
    /// The membership those records make.
    roll: crate::members::Roll,
    /// The document keys of this message's admission records taken.
    taken: BTreeSet<String>,
    /// Why each of this message's admission records left out was, by
    /// document key.
    left: BTreeMap<String, String>,
    /// The writers known to sign their writes: their member document
    /// says so (`signs`), or this node checked a signed write of theirs.
    signers: BTreeSet<String>,
    /// The certificates the exchange message carries, by vault id.
    given: Value,
    /// The certificates this node holds, by vault id (`shared/state`,
    /// `certs`).
    held: Value,
}

impl Trust {
    fn new<S: Store>(
        tx: &SharedTx<'_, S>,
        state: &Value,
        changes: &[Value],
        given: &Value,
    ) -> Result<Self, String> {
        let root = crate::members::root_of_state(state);
        let records = tx.documents(ADMISSIONS)?;
        let mut trust = Self {
            library: state["library_id"].as_str().unwrap_or_default().to_string(),
            roll: crate::members::Roll::default(),
            root,
            new_root: false,
            records,
            taken: BTreeSet::new(),
            left: BTreeMap::new(),
            signers: state["signers"]
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default(),
            given: given.clone(),
            held: state["certs"].clone(),
        };
        trust.reroll();
        for (id, doc) in tx.documents(MEMBERS)? {
            if doc["signs"] == true {
                trust.signers.insert(id);
            }
        }
        // An admission record of this message is taken once it checks
        // out: written by a member (one the records held or taken so far
        // admit), signed by it; a self-admission only as the root. Taken
        // ones may admit the writers of others, whatever their order.
        loop {
            let mut grew = false;
            for change in changes {
                let (Some(key), Some(writer)) = (change["key"].as_str(), change["writer"].as_str())
                else {
                    continue;
                };
                if change["kind"] != ADMISSION {
                    continue;
                }
                let doc = doc_key(ADMISSION, key);
                if trust.taken.contains(&doc) || tx.document(DOCS, &doc)?.is_some() {
                    continue;
                }
                match trust.admission(change, key, writer) {
                    Ok(()) => {
                        trust.left.remove(&doc);
                        trust.taken.insert(doc);
                        trust
                            .records
                            .push((key.to_string(), change["value"].clone()));
                        trust.reroll();
                        grew = true;
                    }
                    Err(why) => {
                        trust.left.insert(doc, why);
                    }
                }
            }
            if !grew {
                return Ok(trust);
            }
        }
    }

    fn reroll(&mut self) {
        let root = self.root.as_ref().map(|(i, f)| (i.as_str(), f.as_str()));
        self.roll = crate::members::Roll::of(root, &self.records);
    }

    /// Whether admission record `change` (`key`, written by `writer`) is
    /// taken: the reason when it is not.
    fn admission(&mut self, change: &Value, key: &str, writer: &str) -> Result<(), String> {
        let value = &change["value"];
        if let Some(why) = crate::members::malformed(key, writer, value) {
            return Err(why);
        }
        let member = value["member"].as_str().unwrap_or_default();
        if member == writer {
            // A self-admission: the root's own, and no other.
            let fingerprint = value["fingerprint"].as_str().unwrap_or_default();
            let claim = (member.to_string(), fingerprint.to_string());
            match &self.root {
                Some(root) if *root != claim => {
                    return Err(format!(
                        "node {member} admits itself, and the root of this library is {}",
                        root.0
                    ));
                }
                Some(_) => {}
                None => {
                    // No root pinned yet (a node that joined by
                    // `nodes.join`): the first one checked is the root.
                    let mut pinned = self.roll.clone();
                    pinned.admitted.insert(claim.0.clone(), claim.1.clone());
                    self.check_with(change, &pinned)?;
                    self.root = Some(claim);
                    self.new_root = true;
                    return Ok(());
                }
            }
            return self.check(change).map(drop);
        }
        if !self.roll.is_member(writer) {
            return Err(format!(
                "node {writer} admits or removes {member}, and is no member of the library \
                 itself"
            ));
        }
        self.check(change).map(drop)
    }

    /// The current members' vault ids.
    fn members(&self) -> BTreeSet<String> {
        self.roll.members().into_keys().collect()
    }

    /// Whether `change`'s signature is taken: the certificate it was
    /// checked against, when the admissions pin one. The reason when it
    /// is not, for a refusal with `code: signature`.
    fn check(&self, change: &Value) -> Result<Option<String>, String> {
        self.check_with(change, &self.roll)
    }

    fn check_with(
        &self,
        change: &Value,
        roll: &crate::members::Roll,
    ) -> Result<Option<String>, String> {
        let writer = change["writer"].as_str().unwrap_or_default();
        let seq = change["seq"].as_u64().unwrap_or(0);
        if !change["sig"].is_string() {
            // A node that predates signed writes: taken until its writer
            // is known to sign. An admission is always signed.
            if self.signers.contains(writer) || change["kind"] == ADMISSION {
                return Err(format!(
                    "write {seq} of {writer} is not signed, and {writer} signs its writes"
                ));
            }
            return Ok(None);
        }
        let certs = [&self.given[writer], &self.held[writer]];
        let Some(pin) = roll.admitted.get(writer) else {
            // No admission pins it (a library of pairings only): the
            // certificate given still shows a write changed on its way.
            if let Some(der) = certs
                .iter()
                .find_map(|c| c.as_str().and_then(signed::unhex))
            {
                signed::verify(&self.library, change, &der)?;
            }
            return Ok(None);
        };
        let Some((hex, der)) = certs.iter().find_map(|c| {
            let hex = c.as_str()?;
            let der = signed::unhex(hex)?;
            (crate::tls::fingerprint(&der) == *pin).then(|| (hex.to_string(), der))
        }) else {
            return Err(format!(
                "write {seq} of {writer} came with no certificate of {writer} matching the one \
                 its admission pins ({pin})"
            ));
        };
        signed::verify(&self.library, change, &der)?;
        Ok(Some(hex))
    }
}

/// A write refused in an exchange: its writer, seq, code and reason.
fn refusal(change: &Value, code: &str, reason: String) -> Value {
    json!({
        "writer": change["writer"], "seq": change["seq"], "kind": change["kind"],
        "key": change["key"], "code": code, "reason": reason,
    })
}

/// Applies `changes` from node `from`, come through `via`, with the
/// certificates of their writers the message carries: the number of
/// documents that won here, and the writes refused.
fn apply<S: Store>(
    vault: &Vault<S>,
    changes: &[Value],
    certificates: &Value,
    via: &str,
    from: &Sender<'_>,
) -> Result<(usize, Vec<Value>), String> {
    let own = own_vault(vault)?;
    let signer = Signer::of(vault)?;
    let mut after = Vec::new();
    let mut refused = Vec::new();
    let won = vault.shared_transaction(|tx| {
        let mut state = state_of(tx)?;
        let retired = retired_of(&state);
        let mut won = 0;
        let mut trust = Trust::new(tx, &state, changes, certificates)?;
        if trust.new_root
            && let Some((id, fp)) = &trust.root
        {
            state["root"] = json!({ "vault_id": id, "fingerprint": fp });
        }
        let members = trust.members();
        // Writers one of whose writes was refused in this batch: their
        // later writes wait too, so `seen` never skips the refused one.
        let mut held_back: BTreeSet<String> = BTreeSet::new();
        for change in changes {
            let (Some(kind), Some(key), Some(writer), Some(seq)) = (
                change["kind"].as_str(),
                change["key"].as_str(),
                change["writer"].as_str(),
                change["seq"].as_u64(),
            ) else {
                continue;
            };
            // A member taken out of the library writes no more; a write
            // seen already is merged or superseded here, and its document
            // may have been collected since: never applied twice.
            if retired.contains(writer) || !unseen(&seen_of(&state["seen"]), writer, seq) {
                continue;
            }
            if writer == own {
                raise(&mut state["seen"], writer, seq);
                continue;
            }
            // An admission record is taken only as `Trust` checked it
            // (`crate::members`), and never written over.
            let doc = doc_key(kind, key);
            if kind == ADMISSION && !trust.taken.contains(&doc) {
                if tx.document(DOCS, &doc)?.is_some() {
                    // Held already, seen with it: kept as first taken.
                    continue;
                }
                let why = trust
                    .left
                    .get(&doc)
                    .cloned()
                    .unwrap_or_else(|| format!("admission record `{key}` is not taken"));
                log::warn!(target: "helios::node", "a write refused from {via}: {why}");
                refused.push(refusal(change, crate::members::CODE, why));
                held_back.insert(writer.to_string());
                continue;
            }
            // A write names its writer: the node exchanging, or a member
            // whose write it relays and holds (`crate::members`).
            if let Some(why) =
                crate::members::relay_refused(&members, writer, seq, from.vault_id, &from.seen)
            {
                // Not marked seen, and so not acknowledged (`seen` is this
                // node's acknowledgement): a write refused for a member
                // not heard of yet comes again once its admission has. A
                // vector holds a prefix of each writer's writes, so the
                // writer's later writes in this batch wait with it.
                log::info!(target: "helios::node", "a write refused from {via}: {why}");
                refused.push(refusal(change, "relay", why));
                held_back.insert(writer.to_string());
                continue;
            }
            // A write is its writer's own: signed with the key of the
            // certificate its admission pins (`crate::signed`).
            match trust.check(change) {
                Err(why) => {
                    // Not marked seen either: the writer's true write of
                    // that seq may still come.
                    // Nor its writer's later writes in this batch: a
                    // vector holds a prefix of each writer's writes.
                    log::warn!(target: "helios::node", "a write refused from {via}: {why}");
                    refused.push(refusal(change, signed::CODE, why));
                    held_back.insert(writer.to_string());
                    continue;
                }
                Ok(Some(cert)) => {
                    // Known to sign from now on, in this message too.
                    trust.signers.insert(writer.to_string());
                    if state["certs"][writer] != cert.as_str() {
                        state["certs"][writer] = json!(cert);
                    }
                    if state["signers"][writer] != true {
                        state["signers"][writer] = json!(true);
                    }
                }
                Ok(None) => {}
            }
            // A write that passes every check still waits when an earlier
            // write of its writer in this batch was refused: `seen` never
            // skips the refused one. Each refused write is listed with its
            // own reason above; one only held back is not refused.
            if held_back.contains(writer) {
                continue;
            }
            raise(&mut state["seen"], writer, seq);
            // A node removed from the library writes nothing in it any
            // more (`crate::members`), whoever relays its writes.
            if trust.roll.removed.contains_key(writer) {
                continue;
            }
            let at = change["at"].as_u64().unwrap_or(0);
            let doc = doc_key(kind, key);
            let incoming = Stamp {
                at,
                lc: change["lc"].as_u64().unwrap_or(0),
                writer,
                seq,
            };
            tx.observe_clock(incoming.hlc())?;
            let old = tx.document(DOCS, &doc)?;
            // A removal from the library is final: no later write names
            // the member again.
            if kind == MEMBER
                && old
                    .as_ref()
                    .is_some_and(|d| crate::members::is_removal(&d["value"]))
            {
                continue;
            }
            let held = old.as_ref().and_then(Stamp::of);
            // This write, or a later one of its writer, is held already.
            if held.is_some_and(|h| h.writer == writer && h.seq >= seq) {
                continue;
            }
            let mut stored = change.clone();
            if let Some((value, members)) = merged(kind, key, change, old.as_ref()) {
                // A set merges: nothing is lost, there is no conflict but
                // the register beside an album's members.
                let same = |d: &Value| {
                    d["value"] == value && (members.is_null() || d["members"] == members)
                };
                if old.as_ref().is_some_and(same) {
                    continue;
                }
                if let Some(list) = member_list(kind)
                    && let Some(old) = &old
                    && concurrent(change, old)
                    && without(change["value"].clone(), &[list])
                        != without(old["value"].clone(), &[list])
                {
                    conflict(tx, kind, key, change, old, via)?;
                }
                if !same(change) {
                    // Neither side held it all: a write of this node's,
                    // dated as the newer of the two.
                    let mine = state["seq"].as_u64().unwrap_or(0) + 1;
                    state["seq"] = json!(mine);
                    raise(&mut state["seen"], &own, mine);
                    let time = held.map_or(incoming.hlc(), |h| h.hlc().max(incoming.hlc()));
                    stored = write_doc(
                        kind,
                        key,
                        value,
                        &own,
                        mine,
                        time,
                        held.map_or(Value::Null, |h| h.as_base()),
                    );
                    if !members.is_null() {
                        stored["members"] = members;
                    }
                    signer.sign(&trust.library, &mut stored)?;
                }
            } else if let Some(old) = &old {
                // A version is named by its content: the same id made on
                // two nodes is the same edit, whoever made it, so no
                // conflict.
                if kind != VERSION && concurrent(change, old) {
                    conflict(tx, kind, key, change, old, via)?;
                }
                if held.is_some_and(|h| !incoming.wins(&h)) {
                    continue;
                }
            }
            let value = &stored["value"];
            mirror(tx, kind, key, value, writer, at, &mut after)?;
            tx.set(DOCS, &doc, Some(&stored))?;
            let applied = now_ms();
            tx.set(
                JOURNAL,
                &format!("{applied:016}\t{writer}\t{seq:012}"),
                Some(&json!({
                    "kind": kind, "key": key, "writer": writer, "seq": seq,
                    "written_at": at, "via": via, "applied_at": applied,
                    "deleted": value.is_null(),
                })),
            )?;
            won += 1;
        }
        tx.set(STATE, STATE_KEY, Some(&state))?;
        Ok(won)
    })?;
    let mut photos = BTreeSet::new();
    let mut folders = BTreeSet::new();
    let mut links = BTreeSet::new();
    let mut members = false;
    let mut versions = Vec::new();
    let mut purged: Vec<String> = Vec::new();
    for effect in after {
        match effect {
            After::Photo(value) => {
                if let Some(id) = remote_photo(vault, &own, &value)? {
                    photos.insert(id);
                }
            }
            After::Copy(key, value) => remote_copy(vault, &own, &key, &value)?,
            After::Field(id) => {
                photos.insert(id);
            }
            After::VFolder(key) => {
                folders.insert(key);
            }
            After::VLink(folder, photo) => {
                links.insert((folder, photo));
            }
            After::Member => members = true,
            After::Version(value) => versions.push(value),
            After::Purged(hex) => purged.push(hex),
        }
    }
    // A purge another node recorded: this node's copies of the photo
    // deleted (to the system trash, else for good), journaled.
    let purged: Vec<ImageId> = purged
        .iter()
        .filter_map(|h| ImageId::from_hex(h).ok())
        .filter(|id| vault.image(id).ok().flatten().is_some())
        .collect();
    if !purged.is_empty() {
        let bin = helios_library::trash::bin();
        helios_library::photo_trash::purge_local(vault, &purged, &*bin, "purged", now_secs())?;
        for id in &purged {
            vault.set_library_document(helios_library::photo_trash::TRASHED, &id.hex(), None)?;
        }
    }
    if members {
        crate::members::settle(vault)?;
    }
    held_fields(vault, &photos)?;
    settle_versions(vault, versions, &photos)?;
    settle_vfolders(vault, &folders, &links, &photos)?;
    Ok((won, refused))
}

/// Adds the versions received (`incoming`), and those held for a photo
/// of `photos` that came only now, to the `versions` table: each once its
/// photo and its parents are known, parents first. One whose photo is
/// not known here yet waits in its document until the photo's record
/// comes.
fn settle_versions<S: Store>(
    vault: &Vault<S>,
    incoming: Vec<Value>,
    photos: &BTreeSet<ImageId>,
) -> Result<(), String> {
    let mut waiting: Vec<Version> = Vec::new();
    let mut take = |value: &Value| match serde_json::from_value::<Version>(value.clone()) {
        Ok(v) => waiting.push(v),
        Err(e) => log::warn!(target: "helios::node", "a replicated version unread: {e}"),
    };
    incoming.iter().for_each(&mut take);
    if !photos.is_empty() {
        for (_, d) in vault.shared_documents(DOCS)? {
            if d["kind"] == VERSION
                && d["value"]["image"]
                    .as_str()
                    .and_then(|h| ImageId::from_hex(h).ok())
                    .is_some_and(|id| photos.contains(&id))
            {
                take(&d["value"]);
            }
        }
    }
    // Parents first: each pass adds what it can, until one adds nothing.
    loop {
        let mut left = Vec::new();
        let mut added = false;
        for v in waiting {
            if vault.version(&v.id)?.is_some() {
                continue;
            }
            let ready = vault.image(&v.image)?.is_some()
                && v.parents
                    .iter()
                    .map(|p| vault.version(p).map(|k| k.is_some()))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .all(|k| k);
            if !ready {
                left.push(v);
                continue;
            }
            match vault.add_version(&v) {
                Ok(_) => added = true,
                Err(e) => {
                    log::warn!(target: "helios::node", "a replicated version refused: {e}");
                }
            }
        }
        waiting = left;
        if !added || waiting.is_empty() {
            return Ok(());
        }
    }
}

/// For a document that merges, a set field, an album or a stack, what
/// the held write and `change` merge into: the value, and an album's or
/// a stack's members (null for a field). None for the others, and for a write from a node
/// that does not merge (a plain value).
fn merged(kind: &str, key: &str, change: &Value, held: Option<&Value>) -> Option<(Value, Value)> {
    // A write from before sets merged reads as its writer's adds.
    let as_set = |d: &Value, v: &Value| {
        if set::is_set(v) || !v.is_array() {
            return v.clone();
        }
        let s = Stamp::of(d);
        set::update(
            v,
            &set::present(v),
            s.map_or("", |s| s.writer),
            s.map_or(0, |s| s.seq),
        )
    };
    match kind {
        FIELD => {
            let (_, field) = field_key(key)?;
            if !SETS.contains(&field) || !set::is_set(&change["value"]) {
                return None;
            }
            let held = held.map_or(Value::Null, |d| as_set(d, &d["value"]));
            Some((set::merge(&held, &change["value"]), Value::Null))
        }
        ALBUM | STACK => {
            let list = member_list(kind)?;
            if !set::is_set(&change["members"]) {
                return None;
            }
            let held_members = held.map_or(Value::Null, |d| {
                if set::is_set(&d["members"]) {
                    d["members"].clone()
                } else {
                    as_set(d, &d["value"][list])
                }
            });
            let members = set::merge(&held_members, &change["members"]);
            // The rest of the album or stack (a stack's top) is a
            // register: the last writer's.
            let winner = match held.and_then(Stamp::of) {
                Some(h) if Stamp::of(change).is_some_and(|c| !c.wins(&h)) => held?,
                _ => change,
            };
            let mut value = winner["value"].clone();
            if value.is_object() {
                let order: Vec<String> = value[list]
                    .as_array()
                    .map(|l| l.iter().map(set::element).collect())
                    .unwrap_or_default();
                let images = set::ordered(&members, &order);
                if value.get(list).is_some() || !images.is_empty() {
                    value[list] = json!(images);
                }
            }
            Some((value, members))
        }
        _ => None,
    }
}

/// Records a conflict: `change` came without seeing `held`, the write
/// this node has of the same document. Both sides are kept, the winner
/// named, for the Decisions panel.
fn conflict<S: Store>(
    tx: &mut SharedTx<'_, S>,
    kind: &str,
    key: &str,
    change: &Value,
    held: &Value,
    via: &str,
) -> Result<(), String> {
    let (Some(new), Some(old)) = (Stamp::of(change), Stamp::of(held)) else {
        return Ok(());
    };
    let (winner, loser) = if new.wins(&old) {
        (change, held)
    } else {
        (held, change)
    };
    let side = |d: &Value| {
        json!({
            "writer": d["writer"], "seq": d["seq"], "at": d["at"], "lc": d["lc"],
            "value": d["value"],
        })
    };
    tx.set(
        CONFLICTS,
        &format!(
            "{kind}\t{key}\t{}\t{}",
            loser["writer"].as_str().unwrap_or_default(),
            loser["seq"].as_u64().unwrap_or(0)
        ),
        Some(&json!({
            "kind": kind, "key": key,
            "winner": side(winner), "loser": side(loser),
            "via": via, "seen_at": now_ms(),
        })),
    )
}

/// The conflicts this node has seen, oldest key first: each with its
/// document (`kind`, `key`), the `winner` and the `loser` (writer, seq,
/// at, value).
///
/// # Errors
/// The vault's.
pub fn conflicts<S: Store>(vault: &Vault<S>) -> Result<Vec<Value>, String> {
    Ok(vault
        .shared_documents(CONFLICTS)?
        .into_iter()
        .map(|(_, d)| d)
        .collect())
}

/// Writes the held field documents of `photos` into their fields: the
/// marks that came before their photo's record did.
fn held_fields<S: Store>(vault: &Vault<S>, photos: &BTreeSet<ImageId>) -> Result<(), String> {
    if photos.is_empty() {
        return Ok(());
    }
    let docs: Vec<Value> = vault
        .shared_documents(DOCS)?
        .into_iter()
        .map(|(_, d)| d)
        .filter(|d| d["kind"] == FIELD)
        .collect();
    vault.shared_transaction(|tx| {
        for d in &docs {
            let Some((id, field)) = d["key"].as_str().and_then(field_key) else {
                continue;
            };
            if !photos.contains(&id) || !tx.knows(&id)? {
                continue;
            }
            let value = field_value(&d["value"]);
            let who = sync_writer(d["writer"].as_str().unwrap_or("?"));
            tx.set_field(
                &id,
                field,
                value.as_ref(),
                &who,
                d["at"].as_u64().unwrap_or(0),
            )?;
        }
        Ok(())
    })
}

/// A field document's key: the photo and the field, when it is one that
/// replicates.
fn field_key(key: &str) -> Option<(ImageId, &str)> {
    let (image, field) = key.split_once('\t')?;
    let id = ImageId::from_hex(image).ok()?;
    FIELDS.contains(&field).then_some((id, field))
}

/// Writes a document that won into the storage namespace it mirrors.
fn mirror<S: Store>(
    tx: &mut SharedTx<'_, S>,
    kind: &str,
    key: &str,
    value: &Value,
    writer: &str,
    at: u64,
    after: &mut Vec<After>,
) -> Result<(), String> {
    match kind {
        FIELD => {
            let Some((id, field)) = field_key(key) else {
                return Ok(());
            };
            if tx.knows(&id)? {
                let value = field_value(value);
                tx.set_field(&id, field, value.as_ref(), &sync_writer(writer), at)?;
            } else {
                after.push(After::Field(id));
            }
            Ok(())
        }
        ALBUM => tx.set(COLLECTIONS, key, (!value.is_null()).then_some(value)),
        STACK => {
            if value.is_null() {
                return tx.set(STACKS, key, None);
            }
            let old = tx.document(STACKS, key)?;
            let mut doc = value.clone();
            for f in STACK_LOCAL {
                doc[*f] = old
                    .as_ref()
                    .and_then(|o| o.get(*f).cloned())
                    .unwrap_or(json!(false));
            }
            tx.set(STACKS, key, Some(&doc))
        }
        VERSION => {
            after.push(After::Version(value.clone()));
            Ok(())
        }
        SUPPORT => {
            if value.is_null() {
                return tx.set(VOLUMES, key, None);
            }
            let old = tx.document(VOLUMES, key)?.unwrap_or_else(|| json!({}));
            let local: Map<String, Value> = LOCAL_FIELDS
                .iter()
                .filter_map(|f| Some(((*f).to_string(), old.get(*f)?.clone())))
                .collect();
            let mut doc = without(value.clone(), &["owner"]);
            if let Some(o) = doc.as_object_mut() {
                o.extend(local);
                o.insert("format".into(), VOLUME_FORMAT.into());
            }
            tx.set(VOLUMES, key, Some(&doc))
        }
        COPY => {
            let mut parts = key.splitn(2, '\t');
            let (Some(image), Some(copy)) = (parts.next(), parts.next()) else {
                return Ok(());
            };
            let Some(at) = value["verified_at"].as_u64() else {
                return Ok(());
            };
            let mut doc = tx.document(VERIFIED, image)?.unwrap_or_else(|| json!({}));
            let kept = doc[copy].as_u64().unwrap_or(0);
            doc[copy] = json!(kept.max(at));
            tx.set(VERIFIED, image, Some(&doc))?;
            after.push(After::Copy(key.to_string(), value.clone()));
            Ok(())
        }
        RULE => {
            if value.is_null() {
                return tx.set(STRATEGIES, key, None);
            }
            let mut doc = value.clone();
            doc["format"] = json!(STRATEGY_FORMAT);
            tx.set(STRATEGIES, key, Some(&doc))
        }
        NODE => tx.set(NODE_PLACEMENT, key, (!value.is_null()).then_some(value)),
        PURGED => {
            if value.is_null() {
                return Ok(());
            }
            after.push(After::Purged(key.to_string()));
            tx.set(PURGED_NS, key, Some(value))
        }
        ADMISSION => {
            after.push(After::Member);
            tx.set(ADMISSIONS, key, (!value.is_null()).then_some(value))
        }
        MEMBER => {
            after.push(After::Member);
            tx.set(MEMBERS, key, (!value.is_null()).then_some(value))
        }
        VFOLDER => {
            after.push(After::VFolder(key.to_string()));
            Ok(())
        }
        VLINK => {
            if let Some((folder, photo)) = key.split_once('\t') {
                after.push(After::VLink(folder.to_string(), photo.to_string()));
            }
            Ok(())
        }
        PHOTO => {
            if !value.is_null() {
                after.push(After::Photo(value.clone()));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The wall clock, in seconds (an audit row's time).
pub(crate) fn now_secs() -> u64 {
    now_ms() / 1000
}

/// Writes `value` into the namespace a document of `kind` mirrors, as
/// this node's own: the next publish sees it changed and writes it, with
/// a fresh stamp, so it replicates (`crate::conflicts`, keeping a
/// conflict's other side). An album's or a stack's members are kept as
/// they are: only the rest of the value is written back.
pub(crate) fn write_back<S: Store>(
    vault: &Vault<S>,
    kind: &str,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let own = own_vault(vault)?;
    let mut after = Vec::new();
    vault.shared_transaction(|tx| {
        let mut value = value.clone();
        if let Some(list) = member_list(kind)
            && value.is_object()
            && let Some(held) = tx.document(DOCS, &doc_key(kind, key))?
        {
            value[list] = held["value"][list].clone();
        }
        mirror(tx, kind, key, &value, &own, now_ms(), &mut after)
    })
}

/// A remote node's photo record made a photo of this Library: its id.
fn remote_photo<S: Store>(
    vault: &Vault<S>,
    own: &str,
    value: &Value,
) -> Result<Option<ImageId>, String> {
    let node = value["node"].as_str().unwrap_or_default();
    if node.is_empty() || node == own {
        return Ok(None);
    }
    let Some(id) = value["image"]
        .as_str()
        .and_then(|h| ImageId::from_hex(h).ok())
    else {
        return Ok(None);
    };
    let partial = value["partial"]
        .as_str()
        .and_then(|h| helios_vault::parse_hash(h).ok())
        .unwrap_or(ContentHash([0; 32]));
    let support = value["support"]
        .as_str()
        .map_or_else(|| node_support(node), str::to_string);
    let path = value["path"].as_str().unwrap_or_default();
    let location = Location {
        path: remote_path(node, &support, path),
        size: value["size"].as_u64().unwrap_or(0),
        modified: value["modified"].as_u64().unwrap_or(0),
        last_verified: 0,
        volume: Some(VolumeId(support)),
        rel_path: Some(PathBuf::from(path)),
        presence: presence_of_link(node_online(vault, node)),
    };
    let image = Image {
        id,
        size: location.size,
        partial,
    };
    vault.know_remote_photo(&image, &location)?;
    Ok(Some(id))
}

/// A copy verified on another node's support, as a location of its image
/// here (when the image is known): what the strategy counts.
fn remote_copy<S: Store>(
    vault: &Vault<S>,
    own: &str,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let mut parts = key.splitn(3, '\t');
    let (Some(image), Some(volume), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
        return Ok(());
    };
    let Ok(id) = ImageId::from_hex(image) else {
        return Ok(());
    };
    let support = doc_key(SUPPORT, volume);
    let owner = vault
        .shared_documents(DOCS)?
        .into_iter()
        .find(|(k, _)| *k == support)
        .and_then(|(_, d)| d["value"]["owner"].as_str().map(str::to_string));
    // A copy on this node's own support is this node's to record.
    let Some(owner) = owner.filter(|o| o != own) else {
        return Ok(());
    };
    let location = Location {
        path: remote_path(&owner, volume, path),
        size: vault.image(&id)?.map_or(0, |i| i.size),
        modified: 0,
        last_verified: value["verified_at"].as_u64().unwrap_or(0),
        volume: Some(VolumeId(volume.to_string())),
        rel_path: Some(PathBuf::from(path)),
        presence: presence_of_link(node_online(vault, &owner)),
    };
    vault.know_remote_copy(&id, &location).map(drop)
}

/// Answers an exchange on the object socket: applies the caller's
/// changes, publishes this node's, and answers what the caller has not
/// seen.
pub(crate) fn answer<S: Store>(
    vault: &Vault<S>,
    header: &Value,
) -> Result<Value, objects::Refused> {
    let refused = |code: &str, message: String| objects::Refused {
        code: code.into(),
        message,
    };
    let vaulted = |e: String| refused("vault", e);
    let own = library_id(vault).map_err(vaulted)?;
    let theirs = header["library_id"].as_str().unwrap_or_default();
    if theirs != own {
        return Err(refused(
            "library",
            format!("this node holds library {own}, not library {theirs}: another library"),
        ));
    }
    let from = header["from"].as_str().unwrap_or_default();
    // A member removed from the library (`crate::members`) or taken out
    // of its exchange here ([`retire_member`]): one refusal for both.
    if crate::members::removed(vault, from)
        || retired_of(&state(vault).map_err(vaulted)?).contains(from)
    {
        return Err(refused(
            "removed",
            format!("node {from} was removed from library {own}"),
        ));
    }
    exchanged(vault).map_err(vaulted)?;
    // The edits made here before the caller's changes come are stamped
    // first: their clock time is not moved past what comes.
    publish(vault).map_err(vaulted)?;
    let changes = header["changes"].as_array().cloned().unwrap_or_default();
    let via = format!("vault {}", if from.is_empty() { "?" } else { from });
    let peer = Sender {
        vault_id: from,
        seen: seen_of(&header["seen"]),
    };
    let (_, refused) =
        apply(vault, &changes, &header["certificates"], &via, &peer).map_err(vaulted)?;
    publish(vault).map_err(vaulted)?;
    acknowledged(vault, from, &header["seen"], &header["acks"]).map_err(vaulted)?;
    let (changes, more, certificates) =
        changes_since(vault, &seen_of(&header["seen"])).map_err(vaulted)?;
    let state = state(vault).map_err(vaulted)?;
    let answer = json!({
        "ok": true,
        "library_id": own,
        "vault_id": own_vault(vault).map_err(vaulted)?,
        "seen": state["seen"],
        "acks": acks_of(&state),
        "changes": changes,
        "certificates": certificates,
        "more": more,
        "refused": refused,
    });
    collect(vault).map_err(vaulted)?;
    Ok(answer)
}

/// The members taken out of the library ([`retire_member`]).
fn retired_of(state: &Value) -> BTreeSet<String> {
    state["retired"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

/// What each other member has acknowledged, as this node knows it: its
/// version vector, by vault id (`acks` in `shared/state`). This node's
/// own is its `seen`, sent beside.
fn acks_of(state: &Value) -> Value {
    if state["acks"].is_object() {
        state["acks"].clone()
    } else {
        json!({})
    }
}

/// Keeps what an exchange taught of the members' vectors: the other
/// side's `seen` as its acknowledgement, and the vectors it knows of the
/// others. Vectors only rise: each is merged by the greater counter.
fn acknowledged<S: Store>(
    vault: &Vault<S>,
    other: &str,
    seen: &Value,
    acks: &Value,
) -> Result<(), String> {
    let own = own_vault(vault)?;
    vault.shared_transaction(|tx| {
        let mut state = state_of(tx)?;
        if !state["acks"].is_object() {
            state["acks"] = json!({});
        }
        let retired = retired_of(&state);
        let mut learn = |member: &str, vector: &Value| {
            if member.is_empty() || member == own || retired.contains(member) {
                return;
            }
            for (writer, seq) in seen_of(vector) {
                raise(&mut state["acks"][member], &writer, seq);
            }
        };
        learn(other, seen);
        for (member, vector) in acks.as_object().into_iter().flatten() {
            learn(member, vector);
        }
        tx.set(STATE, STATE_KEY, Some(&state))
    })
}

/// The members of this library whose acknowledgement a tombstone waits
/// for: this node and the library's current members (the admission
/// chain, `crate::members::Roll`), but the members taken out
/// ([`retire_member`]).
///
/// A library of no membership yet (its nodes paired, none enrolled)
/// falls back on this node, every writer it has seen and every node
/// whose vector it has heard of: there, a member no node has heard of
/// yet is not waited for.
fn members<S: Store>(
    tx: &SharedTx<'_, S>,
    state: &Value,
    own: &str,
) -> Result<BTreeSet<String>, String> {
    let retired = retired_of(state);
    let root = crate::members::root_of_state(state);
    let records = tx.documents(ADMISSIONS)?;
    let mut all: BTreeSet<String> = crate::members::Roll::of(
        root.as_ref().map(|(i, f)| (i.as_str(), f.as_str())),
        &records,
    )
    .members()
    .into_keys()
    .collect();
    if all.is_empty() {
        for list in [&state["seen"], &state["acks"]] {
            all.extend(
                list.as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| k.clone()),
            );
        }
    }
    all.insert(own.to_string());
    all.retain(|m| !retired.contains(m));
    Ok(all)
}

/// Whether every member has acknowledged the write `(writer, seq)`.
fn acked_by_all(
    acks: &BTreeMap<String, Seen>,
    members: &BTreeSet<String>,
    stamp: &Stamp<'_>,
) -> bool {
    members.iter().all(|m| {
        acks.get(m)
            .is_some_and(|v| !unseen(v, stamp.writer, stamp.seq))
    })
}

/// Whether a held document is a tombstone: a deletion (no value), or a
/// set holding removes ([`set::prune`]).
fn is_tombstone(doc: &Value) -> bool {
    doc["value"].is_null()
        || (set::is_set(&doc["value"]) && set::has_tombstones(&doc["value"]))
        || (set::is_set(&doc["members"]) && set::has_tombstones(&doc["members"]))
}

/// The tombstones this node holds, by document key.
///
/// # Errors
/// The vault's.
pub fn tombstones<S: Store>(vault: &Vault<S>) -> Result<Vec<String>, String> {
    Ok(vault
        .shared_documents(DOCS)?
        .into_iter()
        .filter(|(_, d)| is_tombstone(d))
        .map(|(k, _)| k)
        .collect())
}

/// Collects the tombstones every member has acknowledged: a deleted
/// document is forgotten, a set drops the adds its removes took. Never
/// one a member may not have seen: that member could still send the
/// add back. A write seen already is never applied again ([`apply`]), so
/// a collected deletion stays one. The number collected.
///
/// # Errors
/// The vault's.
pub fn collect<S: Store>(vault: &Vault<S>) -> Result<usize, String> {
    let own = own_vault(vault)?;
    vault.shared_transaction(|tx| {
        let state = state_of(tx)?;
        let members = members(tx, &state, &own)?;
        let mut acks: BTreeMap<String, Seen> = state["acks"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(m, v)| (m.clone(), seen_of(v)))
            .collect();
        acks.insert(own.clone(), seen_of(&state["seen"]));
        let mut collected = 0;
        for (key, doc) in tx.documents(DOCS)? {
            if !is_tombstone(&doc) {
                continue;
            }
            let Some(stamp) = Stamp::of(&doc) else {
                continue;
            };
            if !acked_by_all(&acks, &members, &stamp) {
                continue;
            }
            if doc["value"].is_null() {
                tx.set(DOCS, &key, None)?;
            } else {
                let mut pruned = doc.clone();
                for part in ["value", "members"] {
                    if set::is_set(&doc[part]) {
                        pruned[part] = set::prune(&doc[part]);
                    }
                }
                tx.set(DOCS, &key, Some(&pruned))?;
            }
            collected += 1;
        }
        Ok(collected)
    })
}

/// Takes the member `vault_id` out of this node's library: its writes
/// are refused from now on, an exchange with it too, and the tombstones
/// no longer wait for its acknowledgement. The hook the library
/// membership calls when a member is removed (`crate::members`), on the
/// node that removes it and on each node the removal reaches. Taking a
/// member out again changes nothing.
///
/// # Errors
/// This node's own id, or the vault's.
pub fn retire_member<S: Store>(vault: &Vault<S>, vault_id: &str) -> Result<(), String> {
    let own = own_vault(vault)?;
    if vault_id.is_empty() || vault_id == own {
        return Err("a node does not take itself out of its library".into());
    }
    vault.shared_transaction(|tx| {
        let mut state = state_of(tx)?;
        if retired_of(&state).contains(vault_id) {
            return Ok(());
        }
        if !state["retired"].is_object() {
            state["retired"] = json!({});
        }
        let seen = state["seen"][vault_id].as_u64().unwrap_or(0);
        state["retired"][vault_id] = json!({ "seen": seen });
        if let Some(acks) = state["acks"].as_object_mut() {
            acks.remove(vault_id);
        }
        tx.set(STATE, STATE_KEY, Some(&state))
    })
}

/// What one sync with a node did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// Documents received that won here.
    pub received: usize,
    /// Documents sent.
    pub sent: usize,
    /// Thumbnails fetched.
    pub thumbs: usize,
    /// The photos (their ids, hex) whose thumbnails were fetched: the
    /// Library's cells that can show them now.
    pub arrived: Vec<String>,
    /// Writes received and refused (a relay or a signature refused).
    pub refused: usize,
}

/// Exchanges the library documents with the known node `remote`, and
/// fetches the thumbnails of its photos into `thumbs` (this node's
/// thumbnail folder), when given: between the exchange's rounds, so a
/// long first exchange brings them as it goes, and after its last.
///
/// # Errors
/// The node cannot be reached, refused, or holds another library.
pub fn sync<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    thumbs: Option<&Path>,
) -> Result<Synced, String> {
    sync_telling(vault, remote, thumbs, &mut |_| {})
}

/// [`sync`], telling `arrived` the photos (ids, hex) whose thumbnails
/// came as each batch of them comes, between the exchange's rounds and
/// after its last: the Library's cells that can show them now.
///
/// # Errors
/// As [`sync`].
pub fn sync_telling<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    thumbs: Option<&Path>,
    arrived: &mut dyn FnMut(&[String]),
) -> Result<Synced, String> {
    // Its own reach first, then through each listening node known: a
    // member that listens nowhere is reached that way (`crate::broker`).
    let (link, token) = match crate::broker::routed(vault, remote) {
        Ok(link) => link,
        Err(e) => {
            crate::nodes::link_down(vault, remote)?;
            return Err(e);
        }
    };
    // The node answering is the one paired or learned: its certificate
    // is pinned, and the vault id it answers must be the one recorded.
    let expected = vault
        .known_node(remote)?
        .and_then(|d| d["vault_id"].as_str().map(str::to_string))
        .unwrap_or_default();
    // Thumbnails that failed in this exchange wait for the next one.
    let mut tried: BTreeSet<String> = BTreeSet::new();
    let mut fetched: Vec<String> = Vec::new();
    let mut between = |remote_vault: &str| {
        let Some(dir) = thumbs else { return };
        match fetch_thumbs(vault, remote, remote_vault, dir, &mut tried) {
            Ok(came) if !came.is_empty() => {
                arrived(&came);
                fetched.extend(came);
            }
            Ok(_) => {}
            Err(e) => log::info!(target: "helios::node", "thumbnails from {remote}: {e}"),
        }
    };
    let rounds = rounds(
        vault,
        remote,
        &format!("node {remote}"),
        &mut between,
        |header| {
            let mut header = header.clone();
            header["token"] = json!(token);
            let answer = objects::exchange(&link, &header).map_err(|e| {
                crate::nodes::object_link_failed(remote, &e);
                if e.code == "offline"
                    && let Err(down) = crate::nodes::link_down(vault, remote)
                {
                    return format!("{remote}: {e}; {down}");
                }
                format!("{remote}: {e}")
            })?;
            let answered = answer["vault_id"].as_str().unwrap_or_default();
            if !expected.is_empty() && answered != expected {
                return Err(format!(
                    "{remote}: identity: it answers as vault {answered}, not the vault {expected} \
                 it was recorded with"
                ));
            }
            Ok(answer)
        },
    );
    let (mut synced, remote_vault) = rounds?;
    crate::nodes::link_up(vault, remote)?;
    between(&remote_vault);
    synced.arrived = fetched;
    synced.thumbs = synced.arrived.len();
    Ok(synced)
}

/// The same exchange with a vault of this process, answered as its
/// object socket would (`library.exchange`): what tests of three nodes
/// and more use, with no link to open.
///
/// # Errors
/// The other vault refused, or holds another library.
pub fn sync_with<S: Store, T: Store>(vault: &Vault<S>, other: &Vault<T>) -> Result<Synced, String> {
    let label = format!("vault {}", own_vault(other)?);
    rounds(vault, &label, &label, &mut |_| {}, |header| {
        answer(other, header).map_err(|e| format!("{}: {}", e.code, e.message))
    })
    .map(|(synced, _)| synced)
}

/// The rounds of one exchange with `name`, each message sent by `send`,
/// the changes received journaled as come `via`, `between` told the other
/// side's vault id after each round another follows: what was sent and
/// received, and the other side's vault id.
fn rounds<S: Store>(
    vault: &Vault<S>,
    name: &str,
    via: &str,
    between: &mut dyn FnMut(&str),
    mut send: impl FnMut(&Value) -> Result<Value, String>,
) -> Result<(Synced, String), String> {
    let library = library_id(vault)?;
    let own = own_vault(vault)?;
    publish(vault)?;
    let mut synced = Synced::default();
    let mut theirs: Option<BTreeMap<String, u64>> = None;
    let mut remote_vault = String::new();
    for _ in 0..ROUNDS {
        let (outgoing, out_more, certificates) = match &theirs {
            Some(seen) => changes_since(vault, seen)?,
            None => (Vec::new(), true, json!({})),
        };
        let held = state(vault)?;
        let header = json!({
            "op": EXCHANGE, "library_id": library, "from": own,
            "seen": held["seen"], "acks": acks_of(&held), "changes": outgoing,
            "certificates": certificates,
        });
        let answer = send(&header)?;
        if answer["library_id"] != json!(library) {
            return Err(format!(
                "{name} holds another library ({})",
                answer["library_id"].as_str().unwrap_or("?")
            ));
        }
        answer["vault_id"]
            .as_str()
            .unwrap_or_default()
            .clone_into(&mut remote_vault);
        if retired_of(&held).contains(&remote_vault) {
            return Err(format!("{name} was taken out of the library"));
        }
        exchanged(vault)?;
        synced.sent += outgoing.len();
        let changes = answer["changes"].as_array().cloned().unwrap_or_default();
        let peer = Sender {
            vault_id: &remote_vault,
            seen: seen_of(&answer["seen"]),
        };
        let (won, refused) = apply(vault, &changes, &answer["certificates"], via, &peer)?;
        synced.received += won;
        synced.refused += refused.len();
        acknowledged(vault, &remote_vault, &answer["seen"], &answer["acks"])?;
        theirs = Some(seen_of(&answer["seen"]));
        let in_more = answer["more"] == json!(true);
        if !in_more && !out_more && outgoing.is_empty() {
            break;
        }
        between(&remote_vault);
    }
    collect(vault)?;
    Ok((synced, remote_vault))
}

/// How gently the library replicates: the exchanges with a node back
/// off while they bring nothing, and wait while the machine is busy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    /// The watch's period: the shortest wait between two exchanges.
    pub every: std::time::Duration,
    /// The longest wait, however long a node has been quiet.
    pub max_backoff: u32,
    /// The load per CPU above which the machine is busy (1.0: every CPU
    /// at work).
    pub busy_load: f64,
    /// The longest time rounds are skipped in a row while the machine is
    /// busy: past it, one round goes all the same, so a machine that is
    /// always busy (a desktop building all day) still replicates.
    pub max_busy_skip: std::time::Duration,
}

/// The longest time a busy machine skips its rounds in a row
/// ([`Pace::max_busy_skip`]).
pub const MAX_BUSY_SKIP: std::time::Duration = std::time::Duration::from_mins(5);

impl Pace {
    /// The watch's default: back off up to 16 periods, busy above 0.75
    /// of the CPUs.
    pub fn new(every: std::time::Duration) -> Self {
        Self {
            every,
            max_backoff: 16,
            busy_load: 0.75,
            max_busy_skip: MAX_BUSY_SKIP,
        }
    }

    /// Whether the round due at `now` is skipped, the machine being
    /// `busy`, rounds skipped since `skipping` (kept by the caller): a
    /// busy machine skips, never longer than [`Pace::max_busy_skip`] in a
    /// row; the round that goes ends the run of skips.
    pub fn skip(
        &self,
        busy: bool,
        now: std::time::Instant,
        skipping: &mut Option<std::time::Instant>,
    ) -> bool {
        if !busy {
            *skipping = None;
            return false;
        }
        match *skipping {
            None => {
                *skipping = Some(now);
                true
            }
            Some(since) if now.saturating_duration_since(since) >= self.max_busy_skip => {
                *skipping = None;
                false
            }
            Some(_) => true,
        }
    }

    /// The wait before the next exchange with a node whose last `quiet`
    /// exchanges brought nothing: the period, doubled with each quiet
    /// one, at most `max_backoff` periods.
    pub fn wait(&self, quiet: u32) -> std::time::Duration {
        let factor = 1u32
            .checked_shl(quiet.min(31))
            .unwrap_or(u32::MAX)
            .min(self.max_backoff.max(1));
        self.every * factor
    }

    /// Whether a machine with `load` (the 1-minute load average) on
    /// `cpus` CPUs is too busy to replicate now.
    pub fn busy(&self, load: f64, cpus: usize) -> bool {
        load / cpus.max(1) as f64 > self.busy_load
    }

    /// Whether this machine is busy now: its load average, where the
    /// system gives one (`/proc/loadavg`); never busy elsewhere.
    pub fn busy_now(&self) -> bool {
        let Ok(text) = std::fs::read_to_string("/proc/loadavg") else {
            return false;
        };
        let Some(load) = text
            .split_whitespace()
            .next()
            .and_then(|l| l.parse::<f64>().ok())
        else {
            return false;
        };
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        self.busy(load, cpus)
    }
}

/// Fetches the thumbnails of `remote`'s photos this node does not hold
/// yet into `dir`, those of `tried` aside (each one tried is added): the
/// photos whose thumbnails came. One that fails is left for the next
/// exchange.
fn fetch_thumbs<S: Store>(
    vault: &Vault<S>,
    remote: &str,
    remote_vault: &str,
    dir: &Path,
    tried: &mut BTreeSet<String>,
) -> Result<Vec<String>, String> {
    let held: BTreeSet<String> = vault
        .shared_documents(THUMBS)?
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let wanted: Vec<(ImageId, String)> = vault
        .shared_documents(DOCS)?
        .into_iter()
        .filter_map(|(_, d)| {
            let value = &d["value"];
            if d["kind"] != PHOTO || value["node"] != remote_vault {
                return None;
            }
            let thumb = ImageId::from_hex(value["thumb"].as_str()?).ok()?;
            let photo = value["image"].as_str()?.to_string();
            (!held.contains(&thumb.hex()) && !tried.contains(&thumb.hex()))
                .then_some((thumb, photo))
        })
        .collect();
    let mut fetched = Vec::new();
    for (thumb, photo) in wanted {
        tried.insert(thumb.hex());
        // By the photo's id: what the Library's thumbnail pool looks for
        // ([`remote_thumb`]); a newer thumbnail of the photo replaces it.
        match crate::photo_access::node_link::fetch_thumb(vault, remote, &thumb, &photo, dir) {
            Ok(_) => fetched.push(photo),
            Err(e) => {
                log::info!(target: "helios::node", "thumbnail {} from {remote}: {e}", thumb.hex());
            }
        }
    }
    Ok(fetched)
}

pub(crate) fn record_thumb<S: Store>(
    vault: &Vault<S>,
    thumb: &ImageId,
    photo: &str,
    file: &Path,
    own: bool,
) -> Result<(), String> {
    vault.shared_transaction(|tx| {
        tx.set(
            THUMBS,
            &thumb.hex(),
            Some(&json!({ "photo": photo, "path": file, "own": own })),
        )
    })
}

/// Publishes the JPEG at `file` as the thumbnail of `photo`, served to
/// the paired nodes: its hash.
///
/// # Errors
/// The file cannot be read, or the vault's.
pub fn publish_thumbnail<S: Store>(
    vault: &Vault<S>,
    photo: &ImageId,
    file: &Path,
) -> Result<ImageId, String> {
    let thumb = helios_library::import::hash_file(file)?;
    let file = std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))?;
    record_thumb(vault, &thumb, &photo.hex(), &file, true)?;
    Ok(thumb)
}

/// The file of a thumbnail object this node holds, by its hash: what the
/// object socket serves besides the photos' copies.
pub(crate) fn thumb_file<S: Store>(vault: &Vault<S>, thumb: &ImageId) -> Option<PathBuf> {
    let hex = thumb.hex();
    vault
        .shared_documents(THUMBS)
        .ok()?
        .into_iter()
        .find(|(k, _)| *k == hex)
        .and_then(|(_, d)| d["path"].as_str().map(PathBuf::from))
        .filter(|p| p.is_file())
}

/// The thumbnail this node holds for `photo` (its own, or one fetched
/// from the node holding the photo), as a file.
///
/// # Errors
/// The vault's.
pub fn thumbnail<S: Store>(vault: &Vault<S>, photo: &ImageId) -> Result<Option<PathBuf>, String> {
    let hex = photo.hex();
    Ok(vault
        .shared_documents(THUMBS)?
        .into_iter()
        .filter(|(_, d)| d["photo"] == hex)
        .filter_map(|(_, d)| d["path"].as_str().map(PathBuf::from))
        .find(|p| p.is_file()))
}

/// This node's library, for `nodes.library`: its id, what it has seen of
/// each writer, and its documents counted by kind.
///
/// # Errors
/// The vault's.
pub fn summary<S: Store>(vault: &Vault<S>) -> Result<Value, String> {
    let state = state(vault)?;
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    for (_, d) in vault.shared_documents(DOCS)? {
        if !d["value"].is_null() {
            *kinds
                .entry(d["kind"].as_str().unwrap_or("?").to_string())
                .or_default() += 1;
        }
    }
    Ok(json!({
        "library_id": state["library_id"],
        "seen": state["seen"],
        "documents": kinds,
        "tombstones": tombstones(vault)?.len(),
    }))
}

/// The file of the thumbnail fetched from another node for the photo
/// `photo` (its id, hex) in `dir` ([`thumbs_dir`]): `<photo>.jpg`.
pub fn remote_thumb(dir: &Path, photo: &str) -> PathBuf {
    dir.join(format!("{photo}.jpg"))
}

/// Where a node keeps the thumbnails it fetched from other nodes: beside
/// its own (`helios_thumbs::cache_dir`), in `nodes/`. The node owns this
/// folder: the desktop's thumbnail cache lists only its own shards, so
/// these files and the `.part` files of a fetch in flight are outside its
/// limit, its eviction and its clean-up.
pub fn thumbs_dir(vault_file: &Path) -> PathBuf {
    thumbs_dir_of(&helios_thumbs::cache_dir(vault_file))
}

/// [`thumbs_dir`] from the thumbnail cache's folder.
pub fn thumbs_dir_of(cache_dir: &Path) -> PathBuf {
    cache_dir.join("nodes")
}

/// Renders the thumbnail of each photo of this node's Library whose
/// original is at hand here and that has none published yet, into
/// `cache` (the node's thumbnail cache, `helios_thumbs::cache_dir`), and
/// publishes it ([`publish_thumbnail`]) for the paired nodes: how many
/// were made. It reads the file's embedded preview on the CPU
/// (`helios_thumbs::read`), as the Library's first read does: no GUI, no
/// GPU. A file with nothing readable as a picture is skipped.
///
/// # Errors
/// The vault's.
pub fn render_thumbnails<S: Store>(
    vault: &Vault<S>,
    cache: &helios_thumbs::ThumbCache,
) -> Result<usize, String> {
    let published: BTreeSet<String> = vault
        .shared_documents(THUMBS)?
        .into_iter()
        .filter(|(_, d)| d["own"] == json!(true))
        .filter_map(|(_, d)| d["photo"].as_str().map(str::to_string))
        .collect();
    let order = vault.read_order()?;
    let mut made = 0;
    for image in vault.images()? {
        let hex = image.id.hex();
        if published.contains(&hex) {
            continue;
        }
        let locations: Vec<Location> = vault
            .locations(&image.id)?
            .into_iter()
            .filter(|l| !l.is_remote())
            .collect();
        let Some(file) = order.file(&locations) else {
            continue;
        };
        let thumb = match helios_thumbs::read::read(&file.path, helios_thumbs::SMALL) {
            Ok(Some(thumb)) => thumb,
            Ok(None) => continue,
            Err(e) => {
                log::info!(target: "helios::node", "no thumbnail for {hex}: {e}");
                continue;
            }
        };
        let key = helios_thumbs::key_of(&hex);
        cache.put(&key, helios_thumbs::SMALL, &thumb)?;
        let jpeg = cache.dir().join(cache.file_of(&key, helios_thumbs::SMALL));
        publish_thumbnail(vault, &image.id, &jpeg)?;
        made += 1;
    }
    Ok(made)
}

/// The setting that limits [`Originals`], in GB.
pub const CACHE_MAX: &str = "library.remote.cache_max";
/// [`CACHE_MAX`]'s default: 20 GB.
pub const DEFAULT_CACHE_MAX_GB: f64 = 20.0;

/// [`CACHE_MAX`]'s value (GB) in bytes, at least 1 MB.
pub fn cache_max_bytes(gb: f64) -> u64 {
    (gb.max(0.001) * 1e9) as u64
}

/// The local cache of originals fetched from other nodes: its folder
/// and its size limit in bytes, kept by evicting the file used least
/// recently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Originals {
    pub dir: PathBuf,
    pub limit: u64,
}

impl Originals {
    /// The cache of a library whose catalogue is `vault_file`:
    /// `.helios/originals` beside it, limited to `limit` bytes.
    pub fn of(vault_file: &Path, limit: u64) -> Self {
        let library = vault_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self {
            dir: library.join(".helios").join("originals"),
            limit,
        }
    }

    /// The cached file of photo `id` (hex), named as its original `name`
    /// (its extension kept, for the readers that go by it).
    pub(crate) fn file(&self, id: &str, name: &Path) -> PathBuf {
        match name.extension() {
            Some(ext) => self.dir.join(format!("{id}.{}", ext.to_string_lossy())),
            None => self.dir.join(id),
        }
    }

    /// Removes the files used least recently until the cache holds at
    /// most its limit, `keep` aside: what was removed, in bytes.
    pub(crate) fn evict(&self, keep: &Path) -> u64 {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = dir
            .flatten()
            .filter(|e| e.path().extension().is_none_or(|x| x != "part"))
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                meta.is_file()
                    .then(|| (meta.modified().unwrap_or(UNIX_EPOCH), meta.len(), e.path()))
            })
            .collect();
        let mut held: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        let mut removed = 0;
        for (_, size, path) in files {
            if held <= self.limit {
                break;
            }
            if path == keep {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                held -= size;
                removed += size;
            }
        }
        removed
    }
}

/// Marks a cached original used now: the last the eviction takes.
pub(crate) fn touch(file: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(file) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Where a photo's original is read from.
enum Source {
    /// At hand: a file here, or the original already fetched.
    Here(PathBuf),
    /// On other nodes, the online ones first, to fetch into the cache.
    Remote(Vec<crate::photo_access::node_link::Remote>),
}

/// Where photo `photo`'s original is: here (a file of this node, or the
/// one fetched into `originals` from any node holding it), or on the
/// known nodes holding a copy.
fn source<S: Store>(
    vault: &Vault<S>,
    photo: &ImageId,
    originals: &Originals,
) -> Result<Source, String> {
    let locations = vault.locations(photo)?;
    let order = vault.read_order()?;
    let here: Vec<Location> = locations
        .iter()
        .filter(|l| !l.is_remote())
        .cloned()
        .collect();
    if let Some(file) = order.file(&here) {
        return Ok(Source::Here(file.path.clone()));
    }
    if !locations.iter().any(Location::is_remote) {
        return Err(format!("no copy of {} at hand", photo.hex()));
    }
    let remotes = crate::photo_access::node_link::remotes(vault, &locations)?;
    if remotes.is_empty() {
        return Err(format!("{}: on a node this one does not know", photo.hex()));
    }
    let hex = photo.hex();
    if let Some(file) = remotes
        .iter()
        .map(|r| r.file(originals, &hex))
        .find(|f| f.is_file())
    {
        touch(&file);
        return Ok(Source::Here(file));
    }
    Ok(Source::Remote(remotes))
}

/// How fetching an original from the nodes holding it ended.
enum Fetched {
    File(PathBuf),
    /// Every node holding it is offline (or went offline on the way):
    /// the last one's name, and why when a link was cut.
    Offline(String, Option<String>),
}

/// Fetches photo `photo`'s original from each online node of `remotes`
/// in turn until one gives it, `progress` told the bytes come and the
/// copy's size.
fn fetch_any<S: Store>(
    vault: &Vault<S>,
    photo: &ImageId,
    remotes: &[crate::photo_access::node_link::Remote],
    originals: &Originals,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Fetched, String> {
    use crate::photo_access::node_link::{Got, fetch_original};
    let hex = photo.hex();
    let mut ended = Fetched::Offline(
        remotes.first().map(|r| r.name.clone()).unwrap_or_default(),
        None,
    );
    let mut failed = None;
    for remote in remotes.iter().filter(|r| r.online) {
        let size = remote.copy.size;
        let file = remote.file(originals, &hex);
        match fetch_original(
            vault,
            &remote.node,
            photo,
            file,
            originals,
            &mut |held| progress(held, size),
            &|| false,
        ) {
            Ok(Got::File(file)) => return Ok(Fetched::File(file)),
            Ok(Got::Offline(e)) => ended = Fetched::Offline(remote.name.clone(), Some(e)),
            Err(e) => {
                log::info!(target: "helios::node", "original {hex} from {}: {e}", remote.name);
                failed = Some(e);
            }
        }
    }
    match (failed, ended) {
        (Some(e), Fetched::Offline(_, None)) => Err(e),
        (_, ended) => Ok(ended),
    }
}

/// The file to open photo `photo` full size from: its original at hand
/// here, else the copy of its original on another node, fetched over the
/// object link (`nodes::fetch`) into `originals` once, then read from
/// there. `progress` is told the bytes come and the file's size while it
/// comes. Only the photo asked is fetched.
///
/// # Errors
/// No copy of the photo here nor on a known node; its node offline
/// (`on <node>, offline`); the fetch failed.
pub fn original<S: Store>(
    vault: &Vault<S>,
    photo: &ImageId,
    originals: &Originals,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    match source(vault, photo, originals)? {
        Source::Here(file) => Ok(file),
        Source::Remote(remotes) => match fetch_any(vault, photo, &remotes, originals, progress)? {
            Fetched::File(file) => Ok(file),
            Fetched::Offline(name, None) => Err(format!("on {name}, offline")),
            Fetched::Offline(name, Some(e)) => Err(format!("on {name}, offline: {e}")),
        },
    }
}

/// Brings a photo's original to this node, for a full-size open.
pub const ORIGINAL_FETCH: &str = "library.original.fetch";
/// The kind of the job an original's fetch reports as; its id is
/// `remote-original-<photo>`.
pub const ORIGINAL_JOB: &str = "remote-original";

/// The id of the job fetching photo `photo`'s (hex) original.
pub fn original_job(photo: &str) -> String {
    format!("{ORIGINAL_JOB}-{photo}")
}

/// Brings the thumbnails of photos held on other nodes here, now: what
/// a display showing them asks, rather than wait for the link watch, which
/// fetches them only after its whole library exchange (hours, for a NAS's
/// first one).
pub const THUMBS_FETCH: &str = "library.thumbs.fetch";

/// Fetches the thumbnails of the photos `params["photos"]` (ids, hex)
/// from the nodes that hold them, into the thumbnails fetched from other
/// nodes (`.helios/thumbs/nodes`, beside `originals`, the originals'
/// cache: [`thumbs_dir`]). Answers, per photo, its file (`path`), its node
/// offline (`node`, `offline`), or why it could not come (`error`).
///
/// # Errors
/// No `photos`, this node keeps nothing from other nodes, or the vault's.
pub fn fetch_thumbnails<S: Store>(
    vault: &Vault<S>,
    originals: Option<&Path>,
    params: &Value,
) -> Result<Value, String> {
    let photos: Vec<String> = params["photos"]
        .as_array()
        .ok_or("`photos`: the photos' ids (hex)")?
        .iter()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    let dir = originals
        .and_then(Path::parent)
        .map(|helios| helios.join("thumbs").join("nodes"))
        .ok_or("this node keeps no thumbnails from other nodes")?;
    let wanted: BTreeSet<&str> = photos.iter().map(String::as_str).collect();
    // Each photo's node (its vault id) and published thumbnail.
    let mut published: BTreeMap<String, (String, ImageId)> = BTreeMap::new();
    for (_, d) in vault.shared_documents(DOCS)? {
        let value = &d["value"];
        if d["kind"] != PHOTO {
            continue;
        }
        let (Some(image), Some(node), Some(thumb)) = (
            value["image"].as_str(),
            value["node"].as_str(),
            value["thumb"].as_str(),
        ) else {
            continue;
        };
        if wanted.contains(image)
            && let Ok(thumb) = ImageId::from_hex(thumb)
        {
            published.insert(image.to_string(), (node.to_string(), thumb));
        }
    }
    let known = vault.known_nodes()?;
    let mut answers = serde_json::Map::new();
    for hex in photos {
        let file = remote_thumb(&dir, &hex);
        let answer = if file.is_file() {
            json!({ "path": file })
        } else if let Some((node_vault, thumb)) = published.get(&hex) {
            match known
                .iter()
                .find(|(_, d)| d["vault_id"] == json!(node_vault))
            {
                None => json!({ "error": "on a node this one does not know" }),
                Some((node, doc)) => {
                    let name = doc["name"].as_str().unwrap_or(node).to_string();
                    if doc["state"] == "online" {
                        // The node-link driver's fetch: the one way a
                        // thumbnail comes from another node.
                        match crate::photo_access::node_link::fetch_thumb(
                            vault, node, thumb, &hex, &dir,
                        ) {
                            Ok(file) => json!({ "path": file }),
                            Err(e) => json!({ "node": name, "error": e }),
                        }
                    } else {
                        json!({ "node": name, "offline": true })
                    }
                }
            }
        } else {
            json!({ "error": "its node has published no thumbnail of it yet" })
        };
        answers.insert(hex, answer);
    }
    Ok(json!({ "thumbnails": answers }))
}

/// The commands on the originals: [`ORIGINAL_FETCH`], [`THUMBS_FETCH`].
pub fn original_specs() -> Vec<crate::commands::CommandSpec> {
    use crate::commands::{CommandSpec, Need, object};
    vec![
        CommandSpec::new(ORIGINAL_FETCH, "Fetch a photo's original from its node", "Library")
            .needs(Need::Vault)
            .params(object(&[
                (
                    "photo",
                    json!({ "type": "string", "description": "the photo's id (hex)" }),
                    true,
                ),
                (
                    "plan",
                    json!({ "type": "boolean",
                            "description": "only say where it is (`node`, `online`, `here`), fetch nothing" }),
                    false,
                ),
                (
                    "cache_max",
                    json!({ "type": "number", "exclusiveMinimum": 0,
                            "description": format!("the originals' cache limit in GB ({CACHE_MAX}, {DEFAULT_CACHE_MAX_GB} when not given)") }),
                    false,
                ),
            ])),
        CommandSpec::new(
            THUMBS_FETCH,
            "Fetch the thumbnails of photos held on other nodes",
            "Library",
        )
        .needs(Need::Vault)
        .params(object(&[(
            "photos",
            json!({ "type": "array", "items": { "type": "string" },
                    "description": "the photos' ids (hex)" }),
            true,
        )])),
    ]
}

/// `library.original.fetch`: photo `photo`'s original brought to this
/// node, into the originals' cache in `dir` (limited by `cache_max`, GB).
/// A fetch over the object link runs as a job ([`original_job`], kind
/// [`ORIGINAL_JOB`]) on `jobs`, its progress the bytes come; the answer
/// waits for it.
///
/// It answers `path` (the file to open) once it is here; `offline: true`
/// and `node` (its name) when its node is not reached, nothing fetched;
/// with `plan`, only where it is: `here`, `node` and `online`.
///
/// # Errors
/// No originals' cache on this node, a photo id that is not one, no copy
/// of the photo anywhere known, or the fetch failed.
pub fn fetch_original<S: Store>(
    vault: &Vault<S>,
    jobs: &helios_core::jobs::Jobs,
    dir: Option<&Path>,
    params: &Value,
) -> Result<Value, String> {
    use helios_core::jobs::{Progress, Start};
    let hex = params["photo"].as_str().unwrap_or_default();
    let photo = ImageId::from_hex(hex).map_err(|e| format!("`photo` {hex}: {e}"))?;
    let dir = dir.ok_or("this node keeps no originals from other nodes")?;
    let gb = params["cache_max"].as_f64().unwrap_or(DEFAULT_CACHE_MAX_GB);
    let originals = Originals {
        dir: dir.to_path_buf(),
        limit: cache_max_bytes(gb),
    };
    let hex = photo.hex();
    let plan = params["plan"] == true;
    match source(vault, &photo, &originals)? {
        Source::Here(file) if plan => Ok(json!({ "photo": hex, "here": true, "path": file })),
        Source::Here(file) => Ok(json!({ "photo": hex, "path": file })),
        // The first node it would come from: an online one when any is.
        Source::Remote(remotes) if plan => Ok(json!({
            "photo": hex, "here": false, "node": remotes[0].name, "online": remotes[0].online,
        })),
        Source::Remote(remotes) if !remotes[0].online => {
            Ok(json!({ "photo": hex, "node": remotes[0].name, "offline": true }))
        }
        Source::Remote(remotes) => {
            let size = remotes[0].copy.size;
            let job = jobs.start(
                Start::new(
                    &original_job(&hex),
                    &format!("Fetching from {}", remotes[0].name),
                    ORIGINAL_JOB,
                )
                .images([hex.clone()])
                .total(size)
                .not_cancellable(),
            );
            let got = fetch_any(vault, &photo, &remotes, &originals, &mut |held, size| {
                job.progress(Progress::new().counts(held, size).item(&hex));
            });
            match got {
                Ok(Fetched::File(file)) => {
                    job.finished_result(json!({ "path": file }));
                    let from = remotes
                        .iter()
                        .find(|r| r.file(&originals, &hex) == file)
                        .map_or(&remotes[0].name, |r| &r.name);
                    Ok(json!({ "photo": hex, "node": from, "path": file }))
                }
                Ok(Fetched::Offline(name, reason)) => {
                    let said = reason.as_deref().unwrap_or("offline");
                    job.failed(&format!("on {name}, offline: {said}"));
                    Ok(crate::photo_access::node_link::offline_answer(
                        &hex,
                        &name,
                        reason.as_deref(),
                    ))
                }
                Err(e) => {
                    job.failed(&e);
                    Err(e)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_vault::MemoryStore;

    fn vault_in(library: Option<&str>) -> (Vault<MemoryStore>, String) {
        let vault = Vault::new(MemoryStore::default());
        let id = crate::nodes::run(&vault, crate::nodes::PAIRING, &json!({})).unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string();
        if let Some(library) = library {
            join(&vault, library).unwrap();
        }
        (vault, id)
    }

    /// A write of `third` to its placement document.
    fn write(seq: u64, value: Value) -> Value {
        json!({ "kind": NODE, "key": "third", "writer": "third", "seq": seq,
                "at": seq, "lc": 0, "base": null, "value": value })
    }

    #[test]
    fn a_refused_relayed_write_is_neither_seen_nor_acknowledged() {
        let (one, one_id) = vault_in(None);
        let library = library_id(&one).unwrap();
        let (two, two_id) = vault_in(Some(&library));
        // Two relays writes 1 to 3 of a third node, its vector saying it
        // holds only the first: the first is taken, the others refused.
        let header = |changes: Vec<Value>| {
            json!({ "op": EXCHANGE, "library_id": library, "from": two_id,
                    "seen": { "third": 1 }, "acks": {}, "changes": changes })
        };
        let answer = answer(
            &one,
            &header(vec![
                write(1, json!({ "placement": "preferred" })),
                write(2, Value::Null),
                write(3, json!({ "placement": "avoid" })),
            ]),
        )
        .unwrap();
        assert_eq!(answer["seen"]["third"], 1, "{answer}");
        assert!(
            tombstones(&one).unwrap().is_empty(),
            "the deletion is refused"
        );
        // Two hears one's vector as its acknowledgement: no refused write.
        sync_with(&two, &one).unwrap();
        let acks = acks_of(&state(&two).unwrap());
        assert_eq!(acks[&one_id]["third"], 1, "{acks}");
    }
}
