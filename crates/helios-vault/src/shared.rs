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
//! ([`SETS`], an album's and a stack's members, [`set`]): those merge adds and
//! removes, an add-wins set. Otherwise: a write's [`Stamp`]
//! is its hybrid logical clock time ([`Hlc`]: wall time in ms and a
//! logical counter), its writer (a vault id) and that writer's counter;
//! the greater `(time, writer)` wins ([`Stamp::wins`]), so two writes at
//! the same clock time are ordered by vault id, the same on every node.
//! A field is stamped when it is edited ([`record_edit`], [`EDITS`]), not
//! when its node publishes it.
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
/// This vault's hybrid logical clock (one document, key [`CLOCK_KEY`]):
/// the greatest [`Hlc`] it stamped or received. This node's, never
/// exchanged.
pub const CLOCK: &str = "shared/clock";
/// The key of the clock document.
pub const CLOCK_KEY: &str = "clock";
/// The clock time each replicated field was edited at, by
/// `<image>\t<field>`, until its next publish stamps the write with it.
/// This node's, never exchanged.
pub const EDITS: &str = "shared/edits";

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

/// A stack (its id; the `stacks` namespace): its members merge as an
/// add-wins set, as an album's do, its top is the last writer's.
pub const STACK: &str = "stack";
/// A version of a photo's edit (its id; the `versions` table): the photo
/// it is a version of (its master), its parents and its edit. A version
/// is named by its content, so it never changes: it is only added.
pub const VERSION: &str = "version";

/// A virtual folder (a global key, `<vault id>:<local id>` of the node
/// that made it; the `vfolders` table).
pub const VFOLDER: &str = "vfolder";
/// A photo linked to a virtual folder (`<folder key>\t<image>`; the
/// `vfolder_photos` table).
pub const VLINK: &str = "vlink";
/// A photo purged from the Library trash, by hex id (`library/purged`):
/// each node deletes its own copies on it.
pub const PURGED: &str = "purged";
/// The namespace a purge is recorded in, the Library trash's
/// (`helios_library::photo_trash::PURGED`, a library document).
pub const PURGED_NS: &str = "library/purged";
/// A member node of the library, by vault id (`nodes/members`).
pub const MEMBER: &str = "member";
/// An admission or removal record of a member node, by
/// `<member>\t<by>\t<act>` (`nodes/admissions`): append-only.
pub const ADMISSION: &str = "admission";

/// This node's virtual folder ids by global key (`{ "local": id }`): a
/// folder id is local to each vault, so the documents name folders by
/// a key of their own. A folder deleted here keeps its entry, marked
/// `retired`, until its deletion is published ([`retire_folder_key`]):
/// a folder id the vault hands out again is a new folder, never the
/// deleted one under its old key. This node's, never exchanged.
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
        kind: STACK,
        mirrors: crate::stacks::STACKS,
    },
    Replicated {
        kind: VERSION,
        mirrors: "versions",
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
        kind: PURGED,
        mirrors: PURGED_NS,
    },
    Replicated {
        kind: MEMBER,
        mirrors: crate::nodes::MEMBERS,
    },
    Replicated {
        kind: ADMISSION,
        mirrors: crate::nodes::ADMISSIONS,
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

    /// The set with its tombstones dropped: the adds a remove took (`a <=
    /// r`), and the elements left with none. What it holds is the same.
    /// Only safe once every member has seen the removes ([`super`]'s
    /// callers check the version vectors): a member that had not could
    /// bring an add back.
    pub fn prune(set: &Value) -> Value {
        let mut out = Map::new();
        for (e, by) in tags(set) {
            let live: Map<String, Value> = by
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, t)| pair(t).0 > pair(t).1)
                .map(|(w, t)| (w.clone(), t.clone()))
                .collect();
            if !live.is_empty() {
                out.insert(e, Value::Object(live));
            }
        }
        json!({ "orset": out })
    }

    /// Whether `set` holds a tombstone [`prune`] would drop.
    pub fn has_tombstones(set: &Value) -> bool {
        prune(set) != json!({ "orset": tags(set) })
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

/// A hybrid logical clock time: wall time in ms and a logical counter.
/// A node's clock ([`CLOCK`]) never goes back: a local event takes the
/// later of its time and the wall clock ([`Hlc::tick`]), a received one
/// moves it past what came ([`Hlc::observe`]), so a write made after
/// seeing another is stamped after it, whatever the two machines' wall
/// clocks say. A stamp written before the clock existed (no `lc`) reads
/// as counter 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hlc {
    /// The wall time part, in ms.
    pub at: u64,
    /// The logical counter, for events at the same `at`.
    pub lc: u64,
}

