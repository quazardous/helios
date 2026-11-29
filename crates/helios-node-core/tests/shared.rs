//! The library shared between two paired nodes
//! (`helios_node_core::shared`): a PC vault and a NAS vault exchange their
//! library documents over the NAS's object socket, reached over "ssh" (a
//! stand-in for the system ssh that forwards the Unix socket the same
//! way, `-L here:there`, so no sshd is needed; it needs `python3`).
#![cfg(unix)]
// Setting HELIOS_SSH, once, for the tunnels this process opens.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use helios_node_core::{nodes, objects, shared};
use helios_storage::{Identity, Role, Volume, VolumeId, VolumeKind, detect, registry, strategy};
use helios_vault::{ImageId, Location, MemoryStore, Presence, Vault};
use serde_json::json;

/// Stands in for `ssh`: forwards the `-L` socket to the remote path, as
/// `ssh -N -L here:there` does.
const FAKE_SSH: &str = r#"#!/usr/bin/env python3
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
"#;

const SUPPORT: &str = "uuid:nas-photos";

/// The stand-in ssh, written once for the process.
fn fake_ssh() {
    static SSH: OnceLock<PathBuf> = OnceLock::new();
    SSH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hl-libssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any tunnel of this process starts ssh.
        unsafe { std::env::set_var(helios_inspect::reach::SSH_ENV, &ssh) };
        ssh
    });
}

fn disk(id: &str, mount: &Path) -> Volume {
    std::fs::create_dir_all(mount).unwrap();
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: id.into(),
        kind: VolumeKind::External,
        capacity: Some(1 << 40),
        free: Some(1 << 30),
        mount: Some(mount.to_path_buf()),
        roles: [Role::Backup].into_iter().collect(),
        ..detect::weak(id, None)
    }
}

/// A PC and a NAS, the PC knowing the NAS as a paired node.
struct Pair {
    dir: PathBuf,
    nas: Arc<Vault<MemoryStore>>,
    pc: Vault<MemoryStore>,
    remote: String,
    command: PathBuf,
    disks: Vec<Volume>,
    server: Option<objects::Server>,
}

