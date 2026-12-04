//! The library shared between two paired nodes
//! (`helios_node_core::shared`): a PC vault and a NAS vault exchange their
//! library documents over the NAS's object socket, reached over "ssh" (a
//! stand-in for the system ssh that forwards the Unix socket the same
//! way, `-L here:there`, so no sshd is needed; it needs `python3`).
#![cfg(unix)]
// Setting HELIOS_SSH, once, for the tunnels this process opens.
#![allow(
    unsafe_code,
    reason = "sets HELIOS_SSH once, for the tunnels this process opens"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use std::time::{Duration, Instant};

use helios_core::Event as _;
use helios_node_core::node::{LocalNode, NodeJobs as _};
use helios_node_core::photo_access::cache::Caches;
use helios_node_core::{nodes, objects, shared};
use helios_storage::{Identity, Role, Volume, VolumeId, VolumeKind, detect, registry, strategy};
use helios_vault::{ImageId, Location, MemoryStore, Presence, Vault};
use image::ImageEncoder;
use serde_json::json;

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

const SUPPORT: &str = "uuid:nas-photos";

/// The stand-in ssh, written once for the process.
fn fake_ssh() {
    use std::os::unix::fs::PermissionsExt;
    static SSH: OnceLock<PathBuf> = OnceLock::new();
    SSH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hl-libssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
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
        roles: [Role::Storage].into_iter().collect(),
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
        static N: AtomicU32 = AtomicU32::new(0);
        fake_ssh();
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
                    // Its thumbnail cache, where it renders renditions.
                    thumbs: Some(self.nas_thumbs()),
                    volumes,
                    map_dirs: Vec::new(),
                    catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
                },
                &objects::socket_of(&self.command),
            )
            .unwrap(),
        );
    }

    /// Answers the NAS's control socket (`nodes.hello`): what a ping
    /// reaches, as the `helios-node` binary serves it.
    fn answer_hellos(&self) {
        let _ = std::fs::remove_file(&self.command);
        let listener = std::os::unix::net::UnixListener::bind(&self.command).unwrap();
        let nas = self.nas.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let nas = nas.clone();
                std::thread::spawn(move || helios_node_core::link::answer_control(&*nas, stream));
            }
        });
    }

    /// The desktop's node on the PC's vault, its facts on `bus`: the PC's
    /// vault moves into it (the pair keeps an empty one).
    fn desktop(&mut self, bus: Arc<helios_core::Bus>) -> LocalNode<MemoryStore> {
        let pc = std::mem::replace(&mut self.pc, Vault::new(MemoryStore::default()));
        LocalNode::own(pc, bus, Duration::from_hours(1))
    }

    /// Stops the NAS.
    fn stop(&mut self) {
        self.server = None;
    }

    /// The NAS's thumbnail cache folder.
    fn nas_thumbs(&self) -> PathBuf {
        self.dir.join("nas-cache")
    }

    /// The 1024 px thumbnails the NAS rendered.
    fn nas_large(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut todo = vec![self.nas_thumbs()];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    todo.push(path);
                } else if path.to_string_lossy().ends_with(".1024.jpg") {
                    out.push(path);
                }
            }
        }
        out
    }

    /// The PC's caches, by their owner.
    fn caches(&self) -> Arc<Caches> {
        Caches::at(&self.dir.join("pc-cache"))
    }

    fn thumbs(&self) -> PathBuf {
        self.caches().node_thumbs()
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
fn the_pc_sees_the_nas_photos_present_on_the_nas_while_it_is_up_offline_once_it_is_down() {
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
        assert_eq!(original.presence, Presence::Present, "the NAS is up");
        assert_eq!(
            original.volume,
            Some(VolumeId(SUPPORT.into())),
            "on the NAS's support"
        );
        assert_eq!(Presence::of(&locations), Presence::Present);
        let thumb = shared::thumbnail(&pair.pc, id)
            .unwrap()
            .expect("a thumbnail");
        assert!(thumb.starts_with(pair.thumbs()));
        assert_eq!(thumb, pair.thumbs().join(format!("{}.jpg", id.hex())));
    }
    // The NAS's support is known on the PC, with its terms and not its mount.
    let support = registry::known(&pair.pc)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == SUPPORT)
        .expect("the NAS's support");
    assert!(support.roles.contains(&Role::Storage));
    assert_eq!(support.mount, None);

    // A second sync has nothing new.
    let again = pair.sync().unwrap();
    assert_eq!((again.received, again.thumbs), (0, 0), "{again:?}");

    // The NAS stops: the PC still lists them, offline on the NAS's
    // support, thumbnails cached.
    pair.stop();
    assert!(pair.sync().is_err(), "the NAS is gone");
    let node = pair.pc.known_node(&pair.remote).unwrap().unwrap();
    assert_eq!(node["state"], "offline");
    for id in &ids {
        assert!(pair.pc.images().unwrap().iter().any(|i| i.id == *id));
        assert_eq!(
            Presence::of(&pair.pc.locations(id).unwrap()),
            Presence::Offline
        );
        let thumb = shared::thumbnail(&pair.pc, id).unwrap().expect("cached");
        assert!(std::fs::read(thumb).unwrap().ends_with(b"photo a") || id != &ids[0]);
    }
    // Back again: the link reopens, the exchange resumes, present again.
    pair.start();
    assert!(pair.sync().is_ok());
    for id in &ids {
        assert_eq!(
            Presence::of(&pair.pc.locations(id).unwrap()),
            Presence::Present
        );
    }
}

