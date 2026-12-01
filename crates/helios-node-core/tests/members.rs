//! Joining the library once (`helios_node_core::members`, federated bus
//! slice F2): three nodes serving TLS on localhost. A PC enrols the NAS,
//! a second PC joins the library through the NAS, and the two PCs link
//! without being paired by hand. Removing a member on one node
//! propagates: the other nodes forget it and refuse it.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use helios_inspect::reach::Reach;
use helios_node_core::{enrol, link, members, nodes, objects, shared, signed, tls};
use helios_vault::vfolders::ROOT;
use helios_vault::{MemoryStore, Vault};
use serde_json::{Value, json};

/// A node serving its control and object channels over TLS.
struct Node {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    tls: tls::Server,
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
            tls: server,
        }
    }

    fn run(&self, id: &str, params: Value) -> Result<Value, String> {
        nodes::run(&self.vault, id, &params)
    }

    /// Sends one object request to this node over TLS, presenting the
    /// certificate of `as_node`: its answer line.
    fn object_request(&self, as_node: &Node, header: &Value) -> Value {
        let reach = Reach::parse(&format!("tls://{}", self.tls.addr())).unwrap();
        let cert = tls::certificate(&as_node.vault).unwrap();
        let opened = link::registry()
            .driver(&reach)
            .unwrap()
            .open(
                &link::Peer {
                    id: "probe",
                    reach: &reach,
                    pin: Some(self.tls.fingerprint()),
                    client: Some(&cert),
                },
                link::Channel::Objects,
            )
            .unwrap();
        link::request(opened.stream, header).unwrap()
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
    // Two took three out of its exchange as the removal reached it: an
    // exchange is refused both ways, so three's later write never lands.
    assert!(shared::sync_with(&two, &three).is_err());
    let refused = shared::sync_with(&three, &two).unwrap_err();
    assert!(refused.starts_with("removed:"), "{refused}");
    assert!(
        members::removed(&two, &three_id),
        "three's later write does not undo its removal"
    );
    let members = members::all(&two).unwrap();
    let three_doc = &members.iter().find(|(k, _)| *k == three_id).unwrap().1;
    assert!(members::is_removal(three_doc), "{three_doc}");
}

/// Three members over TLS: A and C enrol the NAS, so the NAS pins both
/// certificates. Returns them, with A's and C's vault ids.
fn three_members() -> (Node, Node, Node, String, String) {
    let (pc_a, nas, pc_c) = (Node::new("a"), Node::new("nas"), Node::new("c"));
    for pc in [&pc_a, &pc_c] {
        pc.run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
            .unwrap();
    }
    let (a_id, c_id) = (pc_a.vault_id(), pc_c.vault_id());
    assert!(members::pinned(&nas.vault, &a_id).is_some());
    assert!(members::pinned(&nas.vault, &c_id).is_some());
    (pc_a, nas, pc_c, a_id, c_id)
}

#[test]
fn a_member_claiming_another_members_vault_id_is_refused() {
    let (_pc_a, nas, pc_c, a_id, _c_id) = three_members();
    let library = shared::library_id(&nas.vault).unwrap();
    // C, on its own certificate, says it is A: refused, with the NAS's
    // pairing token as without it.
    let token = nas.run(nodes::PAIRING, json!({})).unwrap()["token"].clone();
    for token in [json!(""), token] {
        let answer = nas.object_request(
            &pc_c,
            &json!({ "op": shared::EXCHANGE, "library_id": library, "from": a_id,
                     "token": token, "seen": {}, "changes": [] }),
        );
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["code"], "identity", "{answer}");
    }
    // A link presenting no certificate cannot claim a member either.
    let reach = Reach::parse(&format!("tls://{}", nas.tls.addr())).unwrap();
    let opened = link::registry()
        .driver(&reach)
        .unwrap()
        .open(
            &link::Peer {
                id: "probe-anonymous",
                reach: &reach,
                pin: Some(nas.tls.fingerprint()),
                client: None,
            },
            link::Channel::Objects,
        )
        .unwrap();
    let answer = link::request(
        opened.stream,
        &json!({ "op": shared::EXCHANGE, "library_id": library, "from": a_id,
                 "token": nas.run(nodes::PAIRING, json!({})).unwrap()["token"],
                 "seen": {}, "changes": [] }),
    )
    .unwrap();
    assert_eq!(answer["code"], "identity", "{answer}");
}

