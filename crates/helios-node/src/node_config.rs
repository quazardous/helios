//! A headless node's setup from one config file, with matching flags
//! (`docs/design/network-backup.md`, section 11): `helios-node --config
//! node.toml`.
//!
//! ```toml
//! library_root = "/srv/photos/library"
//! listen = ["/run/helios/node.sock", "tls://0.0.0.0:7879"]
//!
//! [[folders]]
//! path = "/srv/photos/archive"
//! # import = "in-place"   (the default; or "copy")
//!
//! [scan]
//! every = "6h"      # or "off": scanned at start and when asked only
//! workers = 1
//! watch = true      # inotify on the folders; false: the schedule only
//!
//! [[supports]]
//! path = "/mnt/backup"
//! role = "backup"
//! quota = "2TB"
//! class = "protected"
//! preferred = true
//!
//! [power]
//! busy_flag = "/run/helios/busy"
//!
//! [catalogue]
//! snapshot_every = "24h"            # catalogue.snapshotEvery, or "off"
//! snapshots_kept = 5                # catalogue.snapshotsKept
//! snapshots_kept_per_support = 5    # catalogue.snapshotsKeptPerSupport
//!
//! [settings]
//! "import.automatic.paused" = false
//! ```
//!
//! `[power] busy_flag` (off by default) names a file the node keeps only
//! while it does real work (a backup received or verified, a scan, an
//! import, an object transfer): a script that powers an idle machine off
//! skips its turn while the file is there (`docs/cli.md`).
//!
//! - **Precedence**: a flag wins over the file, the file over the
//!   defaults; a list given by flags (`--folder`, `--support`…) replaces
//!   the file's. `--set KEY=VALUE` still wins over every settings layer.
//! - **Where each value came from** is kept ([`Origin`]) and printed by
//!   `--print-config` ([`NodeConfig::print`]).
//! - **Refused** ([`NodeConfig::validate`]): an unknown key, a folder that
//!   does not exist, a bad quota, a support path that is not a folder, a
//!   declared folder overlapping a place Helios writes to (the library
//!   root, a support): declared folders are read, never written.
//! - **Declared folders** (`[[folders]]`) are what the node scans and
//!   imports on its own ([`crate::folder_scan`]): in place by default (the
//!   file stays where it is, recorded there), or copied into the library.
//!   `map_dirs` and `auto_import_dirs` (and `--map-dir`,
//!   `--auto-import-dir`) are deprecated aliases: each of their folders is
//!   a declared folder imported in place, and a note says so.
//! - **The supports** become volumes with their role ([`Supports`]): a
//!   detected volume mounted at the support's path takes the support's
//!   role, another path is added as a folder volume on the volume holding
//!   it. Their quota, class and preference are recorded on the
//!   volume ([`helios_storage::SupportTerms`]); placement does not read
//!   them yet.
//! - **`listen`** (and `--listen`) dispatches on its scheme
//!   ([`parse_listen`], [`LISTEN_SCHEMES`]): a bare path or `unix:///path`
//!   is the local socket, `tcp://127.0.0.1:PORT` a loopback port with a
//!   session token, `tls://HOST:PORT` the node-to-node link under TLS. The
//!   key takes one of them or a list, at most one socket and one TLS port;
//!   with no socket, the node's socket lies under the library root.
//! - Relative paths in the file are relative to the file's folder; in
//!   flags, to the working folder.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use helios_storage::{
    Identity, Role, SupportClass, SupportTerms, Volume, VolumeId, VolumeKind, Volumes,
};
use serde::Deserialize;

/// The vault's file under the library root.
pub const VAULT_FILE: &str = "library.helios";

/// The control socket under the library root, when no `listen` is given.
pub const DEFAULT_SOCKET: &str = "node.sock";

/// The schemes `listen` and `--listen` take; a bare path is a Unix socket.
pub const LISTEN_SCHEMES: &[&str] = &["unix", "tcp", "tls"];

/// What one `listen` value names ([`parse_listen`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenAt {
    /// The node's own socket: a path (`unix://` taken off) or
    /// `tcp://127.0.0.1:PORT`, as `helios_inspect::transport::Listen`
    /// reads it.
    Socket(String),
    /// The node-to-node link under TLS (`helios_node_core::tls`).
    Tls(SocketAddr),
}