#[test]
fn presence_follows_the_link_state_of_the_known_node() {
    let pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"photo a")]);
    pair.sync().unwrap();
    let vault_id = pair.pc.known_node(&pair.remote).unwrap().unwrap()["vault_id"]
        .as_str()
        .unwrap()
        .to_string();
    let presence = || Presence::of(&pair.pc.locations(&ids[0]).unwrap());
    assert_eq!(presence(), Presence::Present);
    assert_eq!(shared::follow_link(&pair.pc, &vault_id, false).unwrap(), 1);
    assert_eq!(presence(), Presence::Offline);
    // Another node's going down leaves it as it is.
    assert_eq!(shared::follow_link(&pair.pc, "another", true).unwrap(), 0);
    assert_eq!(presence(), Presence::Offline);
    assert_eq!(shared::follow_link(&pair.pc, &vault_id, true).unwrap(), 1);
    assert_eq!(presence(), Presence::Present);
}

/// A photo held only on the NAS, selected in the desktop's Library, is
/// opened from the NAS: the photo-access layer, asked its original,
/// fetches it over the link (not refused as "no copy of image … is
/// present"); the NAS down, it says the node offline.
#[test]
fn the_desktop_opens_a_photo_held_only_on_the_nas_from_its_place_there() {
    use helios_node_core::photo_access::{Answer, Reason, Rendition};
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.jpg", b"photo a")]);
    pair.sync().unwrap();
    let pc = pc_of(&mut pair);
    let copies = pc.locations(&ids[0]).unwrap();
    assert!(
        copies.iter().all(|c| shared::is_remote(&c.path)),
        "no file of this machine holds it"
    );
    let service = layer(pc.clone(), &pair.dir, copies, None);
    let file = file_of(&original_of(&service, &ids[0], Rendition::Original));
    assert_eq!(std::fs::read(&file).unwrap(), b"photo a");

    // The NAS down: nothing to open, said as its node offline.
    std::fs::remove_file(&file).unwrap();
    pair.stop();
    nodes_down(&pc, &pair.remote);
    assert!(matches!(
        original_of(&service, &ids[0], Rendition::Original),
        Answer::Unavailable {
            reason: Reason::NodeOffline { .. }
        }
    ));
}

#[test]
fn a_full_size_open_fetches_the_original_once_then_reads_the_cache() {
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"the original of photo a")]);
    pair.sync().unwrap();
    let originals = pair.caches();
    originals.set_originals_limit(1 << 20);
    let mut told = Vec::new();
    let file = shared::original(&pair.pc, &ids[0], &originals, &mut |held, size| {
        told.push((held, size));
    })
    .unwrap();
    assert!(
        file.starts_with(originals.originals()),
        "{}",
        file.display()
    );
    assert_eq!(file.extension().unwrap(), "cr3");
    assert_eq!(std::fs::read(&file).unwrap(), b"the original of photo a");
    assert_eq!(told.last(), Some(&(23, 23)), "progress: {told:?}");

    // The NAS gone: the cached original is read, nothing fetched.
    pair.stop();
    let mut again = 0;
    let cached = shared::original(&pair.pc, &ids[0], &originals, &mut |_, _| again += 1).unwrap();
    assert_eq!((cached, again), (file.clone(), 0));

    // Not cached and the NAS down: said so.
    std::fs::remove_file(&file).unwrap();
    assert!(pair.sync().is_err());
    let err = shared::original(&pair.pc, &ids[0], &originals, &mut |_, _| {}).unwrap_err();
    assert_eq!(err, "on nas, offline");
}

#[test]
fn the_original_fetch_command_runs_as_a_node_job_and_says_its_node_offline() {
    use helios_core::jobs;
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"the original of photo a")]);
    pair.sync().unwrap();
    let bus = Arc::new(helios_core::Bus::new());
    let node_jobs = jobs::Jobs::new(bus.clone());
    let caches = pair.caches();
    let photo = ids[0].hex();
    let fetch = |pc: &Vault<MemoryStore>, params: serde_json::Value| {
        shared::fetch_original(pc, &node_jobs, Some(&caches), &params)
    };

    // Asked where it is first: on the NAS, reached.
    let plan = fetch(&pair.pc, json!({ "photo": photo, "plan": true })).unwrap();
    assert_eq!(
        (&plan["here"], &plan["node"], &plan["online"]),
        (&json!(false), &json!("nas"), &json!(true))
    );
    assert!(bus.since(0).is_empty(), "a plan starts no job");

    // Fetched as the node's job, its progress the bytes.
    let answer = fetch(&pair.pc, json!({ "photo": photo, "cache_max": 1.0 })).unwrap();
    let file = std::path::PathBuf::from(answer["path"].as_str().unwrap());
    assert!(file.starts_with(caches.originals()), "{}", file.display());
    assert_eq!(std::fs::read(&file).unwrap(), b"the original of photo a");
    let events = bus.since(0);
    let job = shared::original_job(&photo);
    let of_job: Vec<_> = events
        .iter()
        .filter(|e| e.payload["id"] == job.as_str())
        .collect();
    assert_eq!(of_job.first().map(|e| e.kind), Some(jobs::STARTED));
    assert_eq!(of_job[0].payload["kind"], shared::ORIGINAL_JOB);
    assert_eq!(of_job.last().map(|e| e.kind), Some(jobs::FINISHED));
    let last = of_job
        .iter()
        .rev()
        .find(|e| e.kind == jobs::PROGRESS)
        .unwrap();
    assert_eq!(
        (&last.payload["done"], &last.payload["total"]),
        (&json!(23), &json!(23))
    );

    // Cached: answered at once, no job.
    let seen = bus.last_seq();
    let again = fetch(&pair.pc, json!({ "photo": photo })).unwrap();
    assert_eq!(again["path"], answer["path"]);
    assert_eq!(bus.last_seq(), seen);

    // Not cached and the NAS down: its node named offline, nothing fetched.
    std::fs::remove_file(&file).unwrap();
    pair.stop();
    assert!(pair.sync().is_err());
    let offline = fetch(&pair.pc, json!({ "photo": photo })).unwrap();
    assert_eq!(
        (&offline["offline"], &offline["node"]),
        (&json!(true), &json!("nas"))
    );
    assert!(!file.exists());

    // A node keeping no originals refuses.
    assert!(
        shared::fetch_original(&pair.pc, &node_jobs, None, &json!({ "photo": photo })).is_err()
    );
}

