//! `helios-node --config node.toml`: a headless node set up from one
//! file, with matching flags. A flag wins over the file, the file over
//! the defaults; `--print-config` says where each value came from; a bad
//! setup is refused with a clear message; the first run creates the vault
//! under the library root; a storage folder reaches the volume list as a
//! storage place, its terms recorded; an old `[[supports]]` entry loads
//! as a storage folder.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use common::disk;

use helios_node::node_config::{
    ENV_CONFIG, ENV_LIBRARY_ROOT, Flags, Folder, NodeConfig, Origin, RootState, seed_supports,
    support_flag,
};
use helios_storage::{Role, SupportClass, Volume, registry};
use helios_vault::Vault;
use helios_vault_sqlite::SqliteStore;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-node-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn dir(&self, name: &str) -> PathBuf {
        let d = self.0.join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let f = self.0.join(name);
        std::fs::write(&f, text).unwrap();
        f
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn node(args: &[&str]) -> Output {
    node_env(args, &[])
}

/// The node with only the environment `vars` of its own: the two it
/// reads are cleared first, whatever the test runner's.
fn node_env(args: &[&str], vars: &[(&str, &Path)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_helios-node"));
    command
        .args(args)
        .env_remove(ENV_LIBRARY_ROOT)
        .env_remove(ENV_CONFIG)
        .stdin(std::process::Stdio::null());
    for (k, v) in vars {
        command.env(k, v);
    }
    command.output().unwrap()
}

fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn line<'a>(out: &'a str, key: &str) -> &'a str {
    out.lines()
        .find(|l| l.starts_with(&format!("{key} ")))
        .unwrap_or_else(|| panic!("no `{key}` line in:\n{out}"))
}