/// Reads one `listen` value by its scheme: a bare path or `unix:///path`,
/// `tcp://127.0.0.1:PORT`, `tls://HOST:PORT`. Any other scheme is refused.
pub fn parse_listen(text: &str) -> Result<ListenAt, String> {
    let Some((scheme, rest)) = text.split_once("://") else {
        if text.is_empty() {
            return Err("listen: an empty address".into());
        }
        return Ok(ListenAt::Socket(text.to_string()));
    };
    match scheme {
        "unix" if rest.is_empty() => Err(format!("`{text}`: unix:// needs a path")),
        "unix" => Ok(ListenAt::Socket(rest.to_string())),
        "tcp" => {
            helios_inspect::transport::Listen::parse(text)?;
            Ok(ListenAt::Socket(text.to_string()))
        }
        "tls" => crate::tls::parse_listen(text).map(ListenAt::Tls),
        other => Err(format!(
            "`{text}`: unknown scheme `{other}`; listen takes a path, {}",
            LISTEN_SCHEMES
                .iter()
                .map(|s| match *s {
                    "unix" => "unix:///PATH",
                    "tcp" => "tcp://127.0.0.1:PORT",
                    _ => "tls://HOST:PORT",
                })
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Where a resolved value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Flag,
    /// An environment variable ([`ENV_LIBRARY_ROOT`], [`ENV_CONFIG`]).
    Env,
    File,
    Default,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Env => "env",
            Self::File => "file",
            Self::Default => "default",
        }
    }
}

/// The environment variable naming the library root, between the flag
/// and the config file.
pub const ENV_LIBRARY_ROOT: &str = "HELIOS_LIBRARY_ROOT";

/// The environment variable naming the config file, when `--config` is
/// not given.
pub const ENV_CONFIG: &str = "HELIOS_NODE_CONFIG";

/// Where an administrator reads how to choose the library root.
pub const ROOT_DOC: &str =
    "https://github.com/quazardous/helios/blob/main/docs/nas.md#choosing-the-library-root";

/// The refusal of a headless node given no library root: what the root
/// holds, the three ways to set it, where to read more.
pub fn no_root_message() -> String {
    format!(
        "no library root: a headless node never picks one on its own.\n\
         The library root holds the node's catalogue (library.helios), its previews, \
         its identity (certificate and key) and its state.\n\
         Set it one of three ways:\n  \
         --library-root DIR\n  \
         {ENV_LIBRARY_ROOT}=DIR in the environment (for the service: /etc/helios/node.env)\n  \
         library_root = \"DIR\" in the config file (/etc/helios/node.toml)\n\
         Choosing it: {ROOT_DOC}"
    )
}

/// What a library root holds at start ([`NodeConfig::check_root`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootState {
    /// Missing or empty: a new node, its root made on the first start.
    New,
    /// This node's own: the vault it opens lies there.
    Own,
}

/// Entries a root may hold and still count as empty: a file system's
/// `lost+found` (a fresh volume's mount point), and what a first start
/// cut short leaves before its vault exists (the socket, the `.helios`
/// folder).
const EMPTY_ENOUGH: &[&str] = &["lost+found", DEFAULT_SOCKET, ".helios"];

/// A desktop library's catalogue file (`helios-gui`).
const DESKTOP_LIBRARY: &str = "library.db";

/// A value and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sourced<T> {
    pub value: T,
    pub origin: Origin,
}

impl<T> Sourced<T> {
    fn new(value: T, origin: Origin) -> Self {
        Self { value, origin }
    }
}

/// What a support is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SupportRole {
    /// Copies there count.
    Backup,
    /// Kept for the long term.
    Archive,
    /// Known, but Helios writes no copy there.
    None,
}

impl SupportRole {
    fn parse(text: &str) -> Result<Self, String> {
        match text {
            "backup" => Ok(Self::Backup),
            "archive" => Ok(Self::Archive),
            "none" => Ok(Self::None),
            other => Err(format!(
                "unknown support role `{other}`: backup, archive or none"
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Archive => "archive",
            Self::None => "none",
        }
    }

    /// The volume roles it stands for.
    pub fn roles(self) -> BTreeSet<Role> {
        match self {
            Self::Backup => BTreeSet::from([Role::Backup]),
            Self::Archive => BTreeSet::from([Role::Archive]),
            Self::None => BTreeSet::new(),
        }
    }
}

/// A place the node may write copies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    pub path: PathBuf,
    pub role: SupportRole,
    /// Bytes Helios may fill.
    pub quota: Option<u64>,
    /// How safe it is; `normal` unless said.
    pub class: SupportClass,
    pub preferred: bool,
}

impl Support {
    /// A `--support` flag's value: `path,role=backup,quota=2TB,class=protected,preferred`.
    pub fn parse_flag(text: &str) -> Result<Self, String> {
        let mut parts = text.split(',');
        let path = parts.next().unwrap_or_default().trim();
        if path.is_empty() {
            return Err(format!("--support `{text}`: the path comes first"));
        }
        let mut support = Self {
            path: absolute(Path::new(path), None),
            role: SupportRole::Backup,
            quota: None,
            class: SupportClass::Normal,
            preferred: false,
        };
        for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let bad = |e: String| format!("--support `{text}`: {e}");
            match key {
                "role" => support.role = SupportRole::parse(value).map_err(bad)?,
                "quota" => support.quota = Some(parse_quota(value).map_err(bad)?),
                "class" => support.class = SupportClass::parse(value).map_err(bad)?,
                "preferred" => {
                    support.preferred = match value {
                        "" | "true" => true,
                        "false" => false,
                        v => return Err(bad(format!("preferred takes true or false, got `{v}`"))),
                    };
                }
                other => {
                    return Err(bad(format!(
                        "unknown key `{other}`: role, quota, class or preferred"
                    )));
                }
            }
        }
        Ok(support)
    }

    /// Its terms, as recorded on its volume.
    pub fn terms(&self) -> SupportTerms {
        SupportTerms {
            quota: self.quota,
            class: self.class,
            preferred: self.preferred,
        }
    }

    fn describe(&self) -> String {
        let mut out = format!("{} role={}", self.path.display(), self.role.name());
        if let Some(q) = self.quota {
            let _ = write!(out, " quota={q}");
        }
        let _ = write!(out, " class={}", self.class.name());
        if self.preferred {
            out.push_str(" preferred");
        }
        out
    }
}

/// How a declared folder's photos come into the library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderImport {
    /// Recorded where they are: nothing is copied, nothing written there.
    #[default]
    InPlace,
    /// Copied into the library folder; the folder is still only read.
    Copy,
}

