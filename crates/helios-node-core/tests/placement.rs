//! Backup placement across the nodes (`helios_node_core::placement`): a
//! PC vault with its library disk (and a second disk when asked) and a
//! NAS vault with a protected support, paired and exchanging their
//! library documents over the NAS's object socket, reached over "ssh" (a
//! stand-in for the system ssh that forwards the Unix socket, so no sshd
//! is needed; it needs `python3`).
#![cfg(unix)]
// Setting HELIOS_SSH, once, for the tunnels this process opens.
#![allow(
    unsafe_code,
    reason = "sets HELIOS_SSH once, for the tunnels this process opens"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_library::backup::{self, Network, Report};
use helios_library::import::{self, Options, Placement};
use helios_node_core::{nodes, objects, placement, shared};
use helios_storage::strategy::{self, Scope, Strategy, Trigger};
use helios_storage::{
    Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind, Volumes, detect,
    levels, registry,
};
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

const SUPPORT: &str = "uuid:nas-photos";
const SIZE: u64 = 20_000;
const DAY: u64 = 86_400;

/// The stand-in ssh, written once for the process.
fn fake_ssh() {
    use std::os::unix::fs::PermissionsExt;
    static SSH: OnceLock<PathBuf> = OnceLock::new();
    SSH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hl-plssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any tunnel of this process starts ssh.
        unsafe { std::env::set_var(helios_inspect::reach::SSH_ENV, &ssh) };
        ssh
    });
}

fn disk(id: &str, mount: &Path, roles: &[Role]) -> Volume {
    std::fs::create_dir_all(mount).unwrap();
    Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: id.into(),
        kind: VolumeKind::External,
        capacity: Some(1 << 40),
        free: Some(1 << 30),
        mount: Some(mount.to_path_buf()),
        roles: roles.iter().copied().collect(),
        ..detect::weak(id, None)
    }
}

/// The PC's disks plugged in.
#[derive(Default)]
struct Plugged(Mutex<Vec<Volume>>);