impl Hlc {
    /// The time a document holds (`at`, `lc`; missing: 0).
    pub fn of(doc: &Value) -> Self {
        Self {
            at: doc["at"].as_u64().unwrap_or(0),
            lc: doc["lc"].as_u64().unwrap_or(0),
        }
    }

    /// The clock after a local event at wall time `now`: later than it
    /// was, and than `now`.
    #[must_use]
    pub fn tick(self, now: u64) -> Self {
        if now > self.at {
            Self { at: now, lc: 0 }
        } else {
            Self {
                at: self.at,
                lc: self.lc + 1,
            }
        }
    }

    /// The clock after receiving `remote` at wall time `now`: later than
    /// it was, than `remote` and than `now`.
    #[must_use]
    pub fn observe(self, remote: Self, now: u64) -> Self {
        let at = self.at.max(remote.at).max(now);
        let lc = match (at == self.at, at == remote.at) {
            (true, true) => self.lc.max(remote.lc) + 1,
            (true, false) => self.lc + 1,
            (false, true) => remote.lc + 1,
            (false, false) => 0,
        };
        Self { at, lc }
    }
}

fn read_clock<S: Store + ?Sized>(store: &S) -> Result<Hlc, String> {
    Ok(store
        .document(CLOCK, CLOCK_KEY)?
        .map_or_else(Hlc::default, |d| Hlc::of(&d)))
}

fn write_clock<S: Store + ?Sized>(store: &mut S, clock: Hlc) -> Result<(), String> {
    store.set_document(
        CLOCK,
        CLOCK_KEY,
        Some(&json!({ "at": clock.at, "lc": clock.lc })),
    )
}

/// The wall clock, in ms.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Records that `field` of `image` was edited now: the clock ticks, and
/// the time is kept ([`EDITS`]) for the write that publishes it. Called
/// in the edit's transaction, for the fields that replicate.
pub(crate) fn record_edit<S: Store + ?Sized>(
    store: &mut S,
    image: &ImageId,
    field: &str,
) -> Result<(), String> {
    if !FIELDS.contains(&field) {
        return Ok(());
    }
    let clock = read_clock(store)?.tick(now_ms());
    write_clock(store, clock)?;
    store.set_document(
        EDITS,
        &format!("{}\t{field}", image.hex()),
        Some(&json!({ "at": clock.at, "lc": clock.lc })),
    )
}

/// Marks the global key of the virtual folder `id` retired, when it has
/// one: the folder is deleted here, its next publish says so, and a
/// folder that gets the same local id later gets a key of its own.
/// Called in the deletion's transaction.
pub(crate) fn retire_folder_key<S: Store + ?Sized>(
    store: &mut S,
    id: crate::vfolders::FolderId,
) -> Result<(), String> {
    let local = id.to_string();
    let Some(key) = store
        .document(VFOLDER_KEYS, &local)?
        .and_then(|d| d["key"].as_str().map(str::to_string))
    else {
        return Ok(());
    };
    store.set_document(VFOLDER_KEYS, &local, None)?;
    store.set_document(
        VFOLDER_IDS,
        &key,
        Some(&json!({ "local": id, "retired": true })),
    )
}

/// Gives the virtual folder `id`, put back by an undo or a redo, the key
/// it had before its deletion retired it, when that deletion is not
/// published yet.
pub(crate) fn restore_folder_key<S: Store + ?Sized>(
    store: &mut S,
    id: crate::vfolders::FolderId,
) -> Result<(), String> {
    let local = id.to_string();
    if store.document(VFOLDER_KEYS, &local)?.is_some() {
        return Ok(());
    }
    let Some((key, _)) = store
        .documents(VFOLDER_IDS)?
        .into_iter()
        .find(|(_, d)| d["retired"] == json!(true) && d["local"].as_u64() == Some(id))
    else {
        return Ok(());
    };
    store.set_document(VFOLDER_IDS, &key, Some(&json!({ "local": id })))?;
    store.set_document(VFOLDER_KEYS, &local, Some(&json!({ "key": key })))
}

