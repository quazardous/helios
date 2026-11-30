//! Object transfer between two nodes (`helios_node_core::objects`): a PC
//! vault sends photos to a NAS vault's object socket, reached over "ssh"
//! (a stand-in for the system ssh that forwards the Unix socket the same
//! way, `-L here:there`, so no sshd is needed; it needs `python3`).
//!
//! Each test makes its own pair of nodes in this process: the NAS's
//! vault, its object server and its backup support (a folder standing for
//! a plugged-in disk), and the PC's vault knowing the NAS as a paired
//! node.
#![cfg(unix)]
// Setting HELIOS_SSH, once, for the tunnels this process opens.
#![allow(
    unsafe_code,
    reason = "sets HELIOS_SSH once, for the tunnels this process opens"
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use helios_inspect::reach::{Reach, Tunnel};
use helios_node_core::{nodes, objects};
use helios_storage::{Identity, Role, Volume, VolumeId, VolumeKind, detect, strategy};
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
# Bound and listening aside, then put in place: a client that sees the
# socket file is never refused.
aside = here + '.aside'
try:
    os.unlink(aside)
except FileNotFoundError:
    pass
server.bind(aside)
server.listen(16)
os.rename(aside, here)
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
const SMALL: &str = "uuid:nas-small";

/// The stand-in ssh, written once for the process.
fn fake_ssh() {
    use std::os::unix::fs::PermissionsExt;
    static SSH: OnceLock<PathBuf> = OnceLock::new();
    SSH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hl-objssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any tunnel of this process starts ssh.
        unsafe { std::env::set_var(helios_inspect::reach::SSH_ENV, &ssh) };
        ssh
    });
}

fn disk(id: &str, mount: &Path, free: u64) -> Volume {
    std::fs::create_dir_all(mount).unwrap();
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: id.into(),
        kind: VolumeKind::External,
        capacity: Some(1 << 40),
        free: Some(free),
        mount: Some(mount.to_path_buf()),
        roles: [Role::Backup].into_iter().collect(),
        ..detect::weak(id, None)
    }
}

/// Two nodes: the NAS serving its objects, the PC knowing it.
struct Pair {
    dir: PathBuf,
    nas: Arc<Vault<MemoryStore>>,
    pc: Vault<MemoryStore>,
    remote: String,
    token: String,
    server: objects::Server,
    /// The test's own tunnel to the NAS's object socket, for raw frames.
    tunnel: Tunnel,
}

