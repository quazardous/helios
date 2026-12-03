//! Links brokered by a listening node (`helios_node_core::broker`): three
//! nodes in this process, two "PCs" that do not listen and a "NAS" that
//! does, all over TLS on localhost.
//!
//! PC-A knows PC-B (its vault id, pinned certificate and pairing token)
//! but cannot dial it: PC-B's own reach answers nothing. PC-B calls in at
//! the NAS; PC-A's copies to PC-B's support go through a temporary
//! listener the NAS brokered, or through the NAS's relay when that
//! listener cannot be dialed. Calling in is bound to the caller's
//! certificate; the backup placement counts PC-B reachable through the
//! NAS and places a copy there.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_inspect::reach::Reach;
use helios_library::backup;
use helios_library::import;
use helios_node_core::broker::{self, BrokeredLink, CallOptions, Route};
use helios_node_core::link::{self, Channel, Peer};
use helios_node_core::{enrol, nodes, objects, placement, shared, tls};
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind, Volumes, detect,
    levels, registry,
};
use helios_vault::{ImageId, MemoryStore, Vault};
use serde_json::{Value, json};

/// A reach that answers nothing: a PC that does not listen.
const UNREACHABLE: &str = "tls://127.0.0.1:1";

/// One node of the test: its vault, a backup disk and its object
/// service.
struct Node {
    dir: PathBuf,
    disk: PathBuf,
    support: String,
    /// Its backup disk, when it has one.
    volume: Option<Volume>,
    vault: Arc<Vault<MemoryStore>>,
    service: objects::Service<MemoryStore>,
}

impl Node {
    fn new(name: &str) -> Self {
        Self::build(name, true)
    }

    /// A node with no disk of its own.
    fn bare(name: &str) -> Self {
        Self::build(name, false)
    }

