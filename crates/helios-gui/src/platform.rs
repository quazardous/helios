//! Helios on the desktop's platform services (egui-pop's `platform`).
//!
//! - **One instance**: a second `helios-gui` launch hands its arguments to
//!   the running one and exits (`instance::single`, called by `main`). The
//!   running one comes to the front and opens what it was given: an image
//!   in the viewport, a workspace in a window of its own (one process per
//!   workspace, started with [`NEW_INSTANCE`]). `helios://` links take the
//!   same path ([`link`]).
//! - **Notifications**: a long job that ends while no Helios window has
//!   the focus says so on the desktop ([`job_finished`]), unless the
//!   `notifications.jobs` setting is off: an export, a batch, an import, a
//!   backup, a health check, whoever started it (a window, the node on its
//!   own, an agent, a node the desktop follows).
//! - **Logs and crash reports** go to the user's state directory
//!   ([`log_dir`], [`crash_dir`]): egui-pop's log file, rotated, at the
//!   `developer.log_level` setting, set up as the process starts
//!   ([`file_logs`]), and its crash reports, written by a
//!   panic hook and offered on the next start, never sent. The About
//!   dialog says where (`about`); so does the debug bridge's `logs`
//!   collector.
//!
//! The [`Platform`] plugin is part of every shell: its hooks on the
//! instance's steps do nothing where no instance runs (tests, pictures,
//! tools). The desktop adds egui-pop's services with [`desktop`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use egui_pop::api::{AppBuilder, AppHandle, Ctx, Plugin, PluginError};
use egui_pop::model::ids::{PluginId, SettingId};
use egui_pop::model::values::Descriptor;
use egui_pop::platform::crash::CrashPlugin;
use egui_pop::platform::dirs;
use egui_pop::platform::instance::{Instance, InstancePlugin, STEP_DEEPLINK, STEP_SECOND_LAUNCH};
use egui_pop::platform::logs::{Logs, LogsPlugin};
use egui_pop::platform::notify::{self, Desktop, Notification, NotifyPlugin};
use helios_core::Message;
use serde_json::{Value as Json, json};

/// Helios's id on the desktop: its desktop file's name
/// (`packaging/linux`), the single instance's socket.
pub const APP_ID: &str = "io.github.quazardous.Helios";

/// The single instance's id: [`APP_ID`], and for a profile other than
/// the default its name after it, so a profile's Helios never hands its
/// launch to another profile's (`crate::data_profile`).
pub fn instance_id() -> String {
    match crate::data_profile::shown_name() {
        Some(name) => format!("{APP_ID}.profile-{name}"),
        None => APP_ID.to_string(),
    }
}

/// The application's id for egui-pop (`AppBuilder::app_id`): it names the
/// agent socket, `egui-pop-agent-helios.sock` in the runtime directory.
pub const AGENT_APP_ID: &str = "helios";

/// The scheme of Helios's links: `helios://open?path=...`.
pub const SCHEME: &str = "helios";

/// Starts a window of its own instead of handing over to the running
/// Helios (a workspace opened from the running one).
pub const NEW_INSTANCE: &str = "--new-instance";

pub const PLUGIN: PluginId = PluginId::from_static("helios.platform");

/// Helios's directory in the user's state directory
/// (`~/.local/state/helios` on Linux), and its log file's name
/// (`helios.log`).
pub const STATE_NAME: &str = "helios";

/// Where the log files go, from the environment `env` gives: `logs` in
/// Helios's state directory (`$XDG_STATE_HOME/helios/logs`, else
/// `~/.local/state/helios/logs`; `%LOCALAPPDATA%\helios\logs` on
/// Windows), `~/Library/Logs/helios` on macOS.
pub fn log_dir_with(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let home = env("HOME").map(PathBuf::from)?;
        return Some(home.join("Library/Logs").join(STATE_NAME));
    }
    dirs::state_dir_with(STATE_NAME, env).map(|d| d.join("logs"))
}

/// Where crash reports go: `crashes` in Helios's state directory.
pub fn crash_dir_with(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    dirs::state_dir_with(STATE_NAME, env).map(|d| d.join("crashes"))
}

/// Helios's data directory, from the environment `env` gives:
/// `$XDG_DATA_HOME/helios`, else `~/.local/share/helios`;
/// `%LOCALAPPDATA%\helios` on Windows, `~/Library/Application
/// Support/helios` on macOS. None when the variables it needs are
/// missing (or not absolute).
pub fn data_dir_with(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |v: Option<String>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        absolute(env("LOCALAPPDATA"))?
    } else if cfg!(target_os = "macos") {
        absolute(env("HOME"))?.join("Library/Application Support")
    } else {
        match absolute(env("XDG_DATA_HOME")) {
            Some(p) => p,
            None => absolute(env("HOME"))?.join(".local/share"),
        }
    };
    Some(base.join(STATE_NAME))
}

/// The default library's file name, in Helios's data directory.
pub const LIBRARY_FILE: &str = "library.db";

/// The library (vault file) a launch opens: `--vault FILE` when given,
/// else the default library, `library.db` in Helios's data directory
/// ([`data_dir_with`]); none when there is no data directory either.
pub fn library_file_with(
    args: &[String],
    env: impl Fn(&str) -> Option<String>,
) -> Result<Option<PathBuf>, String> {
    if let Some(i) = args.iter().position(|a| a == "--vault") {
        return args
            .get(i + 1)
            .map(|f| Some(PathBuf::from(f)))
            .ok_or_else(|| "--vault takes a FILE".into());
    }
    Ok(data_dir_with(env).map(|d| d.join(LIBRARY_FILE)))
}

/// The environment variable naming the library root, after
/// `--library-root` (the headless node reads the same one).
pub const ENV_LIBRARY_ROOT: &str = "HELIOS_LIBRARY_ROOT";

/// The file, in Helios's config directory, that remembers the desktop's
/// library root: one line, the folder's path.
pub const ROOT_POINTER: &str = "library-root";

/// Where a launch's library came from ([`resolve_library_with`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryOrigin {
    /// `--vault FILE`: a catalogue file named directly.
    CatalogueFile,
    /// `--library-root DIR`.
    Flag,
    /// [`ENV_LIBRARY_ROOT`].
    Env,
    /// The root the desktop remembers ([`ROOT_POINTER`]).
    Remembered,
    /// A library already in Helios's data directory (the place used
    /// before the root was chosen), found and kept.
    Legacy,
    /// A profile's own library (`--profile NAME`), in the profile's data
    /// directory, made there on its first launch.
    Profile,
}

