//! Members that listen on no address (`helios_node_core::members`,
//! `helios_node_core::broker`): three nodes in this process, two PCs
//! that serve no port and a NAS that listens over TLS on localhost.
//!
//! Each PC enrols the NAS and calls in at it. Through the NAS's
//! exchange the PCs learn each other as members with no reach of their
//! own; their exchange then goes through a temporary listener the NAS
//! brokers, each PC taken on its certificate (no pairing token between
//! them). A member removed with `nodes.members.remove` on one PC is
//! removed on the NAS once they exchange.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use helios_node_core::broker::{self, CallOptions};
use helios_node_core::{enrol, members, nodes, objects, shared, tls};
use helios_vault::{MemoryStore, Vault};
use serde_json::{Value, json};

struct Node {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    service: objects::Service<MemoryStore>,
    /// Its TLS port, for the NAS only: served while the node lives.
    _tls: Option<tls::Server>,
}

impl Node {
    fn new(what: &str, listens: bool) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-members-brk-{what}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let tls = listens.then(|| {
            let server = tls::serve(
                vault.clone(),
                service.clone(),
                "127.0.0.1:0".parse().unwrap(),
            )
            .unwrap();
            enrol::seed_listen(&vault, server.addr()).unwrap();
            nodes::run(
                &vault,
                enrol::LISTEN_SET,
                &json!({ "node": "self", "on": true }),
            )
            .unwrap();
            server
        });
        Node {
            dir,
            vault,
            service,
            _tls: tls,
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

    fn enrolment(&self, name: &str) -> String {
        let out = self.dir.join(format!("{name}.enrol"));
        self.run(
            enrol::CREATE,
            json!({ "out": out.to_string_lossy(), "uses": 1, "name": name }),
        )
        .unwrap();
        out.to_string_lossy().to_string()
    }

    fn known_as(&self, vault_id: &str) -> Option<(String, Value)> {
        self.vault
            .known_nodes()
            .unwrap()
            .into_iter()
            .find(|(_, doc)| doc["vault_id"] == vault_id)
    }

    /// Enrols the listening `nas`, and takes it as a listening node: its
    /// id here.
    fn enrol_with(&self, nas: &Node) -> String {
        let id = self
            .run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        self.run(enrol::LISTEN_SET, json!({ "node": id, "on": true }))
            .unwrap();
        id
    }

    fn sync(&self, id: &str) -> Value {
        self.run(nodes::SYNC, json!({ "id": id }))
            .unwrap_or_else(|e| panic!("exchange with {id}: {e}"))
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Waits until `pc` has called in at `nas` (within a deadline).
fn called_in(nas: &Node, pc: &Node) {
    let token = nas.run(nodes::PAIRING, json!({})).unwrap()["token"].clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let answer = broker::run(
            &nas.vault,
            broker::REACHABLE,
            &json!({ "token": token, "vault_ids": [pc.vault_id()] }),
        )
        .unwrap();
        if answer["called_in"][0]["vault_id"] == json!(pc.vault_id()) {
            return;
        }
        assert!(Instant::now() < deadline, "never called in");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn placement_of(vault: &Vault<MemoryStore>, writer: &str) -> Option<Value> {
    vault
        .shared_documents(helios_vault::shared::DOCS)
        .unwrap()
        .into_iter()
        .find(|(k, _)| *k == format!("{}\t{writer}", shared::NODE))
        .map(|(_, d)| d["value"].clone())
}

fn place<S: helios_vault::Store>(vault: &Vault<S>, own: &str, placement: &str) {
    vault
        .shared_transaction(|tx| {
            tx.set(
                helios_vault::storage::NODE_PLACEMENT,
                own,
                Some(&json!({ "placement": placement })),
            )
        })
        .unwrap();
}

#[test]
fn members_that_listen_nowhere_exchange_through_the_listening_node() {
    let nas = Node::new("nas", true);
    let (pc_a, pc_b) = (Node::new("a", false), Node::new("b", false));
    let (a_id, b_id, nas_id) = (pc_a.vault_id(), pc_b.vault_id(), nas.vault_id());
    let nas_on_a = pc_a.enrol_with(&nas);
    let nas_on_b = pc_b.enrol_with(&nas);
    let options = CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ..CallOptions::default()
    };
    let _a_calls = broker::call_in(&pc_a.vault, &pc_a.service, &options).unwrap();
    let _b_calls = broker::call_in(&pc_b.vault, &pc_b.service, &options).unwrap();
    called_in(&nas, &pc_a);
    called_in(&nas, &pc_b);

    // Through the NAS's exchange each PC learns the other as a member
    // that listens on no address: known with no reach, no token.
    pc_a.sync(&nas_on_a);
    pc_b.sync(&nas_on_b);
    pc_a.sync(&nas_on_a);
    let (b_on_a, doc) = pc_a.known_as(&b_id).expect("A learned B");
    assert_eq!(doc["member"], true, "{doc}");
    assert!(nodes::listens_nowhere(&doc), "{doc}");
    assert!(pc_a.vault.node_secret(&b_on_a).unwrap().is_none());
    let (a_on_b, doc) = pc_b.known_as(&a_id).expect("B learned A");
    assert!(nodes::listens_nowhere(&doc), "{doc}");

    // Pinged, B is online through the NAS.
    let ping = pc_a.run(nodes::PING, json!({ "id": b_on_a })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    assert_eq!(ping[nodes::REACHABLE_VIA], nas_on_a.as_str(), "{ping}");

    // A writes, and exchanges with B: through a temporary listener the
    // NAS brokered, A taken on its certificate. The NAS never saw it.
    place(&pc_a.vault, &a_id, "preferred");
    pc_a.sync(&b_on_a);
    assert_eq!(
        placement_of(&pc_b.vault, &a_id),
        Some(json!({ "placement": "preferred" }))
    );
    assert_eq!(placement_of(&nas.vault, &a_id), None);
    // And the other way: B dials A the same way.
    place(&pc_b.vault, &b_id, "avoid");
    pc_b.sync(&a_on_b);
    assert_eq!(
        placement_of(&pc_a.vault, &b_id),
        Some(json!({ "placement": "avoid" }))
    );

    // A removes B from the library, as Storage › Nodes does: the signed
    // removal reaches the NAS with the next exchange.
    let removed = pc_a
        .run(members::REMOVE_MEMBER, json!({ "vault_id": b_id }))
        .unwrap();
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(pc_a.known_as(&b_id).is_none(), "A forgot B");
    let listed = pc_a.run(members::LIST, json!({})).unwrap();
    let b = listed["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["vault_id"] == b_id.as_str())
        .expect("B still listed, removed");
    assert_eq!(b["removed"], true, "{b}");
    assert_eq!(b["admitted_by"], nas_id.as_str(), "{b}");
    assert!(b["admitted_at"].as_u64().is_some(), "{b}");
    pc_a.sync(&nas_on_a);
    assert!(members::removed(&nas.vault, &b_id));
    assert!(nas.known_as(&b_id).is_none(), "the NAS forgot B");
    // A node does not remove itself.
    assert!(
        pc_a.run(members::REMOVE_MEMBER, json!({ "vault_id": a_id }))
            .is_err()
    );
}
