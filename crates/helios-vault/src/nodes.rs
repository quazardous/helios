//! The other nodes this vault knows (`docs/design/network-backup.md`,
//! section 11): one document per known node in `nodes/known`, kept while
//! the node is offline, so the library still says where it is, when it
//! was last seen and which supports it published.
//!
//! Two namespaces hold what is never shown nor sent to another node:
//!
//! - `nodes/self`: this vault's own identity, its id (what another node
//!   records when it pairs, and checks on every link) and its pairing
//!   token (what another node must present to be answered), and beside
//!   it the node's TLS certificate and private key (key [`TLS_KEY`]);
//! - `nodes/secrets`: the pairing token of each known node, given once
//!   when the node was added.
//!
//! A replication of the vault (sync) must leave both out. What a known
//! node is and how it is reached belong to `helios-node-core`; the vault
//! only keeps the documents.

use serde_json::{Value, json};

use crate::{Store, Vault};

/// The known nodes, one document per node id.
pub const KNOWN: &str = "nodes/known";

/// This vault's identity (one document, key [`SELF_KEY`]).
pub const SELF: &str = "nodes/self";

/// The key of the identity document.
pub const SELF_KEY: &str = "identity";

/// The key of the TLS certificate document, in [`SELF`].
pub const TLS_KEY: &str = "tls";

/// The known nodes' pairing tokens, by node id.
pub const SECRETS: &str = "nodes/secrets";

/// The enrolments this node handed out, by the SHA-256 of their token:
/// expiry and uses left, never the token itself. Never listed nor
/// replicated, as [`SECRETS`].
pub const ENROLMENTS: &str = "nodes/enrolments";

/// The key of this node's `listen` role document, in [`SELF`].
pub const LISTEN_KEY: &str = "listen";

/// The library's member nodes, one document per vault id: name,
/// certificate fingerprint and addresses, or a removal. Library-wide,
/// mirrored from the library exchange (`member` documents).
pub const MEMBERS: &str = "nodes/members";

/// The library's admission records, one per key `<member>\t<by>\t<act>`
/// (`act`: `admit` or `remove`): append-only, each written and signed by
/// the member that admits or removes. What makes a node a member; the
/// member documents ([`MEMBERS`]) only describe it. Library-wide,
/// mirrored from the library exchange (`admission` documents).
pub const ADMISSIONS: &str = "nodes/admissions";

impl<S: Store> Vault<S> {
    /// Every known node's document, by id.
    pub fn known_nodes(&self) -> Result<Vec<(String, Value)>, String> {
        self.read(|s| s.documents(KNOWN))
    }

    /// A known node's document.
    pub fn known_node(&self, id: &str) -> Result<Option<Value>, String> {
        self.read(|s| s.document(KNOWN, id))
    }

    /// Keeps (or with `None` forgets) a known node, its secret with it
    /// when forgotten.
    pub fn set_known_node(&self, id: &str, doc: Option<&Value>) -> Result<(), String> {
        self.transaction(|store| {
            store.set_document(KNOWN, id, doc)?;
            if doc.is_none() {
                store.set_document(SECRETS, id, None)?;
            }
            Ok(())
        })
    }

    /// A known node's pairing token.
    pub fn node_secret(&self, id: &str) -> Result<Option<String>, String> {
        self.read(|s| s.document(SECRETS, id))
            .map(|d| d.and_then(|d| d["token"].as_str().map(str::to_string)))
    }

    /// Keeps a known node's pairing token.
    pub fn set_node_secret(&self, id: &str, token: &str) -> Result<(), String> {
        self.transaction(|store| store.set_document(SECRETS, id, Some(&json!({ "token": token }))))
    }

    /// This vault's identity (`vault_id`, `pairing`): minted by `mint`
    /// the first time it is asked, in the same transaction, so two first
    /// askers agree.
    pub fn node_identity(&self, mint: impl FnOnce() -> Value) -> Result<Value, String> {
        self.self_document(SELF_KEY, mint)
    }

    /// This vault's TLS certificate document: minted by `mint` the first
    /// time it is asked, as the identity is.
    pub fn node_certificate(&self, mint: impl FnOnce() -> Value) -> Result<Value, String> {
        self.self_document(TLS_KEY, mint)
    }