/// A display asks the thumbnails of photos held on the NAS at once
/// (`library.thumbs.fetch`), rather than wait for the link watch: each
/// comes into `thumbs/nodes` in the library's caches, or its
/// node is said offline.
#[test]
fn the_thumbs_fetch_command_brings_a_node_photo_thumbnail_or_says_its_node_offline() {
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.jpg", b"photo a")]);
    pair.sync().unwrap();
    let photo = ids[0].hex();
    let caches = Caches::of(&pair.dir.join("lib").join("library.db"));
    let answer = shared::fetch_thumbnails(
        &pair.pc,
        Some(&caches),
        &json!({ "photos": [photo.clone(), "ff".repeat(32)] }),
    )
    .unwrap();
    let file = std::path::PathBuf::from(answer["thumbnails"][&photo]["path"].as_str().unwrap());
    assert_eq!(
        file,
        pair.dir
            .join(format!("lib/.cache/helios/thumbs/nodes/{photo}.jpg"))
    );
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"\xFF\xD8 thumbnail of photo a"
    );
    assert!(
        answer["thumbnails"]["ff".repeat(32)]["error"].is_string(),
        "a photo with no published thumbnail says why: {answer}"
    );

    // Not here yet and the NAS down: its node named offline.
    std::fs::remove_file(&file).unwrap();
    pair.stop();
    assert!(pair.sync().is_err());
    let offline = shared::fetch_thumbnails(
        &pair.pc,
        Some(&caches),
        &json!({ "photos": [photo.clone()] }),
    )
    .unwrap();
    assert_eq!(
        (
            &offline["thumbnails"][&photo]["offline"],
            &offline["thumbnails"][&photo]["node"]
        ),
        (&json!(true), &json!("nas"))
    );
    // A node keeping nothing from other nodes refuses.
    assert!(shared::fetch_thumbnails(&pair.pc, None, &json!({ "photos": [photo] })).is_err());
}

#[test]
fn the_originals_cache_evicts_the_least_recently_used_past_its_limit() {
    let pair = Pair::new(true);
    let ids = pair.nas_imports(&[
        ("a.cr3", b"aaaaaaaaaa"),
        ("b.cr3", b"bbbbbbbbbb"),
        ("c.cr3", b"cccccccccc"),
    ]);
    pair.sync().unwrap();
    let originals = pair.caches();
    originals.set_originals_limit(15);
    originals.set_served_lease(Duration::from_millis(300));
    let a = shared::original(&pair.pc, &ids[0], &originals, &mut |_, _| {}).unwrap();
    let b = shared::original(&pair.pc, &ids[1], &originals, &mut |_, _| {}).unwrap();
    assert!(
        a.is_file() && b.is_file(),
        "a, handed out a moment ago, stays pinned: over the limit for now"
    );
    std::thread::sleep(Duration::from_millis(400));
    let c = shared::original(&pair.pc, &ids[2], &originals, &mut |_, _| {}).unwrap();
    assert!(c.is_file());
    assert!(
        !a.is_file() && !b.is_file(),
        "a and b, their pins over and used least recently, made room for c"
    );
}

#[test]
fn a_node_import_renders_and_publishes_its_thumbnails() {
    let pair = Pair::new(true);
    // A real picture: a 2×2 PNG.
    let png = {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&[200u8; 12], 2, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    };
    let folder = pair.dir.join("disk/Photos/2026");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("p.png"), &png).unwrap();
    pair.nas.import(&folder, 10).unwrap();
    let (id, _) = pair.nas.at_path(&folder.join("p.png")).unwrap().unwrap();
    let cache = helios_thumbs::ThumbCache::open(&pair.dir.join("nas-cache"), 1 << 24).unwrap();

    assert_eq!(shared::render_thumbnails(&*pair.nas, &cache).unwrap(), 1);
    let thumb = shared::thumbnail(&*pair.nas, &id)
        .unwrap()
        .expect("published");
    assert!(thumb.starts_with(cache.dir()));
    // Made once.
    assert_eq!(shared::render_thumbnails(&*pair.nas, &cache).unwrap(), 0);
    // The PC fetches it with the photo.
    let synced = pair.sync().unwrap();
    assert_eq!(synced.thumbs, 1);
    assert!(shared::thumbnail(&pair.pc, &id).unwrap().is_some());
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
    assert!(on_nas.roles.contains(&Role::Storage));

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

#[test]
fn a_purge_reaches_the_other_node_now_or_when_it_reconnects_and_deletes_its_copy() {
    use helios_library::photo_trash;
    use helios_library::trash::{self, FolderBin};
    let mut pair = Pair::new(true);
    // Never the desktop's trash: the NAS's purge goes to a folder.
    trash::redirect(Some(pair.dir.join("nas-bin")));
    let ids = pair.nas_imports(&[("p.jpg", b"photo p"), ("q.jpg", b"photo q")]);
    pair.sync().unwrap();
    let photos = pair.dir.join("disk/Photos/2026");
    let nas_file = |name: &str| photos.join(name);
    let pc_bin = FolderBin(pair.dir.join("pc-bin"));

    // Online: p deleted on the PC, then its trash emptied; the NAS
    // deletes its copy at the next exchange.
    photo_trash::trash(&pair.pc, &ids[..1], "user", 10).unwrap();
    assert!(nas_file("p.jpg").exists(), "a delete is logical");
    photo_trash::empty(&pair.pc, &pc_bin, "user", 11).unwrap();
    pair.sync().unwrap();
    assert!(!nas_file("p.jpg").exists(), "the purge reached the NAS");
    assert!(pair.dir.join("nas-bin/p.jpg").exists(), "to its trash");
    assert!(!pair.nas.in_library(&ids[0]).unwrap());
    assert!(nas_file("q.jpg").exists(), "the other photo stays");

    // Offline: q purged while the NAS is down; its copy stays until the
    // NAS is reached again.
    pair.stop();
    photo_trash::trash(&pair.pc, &ids[1..], "user", 20).unwrap();
    photo_trash::empty(&pair.pc, &pc_bin, "user", 21).unwrap();
    assert!(pair.sync().is_err());
    assert!(nas_file("q.jpg").exists());
    pair.start();
    pair.sync().unwrap();
    assert!(!nas_file("q.jpg").exists(), "deleted once reconnected");
    assert!(photo_trash::is_purged(&*pair.nas, &ids[1]).unwrap());
    trash::redirect(None);
}

