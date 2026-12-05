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
//!   refused its bus channel;
//! - a point crossable with private data crosses only to a node granted
//!   it (`nodes.grant.set`), or to every node with the person's switch
//!   `nodes.private_without_grant` on;
//! - two nodes link by themselves from their known-node records
//!   (`Service::links`), one link per pair; the link comes back after
//!   one node restarts, and closing the links ends them both ways;
//! - `nodes.hello` lists the crossable points, and a ping keeps the list
//!   on the known node's record;
//! - a job started on the NAS shows on the PC with its origin, mirrored
//!   as a read-only promise named with the node; its progress arrives
//!   merged, and the file it is on crosses only under a grant.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use egui_pop_hooks::Kernel;
use helios_core::{Bus, BusJournal, Event, FactDecl};
use helios_node_core::{bus_link, cross_requests, link, nodes, objects, tls};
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

/// A fact that crosses with private data.
#[derive(Serialize)]
struct Private {
    path: &'static str,
}

impl Event for Private {
    const KIND: &'static str = "test.private";
}

const FACTS: &[FactDecl] = &[
    FactDecl::of::<Crossing>("A fact that crosses between nodes").crossable(),
    FactDecl::of::<Staying>("A fact relayed between processes only").relayable(),
    FactDecl::of::<Private>("A fact that crosses with private data").crossable_private(),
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
    service: bus_link::Service<MemoryStore>,
    _bus_socket: bus_link::Server,
    tls: tls::Server,
    /// Its jobs, on its fact bus: what a linked node's cancel stops.
    jobs: helios_core::jobs::Jobs,
    /// Its decisions waiting, by node name: `true` once answered.
    decisions: Arc<std::sync::Mutex<std::collections::BTreeMap<String, bool>>>,
}

impl Node {
    fn new(name: &str) -> Self {
        Self::on(
            Self::fresh_dir(name),
            Arc::new(Vault::new(MemoryStore::default())),
        )
    }