#[test]
fn writes_a_member_names_as_another_members_are_refused() {
    let (_pc_a, nas, pc_c, a_id, c_id) = three_members();
    let library = shared::library_id(&nas.vault).unwrap();
    let forged = |key: &str, writer: &str, seq: u64| {
        json!({ "kind": shared::MEMBER, "key": key, "writer": writer, "seq": seq,
                "at": 1_000,
                "value": { "name": key, "fingerprint": "f".repeat(64),
                           "addresses": [], "added_by": writer } })
    };
    // C, as itself, sends writes it names as A's, beyond what its own
    // vector says it holds of A, and a write of a node of no membership.
    let answer = nas.object_request(
        &pc_c,
        &json!({ "op": shared::EXCHANGE, "library_id": library, "from": c_id,
                 "token": "", "seen": { c_id.clone(): 1, "stranger": 5 },
                 "changes": [forged("forged-by-a", &a_id, 7),
                             forged("forged-by-stranger", "stranger", 5)] }),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let held: Vec<String> = members::all(&nas.vault)
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(!held.contains(&"forged-by-a".to_string()), "{held:?}");
    assert!(
        !held.contains(&"forged-by-stranger".to_string()),
        "{held:?}"
    );
    // C's own write, in its own name, is taken.
    let answer = nas.object_request(
        &pc_c,
        &json!({ "op": shared::EXCHANGE, "library_id": library, "from": c_id,
                 "token": "", "seen": { c_id.clone(): 1_000 },
                 "changes": [forged("written-by-c", &c_id, 1_000)] }),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(
        members::all(&nas.vault)
            .unwrap()
            .iter()
            .any(|(id, _)| id == "written-by-c")
    );
}

/// The document `<kind>\t<key>` as `vault` holds it.
fn shared_doc(vault: &Vault<MemoryStore>, kind: &str, key: &str) -> Option<Value> {
    vault
        .shared_documents(helios_vault::shared::DOCS)
        .unwrap()
        .into_iter()
        .find(|(k, _)| *k == format!("{kind}\t{key}"))
        .map(|(_, d)| d)
}

#[test]
fn a_member_relays_another_members_writes_but_cannot_forge_one() {
    let (pc_a, nas, pc_c, a_id, c_id) = three_members();
    let nas_id = nas.vault_id();
    let id_on = |node: &Node, vault_id: &str| node.known_as(vault_id).expect("known").0;
    let sync = |node: &Node, other: &str| {
        node.run(nodes::SYNC, json!({ "id": other })).unwrap();
    };
    // Every member hears of the others through the NAS.
    sync(&pc_c, &id_on(&pc_c, &nas_id));
    sync(&pc_a, &id_on(&pc_a, &nas_id));
    sync(&pc_c, &id_on(&pc_c, &nas_id));

    // A writes, and exchanges with C only: the NAS has not seen it.
    pc_a.vault
        .shared_transaction(|tx| {
            tx.set(
                helios_vault::storage::NODE_PLACEMENT,
                &a_id,
                Some(&json!({ "placement": "preferred" })),
            )
        })
        .unwrap();
    sync(&pc_a, &id_on(&pc_a, &c_id));
    let real = shared_doc(&pc_c.vault, shared::NODE, &a_id).expect("C holds A's write");
    assert_eq!(real["writer"], a_id.as_str());
    assert!(real["sig"].is_string(), "{real}");
    let seq = real["seq"].as_u64().unwrap();
    assert!(shared_doc(&nas.vault, shared::NODE, &a_id).is_none());

    // C sends the NAS writes in A's name, within what it says it holds of
    // A, with A's certificate: each forged one is refused.
    let library = shared::library_id(&nas.vault).unwrap();
    let a_cert = signed::hex(&tls::certificate(&pc_a.vault).unwrap().der);
    let send = |change: &Value, seen_of_a: u64| {
        nas.object_request(
            &pc_c,
            &json!({ "op": shared::EXCHANGE, "library_id": library, "from": c_id,
                     "token": "", "seen": { a_id.clone(): seen_of_a },
                     "changes": [change], "certificates": { a_id.clone(): a_cert } }),
        )
    };
    let mut value = real.clone();
    value["value"] = json!({ "placement": "avoid" });
    let mut seq_up = real.clone();
    seq_up["seq"] = json!(seq + 1);
    let mut unsigned = value.clone();
    unsigned.as_object_mut().unwrap().remove("sig");
    let mut signed_by_c = value.clone();
    signed::Signer::of(&pc_c.vault)
        .unwrap()
        .sign(&library, &mut signed_by_c)
        .unwrap();
    for (what, forged, seen) in [
        ("another value", &value, seq),
        ("another seq", &seq_up, seq + 1),
        ("no signature", &unsigned, seq),
        ("signed by C", &signed_by_c, seq),
    ] {
        let answer = send(forged, seen);
        assert_eq!(answer["ok"], true, "{what}: {answer}");
        let refused = answer["refused"].as_array().expect("refused listed");
        assert_eq!(refused.len(), 1, "{what}: {answer}");
        assert_eq!(refused[0]["code"], signed::CODE, "{what}: {answer}");
        assert!(
            shared_doc(&nas.vault, shared::NODE, &a_id).is_none(),
            "{what}: the forged write was applied"
        );
    }

    // A's true write, relayed by C over a real exchange, is taken: the
    // refused ones were not marked seen.
    sync(&pc_c, &id_on(&pc_c, &nas_id));
    let on_nas = shared_doc(&nas.vault, shared::NODE, &a_id).expect("relayed by C");
    assert_eq!(on_nas["value"], json!({ "placement": "preferred" }));
    assert_eq!(on_nas["seq"], seq);
    assert_eq!(on_nas["sig"], real["sig"]);
}

#[test]
fn a_node_joining_another_library_signs_its_writes_again_for_it() {
    let (one, two) = (
        Vault::new(MemoryStore::default()),
        Vault::new(MemoryStore::default()),
    );
    two.shared_transaction(|tx| {
        tx.set(
            helios_vault::storage::NODE_PLACEMENT,
            "x",
            Some(&json!({ "placement": "avoid" })),
        )
    })
    .unwrap();
    shared::publish(&two).unwrap();
    let signed_before = shared_doc(&two, shared::NODE, "x").unwrap()["sig"].clone();
    shared::join(&two, &shared::library_id(&one).unwrap()).unwrap();
    assert_ne!(
        shared_doc(&two, shared::NODE, "x").unwrap()["sig"],
        signed_before
    );
    let synced = shared::sync_with(&one, &two).unwrap();
    assert_eq!(synced.refused, 0, "{synced:?}");
    assert!(shared_doc(&one, shared::NODE, "x").is_some());
}

/// A virtual folder made and then deleted on `vault`: a deletion, kept
/// as a tombstone until every member has acknowledged it.
fn tombstone<S: helios_vault::Store>(vault: &Vault<S>, name: &str, sync: impl Fn()) {
    let (folder, _) = vault.create_vfolder(ROOT, name).unwrap();
    sync();
    vault.delete_vfolder(folder.id, false).unwrap();
    shared::publish(vault).unwrap();
}

fn holds_tombstone<S: helios_vault::Store>(vault: &Vault<S>) -> bool {
    !shared::tombstones(vault).unwrap().is_empty()
}

#[test]
fn a_removed_member_is_taken_out_everywhere_its_removal_reaches() {
    let (pc_a, nas, pc_b) = (Node::new("a"), Node::new("nas"), Node::new("b"));
    let b_id = pc_b.vault_id();
    let nas_on_a = pc_a
        .run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let nas_on_b = pc_b
        .run(nodes::ADD, json!({ "enrol": nas.enrolment("nas") }))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    pc_b.run(nodes::SYNC, json!({ "id": nas_on_b })).unwrap();
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    let (b_on_a, _) = pc_a.known_as(&b_id).expect("A learned B through the NAS");

    // A deletes a folder the three of them held; B never hears of it, so
    // A and the NAS keep the deletion while B, a member, lags.
    tombstone(&pc_a.vault, "Trip", || {
        pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
        pc_b.run(nodes::SYNC, json!({ "id": nas_on_b })).unwrap();
    });
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    assert!(holds_tombstone(&pc_a.vault), "A waits for B");
    assert!(holds_tombstone(&nas.vault), "the NAS waits for B");

    // A removes B, then exchanges once with the NAS: both take B out of
    // their exchange, so the deletion waits for B no more.
    pc_a.run(nodes::REMOVE, json!({ "id": b_on_a })).unwrap();
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    assert!(members::removed(&nas.vault, &b_id));
    assert!(!holds_tombstone(&nas.vault), "the NAS collected it");
    pc_a.run(nodes::SYNC, json!({ "id": nas_on_a })).unwrap();
    assert!(!holds_tombstone(&pc_a.vault), "A collected it");

    // B's exchange is refused by both, with one code, even with a token.
    let library = shared::library_id(&nas.vault).unwrap();
    for there in [&nas, &pc_a] {
        let token = there.run(nodes::PAIRING, json!({})).unwrap()["token"].clone();
        let answer = there.object_request(
            &pc_b,
            &json!({ "op": shared::EXCHANGE, "library_id": library, "from": b_id,
                     "token": token, "seen": {}, "changes": [] }),
        );
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["code"], "removed", "{answer}");
    }
}

/// Two vaults of one library, in this process: their vault ids.
fn two_vaults() -> (Vault<MemoryStore>, Vault<MemoryStore>) {
    let (one, two) = (
        Vault::new(MemoryStore::default()),
        Vault::new(MemoryStore::default()),
    );
    let library = shared::library_id(&one).unwrap();
    shared::join(&two, &library).unwrap();
    for v in [&one, &two] {
        nodes::run(v, nodes::PAIRING, &json!({})).unwrap();
    }
    (one, two)
}

#[test]
fn a_tombstone_waits_for_every_current_member_even_one_never_heard_from() {
    let (one, two) = two_vaults();
    members::record_self(&one, "one").unwrap();
    members::record_self(&two, "two").unwrap();
    // A member enrolled elsewhere, which has written nothing yet.
    members::record(&one, "ghost", "ghost", "", &[], "ghost").unwrap();
    tombstone(&one, "Trip", || {
        shared::sync_with(&one, &two).unwrap();
    });
    shared::sync_with(&one, &two).unwrap();
    shared::sync_with(&one, &two).unwrap();
    assert!(holds_tombstone(&one), "one waits for the member it lists");
    assert!(holds_tombstone(&two), "two waits for it too");
    // Removed, the member is waited for no more.
    members::remove(&one, "ghost").unwrap();
    shared::sync_with(&one, &two).unwrap();
    shared::sync_with(&one, &two).unwrap();
    assert!(!holds_tombstone(&one));
    assert!(!holds_tombstone(&two));
}

#[test]
fn a_library_of_no_membership_waits_for_the_nodes_it_has_heard_of() {
    let (one, two) = two_vaults();
    // Paired, never enrolled: no member documents at all.
    assert!(members::all(&one).unwrap().is_empty());
    tombstone(&one, "Trip", || {
        shared::sync_with(&one, &two).unwrap();
    });
    assert!(holds_tombstone(&one));
    shared::sync_with(&one, &two).unwrap();
    shared::sync_with(&one, &two).unwrap();
    assert!(!holds_tombstone(&one), "both nodes acknowledged it");
    assert!(!holds_tombstone(&two));
}
