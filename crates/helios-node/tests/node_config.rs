//! `helios-node --config node.toml`: a headless node set up from one
//! file, with matching flags. A flag wins over the file, the file over
//! the defaults; `--print-config` says where each value came from; a bad
//! setup is refused with a clear message; the first run creates the vault
//! under the library root; a support reaches the volume list with its
//! role, its terms recorded.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use common::disk;

use helios_node::node_config::{Flags, Folder, NodeConfig, Support, SupportRole, seed_supports};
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
    Command::new(env!("CARGO_BIN_EXE_helios-node"))
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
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

[[supports]]
path = "backup"
role = "archive"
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
    assert_eq!(line(&stdout, "folders"), "folders = 1  (file)");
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
    // The supports, the settings table and `--set`, each with its origin.
    assert_eq!(line(&stdout, "supports"), "supports = 1  (file)");
    assert!(
        stdout.contains(&format!(
            "  {} role=archive quota=2000000000000 class=protected",
            backup.display()
        )),
        "{stdout}"
    );
    assert!(stdout.contains("settings  (file)"), "{stdout}");
    assert!(stdout.contains("system.scheduler.workers"), "{stdout}");
    assert!(
        stdout.contains("set system.ai.calls = 3  (flag)"),
        "{stdout}"
    );

    // A support flag replaces the file's list.
    let out = node(&[
        "--config",
        text(&config),
        "--support",
        &format!("{},role=backup,preferred", in_file.display()),
        "--print-config",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(line(&stdout, "supports"), "supports = 1  (flag)");
    assert!(
        stdout.contains(&format!(
            "  {} role=backup class=normal preferred",
            in_file.display()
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
    refused(
        "[[supports]]\npath = \"root\"\nrole = \"scratch\"\n",
        "unknown support role `scratch`",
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
        "a declared folder is read only",
    );
    refused(
        "map_dirs = [\"root\"]\n[[supports]]\npath = \"root\"\n",
        "a declared folder is read only",
    );
    // A flag is checked the same way.
    let out = node(&["--support", "/x,quota=2XB", "--print-config"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("bad quota `2XB`"));
    let _ = root;
}

/// The first run makes the library root and the vault under it, seeds
/// the support with its role and terms, and keeps the auto-import folder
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
    assert_eq!(seeded.roles, [Role::Backup].into());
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

/// A support reaches the volume list with its role: a detected volume
/// mounted at its path takes it, another path is added as a folder of the
/// volume holding it, on that volume's drive; both seeded in the vault
/// once, the vault the reference after.
#[test]
fn a_support_reaches_the_volume_list_with_its_role() {
    let p = Place::new("volumes");
    let usb = p.0.join("usb");
    let mut nas = disk("uuid:nas", &p.0.join("nas"), &[]);
    nas.drive = Some("md0".into());
    let detected: Vec<Volume> = vec![disk("uuid:usb", &usb, &[]), nas];
    let folder = p.dir("nas/helios");
    let flags = Flags {
        supports: vec![
            Support::parse_flag(&format!("{},role=archive,class=unsafe", usb.display())).unwrap(),
            Support::parse_flag(&format!("{},quota=2TB,class=protected", folder.display()))
                .unwrap(),
        ],
        ..Flags::default()
    };
    let setup = NodeConfig::resolve(&flags).unwrap();
    setup.validate().unwrap();
    assert_eq!(setup.supports.value[1].role, SupportRole::Backup);
    let volumes = setup.volumes(Arc::new(detected));
    let all = volumes.volumes();
    assert_eq!(all.len(), 3, "{all:?}");
    let usb_volume = all.iter().find(|v| v.id.as_str() == "uuid:usb").unwrap();
    assert_eq!(usb_volume.roles, [Role::Archive].into());
    let added = all
        .iter()
        .find(|v| v.mount.as_deref() == Some(folder.as_path()))
        .unwrap();
    assert_eq!(added.id.as_str(), "folder:uuid:nas:helios");
    assert_eq!(added.roles, [Role::Backup].into());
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
    seed_supports(&vault, &*volumes, &setup.supports.value, 10).unwrap();
    let merged = registry::merged(&vault, &volumes.volumes()).unwrap();
    let roles = |id: &str| {
        merged
            .iter()
            .find(|v| v.id.as_str() == id)
            .map(|v| (v.roles.clone(), v.online()))
    };
    assert_eq!(roles("uuid:usb"), Some(([Role::Archive].into(), true)));
    assert_eq!(
        roles("folder:uuid:nas:helios"),
        Some(([Role::Backup].into(), true))
    );

    // Seeded once: what the user set since (the Storage page) stays.
    let mut edited = merged
        .iter()
        .find(|v| v.id.as_str() == "uuid:usb")
        .unwrap()
        .clone();
    edited.roles = [Role::Backup].into();
    registry::save(&vault, &edited).unwrap();
    seed_supports(&vault, &*volumes, &setup.supports.value, 20).unwrap();
    let again = registry::known(&vault).unwrap();
    let usb_again = again.iter().find(|v| v.id.as_str() == "uuid:usb").unwrap();
    assert_eq!(usb_again.roles, [Role::Backup].into());
    // Helios never writes under a mapped folder.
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