/// The library a launch opens, and where that came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLibrary {
    /// The catalogue file ([`LIBRARY_FILE`] in the root).
    pub file: PathBuf,
    pub origin: LibraryOrigin,
}

/// The pointer file's path in the config directory `config`.
pub fn root_pointer(config: &Path) -> PathBuf {
    config.join(ROOT_POINTER)
}

/// The root the pointer file in `config` remembers, if any.
pub fn remembered_root(config: &Path) -> Option<PathBuf> {
    std::fs::read_to_string(root_pointer(config))
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Remembers `root` as the desktop's library root: the pointer file in
/// `config`, written whole (a temporary file renamed over it).
pub fn remember_root(config: &Path, root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let file = root_pointer(config);
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, format!("{}\n", root.display()))
        .and_then(|()| std::fs::rename(&tmp, &file))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Whether `dir` is a desktop library root: it holds [`LIBRARY_FILE`].
pub fn is_library_root(dir: &Path) -> bool {
    dir.join(LIBRARY_FILE).is_file()
}

/// The file, in Helios's config directory, that records the roots whose
/// library the desktop opened: one path per line. A root recorded there
/// had a library, so finding it empty means its disk is not mounted, not
/// that it is a new place ([`root_unreachable`]).
pub const ROOTS_SEEN: &str = "library-roots";

/// The roots recorded in `config` ([`ROOTS_SEEN`]).
pub fn roots_seen(config: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(config.join(ROOTS_SEEN))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect()
}

/// Whether a library was opened at `root` ([`ROOTS_SEEN`]).
pub fn root_seen(config: &Path, root: &Path) -> bool {
    roots_seen(config).iter().any(|r| r == root)
}

fn write_roots_seen(config: &Path, roots: &[PathBuf]) -> Result<(), String> {
    std::fs::create_dir_all(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let file = config.join(ROOTS_SEEN);
    let tmp = file.with_extension("tmp");
    let text = roots.iter().fold(String::new(), |mut text, r| {
        text.push_str(&r.display().to_string());
        text.push('\n');
        text
    });
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &file))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Records that a library was opened at `root` ([`ROOTS_SEEN`]); a root
/// already recorded is left as it is.
pub fn record_root(config: &Path, root: &Path) -> Result<(), String> {
    let mut roots = roots_seen(config);
    if roots.iter().any(|r| r == root) {
        return Ok(());
    }
    roots.push(root.to_path_buf());
    write_roots_seen(config, &roots)
}

/// Forgets `root` ([`ROOTS_SEEN`]): the person chose to start a new,
/// empty library there.
pub fn forget_root(config: &Path, root: &Path) -> Result<(), String> {
    let roots = roots_seen(config);
    if !roots.iter().any(|r| r == root) {
        return Ok(());
    }
    let kept: Vec<PathBuf> = roots.into_iter().filter(|r| r != root).collect();
    write_roots_seen(config, &kept)
}

/// Why a library's root cannot be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreachable {
    /// The folder is missing (a disk unplugged, a share offline).
    Missing,
    /// The folder is there but its library is not (an empty mount point).
    NoLibrary,
}

/// A root the launch named but cannot open: never replaced by a new,
/// empty library ("Your library is not reachable").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreachableLibrary {
    pub root: PathBuf,
    pub origin: LibraryOrigin,
    pub why: Unreachable,
}

/// What a launch found ([`resolve_library_with`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A library to open (made there when the root is new).
    Found(FoundLibrary),
    /// The root named had a library that cannot be reached.
    Unreachable(UnreachableLibrary),
    /// Nothing named and no library found: the person chooses.
    None,
    /// `--library-root` or [`ENV_LIBRARY_ROOT`] names a folder holding
    /// other files and no library, never recorded ([`is_foreign_folder`]):
    /// nothing is made in it, the person chooses ("Where is your
    /// library?", this folder and why).
    Foreign {
        root: PathBuf,
        origin: LibraryOrigin,
    },
}

impl Resolved {
    /// The library to open, if any.
    pub fn found(self) -> Option<FoundLibrary> {
        match self {
            Resolved::Found(f) => Some(f),
            _ => None,
        }
    }
}

/// Whether the root `root`, named by `origin`, cannot be reached: it
/// holds no library, and either a library was opened there
/// ([`ROOTS_SEEN`]) or it is the root remembered and its folder is
/// missing. None: open it (a new library made there when it holds none).
pub fn root_unreachable(config: &Path, root: &Path, origin: LibraryOrigin) -> Option<Unreachable> {
    if is_library_root(root) {
        return None;
    }
    let missing = !root.is_dir();
    if root_seen(config, root) || (missing && origin == LibraryOrigin::Remembered) {
        return Some(if missing {
            Unreachable::Missing
        } else {
            Unreachable::NoLibrary
        });
    }
    None
}

/// The library a launch opens, in one order: `--vault FILE`, then
/// `--library-root DIR`, then [`ENV_LIBRARY_ROOT`], then the root the
/// desktop remembers (the pointer file in `config`), then a library that
/// already exists in Helios's data directory (kept as it is, so an
/// install from before the choice opens as it did). None: nothing found,
/// the person chooses ("Where is your library?"). A root that had a
/// library which has gone ([`root_unreachable`]) is never replaced by a
/// new one: unreachable, the person says what to do.
///
/// A profile other than the default (`--profile NAME`,
/// [`crate::data_profile`]) never reads [`ENV_LIBRARY_ROOT`] (a variable
/// set for the real library must not leak into it) and ends on its own
/// library, in its data directory, made there when missing; `--vault`,
/// `--library-root` and the root it remembers still come first.
pub fn resolve_library_with(
    args: &[String],
    env: impl Fn(&str) -> Option<String>,
    config: &Path,
) -> Result<Resolved, String> {
    let profile = crate::data_profile::named(args, &env)?;
    let changes = crate::data_profile::plan(&profile, &env)?;
    let env = crate::data_profile::overlaid(&changes, env);
    let at_root = |root: PathBuf, origin| match root_unreachable(config, &root, origin) {
        Some(why) => Resolved::Unreachable(UnreachableLibrary { root, origin, why }),
        // A folder of other files named explicitly: no library made in
        // it (the node refuses it too).
        None if matches!(origin, LibraryOrigin::Flag | LibraryOrigin::Env)
            && is_foreign_folder(&root) =>
        {
            Resolved::Foreign { root, origin }
        }
        None => Resolved::Found(FoundLibrary {
            file: root.join(LIBRARY_FILE),
            origin,
        }),
    };
    if let Some(i) = args.iter().position(|a| a == "--vault") {
        let file = args.get(i + 1).ok_or("--vault takes a FILE")?;
        return Ok(Resolved::Found(FoundLibrary {
            file: PathBuf::from(file),
            origin: LibraryOrigin::CatalogueFile,
        }));
    }
    if let Some(i) = args.iter().position(|a| a == "--library-root") {
        let dir = args.get(i + 1).ok_or("--library-root takes a DIR")?;
        let dir = std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir));
        return Ok(at_root(dir, LibraryOrigin::Flag));
    }
    if let Some(dir) = env(ENV_LIBRARY_ROOT)
        .filter(|v| !v.trim().is_empty())
        .filter(|_| profile.is_default())
    {
        let dir = PathBuf::from(dir);
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        return Ok(at_root(dir, LibraryOrigin::Env));
    }
    if let Some(dir) = remembered_root(config) {
        return Ok(at_root(dir, LibraryOrigin::Remembered));
    }
    if !profile.is_default() {
        return Ok(data_dir_with(&env).map_or(Resolved::None, |d| {
            Resolved::Found(FoundLibrary {
                file: d.join(LIBRARY_FILE),
                origin: LibraryOrigin::Profile,
            })
        }));
    }
    Ok(data_dir_with(env)
        .filter(|d| is_library_root(d))
        .map_or(Resolved::None, |d| {
            Resolved::Found(FoundLibrary {
                file: d.join(LIBRARY_FILE),
                origin: LibraryOrigin::Legacy,
            })
        }))
}