impl Pair {
    /// The pair, the NAS joined to the PC's library when `join`.
    fn new(join: bool) -> Self {
        fake_ssh();
        static N: AtomicU32 = AtomicU32::new(0);
        // Short: Unix socket paths are limited to about 100 bytes.
        let dir = std::env::temp_dir().join(format!(
            "hl-lib-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let nas = Arc::new(Vault::new(MemoryStore::default()));
        let disks = vec![disk(SUPPORT, &dir.join("disk"))];
        for disk in &disks {
            registry::remember(&nas, disk, 1).unwrap();
        }
        let pc = Vault::new(MemoryStore::default());
        let pc_pairing = nodes::run(&pc, nodes::PAIRING, &json!({})).unwrap();
        if join {
            let joined = nodes::run(
                &nas,
                nodes::JOIN,
                &json!({ "library_id": pc_pairing["library_id"] }),
            )
            .unwrap();
            assert_eq!(joined["joined"], true);
        }
        let pairing = nodes::run(&nas, nodes::PAIRING, &json!({})).unwrap();
        // One per pair: the links are kept by node id, process-wide.
        let remote = format!("node-{}", dir.file_name().unwrap().to_string_lossy());
        let command = dir.join("nas.sock");
        pc.set_node_secret(&remote, pairing["token"].as_str().unwrap())
            .unwrap();
        pc.set_known_node(
            &remote,
            Some(&json!({
                "format": nodes::FORMAT, "name": "nas",
                "reach": format!("ssh://nas{}", command.display()),
                "vault_id": pairing["vault_id"], "state": "online", "supports": [],
            })),
        )
        .unwrap();
        let mut pair = Pair {
            dir,
            nas,
            pc,
            remote,
            command,
            disks,
            server: None,
        };
        pair.start();
        pair
    }

    /// Serves the NAS's objects (again).
    fn start(&mut self) {
        let volumes: Arc<dyn helios_storage::Volumes> = Arc::new(self.disks.clone());
        self.server = Some(
            objects::serve(
                self.nas.clone(),
                objects::Options {
                    volumes,
                    map_dirs: Vec::new(),
                },
                &objects::socket_of(&self.command),
            )
            .unwrap(),
        );
    }

    /// Stops the NAS.
    fn stop(&mut self) {
        self.server = None;
    }

    fn thumbs(&self) -> PathBuf {
        self.dir.join("pc-thumbs")
    }

    fn sync(&self) -> Result<shared::Synced, String> {
        shared::sync(&self.pc, &self.remote, Some(&self.thumbs()))
    }

    /// The NAS imports, in place, a folder of its support holding `files`,
    /// each linked to the support (as its volume scan does), with a
    /// thumbnail published for each: their ids.
    fn nas_imports(&self, files: &[(&str, &[u8])]) -> Vec<ImageId> {
        let mount = self.dir.join("disk");
        let folder = mount.join("Photos/2026");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes) in files {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
        self.nas.import(&folder, 10).unwrap();
        let mut ids = Vec::new();
        for (name, bytes) in files {
            let path = folder.join(name);
            let (id, mut location) = self.nas.at_path(&path).unwrap().unwrap();
            location.volume = Some(VolumeId(SUPPORT.into()));
            location.rel_path = Some(PathBuf::from("Photos/2026").join(name));
            self.nas
                .update_locations(&[(id, path.clone(), location)])
                .unwrap();
            let thumb = self.dir.join("nas-thumbs").join(format!("{name}.jpg"));
            std::fs::create_dir_all(thumb.parent().unwrap()).unwrap();
            let mut jpeg = b"\xFF\xD8 thumbnail of ".to_vec();
            jpeg.extend_from_slice(bytes);
            std::fs::write(&thumb, jpeg).unwrap();
            shared::publish_thumbnail(&*self.nas, &id, &thumb).unwrap();
            ids.push(id);
        }
        ids
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.server = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_pc_sees_the_nas_photos_their_original_on_the_nas_and_their_thumbnails_offline_too() {
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"photo a"), ("b.cr3", b"photo b")]);

    let synced = pair.sync().unwrap();
    assert!(synced.received >= 3, "{synced:?}");
    assert_eq!(synced.thumbs, 2);

    let library: Vec<ImageId> = pair.pc.images().unwrap().iter().map(|i| i.id).collect();
    for id in &ids {
        assert!(library.contains(id), "in the PC's Library");
        let locations = pair.pc.locations(id).unwrap();
        assert_eq!(locations.len(), 1);
        let original = &locations[0];
        assert!(
            shared::is_remote(&original.path),
            "{}",
            original.path.display()
        );
        assert_eq!(original.presence, Presence::Offline);
        assert_eq!(
            original.volume,
            Some(VolumeId(SUPPORT.into())),
            "offline on the NAS's support"
        );
        assert_eq!(Presence::of(&locations), Presence::Offline);
        let thumb = shared::thumbnail(&pair.pc, id)
            .unwrap()
            .expect("a thumbnail");
        assert!(thumb.starts_with(pair.thumbs()));
    }
    // The NAS's support is known on the PC, with its terms and not its mount.
    let support = registry::known(&pair.pc)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == SUPPORT)
        .expect("the NAS's support");
    assert!(support.roles.contains(&Role::Backup));
    assert_eq!(support.mount, None);

    // A second sync has nothing new.
    let again = pair.sync().unwrap();
    assert_eq!((again.received, again.thumbs), (0, 0), "{again:?}");

    // The NAS stops: the PC still lists them, offline, thumbnails cached.
    pair.stop();
    assert!(pair.sync().is_err(), "the NAS is gone");
    for id in &ids {
        assert!(pair.pc.images().unwrap().iter().any(|i| i.id == *id));
        assert_eq!(
            Presence::of(&pair.pc.locations(id).unwrap()),
            Presence::Offline
        );
        let thumb = shared::thumbnail(&pair.pc, id).unwrap().expect("cached");
        assert!(std::fs::read(thumb).unwrap().ends_with(b"photo a") || id != &ids[0]);
    }
    // Back again: the link reopens and the exchange resumes.
    pair.start();
    assert!(pair.sync().is_ok());
}

