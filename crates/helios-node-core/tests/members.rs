//! Joining the library once (`helios_node_core::members`, federated bus
//! slice F2): three nodes serving TLS on localhost. A PC enrols the NAS,
//! a second PC joins the library through the NAS, and the two PCs link
//! without being paired by hand. Removing a member on one node
//! propagates: the other nodes forget it and refuse it.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use helios_node_core::{enrol, members, nodes, objects, shared, tls};
use helios_vault::{MemoryStore, Vault};
use serde_json::{Value, json};

/// A node serving its control and object channels over TLS.
struct Node {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    _tls: tls::Server,
}

impl Node {
    fn new(what: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-members-{what}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let service = objects::service(
            vault.clone(),
            objects::Options {
                volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let server = tls::serve(vault.clone(), service, "127.0.0.1:0".parse().unwrap()).unwrap();
        enrol::seed_listen(&vault, server.addr()).unwrap();
        Node {
            dir,
            vault,
            _tls: server,
        }
    }

    fn run(&self, id: &str, params: Value) -> Result<Value, String> {
        nodes::run(&self.vault, id, &params)
    }

    fn vault_id(&self) -> String {
        self.run(nodes::PAIRING, json!({})).unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// A one-use enrolment file for this node.
    fn enrolment(&self, name: &str) -> String {
        let out = self.dir.join(format!("{name}.enrol"));
        self.run(
            enrol::CREATE,
            json!({ "out": out.to_string_lossy(), "uses": 1, "name": name }),
        )
        .unwrap();
        out.to_string_lossy().to_string()
    }

    /// The id under which this node knows the node of `vault_id`.
    fn known_as(&self, vault_id: &str) -> Option<(String, Value)> {
        self.vault
            .known_nodes()
            .unwrap()
            .into_iter()
            .find(|(_, doc)| doc["vault_id"] == vault_id)
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_node_joined_once_is_linked_by_every_member_and_its_removal_reaches_them_all() {
    let (pc_a, nas, pc_b) = (Node::new("a"), Node::new("nas"), Node::new("b"));
    let (a_id, nas_id, b_id) = (pc_a.vault_id(), nas.vault_id(), pc_b.vault_id());

    // A enrols the NAS: the NAS joins A's library.
    let nas_on_a = pc_a
        .run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let library = shared::library_id(&pc_a.vault).unwrap();
    assert_eq!(shared::library_id(&nas.vault).unwrap(), library);

    // B, of no library yet, enrols the NAS too: it joins the NAS's
    // library, the one A made, rather than being refused.
    let nas_on_b = pc_b
        .run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(shared::library_id(&pc_b.vault).unwrap(), library);
    // The NAS learned B as a member on the spot, its certificate pinned.
    let (b_on_nas, doc) = nas.known_as(&b_id).expect("the NAS knows B");
    assert_eq!(doc["member"], true);
    assert_eq!(
        doc["fingerprint"],
        tls::certificate(&pc_b.vault).unwrap().fingerprint
    );

    // Each PC exchanges with the NAS: each learns the other.
    pc_b.run(nodes::SYNC, json!({ "id": nas_on_b })).unwrap();
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    let members_on_a = pc_a.run(members::LIST, json!({})).unwrap();
    let listed: Vec<&str> = members_on_a["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["vault_id"].as_str())
        .collect();
    for id in [&a_id, &nas_id, &b_id] {
        assert!(listed.contains(&id.as_str()), "{id} not in {listed:?}");
    }
    let (b_on_a, doc) = pc_a.known_as(&b_id).expect("A learned B through the NAS");
    assert_eq!(doc["member"], true);
    assert!(
        pc_b.known_as(&a_id).is_some(),
        "B learned A through the NAS"
    );

    // A and B link with no pairing by hand: the ping and the exchange
    // go on A's certificate, which B's membership pins.
    let ping = pc_a.run(nodes::PING, json!({ "id": b_on_a })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    pc_a.run(nodes::SYNC, json!({ "id": b_on_a })).unwrap();

    // The NAS grants B its private data; then A removes B.
    nas.run(nodes::GRANT_SET, json!({ "id": b_on_nas, "private": true }))
        .unwrap();
    let removed = pc_a.run(nodes::REMOVE, json!({ "id": b_on_a })).unwrap();
    assert_eq!(removed["member"], true);
    assert!(members::removed(&pc_a.vault, &b_id));

    // The removal reaches the NAS by the exchange: B's record, its link
    // and its grant go, and B is refused there.
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    assert!(members::removed(&nas.vault, &b_id));
    assert!(nas.known_as(&b_id).is_none(), "the NAS forgot B");
    let refused = pc_b
        .run(nodes::SYNC, json!({ "id": nas_on_b }))
        .unwrap_err();
    assert!(refused.contains("removed"), "{refused}");
    // A member removed cannot be recorded again.
    assert!(members::record(&nas.vault, &b_id, "b", "", &[], &nas_id).is_err());
}

#[test]
fn a_removed_members_writes_are_refused_wherever_they_come_from() {
    let (one, two, three) = (
        Vault::new(MemoryStore::default()),
        Vault::new(MemoryStore::default()),
        Vault::new(MemoryStore::default()),
    );
    let library = shared::library_id(&one).unwrap();
    shared::join(&two, &library).unwrap();
    shared::join(&three, &library).unwrap();
    let id = |v: &Vault<MemoryStore>| {
        nodes::run(v, nodes::PAIRING, &json!({})).unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let three_id = id(&three);
    members::record_self(&one, "one").unwrap();
    members::record_self(&three, "three").unwrap();
    shared::sync_with(&one, &three).unwrap();
    shared::sync_with(&one, &two).unwrap();
    assert!(!members::removed(&two, &three_id));

    // One removes three; three, unaware, writes on; two hears of both.
    members::remove(&one, &three_id).unwrap();
    members::record(&three, &three_id, "three again", "", &[], &three_id).unwrap();
    shared::sync_with(&two, &one).unwrap();
    assert!(members::removed(&two, &three_id));
    shared::sync_with(&two, &three).unwrap();
    assert!(
        members::removed(&two, &three_id),
        "three's later write does not undo its removal"
    );
    let members = members::all(&two).unwrap();
    let three_doc = &members.iter().find(|(k, _)| *k == three_id).unwrap().1;
    assert!(members::is_removal(three_doc), "{three_doc}");
}