    fn build(name: &str, with_disk: bool) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-brk-{}-{}-{name}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let disk = dir.join("disk");
        std::fs::create_dir_all(&disk).unwrap();
        let support = format!("uuid:{name}-backup");
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let volume = Volume {
            id: VolumeId(support.clone()),
            identified_by: Identity::Uuid,
            name: support.clone(),
            kind: VolumeKind::External,
            capacity: Some(1 << 40),
            free: Some(1 << 30),
            mount: Some(disk.clone()),
            roles: [Role::Storage].into_iter().collect(),
            ..detect::weak(&support, None)
        };
        let volumes = if with_disk {
            helios_storage::registry::remember(&vault, &volume, 1).unwrap();
            vec![volume.clone()]
        } else {
            Vec::new()
        };
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(volumes),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        Node {
            dir,
            disk,
            support,
            volume: with_disk.then_some(volume),
            vault,
            service,
        }
    }

    fn pairing(&self) -> Value {
        nodes::run(&self.vault, nodes::PAIRING, &json!({})).unwrap()
    }

    fn vault_id(&self) -> String {
        self.pairing()["vault_id"].as_str().unwrap().to_string()
    }

    /// Pairs with the listening `nas` over TLS, its `listen` role set:
    /// the NAS's id here.
    fn pair_listener(&self, nas: &Nas) -> String {
        let added = nodes::run(
            &self.vault,
            nodes::ADD,
            &json!({ "name": "nas", "reach": format!("tls://{}", nas.tls.addr()),
                     "token": nas.node.pairing()["token"] }),
        )
        .unwrap();
        let id = added["id"].as_str().unwrap().to_string();
        nodes::run(
            &self.vault,
            enrol::LISTEN_SET,
            &json!({ "node": id, "on": true }),
        )
        .unwrap();
        id
    }

    /// Knows `other` (its vault id, certificate and pairing token) at a
    /// reach that answers nothing: the id here.
    fn know_unreachable(&self, other: &Node) -> String {
        let pairing = other.pairing();
        let id = format!("node-{}", other.vault_id());
        self.vault
            .set_known_node(
                &id,
                Some(&json!({
                    "format": nodes::FORMAT, "name": "pc", "reach": UNREACHABLE,
                    "vault_id": pairing["vault_id"], "fingerprint": pairing["fingerprint"],
                    "state": "offline", "supports": [],
                })),
            )
            .unwrap();
        self.vault
            .set_node_secret(&id, pairing["token"].as_str().unwrap())
            .unwrap();
        id
    }

    fn photo(&self, name: &str, len: u32) -> (PathBuf, Vec<u8>, ImageId) {
        let content: Vec<u8> = (0..len).map(|i| (i % 249) as u8).collect();
        let file = self.dir.join(name);
        std::fs::write(&file, &content).unwrap();
        let hash = ImageId(helios_core::ContentHash(*blake3::hash(&content).as_bytes()));
        (file, content, hash)
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The listening node: a TLS port, the `listen` option on.
struct Nas {
    node: Node,
    tls: tls::Server,
}

impl Nas {
    fn new() -> Self {
        Self::of(Node::new("nas"))
    }

    fn of(node: Node) -> Self {
        let tls = tls::serve(
            node.vault.clone(),
            node.service.clone(),
            "127.0.0.1:0".parse().unwrap(),
        )
        .unwrap();
        nodes::run(
            &node.vault,
            enrol::LISTEN_SET,
            &json!({ "node": "self", "on": true }),
        )
        .unwrap();
        Nas { node, tls }
    }
}

/// Sends one control request to the listening node `id` of `vault`, as
/// that vault's node (its certificate presented).
fn rpc(vault: &Vault<MemoryStore>, id: &str, method: &str, params: Value) -> Result<Value, String> {
    broker::ask(vault, id, method, params)
}

/// Sends one control request to the TLS port of `nas`, presenting no
/// certificate.
fn anonymous(nas: &Nas, method: &str, mut params: Value) -> Result<Value, String> {
    let reach = Reach::parse(&format!("tls://{}", nas.tls.addr())).unwrap();
    params["token"] = nas.node.pairing()["token"].clone();
    let opened = link::registry()
        .driver(&reach)
        .and_then(|d| {
            d.open(
                &Peer {
                    id: "anonymous",
                    reach: &reach,
                    pin: Some(nas.tls.fingerprint()),
                    client: None,
                },
                Channel::Control,
            )
        })
        .map_err(|e| e.reason)?;
    let answer = link::request(
        opened.stream,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
    )
    .map_err(|e| e.to_string())?;
    match answer.get("error") {
        Some(e) => Err(e["message"].as_str().unwrap().to_string()),
        None => Ok(answer["result"].clone()),
    }
}

/// Whether `target` called in at the NAS lately, as the NAS says.
fn has_called_in(nas: &Nas, target: &Node) -> bool {
    let token = nas.node.pairing()["token"].clone();
    let answer = broker::run(
        &nas.node.vault,
        broker::REACHABLE,
        &json!({ "token": token, "vault_ids": [target.vault_id()] }),
    )
    .unwrap();
    answer["called_in"][0]["vault_id"] == json!(target.vault_id())
}

/// Waits until `target` has called in at the NAS.
fn called_in(nas: &Nas, target: &Node) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !has_called_in(nas, target) {
        assert!(Instant::now() < deadline, "never called in");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The three nodes, PC-B calling in at the NAS with `options`.
struct Three {
    nas: Nas,
    a: Node,
    b: Node,
    /// The NAS's id on PC-A, PC-B's id on PC-A.
    nas_on_a: String,
    b_on_a: String,
    _caller: broker::Caller,
}

fn three(options: &CallOptions) -> Three {
    let nas = Nas::new();
    let a = Node::new("pca");
    let b = Node::new("pcb");
    let nas_on_a = a.pair_listener(&nas);
    let nas_on_b = b.pair_listener(&nas);
    let b_on_a = a.know_unreachable(&b);
    b.know_unreachable(&a);
    let caller = broker::call_in(&b.vault, &b.service, options).unwrap();
    assert_eq!(caller.brokers(), [nas_on_b]);
    called_in(&nas, &b);
    Three {
        nas,
        a,
        b,
        nas_on_a,
        b_on_a,
        _caller: caller,
    }
}

/// Files under `dir`, recursively.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_copy_reaches_a_pc_that_does_not_listen_through_a_brokered_direct_link() {
    let t = three(&CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ..CallOptions::default()
    });
    let (file, content, hash) = t.a.photo("a.cr3", 300_000);
    let copy = nodes::push(
        &t.a.vault,
        &t.b_on_a,
        &t.b.support,
        Path::new("Helios Backup/2026/a.cr3"),
        &file,
    )
    .unwrap();
    assert_eq!(copy.route, Route::Brokered, "{copy:?}");
    assert_eq!(copy.via.as_deref(), Some(t.nas_on_a.as_str()));
    assert_eq!(copy.sent, content.len() as u64);
    let held = t.b.vault.locations(&hash).unwrap();
    assert!(held[0].present(), "PC-B recorded the copy");
    assert_eq!(std::fs::read(&held[0].path).unwrap(), content);
    // The record of PC-B on PC-A says how the copy went (`nodes.list`).
    let doc = t.a.vault.known_node(&t.b_on_a).unwrap().unwrap();
    assert_eq!(
        doc["route"],
        json!({ "path": "brokered", "via": t.nas_on_a })
    );
    assert!(broker::routes()["brokered"].as_u64().unwrap() >= 1);
    // The bytes came back the same way.
    let back = t.a.dir.join("back.part");
    assert_eq!(
        nodes::fetch(&t.a.vault, &t.b_on_a, &hash, &back).unwrap(),
        content.len() as u64
    );
    assert_eq!(std::fs::read(&back).unwrap(), content);
}