/// `args` without the library they name (`--vault FILE`,
/// `--library-root DIR`): a restart on the root remembered.
pub fn without_library_source(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut skip = false;
    for a in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        if a == "--vault" || a == "--library-root" {
            skip = true;
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// The root to record once the library `found` opened ([`record_root`]):
/// a root named by the flag, the environment or the pointer.
pub fn root_to_record(found: &FoundLibrary) -> Option<PathBuf> {
    match found.origin {
        LibraryOrigin::Flag | LibraryOrigin::Env | LibraryOrigin::Remembered => {
            found.file.parent().map(Path::to_path_buf)
        }
        LibraryOrigin::CatalogueFile | LibraryOrigin::Legacy | LibraryOrigin::Profile => None,
    }
}

/// [`resolve_library_with`] from this process's environment and
/// Helios's config directory.
pub fn resolve_library(args: &[String]) -> Result<Resolved, String> {
    resolve_library_with(
        args,
        |name| std::env::var(name).ok(),
        &crate::shell::config_dir(),
    )
}

/// The suggested place of a new library: `Helios Library` in the
/// person's pictures folder (`$XDG_PICTURES_DIR`, else `~/Pictures`;
/// `%USERPROFILE%\Pictures` on Windows).
pub fn suggested_root_with(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |v: Option<String>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let pictures = if cfg!(windows) {
        absolute(env("USERPROFILE"))?.join("Pictures")
    } else {
        match absolute(env("XDG_PICTURES_DIR")) {
            Some(p) => p,
            None => absolute(env("HOME"))?.join("Pictures"),
        }
    };
    Some(pictures.join("Helios Library"))
}

/// Why a folder of other files gets no new library
/// ([`is_foreign_folder`]).
pub const FOREIGN_FOLDER: &str = "This folder holds other files, not a Helios library: choose an empty folder or an existing library.";

/// Whether `dir` is a folder holding other files and no library: no new
/// library is made in it.
pub fn is_foreign_folder(dir: &Path) -> bool {
    !is_library_root(dir)
        && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some())
}

/// Checks `dir` for a new library: missing (made) or empty, writable.
/// Made when missing. A folder of other files is refused
/// ([`FOREIGN_FOLDER`]).
pub fn prepare_new_root(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err(format!("{}: give a full path", dir.display()));
    }
    if is_library_root(dir) {
        return Err(format!(
            "{} already holds a library: open it instead",
            dir.display()
        ));
    }
    if is_foreign_folder(dir) {
        return Err(format!("{}: {FOREIGN_FOLDER}", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let probe = dir.join(".helios-write-check");
    std::fs::write(&probe, b"").map_err(|e| format!("{} is not writable: {e}", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Checks `dir` as an existing library: a Helios root holding
/// [`LIBRARY_FILE`].
pub fn check_existing_root(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{}: no such folder", dir.display()));
    }
    if !is_library_root(dir) {
        return Err(format!(
            "{} is not a Helios library: it holds no {LIBRARY_FILE}",
            dir.display()
        ));
    }
    Ok(())
}

/// Opens the library (vault file) at `path` for the desktop's embedded
/// node: the node opens it ([`helios_node_core::node::open_library`]),
/// a restore asked for put in place first.
pub fn open_library(path: &Path) -> Result<helios_vault_sqlite::SqliteStore, String> {
    helios_node_core::node::open_library(path)
}

/// [`library_file_with`] from this process's environment.
pub fn library_file(args: &[String]) -> Result<Option<PathBuf>, String> {
    library_file_with(args, |name| std::env::var(name).ok())
}

/// [`log_dir_with`] from this process's environment.
pub fn log_dir() -> Option<PathBuf> {
    log_dir_with(|name| std::env::var(name).ok())
}

/// The process's log file (`helios.log` in [`log_dir`]), made the `log`
/// facade's logger on the first call: `main` calls it right after the
/// instance check, so what Helios says before the window opens reaches
/// the file too; [`desktop`] hands the same logs to egui-pop. None when
/// there is no log directory or another logger came first.
pub fn file_logs() -> Option<Logs> {
    static LOGS: std::sync::OnceLock<Option<Logs>> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::new(log_dir()?, STATE_NAME);
        logs.install().ok()?;
        Some(logs)
    })
    .clone()
}

/// [`crash_dir_with`] from this process's environment.
pub fn crash_dir() -> Option<PathBuf> {
    crash_dir_with(|name| std::env::var(name).ok())
}

/// Whether a long job's end is said on the desktop, at
/// `settings/notifications.jobs` (on by default).
pub const SETTING_JOBS: SettingId = SettingId::from_static("notifications.jobs");

/// Days a backup disk may stay away before the health check warns, at
/// `settings/health.destinationDays` (14 by default).
pub const SETTING_DESTINATION_DAYS: SettingId = SettingId::from_static("health.destinationDays");

/// The `health.destinationDays` setting from the settings' `store`.
pub fn destination_days(store: &egui_pop::core::binding::SharedStore) -> u64 {
    store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&format!("settings/{SETTING_DESTINATION_DAYS}"))
        .and_then(|e| e.value.as_i64())
        .and_then(|d| u64::try_from(d).ok())
        .unwrap_or(helios_storage::health::backup::DESTINATION_DAYS)
}

/// A job is long, and its end worth a notification, from this many
/// seconds.
pub const LONG_JOB_SECONDS: f64 = 10.0;

/// A job whose end may be notified, by its kind (`helios.job.started`'s `kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Export,
    Batch,
    Import,
    Backup,
    Health,
    /// Any other kind: said as a job.
    Other,
}

/// Kinds of upkeep the node keeps running in the background, whose ends
/// are not news: the image map, the stack suggestions.
pub const QUIET_KINDS: [&str; 2] = ["map", "stacks.suggest"];

impl Job {
    /// The job of `kind`; `None` for the [`QUIET_KINDS`].
    pub fn of_kind(kind: &str) -> Option<Self> {
        Some(match kind {
            "export" => Self::Export,
            "batch" => Self::Batch,
            "import" => Self::Import,
            "backup" => Self::Backup,
            "health" => Self::Health,
            k if QUIET_KINDS.contains(&k) => return None,
            _ => Self::Other,
        })
    }
}

/// How a job ended: what it did (`Ok`, a summary in the interface's
/// language) or why it failed, and how long it took.
#[derive(Clone, Debug, PartialEq)]
pub struct JobEnd {
    pub job: Job,
    pub outcome: Result<String, String>,
    pub seconds: f64,
}

/// Whether a job's end shows on the desktop: the setting on, no Helios
/// window with the focus, and a long job (a short one ends under the
/// user's eyes).
pub fn should_notify(enabled: bool, focused: bool, seconds: f64) -> bool {
    enabled && !focused && seconds >= LONG_JOB_SECONDS
}

/// Whether the `notifications.jobs` setting is on.
pub fn jobs_enabled(app: &AppHandle) -> bool {
    app.store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&format!("settings/{SETTING_JOBS}"))
        .and_then(|e| e.value.as_bool())
        .unwrap_or(true)
}