#[test]
fn a_flag_wins_over_the_file_and_the_file_over_the_defaults() {
    let p = Place::new("precedence");
    let (in_file, in_flag) = (p.dir("file-root"), p.dir("flag-root"));
    let map = p.dir("map");
    let backup = p.dir("backup");
    let config = p.file(
        "node.toml",
        &format!(
            r#"
library_root = "file-root"
listen = "{}"

[[folders]]
path = "map"

[scan]
every = "30m"
workers = 2

[[folders]]
path = "backup"
storage = true
quota = "2TB"
class = "protected"

[settings]
"system.scheduler.workers" = 2
"#,
            p.0.join("file.sock").display()
        ),
    );
    let out = node(&[
        "--config",
        text(&config),
        "--library-root",
        text(&in_flag),
        "--set",
        "system.ai.calls=3",
        "--print-config",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The flag wins over the file.
    assert_eq!(
        line(&stdout, "library_root"),
        format!("library_root = {}  (flag)", in_flag.display())
    );
    assert!(!stdout.contains(text(&in_file)), "{stdout}");
    // The file wins over the defaults; its relative paths are its folder's.
    assert_eq!(line(&stdout, "folders"), "folders = 2  (file)");
    assert!(
        stdout.contains(&format!("  {} import=in-place", map.display())),
        "{stdout}"
    );
    assert_eq!(
        line(&stdout, "scan"),
        "scan = every=1800s workers=2 watch=on  (file)"
    );
    assert!(
        line(&stdout, "listen").ends_with("file.sock  (file)"),
        "{stdout}"
    );
    // Defaults where neither says.
    assert_eq!(
        line(&stdout, "vault"),
        format!(
            "vault = {}  (default)",
            in_flag.join("library.helios").display()
        )
    );
    assert!(!stdout.contains("deprecated"), "{stdout}");
    // The storage folder, the settings table and `--set`, each with its
    // origin.
    assert!(
        stdout.contains(&format!(
            "  {} import=in-place storage class=protected quota=2000000000000",
            backup.display()
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("role"), "{stdout}");
    assert!(stdout.contains("settings  (file)"), "{stdout}");
    assert!(stdout.contains("system.scheduler.workers"), "{stdout}");
    assert!(
        stdout.contains("set system.ai.calls = 3  (flag)"),
        "{stdout}"
    );

    // A folder flag replaces the file's list.
    let out = node(&[
        "--config",
        text(&config),
        "--folder",
        &format!("{},storage,preferred", backup.display()),
        "--print-config",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(line(&stdout, "folders"), "folders = 1  (flag)");
    assert!(
        stdout.contains(&format!(
            "  {} import=in-place storage class=normal preferred",
            backup.display()
        )),
        "{stdout}"
    );
    assert_eq!(
        line(&stdout, "library_root"),
        format!("library_root = {}  (file)", in_file.display())
    );
}

#[test]
fn a_bad_setup_is_refused_with_a_clear_message() {
    let p = Place::new("refusals");
    let root = p.dir("root");
    let map = p.dir("map");
    let plain = p.file("plain.txt", "not a folder");
    let refused = |config: &str, needle: &str| {
        let file = p.file("node.toml", config);
        let out = node(&["--config", text(&file), "--print-config"]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{config}: {stderr}");
        assert!(
            stderr.contains(needle),
            "{config}: wanted `{needle}` in {stderr}"
        );
        assert!(out.stdout.is_empty(), "nothing printed for a refused setup");
    };
    refused(
        "library_root = \"root\"\ncolour = \"red\"\n",
        "unknown field `colour`",
    );
    refused(
        "[[supports]]\npath = \"root\"\nspeed = 3\n",
        "unknown field `speed`",
    );
    refused("[[folders]]\npath = \"nowhere\"\n", "no such folder");
    refused("map_dirs = [\"nowhere\"]\n", "no such folder");
    refused("auto_import_dirs = [\"nowhere\"]\n", "no such folder");
    refused(
        "[[folders]]\npath = \"map\"\nimport = \"move\"\n",
        "unknown import `move`",
    );
    refused("[scan]\nevery = \"often\"\n", "bad duration `often`");
    refused("[scan]\nworkers = 0\n", "at least 1");
    refused(
        "[[supports]]\npath = \"root\"\nquota = \"lots\"\n",
        "bad quota `lots`",
    );
    refused(
        "[[supports]]\npath = \"root\"\nclass = \"solid\"\n",
        "unknown support class `solid`",
    );
    // Storage terms belong to a storage folder.
    refused(
        "[[folders]]\npath = \"map\"\nclass = \"protected\"\n",
        "add storage = true",
    );
    refused(
        "[[folders]]\npath = \"map\"\nstorage = true\nimport = \"copy\"\n",
        "a storage folder is imported in place",
    );
    // A storage folder keeps apart from the node's root.
    refused(
        &format!(
            "library_root = \"{}\"\n[[folders]]\npath = \"map\"\nstorage = true\n",
            map.join("lib").display()
        ),
        "overlaps the library_root",
    );
    refused(
        &format!("[[supports]]\npath = \"{}\"\n", plain.display()),
        "not a folder",
    );
    refused("[[supports]]\npath = \"nowhere\"\n", "no such folder");
    // A declared folder is read only: Helios writes neither in it nor
    // above it.
    refused(
        &format!(
            "library_root = \"{}\"\n[[folders]]\npath = \"map\"\n",
            map.join("lib").display()
        ),
        "is read only",
    );
    refused(
        "map_dirs = [\"root\"]\n[[supports]]\npath = \"root\"\n",
        "is read only",
    );
    std::fs::create_dir_all(map.join("in")).unwrap();
    refused(
        &format!(
            "[[folders]]\npath = \"map\"\n[[folders]]\npath = \"{}\"\nstorage = true\n",
            map.join("in").display()
        ),
        "is read only",
    );
    // A flag is checked the same way.
    let out = node(&["--folder", "/x,storage,quota=2XB", "--print-config"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("bad quota `2XB`"));
    let _ = root;
}

/// The first run makes the library root and the vault under it, seeds
/// an old `[[supports]]` entry as a storage place with its terms, and keeps the auto-import folder
/// among the saved sources.
#[cfg(unix)]
#[test]
fn the_first_run_creates_the_vault_under_the_library_root() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let p = Place::new("first-run");
    let backup = p.dir("backup");
    let incoming = p.dir("incoming");
    let root = p.0.join("library");
    let config = p.file(
        "node.toml",
        r#"
library_root = "library"
auto_import_dirs = ["incoming"]

[[supports]]
path = "backup"
role = "backup"
quota = "500GB"
class = "protected"
preferred = true
"#,
    );
    assert!(!root.exists());
    let mut child = Command::new(env!("CARGO_BIN_EXE_helios-node"))
        .arg("--config")
        .arg(&config)
        .env_remove(ENV_LIBRARY_ROOT)
        .env_remove(ENV_CONFIG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert!(ready.starts_with("ready "), "{ready}");
    // The default socket lies under the library root.
    assert!(root.join("node.sock").exists());
    assert!(root.join("library.helios").exists());
    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let end = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            panic!("the node did not stop in 30 s after SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert!(status.success(), "{status}: {stderr}");

    let vault = Vault::new(SqliteStore::open(&root.join("library.helios")).unwrap());
    assert_eq!(vault.library_folder().unwrap(), Some(root.clone()));
    let known = registry::known(&vault).unwrap();
    let seeded = known
        .iter()
        .find(|v| v.last_seen.as_ref().and_then(|s| s.mount.as_deref()) == Some(backup.as_path()))
        .unwrap_or_else(|| panic!("no volume for the support in {known:?}"));
    assert_eq!(seeded.roles, [Role::Storage].into());
    let terms = seeded.support.as_ref().unwrap();
    assert_eq!(terms.quota, Some(500_000_000_000));
    assert_eq!(terms.class, SupportClass::Protected);
    assert!(terms.preferred);
    // The deprecated key is said, and its folder is scanned by the node
    // itself, not kept among the saved sources.
    assert!(
        stderr.contains("auto_import_dirs is deprecated"),
        "{stderr}"
    );
    // An old `[[supports]]` entry loads as a storage folder, its role
    // dropped with a note.
    assert!(
        stderr.contains("[[supports]] is deprecated") && stderr.contains("its role ignored"),
        "{stderr}"
    );
    assert!(
        vault
            .config_layer("user/import-sources")
            .unwrap()
            .is_none_or(|s| !s.contains(text(&incoming))),
        "no saved source for a declared folder"
    );
}

/// A NAS fed only by Helios: the schedule and the watch off, in the file
/// or by flags, the flags winning.
#[test]
fn the_scan_schedule_and_watch_turn_off_in_the_file_and_by_flags() {
    let p = Place::new("scan-off");
    p.dir("map");
    let config = p.file(
        "node.toml",
        "[[folders]]\npath = \"map\"\n\n[scan]\nevery = \"off\"\nwatch = false\n",
    );
    let out = node(&["--config", text(&config), "--print-config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert_eq!(
        line(&stdout, "scan"),
        "scan = every=off workers=1 watch=off  (file)"
    );
    let flagged = p.file("flagged.toml", "[[folders]]\npath = \"map\"\n");
    let out = node(&[
        "--config",
        text(&flagged),
        "--scan-every=off",
        "--scan-watch",
        "off",
        "--print-config",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert_eq!(
        line(&stdout, "scan"),
        "scan = every=off workers=1 watch=off  (flag)"
    );
    let out = node(&[
        "--config",
        text(&flagged),
        "--scan-watch=maybe",
        "--print-config",
    ]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("bad switch `maybe`"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The deprecated keys are read as declared folders imported in place,
/// each with its note.
#[test]
fn the_old_folder_keys_are_declared_folders_with_a_note() {
    let p = Place::new("aliases");
    let (map, incoming, cards) = (p.dir("map"), p.dir("incoming"), p.dir("cards"));
    let config = p.file(
        "node.toml",
        "map_dirs = [\"map\"]\nauto_import_dirs = [\"incoming\"]\n\n[[folders]]\npath = \"cards\"\nimport = \"copy\"\n",
    );
    let out = node(&["--config", text(&config), "--print-config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert_eq!(line(&stdout, "folders"), "folders = 3  (file)");
    assert_eq!(
        line(&stdout, "scan"),
        "scan = every=21600s workers=1 watch=on  (default)"
    );
    for (dir, import) in [
        (&cards, "copy"),
        (&map, "in-place"),
        (&incoming, "in-place"),
    ] {
        assert!(
            stdout.contains(&format!("  {} import={import}", dir.display())),
            "{stdout}"
        );
    }
    assert!(
        stdout.contains("deprecated: map_dirs is deprecated"),
        "{stdout}"
    );
    assert!(
        stdout.contains("deprecated: auto_import_dirs is deprecated"),
        "{stdout}"
    );
    // A flag replaces the file's folders; the old flag is an alias.
    let out = node(&[
        "--config",
        text(&config),
        "--map-dir",
        text(&map),
        "--print-config",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(line(&stdout, "folders"), "folders = 1  (flag)");
    assert!(
        stdout.contains("deprecated: --map-dir is deprecated"),
        "{stdout}"
    );
}

/// A storage folder reaches the volume list as a storage place: a
/// detected volume mounted at its path becomes one, another path is added
/// as a folder of the volume holding it, on that volume's drive; both
/// seeded in the vault once, the vault the reference after. A `--support`
/// from before is a storage folder too, its role ignored.
#[test]
fn a_storage_folder_reaches_the_volume_list_as_a_storage_place() {
    let p = Place::new("volumes");
    let usb = p.0.join("usb");
    let mut nas = disk("uuid:nas", &p.0.join("nas"), &[]);
    nas.drive = Some("md0".into());
    let detected: Vec<Volume> = vec![disk("uuid:usb", &usb, &[]), nas];
    let folder = p.dir("nas/helios");
    let flags = Flags {
        folders: vec![
            Folder::parse_flag(&format!("{},storage,class=unsafe", usb.display())).unwrap(),
        ],
        supports: vec![
            support_flag(&format!(
                "{},role=archive,quota=2TB,class=protected",
                folder.display()
            ))
            .unwrap()
            .0,
        ],
        ..Flags::default()
    };
    let setup = NodeConfig::resolve(&flags).unwrap();
    setup.validate().unwrap();
    assert_eq!(setup.storage_folders().count(), 2);
    let volumes = setup.volumes(Arc::new(detected));
    let all = volumes.volumes();
    assert_eq!(all.len(), 3, "{all:?}");
    let usb_volume = all.iter().find(|v| v.id.as_str() == "uuid:usb").unwrap();
    assert_eq!(usb_volume.roles, [Role::Storage].into());
    let added = all
        .iter()
        .find(|v| v.mount.as_deref() == Some(folder.as_path()))
        .unwrap();
    assert_eq!(added.id.as_str(), "folder:uuid:nas:helios");
    assert_eq!(added.roles, [Role::Storage].into());
    assert_eq!(added.drive.as_deref(), Some("md0"));
    assert_eq!(
        added.support.as_ref().unwrap().class,
        SupportClass::Protected
    );
    assert_eq!(
        usb_volume.support.as_ref().unwrap().class,
        SupportClass::Unsafe
    );

    let vault = Vault::new(SqliteStore::open(&p.0.join("vault.db")).unwrap());
    seed_supports(&vault, &*volumes, &setup.folders.value, 10).unwrap();
    let merged = registry::merged(&vault, &volumes.volumes()).unwrap();
    let roles = |id: &str| {
        merged
            .iter()
            .find(|v| v.id.as_str() == id)
            .map(|v| (v.roles.clone(), v.online()))
    };
    assert_eq!(roles("uuid:usb"), Some(([Role::Storage].into(), true)));
    assert_eq!(
        roles("folder:uuid:nas:helios"),
        Some(([Role::Storage].into(), true))
    );

    // Seeded once: what the user set since (the Storage page) stays.
    let mut edited = merged
        .iter()
        .find(|v| v.id.as_str() == "uuid:usb")
        .unwrap()
        .clone();
    edited.roles = [Role::Library].into();
    registry::save(&vault, &edited).unwrap();
    seed_supports(&vault, &*volumes, &setup.folders.value, 20).unwrap();
    let again = registry::known(&vault).unwrap();
    let usb_again = again.iter().find(|v| v.id.as_str() == "uuid:usb").unwrap();
    assert_eq!(usb_again.roles, [Role::Library].into());
    // Helios never writes under a read-only folder; a storage folder it
    // may write.
    let stored = NodeConfig::resolve(&Flags {
        folders: vec![Folder::storage(p.dir("store"), SupportClass::Normal)],
        ..Flags::default()
    })
    .unwrap();
    assert!(stored.may_write(&p.0.join("store/2024/a.jpg")));
    let mapped = NodeConfig::resolve(&Flags {
        folders: vec![Folder::in_place(p.dir("photos"))],
        ..Flags::default()
    })
    .unwrap();
    assert!(!mapped.may_write(&p.0.join("photos/a.jpg")));
    assert!(mapped.may_write(&p.0.join("other/a.jpg")));
}

/// A node started with `--config` serves its commands on its listen
/// socket, as the docs show (`helios run library.scan.status --node
/// <listen>`), writes its rendezvous file beside the vault, and starts
/// with no warning in its log.
#[cfg(unix)]
#[test]
fn a_config_node_answers_commands_on_its_listen_socket_and_starts_clean() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let p = Place::new("listen-commands");
    p.dir("photos");
    let config = p.file(
        "node.toml",
        "library_root = \"library\"\nlisten = \"node.sock\"\n\n[[folders]]\npath = \"photos\"\n",
    );
    let socket = p.0.join("node.sock");
    let log = p.0.join("node.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_helios-node"))
        .arg("--config")
        .arg(&config)
        .env_remove("HELIOS_LOG_LEVEL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ready = String::new();
    out.read_line(&mut ready).unwrap();
    assert!(ready.starts_with("ready "), "{ready}");
    let mut batch = String::new();
    out.read_line(&mut batch).unwrap();
    assert_eq!(
        batch.trim(),
        format!("batch-control {}", socket.display()),
        "the listen socket is the command endpoint"
    );
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "the command endpoint is this user's alone");

    // The command answers within the test's deadline.
    let end = Instant::now() + Duration::from_mins(1);
    let status = loop {
        let run = Command::new(env!("CARGO_BIN_EXE_helios"))
            .args(["run", "library.scan.status", "--node"])
            .arg(&socket)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        if run.status.success() {
            break stdout;
        }
        assert!(
            Instant::now() < end,
            "no answer to library.scan.status: {stdout}{}",
            String::from_utf8_lossy(&run.stderr)
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let answer: serde_json::Value =
        serde_json::from_str(status.trim()).unwrap_or_else(|e| panic!("{e}: {status}"));
    assert!(answer.get("running").is_some(), "{answer}");
    // The inspect calls still answer on the same socket.
    let inspected = Command::new(env!("CARGO_BIN_EXE_helios"))
        .args(["inspect", "--socket"])
        .arg(&socket)
        .arg("state")
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    // Clients of the vault find the node by its rendezvous file.
    let rendezvous =
        helios_inspect::discovery::files(&p.0.join("library/library.helios")).rendezvous;
    assert!(
        rendezvous.exists(),
        "no rendezvous at {}",
        rendezvous.display()
    );

    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() > end {
            let _ = child.kill();
            panic!("the node did not stop in 30 s after SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let log = std::fs::read_to_string(&log).unwrap();
    let warnings: Vec<&str> = log
        .lines()
        .filter(|l| l.contains(" WARN ") || l.contains(" ERROR "))
        .collect();
    assert!(warnings.is_empty(), "the node warned at start:\n{log}");
}

/// A config-file node takes its catalogue snapshots on its own schedule
/// (`[catalogue] snapshot_every`, a short one here), and answers the
/// snapshot commands on its batch endpoint: list, take one by hand, and
/// ask a restore for its next start.
#[cfg(unix)]
#[test]
fn a_config_file_node_snapshots_its_catalogue_on_schedule_and_answers_the_commands() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let p = Place::new("snapshots");
    let root = p.0.join("library");
    let config = p.file(
        "node.toml",
        r#"
library_root = "library"

[catalogue]
snapshot_every = "2s"
snapshots_kept = 3
snapshots_kept_per_support = 2
"#,
    );
    let printed = node(&["--config", text(&config), "--print-config"]);
    let printed = String::from_utf8_lossy(&printed.stdout).into_owned();
    assert!(
        printed.contains("catalogue = snapshot_every=2s kept=3 kept_per_support=2  (file)"),
        "{printed}"
    );
    let batch = p.0.join("b.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_helios-node"))
        .arg("--config")
        .arg(&config)
        .arg("--batch-control")
        .arg(&batch)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert!(ready.starts_with("ready "), "{ready}");
    let file = root.join("library.helios");
    let dir = helios_vault_sqlite::snapshot::dir(&file);
    let call = |args: &[&str]| -> serde_json::Value {
        let out = Command::new(env!("CARGO_BIN_EXE_helios"))
            .arg("control")
            .arg("--socket")
            .arg(&batch)
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null)
    };

    // The schedule: a first snapshot soon after start, then more.
    let end = Instant::now() + Duration::from_secs(30);
    let taken = loop {
        let n = helios_vault_sqlite::snapshot::list_in(&dir).len();
        if n >= 2 {
            break n;
        }
        assert!(Instant::now() < end, "no scheduled snapshots in 30 s ({n})");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(taken >= 2);

    let listed = call(&["run", "library.catalogue.snapshots"]);
    assert_eq!(listed["ok"], true, "{listed}");
    let first = listed["snapshots"][0]["file"]
        .as_str()
        .unwrap_or_else(|| panic!("no snapshot listed: {listed}"))
        .to_string();
    let by_hand = call(&["run", "library.catalogue.snapshot"]);
    assert_eq!(by_hand["ok"], true, "{by_hand}");
    assert!(by_hand["path"].as_str().is_some(), "{by_hand}");
    let restore = call(&[
        "run",
        "library.catalogue.restore",
        &serde_json::json!({ "file": first }).to_string(),
    ]);
    assert_eq!(restore["ok"], true, "{restore}");
    assert!(helios_node_core::catalogue::pending_file(&file).is_file());
    let missing = call(&["run", "library.catalogue.restore", "{}"]);
    assert_eq!(missing["ok"], false, "{missing}");

    let _ = child.kill();
    let _ = child.wait();
    // Kept next to the catalogue: `snapshots_kept`, the oldest gone.
    assert!(helios_vault_sqlite::snapshot::list_in(&dir).len() <= 3);
}

/// The library root's three sources, in order: `--library-root`, then
/// `HELIOS_LIBRARY_ROOT`, then the config file's `library_root`; the
/// config file from `--config`, else `HELIOS_NODE_CONFIG`.
#[test]
fn each_source_sets_the_library_root_in_order() {
    let p = Place::new("root-sources");
    let config = p.file("node.toml", "library_root = \"from-file\"\n");
    let (flag, env_root) = (p.0.join("from-flag"), p.0.join("from-env"));
    let env_of = |vars: Vec<(&'static str, PathBuf)>| {
        move |name: &str| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.display().to_string())
        }
    };
    let resolve = |flags: &Flags, vars: Vec<(&'static str, PathBuf)>| {
        NodeConfig::resolve_with(flags, env_of(vars)).unwrap()
    };
    let with_config = Flags {
        config: Some(config.clone()),
        ..Flags::default()
    };
    // The file alone.
    let n = resolve(&with_config, vec![]);
    assert_eq!(n.library_root.value, Some(p.0.join("from-file")));
    assert_eq!(n.library_root.origin, Origin::File);
    // The environment wins over the file.
    let n = resolve(&with_config, vec![(ENV_LIBRARY_ROOT, env_root.clone())]);
    assert_eq!(n.library_root.value, Some(env_root.clone()));
    assert_eq!(n.library_root.origin, Origin::Env);
    // The flag wins over both.
    let with_flag = Flags {
        library_root: Some(flag.clone()),
        ..with_config.clone()
    };
    let n = resolve(&with_flag, vec![(ENV_LIBRARY_ROOT, env_root.clone())]);
    assert_eq!(n.library_root.value, Some(flag));
    assert_eq!(n.library_root.origin, Origin::Flag);
    // The config file named by the environment.
    let n = resolve(&Flags::default(), vec![(ENV_CONFIG, config.clone())]);
    assert_eq!(n.file.as_deref(), Some(config.as_path()));
    assert_eq!(n.file_origin, Origin::Env);
    assert_eq!(n.library_root.origin, Origin::File);
    // A node a client starts on its own socket ignores the environment.
    let client = Flags {
        listen: Some(text(&p.0.join("client.sock")).to_string()),
        ..Flags::default()
    };
    let n = resolve(&client, vec![(ENV_LIBRARY_ROOT, env_root)]);
    assert_eq!(n.library_root.value, None);
    assert!(!n.needs_root());
}

/// `--print-config` names where the root and the file came from.
#[test]
fn print_config_names_the_root_and_file_origins() {
    let p = Place::new("root-print");
    let root = p.0.join("library");
    let config = p.file("node.toml", "");
    let out = node_env(
        &["--print-config"],
        &[(ENV_CONFIG, &config), (ENV_LIBRARY_ROOT, &root)],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        line(&stdout, "library_root"),
        format!("library_root = {}  (env)", root.display())
    );
    assert_eq!(
        line(&stdout, "config"),
        format!("config = {}  (env)", config.display())
    );
    // With no root, the setup still prints, the root `(none)`.
    let out = node(&["--config", text(&config), "--print-config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        line(&stdout, "library_root"),
        "library_root = (none)  (default)"
    );
    assert_eq!(
        line(&stdout, "config"),
        format!("config = {}  (flag)", config.display())
    );
}

/// No source: the node refuses to start, and says what the root holds,
/// the three ways to set it and where to read more.
#[test]
fn no_library_root_is_refused_with_the_three_ways() {
    let p = Place::new("root-none");
    let config = p.file("node.toml", "");
    for args in [vec!["--config", text(&config)], vec![]] {
        let out = node(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        for needle in [
            "no library root",
            "catalogue",
            "previews",
            "identity (certificate and key)",
            "--library-root DIR",
            "HELIOS_LIBRARY_ROOT=DIR",
            "library_root = \"DIR\"",
            "docs/nas.md#choosing-the-library-root",
        ] {
            assert!(
                stderr.contains(needle),
                "{args:?}: no `{needle}` in {stderr}"
            );
        }
    }
}

/// The root's start-up checks: an empty or missing folder is a new node
/// (made), a root holding this node's vault is its own, a folder of
/// other things, another node's root or a desktop library is refused.
#[test]
fn the_library_root_is_empty_new_or_this_nodes_own() {
    let p = Place::new("root-checks");
    let check = |root: &Path, vault: Option<PathBuf>| {
        NodeConfig::resolve_with(
            &Flags {
                library_root: Some(root.to_path_buf()),
                vault,
                ..Flags::default()
            },
            |_| None,
        )
        .unwrap()
        .check_root()
    };
    // Missing: made.
    let missing = p.0.join("new-root");
    assert_eq!(check(&missing, None), Ok(Some(RootState::New)));
    assert!(missing.is_dir());
    // Empty, or holding only a volume's lost+found: new.
    let empty = p.dir("empty");
    assert_eq!(check(&empty, None), Ok(Some(RootState::New)));
    std::fs::create_dir(empty.join("lost+found")).unwrap();
    assert_eq!(check(&empty, None), Ok(Some(RootState::New)));
    // A folder of photos: refused.
    let photos = p.dir("photos");
    std::fs::write(photos.join("IMG_0001.JPG"), b"x").unwrap();
    let e = check(&photos, None).unwrap_err();
    assert!(
        e.contains("not empty and is not a Helios library root"),
        "{e}"
    );
    assert!(e.contains("IMG_0001.JPG"), "{e}");
    // This node's root: its vault there.
    let own = p.dir("own");
    std::fs::write(own.join("library.helios"), b"").unwrap();
    assert_eq!(check(&own, None), Ok(Some(RootState::Own)));
    // Another node's root: a vault there, this node opening another one.
    let e = check(&own, Some(p.0.join("elsewhere.helios"))).unwrap_err();
    assert!(e.contains("another node's root"), "{e}");
    // A desktop library's folder.
    let desktop = p.dir("desktop");
    std::fs::write(desktop.join("library.db"), b"").unwrap();
    let e = check(&desktop, None).unwrap_err();
    assert!(e.contains("desktop library"), "{e}");
}

/// A foreign folder stops the node itself, with a non-zero exit.
#[test]
fn a_foreign_folder_stops_the_node() {
    let p = Place::new("root-foreign");
    let root = p.dir("photos");
    std::fs::write(root.join("holiday.jpg"), b"x").unwrap();
    let out = node_env(&[], &[(ENV_LIBRARY_ROOT, &root)]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("is not a Helios library root"), "{stderr}");
}

/// A root the node's user cannot write is refused with the reason.
#[cfg(unix)]
#[test]
fn a_read_only_root_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let p = Place::new("root-readonly");
    let root = p.dir("locked");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root (uid 0) writes anywhere: nothing to check then.
    let probe = root.join("probe");
    if std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(&probe);
        return;
    }
    let e = NodeConfig::resolve_with(
        &Flags {
            library_root: Some(root.clone()),
            ..Flags::default()
        },
        |_| None,
    )
    .unwrap()
    .check_root()
    .unwrap_err();
    assert!(e.contains("is not writable"), "{e}");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `[lan] discovery` is on by default; `false` turns the LAN announce
/// off, and `--print-config` says so.
#[test]
fn lan_discovery_is_on_by_default_and_the_file_turns_it_off() {
    let p = Place::new("lan");
    let resolve = |text: &str| {
        let config = p.file("node.toml", text);
        NodeConfig::resolve_with(
            &Flags {
                config: Some(config),
                ..Flags::default()
            },
            |_| None,
        )
        .unwrap()
    };
    // The environment is left out here (`|_| None`), as a service
    // started outside cargo has it.
    let n = resolve("library_root = \"lib\"\n");
    assert!(n.lan_discovery.value);
    assert_eq!(n.lan_discovery.origin, Origin::Default);
    assert!(!n.print(&[]).contains("lan.discovery"));
    let n = resolve("library_root = \"lib\"\n[lan]\ndiscovery = false\n");
    assert!(!n.lan_discovery.value);
    assert_eq!(n.lan_discovery.origin, Origin::File);
    assert!(n.print(&[]).contains("lan.discovery = off  (file)"));
    // With it off, nothing is announced nor browsed.
    let plan = helios_node_core::lan::Plan::of(n.lan_discovery.value, Some(7879));
    assert_eq!(plan, helios_node_core::lan::Plan::Off);
}

/// Guard: a node a test starts announces nothing on the real LAN. Cargo
/// gives every process it runs `HELIOS_LAN_DISCOVERY=off`
/// (`.cargo/config.toml`), the node it spawns inherits it, and the node
/// resolves discovery off, so it starts no mDNS daemon.
#[test]
fn a_default_test_node_starts_no_mdns_daemon() {
    let lan_env = helios_node_core::lan::ENV;
    assert!(
        helios_node_core::lan::env_says_off(std::env::var(lan_env).ok().as_deref()),
        "{lan_env} must be off in test processes (.cargo/config.toml [env])"
    );
    let p = Place::new("lan-guard");
    let config = p.file("node.toml", "library_root = \"lib\"\n");
    let out = node(&["--config", text(&config), "--print-config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(line(&stdout, "lan.discovery"), "lan.discovery = off  (env)");
    // Even a config that turns it on is overridden.
    let config = p.file(
        "on.toml",
        "library_root = \"lib\"\n[lan]\ndiscovery = true\n",
    );
    let out = node(&["--config", text(&config), "--print-config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(line(&stdout, "lan.discovery"), "lan.discovery = off  (env)");
}

/// `[power] aware` is off by default; on, with its window read (the
/// nightly one when not given); a bad window is refused.
#[test]
fn the_power_aware_mode_is_off_by_default_and_read_from_the_file() {
    use helios_node_core::power_aware::Window;
    let p = Place::new("power-aware");
    let with = |name: &str, text: &str| Flags {
        config: Some(p.file(name, text)),
        ..Flags::default()
    };
    let none = NodeConfig::resolve(&with("none.toml", "")).unwrap();
    assert!(!none.power_aware.value.enabled, "off by default");
    let on = NodeConfig::resolve(&with("on.toml", "[power]\naware = true\n")).unwrap();
    assert!(on.power_aware.value.enabled);
    assert_eq!(on.power_aware.value.window, Window::default(), "nightly");
    assert!(
        on.print(&[])
            .contains("power.aware = on window=02:00-05:00  (file)"),
        "{}",
        on.print(&[])
    );
    let windowed = NodeConfig::resolve(&with(
        "window.toml",
        "[power]\naware = true\nwindow = \"23:00-01:30\"\n",
    ))
    .unwrap();
    assert_eq!(windowed.power_aware.value.window.to_string(), "23:00-01:30");
    let bad = NodeConfig::resolve(&with("bad.toml", "[power]\nwindow = \"later\"\n"));
    assert!(bad.unwrap_err().contains("[power] window"));
}
