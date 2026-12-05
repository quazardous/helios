//! `cargo xtask install-dev`: installs a dev build of Helios for the
//! current user, as "Helios Dev", outside the checkout, so cleaning
//! `target/` never breaks it. Two ways:
//!
//! - **The Flatpak** (the default): the bench box's latest `flatpak-devel`
//!   bundle of a branch (`next` by default, `--branch B`), or a bundle file
//!   (`--bundle FILE`), the app `io.github.quazardous.Helios.Devel`, with
//!   its own data in `~/.var/app/<id>`. The box's bundle is checked against
//!   the SHA-256 the job wrote, then installed with `flatpak install --user
//!   --reinstall` (Flathub added as a user remote for its runtime when
//!   missing). The `HELIOS_*` variables of
//!   `${XDG_CONFIG_HOME:-~/.config}/environment.d/helios.conf` (the Google
//!   OAuth client) are given to the app with `flatpak override --user
//!   --env`; their values are never printed.
//! - **The home folder** (`--home`, and always `--local` and `--from DIR`):
//!   the box's latest `build-gui` of a branch, or this checkout's own built
//!   binaries (the newer of `target/release` and `target/debug`), or a
//!   folder of `build-gui` outputs (what `cargo xtask gate` brings back),
//!   copied into `${XDG_DATA_HOME:-~/.local/share}/helios-dev/<version>/`,
//!   `<version>` being the program's own full version
//!   (`0.79.1-dev.4+1a2b3c4d`): `helios-gui`, the `helios` command line when
//!   there is one, and the programs of the plugins Helios ships beside it,
//!   where Helios looks for them. A `current` link points at it, the
//!   "Helios Dev (home)" launcher starts `current/helios-gui`, and the five
//!   latest installs are kept (`--keep N`, or `HELIOS_DEV_KEEP`); `--use
//!   VERSION` points `current` and the launcher back at a kept one.
//!   The launcher gives the program **its own data**: it runs on the
//!   `dev-home` profile (`--profile dev-home`, see `docs/profiles.md`),
//!   whose four folders are links to `helios-dev/home/{config,data,state,
//!   cache}` (the data installs from before profiles wrote stays in use),
//!   and `XDG_PICTURES_DIR` points at `helios-dev/home/Pictures`; a program
//!   older than profiles (`--use VERSION`) gets the five `XDG_*` variables
//!   pointing there instead. It never opens the real library, settings,
//!   caches or logs, and `--new-instance` keeps it from handing over to a
//!   released Helios already running. The
//!   rest of the session's environment (the Google OAuth `HELIOS_*`
//!   variables of `environment.d`) passes through as it is.
//!
//! The program is never started: its version is read from its bytes, or,
//! for a release build that carries no commit, from `helios-gui --version`,
//! which prints and exits before any window.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::SystemTime;

use crate::remote::Bench;

pub const USAGE: &str = "install-dev [--branch BRANCH | --bundle FILE] | install-dev --home [--branch BRANCH] [--keep N] | install-dev [--home] --local [--keep N] | install-dev [--home] --from DIR [--keep N] | install-dev --home --use VERSION | install-dev [--home] --list | install-dev --uninstall [--home]";

/// The desktop's application id, shared with `packaging/linux/install.sh`.
const APP_ID: &str = "io.github.quazardous.Helios";
/// The development Flatpak's id (packaging/flatpak/build.sh).
const DEVEL_ID: &str = "io.github.quazardous.Helios.Devel";
/// The bench box's job that builds it, and its outputs.
const DEVEL_JOB: &str = "flatpak-devel";
const BUNDLE: &str = "helios-devel.flatpak";
const FLATHUB: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";
/// How many home installs stay, unless `--keep N` or `HELIOS_DEV_KEEP`
/// says otherwise.
const KEEP: usize = 5;
/// The variable that sets it for every install.
const KEEP_VAR: &str = "HELIOS_DEV_KEEP";
/// The home install's own data, beside its versions in `helios-dev/`.
const HOME_DATA: &str = "home";
const ICON_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];

enum Source {
    Box(String),
    Local,
    /// A folder holding a `build-gui` job's outputs (the gate's desktop build).
    From(PathBuf),
}

enum Flatpak {
    Box(String),
    File(PathBuf),
}

pub fn run(root: &Path, args: &[&str]) -> Option<ExitCode> {
    let (home, rest): (bool, Vec<&str>) = match args {
        ["--home", rest @ ..] => (true, rest.to_vec()),
        _ => (false, args.to_vec()),
    };
    let (keep, rest) = match split_keep(&rest) {
        Ok(Some((n, rest))) => (n, rest),
        Ok(None) => (env_keep(), rest),
        Err(e) => {
            eprintln!("install-dev: {e}");
            return Some(ExitCode::FAILURE);
        }
    };
    let action = match (home, rest.as_slice()) {
        (false, []) => Action::Flatpak(Flatpak::Box("next".into())),
        (false, ["--branch", b]) => Action::Flatpak(Flatpak::Box((*b).to_string())),
        (false, ["--bundle", f]) => Action::Flatpak(Flatpak::File(PathBuf::from(f))),
        (true, []) => Action::Install(Source::Box("next".into())),
        (true, ["--branch", b]) => Action::Install(Source::Box((*b).to_string())),
        (_, ["--local"]) => Action::Install(Source::Local),
        (_, ["--from", dir]) => Action::Install(Source::From(PathBuf::from(dir))),
        (_, ["--list"]) => Action::List,
        (true, ["--use", version]) => Action::Use((*version).to_string()),
        (false, ["--uninstall"]) => Action::UninstallFlatpak,
        (false, ["--uninstall", "--home"]) | (true, ["--uninstall"]) => Action::Uninstall,
        _ => return None,
    };
    let Some(data) = data_dir() else {
        eprintln!("install-dev: neither XDG_DATA_HOME nor HOME is set");
        return Some(ExitCode::FAILURE);
    };
    let result = match action {
        Action::Flatpak(source) => install_flatpak(root, &data, &source),
        Action::Install(source) => install(root, &data, &source, keep),
        Action::Use(version) => use_version(root, &data, &version),
        Action::List => {
            print!("{}", list(&data.join("helios-dev")));
            if let Some(v) = flatpak_version() {
                println!("flatpak {DEVEL_ID} {v}");
            }
            Ok(())
        }
        Action::Uninstall => uninstall(&data),
        Action::UninstallFlatpak => uninstall_flatpak(),
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("install-dev: {e}");
            ExitCode::FAILURE
        }
    })
}

