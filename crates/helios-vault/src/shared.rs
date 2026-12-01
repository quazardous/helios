//! The library documents paired nodes share (`docs/design/network-backup.md`,
//! section 12, "Sharing the library between nodes"): what one node knows
//! of the supports, verified copies, strategy rules and photo records,
//! last writer per key, before sync's change log exists.
//!
//! The vault only keeps the documents; what they mean and how they travel
//! belong to `helios-node-core`'s `shared` module. The namespaces:
//!
//! - [`STATE`]: this vault's library id, its change counter (`seq`) and
//!   what it has seen of each writer (`seen`, a version vector);
//! - [`DOCS`]: the shared documents, one per `<kind>\t<key>`, each with
//!   its value and its last write (writer, sequence, time);
//! - [`JOURNAL`]: every document a remote write changed here, who wrote
//!   it, on which node and through which link;
//! - [`THUMBS`]: this node's thumbnail objects, by their hash (the ones it
//!   publishes and the ones it fetched and caches);
//! - [`CONFLICTS`]: the concurrent writes to one document this node saw,
//!   both sides kept, for the Decisions panel to show later.
//!
//! A replication of the vault (sync) leaves [`STATE`] and [`THUMBS`] out:
//! they are this node's.
//!
//! **What replicates** is declared once, in [`REPLICATED`]: each kind of
//! document with the vault table or namespace it mirrors. Only data
//! classified library-wide ([`crate::scope`]) may be listed; a test keeps
//! it so. The photo fields that replicate are [`FIELDS`].
//!
//! **The merge** is per document, last writer wins, but for the sets
//! ([`SETS`] and an album's members, [`set`]): those merge adds and
//! removes, an add-wins set. Otherwise: a write's [`Stamp`]
//! is its time, its writer (a vault id) and that writer's counter; the
//! greater `(time, writer)` wins ([`Stamp::wins`]), so two writes at the
//! same millisecond are ordered by vault id, the same on every node.
//! Each write names the write it replaced on its node (`base`); a remote
//! write whose base is not the write held here, from another writer and
//! with another value, was made without seeing it: a conflict
//! ([`concurrent`]), resolved by the same rule and recorded.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::catalog::FieldChanged;
use crate::collections::COLLECTIONS;
use crate::fields::{
    COPYRIGHT, CREATOR, DESCRIPTION, LABELS, PICKED, RATING, REJECTED, ROTATION, TAGS, TITLE,
};
use crate::{AuditEntry, Image, ImageId, LibraryFlag, Location, Store, Vault};

/// This vault's library state (one document, key [`STATE_KEY`]).
pub const STATE: &str = "shared/state";
/// The key of the state document.
pub const STATE_KEY: &str = "state";
/// The shared documents.
pub const DOCS: &str = "shared/docs";
/// The remote writes applied here.
pub const JOURNAL: &str = "shared/journal";
/// The thumbnail objects this node holds, by hash.
pub const THUMBS: &str = "shared/thumbs";
/// The concurrent writes seen here, by `<kind>\t<key>\t<losing writer>\t<its seq>`.
pub const CONFLICTS: &str = "shared/conflicts";

/// A support's terms (`storage/volumes`).
pub const SUPPORT: &str = "support";
/// A verified copy (`storage/verified`).
pub const COPY: &str = "copy";
/// A backup strategy rule (`storage/strategies`).
pub const RULE: &str = "rule";
/// A photo record (the `images` table).
pub const PHOTO: &str = "photo";
/// A node's placement preference (`storage/node_placement`).
pub const NODE: &str = "node";
/// One field of one photo (`<image>\t<field>`, the `fields` table).
pub const FIELD: &str = "field";
/// A collection: an album, a smart album, a set, a quick collection
/// (`library/collections`).
pub const ALBUM: &str = "album";