impl Volumes for Plugged {
    fn volumes(&self) -> Vec<Volume> {
        self.0.lock().unwrap().clone()
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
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

/// A PC and a NAS, the PC knowing the NAS as a paired node, one library.
struct Pair {
    dir: PathBuf,
    nas: Arc<Vault<MemoryStore>>,
    pc: Vault<MemoryStore>,
    jobs: Jobs,
    plugged: Plugged,
    remote: String,
    command: PathBuf,
    nas_disks: Vec<Volume>,
    server: Option<objects::Server>,
}

impl Pair {
    /// The pair: the NAS's protected support with `quota`, and a second
    /// PC backup disk when `second_disk`.
    fn new(quota: Option<u64>, second_disk: bool) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        fake_ssh();
        // Short: Unix socket paths are limited to about 100 bytes.
        let dir = std::env::temp_dir().join(format!(
            "hl-pl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // The NAS: one protected support (ZFS), its class set in its terms.
        let nas = Arc::new(Vault::new(MemoryStore::default()));
        let support = Volume {
            support: Some(SupportTerms {
                quota,
                class: SupportClass::Protected,
                preferred: false,
            }),
            ..disk(SUPPORT, &dir.join("nas"), &[Role::Storage])
        };
        registry::remember(&nas, &support, 1).unwrap();
        registry::save(&*nas, &support).unwrap();

        // The PC: its library disk, a second backup disk when asked.
        let pc = Vault::new(MemoryStore::default());
        let jobs = Jobs::new(Arc::new(Bus::new()));
        let mut mine = vec![disk("uuid:lib", &dir.join("lib"), &[Role::Library])];
        if second_disk {
            mine.push(disk("uuid:pc2", &dir.join("pc2"), &[Role::Storage]));
        }
        registry::record(&pc, &mine, "pc", 10, None).unwrap();
        for v in &mine {
            registry::save(&pc, v).unwrap();
        }
        let plugged = Plugged(Mutex::new(mine));

        let pc_pairing = nodes::run(&pc, nodes::PAIRING, &json!({})).unwrap();
        nodes::run(
            &*nas,
            nodes::JOIN,
            &json!({ "library_id": pc_pairing["library_id"] }),
        )
        .unwrap();
        let pairing = nodes::run(&*nas, nodes::PAIRING, &json!({})).unwrap();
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
            jobs,
            plugged,
            remote,
            command,
            nas_disks: vec![support],
            server: None,
        };
        pair.start();
        pair
    }

    fn start(&mut self) {
        let volumes: Arc<dyn Volumes> = Arc::new(self.nas_disks.clone());
        self.server = Some(
            objects::serve(
                self.nas.clone(),
                objects::Options {
                    thumbs: None,
                    volumes,
                    map_dirs: Vec::new(),
                    catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
                },
                &objects::socket_of(&self.command),
            )
            .unwrap(),
        );
    }

    /// Stops the NAS; the PC's next sync finds it offline.
    fn stop(&mut self) {
        self.server = None;
        assert!(self.sync().is_err(), "the NAS is gone");
        let node = self.pc.known_node(&self.remote).unwrap().unwrap();
        assert_eq!(node["state"], "offline");
    }

    fn sync(&self) -> Result<shared::Synced, String> {
        shared::sync(&self.pc, &self.remote, None)
    }

    /// The PC imports one photo into its library disk, tied to it as a
    /// scan does, under the default rule: its id.
    fn pc_imports(&self, name: &str, seed: u8) -> ImageId {
        imports(
            &self.pc,
            &self.jobs,
            &self.plugged,
            &self.dir,
            "lib",
            name,
            seed,
        )
    }

    /// A second PC (a desktop beside the laptop), its own library disk,
    /// joined to the library and paired with the same NAS.
    fn desktop(&self) -> Desktop {
        let library = shared::library_id(&self.pc).unwrap();
        let vault = Vault::new(MemoryStore::default());
        let mine = vec![disk("uuid:desk", &self.dir.join("desk"), &[Role::Library])];
        registry::record(&vault, &mine, "desktop", 10, None).unwrap();
        for v in &mine {
            registry::save(&vault, v).unwrap();
        }
        nodes::run(&vault, nodes::JOIN, &json!({ "library_id": library })).unwrap();
        let pairing = nodes::run(&*self.nas, nodes::PAIRING, &json!({})).unwrap();
        // Links are kept by node id, process-wide: one id per PC.
        let remote = format!("{}-desk", self.remote);
        vault
            .set_node_secret(&remote, pairing["token"].as_str().unwrap())
            .unwrap();
        vault
            .set_known_node(
                &remote,
                Some(&json!({
                    "format": nodes::FORMAT, "name": "nas",
                    "reach": format!("ssh://nas{}", self.command.display()),
                    "vault_id": pairing["vault_id"], "state": "online", "supports": [],
                })),
            )
            .unwrap();
        Desktop {
            vault,
            plugged: Plugged(Mutex::new(mine)),
            remote,
        }
    }

    fn run(&self, now: u64) -> Result<Vec<Report>, String> {
        placement::run(
            &self.pc,
            &self.jobs,
            &self.plugged,
            Trigger::ByHand,
            now,
            None,
            backup::OFFLINE_COPY_MAX_AGE_DAYS,
        )
    }

    fn volumes(&self) -> Vec<Volume> {
        registry::merged(&self.pc, &self.plugged.volumes()).unwrap()
    }

    fn strategy(&self) -> Strategy {
        strategy::load(&self.pc, &Scope::Library).unwrap().unwrap()
    }

    /// The PC's plan across the nodes at `now`.
    fn plan(&self, now: u64) -> backup::Plan {
        let (volumes, s) = (self.volumes(), self.strategy());
        let used = strategy::usage(&self.pc).unwrap();
        let own = nodes::run(&self.pc, nodes::PAIRING, &json!({})).unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string();
        let net: Network = backup::network(
            &self.pc,
            &volumes,
            &s,
            &used,
            &own,
            backup::OFFLINE_COPY_MAX_AGE_DAYS,
        )
        .unwrap();
        backup::plan_across(&self.pc, &volumes, &s, &net, now).unwrap()
    }

    /// The photo's level on the PC.
    fn level(&self, id: &ImageId) -> levels::LevelState {
        strategy::photo_levels(&self.pc, &self.volumes(), &self.strategy()).unwrap()[id].state
    }
}

/// A second PC of the library.
struct Desktop {
    vault: Vault<MemoryStore>,
    plugged: Plugged,
    remote: String,
}

/// `vault` imports one photo into its library disk `disk` (a folder of
/// `dir`), tied to it as a scan does, under the default rule: its id.
fn imports(
    vault: &Vault<MemoryStore>,
    jobs: &Jobs,
    plugged: &Plugged,
    dir: &Path,
    disk: &str,
    name: &str,
    seed: u8,
) -> ImageId {
    let roll = dir.join("roll").join(name);
    let _ = std::fs::remove_dir_all(&roll);
    std::fs::create_dir_all(&roll).unwrap();
    let bytes: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i as u8).wrapping_mul(seed))
        .collect();
    std::fs::write(roll.join(format!("{name}.raf")), bytes).unwrap();
    let options = Options {
        placement: Placement::Copy {
            into: Some(dir.join(disk).join("Library")),
        },
        signals: false,
        ..Options::default()
    };
    let before: Vec<ImageId> = vault.images().unwrap().iter().map(|i| i.id).collect();
    import::import(vault, jobs, &[roll], &options, 100, &mut |_: &Value| {}).unwrap();
    helios_storage::scan::scan(vault, &plugged.volumes(), "pc", 20, None).unwrap();
    for v in plugged.volumes() {
        registry::save(vault, &v).unwrap();
    }
    let s = Strategy {
        triggers: [Trigger::ByHand].into(),
        rules: vec![default_rule()],
        ..Strategy::default()
    };
    strategy::save(vault, &Scope::Library, Some(&s)).unwrap();
    vault
        .images()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .find(|id| !before.contains(id))
        .expect("a new photo")
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.server = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn verified_on(vault: &Vault<MemoryStore>, id: &ImageId, volume: &str) -> Option<String> {
    strategy::verified(vault)
        .unwrap()
        .get(id)?
        .keys()
        .find(|k| k.starts_with(&format!("{volume}\t")))
        .cloned()
}

#[test]
fn a_pc_photo_gets_its_one_copy_on_the_nas_verified_on_both_sides() {
    let pair = Pair::new(None, false);
    let id = pair.pc_imports("a", 3);
    pair.sync().unwrap();
    assert_eq!(pair.level(&id), levels::LevelState::BelowMinimum);

    let reports = pair.run(now()).unwrap();
    let [report] = reports.as_slice() else {
        panic!("one target: {reports:?}")
    };
    assert_eq!(report.destination, Some(VolumeId(SUPPORT.into())));
    assert_eq!(report.node.as_deref(), Some("nas"));
    assert_eq!((report.copied, report.failed), (1, 0), "{report:?}");
    assert_eq!(report.sent, SIZE);
    assert_eq!(report.shortfall, None);
    assert!(report.relies_offline.is_empty());

    // On the NAS: the file at the photo's folders in the PC's library
    // (no backup folder), verified and recorded.
    let key = verified_on(&pair.nas, &id, SUPPORT).expect("verified on the NAS");
    let rel = key.split_once('\t').unwrap().1;
    assert!(!rel.starts_with("Helios Backup"), "{rel}");
    let root = helios_library::import::library_root(&pair.pc)
        .unwrap()
        .expect("the PC's library folder");
    let in_library = pair
        .pc
        .locations(&id)
        .unwrap()
        .iter()
        .find_map(|l| l.path.strip_prefix(&root).ok().map(Path::to_path_buf))
        .expect("the PC's copy in its library folder");
    assert_eq!(Path::new(rel), in_library, "mirrored");
    assert!(pair.dir.join("nas").join(rel).is_file());
    // On the PC: the same copy, verified, as a place on the NAS.
    assert_eq!(verified_on(&pair.pc, &id, SUPPORT), Some(key));
    assert!(
        pair.pc
            .locations(&id)
            .unwrap()
            .iter()
            .any(|l| shared::is_remote(&l.path) && l.volume == Some(VolumeId(SUPPORT.into())))
    );
    // One protected copy beside the original: minimum and target met.
    assert_eq!(pair.level(&id), levels::LevelState::AtTarget);
    // Nothing left to place, the exchange changes nothing.
    pair.sync().unwrap();
    let plan = pair.plan(now());
    assert!(
        plan.minimum.is_empty() && plan.target.is_empty(),
        "{plan:?}"
    );
}

#[test]
fn with_the_nas_offline_the_copy_goes_to_a_second_pc_disk_then_to_the_nas_once_it_is_back() {
    let mut pair = Pair::new(None, true);
    let id = pair.pc_imports("b", 5);
    pair.sync().unwrap();
    pair.stop();

    let reports = pair.run(now()).unwrap();
    let [report] = reports.as_slice() else {
        panic!("one target: {reports:?}")
    };
    assert_eq!(report.destination, Some(VolumeId("uuid:pc2".into())));
    assert_eq!(report.node, None);
    assert_eq!(report.copied, 1, "{report:?}");
    assert_eq!(pair.level(&id), levels::LevelState::AtMinimum);
    assert!(verified_on(&pair.nas, &id, SUPPORT).is_none());

    // The NAS is back: the target's protected copy goes there.
    pair.start();
    pair.sync().unwrap();
    let reports = pair.run(now()).unwrap();
    let [report] = reports.as_slice() else {
        panic!("one target: {reports:?}")
    };
    assert_eq!(report.destination, Some(VolumeId(SUPPORT.into())));
    assert_eq!(report.copied, 1, "{report:?}");
    assert!(verified_on(&pair.nas, &id, SUPPORT).is_some());
    assert_eq!(pair.level(&id), levels::LevelState::AtTarget);
}

#[test]
fn with_the_nas_offline_and_no_other_disk_the_shortfall_is_told() {
    let mut pair = Pair::new(None, false);
    let id = pair.pc_imports("c", 7);
    pair.sync().unwrap();
    pair.stop();

    let plan = pair.plan(now());
    assert!(
        plan.minimum.is_empty() && plan.target.is_empty(),
        "{plan:?}"
    );
    assert_eq!(
        plan.shortfall,
        backup::Shortfall {
            photos: 1,
            bytes: SIZE
        }
    );
    let err = pair.run(now()).unwrap_err();
    assert!(err.contains("1 photos below their minimum"), "{err}");
    assert_eq!(pair.level(&id), levels::LevelState::BelowMinimum);
}

#[test]
fn the_nas_at_its_quota_is_skipped_and_the_shortfall_told() {
    // Room on the NAS for less than one photo.
    let pair = Pair::new(Some(SIZE / 2), false);
    let id = pair.pc_imports("d", 9);
    pair.sync().unwrap();

    let plan = pair.plan(now());
    assert!(plan.minimum.is_empty(), "{plan:?}");
    assert_eq!(plan.shortfall.photos, 1);
    let err = pair.run(now()).unwrap_err();
    assert!(err.contains("below their minimum"), "{err}");
    assert!(verified_on(&pair.nas, &id, SUPPORT).is_none());

    // Its quota raised on the PC (the support's terms are the library's):
    // the copy goes there.
    let mut nas = registry::known(&pair.pc)
        .unwrap()
        .into_iter()
        .find(|v| v.id.as_str() == SUPPORT)
        .unwrap();
    nas.support.as_mut().unwrap().quota = Some(10 * SIZE);
    registry::save(&pair.pc, &nas).unwrap();
    let reports = pair.run(now()).unwrap();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].copied, 1);
    assert_eq!(pair.level(&id), levels::LevelState::AtTarget);
}

