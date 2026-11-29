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
//!   publishes and the ones it fetched and caches).
//!
//! A replication of the vault (sync) leaves [`STATE`] and [`THUMBS`] out:
//! they are this node's.

use serde_json::Value;

use crate::{Image, ImageId, LibraryFlag, Location, Store, Vault};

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

/// Namespaces a library transaction may touch: its own, and the storage
/// documents it mirrors.
fn allowed(namespace: &str) -> Result<(), String> {
    if namespace.starts_with("shared/") || namespace.starts_with("storage/") {
        Ok(())
    } else {
        Err(format!(
            "`{namespace}` is not a shared or storage namespace"
        ))
    }
}

/// The library and storage documents, inside one transaction.
pub struct SharedTx<'a, S: Store> {
    store: &'a mut S,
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
        self.store.set_document(namespace, key, doc)
    }
}

impl<S: Store> Vault<S> {
    /// Runs `f` over the library and storage documents in one
    /// transaction: kept whole when it succeeds, not at all when it fails.
    pub fn shared_transaction<T>(
        &self,
        f: impl FnOnce(&mut SharedTx<'_, S>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.transaction(|store| f(&mut SharedTx { store }))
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
}