/// A virtual folder (a global key, `<vault id>:<local id>` of the node
/// that made it; the `vfolders` table).
pub const VFOLDER: &str = "vfolder";
/// A photo linked to a virtual folder (`<folder key>\t<image>`; the
/// `vfolder_photos` table).
pub const VLINK: &str = "vlink";
/// A member node of the library, by vault id (`nodes/members`).
pub const MEMBER: &str = "member";

/// This node's virtual folder ids by global key (`{ "local": id }`): a
/// folder id is local to each vault, so the documents name folders by
/// a key of their own. This node's, never exchanged.
pub const VFOLDER_IDS: &str = "shared/vfolder_ids";
/// The key each local folder is published under (`{ "key": .. }`), by
/// local id. This node's, never exchanged.
pub const VFOLDER_KEYS: &str = "shared/vfolder_keys";

/// A kind of shared document and the vault data it mirrors.
#[derive(Clone, Copy, Debug)]
pub struct Replicated {
    pub kind: &'static str,
    /// The table or document namespace, as [`crate::scope::SCOPES`]
    /// names it.
    pub mirrors: &'static str,
}

/// Every kind of document the library exchange carries. Each mirrors
/// library-wide data only.
pub const REPLICATED: &[Replicated] = &[
    Replicated {
        kind: SUPPORT,
        mirrors: crate::storage::VOLUMES,
    },
    Replicated {
        kind: COPY,
        mirrors: crate::storage::VERIFIED,
    },
    Replicated {
        kind: RULE,
        mirrors: crate::storage::STRATEGIES,
    },
    Replicated {
        kind: NODE,
        mirrors: crate::storage::NODE_PLACEMENT,
    },
    Replicated {
        kind: PHOTO,
        mirrors: "images",
    },
    Replicated {
        kind: FIELD,
        mirrors: "fields",
    },
    Replicated {
        kind: ALBUM,
        mirrors: COLLECTIONS,
    },
    Replicated {
        kind: VFOLDER,
        mirrors: "vfolders",
    },
    Replicated {
        kind: VLINK,
        mirrors: "vfolder_photos",
    },
    Replicated {
        kind: MEMBER,
        mirrors: crate::nodes::MEMBERS,
    },
];

/// The photo fields that replicate: the person's marks and the free
/// fields a person writes. Capture metadata is read from the file on each
/// node.
pub const FIELDS: &[&str] = &[
    RATING,
    REJECTED,
    PICKED,
    LABELS,
    TAGS,
    TITLE,
    DESCRIPTION,
    CREATOR,
    COPYRIGHT,
    ROTATION,
];

/// The fields that are sets and merge as add-wins sets ([`set`]): two
/// nodes adding at once both keep their element.
pub const SETS: &[&str] = &[LABELS, TAGS];

/// Add-wins sets (an observed-remove set, kept compact): each element
/// holds, per writer that added it, `[a, r]`: the counter of that
/// writer's last add, and the greatest of its adds a remove saw. An
/// element is in the set while one writer has `a > r`. An add is tagged
/// with its writer's fresh counter; a remove raises `r` to `a` for the
/// adds it saw, so it never takes away an add it did not see, and a
/// remove of an element never seen changes nothing. Merging takes the
/// greater `a` and `r` of each, so it is commutative, associative and
/// idempotent. A set is `{ "orset": { element: { writer: [a, r] } } }`.
pub mod set {
    use serde_json::{Map, Value, json};

    /// The add and remove tags of a set (empty for anything else).
    fn tags(set: &Value) -> Map<String, Value> {
        set["orset"].as_object().cloned().unwrap_or_default()
    }

    fn pair(v: &Value) -> (u64, u64) {
        (v[0].as_u64().unwrap_or(0), v[1].as_u64().unwrap_or(0))
    }

    /// Whether `value` is a set (not a plain value or a legacy array).
    pub fn is_set(value: &Value) -> bool {
        value["orset"].is_object()
    }