/// Polls `check` until it holds, at most `within`.
fn until(within: Duration, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    check()
}

/// The desktop's node runs the link watch (an owner report: the desktop
/// never exchanged again after pairing, so it held a quarter of the NAS's
/// photos and none of their thumbnails): the NAS's photos and thumbnails
/// come in with no sync asked, the photos are said on the node's bus for
/// the Library, and the node's quit stops the watch.
#[test]
fn the_desktop_link_watch_brings_in_the_nas_photos_and_their_thumbnails() {
    let mut pair = Pair::new(true);
    pair.answer_hellos();
    let first = pair.nas_imports(&[("a.cr3", b"photo a"), ("b.cr3", b"photo b")]);
    let bus = Arc::new(helios_core::Bus::new());
    let arrived = bus.subscribe_kinds(&[nodes::ThumbsArrived::KIND], None);
    let peers = bus.subscribe_kinds(&[nodes::PeerOnline::KIND], None);
    let desktop = pair.desktop(bus);
    desktop.quit_on(Arc::new(egui_pop_hooks::Kernel::new()));
    let watch = desktop.watch_links(
        Duration::from_millis(100),
        Some(pair.thumbs()),
        nodes::Watching {
            // The box may be loaded: this test is not about the load.
            busy: Box::new(|_| false),
            ..nodes::Watching::default()
        },
    );
    let pc = desktop.vault().clone();
    let holds = |ids: &[ImageId]| {
        let library: Vec<ImageId> = pc.images().unwrap().iter().map(|i| i.id).collect();
        ids.iter().all(|id| {
            library.contains(id) && pair.thumbs().join(format!("{}.jpg", id.hex())).is_file()
        })
    };
    assert!(
        until(Duration::from_secs(20), || holds(&first)),
        "the watch brought the NAS's photos and thumbnails"
    );
    // The NAS imports more later: they come too, with no restart.
    let later = pair.nas_imports(&[("c.cr3", b"photo c")]);
    assert!(
        until(Duration::from_secs(20), || holds(&later)),
        "a later import came too"
    );
    // Each photo whose thumbnail came was said, for the Library's cells.
    let said: Vec<String> = arrived
        .try_iter()
        .flat_map(|e| {
            e.payload["photos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    for id in first.iter().chain(&later) {
        assert!(said.contains(&id.hex()), "{} said in {said:?}", id.hex());
    }
    // The NAS was said online, once: said when its ping answered, before
    // the exchange that brought its photos.
    let online: Vec<_> = peers.try_iter().collect();
    assert_eq!(online.len(), 1, "{online:?}");
    // The node's quit stops the watch, as one of its listeners.
    let link = desktop.link();
    let client = desktop.connect();
    link.quit_cancelling_jobs();
    drop(client);
    assert!(
        link.wait_stopped(Duration::from_secs(20)),
        "the node stopped"
    );
    let ended = link.quit_ended().expect("the node's quit ended");
    assert!(
        ended.finished.iter().any(|l| l == "helios.node.quit.links"),
        "{ended:?}"
    );
    assert!(watch.ended(), "the watch's thread ended");
    desktop.stop();
}

/// The NAS published a photo before its volume scan bound it to its
/// support (an owner report: the same folder twice under the NAS, one
/// with a leading slash): once its bound document arrives, the PC keeps a
/// single place for it, in the support's folder.
#[test]
fn an_unbound_photo_then_its_bound_document_leave_a_single_folder() {
    let pair = Pair::new(true);
    let mount = pair.dir.join("disk");
    let folder = mount.join("Photos/2026");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("u.cr3");
    std::fs::write(&path, b"photo u").unwrap();
    pair.nas.import(&folder, 10).unwrap();
    let (id, mut location) = pair.nas.at_path(&path).unwrap().unwrap();
    assert_eq!(location.volume, None, "not bound yet");
    pair.sync().unwrap();
    let folders = |pc: &Vault<MemoryStore>| -> Vec<(Option<VolumeId>, String)> {
        pc.folders(&helios_vault::fields::Query::default())
            .unwrap()
            .into_iter()
            .flat_map(|(volume, tree)| {
                tree.into_iter()
                    .filter(|(_, n)| *n > 0)
                    .map(move |(f, _)| (volume.clone(), f))
            })
            .filter(|(_, f)| f.ends_with("Photos/2026"))
            .collect()
    };
    assert_eq!(pair.pc.locations(&id).unwrap().len(), 1);
    assert_eq!(folders(&pair.pc).len(), 1, "{:?}", folders(&pair.pc));
    // The volume scan binds it: the bound document replaces the other.
    location.volume = Some(VolumeId(SUPPORT.into()));
    location.rel_path = Some(PathBuf::from("Photos/2026/u.cr3"));
    pair.nas
        .update_locations(&[(id, path.clone(), location)])
        .unwrap();
    pair.sync().unwrap();
    let locations = pair.pc.locations(&id).unwrap();
    assert_eq!(locations.len(), 1, "{locations:?}");
    assert_eq!(locations[0].volume, Some(VolumeId(SUPPORT.into())));
    // One folder, on the support. Its key is the store's (a node-held
    // photo's place keeps its node and support, `helios-node:<node>/<support>/…`);
    // the Library's tree shows it under the support.
    let folders = folders(&pair.pc);
    assert_eq!(folders.len(), 1, "a single folder: {folders:?}");
    assert_eq!(
        folders[0].0,
        Some(VolumeId(SUPPORT.into())),
        "on the support: {folders:?}"
    );
}

/// A machine always busy still exchanges: rounds are skipped at most
/// `max_busy_skip` in a row, then one goes (an owner report: a desktop
/// building all day would never sync).
#[test]
fn a_busy_machine_still_lets_a_round_through_after_the_cap() {
    let mut pair = Pair::new(true);
    pair.answer_hellos();
    let ids = pair.nas_imports(&[("a.cr3", b"photo a")]);
    let pc = Arc::new(std::mem::replace(
        &mut pair.pc,
        Vault::new(MemoryStore::default()),
    ));
    let asked = Arc::new(AtomicU32::new(0));
    let counted = asked.clone();
    let watch = nodes::watch_with(
        &pc,
        Duration::from_millis(50),
        Some(pair.thumbs()),
        nodes::Watching {
            // Always busy.
            busy: Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                true
            }),
            max_busy_skip: Duration::from_millis(500),
            ..nodes::Watching::default()
        },
    );
    let here = |pc: &Vault<MemoryStore>| pc.images().unwrap().iter().any(|i| i.id == ids[0]);
    assert!(
        until(Duration::from_secs(20), || here(&pc)),
        "a round went past the cap, busy as the machine is"
    );
    assert!(
        asked.load(Ordering::SeqCst) >= 2,
        "the rounds before were skipped"
    );
    watch.cancel_all();
    assert!(watch.wait(nodes::LINKS_STOP), "stopped within its deadline");
}