#[test]
fn an_offline_nas_copy_counts_while_verified_lately_and_the_plan_says_it_relies_on_it() {
    let mut pair = Pair::new(None, true);
    let id = pair.pc_imports("e", 11);
    pair.sync().unwrap();
    let t = now();
    pair.run(t).unwrap();
    assert_eq!(pair.level(&id), levels::LevelState::AtTarget);
    pair.stop();

    // A day later: the NAS's copy still counts; the plan leans on it.
    let plan = pair.plan(t + DAY);
    assert!(
        plan.minimum.is_empty() && plan.target.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.relies_offline.get("nas"), Some(&1), "{plan:?}");
    assert!(plan.stale_offline.is_empty());

    // Past the limit: no longer counted, so the second disk gets a copy,
    // and the plan says why.
    let late = t + (backup::OFFLINE_COPY_MAX_AGE_DAYS + 1) * DAY;
    let plan = pair.plan(late);
    assert_eq!(plan.stale_offline.get("nas"), Some(&1), "{plan:?}");
    assert_eq!(plan.minimum.len(), 1, "{plan:?}");
    assert_eq!(plan.minimum[0].0, VolumeId("uuid:pc2".into()));
    let reports = pair.run(late).unwrap();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].stale_offline.get("nas"), Some(&1));
    assert_eq!(reports[0].copied, 1);
}