    /// Replaces (or, with `None`, forgets) this vault's TLS certificate
    /// document: the next ask mints a new one.
    pub fn set_node_certificate(&self, doc: Option<&Value>) -> Result<(), String> {
        self.transaction(|store| store.set_document(SELF, TLS_KEY, doc))
    }

    /// One of this vault's own documents in [`SELF`] (`listen`), if
    /// kept.
    pub fn node_self(&self, key: &str) -> Result<Option<Value>, String> {
        self.read(|s| s.document(SELF, key))
    }

    /// Keeps (or, with `None`, forgets) one of this vault's own
    /// documents in [`SELF`].
    pub fn set_node_self(&self, key: &str, doc: Option<&Value>) -> Result<(), String> {
        self.transaction(|store| store.set_document(SELF, key, doc))
    }

    /// The enrolment whose token hashes to `hash`.
    pub fn enrolment(&self, hash: &str) -> Result<Option<Value>, String> {
        self.read(|s| s.document(ENROLMENTS, hash))
    }

    /// Changes the enrolment whose token hashes to `hash` in one
    /// transaction: `change` gets what is kept and answers what to keep
    /// (`None` forgets it) and what to return. Two nodes presenting the
    /// same token at once are seen one after the other.
    pub fn update_enrolment<T>(
        &self,
        hash: &str,
        change: impl FnOnce(Option<Value>) -> Result<(Option<Value>, T), String>,
    ) -> Result<T, String> {
        self.transaction(|store| {
            let (doc, answer) = change(store.document(ENROLMENTS, hash)?)?;
            store.set_document(ENROLMENTS, hash, doc.as_ref())?;
            Ok(answer)
        })
    }

    fn self_document(&self, key: &str, mint: impl FnOnce() -> Value) -> Result<Value, String> {
        self.transaction(|store| {
            if let Some(doc) = store.document(SELF, key)? {
                return Ok(doc);
            }
            let doc = mint();
            store.set_document(SELF, key, Some(&doc))?;
            Ok(doc)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryStore;

    #[test]
    fn known_nodes_are_kept_and_forgotten_with_their_secret_and_the_identity_is_minted_once() {
        let vault = Vault::new(MemoryStore::default());
        vault
            .set_known_node("n1", Some(&json!({ "name": "nas" })))
            .unwrap();
        vault.set_node_secret("n1", "t").unwrap();
        assert_eq!(vault.known_nodes().unwrap().len(), 1);
        assert_eq!(vault.node_secret("n1").unwrap().as_deref(), Some("t"));
        vault.set_known_node("n1", None).unwrap();
        assert!(vault.known_node("n1").unwrap().is_none());
        assert!(vault.node_secret("n1").unwrap().is_none());

        let first = vault.node_identity(|| json!({ "vault_id": "a" })).unwrap();
        let again = vault.node_identity(|| json!({ "vault_id": "b" })).unwrap();
        assert_eq!(first, again);
    }

    #[test]
    fn an_enrolment_is_changed_in_one_transaction_and_own_documents_are_kept() {
        let vault = Vault::new(MemoryStore::default());
        assert!(vault.enrolment("h").unwrap().is_none());
        let uses = |v: &Vault<MemoryStore>| {
            v.update_enrolment("h", |doc| {
                let left = doc.map_or(2, |d| d["uses_left"].as_u64().unwrap_or(0));
                let left = left.saturating_sub(1);
                Ok((Some(json!({ "uses_left": left })), left))
            })
        };
        assert_eq!(uses(&vault).unwrap(), 1);
        assert_eq!(uses(&vault).unwrap(), 0);
        assert_eq!(vault.enrolment("h").unwrap().unwrap()["uses_left"], 0);
        vault
            .set_node_self(LISTEN_KEY, Some(&json!({ "on": true })))
            .unwrap();
        assert_eq!(vault.node_self(LISTEN_KEY).unwrap().unwrap()["on"], true);
        vault.set_node_self(LISTEN_KEY, None).unwrap();
        assert!(vault.node_self(LISTEN_KEY).unwrap().is_none());
    }
}