impl Pair {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        fake_ssh();
        // Short: Unix socket paths are limited to about 100 bytes.
        let dir = std::env::temp_dir().join(format!(
            "hl-obj-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let nas = Arc::new(Vault::new(MemoryStore::default()));
        let disks = vec![
            disk(SUPPORT, &dir.join("disk"), 1 << 30),
            disk(SMALL, &dir.join("small"), 70 << 20),
        ];
        // The NAS's vault knows its supports (and the roles set on them).
        for disk in &disks {
            helios_storage::registry::remember(&nas, disk, 1).unwrap();
        }
        let volumes: Arc<dyn helios_storage::Volumes> = Arc::new(disks);
        let command = dir.join("nas.sock");
        let server = objects::serve(
            nas.clone(),
            objects::Options {
                volumes,
                map_dirs: vec![
                    dir.join("disk")
                        .join(strategy::BACKUP_FOLDER)
                        .join("mapped"),
                ],
            },
            &objects::socket_of(&command),
        )
        .unwrap();
        let pairing = nodes::run(&nas, nodes::PAIRING, &json!({})).unwrap();
        let token = pairing["token"].as_str().unwrap().to_string();
        // The PC paired with the NAS (what `nodes.add` records).
        let pc = Vault::new(MemoryStore::default());
        let remote = format!("node-{}", dir.file_name().unwrap().to_string_lossy());
        let reach = format!("ssh://nas{}", command.display());
        pc.set_node_secret(&remote, &token).unwrap();
        pc.set_known_node(
            &remote,
            Some(&json!({
                "format": nodes::FORMAT, "name": "nas", "reach": reach,
                "vault_id": pairing["vault_id"], "state": "online", "supports": [],
            })),
        )
        .unwrap();
        let tunnel = Tunnel::open(
            &Reach::parse(&format!(
                "ssh://nas{}",
                objects::socket_of(&command).display()
            ))
            .unwrap(),
            &dir.join("t.sock"),
            Duration::from_secs(10),
        )
        .unwrap();
        Pair {
            dir,
            nas,
            pc,
            remote,
            token,
            server,
            tunnel,
        }
    }

    /// A file on the PC holding `bytes`, and its hash.
    fn photo(&self, name: &str, bytes: &[u8]) -> (PathBuf, ImageId) {
        let path = self.dir.join("pc").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        (
            path.clone(),
            ImageId(helios_core::ContentHash(*blake3::hash(bytes).as_bytes())),
        )
    }

    fn push(&self, support: &str, path: &str, file: &Path) -> Result<nodes::Copy, String> {
        nodes::push(&self.pc, &self.remote, support, Path::new(path), file)
    }

    /// The NAS's object service through the test's own ssh tunnel.
    fn link(&self) -> objects::UnixLink {
        objects::UnixLink(self.tunnel.here().to_path_buf())
    }

    /// The NAS's object socket, reached directly (a local transport).
    fn local(&self) -> objects::UnixLink {
        objects::UnixLink(self.server.path().to_path_buf())
    }

    fn mount(&self) -> PathBuf {
        self.dir.join("disk")
    }

    fn part(&self, id: &ImageId) -> PathBuf {
        self.mount()
            .join(strategy::BACKUP_FOLDER)
            .join(objects::PART_FOLDER)
            .join(format!("node-{}", id.hex()))
    }

    /// A put on the test's own tunnel, with `token`.
    fn raw_put(
        &self,
        token: &str,
        hash: ImageId,
        path: &str,
        file: &Path,
    ) -> Result<Value, objects::Refused> {
        objects::put(
            &self.link(),
            &objects::Put {
                token,
                hash,
                support: SUPPORT,
                path,
                offset: 0,
            },
            file,
        )
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[test]
fn a_put_is_verified_recorded_never_overwrites_and_a_get_reads_it_back() {
    let pair = Pair::new();
    let content = bytes(300_000, 1);
    let (file, id) = pair.photo("a.cr3", &content);
    // A file of other content holds the name already: the copy takes `-1`.
    let taken = pair.mount().join("Helios Backup/2026/11/a.cr3");
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"another photo").unwrap();

    let copy = pair
        .push(SUPPORT, "Helios Backup/2026/11/a.cr3", &file)
        .unwrap();
    assert!(!copy.already);
    assert_eq!(copy.sent, content.len() as u64);
    assert_eq!(copy.support, SUPPORT);
    assert_eq!(copy.path, PathBuf::from("Helios Backup/2026/11/a-1.cr3"));
    assert_eq!(
        std::fs::read(&taken).unwrap(),
        b"another photo",
        "never overwritten"
    );
    let placed = pair.mount().join(&copy.path);
    assert_eq!(std::fs::read(&placed).unwrap(), content);
    assert!(!pair.part(&id).exists(), "the part was placed");

    // Recorded in the NAS's vault: a present location and a verified copy.
    let locations = pair.nas.locations(&id).unwrap();
    assert_eq!(locations.len(), 1);
    assert!(locations[0].present());
    assert_eq!(locations[0].volume, Some(VolumeId(SUPPORT.into())));
    let verified = strategy::verified(&*pair.nas).unwrap();
    assert!(
        verified[&id].contains_key(&strategy::copy_key(
            &VolumeId(SUPPORT.into()),
            Path::new("Helios Backup/2026/11/a-1.cr3")
        )),
        "{verified:?}"
    );

    // Sent again: the NAS has it already, nothing is written.
    let again = pair
        .push(SUPPORT, "Helios Backup/2026/11/a.cr3", &file)
        .unwrap();
    assert!(again.already);
    assert_eq!(again.sent, 0);
    assert_eq!(again.path, copy.path);
    let have = objects::have(&pair.local(), &pair.token, &[id], None).unwrap();
    assert_eq!(have["held"], json!([id.hex()]));

    // Read back from the NAS, resuming a part that holds the start.
    let back = pair.dir.join("back.part");
    std::fs::write(&back, &content[..1000]).unwrap();
    let size = nodes::fetch(&pair.pc, &pair.remote, &id, &back).unwrap();
    assert_eq!(size, content.len() as u64);
    assert_eq!(std::fs::read(&back).unwrap(), content);
    // A hash the NAS knows no file of is not served.
    let (_, unknown) = pair.photo("u.cr3", b"never sent");
    let err = objects::get(&pair.link(), &pair.token, &unknown, 0, &mut Vec::new()).unwrap_err();
    assert_eq!(err.code, "unknown", "{err}");
}

#[test]
fn a_put_cut_midway_resumes_from_its_offset() {
    let pair = Pair::new();
    let content = bytes(2_000_000, 7);
    let (file, id) = pair.photo("b.nef", &content);
    // Send the header and half of the bytes, then cut the link.
    let half = content.len() / 2;
    {
        let mut stream = UnixStream::connect(pair.tunnel.here()).unwrap();
        let header = json!({
            "op": objects::PUT, "token": pair.token, "hash": id.hex(),
            "size": content.len(), "offset": 0, "support": SUPPORT,
            "path": "Helios Backup/b.nef",
        });
        stream.write_all(format!("{header}\n").as_bytes()).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("\"ready\":true"), "{line}");
        stream.write_all(&content[..half]).unwrap();
    }
    // The NAS keeps what came, and says so.
    let deadline = Instant::now() + Duration::from_secs(10);
    let partial = loop {
        let have = objects::have(&pair.link(), &pair.token, &[id], Some(SUPPORT)).unwrap();
        let partial = have["partial"][id.hex()].as_u64().unwrap_or(0);
        if partial == half as u64 || Instant::now() > deadline {
            break partial;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(partial, half as u64, "the part holds the half sent");
    assert!(
        pair.nas.locations(&id).unwrap().is_empty(),
        "not a copy yet"
    );

    let copy = pair.push(SUPPORT, "Helios Backup/b.nef", &file).unwrap();
    assert_eq!(
        copy.sent,
        (content.len() - half) as u64,
        "only the rest was sent"
    );
    assert_eq!(
        std::fs::read(pair.mount().join(&copy.path)).unwrap(),
        content
    );
    assert!(!pair.part(&id).exists());
}

#[test]
fn bytes_that_do_not_match_their_hash_are_refused_and_the_part_removed() {
    let pair = Pair::new();
    let (file, _) = pair.photo("c.jpg", &bytes(50_000, 3));
    let (_, other) = pair.photo("d.jpg", &bytes(50_000, 4));
    let err = pair
        .raw_put(&pair.token, other, "Helios Backup/c.jpg", &file)
        .unwrap_err();
    assert_eq!(err.code, "mismatch", "{err}");
    assert!(!pair.part(&other).exists(), "the part was removed");
    assert!(!pair.mount().join("Helios Backup/c.jpg").exists());
    assert!(pair.nas.locations(&other).unwrap().is_empty());
}

#[test]
fn puts_are_refused_unpaired_outside_the_backup_folder_in_a_map_dir_and_over_quota() {
    let pair = Pair::new();
    let content = bytes(80_000, 9);
    let (file, id) = pair.photo("e.arw", &content);
    let refused = |token: &str, path: &str| pair.raw_put(token, id, path, &file).unwrap_err().code;

    assert_eq!(refused("not-the-token", "Helios Backup/e.arw"), "unpaired");
    for outside in [
        "photos/e.arw",
        "Helios Backup",
        "Helios Backup/../e.arw",
        "/etc/e.arw",
        "Helios Backup/.helios-part/e.arw",
    ] {
        assert_eq!(refused(&pair.token, outside), "path", "{outside}");
    }
    assert_eq!(
        refused(&pair.token, "Helios Backup/mapped/e.arw"),
        "map-dir"
    );
    // Not one of the NAS's supports.
    let err = objects::put(
        &pair.link(),
        &objects::Put {
            token: &pair.token,
            hash: id,
            support: "uuid:elsewhere",
            path: "Helios Backup/e.arw",
            offset: 0,
        },
        &file,
    )
    .unwrap_err();
    assert_eq!(err.code, "support", "{err}");
    // A support whose room, the reserve kept, is less than the object.
    let big = pair.dir.join("pc/big.bin");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(8 << 20).unwrap();
    drop(f);
    let err = pair.push(SMALL, "Helios Backup/big.bin", &big).unwrap_err();
    assert!(err.contains("(quota)"), "{err}");
    // An unpaired node gets no bytes either.
    let err = objects::get(&pair.link(), "not-the-token", &id, 0, &mut Vec::new()).unwrap_err();
    assert_eq!(err.code, "unpaired");
    assert!(pair.nas.locations(&id).unwrap().is_empty());
    assert!(std::fs::read_dir(pair.mount()).unwrap().all(|e| {
        let name = e.unwrap().file_name();
        name != "photos" && name != "e.arw"
    }));
}

// Catalogue snapshots as backup items (`helios_node_core::catalogue`).

mod catalogue_snapshots {
    use super::*;
    use helios_library::backup::{Network, Support};
    use helios_node_core::catalogue;
    use helios_node_core::health::snapshots::{Catalogue, RESTORE, SnapshotsCheck};
    use helios_storage::{SupportClass, SupportTerms};
    use helios_vault::Store;
    use helios_vault_sqlite::SqliteStore;

    /// A node's catalogue on disk: a SQLite vault holding a library-wide
    /// collection and node-local settings and secrets, marked `who`.
    fn catalogue_of(path: &Path, who: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut store = SqliteStore::open(path).unwrap();
        for ns in ["library/collections", "library/settings", "nodes/secrets"] {
            store
                .set_document(ns, "k", Some(&json!({ "who": who })))
                .unwrap();
        }
    }

    fn who(path: &Path, ns: &str) -> Option<Value> {
        SqliteStore::open(path)
            .unwrap()
            .document(ns, "k")
            .unwrap()
            .map(|d| d["who"].clone())
    }

    /// The NAS's backup disk as the PC's placement sees it: a protected
    /// support on a reached node.
    /// No local disk: the strategy against the reached supports only.
    fn dest<'a>(strategy: &'a strategy::Strategy, net: &'a Network) -> catalogue::Destinations<'a> {
        catalogue::Destinations {
            volumes: &[],
            strategy,
            net,
        }
    }

    fn nas_support(pair: &Pair) -> Network {
        let mut volume = disk(SUPPORT, &pair.mount(), 1 << 30);
        volume.support = Some(SupportTerms {
            class: SupportClass::Protected,
            ..SupportTerms::default()
        });
        Network {
            supports: vec![Support {
                volume,
                class: SupportClass::Protected,
                preferred: false,
                room: None,
                node: Some(pair.remote.clone()),
                node_placement: helios_storage::NodePlacement::Normal,
            }],
            ..Network::default()
        }
    }

    #[test]
    fn a_headless_snapshot_is_pushed_to_a_peer_protected_support_verified_and_kept_by_count() {
        let pair = Pair::new();
        let file = pair.dir.join("pc").join("catalogue.sqlite");
        catalogue_of(&file, "pc");
        // Taken by the node alone: no desktop in this process.
        let taken = catalogue::take(&file, "daily", 3).unwrap();
        assert!(taken.is_file());
        let net = nas_support(&pair);
        let strategy = strategy::Strategy::default();
        let (sent, errors) =
            catalogue::place(&pair.pc, &taken, 1_000, dest(&strategy, &net), "pc", 3);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(sent.len(), 1, "the minimum, one protected copy: {sent:?}");
        assert_eq!(sent[0].node.as_deref(), Some(pair.remote.as_str()));
        let library = helios_node_core::shared::library_id(&pair.pc).unwrap();
        let landed = pair
            .mount()
            .join(catalogue::remote_rel(&library, "pc", 1_000));
        assert!(landed.is_file(), "{}", landed.display());
        helios_vault_sqlite::snapshot::verify(&landed).unwrap();
        // No photo: the NAS records no copy of it.
        assert!(pair.nas.all_locations().unwrap().is_empty());

        // Each support keeps the newest of a node.
        for t in 2..=8 {
            let (_, errors) =
                catalogue::place(&pair.pc, &taken, t * 1_000, dest(&strategy, &net), "pc", 3);
            assert!(errors.is_empty(), "{errors:?}");
        }
        let kept = catalogue::list_in(landed.parent().unwrap());
        assert_eq!(kept.len(), catalogue::KEPT);
        assert_eq!(
            kept.last().unwrap(),
            &pair
                .mount()
                .join(catalogue::remote_rel(&library, "pc", 8_000))
        );
    }

    #[test]
    fn a_snapshot_that_is_no_catalogue_is_refused_on_receipt() {
        let pair = Pair::new();
        let (file, _) = pair.photo("bad.helios", b"not a database at all");
        let err = pair
            .push(
                SUPPORT,
                "Helios Backup/.catalogue/lib/pc/20261130T000000Z.helios",
                &file,
            )
            .unwrap_err();
        assert!(err.contains("not"), "{err}");
        assert!(
            catalogue::list_in(&pair.mount().join("Helios Backup/.catalogue/lib/pc")).is_empty()
        );
    }

    #[test]
    fn a_peer_snapshot_restores_the_library_on_a_fresh_node_not_the_peer_own_data() {
        let dir = std::env::temp_dir().join(format!("hl-catrestore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let peer = dir.join("nas").join("catalogue.sqlite");
        catalogue_of(&peer, "nas");
        let snapshot = catalogue::take(&peer, "daily", 5).unwrap();
        let fresh = dir.join("new-pc").join("catalogue.sqlite");
        catalogue_of(&fresh, "new-pc");
        SqliteStore::open(&fresh)
            .unwrap()
            .set_document("library/collections", "k", None)
            .unwrap();

        catalogue::request_restore(&fresh, &snapshot).unwrap();
        let merged = catalogue::apply_pending(&fresh, 7).unwrap().unwrap();
        assert!(merged.aside.is_file());
        assert!(merged.restored.iter().any(|n| n == "library/collections"));
        assert!(merged.kept.iter().any(|n| n == "nodes/secrets"));
        assert_eq!(who(&fresh, "library/collections"), Some(json!("nas")));
        assert_eq!(who(&fresh, "library/settings"), Some(json!("new-pc")));
        assert_eq!(who(&fresh, "nodes/secrets"), Some(json!("new-pc")));
        // Asked once: the next opening restores nothing more.
        assert!(catalogue::apply_pending(&fresh, 8).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_catalogue_gets_a_restore_fix_from_the_health_check() {
        use helios_health::Owned;
        let dir = std::env::temp_dir().join(format!("hl-catdamage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("catalogue.sqlite");
        catalogue_of(&file, "pc");
        let snapshot = catalogue::take(&file, "daily", 5).unwrap();
        assert_eq!(catalogue::damaged(&file), None);
        std::fs::write(&file, b"garbage where the catalogue was").unwrap();
        let state = Catalogue {
            vault: Some(file.clone()),
            snapshots: Some(catalogue::health(&file, "lib", &[], 10)),
        };
        let found = SnapshotsCheck.findings(&state).remove(0);
        assert_eq!(found.level, helios_health::Level::Problem);
        let fix = found.fix.unwrap();
        assert_eq!(fix.command, RESTORE);
        assert_eq!(fix.args["snapshot"], json!(snapshot));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