    /// The elements in the set, sorted. A plain array (a whole value
    /// written before sets merged) is its own elements.
    pub fn present(set: &Value) -> Vec<String> {
        if let Some(list) = set.as_array() {
            let mut out: Vec<String> = list.iter().map(element).collect();
            out.sort();
            out.dedup();
            return out;
        }
        tags(set)
            .into_iter()
            .filter(|(_, by)| {
                by.as_object()
                    .is_some_and(|by| by.values().any(|t| pair(t).0 > pair(t).1))
            })
            .map(|(e, _)| e)
            .collect()
    }

    /// A value's element as a string.
    pub fn element(v: &Value) -> String {
        v.as_str().map_or_else(|| v.to_string(), str::to_string)
    }

    /// The two sets merged.
    pub fn merge(a: &Value, b: &Value) -> Value {
        let mut out = tags(a);
        for (e, by) in tags(b) {
            let held = out.entry(e).or_insert_with(|| json!({}));
            for (w, t) in by.as_object().into_iter().flatten() {
                let (a2, r2) = pair(t);
                let (a1, r1) = pair(&held[w]);
                held[w] = json!([a1.max(a2), r1.max(r2)]);
            }
        }
        json!({ "orset": out })
    }

    /// The set `set` (or a plain array, read as added by `writer` at
    /// `seq`) after `writer`, at counter `seq`, made it hold `wanted`:
    /// what it lacks added, what it holds and `wanted` lacks removed.
    pub fn update(set: &Value, wanted: &[String], writer: &str, seq: u64) -> Value {
        let mut out = if set.is_array() {
            let mut out = Map::new();
            for e in present(set) {
                out.insert(e, json!({ writer: [seq, 0] }));
            }
            out
        } else {
            tags(set)
        };
        let held = present(&json!({ "orset": out.clone() }));
        for e in wanted {
            if !held.contains(e) {
                let by = out.entry(e.clone()).or_insert_with(|| json!({}));
                let r = pair(&by[writer]).1;
                by[writer] = json!([seq.max(r + 1), r]);
            }
        }
        for e in held.iter().filter(|e| !wanted.contains(e)) {
            if let Some(by) = out.get_mut(e).and_then(Value::as_object_mut) {
                for t in by.values_mut() {
                    let (a, r) = pair(t);
                    *t = json!([a, a.max(r)]);
                }
            }
        }
        json!({ "orset": out })
    }

    /// `order`'s elements that are in `set`, in that order, then the
    /// others of `set`, sorted: a list's order kept through a merge.
    pub fn ordered(set: &Value, order: &[String]) -> Vec<String> {
        let present = present(set);
        let mut out: Vec<String> = order
            .iter()
            .filter(|e| present.contains(e))
            .cloned()
            .collect();
        out.dedup();
        for e in present {
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out
    }
}

/// The last write of a shared document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp<'a> {
    /// When, in ms.
    pub at: u64,
    /// The vault id that wrote it.
    pub writer: &'a str,
    /// That writer's change counter.
    pub seq: u64,
}

impl<'a> Stamp<'a> {
    /// The stamp of a shared document (`at`, `writer`, `seq`).
    pub fn of(doc: &'a Value) -> Option<Self> {
        Some(Self {
            at: doc["at"].as_u64().unwrap_or(0),
            writer: doc["writer"].as_str()?,
            seq: doc["seq"].as_u64()?,
        })
    }

    /// Whether this write beats `held`: the later, and at the same
    /// millisecond the greater vault id, so every node picks the same.
    pub fn wins(&self, held: &Stamp<'_>) -> bool {
        (self.at, self.writer, self.seq) > (held.at, held.writer, held.seq)
    }

    /// The `base` a write that replaces this one names.
    pub fn as_base(&self) -> Value {
        json!({ "writer": self.writer, "seq": self.seq })
    }
}

/// Whether the remote write `change` was made without seeing the write
/// `held` this node has of the same document: another writer, another
/// value, and a base that is not `held`.
pub fn concurrent(change: &Value, held: &Value) -> bool {
    let (Some(new), Some(old)) = (Stamp::of(change), Stamp::of(held)) else {
        return false;
    };
    if new.writer == old.writer || change["value"] == held["value"] {
        return false;
    }
    change["base"] != old.as_base()
}