    /// An empty folder of its own for the node `name`.
    fn fresh_dir(name: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-bus-{}-{}-{name}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The node of `vault` in `dir`, its sockets there: a node started
    /// again on the vault of one stopped.
    fn on(dir: PathBuf, vault: Arc<Vault<MemoryStore>>) -> Self {
        Self::on_with(dir, vault, FACTS)
    }

    /// A new node declaring the facts `facts` instead of [`FACTS`].
    fn with_facts(name: &str, facts: &'static [FactDecl]) -> Self {
        Self::on_with(
            Self::fresh_dir(name),
            Arc::new(Vault::new(MemoryStore::default())),
            facts,
        )
    }

    fn on_with(
        dir: PathBuf,
        vault: Arc<Vault<MemoryStore>>,
        declared: &'static [FactDecl],
    ) -> Self {
        let facts = Arc::new(Bus::new());
        facts.declare([declared, helios_core::jobs::FACTS]);
        let (kernel, journal) = BusJournal::attach(
            facts.clone(),
            |j| Kernel::new().with_journal(j.clone()).with_relay(j),
            Kernel::declaration,
        );
        let refused = journal.declare(&*kernel, [declared, helios_core::jobs::FACTS]);
        assert!(refused.is_empty(), "{refused:?}");
        let command = dir.join("node.sock");
        let _ = std::fs::remove_file(&command);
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
        let jobs = helios_core::jobs::Jobs::new(facts.clone());
        let decisions: Arc<std::sync::Mutex<std::collections::BTreeMap<String, bool>>> =
            Arc::default();
        let answerers = {
            use cross_requests::{Code, Refusal};
            let decisions = decisions.clone();
            cross_requests::Answerers::default()
                .on(
                    cross_requests::JOB_CANCEL,
                    cross_requests::job_cancel(jobs.clone()),
                )
                .on(cross_requests::DECISION_ANSWER, move |input| {
                    let name = input["node"].as_str().unwrap_or_default();
                    let mut decisions = decisions.lock().unwrap();
                    match decisions.get_mut(name) {
                        None => Err(Refusal::new(
                            Code::NotFound,
                            format!("no decision `{name}`"),
                        )),
                        Some(true) => Err(Refusal::new(
                            Code::Answered,
                            format!("the decision `{name}` was answered already"),
                        )),
                        Some(answered) => {
                            *answered = true;
                            Ok(json!({ "answered": name }))
                        }
                    }
                })
        };
        let service =
            bus_link::service(vault.clone(), kernel.clone() as Arc<dyn bus_contract::Bus>)
                .with_requests(answerers);
        let bus_socket = bus_link::serve(service.clone(), &bus_link::socket_of(&command)).unwrap();
        let objects = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let tls = tls::serve_with(
            vault.clone(),
            objects,
            Some(service.clone()),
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
            service,
            _bus_socket: bus_socket,
            tls,
            jobs,
            decisions,
        }
    }

    /// Starts its links to every node it knows, quick to dial again.
    fn links(&self) -> bus_link::Links {
        self.service
            .links(bus_link::LinkOptions {
                rescan: Duration::from_millis(100),
                backoff: bus_link::Backoff {
                    first: Duration::from_millis(50),
                    max: Duration::from_millis(200),
                },
            })
            .unwrap()
    }

    /// Its links connected now: the ones it dialed, and the ones it
    /// answers.
    fn connected(&self) -> (usize, usize) {
        let status = self.service.mesh().status();
        let dialed = status["dialed"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["connected"] == true)
            .count();
        (dialed, status["answered"].as_array().unwrap().len())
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
        self.wait_count(kind, source, 1)
    }

    /// How many facts of `kind` from `source` are here.
    fn count(&self, kind: &str, source: &str) -> usize {
        self.sources(kind).iter().filter(|s| *s == source).count()
    }

    /// Waits until `n` facts of `kind` from `source` are here.
    fn wait_count(&self, kind: &str, source: &str, n: usize) -> bool {
        let until = Instant::now() + SOON;
        while Instant::now() < until {
            if self.count(kind, source) >= n {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        // A node started again on this one's folder keeps it.
        if !self.dir.join("keep").exists() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Waits until `check` holds, at most `within`.
fn until(within: Duration, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    check()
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

#[test]
fn a_private_fact_crosses_only_to_a_node_granted_it_or_with_the_switch_on() {
    let pc = Node::new("pc4");
    let nas = Node::new("nas4");
    let nas_here = pc.pair(&nas, false);
    let pc_there = nas.pair(&pc, false);
    let link = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap();
    let (from_nas, from_pc) = (
        format!("node:{}", nas.vault_id()),
        format!("node:{}", pc.vault_id()),
    );
    // Each check publishes a crossable fact after the private one and
    // waits for it: what is missing then is withheld, not late.
    let mut public = 0;
    let mut publish = |node: &Node, path: &'static str| {
        node.facts.publish("jobs", None, &Private { path });
        public += 1;
        node.facts.publish("jobs", None, &Crossing { n: public });
        public as usize
    };

    // No grant, switch off: the NAS keeps its private fact.
    let n = publish(&nas, "/photos/2026/a.nef");
    assert!(pc.wait_count(Crossing::KIND, &from_nas, n));
    assert_eq!(pc.count(Private::KIND, &from_nas), 0);

    // The NAS grants the PC its private data: the next one crosses, the
    // one withheld is not sent late.
    nodes::run(
        &nas.vault,
        nodes::GRANT_SET,
        &json!({ "id": pc_there, "private": true }),
    )
    .unwrap();
    let n = publish(&nas, "/photos/2026/b.nef");
    assert!(pc.wait_count(Crossing::KIND, &from_nas, n));
    assert!(pc.wait_for(Private::KIND, &from_nas));
    assert_eq!(pc.count(Private::KIND, &from_nas), 1);

    // Withdrawn: withheld again, from the next fact on.
    nodes::run(
        &nas.vault,
        nodes::GRANT_SET,
        &json!({ "id": pc_there, "private": false }),
    )
    .unwrap();
    let n = publish(&nas, "/photos/2026/c.nef");
    assert!(pc.wait_count(Crossing::KIND, &from_nas, n));
    assert_eq!(pc.count(Private::KIND, &from_nas), 1);

    // The person's switch on the NAS: private facts cross without a grant.
    nas.vault
        .set_config_layer("user", Some("[nodes]\nprivate_without_grant = true\n"))
        .unwrap();
    let n = publish(&nas, "/photos/2026/d.nef");
    assert!(pc.wait_count(Crossing::KIND, &from_nas, n));
    assert!(pc.wait_count(Private::KIND, &from_nas, 2));

    // The other way: the PC granted the NAS nothing and its switch is
    // off, so its private fact stays on the PC.
    publish(&pc, "/home/me/e.nef");
    assert!(nas.wait_for(Crossing::KIND, &from_pc));
    assert_eq!(nas.count(Private::KIND, &from_pc), 0);
    drop(link);
}

/// One link between the two nodes, whichever dialed it: one side dialed
/// and connected, the other answering it.
fn one_link(a: &Node, b: &Node) -> bool {
    let (ad, aa) = a.connected();
    let (bd, ba) = b.connected();
    (ad, aa, bd, ba) == (1, 0, 0, 1) || (ad, aa, bd, ba) == (0, 1, 1, 0)
}

#[test]
fn two_nodes_link_by_themselves_once_reconnect_after_a_restart_and_close_cleanly() {
    let pc = Node::new("pc5");
    let nas = Node::new("nas5");
    pc.pair(&nas, false);
    nas.pair(&pc, false);
    let (from_nas, from_pc) = (
        format!("node:{}", nas.vault_id()),
        format!("node:{}", pc.vault_id()),
    );
    // Both nodes dial each other from their known-node records; one link
    // is kept.
    let pc_links = pc.links();
    let nas_links = nas.links();
    assert!(
        until(SOON, || one_link(&pc, &nas)),
        "{} {}",
        pc.service.mesh().status(),
        nas.service.mesh().status()
    );
    // Once settled, a public fact crosses each way, once.
    std::thread::sleep(Duration::from_millis(300));
    assert!(one_link(&pc, &nas));
    nas.facts.publish("nas.jobs", None, &Crossing { n: 1 });
    pc.facts.publish("pc.jobs", None, &Crossing { n: 2 });
    assert!(pc.wait_for(Crossing::KIND, &from_nas));
    assert!(nas.wait_for(Crossing::KIND, &from_pc));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pc.count(Crossing::KIND, &from_nas), 1);
    assert_eq!(nas.count(Crossing::KIND, &from_pc), 1);

    // The NAS stops (its links closed, its sockets gone), then starts
    // again on the same vault: the link comes back by itself.
    let (dir, vault) = (nas.dir.clone(), nas.vault.clone());
    std::fs::write(dir.join("keep"), b"").unwrap();
    let closing = Instant::now();
    nas_links.close();
    drop(nas_links);
    assert!(closing.elapsed() < Duration::from_secs(3));
    drop(nas);
    assert!(
        until(SOON, || pc.connected() == (0, 0)),
        "{}",
        pc.service.mesh().status()
    );
    let nas = Node::on(dir.clone(), vault);
    std::fs::remove_file(dir.join("keep")).unwrap();
    let nas_links = nas.links();
    assert!(
        until(SOON, || one_link(&pc, &nas)),
        "{} {}",
        pc.service.mesh().status(),
        nas.service.mesh().status()
    );
    nas.facts.publish("nas.jobs", None, &Crossing { n: 3 });
    assert!(pc.wait_count(Crossing::KIND, &from_nas, 2));

    // The PC stops its links: they end both ways, none is opened again,
    // and its facts stay home.
    let closing = Instant::now();
    pc_links.close();
    assert!(closing.elapsed() < Duration::from_secs(3));
    assert!(pc.service.mesh().closing());
    assert_eq!(pc.connected(), (0, 0));
    assert!(
        until(SOON, || nas.connected() == (0, 0)),
        "{}",
        nas.service.mesh().status()
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(pc.connected(), (0, 0));
    let before = nas.count(Crossing::KIND, &from_pc);
    pc.facts.publish("pc.jobs", None, &Crossing { n: 4 });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(nas.count(Crossing::KIND, &from_pc), before);
    drop(nas_links);
}

/// A second crossable fact, kept at the same version on both nodes.
#[derive(Serialize)]
struct Other {
    n: u32,
}

impl Event for Other {
    const KIND: &'static str = "test.other";
}

/// [`Crossing`] at the point version `version`, and [`Other`] at 1.
fn facts_at(version: u32) -> &'static [FactDecl] {
    let mut crossing = FactDecl::of::<Crossing>("A fact that crosses between nodes").crossable();
    crossing.point = crossing.point.map(|p| p.version(version));
    Box::leak(Box::new([
        crossing,
        FactDecl::of::<Other>("Another fact that crosses").crossable(),
    ]))
}

#[test]
fn a_point_at_another_major_is_refused_with_its_reason_and_the_others_still_cross() {
    let pc = Node::with_facts("pc8", facts_at(2));
    let nas = Node::with_facts("nas8", facts_at(1));
    let nas_here = pc.pair(&nas, false);
    let pc_there = nas.pair(&pc, false);
    let link = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap();

    // Compared at the link's handshake, on both sides, kept on the
    // records with the plain reason.
    let record = pc.vault.known_node(&nas_here).unwrap().unwrap();
    assert_eq!(record["compat"]["state"], "incompatible", "{record}");
    assert_eq!(
        record["compat"]["points"][0]["reason"],
        "incompatible: test.crossing v2 here, v1 there"
    );
    let there = || nas.vault.known_node(&pc_there).unwrap().unwrap();
    assert!(
        until(SOON, || there()["compat"]["state"] == "incompatible"),
        "{}",
        there()
    );
    assert_eq!(
        there()["compat"]["points"][0]["reason"],
        "incompatible: test.crossing v1 here, v2 there"
    );

    // Each side's facts: the point at another major stays home, said and
    // counted; the other point crosses, both ways.
    nas.facts.publish("nas", None, &Crossing { n: 1 });
    nas.facts.publish("nas", None, &Other { n: 2 });
    pc.facts.publish("pc", None, &Crossing { n: 3 });
    pc.facts.publish("pc", None, &Other { n: 4 });
    let (from_nas, from_pc) = (
        format!("node:{}", nas.vault_id()),
        format!("node:{}", pc.vault_id()),
    );
    assert!(pc.wait_for(Other::KIND, &from_nas));
    assert!(nas.wait_for(Other::KIND, &from_pc));
    assert_eq!(pc.count(Crossing::KIND, &from_nas), 0);
    assert_eq!(nas.count(Crossing::KIND, &from_pc), 0);
    let refused = link.incompatible();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["point"], Crossing::KIND);
    assert!(refused[0]["refused"].as_u64().unwrap() >= 1, "{refused:?}");
    let answered = nas.service.mesh().status()["answered"].clone();
    assert!(
        answered[0]["incompatible"][0]["refused"].as_u64().unwrap() >= 1,
        "{answered}"
    );
    drop(link);
}

#[test]
fn the_same_point_versions_leave_no_compat_state() {
    let pc = Node::with_facts("pc9", facts_at(1));
    let nas = Node::with_facts("nas9", facts_at(1));
    let nas_here = pc.pair(&nas, false);
    nas.pair(&pc, false);
    let link = bus_link::connect(&pc.vault, pc.bus(), &nas_here).unwrap();
    let record = pc.vault.known_node(&nas_here).unwrap().unwrap();
    assert!(record.get("compat").is_none(), "{record}");
    assert!(link.incompatible().is_empty());
    nas.facts.publish("nas", None, &Crossing { n: 1 });
    assert!(pc.wait_for(Crossing::KIND, &format!("node:{}", nas.vault_id())));
    drop(link);
}

#[test]
fn hello_lists_the_crossable_points_and_a_ping_keeps_them_on_the_record() {
    let pc = Node::new("pc6");
    let nas = Node::new("nas6");
    let hello = nodes::run(&nas.vault, nodes::HELLO, &json!({ "token": nas.token() })).unwrap();
    let points = hello["crossable"].as_array().unwrap();
    let find = |kind: &str| points.iter().find(|p| p["point"] == kind).cloned();
    assert_eq!(
        find(Crossing::KIND),
        Some(json!({ "point": Crossing::KIND, "version": 1, "private": false }))
    );
    assert_eq!(find(Private::KIND).unwrap()["private"], true);
    assert_eq!(find(Staying::KIND), None, "{hello}");
    let nas_here = pc.pair(&nas, false);
    let ping = nodes::run(&pc.vault, nodes::PING, &json!({ "id": nas_here })).unwrap();
    assert_eq!(ping["online"], true, "{ping}");
    let record = pc.vault.known_node(&nas_here).unwrap().unwrap();
    assert!(
        record["crossable"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["point"] == Crossing::KIND),
        "{record}"
    );
}

#[test]
fn a_nas_job_shows_on_the_pc_with_its_origin_its_progress_merged_its_file_under_a_grant() {
    use helios_core::jobs::{self, Jobs, Progress, Start};
    let pc = Node::new("pc7");
    let nas = Node::new("nas7");
    pc.pair(&nas, false);
    let pc_there = nas.pair(&pc, false);
    // The PC's jobs model: its node mirrors every job it hears as a
    // promise (what the Activity lists).
    let _mirror =
        helios_node_core::job_promises::JobPromises::start(pc.vault.clone(), pc.facts.subscribe());
    // The NAS dials: what it sends is thinned on this link.
    let link = bus_link::connect(&nas.vault, nas.bus(), &pc_there).unwrap();
    let from_nas = format!("node:{}", nas.vault_id());

    // A fast import on the NAS: 300 steps of progress in one burst, each
    // naming its file, a log line, then its end.
    let nas_jobs = Jobs::new(nas.facts.clone());
    let job = nas_jobs.start(Start::new("import-1", "Import 300 photos", "import").total(300));
    for n in 1..=300u64 {
        job.progress(
            Progress::new()
                .counts(n, 300)
                .item(&format!("IMG_{n:04}.NEF")),
        );
    }
    job.log("IMG_0300.NEF: imported");
    job.finished();
    assert!(
        pc.wait_for(jobs::FINISHED, &from_nas),
        "{:?}",
        pc.sources(jobs::FINISHED)
    );
    let crossed = |kind: &str| -> Vec<Value> {
        pc.facts
            .since(0)
            .into_iter()
            .filter(|e| e.kind == kind && e.source == from_nas)
            .map(|e| e.payload)
            .collect()
    };
    let started = crossed(jobs::STARTED);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["title"], "Import 300 photos");
    assert_eq!(started[0]["id"], "import-1");
    // Merged: far fewer than 300 crossed, none naming its file, the
    // merged ones counted on the link.
    let progress = crossed(jobs::PROGRESS);
    assert!(
        !progress.is_empty() && progress.len() < 300,
        "{}",
        progress.len()
    );
    assert!(
        progress.iter().all(|p| p.get("item").is_none()),
        "{progress:?}"
    );
    assert!(link.thinned().merged > 0, "{:?}", link.thinned());
    // The log names a file: it stays on the NAS.
    assert!(crossed(jobs::LOG).is_empty());

    // On the PC, the NAS's job is its own promise, read-only, named with
    // the node (the PC calls it `other`), its origin said.
    let mirrored = || {
        pc.vault
            .promises(&helios_vault::promises::Filter::default())
            .unwrap()
            .into_iter()
            .find(|p| p.owner == format!("{from_nas}/import-1"))
    };
    assert!(until(SOON, || mirrored().is_some_and(|p| p.state.is_settled())));
    let promise = mirrored().unwrap();
    assert_eq!(promise.label, "Import 300 photos (other)");
    assert_eq!(promise.request["origin"], from_nas.as_str());
    assert_eq!(promise.request["cancellable"], false);

    // Granted the NAS's private data, the PC hears the file and the log.
    nodes::run(
        &nas.vault,
        nodes::GRANT_SET,
        &json!({ "id": pc_there, "private": true }),
    )
    .unwrap();
    let job = nas_jobs.start(Start::new("import-2", "Import 1 photo", "import").total(1));
    job.progress(Progress::new().counts(1, 1).item("IMG_0301.NEF"));
    job.log("IMG_0301.NEF: imported");
    job.finished();
    assert!(pc.wait_count(jobs::FINISHED, &from_nas, 2));
    assert!(
        crossed(jobs::PROGRESS)
            .iter()
            .any(|p| p["id"] == "import-2" && p["item"] == "IMG_0301.NEF"),
        "{:?}",
        crossed(jobs::PROGRESS)
    );
    assert!(pc.wait_for(jobs::LOG, &from_nas));
    drop(link);
}

/// Two members of the library that learned each other through it (no
/// pairing token either way) link their buses on their certificates
/// alone, and a crossable fact crosses (`helios_node_core::members`).
#[test]
fn two_learned_members_link_their_buses_on_their_certificates() {
    let (pc, laptop) = (Node::new("pc"), Node::new("laptop"));
    let library = helios_node_core::shared::library_id(&pc.vault).unwrap();
    helios_node_core::shared::join(&laptop.vault, &library).unwrap();
    // The PC founds the library and admits the laptop; the laptop gets
    // the admissions by the exchange. Each then learns the other as a
    // member: its certificate pinned, its TLS address, no token.
    let pc_fp = tls::certificate(&pc.vault).unwrap().fingerprint;
    let laptop_fp = tls::certificate(&laptop.vault).unwrap().fingerprint;
    helios_node_core::members::record_self(&pc.vault, "pc").unwrap();
    assert!(helios_node_core::members::admit(&pc.vault, &laptop.vault_id(), &laptop_fp).unwrap());
    helios_node_core::shared::sync_with(&laptop.vault, &pc.vault).unwrap();
    for (here, there, fp) in [(&pc, &laptop, &laptop_fp), (&laptop, &pc, &pc_fp)] {
        helios_node_core::members::record(
            &here.vault,
            &there.vault_id(),
            "other",
            fp,
            &[there.reach(true)],
            &there.vault_id(),
        )
        .unwrap();
        helios_node_core::members::settle(&here.vault).unwrap();
        let (id, doc) = here
            .vault
            .known_nodes()
            .unwrap()
            .into_iter()
            .find(|(_, d)| d["vault_id"] == there.vault_id().as_str())
            .expect("learned");
        assert_eq!(doc["member"], true);
        assert!(here.vault.node_secret(&id).unwrap().is_none(), "no token");
    }

    let _pc_links = pc.links();
    let _laptop_links = laptop.links();
    assert!(
        until(SOON, || pc.connected().0 + pc.connected().1 > 0),
        "the learned members link: {}",
        pc.service.mesh().status()
    );
    laptop.facts.publish("laptop", None, &Crossing { n: 1 });
    let from_laptop = format!("node:{}", laptop.vault_id());
    assert!(
        pc.wait_for(Crossing::KIND, &from_laptop),
        "{:?}",
        pc.sources(Crossing::KIND)
    );
}

/// A node presenting a member's certificate links under that member's
/// vault id only: claiming another one is refused (`identity`).
#[test]
fn a_member_claiming_another_vault_id_on_the_bus_is_refused() {
    let (pc, laptop, other) = (Node::new("pc"), Node::new("laptop"), Node::new("other"));
    for there in [&laptop, &other] {
        let fingerprint = tls::certificate(&there.vault).unwrap().fingerprint;
        helios_node_core::members::record(
            &pc.vault,
            &there.vault_id(),
            "member",
            &fingerprint,
            &[there.reach(true)],
            &pc.vault_id(),
        )
        .unwrap();
        helios_node_core::members::admit(&pc.vault, &there.vault_id(), &fingerprint).unwrap();
    }
    helios_node_core::members::settle(&pc.vault).unwrap();
    // The laptop dials the PC with its own certificate, and says it is
    // the other member.
    let reach = helios_inspect::reach::Reach::parse(&pc.reach(true)).unwrap();
    let cert = tls::certificate(&laptop.vault).unwrap();
    let pin = tls::certificate(&pc.vault).unwrap().fingerprint;
    let mut stream = link::registry()
        .driver(&reach)
        .unwrap()
        .open(
            &link::Peer {
                id: "probe",
                reach: &reach,
                pin: Some(&pin),
                client: Some(&cert),
            },
            link::Channel::Bus,
        )
        .unwrap()
        .stream;
    let line = |stream: &mut Box<dyn link::Duplex>, v: Value| {
        let mut bytes = serde_json::to_vec(&v).unwrap();
        bytes.push(b'\n');
        stream.write_all(&bytes).unwrap();
        stream.flush().unwrap();
    };
    // The bus channel's reads time out often: a byte at a time, through
    // the timeouts, until the line ends.
    let read = |stream: &mut Box<dyn link::Duplex>| {
        let (mut text, mut byte) = (Vec::new(), [0u8; 1]);
        let end = Instant::now() + SOON;
        while Instant::now() < end {
            match stream.read(&mut byte) {
                Ok(1) if byte[0] == b'\n' => break,
                Ok(1) => text.push(byte[0]),
                Ok(_) => break,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => panic!("{e}"),
            }
        }
        serde_json::from_slice::<Value>(&text).unwrap()
    };
    line(&mut stream, json!({ "token": "" }));
    assert_eq!(read(&mut stream)["vault_id"], pc.vault_id().as_str());
    line(
        &mut stream,
        json!({ "from": other.vault_id(), "from_token": "" }),
    );
    let answer = read(&mut stream);
    assert_eq!(answer["refused"], "identity", "{answer}");
}

/// Asks the known node `id` the request `kind` with `input` from `node`
/// (`nodes.request`): its answer, or the refusal's code.
fn ask(node: &Node, id: &str, kind: &str, input: Value) -> Result<Value, String> {
    nodes::run(
        &node.vault,
        nodes::REQUEST,
        &json!({ "id": id, "request": kind, "input": input }),
    )
    .map(|answer| answer["answer"].clone())
    .map_err(|reason| {
        cross_requests::Refusal::from_reason(&reason)
            .code
            .as_str()
            .to_string()
    })
}

/// The cross-node requests (F3): a closed list, each run on the target
/// only under the target's own grant to the asking node, the answer or
/// the refusal coming back over the link.
#[test]
fn a_linked_node_cancels_a_job_and_answers_a_decision_only_under_the_target_s_grant() {
    let pc = Node::new("pc-f3");
    let nas = Node::new("nas-f3");
    let nas_here = pc.pair(&nas, false);
    let pc_there = nas.pair(&pc, false);
    let from_nas = format!("node:{}", nas.vault_id());

    // Offline first: no link up yet.
    assert_eq!(
        ask(
            &pc,
            &nas_here,
            cross_requests::JOB_CANCEL,
            json!({ "id": "x" })
        )
        .unwrap_err(),
        "offline"
    );
    let _pc_links = pc.links();
    let _nas_links = nas.links();
    assert!(
        until(SOON, || ask(
            &pc,
            &nas_here,
            cross_requests::GRANTED,
            json!({})
        )
        .is_ok()),
        "{} {}",
        pc.service.mesh().status(),
        nas.service.mesh().status()
    );

    // A job running on the NAS, cancellable there.
    let job = Arc::new(
        nas.jobs
            .start(helios_core::jobs::Start::new("import-1", "Import 3 photos", "import").total(3)),
    );
    let stop = job.clone();
    job.on_cancel(move || stop.cancelled());
    let cancel = json!({ "id": "import-1" });

    // Not granted: refused, the job runs on.
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::JOB_CANCEL, cancel.clone()).unwrap_err(),
        "not_granted"
    );
    assert!(!job.ended());
    // The PC granting the NAS on its own side, or claiming a grant in
    // its input, changes nothing: the NAS reads its own record.
    nodes::run(
        &pc.vault,
        nodes::GRANT_SET,
        &json!({ "id": nas_here, "requests": [cross_requests::JOB_CANCEL] }),
    )
    .unwrap();
    assert_eq!(
        ask(
            &pc,
            &nas_here,
            cross_requests::JOB_CANCEL,
            json!({ "id": "import-1", "grants": { "requests": [cross_requests::JOB_CANCEL] } })
        )
        .unwrap_err(),
        "not_granted"
    );
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::GRANTED, json!({})).unwrap(),
        json!({ "requests": [] })
    );

    // The NAS grants the PC the cancel: kept on its record, listed.
    let granted = nodes::run(
        &nas.vault,
        nodes::GRANT_SET,
        &json!({ "id": pc_there, "requests": [cross_requests::JOB_CANCEL] }),
    )
    .unwrap();
    assert_eq!(
        granted["grants"]["requests"],
        json!([cross_requests::JOB_CANCEL])
    );
    assert_eq!(granted["grants"]["private"], false);
    let listed = nodes::run(&nas.vault, nodes::LIST, &json!({})).unwrap();
    assert!(
        listed.to_string().contains(cross_requests::JOB_CANCEL),
        "{listed}"
    );
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::GRANTED, json!({})).unwrap(),
        json!({ "requests": [cross_requests::JOB_CANCEL] })
    );
    // Now the cancel runs on the NAS, and the PC hears it cancelled.
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::JOB_CANCEL, cancel.clone()).unwrap()["cancelling"],
        "import-1"
    );
    assert!(job.ended());
    assert!(pc.wait_for(helios_core::jobs::CANCELLED, &from_nas));
    // Again: no such running job.
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::JOB_CANCEL, cancel).unwrap_err(),
        "not_found"
    );

    // A decision waiting on the NAS: refused until granted, answered
    // once, a second answer refused.
    nas.decisions.lock().unwrap().insert("bright".into(), false);
    let answer = json!({ "node": "bright", "values": { "ev": 0.5 } });
    assert_eq!(
        ask(
            &pc,
            &nas_here,
            cross_requests::DECISION_ANSWER,
            answer.clone()
        )
        .unwrap_err(),
        "not_granted"
    );
    nodes::run(
        &nas.vault,
        nodes::GRANT_SET,
        &json!({ "id": pc_there,
                 "requests": [cross_requests::JOB_CANCEL, cross_requests::DECISION_ANSWER] }),
    )
    .unwrap();
    assert_eq!(
        ask(
            &pc,
            &nas_here,
            cross_requests::DECISION_ANSWER,
            answer.clone()
        )
        .unwrap()["answered"],
        "bright"
    );
    assert_eq!(
        ask(&pc, &nas_here, cross_requests::DECISION_ANSWER, answer).unwrap_err(),
        "answered"
    );

    // Not on the list: refused before it leaves the PC (the NAS's own
    // refusal is `bus_link`'s unit test).
    assert_eq!(
        ask(&pc, &nas_here, "helios.library.delete", json!({})).unwrap_err(),
        "unknown_request"
    );
    assert!(
        nodes::run(
            &nas.vault,
            nodes::GRANT_SET,
            &json!({ "id": pc_there, "requests": ["helios.library.delete"] }),
        )
        .is_err()
    );
}