/// A link watch on a library that does not change reads and writes
/// nothing round after round (an owner report: a NAS node read 20 GB in
/// two hours, its whole catalogue every 30 s, so the NAS never powered
/// off), and a write brings one round of publish back, shown as a job.
#[test]
fn an_idle_link_watch_reads_and_writes_nothing_until_the_library_changes() {
    let dir = std::env::temp_dir().join(format!("hl-quiet-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let photos = dir.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    std::fs::write(photos.join("a.cr3"), b"photo a").unwrap();
    let store = helios_vault_sqlite::SqliteStore::open(&dir.join("library.helios")).unwrap();
    let vault = Arc::new(Vault::new(store));
    vault.import(&photos, 10).unwrap();
    let bus = Arc::new(helios_core::Bus::new());
    let started = bus.subscribe_kinds(&[helios_core::jobs::STARTED], None);
    let watch = nodes::watch_with(
        &vault,
        Duration::from_millis(50),
        None,
        nodes::Watching {
            busy: Box::new(|_| false),
            jobs: Some(helios_core::jobs::Jobs::new(bus.clone())),
            ..nodes::Watching::default()
        },
    );
    let docs = |vault: &Vault<helios_vault_sqlite::SqliteStore>| {
        vault
            .shared_documents(helios_vault::shared::DOCS)
            .unwrap()
            .len()
    };
    assert!(
        until(Duration::from_secs(20), || docs(&vault) > 0),
        "the first round published the library"
    );
    // Settled: rounds go on (every 50 ms), the library is left alone.
    std::thread::sleep(Duration::from_millis(300));
    let (queries, mark) = (vault.reads().queries, vault.change_mark());
    assert!(mark.is_some(), "a SQLite store tells its changes");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        vault.reads().queries,
        queries,
        "no round read the photos again"
    );
    assert_eq!(vault.change_mark(), mark, "no round wrote");
    let publishes = |rx: &std::sync::mpsc::Receiver<helios_core::Envelope>| {
        rx.try_iter()
            .filter(|e| e.payload["id"] == json!(nodes::PUBLISH_JOB))
            .count()
    };
    let before = publishes(&started);
    assert!(before >= 1, "the publish ran as a job");
    // A write: the next round publishes it.
    let published = docs(&vault);
    std::fs::write(photos.join("b.cr3"), b"photo b").unwrap();
    vault.import(&photos, 20).unwrap();
    assert!(
        until(Duration::from_secs(20), || docs(&vault) > published),
        "the round after the write published it"
    );
    assert!(
        until(Duration::from_secs(5), || publishes(&started) >= 1),
        "as a job again"
    );
    watch.cancel_all();
    assert!(watch.wait(nodes::LINKS_STOP), "stopped within its deadline");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A known node `attic` on the PC, holding no socket: `state` as given.
fn attic(pc: &Vault<MemoryStore>, state: &str, dir: &Path) {
    pc.set_known_node(
        "attic",
        Some(&json!({
            "format": nodes::FORMAT, "name": "attic",
            "reach": format!("ssh://attic{}", dir.join("attic.sock").display()),
            "vault_id": "attic-vault", "state": state, "supports": [],
        })),
    )
    .unwrap();
}

/// A copy of a photo on `attic`, of `size` bytes.
fn on_attic(name: &str, size: u64) -> Location {
    Location {
        path: PathBuf::from(
            helios_vault::Place::remote("attic-vault", Some(SUPPORT), format!("Photos/{name}"))
                .key(),
        ),
        size,
        modified: 0,
        last_verified: 0,
        volume: Some(VolumeId(SUPPORT.into())),
        rel_path: Some(PathBuf::from("Photos").join(name)),
        presence: Presence::Offline,
    }
}

/// The PC's vault, out of the pair, shared.
fn pc_of(pair: &mut Pair) -> Arc<Vault<MemoryStore>> {
    Arc::new(std::mem::replace(
        &mut pair.pc,
        Vault::new(MemoryStore::default()),
    ))
}

/// A JPEG of `width` × `height`, a real picture for the renditions (a
/// JPEG: its decoder is built optimized, so a debug test renders fast).
fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let pixels: Vec<u8> = (0..width * height * 3).map(|i| (i % 251) as u8).collect();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95)
        .write_image(&pixels, width, height, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

#[test]
fn the_node_link_driver_passes_the_contract() {
    use helios_node_core::photo_access::{Rendition, contract, node_link::NodeLink};
    let mut pair = Pair::new(true);
    let picture = jpeg(1500, 1000);
    let ids = pair.nas_imports(&[("a.jpg", &picture)]);
    pair.sync().unwrap();
    let pc = pc_of(&mut pair);
    attic(&pc, "offline", &pair.dir);
    let originals = pair.caches().originals();
    let available = pc.locations(&ids[0]).unwrap().remove(0);
    let fixture = contract::Fixture {
        photo: ids[0],
        unavailable: on_attic("a.jpg", available.size),
        available,
        scratch: vec![originals.clone(), pair.thumbs()],
        read: Box::new(contract::read_path),
        // Rendered at the holder from its original.
        renditions: vec![Rendition::Thumb1024],
    };
    let caches = pair.caches();
    caches.set_originals_limit(1 << 20);
    let driver = NodeLink::new(pc, caches, true, None);
    contract::check(Arc::new(driver), &fixture).unwrap();
}

/// The layer over the PC's vault with only the node-link driver, the
/// photos' copies those of `copies`, its fetches reported on `jobs`.
fn layer(
    pc: Arc<Vault<MemoryStore>>,
    dir: &Path,
    copies: Vec<Location>,
    jobs: Option<helios_core::jobs::Jobs>,
) -> Arc<helios_node_core::photo_access::Service> {
    use helios_node_core::photo_access::{Service, node_link::NodeLink};
    let hooks: Arc<dyn bus_contract::Bus> = Arc::new(egui_pop_hooks::Kernel::new());
    let service = Service::new(
        Arc::new(move |_| Ok(copies.clone())),
        hooks,
        Arc::new(helios_core::Bus::new()),
    );
    service.listen().unwrap();
    let driver = NodeLink::new(pc, Caches::at(&dir.join("pc-cache")), true, jobs);
    service.add_driver(Arc::new(driver)).unwrap();
    service
}

/// Asks the original of `photo` and waits for it: its file, or why not.
fn original_of(
    service: &Arc<helios_node_core::photo_access::Service>,
    photo: &ImageId,
    rendition: helios_node_core::photo_access::Rendition,
) -> helios_node_core::photo_access::Answer {
    use helios_node_core::photo_access::points::{Answers, Ask, RenditionGet};
    use helios_node_core::photo_access::service::Waited;
    use helios_node_core::photo_access::{Answer, Purpose};
    let ask = Ask {
        photos: vec![photo.hex()],
        rendition,
        purpose: Purpose::Show,
        asker: "test".into(),
    };
    let answer = service
        .hooks()
        .alter::<RenditionGet>(ask, Answers::default())
        .value
        .answers
        .remove(&photo.hex())
        .unwrap();
    match answer {
        Answer::Coming { ticket } => match service.wait(&ticket, Duration::from_secs(20)) {
            Waited::Ended(answer) => answer,
            other => panic!("the fetch did not end: {other:?}"),
        },
        other => other,
    }
}

fn file_of(answer: &helios_node_core::photo_access::Answer) -> PathBuf {
    use helios_node_core::photo_access::{Answer, Handle};
    match answer {
        Answer::Ready {
            handle: Handle::Path { path },
        } => path.clone(),
        other => panic!("not a file: {other:?}"),
    }
}

/// A photo on two nodes: the first offline, the layer fetches it from
/// the second; the first said online but not reached, it is tried, said
/// offline, and the second gives it.
#[test]
fn an_offline_first_node_falls_through_to_a_second_node_holding_the_photo() {
    use helios_node_core::photo_access::{Answer, Reason, Rendition};
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"the original of photo a")]);
    pair.sync().unwrap();
    let pc = pc_of(&mut pair);
    attic(&pc, "offline", &pair.dir);
    let on_nas = pc.locations(&ids[0]).unwrap().remove(0);
    let copies = vec![on_attic("a.cr3", on_nas.size), on_nas.clone()];
    let bus = Arc::new(helios_core::Bus::new());
    let jobs = helios_core::jobs::Jobs::new(bus.clone());
    let service = layer(pc.clone(), &pair.dir, copies.clone(), Some(jobs));

    let file = file_of(&original_of(&service, &ids[0], Rendition::Original));
    assert_eq!(std::fs::read(&file).unwrap(), b"the original of photo a");
    // Fetched as the node's job, which Activity shows.
    let job = shared::original_job(&ids[0].hex());
    assert!(
        bus.since(0)
            .iter()
            .any(|e| e.kind == helios_core::jobs::FINISHED && e.payload["id"] == job.as_str()),
        "the fetch ran as job {job}"
    );

    // The attic said online, but not reached: tried, said offline, and
    // the NAS gives it.
    std::fs::remove_file(&file).unwrap();
    attic(&pc, "online", &pair.dir);
    let again = file_of(&original_of(&service, &ids[0], Rendition::Original));
    assert_eq!(std::fs::read(&again).unwrap(), b"the original of photo a");
    assert_eq!(pc.known_node("attic").unwrap().unwrap()["state"], "offline");

    // Both nodes down: unavailable, the node named.
    std::fs::remove_file(&again).unwrap();
    pair.stop();
    nodes_down(&pc, &pair.remote);
    assert!(matches!(
        original_of(&service, &ids[0], Rendition::Original),
        Answer::Unavailable {
            reason: Reason::NodeOffline { .. }
        }
    ));
}