/// A version vector: for each writer, the highest counter seen.
pub type Seen = BTreeMap<String, u64>;

/// The vector a `seen` JSON object holds.
pub fn seen_of(seen: &Value) -> Seen {
    seen.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `seen` lacks the write `(writer, seq)`: what an exchange sends.
pub fn unseen(seen: &Seen, writer: &str, seq: u64) -> bool {
    seq > seen.get(writer).copied().unwrap_or(0)
}

/// Raises `seen` to hold `(writer, seq)`; never lowers it.
pub fn raise(seen: &mut Value, writer: &str, seq: u64) {
    if !seen.is_object() {
        *seen = json!({});
    }
    let held = seen[writer].as_u64().unwrap_or(0);
    seen[writer] = json!(held.max(seq));
}

/// Namespaces a library transaction may touch: its own, the storage
/// documents, the collections and the members it mirrors.
fn allowed(namespace: &str) -> Result<(), String> {
    if namespace.starts_with("shared/")
        || namespace.starts_with("storage/")
        || namespace == COLLECTIONS
        || namespace == crate::nodes::MEMBERS
    {
        Ok(())
    } else {
        Err(format!(
            "`{namespace}` is not a shared, storage or collections namespace"
        ))
    }
}

/// The library and storage documents, inside one transaction.
pub struct SharedTx<'a, S: Store> {
    store: &'a mut S,
    /// The fields a remote write changed, announced once committed.
    changed: Vec<FieldChanged>,
    /// Whether the catalog moved (a field or a collection).
    moved: bool,
}

impl<S: Store> SharedTx<'_, S> {
    /// A document of a library or storage namespace.
    pub fn document(&self, namespace: &str, key: &str) -> Result<Option<Value>, String> {
        allowed(namespace)?;
        self.store.document(namespace, key)
    }

    /// Every document of a library or storage namespace, by key.
    pub fn documents(&self, namespace: &str) -> Result<Vec<(String, Value)>, String> {
        allowed(namespace)?;
        self.store.documents(namespace)
    }

    /// Keeps (or with `None` forgets) a document of a library or storage
    /// namespace.
    pub fn set(&mut self, namespace: &str, key: &str, doc: Option<&Value>) -> Result<(), String> {
        allowed(namespace)?;
        if namespace == COLLECTIONS {
            self.moved = true;
        }
        self.store.set_document(namespace, key, doc)
    }

    /// Every virtual folder, by id (the root among them).
    pub fn vfolders(&self) -> Result<Vec<crate::vfolders::VFolder>, String> {
        self.store.vfolders()
    }

    /// Every link of a Library photo to a virtual folder.
    pub fn vfolder_links(&self) -> Result<Vec<(crate::vfolders::FolderId, ImageId)>, String> {
        self.store.vfolder_links()
    }

    /// Writes a virtual folder's row as a remote write left it.
    pub fn put_vfolder(&mut self, folder: &crate::vfolders::VFolder) -> Result<(), String> {
        self.moved = true;
        self.store.put_vfolder(folder)
    }

    /// Forgets a virtual folder a remote write deleted (refused while it
    /// holds a folder or a photo).
    pub fn remove_vfolder(&mut self, id: crate::vfolders::FolderId) -> Result<bool, String> {
        self.moved = true;
        self.store.remove_vfolder(id)
    }

    /// Links (`on`) or unlinks a known photo to a virtual folder: whether
    /// it changed.
    pub fn link_vfolder(
        &mut self,
        folder: crate::vfolders::FolderId,
        photo: &ImageId,
        on: bool,
    ) -> Result<bool, String> {
        let changed = if on {
            self.store.link_vfolder(folder, photo)?
        } else {
            self.store.unlink_vfolder(folder, photo)?
        };
        self.moved |= changed;
        Ok(changed)
    }

    /// Whether the image `id` is known here.
    pub fn knows(&self, id: &ImageId) -> Result<bool, String> {
        Ok(self.store.image(id)?.is_some())
    }

    /// One of a known image's replicated fields ([`FIELDS`]).
    pub fn field(&self, id: &ImageId, name: &str) -> Result<Option<Value>, String> {
        replicated_field(name)?;
        self.store.field(id, name)
    }

    /// Writes a replicated field of a known image as a remote write left
    /// it, with its audit row (`who`: the writer's), in this transaction.
    /// False when it held that value already.
    pub fn set_field(
        &mut self,
        id: &ImageId,
        name: &str,
        value: Option<&Value>,
        who: &str,
        at: u64,
    ) -> Result<bool, String> {
        replicated_field(name)?;
        let old = self.store.field(id, name)?;
        if old.as_ref() == value {
            return Ok(false);
        }
        self.store.set_field(id, name, value)?;
        let entry = AuditEntry {
            seq: 0,
            at,
            who: who.into(),
            job: None,
            image: *id,
            field: name.into(),
            old: old.clone(),
            new: value.cloned(),
        };
        let seq = self.store.add_audit(&entry)?;
        self.changed.push(FieldChanged {
            image: id.hex(),
            field: name.into(),
            old,
            new: value.cloned(),
            who: who.into(),
            job: None,
            audit: seq,
        });
        self.moved = true;
        Ok(true)
    }
}