/// Knows `other` (its vault id, certificate and pairing token) at a
/// reach that answers nothing: a PC that does not listen. Its id here.
fn know_unreachable(node: &Node, other: &Node) -> String {
    let pairing = other.pairing();
    let id = format!("node-{}", other.vault_id());
    node.vault
        .set_known_node(
            &id,
            Some(&json!({
                "format": nodes::FORMAT, "name": "pc", "reach": "tls://127.0.0.1:1",
                "vault_id": pairing["vault_id"], "fingerprint": pairing["fingerprint"],
                "state": "offline", "supports": [],
            })),
        )
        .unwrap();
    node.vault
        .set_node_secret(&id, pairing["token"].as_str().unwrap())
        .unwrap();
    id
}

/// Two PCs whose own reach answers nothing link their buses through a
/// listening node: PC-B calls in at the NAS with its bus, and PC-A's
/// bus channel goes over a temporary listener the NAS brokers.
#[test]
fn a_bus_link_goes_through_a_listening_node_when_the_node_listens_nowhere() {
    use helios_node_core::{broker, enrol};
    let (nas, pc_a, pc_b) = (Node::new("nas"), Node::new("pca"), Node::new("pcb"));
    nodes::run(
        &nas.vault,
        enrol::LISTEN_SET,
        &json!({ "node": "self", "on": true }),
    )
    .unwrap();
    for pc in [&pc_a, &pc_b] {
        let id = pc.pair(&nas, true);
        nodes::run(
            &pc.vault,
            enrol::LISTEN_SET,
            &json!({ "node": id, "on": true }),
        )
        .unwrap();
    }
    let b_on_a = know_unreachable(&pc_a, &pc_b);
    know_unreachable(&pc_b, &pc_a);
    let objects_b = objects::service(
        pc_b.vault.clone(),
        objects::Options {
            thumbs: None,
            volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
            map_dirs: Vec::new(),
            catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
        },
    );
    let options = broker::CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ..broker::CallOptions::default()
    };
    let _calls =
        broker::call_in_with(&pc_b.vault, &objects_b, Some(&pc_b.service), &options).unwrap();
    // Linked once PC-B has called in.
    let mut link = None;
    assert!(until(Duration::from_secs(10), || {
        link = bus_link::connect(&pc_a.vault, pc_a.bus(), &b_on_a).ok();
        link.is_some()
    }));
    let link = link.unwrap();
    assert_eq!(link.vault_id(), pc_b.vault_id());
    pc_b.facts.publish("pcb.jobs", None, &Crossing { n: 1 });
    let from_b = format!("node:{}", pc_b.vault_id());
    assert!(
        pc_a.wait_for(Crossing::KIND, &from_b),
        "{:?}",
        pc_a.sources(Crossing::KIND)
    );
    pc_a.facts.publish("pca", None, &Crossing { n: 2 });
    assert!(pc_b.wait_for(Crossing::KIND, &format!("node:{}", pc_a.vault_id())));
    drop(link);
}