/// Whether a Helios window (the main one or a detached panel's) has the
/// focus; when no window says, it is taken as focused.
pub fn window_focused(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        let known: Vec<bool> = i.raw.viewports.values().filter_map(|v| v.focused).collect();
        known.is_empty() || known.contains(&true)
    })
}

/// The notification for a job's end, its text through `text` (the
/// interface's language).
pub fn notification(end: &JobEnd, text: impl Fn(Message) -> String) -> Notification {
    let title = match (end.job, end.outcome.is_ok()) {
        (Job::Export, true) => Message::new("gui-job-export-done", "Export finished"),
        (Job::Export, false) => Message::new("gui-job-export-failed", "Export failed"),
        (Job::Batch, true) => Message::new("gui-job-batch-done", "Batch finished"),
        (Job::Batch, false) => Message::new("gui-job-batch-failed", "Batch failed"),
        (Job::Import, true) => Message::new("gui-job-import-done", "Import finished"),
        (Job::Import, false) => Message::new("gui-job-import-failed", "Import failed"),
        (Job::Backup, true) => Message::new("gui-job-backup-done", "Backup finished"),
        (Job::Backup, false) => Message::new("gui-job-backup-failed", "Backup failed"),
        (Job::Health, true) => Message::new("gui-job-health-done", "Health check finished"),
        (Job::Health, false) => Message::new("gui-job-health-failed", "Health check failed"),
        (Job::Other, true) => Message::new("gui-job-other-done", "Job finished"),
        (Job::Other, false) => Message::new("gui-job-other-failed", "Job failed"),
    };
    let (body, level) = match &end.outcome {
        Ok(summary) => (summary.clone(), notify::Level::Success),
        // A backup to a disk unplugged, an export to a full one: the
        // cause in the user's words with what to do, never the system's
        // English (the error vocabulary; one it does not know as it is).
        Err(why) => (
            text(helios_core::errors::Explained::of_text(why).sentence()),
            notify::Level::Error,
        ),
    };
    Notification::new(&text(title), &body)
        .level(level)
        .icon(APP_ID)
}

/// Says a job's end on the desktop when [`should_notify`] says so
/// (`focused`: [`window_focused`]); whether it was posted. Without the
/// notifications plugin (tests, pictures) nothing is posted.
pub fn job_finished(
    app: &AppHandle,
    end: &JobEnd,
    focused: bool,
    text: impl Fn(Message) -> String,
) -> bool {
    if !should_notify(jobs_enabled(app), focused, end.seconds) {
        return false;
    }
    let Some(notifier) = app.service(&notify::NOTIFIER) else {
        return false;
    };
    notifier.post(notification(end, text));
    true
}

/// Something a launch or a link asks to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// An image, shown in the viewport.
    Image(PathBuf),
    /// A workspace directory, in a window of its own.
    Workspace(PathBuf),
}

impl Open {
    /// A directory is a workspace, anything else an image.
    pub fn of(path: PathBuf) -> Open {
        if path.is_dir() {
            Open::Workspace(path)
        } else {
            Open::Image(path)
        }
    }
}

/// What the launches and links asked to open, waiting for the window's
/// next frame (shared with the plugin's hooks), and whether a single
/// instance hands launches over at all.
#[derive(Clone, Debug, Default)]
pub struct Opens {
    queue: Arc<Mutex<VecDeque<Open>>>,
    listening: Arc<AtomicBool>,
}