impl FolderImport {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "in-place" => Ok(Self::InPlace),
            "copy" => Ok(Self::Copy),
            other => Err(format!("unknown import `{other}`: in-place or copy")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::InPlace => "in-place",
            Self::Copy => "copy",
        }
    }
}

/// A folder the node reaches, scans and imports on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub import: FolderImport,
}

impl Folder {
    /// A folder imported in place.
    pub fn in_place(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            import: FolderImport::InPlace,
        }
    }

    /// A `--folder` flag's value: `path`, or `path,import=copy`.
    pub fn parse_flag(text: &str) -> Result<Self, String> {
        let mut parts = text.split(',');
        let path = parts.next().unwrap_or_default().trim();
        if path.is_empty() {
            return Err(format!("--folder `{text}`: the path comes first"));
        }
        let mut folder = Self::in_place(absolute(Path::new(path), None));
        for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
            let bad = |e: String| format!("--folder `{text}`: {e}");
            match part.split_once('=') {
                Some(("import", v)) => folder.import = FolderImport::parse(v).map_err(bad)?,
                _ => return Err(bad(format!("unknown key `{part}`: import"))),
            }
        }
        Ok(folder)
    }
}

/// When and how hard the node scans its declared folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanTerms {
    /// Between two scans (the first one runs at start); `None` (`off`):
    /// no scheduled scan, only the one at start and those asked for.
    pub every: Option<std::time::Duration>,
    /// Threads hashing new files at once.
    pub workers: usize,
    /// Watch the folders (inotify) and scan the files touched once they
    /// settle; the schedule stays the fallback.
    pub watch: bool,
}

impl Default for ScanTerms {
    fn default() -> Self {
        Self {
            every: Some(std::time::Duration::from_hours(6)),
            workers: 1,
            watch: true,
        }
    }
}

/// `[scan] every`: a duration, or `off` (no scheduled scan).
pub fn parse_every_or_off(text: &str) -> Result<Option<std::time::Duration>, String> {
    if text.trim().eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    parse_every(text).map(Some)
}

/// An on/off switch: `on`, `off`, `true`, `false`, `yes`, `no`.
pub fn parse_switch(text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" => Ok(true),
        "off" | "false" | "no" => Ok(false),
        _ => Err(format!("bad switch `{text}`: on or off")),
    }
}

/// A duration: a number and a unit, `s`, `m`, `h` or `d` (`6h`, `30m`).
pub fn parse_every(text: &str) -> Result<std::time::Duration, String> {
    let t = text.trim();
    let bad = || format!("bad duration `{text}`: a number and s, m, h or d, such as 6h");
    let split = t.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?;
    let n: u64 = t[..split].parse().map_err(|_| bad())?;
    let scale = match t[split..].trim() {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err(bad()),
    };
    if n == 0 {
        return Err(bad());
    }
    Ok(std::time::Duration::from_secs(n * scale))
}

/// A quota: bytes, or a number with a unit (`2TB`, `500 GB`, `1.5TiB`;
/// decimal units are powers of 1000, binary ones of 1024).
pub fn parse_quota(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (number, unit) = (&t[..split], t[split..].trim());
    let bad = || format!("bad quota `{text}`: a size such as 500GB or 2TB");
    let n: f64 = number.parse().map_err(|_| bad())?;
    let scale: f64 = match unit.to_ascii_uppercase().as_str() {
        "" | "B" => 1.0,
        "KB" | "K" => 1e3,
        "MB" | "M" => 1e6,
        "GB" | "G" => 1e9,
        "TB" | "T" => 1e12,
        "PB" | "P" => 1e15,
        "KIB" => 1024.0,
        "MIB" => 1024f64.powi(2),
        "GIB" => 1024f64.powi(3),
        "TIB" => 1024f64.powi(4),
        "PIB" => 1024f64.powi(5),
        _ => return Err(bad()),
    };
    let bytes = n * scale;
    if !bytes.is_finite() || bytes < 1.0 {
        return Err(bad());
    }
    Ok(bytes as u64)
}

/// The settings flags give, before the file is read.
#[derive(Clone, Debug, Default)]
pub struct Flags {
    pub config: Option<PathBuf>,
    pub library_root: Option<PathBuf>,
    /// `--folder`, and the deprecated `--map-dir` and `--auto-import-dir`.
    pub folders: Vec<Folder>,
    /// The deprecated flags given, each a note.
    pub deprecated: Vec<String>,
    pub supports: Vec<Support>,
    /// `--listen PATH`, `--listen unix://…`/`tcp://…`, or `--socket`.
    pub listen: Option<String>,
    /// `--listen tls://HOST:PORT`.
    pub tls: Option<SocketAddr>,
    /// `--vault`.
    pub vault: Option<PathBuf>,
    /// `--scan-every`: a duration, or `off`.
    pub scan_every: Option<String>,
    /// `--scan-watch`: `on` or `off`.
    pub scan_watch: Option<String>,
    /// `--busy-flag`.
    pub busy_flag: Option<PathBuf>,
}

/// The file, as written.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    library_root: Option<PathBuf>,
    #[serde(default)]
    folders: Option<Vec<FileFolder>>,
    #[serde(default)]
    scan: Option<FileScan>,
    /// Deprecated: `[[folders]]` imported in place.
    #[serde(default)]
    map_dirs: Option<Vec<PathBuf>>,
    /// Deprecated: `[[folders]]` imported in place.
    #[serde(default)]
    auto_import_dirs: Option<Vec<PathBuf>>,
    #[serde(default)]
    supports: Option<Vec<FileSupport>>,
    listen: Option<FileListen>,
    #[serde(default)]
    power: Option<FilePower>,
    #[serde(default)]
    catalogue: Option<FileCatalogue>,
    settings: Option<toml::Table>,
}