enum Action {
    Flatpak(Flatpak),
    Install(Source),
    Use(String),
    List,
    Uninstall,
    UninstallFlatpak,
}

/// Takes `--keep N` out of `args`: `None` when it is not there, an error
/// when N is not a count of one or more.
fn split_keep<'a>(args: &[&'a str]) -> Result<Option<(usize, Vec<&'a str>)>, String> {
    let Some(at) = args.iter().position(|a| *a == "--keep") else {
        return Ok(None);
    };
    let n = args
        .get(at + 1)
        .and_then(|n| parse_keep(n))
        .ok_or("--keep wants a count of one or more")?;
    let mut rest = args.to_vec();
    rest.drain(at..at + 2);
    Ok(Some((n, rest)))
}

fn parse_keep(n: &str) -> Option<usize> {
    n.trim().parse().ok().filter(|n| *n > 0)
}

/// `HELIOS_DEV_KEEP`, else [`KEEP`]; a wrong value is said and ignored.
fn env_keep() -> usize {
    match std::env::var(KEEP_VAR) {
        Ok(v) => parse_keep(&v).unwrap_or_else(|| {
            eprintln!("note: {KEEP_VAR}={v} is not a count of one or more: keeping {KEEP}");
            KEEP
        }),
        Err(_) => KEEP,
    }
}

fn data_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

/// The home folder install's launcher. Not `<DEVEL_ID>.desktop`, the
/// Flatpak's own: one in `~/.local/share/applications` would hide it.
fn launcher_path(data: &Path) -> PathBuf {
    data.join("applications")
        .join(format!("{APP_ID}.DevelHome.desktop"))
}

/// Where the home install's launcher was before the Flatpak came.
fn old_launcher_path(data: &Path) -> PathBuf {
    data.join("applications")
        .join(format!("{DEVEL_ID}.desktop"))
}

/// Moves the home install's launcher from the Flatpak's file name to its
/// own, as it is (a launcher edited by hand stays as edited), its name
/// marked "(home)": the Flatpak's launcher shows beside it.
fn move_old_launcher(data: &Path) {
    let old = old_launcher_path(data);
    let Ok(text) = std::fs::read_to_string(&old) else {
        return;
    };
    let renamed: String = text
        .lines()
        .map(|l| match l.strip_prefix("Name=Helios Dev") {
            Some(rest) if !rest.starts_with(" (home)") => format!("Name=Helios Dev (home){rest}\n"),
            _ => format!("{l}\n"),
        })
        .collect();
    if std::fs::write(launcher_path(data), renamed).is_ok() && std::fs::remove_file(&old).is_ok() {
        println!(
            "the home folder's launcher is now {} (\"Helios Dev (home)\")",
            launcher_path(data).display()
        );
    }
}

/// The plugins' programs Helios ships, as `crates/helios-plugin/src/bundled.rs`
/// lists them (`program: "helios-..."`).
fn plugin_programs(root: &Path) -> Vec<String> {
    let bundled = std::fs::read_to_string(root.join("crates/helios-plugin/src/bundled.rs"))
        .unwrap_or_default();
    bundled
        .lines()
        .filter_map(|l| l.trim().strip_prefix("program: \""))
        .filter_map(|l| l.split('"').next())
        .map(str::to_string)
        .collect()
}

