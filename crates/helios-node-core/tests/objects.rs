//! Object transfer between two nodes (`helios_node_core::objects`): a PC
//! vault sends photos to a NAS vault's object socket, reached over "ssh"
//! (a stand-in for the system ssh that forwards the Unix socket the same
//! way, `-L here:there`, so no sshd is needed; it needs `python3`).
//!
//! Each test makes its own pair of nodes in this process: the NAS's
//! vault, its object server and its storage place (a folder standing for
//! a plugged-in disk, or a storage folder), and the PC's vault knowing
//! the NAS as a paired node. A copy lands in the storage place at the
//! photo's folders at the source, never over a file.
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
/// A disk of the NAS with no storage role: never written.
const PLAIN: &str = "uuid:nas-plain";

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
        roles: [Role::Storage].into_iter().collect(),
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
        Self::keeping(helios_node_core::catalogue::KEPT_PER_SUPPORT)
    }

    /// The pair, the NAS keeping `kept` catalogue snapshots per node on
    /// each support (`catalogue.snapshotsKeptPerSupport`).
    fn keeping(kept: usize) -> Self {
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
            Volume {
                roles: std::collections::BTreeSet::new(),
                ..disk(PLAIN, &dir.join("plain"), 1 << 30)
            },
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
                thumbs: None,
                volumes,
                map_dirs: vec![dir.join("disk").join("mapped")],
                catalogue_kept: kept,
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
fn a_put_lands_at_the_mirrored_path_verified_recorded_never_overwrites_and_reads_back() {
    let pair = Pair::new();
    let content = bytes(300_000, 1);
    let (file, id) = pair.photo("a.cr3", &content);
    // A file of other content holds the name already, at the mirrored
    // path: the copy takes ` (2)`.
    let taken = pair.mount().join("2026/11/a.cr3");
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"another photo").unwrap();

    let copy = pair.push(SUPPORT, "2026/11/a.cr3", &file).unwrap();
    assert!(!copy.already);
    assert_eq!(copy.sent, content.len() as u64);
    assert_eq!(copy.support, SUPPORT);
    assert_eq!(copy.path, PathBuf::from("2026/11/a (2).cr3"));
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
            Path::new("2026/11/a (2).cr3")
        )),
        "{verified:?}"
    );

    // Sent again: the NAS has it already, nothing is written.
    let again = pair.push(SUPPORT, "2026/11/a.cr3", &file).unwrap();
    assert!(again.already);
    assert_eq!(again.sent, 0);
    assert_eq!(again.path, copy.path);
    assert!(!pair.mount().join("2026/11/a (3).cr3").exists());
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
            "path": "b.nef",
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

    let copy = pair.push(SUPPORT, "b.nef", &file).unwrap();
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
        .raw_put(&pair.token, other, "c.jpg", &file)
        .unwrap_err();
    assert_eq!(err.code, "mismatch", "{err}");
    assert!(!pair.part(&other).exists(), "the part was removed");
    assert!(!pair.mount().join("c.jpg").exists());
    assert!(pair.nas.locations(&other).unwrap().is_empty());
}