impl Opens {
    /// A single instance hands launches over (egui-pop's `InstancePlugin`
    /// is added): [`Platform`] follows its steps.
    pub fn listen(&self) {
        self.listening.store(true, Ordering::Relaxed);
    }

    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }

    pub fn push(&self, open: Open) {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(open);
    }

    /// What was asked, oldest first, taken.
    pub fn take(&self) -> Vec<Open> {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

/// Flags of `helios-gui` followed by a value that is not something to open.
const VALUED: [&str; 7] = [
    "--vault",
    "--library-root",
    "--node",
    "--token-file",
    crate::mask_display::FLAG,
    crate::workshops::SET_FLAG,
    crate::data_profile::FLAG,
];

/// What a launch's arguments ask to open: paths (relative ones from
/// `cwd`), `file://` URIs as a file manager passes them, `--image FILE`.
/// Other flags and their values are skipped, and so are `helios:` links,
/// which go through `deeplink.open` ([`link`]).
pub fn opens(args: &[String], cwd: Option<&Path>) -> Vec<Open> {
    let mut out = Vec::new();
    let mut args = args.iter();
    // After `--`, everything is a file, even a name starting with `-`.
    let mut files_only = false;
    while let Some(a) = args.next() {
        if !files_only && a == "--" {
            files_only = true;
            continue;
        }
        if files_only {
            out.push(Open::of(resolve(Path::new(a), cwd)));
            continue;
        }
        if a == "--image" {
            if let Some(file) = args.next() {
                out.push(Open::Image(resolve(Path::new(file), cwd)));
            }
            continue;
        }
        if a == "--snapshot" {
            args.next();
            args.next();
            continue;
        }
        if VALUED.contains(&a.as_str()) {
            args.next();
            continue;
        }
        if a.starts_with('-') || is_link(a) {
            continue;
        }
        let path = match a.strip_prefix("file://") {
            Some(uri) => match file_uri(uri) {
                Some(p) => p,
                None => continue,
            },
            None => resolve(Path::new(a), cwd),
        };
        out.push(Open::of(path));
    }
    out
}

fn resolve(path: &Path, cwd: Option<&Path>) -> PathBuf {
    match cwd {
        Some(cwd) if path.is_relative() => cwd.join(path),
        _ => path.to_path_buf(),
    }
}

/// Whether an argument is a link in Helios's scheme.
pub fn is_link(arg: &str) -> bool {
    arg.split_once(':')
        .is_some_and(|(s, _)| s.eq_ignore_ascii_case(SCHEME))
}

/// A `file://` URI's path (what follows `file://`): an empty host or
/// `localhost`, then an absolute path, percent-decoded.
fn file_uri(rest: &str) -> Option<PathBuf> {
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    rest.starts_with('/')
        .then(|| percent_decode(rest))
        .flatten()
        .map(PathBuf::from)
}

/// `%XX` escapes decoded; none for a broken escape or text that is not
/// UTF-8.
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What a `helios:` link asks to open:
///
/// - `helios://open?path=<absolute path>`: an image, or a workspace when
///   the path is a directory;
/// - `helios://workspace?path=<absolute path>`: a workspace.
///
/// The path is percent-encoded; a relative one is refused (a link has no
/// working directory).
pub fn link(url: &str) -> Result<Open, String> {
    let (scheme, rest) = url
        .split_once(':')
        .ok_or_else(|| format!("{url}: not a link"))?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return Err(format!("{url}: not a {SCHEME}: link"));
    }
    let rest = rest.trim_start_matches('/');
    let (verb, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("path="))
        .ok_or_else(|| format!("{url}: no `path`"))?;
    let path =
        PathBuf::from(percent_decode(path).ok_or_else(|| format!("{url}: a broken `path`"))?);
    if !path.is_absolute() {
        return Err(format!("{url}: the path is not absolute"));
    }
    match verb.trim_end_matches('/') {
        "open" => Ok(Open::of(path)),
        "workspace" => Ok(Open::Workspace(path)),
        other => Err(format!("{url}: nothing opens `{other}`")),
    }
}

/// The strings of a JSON array.
fn strings(v: &Json) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(String::from)
        .collect()
}

/// Helios's part of the platform services: a second launch's files and
/// `helios:` links become [`Open`]s for the window.
pub struct Platform {
    opens: Opens,
}

impl Platform {
    pub fn new(opens: Opens) -> Self {
        Self { opens }
    }
}

/// Offers a crash report of the last session (`crash.report`'s `args`:
/// `path`, `report`) as a system notice: "Helios closed unexpectedly last
/// time…", what the report says in its details, and "Show the report"
/// (`crash.reveal`). Raised once per report ([`crate::notices::crash_subject`]).
pub fn crash_offered(app: &AppHandle, args: &Json) {
    use egui_pop::platform::crash::{CMD_REVEAL, Report};
    use egui_pop::platform::strings::{CRASH_OFFER, CRASH_SHOW};
    let path = args["path"].as_str().unwrap_or_default();
    let report = serde_json::from_value::<Report>(args["report"].clone()).ok();
    let name = report.as_ref().map_or("Helios", |r| r.app.as_str());
    let ctx = app.egui();
    let headline = egui_pop::core::strings::tr_args(&ctx, &CRASH_OFFER, &[("app", name)]);
    let mut notice = crate::notices::from(
        egui_pop::model::notice::Notice::error(headline),
        &crate::notices::Source::System,
    )
    .subject(crate::notices::crash_subject(path))
    .action_with(
        CMD_REVEAL.as_str(),
        egui_pop::core::strings::tr(&ctx, &CRASH_SHOW),
        json!({ "path": path }),
    );
    if let Some(r) = &report {
        let system = crate::report::System::current();
        notice = notice.details(crate::report::redact(
            &format!("{}\n{}", r.summary(), path),
            &system,
        ));
    }
    app.report(notice);
}

impl Plugin for Platform {
    fn id(&self) -> PluginId {
        PLUGIN
    }

    fn title(&self) -> String {
        "Helios platform".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        // A crash at the last start is the system's news: a notice in the
        // bell and the Notices panel offering the report, not a toast.
        // Only where egui-pop's crash plugin runs (the desktop; it connects
        // before this plugin): elsewhere (tests, pictures, tools) nobody
        // declares the step, and a hook on it would be a dead one.
        let crashes = ctx
            .app()
            .steps()
            .iter()
            .any(|s| s.spec.id == egui_pop::platform::crash::STEP_REPORT);
        if crashes {
            ctx.replace(egui_pop::platform::crash::STEP_REPORT, |app, args| {
                crash_offered(app, args);
                Ok(json!({ "offered": true, "path": args["path"] }))
            });
        }
        ctx.setting(
            SETTING_JOBS,
            Descriptor::bool("Notify when a long job ends", true).description(
                "Shows a desktop notification when a long job (an export, a batch, an import, a backup, a health check) finishes or fails while no Helios window has the focus, whoever started it.",
            ),
        )?;
        ctx.setting(
            SETTING_DESTINATION_DAYS,
            Descriptor::int(
                "Warn when a backup disk is away for (days)",
                1,
                365,
                i64::try_from(helios_storage::health::backup::DESTINATION_DAYS).unwrap_or(14),
            )
            .description(
                "The health check warns when a disk the backup strategy copies to has not been plugged in for longer.",
            ),
        )?;
        ctx.setting(
            crate::catalogue::SETTING_EVERY,
            Descriptor::int(
                "Catalogue snapshot every (hours)",
                1,
                24 * 30,
                i64::try_from(crate::catalogue::EVERY_HOURS).unwrap_or(24),
            )
            .description(
                "Helios takes a verified snapshot of the catalogue this often, keeps it next to the catalogue and copies it to the backup disks plugged in.",
            ),
        )?;
        ctx.setting(
            crate::catalogue::SETTING_KEPT,
            Descriptor::int(
                "Catalogue snapshots kept",
                1,
                100,
                i64::try_from(crate::catalogue::KEPT).unwrap_or(5),
            )
            .description(
                "How many catalogue snapshots are kept next to the catalogue; the oldest go first.",
            ),
        )?;
        ctx.setting(
            crate::catalogue::SETTING_KEPT_PER_SUPPORT,
            Descriptor::int(
                "Catalogue snapshots kept per backup disk",
                1,
                100,
                i64::try_from(crate::catalogue::KEPT_PER_SUPPORT).unwrap_or(5),
            )
            .description(
                "How many catalogue snapshots of each computer a backup disk or another node's support keeps; the oldest go first.",
            ),
        )?;
        // Without a single instance (tests, pictures, tools) there are
        // no launches to follow.
        if !self.opens.listening() {
            return Ok(());
        }
        // A second launch: egui-pop brought the window to the front and
        // opens its links; its other arguments are files and workspaces.
        let queue = self.opens.clone();
        ctx.after(STEP_SECOND_LAUNCH, move |_, args, result| {
            if result.is_err() {
                return;
            }
            let links = strings(&args["links"]);
            let plain: Vec<String> = strings(&args["args"])
                .into_iter()
                .filter(|a| !links.contains(a))
                .collect();
            let cwd = args["cwd"].as_str().map(Path::new);
            for open in opens(&plain, cwd) {
                queue.push(open);
            }
        });
        let queue = self.opens.clone();
        ctx.replace(STEP_DEEPLINK, move |_, args| {
            let url = args["url"].as_str().ok_or("`url` is missing")?;
            let open = link(url).inspect_err(|e| log::warn!(target: "helios", "{e}"))?;
            let shown = format!("{open:?}");
            queue.push(open);
            Ok(json!({ "open": shown }))
        });
        Ok(())
    }
}