fn replicated_field(name: &str) -> Result<(), String> {
    if FIELDS.contains(&name) {
        Ok(())
    } else {
        Err(format!("`{name}` is not a replicated field"))
    }
}

impl<S: Store> Vault<S> {
    /// Runs `f` over the library and storage documents in one
    /// transaction: kept whole when it succeeds, not at all when it fails.
    pub fn shared_transaction<T>(
        &self,
        f: impl FnOnce(&mut SharedTx<'_, S>) -> Result<T, String>,
    ) -> Result<T, String> {
        let (value, changed, moved) = self.transaction(|store| {
            let mut tx = SharedTx {
                store,
                changed: Vec::new(),
                moved: false,
            };
            let value = f(&mut tx)?;
            Ok((value, tx.changed, tx.moved))
        })?;
        if let Some(bus) = &self.bus {
            for event in &changed {
                bus.publish("vault", None, event);
            }
        }
        if moved {
            self.catalog.lock().expect("catalog lock").version += 1;
        }
        Ok(value)
    }

    /// Every document of a library or storage namespace, read outside a
    /// write.
    pub fn shared_documents(&self, namespace: &str) -> Result<Vec<(String, Value)>, String> {
        allowed(namespace)?;
        self.read(|s| s.documents(namespace))
    }

    /// Records a photo whose file sits on another node: the image, put in
    /// the Library, and its `location` there (a place no file of this
    /// machine has). Whether it was new to the Library.
    pub fn know_remote_photo(&self, image: &Image, location: &Location) -> Result<bool, String> {
        let new = self.transaction(|store| {
            store.add_image(image)?;
            store.put_location(&image.id, location)?;
            let on = store.library_flag(&image.id)?.is_some_and(|f| f.in_library);
            if !on {
                store.set_library_flag(&image.id, &LibraryFlag::added())?;
            }
            Ok(!on)
        })?;
        self.placed([image.id]);
        Ok(new)
    }

    /// Records a copy of a known image on another node's support: its
    /// `location`, the Library flag left as it is. False when the image
    /// is not known here.
    pub fn know_remote_copy(&self, id: &ImageId, location: &Location) -> Result<bool, String> {
        let known = self.transaction(|store| {
            if store.image(id)?.is_none() {
                return Ok(false);
            }
            store.put_location(id, location)?;
            Ok(true)
        })?;
        if known {
            self.placed([*id]);
        }
        Ok(known)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::MemoryStore;

    #[test]
    fn a_shared_transaction_touches_library_and_storage_namespaces_only() {
        let vault = Vault::new(MemoryStore::default());
        vault
            .shared_transaction(|tx| {
                tx.set(DOCS, "support\tuuid:1", Some(&json!({ "v": 1 })))?;
                tx.set("storage/volumes", "uuid:1", Some(&json!({ "name": "A" })))
            })
            .unwrap();
        assert_eq!(vault.shared_documents(DOCS).unwrap().len(), 1);
        assert!(
            vault
                .shared_transaction(|tx| tx.set("nodes/secrets", "n", None))
                .is_err()
        );
        assert!(vault.shared_documents("nodes/self").is_err());
    }

    #[test]
    fn only_library_wide_data_replicates() {
        use crate::scope::{Scope, declared, scope_of};
        for r in REPLICATED {
            assert!(
                declared(r.mirrors),
                "`{}` mirrors `{}`, which `scope::SCOPES` does not declare",
                r.kind,
                r.mirrors
            );
            assert_eq!(
                scope_of(r.mirrors),
                Scope::Library,
                "`{}` mirrors `{}`, which is node-local: it must not replicate",
                r.kind,
                r.mirrors
            );
        }
        let kinds: Vec<_> = REPLICATED.iter().map(|r| r.kind).collect();
        let mut unique = kinds.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), kinds.len(), "a kind listed twice: {kinds:?}");
        // The replicated fields live in the `fields` table, which is
        // library-wide, and each is a field a person writes.
        assert!(kinds.contains(&FIELD));
        for name in FIELDS {
            let spec = crate::fields::spec(name).unwrap();
            assert!(!spec.read_only, "`{name}` is read from the file");
        }
    }

