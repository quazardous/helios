//! A node's status record (`helios_node_core::status`): a NAS-like node
//! serving TLS on localhost, a PC pairing with it in this process; the
//! NAS's record (kind, version, system, safe folders with their space)
//! reaches the PC through `nodes.add` and `nodes.ping`, shows in
//! `nodes.list` and is published on the PC's bus as `helios.nodes.status`.
#![cfg(unix)]

use std::sync::Arc;

use helios_core::Bus;
use helios_node_core::{FACTS, nodes, objects, status, tls};
use helios_storage::{Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind};
use helios_vault::{MemoryStore, Vault};
use serde_json::json;

/// A listening node: its vault and its TLS port.
struct Nas {
    vault: Arc<Vault<MemoryStore>>,
    tls: tls::Server,
}

impl Nas {
    fn new() -> Self {
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(Vec::<Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let tls = tls::serve(vault.clone(), service, "127.0.0.1:0".parse().unwrap()).unwrap();
        Nas { vault, tls }
    }
}

#[test]
fn a_node_reports_its_status_record_to_the_node_that_pings_it() {
    status::set_kind(status::Kind::Headless);
    let nas = Nas::new();
    // A safe folder the NAS declares: a quota, protected, preferred.
    let folder = Volume {
        id: VolumeId("uuid:photos".into()),
        identified_by: Identity::Uuid,
        name: "photos".into(),
        kind: VolumeKind::Internal,
        capacity: Some(4_000_000_000_000),
        free: Some(1_000_000_000_000),
        roles: [Role::Storage].into_iter().collect(),
        support: Some(SupportTerms {
            quota: Some(2_000_000_000_000),
            class: SupportClass::Protected,
            preferred: true,
        }),
        ..helios_storage::detect::weak("photos", None)
    };
    helios_storage::registry::seed(&nas.vault, &folder, &helios_storage::node(), 1).unwrap();

    let bus = Arc::new(Bus::new());
    bus.declare([FACTS]);
    let pc = Vault::new(MemoryStore::default()).with_bus(bus.clone());
    let token = nodes::run(&nas.vault, nodes::PAIRING, &json!({})).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let added = nodes::run(
        &pc,
        nodes::ADD,
        &json!({ "name": "nas", "reach": format!("tls://{}", nas.tls.addr()), "token": token }),
    )
    .unwrap();
    assert_eq!(added["status"]["kind"], "headless", "{added}");
    let id = added["id"].as_str().unwrap();

    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    let record = &ping["status"];
    assert_eq!(record["format"], status::FORMAT, "{ping}");
    assert_eq!(record["kind"], "headless");
    assert_eq!(record["version"], env!("CARGO_PKG_VERSION"));
    // The package it runs from crosses too: a test binary is a tarball
    // run in place (or a dev build), a name the other node reads back.
    let package = record["package"].as_str().unwrap_or_default();
    assert!(
        helios_update::Package::from_key(package).is_some(),
        "{record}"
    );
    assert_eq!(record["os"]["name"], std::env::consts::OS);
    assert_eq!(record["os"]["arch"], std::env::consts::ARCH);
    assert!(record["uptime_s"].is_u64(), "{record}");
    assert_eq!(record["jobs"]["running"], 0);
    let folders = record["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 1, "{record}");
    assert_eq!(folders[0]["id"], "uuid:photos");
    assert_eq!(folders[0]["used"], 0);
    assert_eq!(folders[0]["free"], 1_000_000_000_000_u64);
    assert_eq!(folders[0]["capacity"], 4_000_000_000_000_u64);
    assert_eq!(folders[0]["quota"], 2_000_000_000_000_u64);
    assert_eq!(folders[0]["class"], "protected");
    assert_eq!(folders[0]["preferred"], true);

    // `nodes.list` shows it, with the latency the PC measured.
    let list = nodes::run(&pc, nodes::LIST, &json!({})).unwrap();
    let known = &list["nodes"][0];
    assert_eq!(known["status"]["kind"], "headless", "{list}");
    assert_eq!(known["status"]["folders"], record["folders"]);
    assert!(known["latency_ms"].is_u64(), "{known}");
    assert!(known["last_seen"].is_u64(), "{known}");
    // And this node's own, for a table of the whole network.
    assert_eq!(list["self"]["version"], env!("CARGO_PKG_VERSION"), "{list}");
    assert!(list["self"]["status"]["package"].is_string(), "{list}");

    // And it is a fact on the PC's bus.
    let facts: Vec<_> = bus
        .since(0)
        .into_iter()
        .filter(|e| e.kind == status::STATUS)
        .collect();
    assert_eq!(facts.len(), 1, "one ping, one fact");
    let fact = &facts[0].payload;
    assert_eq!(fact["id"], id);
    assert_eq!(fact["status"]["kind"], "headless");
}

#[test]
fn a_node_older_than_the_record_lists_no_status() {
    let pc = Vault::new(MemoryStore::default());
    // A node paired by a version that answered no record.
    pc.set_known_node(
        "node-old",
        Some(&json!({
            "format": nodes::FORMAT,
            "name": "old",
            "reach": "tls://127.0.0.1:1",
            "vault_id": "v-old",
            "version": "0.80.0",
            "state": "offline",
            "supports": [],
        })),
    )
    .unwrap();
    let list = nodes::run(&pc, nodes::LIST, &json!({})).unwrap();
    assert!(list["nodes"][0]["status"].is_null(), "{list}");
}