#[test]
fn with_the_direct_dial_blocked_a_copy_goes_through_the_relay_and_nothing_lands_on_the_nas() {
    // PC-B's temporary listener announces an address no one answers on,
    // as behind a NAT or a firewall.
    let t = three(&CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        advertise: Some(vec![UNREACHABLE.into()]),
        ..CallOptions::default()
    });
    let relayed = broker::relayed();
    let (file, content, hash) = t.a.photo("r.cr3", 400_000);
    let copy = nodes::push(
        &t.a.vault,
        &t.b_on_a,
        &t.b.support,
        Path::new("Helios Backup/2026/r.cr3"),
        &file,
    )
    .unwrap();
    assert_eq!(copy.route, Route::Relay, "{copy:?}");
    assert_eq!(copy.via.as_deref(), Some(t.nas_on_a.as_str()));
    assert!(t.b.vault.locations(&hash).unwrap()[0].present());
    // The pump counts the bytes once both ends are done, a moment after
    // the copy's answer came back.
    let deadline = Instant::now() + Duration::from_secs(10);
    while broker::relayed() < relayed + content.len() as u64 {
        assert!(
            Instant::now() < deadline,
            "the relay counted {}",
            broker::relayed()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The NAS passed the bytes on and kept nothing.
    assert!(t.nas.node.vault.locations(&hash).unwrap().is_empty());
    assert!(
        files(&t.nas.node.disk).is_empty(),
        "{:?}",
        files(&t.nas.node.disk)
    );
    let doc = t.a.vault.known_node(&t.b_on_a).unwrap().unwrap();
    assert_eq!(doc["route"]["path"], "relay");
}

#[test]
fn the_temporary_listener_and_its_ticket_expire() {
    let ttl = Duration::from_millis(800);
    let t = three(&CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ttl,
        ..CallOptions::default()
    });
    let b = t.b.pairing();
    let link = rpc(
        &t.a.vault,
        &t.nas_on_a,
        broker::BROKER,
        json!({ "from": t.a.vault_id(), "to": t.b.vault_id() }),
    )
    .unwrap();
    assert_eq!(link["mode"], "direct", "{link}");
    let address = link["addresses"][0].as_str().unwrap().to_string();
    let open = |ticket: &str| BrokeredLink {
        address: address.clone(),
        pin: b["fingerprint"].as_str().unwrap().into(),
        ticket: ticket.into(),
    };
    let token = b["token"].as_str().unwrap();
    let (_, _, hash) = t.a.photo("t.jpg", 10);
    let ticket = link["ticket"].as_str().unwrap();
    // While it lasts: its ticket opens it, another does not.
    objects::have(&open(ticket), token, &[hash], None).unwrap();
    let wrong = objects::have(&open("not-the-ticket"), token, &[hash], None).unwrap_err();
    assert_eq!(wrong.code, "ticket", "{wrong}");
    // Past its end the port is closed.
    std::thread::sleep(ttl + Duration::from_millis(300));
    let gone = objects::have(&open(ticket), token, &[hash], None).unwrap_err();
    assert_eq!(gone.code, "offline", "{gone}");
    // A copy afterwards is brokered again, with a new listener.
    let (file, _, _) = t.a.photo("after.jpg", 50_000);
    let copy = nodes::push(
        &t.a.vault,
        &t.b_on_a,
        &t.b.support,
        Path::new("Helios Backup/after.jpg"),
        &file,
    )
    .unwrap();
    assert_eq!(copy.route, Route::Brokered);
}

