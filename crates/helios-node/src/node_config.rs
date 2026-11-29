//! A headless node's setup from one config file, with matching flags
//! (`docs/design/network-backup.md`, section 11): `helios-node --config
//! node.toml`.
//!
//! ```toml
//! library_root = "/srv/photos/library"
//! map_dirs = ["/srv/photos/archive"]
//! auto_import_dirs = ["/srv/photos/incoming"]
//! listen = "/run/helios/node.sock"
//!
//! [[supports]]
//! path = "/mnt/backup"
//! role = "backup"
//! quota = "2TB"
//! class = "protected"
//! preferred = true
//!
//! [settings]
//! "import.automatic.paused" = false
//! ```
//!
//! - **Precedence**: a flag wins over the file, the file over the
//!   defaults; a list given by flags (`--map-dir`, `--support`…) replaces
//!   the file's. `--set KEY=VALUE` still wins over every settings layer.
//! - **Where each value came from** is kept ([`Origin`]) and printed by
//!   `--print-config` ([`NodeConfig::print`]).
//! - **Refused** ([`NodeConfig::validate`]): an unknown key, a folder that
//!   does not exist, a bad quota, a support path that is not a folder, a
//!   mapped folder overlapping a place Helios writes to (the library root,
//!   a support): mapped folders are read, never written.
//! - **The supports** become volumes with their role ([`Supports`]): a
//!   detected volume mounted at the support's path takes the support's
//!   role, another path is added as a folder volume on the volume holding
//!   it. Their quota, class and preference are recorded on the
//!   volume ([`helios_storage::SupportTerms`]); placement does not read
//!   them yet.
//! - Relative paths in the file are relative to the file's folder; in
//!   flags, to the working folder.

use std::collections::BTreeSet;
use std::fmt::Write as _;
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

/// Where a resolved value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Flag,
    File,
    Default,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::File => "file",
            Self::Default => "default",
        }
    }
}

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
    pub map_dirs: Vec<PathBuf>,
    pub auto_import_dirs: Vec<PathBuf>,
    pub supports: Vec<Support>,
    /// `--listen`, or `--socket`.
    pub listen: Option<String>,
    /// `--vault`.
    pub vault: Option<PathBuf>,
}

