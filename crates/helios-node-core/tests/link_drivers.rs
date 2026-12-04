//! The node-to-node transports (`helios_node_core::link`): one suite run
//! against each driver, `local` (the NAS's sockets here), `ssh` (a
//! stand-in for the system ssh that forwards the Unix socket the same way,
//! `-L here:there`, so no sshd is needed; it needs `python3`) and `tls`
//! (the NAS's TLS port on localhost, its certificate pinned).
//!
//! Each test makes its own pair of nodes in this process: the NAS's
//! vault serving its control and object services on every transport, and
//! the PC's vault pairing with it through `nodes.add`.
#![cfg(unix)]
// Setting HELIOS_SSH, once, for the tunnels this process opens.
#![allow(
    unsafe_code,
    reason = "std::env::set_var of HELIOS_SSH, once, before the tunnels start"
)]

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use helios_node_core::{link, nodes, objects, tls};
use helios_storage::{Identity, Role, Volume, VolumeId, VolumeKind, detect};
use helios_vault::{ImageId, MemoryStore, Vault};
use serde_json::{Value, json};

/// Stands in for `ssh`: forwards the `-L` socket to the remote path, as
/// `ssh -N -L here:there` does.
const FAKE_SSH: &str = r"#!/usr/bin/env python3
import os, socket, sys, threading
args = sys.argv[1:]
fwd = None
i = 0
while i < len(args):
    if args[i] == '-L':
        fwd = args[i + 1]; i += 2
    elif args[i] in ('-o', '-p'):
        i += 2
    else:
        i += 1
here, there = fwd.split(':', 1)
try:
    os.unlink(here)
except FileNotFoundError:
    pass