#[test]
fn a_refused_broker_gives_its_plain_reason() {
    let t = three(&CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ..CallOptions::default()
    });
    // PC-C, which PC-B does not know, asks a link to PC-B.
    let c = Node::new("pcc");
    c.pair_listener(&t.nas);
    let b_on_c = c.know_unreachable(&t.b);
    let (file, _, _) = c.photo("c.jpg", 1000);
    let err = nodes::push(
        &c.vault,
        &b_on_c,
        &t.b.support,
        Path::new("Helios Backup/c.jpg"),
        &file,
    )
    .unwrap_err();
    assert!(
        err.contains(&format!(
            "refused the link: this node does not know node {}",
            c.vault_id()
        )),
        "{err}"
    );
    // A node that never called in.
    let err = rpc(
        &t.a.vault,
        &t.nas_on_a,
        broker::BROKER,
        json!({ "from": t.a.vault_id(), "to": "no-such-vault" }),
    )
    .unwrap_err();
    assert!(err.contains("has not called in at this node"), "{err}");
    // The wrong token.
    let err = broker::run(
        &t.nas.node.vault,
        broker::BROKER,
        &json!({ "token": "wrong", "from": "x", "to": "y" }),
    )
    .unwrap_err();
    assert!(err.contains("not paired with the token"), "{err}");
    // A node whose listen option is off brokers nothing.
    nodes::run(
        &t.nas.node.vault,
        enrol::LISTEN_SET,
        &json!({ "node": "self", "on": false }),
    )
    .unwrap();
    let err = rpc(
        &t.a.vault,
        &t.nas_on_a,
        broker::BROKER,
        json!({ "from": t.a.vault_id(), "to": t.b.vault_id() }),
    )
    .unwrap_err();
    assert!(err.contains("does not broker links"), "{err}");
}