/// The file, as written.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    library_root: Option<PathBuf>,
    #[serde(default)]
    map_dirs: Option<Vec<PathBuf>>,
    #[serde(default)]
    auto_import_dirs: Option<Vec<PathBuf>>,
    #[serde(default)]
    supports: Option<Vec<FileSupport>>,
    listen: Option<String>,
    settings: Option<toml::Table>,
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
    /// The config file read, if any.
    pub file: Option<PathBuf>,
    pub library_root: Sourced<Option<PathBuf>>,
    /// The vault file: `--vault`, else `library.helios` under the root.
    pub vault: Sourced<Option<PathBuf>>,
    pub map_dirs: Sourced<Vec<PathBuf>>,
    pub auto_import_dirs: Sourced<Vec<PathBuf>>,
    pub supports: Sourced<Vec<Support>>,
    /// A socket path or an address (`tcp://…`).
    pub listen: Sourced<Option<String>>,
    /// The file's `[settings]` table, as TOML text.
    pub settings: Option<String>,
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
    /// Resolves `flags` over the config file they name, if any.
    pub fn resolve(flags: &Flags) -> Result<Self, String> {
        let (file, base) = match &flags.config {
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
        let list = |flag: &[PathBuf], file: Option<&Vec<PathBuf>>| {
            if !flag.is_empty() {
                Sourced::new(
                    flag.iter().map(|p| absolute(p, None)).collect(),
                    Origin::Flag,
                )
            } else if let Some(file) = file {
                Sourced::new(file.iter().map(in_file).collect(), Origin::File)
            } else {
                Sourced::new(Vec::new(), Origin::Default)
            }
        };
        let library_root = pick(
            flags.library_root.as_deref().map(|p| absolute(p, None)),
            file.library_root.as_ref().map(in_file),
        );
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
        let listen = match (&flags.listen, &file.listen, &library_root.value) {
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
        let settings = match file.settings {
            None => None,
            Some(table) => Some(toml::to_string(&table).map_err(|e| format!("[settings]: {e}"))?),
        };
        Ok(Self {
            file: flags.config.clone(),
            library_root,
            vault,
            map_dirs: list(&flags.map_dirs, file.map_dirs.as_ref()),
            auto_import_dirs: list(&flags.auto_import_dirs, file.auto_import_dirs.as_ref()),
            supports,
            listen,
            settings,
        })
    }

    /// Refuses a setup the node cannot run: a folder missing, a support
    /// that is not a folder, a mapped folder where Helios writes.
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
        for d in &self.map_dirs.value {
            folder("map_dirs:", d)?;
        }
        for d in &self.auto_import_dirs.value {
            folder("auto_import_dirs:", d)?;
        }
        for s in &self.supports.value {
            folder("support", &s.path)?;
        }
        // Mapped folders are read only: no place Helios writes to may lie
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
        for map in &self.map_dirs.value {
            for (what, place) in &writes {
                if place.starts_with(map) || map.starts_with(place) {
                    return Err(format!(
                        "map_dirs: {} overlaps the {what} {}: a mapped folder is read only, Helios never writes there",
                        map.display(),
                        place.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether Helios may write at `path`: never under a mapped folder.
    pub fn may_write(&self, path: &Path) -> bool {
        !self.map_dirs.value.iter().any(|m| path.starts_with(m))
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
            let _ = writeln!(out, "config = {}", f.display());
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
        let paths = |v: &[PathBuf]| {
            (!v.is_empty()).then(|| {
                v.iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
        };
        one(
            &mut out,
            "map_dirs",
            paths(&self.map_dirs.value),
            self.map_dirs.origin,
        );
        one(
            &mut out,
            "auto_import_dirs",
            paths(&self.auto_import_dirs.value),
            self.auto_import_dirs.origin,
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
        out
    }

    /// The machine's volumes with the supports applied ([`Supports`]).
    pub fn volumes(&self, detected: Arc<dyn Volumes>) -> Arc<dyn Volumes> {
        if self.supports.value.is_empty() {
            return detected;
        }
        Arc::new(Supports {
            detected,
            supports: self.supports.value.clone(),
            node: helios_storage::node(),
        })
    }

    /// The auto-import folders added to the saved sources' document
    /// (`user/import-sources`, TOML) when it lacks them, each a folder
    /// imported when new files appear, confirmed by the config. `None`:
    /// nothing to add.
    pub fn import_sources(&self, document: Option<&str>) -> Result<Option<String>, String> {
        let mut doc: toml::Table = document
            .unwrap_or_default()
            .parse()
            .map_err(|e| format!("{}: {e}", crate::auto_import::SOURCES))?;
        let sources = doc
            .entry("source")
            .or_insert_with(|| toml::Value::Array(Vec::new()));
        let toml::Value::Array(sources) = sources else {
            return Err(format!(
                "{}: `source` is not a list",
                crate::auto_import::SOURCES
            ));
        };
        let mut added = false;
        for dir in &self.auto_import_dirs.value {
            let path = dir.display().to_string();
            let known = sources
                .iter()
                .any(|s| s.get("path").and_then(toml::Value::as_str) == Some(path.as_str()));
            if known {
                continue;
            }
            let mut source = toml::Table::new();
            let name = dir
                .file_name()
                .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            source.insert("name".into(), name.into());
            source.insert("path".into(), path.into());
            source.insert("auto".into(), "new-files".into());
            // Declared by the node's owner in its config: no window to
            // confirm the first run in.
            source.insert("confirmed".into(), "config".into());
            sources.push(toml::Value::Table(source));
            added = true;
        }
        if !added {
            return Ok(None);
        }
        toml::to_string(&doc).map(Some).map_err(|e| e.to_string())
    }
}

/// The machine's volumes with a node's supports applied: a detected
/// volume mounted at a support's path takes its role and terms; another
/// path is added as a folder volume, identified by the volume holding it
/// and that volume's drive (two folders of one disk are not two copies).
pub struct Supports {
    detected: Arc<dyn Volumes>,
    supports: Vec<Support>,
    node: String,
}

impl Supports {
    /// The volume `support` stands for, among the `detected` ones.
    pub fn volume_of(support: &Support, detected: &[Volume], node: &str) -> Volume {
        let mut volume = match detected
            .iter()
            .find(|v| v.mount.as_deref() == Some(support.path.as_path()))
        {
            Some(v) => v.clone(),
            None => {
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
        for s in &self.supports {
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