server = socket.socket(socket.AF_UNIX)
server.bind(here)
server.listen(16)
def pump(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    try:
        b.shutdown(socket.SHUT_WR)
    except OSError:
        pass
def serve(client):
    remote = socket.socket(socket.AF_UNIX)
    try:
        remote.connect(there)
    except OSError:
        client.close()
        return
    threading.Thread(target=pump, args=(remote, client), daemon=True).start()
    pump(client, remote)
while True:
    client, _ = server.accept()
    threading.Thread(target=serve, args=(client,), daemon=True).start()
";

const SUPPORT: &str = "uuid:nas-backup";

fn fake_ssh() {
    static SSH: OnceLock<PathBuf> = OnceLock::new();
    SSH.get_or_init(|| {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("hl-lnkssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any tunnel of this process starts ssh.
        unsafe { std::env::set_var(helios_inspect::reach::SSH_ENV, &ssh) };
        ssh
    });
}

#[derive(Clone, Copy, Debug)]
enum Driver {
    Local,
    Ssh,
    Tls,
}

/// The NAS, served on every transport.
struct Nas {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    service: objects::Service<MemoryStore>,
    command: PathBuf,
    _objects: objects::Server,
    tls: tls::Server,
}

impl Nas {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        fake_ssh();
        // Short: Unix socket paths are limited to about 100 bytes.
        let dir = std::env::temp_dir().join(format!(
            "hl-lnk-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let mount = dir.join("disk");
        std::fs::create_dir_all(&mount).unwrap();
        let disk = Volume {
            id: VolumeId(SUPPORT.into()),
            identified_by: Identity::Uuid,
            name: SUPPORT.into(),
            kind: VolumeKind::External,
            capacity: Some(1 << 40),
            free: Some(1 << 30),
            mount: Some(mount),
            roles: [Role::Storage].into_iter().collect(),
            ..detect::weak(SUPPORT, None)
        };
        helios_storage::registry::remember(&vault, &disk, 1).unwrap();
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(vec![disk]),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        // The command socket, answering what a linked node asks.
        let command = dir.join("nas.sock");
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
        let objects =
            objects::serve_service(service.clone(), &objects::socket_of(&command)).unwrap();
        let tls = tls::serve(
            vault.clone(),
            service.clone(),
            "127.0.0.1:0".parse().unwrap(),
        )
        .unwrap();
        Nas {
            dir,
            vault,
            service,
            command,
            _objects: objects,
            tls,
        }
    }

    fn reach(&self, driver: Driver) -> String {
        match driver {
            Driver::Local => self.command.display().to_string(),
            Driver::Ssh => format!("ssh://nas{}", self.command.display()),
            Driver::Tls => format!("tls://{}", self.tls.addr()),
        }
    }

    fn token(&self) -> String {
        nodes::run(&self.vault, nodes::PAIRING, &json!({})).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

impl Drop for Nas {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn add(pc: &Vault<MemoryStore>, reach: &str, token: &str) -> Result<Value, String> {
    nodes::run(
        pc,
        nodes::ADD,
        &json!({ "name": "nas", "reach": reach, "token": token }),
    )
}

fn suite(driver: Driver) {
    let nas = Nas::new();
    let pc = Vault::new(MemoryStore::default());
    let reach = nas.reach(driver);

    // The wrong token is refused, and nothing is recorded.
    let err = add(&pc, &reach, "not-the-token").unwrap_err();
    assert!(err.contains("refused"), "{driver:?}: {err}");
    assert!(pc.known_nodes().unwrap().is_empty());

    // Paired: over TLS, the certificate presented is pinned.
    let added = add(&pc, &reach, &nas.token()).unwrap();
    assert_eq!(added["state"], "online", "{driver:?}: {added}");
    let id = added["id"].as_str().unwrap().to_string();
    let doc = pc.known_node(&id).unwrap().unwrap();
    match driver {
        Driver::Tls => assert_eq!(doc["fingerprint"], nas.tls.fingerprint()),
        _ => assert!(doc.get("fingerprint").is_none(), "{doc}"),
    }

    // A ping reaches it.
    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{driver:?}: {ping}");
    assert_eq!(ping["online"], true);

    // An object goes there and comes back.
    let content: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let file = nas.dir.join("pc-photo.cr3");
    std::fs::write(&file, &content).unwrap();
    let hash = ImageId(helios_core::ContentHash(*blake3::hash(&content).as_bytes()));
    let copy = nodes::push(
        &pc,
        &id,
        SUPPORT,
        Path::new("Helios Backup/2026/p.cr3"),
        &file,
    )
    .unwrap();
    assert!(!copy.already, "{driver:?}");
    assert_eq!(copy.sent, content.len() as u64);
    assert_eq!(copy.hash, hash);
    assert!(nas.vault.locations(&hash).unwrap()[0].present());
    let back = nas.dir.join("back.part");
    let size = nodes::fetch(&pc, &id, &hash, &back).unwrap();
    assert_eq!(size, content.len() as u64);
    assert_eq!(std::fs::read(&back).unwrap(), content);

    // Stopping, the PC tells the NAS it goes away: the goodbye crosses
    // the control channel (the NAS, paired one way, knows no PC to mark).
    let told = nodes::say_goodbye(&pc, std::time::Duration::from_secs(5));
    assert_eq!(told, 1, "{driver:?}: the NAS heard the goodbye");

    nodes::run(&pc, nodes::REMOVE, &json!({ "id": id })).unwrap();
}

#[test]
fn the_local_driver_pairs_pings_and_carries_objects() {
    suite(Driver::Local);
}

#[test]
fn the_ssh_driver_pairs_pings_and_carries_objects() {
    suite(Driver::Ssh);
}

#[test]
fn the_tls_driver_pins_the_certificate_pings_and_carries_objects() {
    suite(Driver::Tls);
}

#[test]
fn over_tls_a_swapped_certificate_is_refused() {
    let nas = Nas::new();
    let pc = Vault::new(MemoryStore::default());
    let added = add(&pc, &nas.reach(Driver::Tls), &nas.token()).unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    let pinned = nas.tls.fingerprint().to_string();

    // The NAS's certificate is replaced (its vault's identity kept): the
    // node answering on the new port is the same vault, another key.
    nas.vault.set_node_certificate(None).unwrap();
    let swapped = tls::serve(
        nas.vault.clone(),
        nas.service.clone(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    assert_ne!(swapped.fingerprint(), pinned);
    let mut doc = pc.known_node(&id).unwrap().unwrap();
    // Its only address now: the old one is no hint any more.
    doc["reach"] = json!(format!("tls://{}", swapped.addr()));
    doc[nodes::ADDRESSES] = json!([doc["reach"]]);
    pc.set_known_node(&id, Some(&doc)).unwrap();

    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "refused", "{ping}");
    let reason = ping["reason"].as_str().unwrap();
    assert!(reason.contains("certificate changed"), "{reason}");
    assert!(
        reason.contains(&pinned) && reason.contains(swapped.fingerprint()),
        "{reason}"
    );
    // No object goes to it either.
    let file = nas.dir.join("x.jpg");
    std::fs::write(&file, b"photo").unwrap();
    let err = nodes::push(&pc, &id, SUPPORT, Path::new("Helios Backup/x.jpg"), &file).unwrap_err();
    assert!(err.contains("certificate changed"), "{err}");
}

#[test]
fn over_tls_a_fingerprint_given_at_pairing_is_checked_first() {
    let nas = Nas::new();
    let pc = Vault::new(MemoryStore::default());
    let pairing = nodes::run(&nas.vault, nodes::PAIRING, &json!({})).unwrap();
    assert_eq!(pairing["fingerprint"], nas.tls.fingerprint());
    let wrong = "0".repeat(64);
    let err = nodes::run(
        &pc,
        nodes::ADD,
        &json!({ "name": "nas", "reach": nas.reach(Driver::Tls),
                 "token": pairing["token"], "fingerprint": wrong }),
    )
    .unwrap_err();
    assert!(err.contains("certificate changed"), "{err}");
    assert!(pc.known_nodes().unwrap().is_empty());
    let added = nodes::run(
        &pc,
        nodes::ADD,
        &json!({ "name": "nas", "reach": nas.reach(Driver::Tls),
                 "token": pairing["token"], "fingerprint": pairing["fingerprint"] }),
    )
    .unwrap();
    assert_eq!(added["fingerprint"], nas.tls.fingerprint());
}

#[test]
fn the_tls_control_channel_answers_hello_only() {
    let nas = Nas::new();
    let reach = helios_inspect::reach::Reach::parse(&nas.reach(Driver::Tls)).unwrap();
    let peer = link::Peer {
        id: "probe",
        reach: &reach,
        pin: Some(nas.tls.fingerprint()),
        client: None,
    };
    let driver = link::registry().driver(&reach).unwrap();
    let opened = driver.open(&peer, link::Channel::Control).unwrap();
    assert_eq!(driver.state("probe"), link::LinkState::Up);
    let answer = link::request(
        opened.stream,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "library.import", "params": {} }),
    )
    .unwrap();
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not answered"),
        "{answer}"
    );
}

/// A known node's addresses are hints: the NAS knows the PC at an
/// address that went stale (its IP changed), learns the new one from the
/// link the PC makes to it, matched by the PC's pinned key, and its next
/// ping falls through to it, which then leads the list.
#[test]
fn over_tls_a_changed_address_is_learned_from_the_peers_own_link() {
    let nas = Nas::new();
    let pc = Nas::new();
    let added = add(&pc.vault, &nas.reach(Driver::Tls), &nas.token()).unwrap();
    let nas_id = added["id"].as_str().unwrap().to_string();

    // The NAS knows the PC too, by its key, at an address it left.
    let pairing = nodes::run(&pc.vault, nodes::PAIRING, &json!({})).unwrap();
    let port = pc.tls.addr().port();
    let stale = format!("tls://127.0.0.2:{port}");
    let now = format!("tls://127.0.0.1:{port}");
    nas.vault
        .set_known_node(
            "node-pc",
            Some(&json!({
                "format": nodes::FORMAT, "name": "pc", "reach": stale,
                "addresses": [stale], "vault_id": pairing["vault_id"],
                "fingerprint": pc.tls.fingerprint(), "state": "offline",
            })),
        )
        .unwrap();
    nas.vault.set_node_secret("node-pc", &pc.token()).unwrap();

    // The PC sends the NAS a photo: its link presents its certificate, so
    // the NAS hears where it is now.
    let file = pc.dir.join("p.jpg");
    std::fs::write(&file, b"photo").unwrap();
    nodes::push(
        &pc.vault,
        &nas_id,
        SUPPORT,
        Path::new("Helios Backup/p.jpg"),
        &file,
    )
    .unwrap();
    let doc = nas.vault.known_node("node-pc").unwrap().unwrap();
    assert_eq!(doc[nodes::ADDRESSES], json!([stale, now]), "{doc}");
    assert_eq!(doc["reach"], stale, "a hint does not replace the reach");

    // Pinging it, the stale address fails and the hint answers.
    let ping = nodes::run(&nas.vault, nodes::PING, &json!({ "id": "node-pc" })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    assert_eq!(ping["address"], now, "{ping}");
    let doc = nas.vault.known_node("node-pc").unwrap().unwrap();
    assert_eq!(doc["reach"], now, "{doc}");
    assert_eq!(doc[nodes::ADDRESSES], json!([now, stale]), "{doc}");

    // A link from an address already known writes nothing.
    nodes::push(
        &pc.vault,
        &nas_id,
        SUPPORT,
        Path::new("Helios Backup/p.jpg"),
        &file,
    )
    .unwrap();
    let again = nas.vault.known_node("node-pc").unwrap().unwrap();
    assert_eq!(again[nodes::ADDRESSES], doc[nodes::ADDRESSES]);
}

/// A link presenting a key no known node is pinned to teaches nothing.
#[test]
fn over_tls_a_stranger_key_adds_no_hint() {
    let nas = Nas::new();
    let pc = Nas::new();
    let added = add(&pc.vault, &nas.reach(Driver::Tls), &nas.token()).unwrap();
    let nas_id = added["id"].as_str().unwrap().to_string();
    let other = format!("tls://127.0.0.2:{}", pc.tls.addr().port());
    nas.vault
        .set_known_node(
            "node-other",
            Some(&json!({
                "format": nodes::FORMAT, "name": "other", "reach": other,
                "addresses": [other], "vault_id": "other",
                "fingerprint": "0".repeat(64),
            })),
        )
        .unwrap();
    let file = pc.dir.join("p.jpg");
    std::fs::write(&file, b"photo").unwrap();
    nodes::push(
        &pc.vault,
        &nas_id,
        SUPPORT,
        Path::new("Helios Backup/p.jpg"),
        &file,
    )
    .unwrap();
    let doc = nas.vault.known_node("node-other").unwrap().unwrap();
    assert_eq!(doc[nodes::ADDRESSES], json!([other]), "{doc}");
}

/// A known node recorded with one address, before the hints, gets it as
/// its list at its next ping, once.
#[test]
fn a_single_stored_address_migrates_into_the_list() {
    let nas = Nas::new();
    let pc = Vault::new(MemoryStore::default());
    let added = add(&pc, &nas.reach(Driver::Tls), &nas.token()).unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    let mut doc = pc.known_node(&id).unwrap().unwrap();
    doc.as_object_mut().unwrap().remove(nodes::ADDRESSES);
    pc.set_known_node(&id, Some(&doc)).unwrap();

    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    let doc = pc.known_node(&id).unwrap().unwrap();
    assert_eq!(
        doc[nodes::ADDRESSES],
        json!([nas.reach(Driver::Tls)]),
        "{doc}"
    );
}

/// The LAN announce: the PC knows the NAS at an address it left (its IP
/// changed). An announce whose key is no known node's changes nothing;
/// the NAS's own, matched by its pinned key, gives its new address as a
/// hint, written once, and the next ping finds it there.
#[test]
fn over_tls_a_lan_announce_heard_by_key_finds_a_node_whose_ip_changed() {
    use helios_node_core::lan;
    let nas = Nas::new();
    let pc = Vault::new(MemoryStore::default());
    let added = add(&pc, &nas.reach(Driver::Tls), &nas.token()).unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    let port = nas.tls.addr().port();
    let stale = format!("tls://127.0.0.2:{port}");
    let now = format!("tls://127.0.0.1:{port}");
    let mut doc = pc.known_node(&id).unwrap().unwrap();
    doc["reach"] = json!(stale);
    doc[nodes::ADDRESSES] = json!([stale]);
    pc.set_known_node(&id, Some(&doc)).unwrap();
    let here: Vec<std::net::IpAddr> = vec!["127.0.0.1".parse().unwrap()];

    // A stranger's announce: ignored.
    let stranger = lan::Heard {
        fingerprint: "0".repeat(64),
        port,
        addresses: here.clone(),
    };
    assert!(!lan::heard(&pc, &stranger));
    let doc = pc.known_node(&id).unwrap().unwrap();
    assert_eq!(doc[nodes::ADDRESSES], json!([stale]), "{doc}");

    // The NAS's announce, as a browse resolves it: its TXT carries its
    // key, which the PC pinned.
    let own = lan::Announce::of(&nas.vault, port).unwrap();
    assert_eq!(own.fingerprint, nas.tls.fingerprint());
    let token = nas.token();
    assert!(
        own.txt().iter().all(|(_, v)| *v != token),
        "no secret in TXT"
    );
    let announce = lan::Heard {
        fingerprint: own.fingerprint.clone(),
        port,
        addresses: here,
    };
    assert!(lan::heard(&pc, &announce));
    let doc = pc.known_node(&id).unwrap().unwrap();
    assert_eq!(doc[nodes::ADDRESSES], json!([stale, now]), "{doc}");
    // Heard again: nothing changes, nothing is written.
    assert!(!lan::heard(&pc, &announce));

    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    assert_eq!(ping["address"], now, "{ping}");
}