#[test]
fn a_node_calling_in_under_another_nodes_vault_id_is_refused() {
    let t = three(&CallOptions {
        bind: "127.0.0.1".parse().unwrap(),
        ..CallOptions::default()
    });
    // PC-X, paired with the NAS too, calls in as PC-B with its own
    // certificate while PC-B keeps calling in.
    let x = Node::new("pcx");
    let nas_on_x = x.pair_listener(&t.nas);
    let err = rpc(
        &x.vault,
        &nas_on_x,
        broker::WAIT,
        json!({ "vault_id": t.b.vault_id(), "wait_ms": 0 }),
    )
    .unwrap_err();
    assert!(
        err.contains(&format!(
            "node {} is called in at this node with another certificate",
            t.b.vault_id()
        )),
        "{err}"
    );
    // A node the NAS knows is pinned: PC-X cannot call in nor ask a link
    // as PC-A, even before PC-A ever called in.
    t.nas.node.know_unreachable(&t.a);
    for (method, params) in [
        (
            broker::WAIT,
            json!({ "vault_id": t.a.vault_id(), "wait_ms": 0 }),
        ),
        (
            broker::BROKER,
            json!({ "from": t.a.vault_id(), "to": t.b.vault_id() }),
        ),
    ] {
        let err = rpc(&x.vault, &nas_on_x, method, params).unwrap_err();
        assert!(
            err.contains(&format!("not the one of node {}", t.a.vault_id())),
            "{method}: {err}"
        );
    }
    // A link that presents no certificate calls in as no one.
    let err = anonymous(
        &t.nas,
        broker::WAIT,
        json!({ "vault_id": x.vault_id(), "wait_ms": 0 }),
    )
    .unwrap_err();
    assert!(err.contains("this link presented none"), "{err}");
    // PC-B is still the one called in, and PC-A's copies still reach it.
    let (file, _, hash) = t.a.photo("x.jpg", 2000);
    let copy = nodes::push(
        &t.a.vault,
        &t.b_on_a,
        &t.b.support,
        Path::new("Helios Backup/x.jpg"),
        &file,
    )
    .unwrap();
    assert_eq!(copy.route, Route::Brokered, "{copy:?}");
    assert!(t.b.vault.locations(&hash).unwrap()[0].present());
}