/// The file's `listen`: one value or a list.
#[derive(Deserialize)]
#[serde(untagged)]
enum FileListen {
    One(String),
    Many(Vec<String>),
}

/// The file's `[power]` table.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePower {
    busy_flag: Option<PathBuf>,
}

/// `[catalogue]`: the node's catalogue snapshots
/// (`helios_node_core::catalogue`), the desktop's settings of the same
/// names.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileCatalogue {
    #[serde(default)]
    snapshot_every: Option<String>,
    #[serde(default)]
    snapshots_kept: Option<usize>,
    #[serde(default)]
    snapshots_kept_per_support: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFolder {
    path: PathBuf,
    #[serde(default)]
    import: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileScan {
    #[serde(default)]
    every: Option<String>,
    #[serde(default)]
    workers: Option<usize>,
    #[serde(default)]
    watch: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSupport {
    path: PathBuf,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    quota: Option<Quota>,
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    preferred: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Quota {
    Bytes(u64),
    Text(String),
}

/// A node's resolved setup.
#[derive(Clone, Debug)]
pub struct NodeConfig {
    /// The config file read, if any: `--config`, else [`ENV_CONFIG`].
    pub file: Option<PathBuf>,
    /// Where the config file's name came from.
    pub file_origin: Origin,
    pub library_root: Sourced<Option<PathBuf>>,
    /// The vault file: `--vault`, else `library.helios` under the root.
    pub vault: Sourced<Option<PathBuf>>,
    /// The declared folders the node scans and imports.
    pub folders: Sourced<Vec<Folder>>,
    pub scan: Sourced<ScanTerms>,
    /// What the setup used that is deprecated, each a note.
    pub deprecated: Vec<String>,
    pub supports: Sourced<Vec<Support>>,
    /// A socket path or an address (`tcp://…`).
    pub listen: Sourced<Option<String>>,
    /// The node-to-node TLS port (`tls://…`), if served.
    pub tls: Sourced<Option<SocketAddr>>,
    /// The file kept while the node does real work (`[power]
    /// busy_flag`); none by default.
    pub busy_flag: Sourced<Option<PathBuf>>,
    /// The catalogue snapshots' schedule and retention (`[catalogue]`).
    pub catalogue: Sourced<helios_node_core::catalogue::Terms>,
    /// The file's `[settings]` table, as TOML text.
    pub settings: Option<String>,
}

impl NodeConfig {
    /// A headless node's setup: from a config file or a library root, not
    /// the bare `--socket` a client gives the node it starts for a while.
    /// Its `listen` socket serves the command endpoint too.
    pub fn is_headless(&self) -> bool {
        self.file.is_some() || self.library_root.value.is_some()
    }
}

/// `path` made absolute: against `base` (the file's folder), else the
/// working folder; `.` and `..` folded.
fn absolute(path: &Path, base: Option<&Path>) -> PathBuf {
    let joined = match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl NodeConfig {
    /// Resolves `flags` over the config file they name, if any, with
    /// this process's environment ([`Self::resolve_with`]).
    pub fn resolve(flags: &Flags) -> Result<Self, String> {
        Self::resolve_with(flags, |name| std::env::var(name).ok())
    }

    /// Resolves `flags`, the environment `env` gives and the config file.
    /// The library root comes from `--library-root`, then
    /// [`ENV_LIBRARY_ROOT`], then the file's `library_root`; the file from
    /// `--config`, then [`ENV_CONFIG`]. The environment is read only for
    /// a node started as a service: one a client starts names its socket
    /// or its vault (`--socket`, `--listen`, `--vault`) and is set up by
    /// its flags alone.
    pub fn resolve_with(
        flags: &Flags,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let service = flags.listen.is_none() && flags.vault.is_none();
        let env = |name: &str| {
            if service {
                env(name)
                    .filter(|v| !v.trim().is_empty())
                    .map(PathBuf::from)
            } else {
                None
            }
        };
        let (config, file_origin) = match (&flags.config, env(ENV_CONFIG)) {
            (Some(c), _) => (Some(c.clone()), Origin::Flag),
            (None, Some(c)) => (Some(c), Origin::Env),
            (None, None) => (None, Origin::Default),
        };
        let (file, base) = match &config {
            None => (File::default(), None),
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let file: File =
                    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                let base = absolute(path, None)
                    .parent()
                    .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
                (file, Some(base))
            }
        };
        let base = base.as_deref();
        let in_file = |p: &PathBuf| absolute(p, base);
        let pick = |flag: Option<PathBuf>, file: Option<PathBuf>| match (flag, file) {
            (Some(v), _) => Sourced::new(Some(v), Origin::Flag),
            (None, Some(v)) => Sourced::new(Some(v), Origin::File),
            (None, None) => Sourced::new(None, Origin::Default),
        };
        let mut deprecated = flags.deprecated.clone();
        let folders = if !flags.folders.is_empty() {
            Sourced::new(flags.folders.clone(), Origin::Flag)
        } else if file.folders.is_some()
            || file.map_dirs.is_some()
            || file.auto_import_dirs.is_some()
        {
            let mut out = Vec::new();
            for f in file.folders.iter().flatten() {
                let import = match &f.import {
                    None => FolderImport::InPlace,
                    Some(i) => FolderImport::parse(i)
                        .map_err(|e| format!("folder {}: {e}", f.path.display()))?,
                };
                out.push(Folder {
                    path: in_file(&f.path),
                    import,
                });
            }
            for (key, list) in [
                ("map_dirs", &file.map_dirs),
                ("auto_import_dirs", &file.auto_import_dirs),
            ] {
                if let Some(list) = list {
                    deprecated.push(format!(
                        "{key} is deprecated: write [[folders]] (path = \"…\", import = \"in-place\"); its folders are imported in place"
                    ));
                    out.extend(list.iter().map(|p| Folder::in_place(in_file(p))));
                }
            }
            Sourced::new(out, Origin::File)
        } else {
            Sourced::new(Vec::new(), Origin::Default)
        };
        let mut scan = match &file.scan {
            None => Sourced::new(ScanTerms::default(), Origin::Default),
            Some(s) => {
                let mut terms = ScanTerms::default();
                if let Some(every) = &s.every {
                    terms.every =
                        parse_every_or_off(every).map_err(|e| format!("[scan] every: {e}"))?;
                }
                if let Some(workers) = s.workers {
                    if workers == 0 {
                        return Err("[scan] workers: at least 1".into());
                    }
                    terms.workers = workers;
                }
                if let Some(watch) = s.watch {
                    terms.watch = watch;
                }
                Sourced::new(terms, Origin::File)
            }
        };
        if let Some(every) = &flags.scan_every {
            scan.value.every =
                parse_every_or_off(every).map_err(|e| format!("--scan-every: {e}"))?;
            scan.origin = Origin::Flag;
        }
        if let Some(watch) = &flags.scan_watch {
            scan.value.watch = parse_switch(watch).map_err(|e| format!("--scan-watch: {e}"))?;
            scan.origin = Origin::Flag;
        }
        let library_root = match (&flags.library_root, env(ENV_LIBRARY_ROOT)) {
            (Some(p), _) => Sourced::new(Some(absolute(p, None)), Origin::Flag),
            (None, Some(p)) => Sourced::new(Some(absolute(&p, None)), Origin::Env),
            (None, None) => pick(None, file.library_root.as_ref().map(in_file)),
        };
        let vault = match (&flags.vault, &library_root.value) {
            (Some(v), _) => Sourced::new(Some(absolute(v, None)), Origin::Flag),
            (None, Some(root)) => Sourced::new(Some(root.join(VAULT_FILE)), Origin::Default),
            (None, None) => Sourced::new(None, Origin::Default),
        };
        let supports = if !flags.supports.is_empty() {
            Sourced::new(flags.supports.clone(), Origin::Flag)
        } else if let Some(listed) = &file.supports {
            let mut out = Vec::new();
            for s in listed {
                let path = in_file(&s.path);
                let at = |e: String| format!("support {}: {e}", s.path.display());
                out.push(Support {
                    role: match &s.role {
                        None => SupportRole::Backup,
                        Some(r) => SupportRole::parse(r).map_err(at)?,
                    },
                    quota: match &s.quota {
                        None => None,
                        Some(Quota::Bytes(b)) => Some(*b),
                        Some(Quota::Text(t)) => Some(parse_quota(t).map_err(at)?),
                    },
                    class: match &s.class {
                        None => SupportClass::Normal,
                        Some(c) => SupportClass::parse(c).map_err(at)?,
                    },
                    preferred: s.preferred,
                    path,
                });
            }
            Sourced::new(out, Origin::File)
        } else {
            Sourced::new(Vec::new(), Origin::Default)
        };
        let (mut file_socket, mut file_tls) = (None, None);
        let values = match &file.listen {
            None => Vec::new(),
            Some(FileListen::One(v)) => vec![v.clone()],
            Some(FileListen::Many(v)) => v.clone(),
        };
        for v in &values {
            match parse_listen(v)? {
                ListenAt::Socket(s) => {
                    if file_socket.replace(s).is_some() {
                        return Err("listen: two sockets given: give one".into());
                    }
                }
                ListenAt::Tls(a) => {
                    if file_tls.replace(a).is_some() {
                        return Err("listen: two tls:// ports given: give one".into());
                    }
                }
            }
        }
        let tls = match (flags.tls, file_tls) {
            (Some(a), _) => Sourced::new(Some(a), Origin::Flag),
            (None, Some(a)) => Sourced::new(Some(a), Origin::File),
            (None, None) => Sourced::new(None, Origin::Default),
        };
        let listen = match (&flags.listen, &file_socket, &library_root.value) {
            (Some(l), _, _) => Sourced::new(Some(l.clone()), Origin::Flag),
            (None, Some(l), _) => {
                // A socket path in the file is relative to the file.
                let l = if l.contains("://") {
                    l.clone()
                } else {
                    in_file(&PathBuf::from(l)).display().to_string()
                };
                Sourced::new(Some(l), Origin::File)
            }
            (None, None, Some(root)) => Sourced::new(
                Some(root.join(DEFAULT_SOCKET).display().to_string()),
                Origin::Default,
            ),
            (None, None, None) => Sourced::new(None, Origin::Default),
        };
        let busy_flag = pick(
            flags.busy_flag.as_deref().map(|p| absolute(p, None)),
            file.power
                .as_ref()
                .and_then(|p| p.busy_flag.as_ref())
                .map(in_file),
        );
        let catalogue = match &file.catalogue {
            None => Sourced::new(
                helios_node_core::catalogue::Terms::default(),
                Origin::Default,
            ),
            Some(c) => {
                let mut terms = helios_node_core::catalogue::Terms::default();
                if let Some(every) = &c.snapshot_every {
                    terms.every = parse_every_or_off(every)
                        .map_err(|e| format!("[catalogue] snapshot_every: {e}"))?;
                }
                for (key, given, to) in [
                    ("snapshots_kept", c.snapshots_kept, &mut terms.kept),
                    (
                        "snapshots_kept_per_support",
                        c.snapshots_kept_per_support,
                        &mut terms.kept_per_support,
                    ),
                ] {
                    if let Some(n) = given {
                        if n == 0 {
                            return Err(format!("[catalogue] {key}: at least 1"));
                        }
                        *to = n;
                    }
                }
                Sourced::new(terms, Origin::File)
            }
        };
        let settings = match file.settings {
            None => None,
            Some(table) => Some(toml::to_string(&table).map_err(|e| format!("[settings]: {e}"))?),
        };
        Ok(Self {
            file: config,
            file_origin,
            library_root,
            vault,
            folders,
            scan,
            deprecated,
            supports,
            listen,
            tls,
            busy_flag,
            catalogue,
            settings,
        })
    }

    /// Refuses a setup the node cannot run: a folder missing, a support
    /// that is not a folder, a declared folder where Helios writes.
    pub fn validate(&self) -> Result<(), String> {
        let folder = |what: &str, p: &Path| -> Result<(), String> {
            match std::fs::metadata(p) {
                Err(_) => Err(format!("{what} {}: no such folder", p.display())),
                Ok(m) if !m.is_dir() => Err(format!("{what} {}: not a folder", p.display())),
                Ok(_) => Ok(()),
            }
        };
        if let Some(root) = &self.library_root.value {
            if root.exists() {
                folder("library_root", root)?;
            } else {
                // Created on the first run, in a folder that exists.
                let parent = root.parent().unwrap_or(Path::new("/"));
                folder("library_root's parent", parent)?;
            }
        }
        for d in &self.folders.value {
            folder("folder", &d.path)?;
        }
        for s in &self.supports.value {
            folder("support", &s.path)?;
        }
        // Declared folders are read only: no place Helios writes to may lie
        // in one, nor hold one.
        let mut writes: Vec<(&str, &Path)> = self
            .supports
            .value
            .iter()
            .map(|s| ("support", s.path.as_path()))
            .collect();
        if let Some(root) = &self.library_root.value {
            writes.push(("library_root", root));
        }
        for map in self.folders.value.iter().map(|f| &f.path) {
            for (what, place) in &writes {
                if place.starts_with(map) || map.starts_with(place) {
                    return Err(format!(
                        "folder {} overlaps the {what} {}: a declared folder is read only, Helios never writes there",
                        map.display(),
                        place.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether this setup must name a library root to start: a headless
    /// node's (a config file), or one given no socket nor vault at all. A
    /// node a client starts on its own socket needs none.
    pub fn needs_root(&self) -> bool {
        self.library_root.value.is_none()
            && (self.file.is_some() || (self.listen.value.is_none() && self.vault.value.is_none()))
    }

    /// The start-up checks of the library root, with plain reasons: it is
    /// writable by the node's user, and either missing or empty (a new
    /// node, made here) or this node's own (it holds the vault the node
    /// opens). A folder holding other things, another node's vault or a
    /// desktop library is refused. Makes the root when it is missing.
    pub fn check_root(&self) -> Result<Option<RootState>, String> {
        let Some(root) = &self.library_root.value else {
            return Ok(None);
        };
        let shown = root.display();
        let user = std::env::var("USER").unwrap_or_else(|_| "the node's user".into());
        let not_writable = |e: std::io::Error| {
            format!(
                "library_root {shown} is not writable by {user} ({e}): give that user the folder \
                 (chown) and, under systemd, list it in the service's ReadWritePaths"
            )
        };
        if !root.exists() {
            std::fs::create_dir_all(root).map_err(not_writable)?;
            return Ok(Some(RootState::New));
        }
        let probe = root.join(format!(".helios-write-check-{}", std::process::id()));
        std::fs::write(&probe, b"").map_err(not_writable)?;
        let _ = std::fs::remove_file(&probe);
        let names: Vec<String> = std::fs::read_dir(root)
            .map_err(|e| format!("library_root {shown}: {e}"))?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let own_vault = root.join(VAULT_FILE);
        if names.iter().any(|n| n == VAULT_FILE) {
            return match &self.vault.value {
                Some(v) if *v != own_vault => Err(format!(
                    "library_root {shown} is another node's root: it holds that node's catalogue \
                     and identity ({VAULT_FILE}), while this node opens {}. A root belongs to one \
                     node: choose an empty folder, or start this node on that root without --vault",
                    v.display()
                )),
                _ => Ok(Some(RootState::Own)),
            };
        }
        if names.iter().any(|n| n == DESKTOP_LIBRARY) {
            return Err(format!(
                "library_root {shown} is a desktop library's folder ({DESKTOP_LIBRARY}), not a \
                 node's root: a node keeps a library of its own; choose an empty folder"
            ));
        }
        let others: Vec<&String> = names
            .iter()
            .filter(|n| !EMPTY_ENOUGH.contains(&n.as_str()))
            .collect();
        if others.is_empty() {
            return Ok(Some(RootState::New));
        }
        let sample: Vec<&str> = others.iter().take(3).map(|n| n.as_str()).collect();
        Err(format!(
            "library_root {shown} is not empty and is not a Helios library root (it holds {}{}): \
             the root is the node's own folder, never a folder of photos; choose an empty or \
             missing folder (made on the first start), or the root this node already uses",
            sample.join(", "),
            if others.len() > 3 { ", …" } else { "" }
        ))
    }

    /// Whether Helios may write at `path`: never under a declared folder.
    pub fn may_write(&self, path: &Path) -> bool {
        !self.folders.value.iter().any(|f| path.starts_with(&f.path))
    }

    /// The resolved setup, one value a line with where it came from.
    pub fn print(&self, sets: &[(String, String)]) -> String {
        let mut out = String::new();
        let one = |o: &mut String, key: &str, v: Option<String>, origin: Origin| {
            let _ = writeln!(
                o,
                "{key} = {}  ({})",
                v.unwrap_or_else(|| "(none)".into()),
                origin.name()
            );
        };
        if let Some(f) = &self.file {
            let _ = writeln!(
                out,
                "config = {}  ({})",
                f.display(),
                self.file_origin.name()
            );
        }
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string());
        one(
            &mut out,
            "library_root",
            path(&self.library_root.value),
            self.library_root.origin,
        );
        one(
            &mut out,
            "vault",
            path(&self.vault.value),
            self.vault.origin,
        );
        one(
            &mut out,
            "listen",
            self.listen.value.clone(),
            self.listen.origin,
        );
        one(
            &mut out,
            "tls",
            self.tls.value.map(|a| format!("tls://{a}")),
            self.tls.origin,
        );
        if self.busy_flag.value.is_some() {
            one(
                &mut out,
                "power.busy_flag",
                path(&self.busy_flag.value),
                self.busy_flag.origin,
            );
        }
        let _ = writeln!(
            out,
            "folders = {}  ({})",
            self.folders.value.len(),
            self.folders.origin.name()
        );
        for f in &self.folders.value {
            let _ = writeln!(out, "  {} import={}", f.path.display(), f.import.name());
        }
        let c = &self.catalogue.value;
        let _ = writeln!(
            out,
            "catalogue = snapshot_every={} kept={} kept_per_support={}  ({})",
            c.every
                .map_or_else(|| "off".to_string(), |e| format!("{}s", e.as_secs())),
            c.kept,
            c.kept_per_support,
            self.catalogue.origin.name()
        );
        let _ = writeln!(
            out,
            "scan = every={} workers={} watch={}  ({})",
            self.scan
                .value
                .every
                .map_or_else(|| "off".to_string(), |e| format!("{}s", e.as_secs())),
            self.scan.value.workers,
            if self.scan.value.watch { "on" } else { "off" },
            self.scan.origin.name()
        );
        let _ = writeln!(
            out,
            "supports = {}  ({})",
            self.supports.value.len(),
            self.supports.origin.name()
        );
        for s in &self.supports.value {
            let _ = writeln!(out, "  {}", s.describe());
        }
        match &self.settings {
            Some(text) => {
                let _ = writeln!(out, "settings  (file)");
                for line in text.lines().filter(|l| !l.trim().is_empty()) {
                    let _ = writeln!(out, "  {line}");
                }
            }
            None => {
                let _ = writeln!(out, "settings = (none)  (default)");
            }
        }
        for (k, v) in sets {
            let _ = writeln!(out, "set {k} = {v}  (flag)");
        }
        for note in &self.deprecated {
            let _ = writeln!(out, "deprecated: {note}");
        }
        out
    }

    /// The machine's volumes with the supports applied ([`Supports`]).
    pub fn volumes(&self, detected: Arc<dyn Volumes>) -> Arc<dyn Volumes> {
        if self.supports.value.is_empty() {
            return detected;
        }
        Arc::new(Supports {
            detected,
            applied: self.supports.value.clone(),
            node: helios_storage::node(),
        })
    }
}

/// The machine's volumes with a node's supports applied: a detected
/// volume mounted at a support's path takes its role and terms; another
/// path is added as a folder volume, identified by the volume holding it
/// and that volume's drive (two folders of one disk are not two copies).
pub struct Supports {
    detected: Arc<dyn Volumes>,
    applied: Vec<Support>,
    node: String,
}

impl Supports {
    /// The volume `support` stands for, among the `detected` ones.
    pub fn volume_of(support: &Support, detected: &[Volume], node: &str) -> Volume {
        let mut volume = if let Some(v) = detected
            .iter()
            .find(|v| v.mount.as_deref() == Some(support.path.as_path()))
        {
            v.clone()
        } else {
            let holder = helios_storage::registry::holding(detected, &support.path);
            let label = support.path.file_name().map_or_else(
                || support.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let id = match holder {
                Some(h) => {
                    let rel = h
                        .mount
                        .as_deref()
                        .and_then(|m| support.path.strip_prefix(m).ok())
                        .unwrap_or(&support.path);
                    format!("folder:{}:{}", h.id, rel.display())
                }
                None => format!("folder:{node}:{}", support.path.display()),
            };
            Volume {
                id: VolumeId(id),
                identified_by: holder.map_or(Identity::Weak, |h| h.identified_by),
                name: label.clone(),
                label: Some(label),
                kind: holder.map_or(VolumeKind::Internal, |h| h.kind),
                roles: BTreeSet::new(),
                drive: holder.and_then(|h| h.drive.clone()),
                capacity: holder.and_then(|h| h.capacity),
                free: helios_storage::detect::free_space(&support.path)
                    .or_else(|| holder.and_then(|h| h.free)),
                mount: Some(support.path.clone()),
                node: holder.map_or_else(|| Some(node.to_string()), |h| h.node.clone()),
                last_seen: None,
                has_dcim: false,
                off_site: false,
                raid: false,
                support: None,
            }
        };
        volume.roles = support.role.roles();
        volume.support = Some(support.terms());
        volume
    }
}

impl Volumes for Supports {
    fn volumes(&self) -> Vec<Volume> {
        let mut all = self.detected.volumes();
        let mut added = Vec::new();
        for s in &self.applied {
            let v = Self::volume_of(s, &all, &self.node);
            match all.iter_mut().find(|d| d.id == v.id) {
                Some(d) => *d = v,
                None => added.push(v),
            }
        }
        all.extend(added);
        all
    }
}

/// Seeds the supports' volumes in `vault` the first time it meets them
/// (`helios_storage::registry::seed`): their roles and terms; once
/// known, the vault's values are the reference.
pub fn seed_supports<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    volumes: &dyn Volumes,
    supports: &[Support],
    now: u64,
) -> Result<Vec<Volume>, String> {
    let all = volumes.volumes();
    let node = helios_storage::node();
    supports
        .iter()
        .map(|s| {
            let v = all
                .iter()
                .find(|v| v.mount.as_deref() == Some(s.path.as_path()))
                .cloned()
                .unwrap_or_else(|| Supports::volume_of(s, &all, &node));
            helios_storage::registry::seed(vault, &v, &node, now)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotas_read_with_their_unit() {
        assert_eq!(parse_quota("2TB"), Ok(2_000_000_000_000));
        assert_eq!(parse_quota("500 GB"), Ok(500_000_000_000));
        assert_eq!(parse_quota("1TiB"), Ok(1 << 40));
        assert_eq!(parse_quota("4096"), Ok(4096));
        assert!(parse_quota("2XB").is_err());
        assert!(parse_quota("lots").is_err());
        assert!(parse_quota("0").is_err());
    }

    #[test]
    fn listen_takes_a_path_and_the_unix_scheme_as_the_socket() {
        assert_eq!(
            parse_listen("/run/helios/node.sock"),
            Ok(ListenAt::Socket("/run/helios/node.sock".into()))
        );
        assert_eq!(
            parse_listen("unix:///run/helios/node.sock"),
            Ok(ListenAt::Socket("/run/helios/node.sock".into()))
        );
        assert!(parse_listen("unix://").is_err());
    }

    #[test]
    fn listen_takes_a_loopback_tcp_port() {
        assert_eq!(
            parse_listen("tcp://127.0.0.1:7878"),
            Ok(ListenAt::Socket("tcp://127.0.0.1:7878".into()))
        );
        assert!(parse_listen("tcp://0.0.0.0:7878").is_err());
    }

    #[test]
    fn listen_takes_a_tls_port() {
        assert_eq!(
            parse_listen("tls://0.0.0.0:7879"),
            Ok(ListenAt::Tls("0.0.0.0:7879".parse().unwrap()))
        );
        assert!(parse_listen("tls://nowhere").is_err());
    }

    #[test]
    fn listen_refuses_an_unknown_scheme() {
        let e = parse_listen("http://0.0.0.0:80").unwrap_err();
        assert!(e.contains("unknown scheme `http`"), "{e}");
        assert!(e.contains("tls://HOST:PORT"), "{e}");
        assert!(parse_listen("").is_err());
    }

    #[test]
    fn the_file_listen_takes_a_socket_and_a_tls_port() {
        let dir = std::env::temp_dir().join(format!("helios-listen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("node.toml");
        std::fs::write(&file, "listen = [\"node.sock\", \"tls://0.0.0.0:7879\"]\n").unwrap();
        let flags = Flags {
            config: Some(file.clone()),
            ..Flags::default()
        };
        let node = NodeConfig::resolve(&flags).unwrap();
        assert_eq!(node.tls.value, Some("0.0.0.0:7879".parse().unwrap()));
        assert_eq!(node.tls.origin, Origin::File);
        assert!(node.listen.value.as_deref().unwrap().ends_with("node.sock"));
        // A tls:// flag wins over the file's, the socket stays the file's.
        let flags = Flags {
            tls: Some("127.0.0.1:9000".parse().unwrap()),
            ..flags
        };
        let node = NodeConfig::resolve(&flags).unwrap();
        assert_eq!(node.tls.origin, Origin::Flag);
        assert_eq!(node.listen.origin, Origin::File);
        std::fs::write(&file, "listen = \"ftp://x:1\"\n").unwrap();
        assert!(
            NodeConfig::resolve(&flags)
                .unwrap_err()
                .contains("unknown scheme")
        );
        std::fs::write(&file, "listen = [\"a.sock\", \"b.sock\"]\n").unwrap();
        assert!(NodeConfig::resolve(&flags).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_support_flag_reads_its_keys() {
        let s =
            Support::parse_flag("/mnt/b,role=archive,quota=2TB,class=protected,preferred").unwrap();
        assert_eq!(s.path, PathBuf::from("/mnt/b"));
        assert_eq!(s.role, SupportRole::Archive);
        assert_eq!(s.quota, Some(2_000_000_000_000));
        assert_eq!(s.class, SupportClass::Protected);
        assert!(s.preferred);
        assert!(Support::parse_flag("/mnt/b,colour=red").is_err());
        assert!(Support::parse_flag("/mnt/b,role=scratch").is_err());
        assert!(Support::parse_flag("/mnt/b,class=solid").is_err());
        assert_eq!(
            Support::parse_flag("/mnt/b").unwrap().class,
            SupportClass::Normal
        );
    }
}