fn nodes_down(pc: &Vault<MemoryStore>, remote: &str) {
    let mut doc = pc.known_node(remote).unwrap().unwrap();
    doc["state"] = json!("offline");
    pc.set_known_node(remote, Some(&doc)).unwrap();
}

/// The holder's published thumbnail is served at the source: the
/// original is not moved.
#[test]
fn the_node_link_driver_serves_the_holder_s_thumbnail() {
    use helios_node_core::photo_access::{Answer, Rendition};
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"the original of photo a")]);
    // Exchanged without its thumbnails: they come from the layer.
    shared::sync(&pair.pc, &pair.remote, None).unwrap();
    let pc = pc_of(&mut pair);
    let copies = pc.locations(&ids[0]).unwrap();
    let service = layer(pc, &pair.dir, copies, None);
    let thumb = file_of(&original_of(&service, &ids[0], Rendition::Thumb256));
    assert_eq!(thumb, pair.thumbs().join(format!("{}.jpg", ids[0].hex())));
    assert!(std::fs::read(&thumb).unwrap().ends_with(b"photo a"));
    assert!(!pair.caches().originals().exists(), "no original moved");
    // Here now: ready at once.
    assert!(matches!(
        original_of(&service, &ids[0], Rendition::Thumb256),
        Answer::Ready { .. }
    ));
}