/// egui-pop's platform services for the desktop window: the single
/// instance (its launches handed to [`Platform`]), the desktop's
/// notifications, tied to Helios's desktop file, the log file and crash
/// reports in the user's state directory, the cache of compiled kit
/// and theme files, and the desktop's text scaling ("larger text", read
/// once at start), the text size's default until the user picks one.
pub fn desktop(app: AppBuilder, instance: Instance) -> AppBuilder {
    use egui_pop_agent::AgentSocketExt as _;
    let mut logs = LogsPlugin::new(STATE_NAME);
    if let Some(file) = file_logs() {
        logs = logs.logs(file);
    } else if let Some(dir) = log_dir() {
        logs = logs.logs(Logs::new(dir, STATE_NAME));
    }
    let mut crashes = CrashPlugin::new("Helios", env!("HELIOS_VERSION"));
    if let Some(dir) = crash_dir() {
        crashes = crashes.dir(dir);
    }
    // User kits and themes read from disk are compiled once into the
    // user's cache directory, under Helios's id.
    app.cache(egui_pop::tokens::cache::Cache::for_app(APP_ID))
        .system_text_scale(egui_pop::platform::text_scale::read())
        .plugin(logs)
        .plugin(crashes)
        .plugin(InstancePlugin::new(instance).scheme(SCHEME))
        .plugin(NotifyPlugin::new("Helios").backend(Desktop::new("Helios").app_id(APP_ID)))
        // The agent socket, off unless the user asks for it: the
        // `developer.agentSocket` setting, live, or `EGUI_POP_AGENT_SOCKET=1`
        // (`$XDG_RUNTIME_DIR/egui-pop-agent-helios.sock`; or a path),
        // read-only (docs/gui.md, "Agents").
        .app_id(AGENT_APP_ID)
        .agent_socket_from_env_or_setting()
        .debug_bridge_if(agent_preset(|n| std::env::var(n).ok()))
}

/// The agents' preset the environment asks for (`HELIOS_AGENT_PRESET`),
/// its warning logged (a wrong name, the removed `HELIOS_AGENT_WRITE`).
fn agent_preset(env: impl Fn(&str) -> Option<String>) -> Option<crate::agent_preset::Preset> {
    let (preset, warning) = crate::agent_preset::Preset::from_env(env);
    if let Some(w) = warning {
        log::warn!("{w}");
    }
    preset
}

/// The bridge made writable under a preset, left to its default otherwise.
trait DebugBridgeIf {
    fn debug_bridge_if(self, preset: Option<crate::agent_preset::Preset>) -> Self;
}