/// The last write of a shared document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp<'a> {
    /// When, in ms: the wall part of the writer's clock.
    pub at: u64,
    /// The logical part of the writer's clock (0 for a stamp written
    /// before the clock).
    pub lc: u64,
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
            lc: doc["lc"].as_u64().unwrap_or(0),
            writer: doc["writer"].as_str()?,
            seq: doc["seq"].as_u64()?,
        })
    }

    /// The stamp's clock time.
    pub fn hlc(&self) -> Hlc {
        Hlc {
            at: self.at,
            lc: self.lc,
        }
    }

    /// Whether this write beats `held`: the later clock time, and at the
    /// same time the greater vault id, so every node picks the same.
    pub fn wins(&self, held: &Stamp<'_>) -> bool {
        (self.at, self.lc, self.writer, self.seq) > (held.at, held.lc, held.writer, held.seq)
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
/// documents, the collections, the stacks, the members and the purges it
/// mirrors.
fn allowed(namespace: &str) -> Result<(), String> {
    if namespace.starts_with("shared/")
        || namespace == PURGED_NS
        || namespace.starts_with("storage/")
        || namespace == COLLECTIONS
        || namespace == crate::stacks::STACKS
        || namespace == crate::nodes::MEMBERS
        || namespace == crate::nodes::ADMISSIONS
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
        if namespace == COLLECTIONS || namespace == crate::stacks::STACKS {
            self.moved = true;
        }
        self.store.set_document(namespace, key, doc)
    }

    /// Ticks this vault's clock for a write made now: its time.
    pub fn tick_clock(&mut self) -> Result<Hlc, String> {
        let clock = read_clock(self.store)?.tick(now_ms());
        write_clock(self.store, clock)?;
        Ok(clock)
    }

    /// Moves this vault's clock past `remote`, a time received.
    pub fn observe_clock(&mut self, remote: Hlc) -> Result<Hlc, String> {
        let clock = read_clock(self.store)?.observe(remote, now_ms());
        write_clock(self.store, clock)?;
        Ok(clock)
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
    ///
    /// Once the node binds the photo to a volume (its scan of the volumes
    /// runs after the import that found it), the record names the volume
    /// and the path inside it: the place it named before, on no volume of
    /// that node, is the same file and goes, so the photo is not counted
    /// twice in the folders tree.
    pub fn know_remote_photo(&self, image: &Image, location: &Location) -> Result<bool, String> {
        let place = crate::Place::parse(&location.path.to_string_lossy());
        let new = self.transaction(|store| {
            store.add_image(image)?;
            if place.volume.is_some() {
                for old in store.locations(&image.id)? {
                    let was = crate::Place::parse(&old.path.to_string_lossy());
                    if was.node == place.node && was.volume.is_none() && was.is_folder() {
                        store.remove_location(&old.path)?;
                    }
                }
            }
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

    /// A node's photo first published on no volume (`node:<id>`, its
    /// absolute path), then bound to the volume holding it: one place
    /// stays, the volume's, so its folder is not counted twice.
    #[test]
    fn a_remote_photo_bound_to_a_volume_leaves_its_place_on_no_volume() {
        use crate::storage::VolumeId;
        let vault = Vault::new(MemoryStore::default());
        let image = Image {
            id: crate::ImageId(helios_core::ContentHash([1; 32])),
            size: 10,
            partial: helios_core::ContentHash([1; 32]),
        };
        let at = |key: &str, volume: &str, rel: &str| Location {
            volume: Some(VolumeId(volume.into())),
            rel_path: Some(rel.into()),
            ..Location::seen(key.into(), 10, 1, 1)
        };
        let bare = at(
            "helios-node:nas/node:nas//srv/photo/M20/a.jpg",
            "node:nas",
            "/srv/photo/M20/a.jpg",
        );
        vault.know_remote_photo(&image, &bare).unwrap();
        // Another node's place for the same photo stays.
        let other = at("helios-node:pi/node:pi//p/a.jpg", "node:pi", "/p/a.jpg");
        vault.know_remote_photo(&image, &other).unwrap();
        let bound = at(
            "helios-node:nas/uuid:zfs/M20/a.jpg",
            "uuid:zfs",
            "M20/a.jpg",
        );
        vault.know_remote_photo(&image, &bound).unwrap();
        let mut paths: Vec<_> = vault
            .locations(&image.id)
            .unwrap()
            .into_iter()
            .map(|l| l.path.to_string_lossy().into_owned())
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "helios-node:nas/uuid:zfs/M20/a.jpg",
                "helios-node:pi/node:pi//p/a.jpg"
            ]
        );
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
    fn the_clock_never_goes_back_and_moves_past_what_it_receives() {
        // Monotonic: a local event is later than the last, even when the
        // wall clock stands still or goes back.
        let t0 = Hlc::default().tick(1000);
        assert_eq!(t0, Hlc { at: 1000, lc: 0 });
        let t1 = t0.tick(1000);
        let t2 = t1.tick(900);
        assert!(t0 < t1 && t1 < t2, "{t0:?} {t1:?} {t2:?}");
        assert_eq!(t2, Hlc { at: 1000, lc: 2 });
        assert_eq!(t2.tick(1500), Hlc { at: 1500, lc: 0 });
        // A remote stamp merged: later than both, whichever is ahead.
        let here = Hlc { at: 2000, lc: 4 };
        let same = here.observe(Hlc { at: 2000, lc: 9 }, 1500);
        assert_eq!(same, Hlc { at: 2000, lc: 10 });
        let behind = here.observe(Hlc { at: 1000, lc: 50 }, 1500);
        assert_eq!(behind, Hlc { at: 2000, lc: 5 });
        let ahead = here.observe(Hlc { at: 3000, lc: 1 }, 1500);
        assert_eq!(ahead, Hlc { at: 3000, lc: 2 });
        assert_eq!(
            here.observe(Hlc { at: 10, lc: 0 }, 5000),
            Hlc { at: 5000, lc: 0 }
        );
    }

    #[test]
    fn a_node_whose_clock_lags_still_stamps_after_what_it_saw() {
        // Node B's wall clock is a minute behind A's. A writes; B receives
        // it, then writes: B's write is later, though B's wall clock says
        // otherwise, and stays later until B's wall clock catches up.
        let a_write = Hlc::default().tick(60_000);
        let b_clock = Hlc::default().tick(1000).observe(a_write, 1001);
        let b_write = b_clock.tick(1002);
        assert!(b_write > a_write, "{b_write:?} after {a_write:?}");
        let b_doc = json!({ "writer": "a", "seq": 1, "at": b_write.at, "lc": b_write.lc });
        let a_doc = json!({ "writer": "b", "seq": 1, "at": a_write.at, "lc": a_write.lc });
        // The vault ids favour A: the clock decides before them.
        assert!(Stamp::of(&b_doc).unwrap().wins(&Stamp::of(&a_doc).unwrap()));
        // A stamp written before the clock reads as counter 0, so it
        // orders as it did by time and vault id.
        let old = json!({ "writer": "z", "seq": 1, "at": 60_000 });
        assert_eq!(Hlc::of(&old), Hlc { at: 60_000, lc: 0 });
        assert!(Stamp::of(&b_doc).unwrap().wins(&Stamp::of(&old).unwrap()));
        assert!(
            Stamp::of(&old)
                .unwrap()
                .wins(&Stamp::of(&json!({ "writer": "y", "seq": 9, "at": 60_000 })).unwrap())
        );
    }

    #[test]
    fn an_edit_is_stamped_in_its_transaction() {
        let vault = Vault::new(MemoryStore::default());
        let image = Image {
            id: ImageId(helios_core::ContentHash([3; 32])),
            size: 1,
            partial: helios_core::ContentHash([3; 32]),
        };
        vault
            .transaction(|s| s.add_image(&image).map(drop))
            .unwrap();
        let rate = crate::fields::Command::set(image.id, RATING, json!(3));
        vault.apply(&[rate], "user", None, 1).unwrap();
        let edits = vault.shared_documents(EDITS).unwrap();
        assert_eq!(edits.len(), 1, "{edits:?}");
        assert_eq!(edits[0].0, format!("{}\t{RATING}", image.id.hex()));
        let clock = vault.shared_documents(CLOCK).unwrap();
        assert_eq!(Hlc::of(&edits[0].1), Hlc::of(&clock[0].1));
        assert!(Hlc::of(&edits[0].1).at > 0);
    }

    #[test]
    fn prune_drops_what_removes_took_and_keeps_what_is_held() {
        let base = set::update(&json!({}), &names(&["Sea", "Rome"]), "a", 1);
        let removed = set::update(&base, &names(&["Rome"]), "a", 2);
        assert!(set::has_tombstones(&removed));
        let pruned = set::prune(&removed);
        assert!(!set::has_tombstones(&pruned));
        assert_eq!(set::present(&pruned), names(&["Rome"]));
        assert_eq!(pruned["orset"].as_object().unwrap().len(), 1);
        // A fresh add of the writer after the prune is in the set.
        let again = set::update(&pruned, &names(&["Rome", "Sea"]), "a", 3);
        assert_eq!(
            set::present(&set::merge(&again, &removed)),
            names(&["Rome", "Sea"])
        );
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