#[test]
fn a_laptop_and_a_desktop_each_place_their_own_photos_on_the_shared_nas() {
    let pair = Pair::new(None, false);
    let desk = pair.desktop();
    let on_laptop = pair.pc_imports("f", 13);
    let on_desktop = imports(
        &desk.vault,
        &pair.jobs,
        &desk.plugged,
        &pair.dir,
        "desk",
        "g",
        17,
    );
    // The three vaults exchange through the NAS: the laptop, the desktop,
    // the laptop again (so each sees the other's photo).
    pair.sync().unwrap();
    shared::sync(&desk.vault, &desk.remote, None).unwrap();
    pair.sync().unwrap();
    assert!(
        desk.vault
            .images()
            .unwrap()
            .iter()
            .any(|i| i.id == on_laptop),
        "the desktop sees the laptop's photo"
    );

    // The desktop places its own photo, never the laptop's (it holds no
    // copy of it to send).
    let reports = placement::run(
        &desk.vault,
        &pair.jobs,
        &desk.plugged,
        Trigger::ByHand,
        now(),
        None,
        backup::OFFLINE_COPY_MAX_AGE_DAYS,
    )
    .unwrap();
    let [report] = reports.as_slice() else {
        panic!("one target: {reports:?}")
    };
    assert_eq!(report.destination, Some(VolumeId(SUPPORT.into())));
    assert_eq!(report.copied, 1, "{report:?}");
    assert!(verified_on(&pair.nas, &on_desktop, SUPPORT).is_some());
    assert!(verified_on(&pair.nas, &on_laptop, SUPPORT).is_none());

    // The laptop places its own.
    let reports = pair.run(now()).unwrap();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].copied, 1);
    assert!(verified_on(&pair.nas, &on_laptop, SUPPORT).is_some());
    assert_eq!(pair.level(&on_laptop), levels::LevelState::AtTarget);
}