    fn doc(writer: &str, seq: u64, at: u64, value: Value, base: Value) -> Value {
        json!({ "writer": writer, "seq": seq, "at": at, "value": value, "base": base })
    }

    #[test]
    fn the_last_writer_wins_and_a_tie_goes_to_the_greater_vault_id() {
        let early = doc("b", 1, 100, json!(3), Value::Null);
        let late = doc("a", 7, 200, json!(5), Value::Null);
        let (early, late) = (Stamp::of(&early).unwrap(), Stamp::of(&late).unwrap());
        assert!(late.wins(&early));
        assert!(!early.wins(&late));
        // The same millisecond: the vault id decides, the same everywhere.
        let a = doc("a", 9, 100, json!(1), Value::Null);
        let b = doc("b", 1, 100, json!(2), Value::Null);
        let (a, b) = (Stamp::of(&a).unwrap(), Stamp::of(&b).unwrap());
        assert!(b.wins(&a));
        assert!(!a.wins(&b));
        assert!(!a.wins(&a), "a write never beats itself");
    }

    #[test]
    fn a_write_that_did_not_see_the_held_one_is_a_conflict() {
        let held = doc("a", 3, 100, json!(4), Value::Null);
        // Made on top of the held write: no conflict.
        let after = doc("b", 1, 200, json!(2), json!({ "writer": "a", "seq": 3 }));
        assert!(!concurrent(&after, &held));
        // Made on top of an older one, or of nothing: a conflict.
        let blind = doc("b", 1, 200, json!(2), json!({ "writer": "a", "seq": 2 }));
        assert!(concurrent(&blind, &held));
        assert!(concurrent(&doc("b", 1, 50, json!(2), Value::Null), &held));
        // The same value reached twice, or the same writer: none.
        assert!(!concurrent(&doc("b", 1, 200, json!(4), Value::Null), &held));
        assert!(!concurrent(&doc("a", 4, 200, json!(1), Value::Null), &held));
    }

    #[test]
    fn a_version_vector_says_what_is_unseen_and_only_rises() {
        let mut seen = json!({});
        raise(&mut seen, "a", 3);
        raise(&mut seen, "a", 2);
        raise(&mut seen, "b", 1);
        assert_eq!(seen, json!({ "a": 3, "b": 1 }));
        let vector = seen_of(&seen);
        assert!(!unseen(&vector, "a", 3));
        assert!(unseen(&vector, "a", 4));
        assert!(unseen(&vector, "c", 1));
    }