#[test]
fn a_listening_node_paired_after_the_start_is_called_in_at_and_one_removed_is_left() {
    let nas = Nas::new();
    let b = Node::new("pcb");
    let caller = broker::call_in(
        &b.vault,
        &b.service,
        &CallOptions {
            bind: "127.0.0.1".parse().unwrap(),
            reread: Duration::from_millis(200),
            ..CallOptions::default()
        },
    )
    .unwrap();
    assert!(caller.brokers().is_empty());
    let nas_on_b = b.pair_listener(&nas);
    called_in(&nas, &b);
    assert_eq!(caller.brokers(), std::slice::from_ref(&nas_on_b));
    nodes::run(&b.vault, nodes::REMOVE, &json!({ "id": nas_on_b })).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !caller.brokers().is_empty() {
        assert!(Instant::now() < deadline, "still calling in at the NAS");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The PC's disks plugged in.
struct Plugged(Vec<Volume>);

impl Volumes for Plugged {
    fn volumes(&self) -> Vec<Volume> {
        self.0.clone()
    }
}

/// The design note's default rule: `2 × normal` OR `1 × protected`, then
/// `1 × normal + 1 × protected` OR `2 × protected`.
fn default_rule() -> levels::Rule {
    use SupportClass::{Normal, Protected};
    levels::Rule {
        name: "Default".into(),
        query: String::new(),
        minimum: vec![
            levels::Alternative::of(&[(Normal, 2)]),
            levels::Alternative::of(&[(Protected, 1)]),
        ],
        target: vec![
            levels::Alternative::of(&[(Normal, 1), (Protected, 1)]),
            levels::Alternative::of(&[(Protected, 2)]),
        ],
        contents: levels::LevelContents::default(),
    }
}

/// `node` imports one photo into its library disk (in `plugged`), tied
/// to it as a scan does, under the default rule: its id.
fn imports(node: &Node, jobs: &Jobs, plugged: &Plugged, into: &Path) -> ImageId {
    let roll = node.dir.join("roll");
    std::fs::create_dir_all(&roll).unwrap();
    let bytes: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(roll.join("p.raf"), bytes).unwrap();
    let options = import::Options {
        placement: import::Placement::Copy {
            into: Some(into.to_path_buf()),
        },
        signals: false,
        ..import::Options::default()
    };
    import::import(
        &*node.vault,
        jobs,
        &[roll],
        &options,
        100,
        &mut |_: &Value| {},
    )
    .unwrap();
    helios_storage::scan::scan(&*node.vault, &plugged.volumes(), "pca", 20, None).unwrap();
    for v in plugged.volumes() {
        registry::save(&*node.vault, &v).unwrap();
    }
    let s = Strategy {
        triggers: [Trigger::ByHand].into(),
        rules: vec![default_rule()],
        ..Strategy::default()
    };
    strategy::save(&*node.vault, &Scope::Library, Some(&s)).unwrap();
    node.vault.images().unwrap()[0].id
}

#[test]
fn the_backup_places_a_copy_on_a_pc_that_does_not_listen_through_the_nas() {
    // The NAS brokers only: no disk of its own, so PC-B's is the target.
    let nas = Nas::of(Node::bare("nas"));
    let a = Node::bare("pca");
    let b = Node::new("pcb");
    let library = a.pairing()["library_id"].clone();
    for vault in [&nas.node.vault, &b.vault] {
        nodes::run(vault, nodes::JOIN, &json!({ "library_id": library })).unwrap();
    }
    // PC-B's disk is a protected backup support of the library.
    let protected = Volume {
        support: Some(SupportTerms {
            quota: None,
            class: SupportClass::Protected,
            preferred: false,
        }),
        ..b.volume.clone().unwrap()
    };
    registry::save(&*b.vault, &protected).unwrap();
    // PC-A: its library disk, one photo imported under the default rule.
    let mount = a.dir.join("lib");
    std::fs::create_dir_all(&mount).unwrap();
    let lib = Volume {
        id: VolumeId("uuid:pca-lib".into()),
        identified_by: Identity::Uuid,
        name: "pca-lib".into(),
        kind: VolumeKind::External,
        capacity: Some(1 << 40),
        free: Some(1 << 30),
        mount: Some(mount.clone()),
        roles: [Role::Library].into_iter().collect(),
        ..detect::weak("uuid:pca-lib", None)
    };
    registry::record(&*a.vault, std::slice::from_ref(&lib), "pca", 10, None).unwrap();
    registry::save(&*a.vault, &lib).unwrap();
    let plugged = Plugged(vec![lib]);
    let jobs = Jobs::new(Arc::new(Bus::new()));
    let id = imports(&a, &jobs, &plugged, &mount.join("Library"));

    // Paired with the NAS; PC-A and PC-B know each other; PC-B calls in.
    let nas_on_a = a.pair_listener(&nas);
    let nas_on_b = b.pair_listener(&nas);
    let b_on_a = a.know_unreachable(&b);
    b.know_unreachable(&a);
    let _caller = broker::call_in(
        &b.vault,
        &b.service,
        &CallOptions {
            bind: "127.0.0.1".parse().unwrap(),
            ..CallOptions::default()
        },
    )
    .unwrap();
    called_in(&nas, &b);
    // The library documents meet at the NAS: PC-B's support reaches PC-A.
    shared::sync(&b.vault, &nas_on_b, None).unwrap();
    shared::sync(&a.vault, &nas_on_a, None).unwrap();

    // PC-B answers nothing directly, but the NAS says it called in.
    let ping = nodes::run(&a.vault, nodes::PING, &json!({ "id": b_on_a })).unwrap();
    assert_eq!(ping["online"], false, "{ping}");
    assert_eq!(ping[nodes::REACHABLE_VIA], json!(nas_on_a), "{ping}");

    let reports = placement::run(
        &a.vault,
        &jobs,
        &plugged,
        Trigger::ByHand,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        None,
        backup::OFFLINE_COPY_MAX_AGE_DAYS,
    )
    .unwrap();
    let [report] = reports.as_slice() else {
        panic!("one target: {reports:?}")
    };
    assert_eq!(report.destination, Some(VolumeId(b.support.clone())));
    assert_eq!((report.copied, report.failed), (1, 0), "{report:?}");
    // On PC-B: the copy, recorded. On PC-A: the way it went.
    assert!(
        b.vault
            .locations(&id)
            .unwrap()
            .iter()
            .any(helios_vault::Location::present),
        "PC-B recorded the copy"
    );
    let doc = a.vault.known_node(&b_on_a).unwrap().unwrap();
    assert_eq!(doc["route"]["path"], "brokered", "{doc}");
    assert_eq!(doc["route"]["via"], json!(nas_on_a));
}