#[test]
fn a_support_edited_on_the_pc_reaches_the_nas_and_a_copy_verified_on_the_nas_reaches_the_pc() {
    let pair = Pair::new(true);
    pair.sync().unwrap();

    // The PC marks the NAS's support off site: last writer wins.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut support = registry::known(&pair.pc)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == SUPPORT)
        .unwrap();
    support.off_site = true;
    registry::save(&pair.pc, &support).unwrap();

    // The PC's photo, sent to the NAS's support: the NAS verifies it.
    let file = pair.dir.join("pc").join("c.cr3");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"photo c on the pc").unwrap();
    let id = pair.pc.import_file(&file, 20).unwrap();
    let copy = nodes::push(
        &pair.pc,
        &pair.remote,
        SUPPORT,
        Path::new("Helios Backup/2026/c.cr3"),
        &file,
    )
    .unwrap();

    let synced = pair.sync().unwrap();
    assert!(synced.sent >= 1 && synced.received >= 1, "{synced:?}");

    // On the NAS: the support's new terms, still its own plugged-in disk.
    let on_nas = registry::merged(&*pair.nas, &pair.disks)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == SUPPORT)
        .unwrap();
    assert!(on_nas.off_site, "the PC's edit reached the NAS");
    assert_eq!(on_nas.mount, Some(pair.dir.join("disk")));
    assert!(on_nas.roles.contains(&Role::Backup));

    // On the PC: the copy verified on the NAS, and it counts.
    let verified = strategy::verified(&pair.pc).unwrap();
    assert!(
        verified[&id].contains_key(&strategy::copy_key(&VolumeId(SUPPORT.into()), &copy.path)),
        "{verified:?}"
    );
    let remote: Vec<Location> = pair
        .pc
        .locations(&id)
        .unwrap()
        .into_iter()
        .filter(|l| shared::is_remote(&l.path))
        .collect();
    assert_eq!(remote.len(), 1);
    let volumes = registry::known(&pair.pc).unwrap();
    let status = strategy::status(
        &pair.pc.locations(&id).unwrap(),
        &volumes,
        verified.get(&id),
        Some(&strategy::Strategy::default()),
    );
    assert_eq!(
        status.have, 1,
        "the NAS's copy counts on the PC: {status:?}"
    );
    assert!(status.met());

    // Journaled on the NAS: who wrote the support, through which link.
    let journal = pair
        .nas
        .shared_documents(helios_vault::shared::JOURNAL)
        .unwrap();
    let pc_vault = nodes::run(&pair.pc, nodes::PAIRING, &json!({})).unwrap()["vault_id"].clone();
    assert!(
        journal
            .iter()
            .any(|(_, j)| j["kind"] == "support" && j["key"] == SUPPORT && j["writer"] == pc_vault)
    );
}

#[test]
fn another_library_is_refused_and_nothing_is_merged() {
    let pair = Pair::new(false);
    pair.nas_imports(&[("a.cr3", b"photo a")]);
    let err = pair.sync().unwrap_err();
    assert!(err.contains("another library"), "{err}");
    assert!(pair.pc.images().unwrap().is_empty());
    assert!(
        registry::known(&pair.pc)
            .unwrap()
            .iter()
            .all(|v| v.id.as_str() != SUPPORT)
    );
}

#[test]
fn a_node_that_has_exchanged_cannot_join_another_library() {
    let pair = Pair::new(true);
    pair.sync().unwrap();
    let err = nodes::run(
        &*pair.nas,
        nodes::JOIN,
        &json!({ "library_id": "elsewhere" }),
    )
    .unwrap_err();
    assert!(err.contains("already"), "{err}");
}