impl DebugBridgeIf for AppBuilder {
    fn debug_bridge_if(self, preset: Option<crate::agent_preset::Preset>) -> Self {
        use egui_pop_agent::{AgentGrantsExt as _, PreIssueExt as _};
        let Some(p) = preset else {
            return self;
        };
        // A preset is for runs on a throwaway library: the bridge writes,
        // paired agents get the preset's grant, and the scenario runner
        // is paired at start by its token (crate::agent_preset).
        let app = self
            .debug_bridge(egui_pop::core::debug::BridgeMode::On)
            .agent_grants(p.grants());
        match p.pre_issue(|n| std::env::var(n).ok()) {
            Ok(issue) => app.pre_issued_pairing(issue),
            Err(w) => {
                log::warn!("{w}");
                app
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_backup_is_notified_in_french_without_the_systems_english() {
        let fr = helios_i18n::I18n::new("fr");
        fr.add_catalogues(helios_i18n::CATALOGUES).unwrap();
        let text = |m: Message| helios_i18n::message(&fr, &m);
        let end = JobEnd {
            job: Job::Backup,
            outcome: Err("copy to /run/media/ann/Backup: Permission denied (os error 13)".into()),
            seconds: 120.0,
        };
        let n = notification(&end, text);
        assert!(!n.body.contains("Permission denied"), "{}", n.body);
        assert!(!n.body.contains("os error"), "{}", n.body);
        assert!(
            n.body.contains("droits du dossier"),
            "the French hint: {}",
            n.body
        );
        let unknown = JobEnd {
            outcome: Err("the plan names no disk".into()),
            ..end
        };
        assert_eq!(notification(&unknown, text).body, "the plan names no disk");
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn without_vault_the_default_library_is_in_the_data_directory() {
        let env = |name: &str| match name {
            "XDG_DATA_HOME" => Some("/data".to_string()),
            "HOME" => Some("/home/me".to_string()),
            "LOCALAPPDATA" => Some("C:\\Users\\me\\AppData\\Local".to_string()),
            _ => None,
        };
        let given = library_file_with(&args(&["--vault", "v.db", "a.jpg"]), env).unwrap();
        assert_eq!(given, Some(PathBuf::from("v.db")));
        assert!(library_file_with(&args(&["--vault"]), env).is_err());
        let default = library_file_with(&args(&["a.jpg"]), env).unwrap().unwrap();
        assert!(default.ends_with("helios/library.db"), "{default:?}");
        if cfg!(all(unix, not(target_os = "macos"))) {
            assert_eq!(default, PathBuf::from("/data/helios/library.db"));
            // Without XDG_DATA_HOME, under the home's .local/share.
            let home = |name: &str| (name == "HOME").then(|| "/home/me".to_string());
            assert_eq!(
                library_file_with(&[], home).unwrap(),
                Some(PathBuf::from("/home/me/.local/share/helios/library.db"))
            );
            // A relative XDG_DATA_HOME is ignored, as the spec says.
            let relative = |name: &str| match name {
                "XDG_DATA_HOME" => Some("data".to_string()),
                "HOME" => Some("/home/me".to_string()),
                _ => None,
            };
            assert_eq!(
                data_dir_with(relative),
                Some(PathBuf::from("/home/me/.local/share/helios"))
            );
        }
        assert_eq!(library_file_with(&[], |_| None).unwrap(), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("helios-root-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One order: `--vault`, `--library-root`, `HELIOS_LIBRARY_ROOT`, the
    /// root remembered, then a library already in the data directory
    /// (found and used as it is, so an install from before keeps it);
    /// nothing else found: none, the person chooses.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_library_is_found_in_one_order() {
        let base = scratch("order");
        let (config, data) = (base.join("config"), base.join("data"));
        let env_root = base.join("from-env");
        let data_s = data.display().to_string();
        let env_s = env_root.display().to_string();
        let with_env = |name: &str| match name {
            "XDG_DATA_HOME" => Some(data_s.clone()),
            ENV_LIBRARY_ROOT => Some(env_s.clone()),
            _ => None,
        };
        let no_env = |name: &str| (name == "XDG_DATA_HOME").then(|| data_s.clone());
        // Nothing: none.
        assert_eq!(
            resolve_library_with(&[], no_env, &config).unwrap(),
            Resolved::None
        );
        // A library in the data directory, from before: used as it is.
        let legacy = data.join("helios");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join(LIBRARY_FILE), b"").unwrap();
        let found = resolve_library_with(&[], no_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Legacy);
        assert_eq!(found.file, legacy.join(LIBRARY_FILE));
        // The root remembered wins over it.
        let remembered = base.join("Pictures/Helios Library");
        std::fs::create_dir_all(&remembered).unwrap();
        remember_root(&config, &remembered).unwrap();
        let found = resolve_library_with(&[], no_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Remembered);
        assert_eq!(found.file, remembered.join(LIBRARY_FILE));
        // The environment over the pointer.
        let found = resolve_library_with(&[], with_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Env);
        assert_eq!(found.file, env_root.join(LIBRARY_FILE));
        // The flag over the environment, `--vault` over all.
        let flag = base.join("from-flag");
        let a = args(&["--library-root", &flag.display().to_string()]);
        let found = resolve_library_with(&a, with_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Flag);
        assert_eq!(found.file, flag.join(LIBRARY_FILE));
        let a = args(&["--vault", "v.db", "--library-root", "x"]);
        let found = resolve_library_with(&a, with_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::CatalogueFile);
        assert!(resolve_library_with(&args(&["--library-root"]), no_env, &config).is_err());
        // The flag's value is not something to open.
        assert!(opens(&args(&["--library-root", "/x"]), None).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A profile other than the default ends on its own library, in its
    /// data directory; `--library-root` still wins (the real library with
    /// the profile's settings); `HELIOS_LIBRARY_ROOT` is never read in it;
    /// its flag's value is not something to open.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_profile_opens_its_own_library_unless_a_root_is_given() {
        let base = scratch("profile");
        let (config, data) = (base.join("config"), base.join("data"));
        let env_root = base.join("from-env");
        let data_s = data.display().to_string();
        let env_s = env_root.display().to_string();
        let env = |name: &str| match name {
            "XDG_DATA_HOME" => Some(data_s.clone()),
            "HOME" => Some("/nonexistent-home".to_string()),
            ENV_LIBRARY_ROOT => Some(env_s.clone()),
            _ => None,
        };
        // The real data directory holds a library: a profile does not see it.
        let real = data.join("helios");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join(LIBRARY_FILE), b"").unwrap();
        let found = resolve_library_with(&args(&["--profile", "test"]), env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Profile);
        assert_eq!(
            found.file,
            data.join("helios-profiles/test/helios").join(LIBRARY_FILE)
        );
        assert_eq!(root_to_record(&found), None);
        // From the environment variable too, and the same once applied.
        let by_env = |name: &str| match name {
            crate::data_profile::ENV => Some("test".to_string()),
            n => env(n),
        };
        let again = resolve_library_with(&[], by_env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(again.file, found.file);
        // `--profile x --library-root DIR`: the root named.
        let flag = base.join("real-library");
        let a = args(&[
            "--profile",
            "test",
            "--library-root",
            &flag.display().to_string(),
        ]);
        let found = resolve_library_with(&a, env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Flag);
        assert_eq!(found.file, flag.join(LIBRARY_FILE));
        // The default profile is as before: the environment's root.
        let found = resolve_library_with(&args(&["--profile", "default"]), env, &config)
            .unwrap()
            .found()
            .unwrap();
        assert_eq!(found.origin, LibraryOrigin::Env);
        // A bad name is refused, never the default.
        assert!(resolve_library_with(&args(&["--profile", "../x"]), env, &config).is_err());
        assert!(opens(&args(&["--profile", "test"]), None).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The remembered root has gone (a disk unplugged): it is not opened,
    /// so no new, empty library is made in its place.
    #[test]
    fn a_remembered_root_that_is_gone_is_not_opened() {
        let base = scratch("gone");
        let config = base.join("config");
        let gone = base.join("unplugged/Helios Library");
        remember_root(&config, &gone).unwrap();
        let found = resolve_library_with(&[], |_| None, &config).unwrap();
        assert_eq!(
            found,
            Resolved::Unreachable(UnreachableLibrary {
                root: gone.clone(),
                origin: LibraryOrigin::Remembered,
                why: Unreachable::Missing,
            })
        );
        // Plugged again: opened.
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(gone.join(LIBRARY_FILE), b"").unwrap();
        let found = resolve_library_with(&[], |_| None, &config).unwrap();
        assert_eq!(found.found().map(|f| f.file), Some(gone.join(LIBRARY_FILE)));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A root whose library was opened, found empty (a mount point with
    /// nothing mounted), is not reachable, whoever names it: the pointer,
    /// the flag or the environment. A new folder, never recorded, still
    /// becomes a new library; once Create is chosen there, it is
    /// forgotten.
    #[test]
    fn a_recorded_root_found_empty_is_not_reachable() {
        let base = scratch("seen");
        let config = base.join("config");
        let mount = base.join("mnt/photos");
        std::fs::create_dir_all(&mount).unwrap();
        let mount_s = mount.display().to_string();
        let found = |a: &[&str], env: Option<&str>| {
            let env = env.map(str::to_string);
            resolve_library_with(
                &args(a),
                |n| (n == ENV_LIBRARY_ROOT).then(|| env.clone()).flatten(),
                &config,
            )
            .unwrap()
        };
        // New: no record, an empty folder: a library is made there.
        let flag = ["--library-root", mount_s.as_str()];
        assert!(matches!(found(&flag, None), Resolved::Found(_)));
        remember_root(&config, &mount).unwrap();
        assert!(matches!(found(&[], None), Resolved::Found(_)));
        // Its library opened once: recorded.
        let f = found(&[], None).found().unwrap();
        record_root(&config, &root_to_record(&f).unwrap()).unwrap();
        record_root(&config, &mount).unwrap();
        assert_eq!(roots_seen(&config), vec![mount.clone()]);
        let unreachable = |origin| {
            Resolved::Unreachable(UnreachableLibrary {
                root: mount.clone(),
                origin,
                why: Unreachable::NoLibrary,
            })
        };
        assert_eq!(found(&[], None), unreachable(LibraryOrigin::Remembered));
        assert_eq!(found(&flag, None), unreachable(LibraryOrigin::Flag));
        assert_eq!(found(&[], Some(&mount_s)), unreachable(LibraryOrigin::Env));
        // Gone altogether: missing.
        std::fs::remove_dir_all(&mount).unwrap();
        assert!(matches!(
            found(&flag, None),
            Resolved::Unreachable(UnreachableLibrary {
                why: Unreachable::Missing,
                ..
            })
        ));
        // A restart on the root remembered drops the flag.
        assert_eq!(
            without_library_source(&args(&["-v", "--library-root", "/x", "a.nef"])),
            args(&["-v", "a.nef"])
        );
        // A folder of other files, never recorded, named by the flag or
        // the environment: nothing made in it; the person chooses.
        let photos = base.join("photos");
        std::fs::create_dir_all(&photos).unwrap();
        std::fs::write(photos.join("a.jpg"), b"").unwrap();
        let photos_s = photos.display().to_string();
        assert_eq!(
            found(&["--library-root", &photos_s], None),
            Resolved::Foreign {
                root: photos.clone(),
                origin: LibraryOrigin::Flag
            }
        );
        assert_eq!(
            found(&[], Some(&photos_s)),
            Resolved::Foreign {
                root: photos.clone(),
                origin: LibraryOrigin::Env
            }
        );
        assert!(
            prepare_new_root(&photos)
                .unwrap_err()
                .contains("holds other files")
        );
        assert!(!is_library_root(&photos));
        // A new, never recorded folder named by the flag: made, as before.
        let other = base.join("new-library").display().to_string();
        assert!(matches!(
            found(&["--library-root", &other], None),
            Resolved::Found(_)
        ));
        // Create chosen at the recorded place: forgotten, made again.
        forget_root(&config, &mount).unwrap();
        assert!(roots_seen(&config).is_empty());
        std::fs::create_dir_all(&mount).unwrap();
        assert!(matches!(found(&flag, None), Resolved::Found(_)));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A new library's folder: missing or empty, made; one holding a
    /// library is opened instead. An existing one must hold a library.
    #[test]
    fn new_and_existing_roots_are_checked() {
        let base = scratch("checks");
        let new = base.join("new");
        prepare_new_root(&new).unwrap();
        assert!(new.is_dir());
        assert!(
            check_existing_root(&new)
                .unwrap_err()
                .contains("not a Helios library")
        );
        std::fs::write(new.join(LIBRARY_FILE), b"").unwrap();
        assert!(
            prepare_new_root(&new)
                .unwrap_err()
                .contains("open it instead")
        );
        check_existing_root(&new).unwrap();
        assert!(prepare_new_root(Path::new("relative")).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn arguments_name_images_and_workspaces() {
        let dir = std::env::temp_dir();
        let cwd = Path::new("/photos");
        let got = opens(
            &args(&[
                "--vault",
                "v.db",
                "--mask-display",
                "grey",
                "a.jpg",
                "--image",
                "b.png",
                "helios://open?path=/x.jpg",
                "file:///photos/c%20d.jpg",
                dir.to_str().unwrap(),
                "--new-instance",
            ]),
            Some(cwd),
        );
        assert_eq!(
            got,
            vec![
                Open::Image("/photos/a.jpg".into()),
                Open::Image("/photos/b.png".into()),
                Open::Image("/photos/c d.jpg".into()),
                Open::Workspace(dir),
            ]
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn logs_and_crash_reports_go_to_the_state_directory() {
        const HOME: &[(&str, &str)] = &[("HOME", "/home/me")];
        const RELATIVE: &[(&str, &str)] = &[("XDG_STATE_HOME", "state"), ("HOME", "/home/me")];
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_string())
            }
        };
        let xdg = env(&[("XDG_STATE_HOME", "/state"), ("HOME", "/home/me")]);
        assert_eq!(log_dir_with(xdg), Some("/state/helios/logs".into()));
        assert_eq!(crash_dir_with(xdg), Some("/state/helios/crashes".into()));
        // Without XDG_STATE_HOME, or a relative one: the home's.
        for vars in [HOME, RELATIVE] {
            assert_eq!(
                log_dir_with(env(vars)),
                Some("/home/me/.local/state/helios/logs".into())
            );
        }
        assert_eq!(log_dir_with(env(&[])), None);
    }

    #[cfg(unix)]
    #[test]
    fn links_open_absolute_paths_only() {
        assert_eq!(
            link("helios://open?path=/a%20b.jpg"),
            Ok(Open::Image("/a b.jpg".into()))
        );
        assert_eq!(
            link("HELIOS://workspace?path=%2Fshoot"),
            Ok(Open::Workspace("/shoot".into()))
        );
        let tmp = std::env::temp_dir();
        assert_eq!(
            link(&format!("helios://open?path={}", tmp.display())),
            Ok(Open::Workspace(tmp))
        );
        assert!(link("helios://open?path=rel.jpg").is_err());
        assert!(link("helios://delete?path=/a.jpg").is_err());
        assert!(link("helios://open").is_err());
        assert!(link("other://open?path=/a.jpg").is_err());
        assert!(link("helios://open?path=/a%zz").is_err());
    }
}