/// A thumbnail published before the caches moved to `.cache/helios` is
/// still served: its document names the older place (`.helios/thumbs`),
/// the file now lives in the new one, and the holder looks there instead
/// of answering it knows no copy.
#[test]
fn a_thumbnail_published_before_the_caches_moved_is_still_served() {
    use helios_node_core::photo_access::cache::{migrate, moved};
    use helios_node_core::photo_access::{Answer, Rendition};
    let mut pair = Pair::new(true);
    let ids = pair.nas_imports(&[("a.cr3", b"the original of photo a")]);
    // Published from the older layout, as a node before the move did.
    let hex = ids[0].hex();
    let library = pair.dir.join("nas-library");
    let old = library
        .join(".helios/thumbs")
        .join(&hex[..2])
        .join(format!("{hex}.preview.256.jpg"));
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::rename(pair.dir.join("nas-thumbs/a.cr3.jpg"), &old).unwrap();
    shared::publish_thumbnail(&*pair.nas, &ids[0], &old).unwrap();
    // The next start moves the caches; the document keeps the old path.
    let root = helios_cache::library_cache_dir(&library.join("library.helios"));
    assert_eq!(migrate(&library, &root).moved, 1);
    assert!(!old.exists());
    assert_eq!(
        moved(&old).unwrap(),
        root.join("thumbs")
            .join(&hex[..2])
            .join(format!("{hex}.preview.256.jpg"))
    );
    assert!(moved(&pair.dir.join("disk/Photos/2026/a.cr3")).is_none());

    shared::sync(&pair.pc, &pair.remote, None).unwrap();
    let pc = pc_of(&mut pair);
    let copies = pc.locations(&ids[0]).unwrap();
    let service = layer(pc, &pair.dir, copies, None);
    let answer = original_of(&service, &ids[0], Rendition::Thumb256);
    assert!(
        matches!(answer, Answer::Ready { .. }),
        "the moved thumbnail is served: {answer:?}"
    );
    assert!(
        std::fs::read(file_of(&answer))
            .unwrap()
            .ends_with(b"photo a")
    );
}

/// A first exchange of many rounds tells the thumbnails as they come,
/// between its rounds, not only after its last.
#[test]
fn thumbnails_come_between_the_rounds_of_a_long_exchange() {
    let pair = Pair::new(true);
    let names: Vec<String> = (0..160).map(|i| format!("p{i:03}.cr3")).collect();
    let bytes: Vec<Vec<u8>> = (0..160)
        .map(|i| format!("photo number {i:03}, with some bytes to make it a file").into_bytes())
        .collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .zip(&bytes)
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let ids = pair.nas_imports(&files);
    let mut told: Vec<usize> = Vec::new();
    let synced = shared::sync_telling(&pair.pc, &pair.remote, Some(&pair.thumbs()), &mut |came| {
        told.push(came.len());
    })
    .unwrap();
    assert_eq!(synced.thumbs, ids.len(), "{synced:?}");
    assert_eq!(told.iter().sum::<usize>(), ids.len());
    assert!(
        told.len() >= 2,
        "the thumbnails came in one batch, after the exchange: {told:?}"
    );
}

/// A photo only on the NAS: the large view's 1024 px thumbnail is rendered
/// there, at the source, and only its bytes come; the original never
/// moves. Asked again, it is here at once, and the NAS renders it once.
#[test]
fn a_node_only_photo_gets_its_1024_thumbnail_without_its_original() {
    use helios_node_core::photo_access::{Answer, Rendition};
    let mut pair = Pair::new(true);
    let picture = jpeg(2400, 1600);
    let ids = pair.nas_imports(&[("big.jpg", &picture)]);
    pair.sync().unwrap();
    let pc = pc_of(&mut pair);
    let copies = pc.locations(&ids[0]).unwrap();
    assert!(
        copies.iter().all(Location::is_remote),
        "node-only: {copies:?}"
    );
    let service = layer(pc, &pair.dir, copies, None);

    let large = file_of(&original_of(&service, &ids[0], Rendition::Thumb1024));
    assert_eq!(large, pair.caches().node_thumb_large(&ids[0].hex()));
    let bytes = std::fs::read(&large).unwrap();
    let rgb = helios_thumbs::read::decode_jpeg(&bytes, u32::MAX).unwrap();
    assert_eq!(
        (rgb.width, rgb.height),
        (1024, 683),
        "fitted to 1024 px at the holder"
    );
    assert!(
        bytes.len() < picture.len() / 3,
        "{} bytes came for a {}-byte original",
        bytes.len(),
        picture.len()
    );
    assert!(!pair.caches().originals().exists(), "no original moved");
    assert_eq!(pair.nas_large().len(), 1, "rendered into the NAS's cache");

    // Here now: ready at once, nothing rendered again.
    let before = std::fs::metadata(&pair.nas_large()[0])
        .unwrap()
        .modified()
        .unwrap();
    assert!(matches!(
        original_of(&service, &ids[0], Rendition::Thumb1024),
        Answer::Ready { .. }
    ));
    std::fs::remove_file(&large).unwrap();
    let _ = file_of(&original_of(&service, &ids[0], Rendition::Thumb1024));
    assert_eq!(
        std::fs::metadata(&pair.nas_large()[0])
            .unwrap()
            .modified()
            .unwrap(),
        before,
        "asked again, the NAS read it from its cache"
    );
}

