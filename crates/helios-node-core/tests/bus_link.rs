//! The bus channel between nodes (`helios_node_core::bus_link`): two
//! nodes in this process, each its own vault and bus, paired both ways,
//! their buses linked over the `local` and the `tls` drivers.
//!
//! - a point marked crossable crosses, both ways, with the origin
//!   `node:<vault id>`;
//! - a point only relayable (between processes of one machine) does not;
//! - the origin is the link's, whatever the peer's fact says, and a peer
//!   cannot claim another node's vault id in the handshake;
//! - a node not paired (the wrong token, or paired one way only) is
//!   refused its bus channel.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use egui_pop_hooks::Kernel;
use helios_core::{Bus, BusJournal, Event, FactDecl};
use helios_node_core::{bus_link, link, nodes, objects, tls};
use helios_vault::{MemoryStore, Vault};
use serde::Serialize;
use serde_json::{Value, json};

/// A fact that crosses between nodes.
#[derive(Serialize)]
struct Crossing {
    n: u32,
}

impl Event for Crossing {
    const KIND: &'static str = "test.crossing";
}

/// A fact relayed between processes of one machine, never between nodes.
#[derive(Serialize)]
struct Staying {
    n: u32,
}

impl Event for Staying {
    const KIND: &'static str = "test.staying";
}

const FACTS: &[FactDecl] = &[
    FactDecl::of::<Crossing>("A fact that crosses between nodes").crossable(),
    FactDecl::of::<Staying>("A fact relayed between processes only").relayable(),
];

const SOON: Duration = Duration::from_secs(5);

/// One node: its vault, its fact bus and application bus, its control
/// socket (for pairing), its bus channel on a socket and on TLS.
struct Node {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    facts: Arc<Bus>,
    kernel: Arc<Kernel>,
    _journal: Arc<BusJournal>,
    command: PathBuf,
    _bus_socket: bus_link::Server,
    tls: tls::Server,
}