fn install(root: &Path, data: &Path, source: &Source, keep: usize) -> Result<(), String> {
    let base = data.join("helios-dev");
    std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let staging = base.join(".incoming");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let got = match source {
        Source::Box(branch) => fetch_box(root, branch, &staging),
        Source::Local => copy_local(root, &staging),
        Source::From(from) => copy_from(from, &staging),
    };
    let commit = match got {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let gui = staging.join("helios-gui");
    let version = read_version(&gui).ok_or("cannot read the version of the fetched helios-gui")?;
    let name = folder_name(&version, commit.as_deref());
    let dest = base.join(&name);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&staging, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    point_current(&base, &name)?;
    write_launcher(root, data, &name)?;
    let removed = prune(&base, keep)?;
    println!("installed Helios Dev {version} in {}", dest.display());
    println!(
        "its own data: {} (never the real library)",
        base.join(HOME_DATA).display()
    );
    for r in removed {
        println!("removed the older {r}");
    }
    Ok(())
}

/// Points `current` and the launcher at a kept install: its folder's name,
/// or a part of it only one install has (its commit).
fn use_version(root: &Path, data: &Path, wanted: &str) -> Result<(), String> {
    let base = data.join("helios-dev");
    let names: Vec<String> = installed(&base).into_iter().map(|(n, _)| n).collect();
    let name = pick(&names, wanted)?;
    point_current(&base, &name)?;
    write_launcher(root, data, &name)?;
    println!("Helios Dev (home) now starts {name}");
    Ok(())
}

/// The install `wanted` names: the one so named, else the only one whose
/// name holds it.
fn pick(names: &[String], wanted: &str) -> Result<String, String> {
    if let Some(n) = names.iter().find(|n| *n == wanted) {
        return Ok(n.clone());
    }
    let found: Vec<&String> = names.iter().filter(|n| n.contains(wanted)).collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!(
            "no kept install matches {wanted} (`cargo xtask install-dev --list`)"
        )),
        many => Err(format!(
            "{wanted} matches {}: say more",
            many.iter()
                .map(|n| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The folder of a version: the version itself when it names its commit
/// (`0.79.1-dev.4+1a2b3c4d`), else with the commit added when known.
fn folder_name(version: &str, commit: Option<&str>) -> String {
    match commit {
        Some(c) if !version.contains('+') && !c.is_empty() => format!("{version}+{c}"),
        _ => version.to_string(),
    }
}

/// The commit a dev version was built from (`…+1a2b3c4d`).
fn version_commit(version: &str) -> Option<&str> {
    version.split_once('+').map(|(_, c)| c)
}

/// The version `helios-gui` carries: a `X.Y.Z-dev.N+<hash>` found in its
/// bytes, else what `--version` prints (a release build).
fn read_version(gui: &Path) -> Option<String> {
    let bytes = std::fs::read(gui).ok()?;
    if let Some(v) = find_dev_version(&bytes) {
        return Some(v);
    }
    let out = Command::new(gui)
        .arg("--version")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace().nth(1).map(str::to_string)
}

/// The first `X.Y.Z-dev.N+<hex, 7 or more>` in `bytes`.
fn find_dev_version(bytes: &[u8]) -> Option<String> {
    const MARK: &[u8] = b"-dev.";
    let mut from = 0;
    while let Some(at) = bytes[from..].windows(MARK.len()).position(|w| w == MARK) {
        let at = from + at;
        from = at + 1;
        // back over `X.Y.Z`
        let mut start = at;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        let head = std::str::from_utf8(&bytes[start..at]).ok()?;
        let nums: Vec<&str> = head.split('.').collect();
        if nums.len() != 3 || nums.iter().any(|n| n.is_empty()) {
            continue;
        }
        let mut end = at + MARK.len();
        let count_start = end;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == count_start || bytes.get(end) != Some(&b'+') {
            continue;
        }
        end += 1;
        let hash_start = end;
        while end < bytes.len() && matches!(bytes[end], b'0'..=b'9' | b'a'..=b'f') {
            end += 1;
        }
        if end - hash_start < 7 {
            continue;
        }
        return std::str::from_utf8(&bytes[start..end])
            .ok()
            .map(str::to_string);
    }
    None
}

/// Fetches the box's latest `build-gui` of `branch` into `dir`; says when
/// it is not the branch's head and how to queue a fresh one.
fn fetch_box(root: &Path, branch: &str, dir: &Path) -> Result<Option<String>, String> {
    let bench = Bench::configure(root)?;
    let queue = format!("cargo xtask bench-remote build-gui branch={branch}");
    let fetch = |output: &str, file: &str| -> bool {
        let Ok(mut ssh) = bench
            .ssh(
                10,
                &[
                    "fetch",
                    "latest",
                    "build-gui",
                    &format!("branch={branch}"),
                    output,
                ],
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let extracted = Command::new("tar")
            .arg("-x")
            .arg("-C")
            .arg(dir)
            .arg(file)
            .stdin(ssh.stdout.take().expect("piped"))
            .stderr(Stdio::null())
            .status();
        let fetched = ssh.wait().is_ok_and(|s| s.success());
        fetched && extracted.is_ok_and(|s| s.success()) && dir.join(file).is_file()
    };
    if !fetch("gui", "helios-gui") {
        return Err(format!(
            "the box has no build-gui of {branch} to fetch; queue one with `{queue}`"
        ));
    }
    for program in plugin_programs(root) {
        let output = program.strip_prefix("helios-").unwrap_or(&program);
        if !fetch(output, &program) {
            eprintln!("note: the box's build has no {program}: its plugin stays off");
        }
    }
    // is it the branch's head?
    let _ = Command::new("git")
        .args(["fetch", "-q", "origin", branch])
        .current_dir(root)
        .status();
    let head = Command::new("git")
        .args(["rev-parse", &format!("origin/{branch}")])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let built = find_dev_version(&std::fs::read(dir.join("helios-gui")).unwrap_or_default());
    if let (Some(head), Some(built)) = (head, built.as_deref().and_then(version_commit))
        && !head.starts_with(built)
    {
        eprintln!(
            "note: the box's latest build of {branch} is {built}, not its head {}; queue a fresh one with `{queue}`",
            &head[..8.min(head.len())]
        );
    }
    Ok(None)
}

/// Copies this checkout's built binaries (the newer of release and debug)
/// into `dir`; returns the checkout's commit.
fn copy_local(root: &Path, dir: &Path) -> Result<Option<String>, String> {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map_or_else(|| root.join("target"), |t| root.join(t));
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let profile = ["release", "debug"]
        .iter()
        .map(|p| target.join(p))
        .filter(|p| p.join("helios-gui").is_file())
        .max_by_key(|p| modified(&p.join("helios-gui")))
        .ok_or_else(|| {
            format!(
                "no helios-gui built in {} (cargo build -p helios-gui)",
                target.display()
            )
        })?;
    let mut programs = vec!["helios-gui".to_string(), "helios".to_string()];
    programs.extend(plugin_programs(root));
    for program in programs {
        let from = profile.join(&program);
        if from.is_file() {
            std::fs::copy(&from, dir.join(&program))
                .map_err(|e| format!("{}: {e}", from.display()))?;
        } else if program != "helios" {
            eprintln!("note: no {program} in {}", profile.display());
        }
    }
    let commit = Command::new("git")
        .args(["rev-parse", "--short=8", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    Ok(commit)
}

/// Copies a `build-gui` job's outputs (`helios-gui`, the plugins' programs,
/// `commit.txt`) from `from` into `dir`; returns their commit.
fn copy_from(from: &Path, dir: &Path) -> Result<Option<String>, String> {
    if !from.join("helios-gui").is_file() {
        return Err(format!("no helios-gui in {}", from.display()));
    }
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let program = name.to_string_lossy();
        if path.is_file() && program != "commit.txt" && !program.contains('.') {
            std::fs::copy(&path, dir.join(&name))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(std::fs::read_to_string(from.join("commit.txt"))
        .ok()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty()))
}

/// Moves `base/current` to `name`, in one rename.
fn point_current(base: &Path, name: &str) -> Result<(), String> {
    let tmp = base.join(".current.new");
    let _ = std::fs::remove_file(&tmp);
    #[cfg(unix)]
    std::os::unix::fs::symlink(name, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(name, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, base.join("current")).map_err(|e| format!("current: {e}"))
}

fn current(base: &Path) -> Option<String> {
    std::fs::read_link(base.join("current"))
        .ok()
        .and_then(|t| t.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// The installed versions, oldest first.
fn installed(base: &Path) -> Vec<(String, SystemTime)> {
    let mut all: Vec<(String, SystemTime)> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        // a version holds its program; `home/` (the data) and the
        // staging folder do not count
        .filter(|n| !n.starts_with('.') && n != HOME_DATA)
        .filter(|n| base.join(n).join("helios-gui").is_file())
        .map(|n| {
            let at = std::fs::metadata(base.join(&n))
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (n, at)
        })
        .collect();
    all.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    all
}

/// What goes beyond the `keep` installs that stay (oldest first): the
/// current one, whatever its age, and the latest others.
fn to_prune(installed: &[(String, SystemTime)], current: Option<&str>, keep: usize) -> Vec<String> {
    let others: Vec<&String> = installed
        .iter()
        .map(|(n, _)| n)
        .filter(|n| Some(n.as_str()) != current)
        .collect();
    let room = if others.len() < installed.len() {
        keep.saturating_sub(1)
    } else {
        keep
    };
    let mut out: Vec<String> = others
        .iter()
        .take(others.len().saturating_sub(room))
        .map(|n| (*n).clone())
        .collect();
    out.sort();
    out
}

fn prune(base: &Path, keep: usize) -> Result<Vec<String>, String> {
    let gone = to_prune(&installed(base), current(base).as_deref(), keep);
    for name in &gone {
        let dir = base.join(name);
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(gone)
}

fn list(base: &Path) -> String {
    let current = current(base);
    let all = installed(base);
    if all.is_empty() {
        return "no dev build installed\n".into();
    }
    let mut out = String::new();
    for (n, _) in all.iter().rev() {
        let mark = if Some(n) == current.as_ref() {
            "* "
        } else {
            "  "
        };
        out.push_str(mark);
        out.push_str(n);
        out.push('\n');
    }
    out
}

/// The variables that give the home install its own data, all under
/// `home` (`helios-dev/home`): every folder Helios reads them for (its
/// library, settings, caches, logs, and where a new library is offered).
fn home_environment(home: &Path) -> [(&'static str, PathBuf); 5] {
    [
        ("XDG_DATA_HOME", home.join("data")),
        ("XDG_CONFIG_HOME", home.join("config")),
        ("XDG_CACHE_HOME", home.join("cache")),
        ("XDG_STATE_HOME", home.join("state")),
        ("XDG_PICTURES_DIR", home.join("Pictures")),
    ]
}

/// The profile the home install runs on (`helios-gui --profile`).
const PROFILE: &str = "dev-home";

/// A string only a `helios-gui` that knows `--profile` carries: an older
/// one ignores the flag and would open the real data, so its launcher
/// keeps the variables instead ([`desktop_file`]). Read from the bytes,
/// never by starting the program.
const PROFILE_MARK: &[u8] = b"HELIOS_PROFILE_BASE_";

/// Whether the program `gui` knows `--profile` ([`PROFILE_MARK`]).
fn knows_profiles(gui: &Path) -> bool {
    std::fs::read(gui)
        .is_ok_and(|bytes| bytes.windows(PROFILE_MARK.len()).any(|w| w == PROFILE_MARK))
}

/// The four folders of the home install's data, each with the XDG
/// variable it stood for and that variable's default under `HOME`.
const HOME_KINDS: [(&str, &str, &str); 4] = [
    ("XDG_CONFIG_HOME", ".config", "config"),
    ("XDG_DATA_HOME", ".local/share", "data"),
    ("XDG_STATE_HOME", ".local/state", "state"),
    ("XDG_CACHE_HOME", ".cache", "cache"),
];

/// Where `helios-gui --profile dev-home` keeps each kind of folder (its
/// `data_profile` module: `<xdg>/helios-profiles/dev-home`), each paired
/// with the home install's folder of that kind (`home/config`, ...), from
/// the environment `env` gives.
fn profile_links(home: &Path, env: impl Fn(&str) -> Option<String>) -> Vec<(PathBuf, PathBuf)> {
    HOME_KINDS
        .iter()
        .filter_map(|(var, under_home, kind)| {
            let root = env(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    env("HOME")
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute())
                        .map(|h| h.join(under_home))
                })?;
            Some((root.join("helios-profiles").join(PROFILE), home.join(kind)))
        })
        .collect()
}

/// Keeps the home install's data where it was: each folder of the
/// `dev-home` profile is a link to the home install's folder of its kind
/// (`~/.config/helios-profiles/dev-home` -> `helios-dev/home/config`), so
/// the data an install from before profiles wrote stays in use, and an
/// older install switched back to (`--use`) shares it. Nothing moves; a
/// place already taken is left as it is, said.
#[cfg(unix)]
fn link_profile(home: &Path) {
    for (link, target) in profile_links(home, |n| std::env::var(n).ok()) {
        if std::fs::symlink_metadata(&link).is_ok() {
            if std::fs::read_link(&link).ok().as_deref() != Some(target.as_path()) {
                println!(
                    "note: {} exists and is not a link to {}: the dev-home profile uses it as it is",
                    link.display(),
                    target.display()
                );
            }
            continue;
        }
        let made = link
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::os::unix::fs::symlink(&target, &link));
        if let Err(e) = made {
            eprintln!("note: {}: {e}", link.display());
        }
    }
}

#[cfg(not(unix))]
fn link_profile(_: &Path) {}

/// One argument of a launcher's `Exec=` line, quoted as the desktop entry
/// specification says (`"`, `` ` ``, `$` and `\` escaped).
fn exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The "Helios Dev" launcher, from the released one: its name with the
/// version, starting `exec` through `env` with the home install's own
/// folders and `--new-instance`, and opening no files by type. A program
/// that knows profiles (`profile`) gets `--profile dev-home` and only
/// `XDG_PICTURES_DIR` (where a new library is offered); an older one the
/// five variables.
fn desktop_file(template: &str, version: &str, exec: &Path, home: &Path, profile: bool) -> String {
    let mut out = String::new();
    for line in template.lines() {
        if line.starts_with("MimeType=") {
            continue;
        }
        let line = if line.starts_with("Name=") {
            format!("Name=Helios Dev (home) {version}")
        } else if line.starts_with("Comment=") {
            "Comment=A development build of Helios".to_string()
        } else if let Some(rest) = line.strip_prefix("Exec=helios-gui") {
            let mut exec_line = String::from("Exec=env");
            for (k, v) in home_environment(home) {
                if profile && k != "XDG_PICTURES_DIR" {
                    continue;
                }
                exec_line.push(' ');
                exec_line.push_str(&exec_arg(&format!("{k}={}", v.display())));
            }
            exec_line.push(' ');
            exec_line.push_str(&exec_arg(&exec.display().to_string()));
            if profile {
                exec_line.push_str(" --profile ");
                exec_line.push_str(PROFILE);
            }
            exec_line.push_str(" --new-instance");
            exec_line.push_str(rest);
            exec_line
        } else {
            line.to_string()
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn write_launcher(root: &Path, data: &Path, version: &str) -> Result<(), String> {
    let linux = root.join("packaging/linux");
    let template = std::fs::read_to_string(linux.join(format!("{APP_ID}.desktop")))
        .map_err(|e| format!("the desktop file template: {e}"))?;
    let exec = data.join("helios-dev/current/helios-gui");
    let home = data.join("helios-dev").join(HOME_DATA);
    for (_, dir) in home_environment(&home) {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    link_profile(&home);
    let profile = knows_profiles(&data.join("helios-dev").join(version).join("helios-gui"));
    move_old_launcher(data);
    let launcher = launcher_path(data);
    let apps = launcher.parent().expect("in applications/");
    std::fs::create_dir_all(apps).map_err(|e| format!("{}: {e}", apps.display()))?;
    std::fs::write(
        &launcher,
        desktop_file(&template, version, &exec, &home, profile),
    )
    .map_err(|e| format!("{}: {e}", launcher.display()))?;
    // the icons, shared with the released launcher
    let icons = data.join("icons/hicolor");
    let mut copies = vec![(
        linux.join(format!("icons/{APP_ID}.svg")),
        icons.join(format!("scalable/apps/{APP_ID}.svg")),
    )];
    for n in ICON_SIZES {
        copies.push((
            linux.join(format!("icons/{APP_ID}-{n}.png")),
            icons.join(format!("{n}x{n}/apps/{APP_ID}.png")),
        ));
    }
    for (from, to) in copies {
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::copy(&from, &to) {
            eprintln!("note: icon {}: {e}", from.display());
        }
    }
    refresh_caches(data);
    Ok(())
}

fn refresh_caches(data: &Path) {
    let quiet = |cmd: &mut Command| {
        let _ = cmd.stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    quiet(
        Command::new("gtk-update-icon-cache")
            .args(["-q", "-t"])
            .arg(data.join("icons/hicolor")),
    );
    quiet(
        Command::new("update-desktop-database")
            .arg("-q")
            .arg(data.join("applications")),
    );
}

fn uninstall(data: &Path) -> Result<(), String> {
    move_old_launcher(data);
    let launcher = launcher_path(data);
    let _ = std::fs::remove_file(&launcher);
    let base = data.join("helios-dev");
    let _ = std::fs::remove_file(base.join("current"));
    let _ = std::fs::remove_dir_all(base.join(".incoming"));
    for (name, _) in installed(&base) {
        let dir = base.join(&name);
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    refresh_caches(data);
    println!(
        "removed the Helios Dev (home) launcher and its installs in {} (its data in {} stays)",
        base.display(),
        base.join(HOME_DATA).display()
    );
    Ok(())
}

/// Installs the development Flatpak for the user: the box's latest
/// `flatpak-devel` bundle of a branch, checked against its SHA-256, or a
/// bundle file; then the Helios environment as overrides.
fn install_flatpak(root: &Path, data: &Path, source: &Flatpak) -> Result<(), String> {
    if !Command::new("flatpak")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err("flatpak is not installed".into());
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or("neither XDG_CACHE_HOME nor HOME is set")?
        .join("helios-dev-flatpak");
    let _ = std::fs::remove_dir_all(&cache);
    std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let (bundle, version) = match source {
        Flatpak::Box(branch) => fetch_bundle(root, branch, &cache)?,
        Flatpak::File(file) => (file.clone(), None),
    };
    flatpak(&[
        "remote-add",
        "--user",
        "--if-not-exists",
        "flathub",
        FLATHUB,
    ])?;
    let mut install = vec!["install", "--user", "--reinstall", "--noninteractive", "-y"];
    let path = bundle.to_string_lossy().into_owned();
    install.push(&path);
    flatpak(&install)?;
    set_environment(&config_dir().join("environment.d/helios.conf"))?;
    move_old_launcher(data);
    if matches!(source, Flatpak::Box(_)) {
        let _ = std::fs::remove_dir_all(&cache);
    }
    let shown = version
        .or_else(flatpak_version)
        .unwrap_or_else(|| "?".into());
    println!(
        "installed Helios Dev {shown} as the Flatpak {DEVEL_ID} (flatpak run {DEVEL_ID}, or its launcher)"
    );
    Ok(())
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

/// Runs `flatpak args…`, its output shown; an error names the command.
fn flatpak(args: &[&str]) -> Result<(), String> {
    let ok = Command::new("flatpak")
        .args(args)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err(format!("`flatpak {}` failed", args.join(" ")))
    }
}

/// The installed development Flatpak's version, as `flatpak info` says it.
fn flatpak_version() -> Option<String> {
    let out = Command::new("flatpak")
        .args(["info", "--user", DEVEL_ID])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // "Commit:" names the build; "Version:" comes from the metainfo
    text.lines().map(str::trim).find_map(|l| {
        l.strip_prefix("Commit:")
            .map(|c| format!("(commit {})", c.trim()))
    })
}

/// Fetches the box's latest `flatpak-devel` bundle of `branch` into `dir`
/// and checks it against the SHA-256 the job wrote; returns it and its
/// version.
fn fetch_bundle(
    root: &Path,
    branch: &str,
    dir: &Path,
) -> Result<(PathBuf, Option<String>), String> {
    let bench = Bench::configure(root)?;
    let queue = format!("cargo xtask bench-remote {DEVEL_JOB} branch={branch}");
    let fetch = |output: &str| -> bool {
        let Ok(mut ssh) = bench
            .ssh(
                10,
                &[
                    "fetch",
                    "latest",
                    DEVEL_JOB,
                    &format!("branch={branch}"),
                    output,
                ],
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let extracted = Command::new("tar")
            .arg("-x")
            .arg("-C")
            .arg(dir)
            .stdin(ssh.stdout.take().expect("piped"))
            .stderr(Stdio::null())
            .status();
        ssh.wait().is_ok_and(|s| s.success()) && extracted.is_ok_and(|s| s.success())
    };
    let sums = format!("{BUNDLE}.sha256");
    for output in ["sha256", "version", "bundle"] {
        if !fetch(output) {
            return Err(format!(
                "the box has no {DEVEL_JOB} of {branch} to fetch ({output}); queue one with `{queue}`"
            ));
        }
    }
    let bundle = dir.join(BUNDLE);
    if !bundle.is_file() || !dir.join(&sums).is_file() {
        return Err(format!(
            "the box's {DEVEL_JOB} outputs lack {BUNDLE} or {sums}"
        ));
    }
    let checked = Command::new("sha256sum")
        .args(["--check", "--quiet", "--strict", &sums])
        .current_dir(dir)
        .status()
        .is_ok_and(|s| s.success());
    if !checked {
        return Err(format!(
            "{BUNDLE} does not match its SHA-256: not installed"
        ));
    }
    let version = std::fs::read_to_string(dir.join("version.txt"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    // is it the branch's head?
    let _ = Command::new("git")
        .args(["fetch", "-q", "origin", branch])
        .current_dir(root)
        .status();
    let head = Command::new("git")
        .args(["rev-parse", &format!("origin/{branch}")])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    if let (Some(head), Some(built)) = (head, version.as_deref().and_then(version_commit))
        && !head.starts_with(built)
    {
        eprintln!(
            "note: the box's latest {DEVEL_JOB} of {branch} is {built}, not its head {}; queue a fresh one with `{queue}`",
            &head[..8.min(head.len())]
        );
    }
    Ok((bundle, version))
}

/// The `HELIOS_*` variables of an environment.d file (`KEY=VALUE` lines,
/// `#` comments, a value's surrounding quotes dropped).
fn helios_variables(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(v);
            (k.trim().to_string(), v.to_string())
        })
        .filter(|(k, _)| {
            k.starts_with("HELIOS_") && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .collect()
}

/// Gives the app the `HELIOS_*` variables of `file` (`flatpak override
/// --user --env`). Only the variables' names are printed, never their
/// values.
fn set_environment(file: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        println!(
            "note: no {}: the app gets no Helios environment (Google Photos needs its OAuth client there)",
            file.display()
        );
        return Ok(());
    };
    let vars = helios_variables(&text);
    if vars.is_empty() {
        return Ok(());
    }
    let mut cmd = Command::new("flatpak");
    cmd.args(["override", "--user"]);
    for (k, v) in &vars {
        cmd.arg(format!("--env={k}={v}"));
    }
    let ok = cmd
        .arg(DEVEL_ID)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let names: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
    if !ok {
        return Err(format!(
            "`flatpak override --user` of {} failed",
            names.join(", ")
        ));
    }
    println!(
        "set for the app from {}: {}",
        file.display(),
        names.join(", ")
    );
    Ok(())
}

fn uninstall_flatpak() -> Result<(), String> {
    flatpak(&["uninstall", "--user", "--noninteractive", "-y", DEVEL_ID])?;
    let _ = Command::new("flatpak")
        .args(["override", "--user", "--reset", DEVEL_ID])
        .status();
    println!("removed the Flatpak {DEVEL_ID} (its data in ~/.var/app/{DEVEL_ID} stays)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn install_dev_folder_names_carry_the_commit() {
        assert_eq!(
            folder_name("0.79.1-dev.4+1a2b3c4d", Some("ffffffff")),
            "0.79.1-dev.4+1a2b3c4d"
        );
        assert_eq!(folder_name("0.79.0", Some("1a2b3c4d")), "0.79.0+1a2b3c4d");
        assert_eq!(folder_name("0.79.0", None), "0.79.0");
        let bin = b"\0junk 1.2\0helios-gui 0.79.1-dev.4+1a2b3c4d\0more 9.9.9-dev.1+xyz";
        assert_eq!(
            find_dev_version(bin).as_deref(),
            Some("0.79.1-dev.4+1a2b3c4d")
        );
        assert_eq!(find_dev_version(b"1.2-dev.3+abcdef12 0.1.0-dev.x"), None);
        assert_eq!(version_commit("0.79.1-dev.4+1a2b3c4d"), Some("1a2b3c4d"));
    }

    #[test]
    fn install_dev_keeps_the_latest_n() {
        let at = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let all: Vec<(String, SystemTime)> = ["a", "b", "c", "d", "e"]
            .iter()
            .enumerate()
            .map(|(i, n)| ((*n).to_string(), at(i as u64)))
            .collect();
        assert_eq!(to_prune(&all, Some("e"), 3), ["a", "b"]);
        // the current one stays even when old, and counts
        assert_eq!(to_prune(&all, Some("a"), 3), ["b", "c"]);
        assert_eq!(to_prune(&all, None, 3), ["a", "b"]);
        assert!(to_prune(&all[..3], Some("c"), 3).is_empty());
        // five by default, any count asked
        assert_eq!(KEEP, 5);
        assert!(to_prune(&all, Some("e"), KEEP).is_empty());
        assert_eq!(to_prune(&all, Some("e"), 1), ["a", "b", "c", "d"]);
        assert_eq!(
            split_keep(&["--from", "d", "--keep", "7"]).unwrap(),
            Some((7, vec!["--from", "d"]))
        );
        assert_eq!(split_keep(&["--from", "d"]).unwrap(), None);
        assert!(split_keep(&["--keep", "0"]).is_err());
        assert!(split_keep(&["--keep"]).is_err());
        assert!(split_keep(&["--keep", "x"]).is_err());

        // on disk: folders, a current link, the listing
        let base = std::env::temp_dir().join(format!("xtask-install-dev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for n in ["0.1.1-dev.1+aaaaaaaa", "0.1.1-dev.2+bbbbbbbb"] {
            std::fs::create_dir_all(base.join(n)).unwrap();
            std::fs::write(base.join(n).join("helios-gui"), "").unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        // neither the staging folder nor the data is an install
        std::fs::create_dir_all(base.join(".incoming")).unwrap();
        std::fs::create_dir_all(base.join(HOME_DATA).join("data")).unwrap();
        point_current(&base, "0.1.1-dev.2+bbbbbbbb").unwrap();
        point_current(&base, "0.1.1-dev.1+aaaaaaaa").unwrap();
        assert_eq!(current(&base).as_deref(), Some("0.1.1-dev.1+aaaaaaaa"));
        assert_eq!(
            list(&base),
            "  0.1.1-dev.2+bbbbbbbb\n* 0.1.1-dev.1+aaaaaaaa\n"
        );
        assert!(prune(&base, KEEP).unwrap().is_empty());
        // keeping one leaves the current one, even when older
        assert_eq!(prune(&base, 1).unwrap(), ["0.1.1-dev.2+bbbbbbbb"]);
        assert_eq!(list(&base), "* 0.1.1-dev.1+aaaaaaaa\n");
        assert!(base.join(HOME_DATA).join("data").is_dir());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn install_dev_links_the_dev_home_profile_to_the_home_data() {
        let env = |n: &str| match n {
            "HOME" => Some("/h".to_string()),
            "XDG_CONFIG_HOME" => Some("/cfg".to_string()),
            "XDG_DATA_HOME" => Some("relative".to_string()),
            _ => None,
        };
        let links = profile_links(Path::new("/d/helios-dev/home"), env);
        let want = [
            ("/cfg/helios-profiles/dev-home", "/d/helios-dev/home/config"),
            (
                "/h/.local/share/helios-profiles/dev-home",
                "/d/helios-dev/home/data",
            ),
            (
                "/h/.local/state/helios-profiles/dev-home",
                "/d/helios-dev/home/state",
            ),
            (
                "/h/.cache/helios-profiles/dev-home",
                "/d/helios-dev/home/cache",
            ),
        ];
        let want: Vec<(PathBuf, PathBuf)> = want
            .iter()
            .map(|(l, t)| (PathBuf::from(l), PathBuf::from(t)))
            .collect();
        assert_eq!(links, want);
    }

    #[test]
    fn install_dev_desktop_file() {
        let template = "[Desktop Entry]\nName=Helios\nComment=x\nExec=helios-gui %U\nIcon=io.github.quazardous.Helios\nMimeType=image/jpeg;\nStartupWMClass=helios-gui\n";
        let file = desktop_file(
            template,
            "0.79.1-dev.4+1a2b3c4d",
            Path::new("/d/helios-dev/current/helios-gui"),
            Path::new("/d/helios-dev/home"),
            false,
        );
        assert_eq!(
            file,
            "[Desktop Entry]\nName=Helios Dev (home) 0.79.1-dev.4+1a2b3c4d\nComment=A development build of Helios\nExec=env \"XDG_DATA_HOME=/d/helios-dev/home/data\" \"XDG_CONFIG_HOME=/d/helios-dev/home/config\" \"XDG_CACHE_HOME=/d/helios-dev/home/cache\" \"XDG_STATE_HOME=/d/helios-dev/home/state\" \"XDG_PICTURES_DIR=/d/helios-dev/home/Pictures\" \"/d/helios-dev/current/helios-gui\" --new-instance %U\nIcon=io.github.quazardous.Helios\nStartupWMClass=helios-gui\n"
        );
        // no HELIOS_* value is written: the session's pass through
        assert!(!file.contains("HELIOS_"));
        // A program that knows profiles runs on dev-home, its data
        // reached through the profile's links (`profile_links`).
        let file = desktop_file(
            template,
            "0.99.2-dev.1+1a2b3c4d",
            Path::new("/d/helios-dev/current/helios-gui"),
            Path::new("/d/helios-dev/home"),
            true,
        );
        assert!(
            file.contains("\nExec=env \"XDG_PICTURES_DIR=/d/helios-dev/home/Pictures\" \"/d/helios-dev/current/helios-gui\" --profile dev-home --new-instance %U\n"),
            "{file}"
        );
        assert!(!file.contains("XDG_DATA_HOME"));
        assert_eq!(exec_arg("/a b/$x\"q"), "\"/a b/\\$x\\\"q\"");
        assert_eq!(
            launcher_path(Path::new("/d")),
            Path::new("/d/applications/io.github.quazardous.Helios.DevelHome.desktop")
        );
    }

    #[test]
    fn install_dev_picks_a_kept_version() {
        let names: Vec<String> = [
            "0.1.1-dev.1+aaaaaaaa",
            "0.1.1-dev.2+bbbbbbbb",
            "0.1.1-dev.12+cccccccc",
        ]
        .iter()
        .map(|n| (*n).to_string())
        .collect();
        assert_eq!(pick(&names, "0.1.1-dev.1+aaaaaaaa").unwrap(), names[0]);
        assert_eq!(pick(&names, "bbbbbbbb").unwrap(), names[1]);
        // a part of two names is not enough
        assert!(pick(&names, "dev.1").is_err());
        assert!(pick(&names, "dddd").is_err());
    }

    #[test]
    fn install_dev_reads_the_helios_environment() {
        let text = "# Helios\nHELIOS_A=one\nHELIOS_B=\"two words\"\nOTHER=x\n HELIOS_C = 'three' \nHELIOS BAD=y\n";
        assert_eq!(
            helios_variables(text),
            [
                ("HELIOS_A".to_string(), "one".to_string()),
                ("HELIOS_B".to_string(), "two words".to_string()),
                ("HELIOS_C".to_string(), "three".to_string()),
            ]
        );
    }

    #[test]
    fn install_dev_moves_the_home_launcher_aside() {
        let data = std::env::temp_dir().join(format!("xtask-install-dev-l-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("applications")).unwrap();
        std::fs::write(
            old_launcher_path(&data),
            "[Desktop Entry]\nName=Helios Dev 0.1.1-dev.1+aaaaaaaa\nExec=/x/launch.sh\n",
        )
        .unwrap();
        move_old_launcher(&data);
        assert!(!old_launcher_path(&data).exists());
        assert_eq!(
            std::fs::read_to_string(launcher_path(&data)).unwrap(),
            "[Desktop Entry]\nName=Helios Dev (home) 0.1.1-dev.1+aaaaaaaa\nExec=/x/launch.sh\n"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn install_dev_finds_the_bundled_programs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert!(plugin_programs(root).contains(&"helios-darktable-library".to_string()));
    }
}