    #[test]
    fn a_remote_field_write_is_audited_and_announced_in_its_transaction() {
        let bus = std::sync::Arc::new(helios_core::Bus::new());
        let vault = Vault::new(MemoryStore::default()).with_bus(bus.clone());
        let image = Image {
            id: ImageId(helios_core::ContentHash([7; 32])),
            size: 1,
            partial: helios_core::ContentHash([7; 32]),
        };
        vault
            .transaction(|s| s.add_image(&image).map(drop))
            .unwrap();
        let version = vault.catalog_version();
        let wrote = vault
            .shared_transaction(|tx| {
                assert!(tx.knows(&image.id)?);
                tx.set_field(&image.id, RATING, Some(&json!(4)), "sync:a", 9)
            })
            .unwrap();
        assert!(wrote);
        assert!(vault.catalog_version() > version);
        let audit = vault.audit(&image.id).unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].who, "sync:a");
        assert_eq!(bus.since(0).len(), 1);
        // A field that does not replicate is refused.
        assert!(
            vault
                .shared_transaction(|tx| tx.set_field(&image.id, "camera", None, "sync:a", 9))
                .is_err()
        );
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn concurrent_adds_to_a_set_both_survive() {
        let base = set::update(&json!({}), &names(&["Sea"]), "a", 1);
        let on_a = set::update(&base, &names(&["Sea", "Rome"]), "a", 2);
        let on_b = set::update(&base, &names(&["Sea", "Paris"]), "b", 1);
        let merged = set::merge(&on_a, &on_b);
        assert_eq!(set::present(&merged), names(&["Paris", "Rome", "Sea"]));
        // Either way round, and again: the same.
        assert_eq!(merged, set::merge(&on_b, &on_a));
        assert_eq!(merged, set::merge(&merged, &on_a));
    }

    #[test]
    fn an_add_beats_a_concurrent_remove_of_what_it_did_not_see() {
        let base = set::update(&json!({}), &names(&["Sea"]), "a", 1);
        // B removes Sea; C, apart, adds Sea again (a fresh add of its own).
        let on_b = set::update(&base, &[], "b", 1);
        let on_c = set::update(&json!({}), &names(&["Sea"]), "c", 1);
        assert!(set::present(&on_b).is_empty());
        let merged = set::merge(&set::merge(&base, &on_b), &on_c);
        assert_eq!(set::present(&merged), names(&["Sea"]), "the add wins");
        // The remove took what it saw: A's add stays removed.
        let without_c = set::merge(&base, &on_b);
        assert!(set::present(&without_c).is_empty());
        // Re-added by the writer who removed it, it is back.
        let again = set::update(&without_c, &names(&["Sea"]), "b", 2);
        assert_eq!(set::present(&set::merge(&base, &again)), names(&["Sea"]));
    }

    #[test]
    fn a_remove_of_an_element_never_seen_changes_nothing() {
        let on_a = set::update(&json!({}), &names(&["Sea"]), "a", 1);
        // B never saw Sea: its set without it removes nothing.
        let on_b = set::update(&json!({}), &names(&["Rome"]), "b", 1);
        let on_b = set::update(&on_b, &names(&["Rome"]), "b", 2);
        let merged = set::merge(&on_a, &on_b);
        assert_eq!(set::present(&merged), names(&["Rome", "Sea"]));
        // A plain array, as a whole value written before, reads as its
        // elements and updates as added by its writer.
        let legacy = json!(["b", "a", "a"]);
        assert_eq!(set::present(&legacy), names(&["a", "b"]));
        let next = set::update(&legacy, &names(&["a"]), "w", 3);
        assert_eq!(set::present(&next), names(&["a"]));
        assert_eq!(
            set::ordered(&merged, &names(&["Sea", "Gone"])),
            names(&["Sea", "Rome"]),
            "a list's order kept, the rest after"
        );
    }
}