impl Node {
    fn new(name: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-bus-{}-{}-{name}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let facts = Arc::new(Bus::new());
        facts.declare([FACTS]);
        let (kernel, journal) = BusJournal::attach(
            facts.clone(),
            |j| Kernel::new().with_journal(j.clone()).with_relay(j),
            Kernel::declaration,
        );
        let refused = journal.declare(&*kernel, [FACTS]);
        assert!(refused.is_empty(), "{refused:?}");
        let command = dir.join("node.sock");
        let listener = UnixListener::bind(&command).unwrap();
        {
            let vault = vault.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let vault = vault.clone();
                    std::thread::spawn(move || link::answer_control(&vault, stream));
                }
            });
        }
        let service =
            bus_link::service(vault.clone(), kernel.clone() as Arc<dyn bus_contract::Bus>);
        let bus_socket = bus_link::serve(service.clone(), &bus_link::socket_of(&command)).unwrap();
        let objects = objects::service(
            vault.clone(),
            objects::Options {
                volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let tls = tls::serve_with(
            vault.clone(),
            objects,
            Some(service),
            "127.0.0.1:0".parse().unwrap(),
        )
        .unwrap();
        Node {
            dir,
            vault,
            facts,
            kernel,
            _journal: journal,
            command,
            _bus_socket: bus_socket,
            tls,
        }
    }

    fn pairing(&self) -> Value {
        nodes::run(&self.vault, nodes::PAIRING, &json!({})).unwrap()
    }

    fn vault_id(&self) -> String {
        self.pairing()["vault_id"].as_str().unwrap().to_string()
    }

    fn token(&self) -> String {
        self.pairing()["token"].as_str().unwrap().to_string()
    }

    fn reach(&self, tls: bool) -> String {
        if tls {
            format!("tls://{}", self.tls.addr())
        } else {
            self.command.display().to_string()
        }
    }

    /// Pairs this node with `other`, reached over `tls` or its socket;
    /// the known node's id here.
    fn pair(&self, other: &Node, tls: bool) -> String {
        let added = nodes::run(
            &self.vault,
            nodes::ADD,
            &json!({ "name": "other", "reach": other.reach(tls), "token": other.token() }),
        )
        .unwrap();
        added["id"].as_str().unwrap().to_string()
    }

    fn bus(&self) -> Arc<dyn bus_contract::Bus> {
        self.kernel.clone()
    }

    /// The sources of the facts of `kind` on this node's fact bus.
    fn sources(&self, kind: &str) -> Vec<String> {
        self.facts
            .since(0)
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.source)
            .collect()
    }

    /// Waits until a fact of `kind` from `source` is here.
    fn wait_for(&self, kind: &str, source: &str) -> bool {
        let until = Instant::now() + SOON;
        while Instant::now() < until {
            if self.sources(kind).iter().any(|s| s == source) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn crosses_both_ways(tls: bool) {
    let pc = Node::new("pc");
    let nas = Node::new("nas");
    let nas_here = pc.pair(&nas, tls);
    // The NAS pairs back with the PC (over its socket: only its records
    // matter for the bus channel).
    let _pc_there = nas.pair(&pc, false);

    let link = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap();
    assert_eq!(link.vault_id(), nas.vault_id());

    // The NAS's facts: the crossable one comes, with the NAS's origin;
    // the relayable one stays there. A fact published after it, so its
    // absence is not a matter of time.
    nas.facts.publish("nas.jobs", None, &Staying { n: 1 });
    nas.facts.publish("nas.jobs", None, &Crossing { n: 2 });
    let from_nas = format!("node:{}", nas.vault_id());
    assert!(
        pc.wait_for(Crossing::KIND, &from_nas),
        "tls {tls}: {:?}",
        pc.sources(Crossing::KIND)
    );
    assert!(pc.sources(Staying::KIND).is_empty(), "tls {tls}");

    // The PC's facts reach the NAS the same way. The source the PC's fact
    // names is its own business: the NAS records the link's origin.
    pc.facts.publish(
        &format!("node:{}", "someone-else"),
        None,
        &Crossing { n: 3 },
    );
    pc.facts.publish("pc", None, &Staying { n: 4 });
    pc.facts.publish("pc", None, &Crossing { n: 5 });
    let from_pc = format!("node:{}", pc.vault_id());
    assert!(nas.wait_for(Crossing::KIND, &from_pc), "tls {tls}");
    let until = Instant::now() + SOON;
    while nas.sources(Crossing::KIND).len() < 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    let crossed = nas.sources(Crossing::KIND);
    // The NAS's own fact, then the PC's two, both with the PC's origin.
    assert_eq!(
        crossed,
        ["nas.jobs".to_string(), from_pc.clone(), from_pc.clone()],
        "tls {tls}"
    );
    assert!(nas.sources(Staying::KIND).iter().all(|s| s == "nas.jobs"));

    // A fact taken in is not sent back: the PC has the NAS's one once.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        pc.sources(Crossing::KIND)
            .iter()
            .filter(|s| **s == from_nas)
            .count(),
        1
    );
    drop(link);
}

#[test]
fn over_the_local_driver_a_crossable_fact_crosses_with_the_node_origin() {
    crosses_both_ways(false);
}

#[test]
fn over_tls_a_crossable_fact_crosses_with_the_node_origin() {
    crosses_both_ways(true);
}

#[test]
fn a_node_paired_one_way_only_is_refused_its_bus_channel() {
    for tls in [false, true] {
        let pc = Node::new("pc1");
        let nas = Node::new("nas1");
        let nas_here = pc.pair(&nas, tls);
        let refused = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap_err();
        assert_eq!(refused.code, "unknown", "tls {tls}: {refused}");
    }
}

#[test]
fn a_node_with_the_wrong_token_is_refused_its_bus_channel() {
    for tls in [false, true] {
        let pc = Node::new("pc2");
        let nas = Node::new("nas2");
        let nas_here = pc.pair(&nas, tls);
        nas.pair(&pc, false);
        pc.vault
            .set_node_secret(&nas_here, "not-the-token")
            .unwrap();
        let refused = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap_err();
        assert_eq!(refused.code, "unpaired", "tls {tls}: {refused}");
    }
}

/// One JSON line each way on a raw stream.
fn exchange(stream: &mut BufReader<UnixStream>, line: &Value) -> Value {
    let mut text = serde_json::to_vec(line).unwrap();
    text.push(b'\n');
    stream.get_mut().write_all(&text).unwrap();
    let mut answer = String::new();
    stream.read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap()
}

#[test]
fn a_peer_cannot_claim_another_nodes_vault_id() {
    let pc = Node::new("pc3");
    let nas = Node::new("nas3");
    nas.pair(&pc, false);
    // A third node holds the NAS's pairing token (it paired with it) and
    // claims to be the PC, which the NAS knows, without the PC's token.
    let raw = UnixStream::connect(bus_link::socket_of(&nas.command)).unwrap();
    raw.set_read_timeout(Some(SOON)).unwrap();
    let mut raw = BufReader::new(raw);
    let answer = exchange(&mut raw, &json!({ "token": nas.token() }));
    assert_eq!(answer["vault_id"], nas.vault_id());
    let answer = exchange(
        &mut raw,
        &json!({ "from": pc.vault_id(), "from_token": "a-guess" }),
    );
    assert_eq!(answer["refused"], "unknown", "{answer}");

    // Without the NAS's token, nothing is said at all.
    let raw = UnixStream::connect(bus_link::socket_of(&nas.command)).unwrap();
    raw.set_read_timeout(Some(SOON)).unwrap();
    let mut raw = BufReader::new(raw);
    let answer = exchange(&mut raw, &json!({ "token": "not-the-token" }));
    assert_eq!(answer["refused"], "unpaired", "{answer}");
    assert!(answer.get("vault_id").is_none());
}