/// A node at rest renders no rendition: not at its import, not while it
/// is linked and exchanging, only when one is asked.
#[test]
fn a_node_at_rest_renders_no_rendition() {
    let pair = Pair::new(true);
    let picture = jpeg(1500, 1000);
    let ids = pair.nas_imports(&[("a.jpg", &picture)]);
    pair.sync().unwrap();
    pair.sync().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(pair.nas_large().is_empty(), "{:?}", pair.nas_large());

    // Asked: rendered once.
    let file = pair.dir.join("asked.jpg");
    nodes::rendition(&pair.pc, &pair.remote, &ids[0], "thumb.1024", &file).unwrap();
    assert_eq!(pair.nas_large().len(), 1);
    // Another rendition, or a photo it does not hold, is refused.
    let refused = nodes::rendition(&pair.pc, &pair.remote, &ids[0], "preview", &file);
    assert!(refused.unwrap_err().contains("rendition"));
    let unknown = ImageId(helios_core::ContentHash::of(b"held nowhere"));
    let refused = nodes::rendition(&pair.pc, &pair.remote, &unknown, "thumb.1024", &file);
    assert!(refused.unwrap_err().contains("unknown"));
    assert!(!file.with_extension("part").exists(), "no part file left");
}

/// A photo held here and on the NAS: its 1024 px thumbnail is rendered
/// from the copy at hand, the NAS is not asked.
#[test]
fn a_copy_at_hand_still_beats_the_node_for_the_1024_thumbnail() {
    use helios_node_core::photo_access::drivers::{FileDriver, VaultPlaces};
    use helios_node_core::photo_access::{Rendition, Tier};
    let mut pair = Pair::new(true);
    let picture = jpeg(1500, 1000);
    let ids = pair.nas_imports(&[("a.jpg", &picture)]);
    pair.sync().unwrap();
    let pc = pc_of(&mut pair);
    let here = pair.dir.join("here.jpg");
    std::fs::write(&here, &picture).unwrap();
    let mut copies = pc.locations(&ids[0]).unwrap();
    copies.push(Location::seen(here.clone(), picture.len() as u64, 0, 0));
    let service = layer(pc.clone(), &pair.dir, copies.clone(), None);
    let thumbs = Arc::new(
        helios_thumbs::ThumbCache::open(&pair.caches().thumbs(), helios_thumbs::DEFAULT_LIMIT)
            .unwrap(),
    );
    let local = FileDriver::local(Arc::new(VaultPlaces::new(pc)), Some(thumbs.clone()));
    let offers = helios_node_core::photo_access::Driver::offers(&local, &ids[0], &copies);
    assert_eq!(offers[0].cost.tier, Tier::LocalDisk);
    service.add_driver(Arc::new(local)).unwrap();

    let large = file_of(&original_of(&service, &ids[0], Rendition::Thumb1024));
    assert!(
        large.starts_with(thumbs.dir()),
        "from the copy here: {large:?}"
    );
    assert!(pair.nas_large().is_empty(), "the NAS was not asked");
    assert!(!pair.caches().node_thumb_large(&ids[0].hex()).exists());
}

/// A power-aware node with no client connected: the publish a write owes
/// is deferred round after round (the library not read again), and runs
/// once a client connects; with the mode off it runs at once.
#[test]
fn a_power_aware_link_watch_defers_the_publish_until_a_client_connects() {
    use helios_node_core::power_aware::{Deferred, PowerAware, Terms, Window};
    let dir = std::env::temp_dir().join(format!("hl-power-aware-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let photos = dir.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    std::fs::write(photos.join("a.cr3"), b"photo a").unwrap();
    let store = helios_vault_sqlite::SqliteStore::open(&dir.join("library.helios")).unwrap();
    let vault = Arc::new(Vault::new(store));
    vault.import(&photos, 10).unwrap();
    // Noon, outside the nightly window; no client yet.
    let power = PowerAware::new(
        Terms {
            enabled: true,
            window: Window::default(),
        },
        Box::new(|| 12 * 60),
    );
    let clients: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = clients.clone();
    power.clients_from(move || seen.lock().unwrap().clone());
    let gate = power.clone();
    let watch = nodes::watch_with(
        &vault,
        Duration::from_millis(50),
        None,
        nodes::Watching {
            busy: Box::new(|_| false),
            may_publish: Some(Box::new(move || gate.may_run(Deferred::Publish))),
            ..nodes::Watching::default()
        },
    );
    let docs = |vault: &Vault<helios_vault_sqlite::SqliteStore>| {
        vault
            .shared_documents(helios_vault::shared::DOCS)
            .unwrap()
            .len()
    };
    assert!(
        until(Duration::from_secs(10), || {
            power.describe()["deferred"]["publish"]
                .as_u64()
                .is_some_and(|n| n >= 3)
        }),
        "the publish deferred round after round"
    );
    assert_eq!(docs(&vault), 0, "nothing published while no client");
    // A client connects: the batch, then the next round publishes.
    clients.lock().unwrap().push("desktop".into());
    assert!(power.tick(), "the batch ran");
    assert!(!power.tick(), "once");
    assert!(
        until(Duration::from_secs(20), || docs(&vault) > 0),
        "the round after the client connected published the library"
    );
    watch.cancel_all();
    assert!(watch.wait(nodes::LINKS_STOP), "stopped within its deadline");
    let _ = std::fs::remove_dir_all(&dir);
}