#[test]
fn puts_are_refused_unpaired_outside_the_storage_place_in_a_read_only_folder_and_over_quota() {
    let pair = Pair::new();
    let content = bytes(80_000, 9);
    let (file, id) = pair.photo("e.arw", &content);
    let refused = |token: &str, path: &str| pair.raw_put(token, id, path, &file).unwrap_err().code;

    assert_eq!(refused("not-the-token", "e.arw"), "unpaired");
    for outside in [
        "",
        "../e.arw",
        "photos/../../e.arw",
        "/etc/e.arw",
        ".helios-part/e.arw",
        "2026/.helios-part/e.arw",
    ] {
        assert_eq!(refused(&pair.token, outside), "path", "{outside}");
    }
    assert_eq!(refused(&pair.token, "mapped/e.arw"), "map-dir");
    // A disk without the storage role is never written.
    let err = objects::put(
        &pair.link(),
        &objects::Put {
            token: &pair.token,
            hash: id,
            support: PLAIN,
            path: "e.arw",
            offset: 0,
        },
        &file,
    )
    .unwrap_err();
    assert_eq!(err.code, "read-only", "{err}");
    assert!(
        std::fs::read_dir(pair.dir.join("plain"))
            .unwrap()
            .next()
            .is_none()
    );
    // Not one of the NAS's supports.
    let err = objects::put(
        &pair.link(),
        &objects::Put {
            token: &pair.token,
            hash: id,
            support: "uuid:elsewhere",
            path: "e.arw",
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
    let err = pair.push(SMALL, "big.bin", &big).unwrap_err();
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

/// A sender from before storage places names `Helios Backup/<path>`:
/// taken as written, the copy still verified and recorded.
#[test]
fn an_old_senders_backup_folder_path_is_taken_as_written() {
    let pair = Pair::new();
    let (file, id) = pair.photo("old.jpg", &bytes(20_000, 5));
    let copy = pair.push(SUPPORT, "Helios Backup/old.jpg", &file).unwrap();
    assert_eq!(copy.path, PathBuf::from("Helios Backup/old.jpg"));
    assert!(pair.mount().join("Helios Backup/old.jpg").is_file());
    assert_eq!(pair.nas.locations(&id).unwrap().len(), 1);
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

    /// The PC joined to the NAS's library, as a paired node of it.
    fn same_library(pair: &Pair) -> String {
        let library = helios_node_core::shared::library_id(&*pair.nas).unwrap();
        helios_node_core::shared::join(&pair.pc, &library).unwrap();
        assert_eq!(
            helios_node_core::shared::library_id(&pair.pc).unwrap(),
            library
        );
        library
    }

    /// A snapshot of the NAS's catalogue (marked `nas`) on its support, at
    /// its place: what the NAS holds for the library.
    fn nas_snapshot(pair: &Pair, library: &str, taken: u64) -> PathBuf {
        let file = pair.dir.join("nas-cat").join("catalogue.sqlite");
        if !file.exists() {
            catalogue_of(&file, "nas");
        }
        let snapshot = catalogue::take(&file, "daily", 5).unwrap();
        let rel = catalogue::remote_rel(library, "nas", taken);
        let at = pair.mount().join(&rel);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::copy(&snapshot, &at).unwrap();
        rel
    }

    #[test]
    fn a_peer_snapshot_is_listed_fetched_verified_and_restored_library_wide_keeping_local_data() {
        let pair = Pair::new();
        let library = same_library(&pair);
        let rel = nas_snapshot(&pair, &library, 5_000);

        let (listed, errors) = catalogue::peers(&pair.pc);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].peer.as_deref(), Some(pair.remote.as_str()));
        assert_eq!(listed[0].support.as_deref(), Some(SUPPORT));
        assert_eq!(listed[0].file, rel);
        assert_eq!(listed[0].taken, 5_000);

        // Fetched over the link, checked on receipt.
        let into = pair.dir.join("pc").join("from-peers");
        let fetched = catalogue::fetch(&pair.pc, &pair.remote, SUPPORT, &rel, &into).unwrap();
        helios_vault_sqlite::snapshot::verify(&fetched).unwrap();
        assert!(catalogue::list_in(&into).is_empty() || fetched.is_file());
        assert!(
            !into
                .join(format!(
                    "{}.partial",
                    fetched.file_stem().unwrap().to_string_lossy()
                ))
                .exists()
        );

        // Restored library-wide: the NAS's collections, the PC's own
        // settings and secrets.
        let file = pair.dir.join("pc").join("catalogue.sqlite");
        catalogue_of(&file, "pc");
        catalogue::request_restore(&file, &fetched).unwrap();
        let merged = catalogue::apply_pending(&file, 9).unwrap().unwrap();
        assert!(merged.restored.iter().any(|n| n == "library/collections"));
        assert_eq!(who(&file, "library/collections"), Some(json!("nas")));
        assert_eq!(who(&file, "library/settings"), Some(json!("pc")));
        assert_eq!(who(&file, "nodes/secrets"), Some(json!("pc")));
    }

    #[test]
    fn a_snapshot_is_served_only_to_a_paired_node_of_the_same_library_and_only_from_its_place() {
        let pair = Pair::new();
        let library = same_library(&pair);
        let rel = nas_snapshot(&pair, &library, 5_000);
        let path = rel.to_string_lossy().into_owned();
        let get = |token: &str, library: &str, path: &str| {
            let mut sink = Vec::new();
            objects::get_catalogue(&pair.link(), token, library, SUPPORT, path, &mut sink)
                .map(|_| sink.len())
        };

        // The paired node of the same library gets it.
        assert!(get(&pair.token, &library, &path).unwrap() > 0);
        // An unpaired node: refused, nothing sent, nothing listed.
        let unpaired = get("not-the-token", &library, &path).unwrap_err();
        assert_eq!(unpaired.code, "unpaired", "{unpaired}");
        let listed = objects::catalogue(&pair.link(), "not-the-token", &library).unwrap_err();
        assert_eq!(listed.code, "unpaired", "{listed}");
        // A paired node of another library: refused.
        let other = get(&pair.token, "another-library", &path).unwrap_err();
        assert_eq!(other.code, "library", "{other}");
        let listed = objects::catalogue(&pair.link(), &pair.token, "another-library").unwrap_err();
        assert_eq!(listed.code, "library", "{listed}");
        // Only a snapshot's place: no photo, no climbing out.
        std::fs::create_dir_all(pair.mount().join("Helios Backup/2026")).unwrap();
        std::fs::write(pair.mount().join("Helios Backup/2026/a.nef"), b"raw").unwrap();
        for outside in [
            "Helios Backup/2026/a.nef".to_string(),
            format!("Helios Backup/.catalogue/{library}/nas/../../../2026/a.nef"),
            format!("Helios Backup/.catalogue/{library}/nas/notastamp.helios"),
            format!("/Helios Backup/.catalogue/{library}/nas/19700101T012320Z.helios"),
        ] {
            let refused = get(&pair.token, &library, &outside).unwrap_err();
            assert_eq!(refused.code, "path", "{outside}: {refused}");
        }
        // A fresh node that never paired cannot fetch through the command
        // side either.
        let stranger = Vault::new(MemoryStore::default());
        helios_node_core::shared::join(&stranger, &library).unwrap();
        let err = catalogue::fetch(
            &stranger,
            &pair.remote,
            SUPPORT,
            &rel,
            &pair.dir.join("stranger"),
        )
        .unwrap_err();
        assert!(err.contains("no known node"), "{err}");
    }

    #[test]
    fn each_support_keeps_the_snapshots_per_support_setting() {
        let pair = Pair::keeping(2);
        let file = pair.dir.join("pc").join("catalogue.sqlite");
        catalogue_of(&file, "pc");
        let taken = catalogue::take(&file, "daily", 3).unwrap();
        let net = nas_support(&pair);
        let strategy = strategy::Strategy::default();
        for t in 1..=4 {
            let (_, errors) =
                catalogue::place(&pair.pc, &taken, t * 1_000, dest(&strategy, &net), "pc", 9);
            assert!(errors.is_empty(), "{errors:?}");
        }
        let library = helios_node_core::shared::library_id(&pair.pc).unwrap();
        let dir = pair.mount().join(catalogue::folder_rel(&library, "pc"));
        let kept = catalogue::list_in(&dir);
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!(
            kept.last().unwrap(),
            &pair
                .mount()
                .join(catalogue::remote_rel(&library, "pc", 4_000))
        );
    }

    #[test]
    fn the_snapshot_service_takes_on_schedule_and_answers_its_commands() {
        let dir = std::env::temp_dir().join(format!("hl-catsched-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("catalogue.sqlite");
        catalogue_of(&file, "pc");
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let volumes: Arc<dyn helios_storage::Volumes> = Arc::new(Vec::<Volume>::new());
        let service = catalogue::Snapshots::new(
            vault,
            &file,
            volumes,
            catalogue::Terms {
                every: Some(Duration::from_secs(1)),
                kept: 2,
                kept_per_support: 2,
            },
        );
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread = service.schedule(stop.clone()).unwrap();
        let beside = helios_vault_sqlite::snapshot::dir(&file);
        let end = Instant::now() + Duration::from_secs(20);
        while helios_vault_sqlite::snapshot::list_in(&beside).is_empty() {
            assert!(Instant::now() < end, "no scheduled snapshot in 20 s");
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();
        assert!(!service.busy());

        let listed = service.run(catalogue::LIST_COMMAND, &json!({})).unwrap();
        let first = listed["snapshots"][0]["file"].as_str().unwrap().to_string();
        let taken = service
            .run(catalogue::SNAPSHOT_COMMAND, &json!({}))
            .unwrap();
        assert!(taken["path"].as_str().is_some(), "{taken}");
        let asked = service
            .run(catalogue::RESTORE_COMMAND, &json!({ "snapshot": first }))
            .unwrap();
        assert_eq!(asked["requested"], true, "{asked}");
        assert!(service.run(catalogue::RESTORE_COMMAND, &json!({})).is_err());
        assert!(catalogue::specs().iter().all(|s| catalogue::handles(&s.id)));
        assert!(helios_vault_sqlite::snapshot::list_in(&beside).len() <= 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
