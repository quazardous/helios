//! Where Helios's files live: the volumes of the machine (internal and
//! external disks, cards and sticks, network shares), what each is and
//! what it is for (`docs/storage-backup-research.md`, section 2.1).
//!
//! - [`Volume`] is one volume: its identity ([`VolumeId`], found by
//!   [`Identity`]), the user's name for it, its [`VolumeKind`], capacity
//!   and free space, where it is mounted when online, the node a fixed disk
//!   belongs to, when and where it was last seen, and its [`Role`]s.
//! - [`Volumes`] lists what is mounted now; [`system`] is the machine's
//!   (Linux reads `/proc/mounts`, `/dev/disk` and `/sys`, see [`detect`];
//!   macOS asks `diskutil`, see [`macos`]; Windows asks its volume API,
//!   see [`windows`]; other systems list none, behind the same trait). Its
//!   [`Volumes::cards`] keeps the cards and cameras, for the import window.
//!   Watching them come and go is the node's (`helios-node-core`'s
//!   `volumes`), on the machine the volumes are plugged into.
//! - [`marker`] reads and writes the identity file `.helios/volume.json`.
//! - [`registry`] keeps the volumes Helios has seen in the vault, offline
//!   ones included.
//! - [`scan`] records them, links each location to its volume and says
//!   whether its file is present, offline or missing, on a thread of its
//!   own ([`scan::Scanner`]).
//! - [`exclude`] is the image map's blacklist: the places never recorded,
//!   by default per OS and by the user's `system.map.exclude`.
//! - [`strategy`] keeps the library's strategy, counts each photo's
//!   verified copies and says where Helios may write them.

pub mod detect;
pub mod exclude;
pub mod health;
pub mod levels;
pub mod macos;
pub mod marker;
pub mod quorum;
pub mod registry;
pub mod scan;
pub mod settings;
pub mod strategy;
pub mod windows;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use helios_vault::storage::VolumeId;

/// How a volume's id was found, strongest first: a marker file Helios
/// wrote wins over the filesystem's UUID, which wins over a share's
/// address; a weak id (label and size) only says "reinsert this card",
/// never counts a backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identity {
    Marker,
    Uuid,
    Share,
    Weak,
    /// An account or source of a non-local connector (`remote:…`): no
    /// mount point, its items fetched through the connector.
    Remote,
}

/// What a volume is. Only an internal disk is fixed: it belongs to its
/// node, and "offline" there means "that node is not running".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeKind {
    Internal,
    External,
    Removable,
    Share,
    Remote,
}

impl VolumeKind {
    /// Whether a volume of this kind stays in one machine.
    pub fn is_fixed(self) -> bool {
        self == Self::Internal
    }
}

/// What the user keeps on a volume (section 2.4). Helios writes only to
/// volumes with a library, storage or scratch role, never to an ingest
/// one.
///
/// Every copy of a photo has the same weight: there is no backup or
/// archive role. A storage volume is one Helios may write copies to, as
/// it may a node's storage folder; its terms ([`SupportTerms`]) say its
/// class and quota. A vault kept before (roles `backup` or `archive`)
/// reads them as `storage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Library,
    /// Helios may write copies there.
    #[serde(alias = "backup", alias = "archive")]
    Storage,
    Ingest,
    Scratch,
}

impl Role {
    /// Every role, in the order the Storage page shows them.
    pub const ALL: [Role; 4] = [Role::Library, Role::Storage, Role::Ingest, Role::Scratch];
}

/// When and on which node a volume was last seen, and where it was
/// mounted then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSeen {
    /// Seconds since the Unix epoch.
    pub at: u64,
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<PathBuf>,
}

/// A place files live that comes and goes as a whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    pub id: VolumeId,
    pub identified_by: Identity,
    /// The user's name for it; its label until the user names it.
    pub name: String,
    /// The filesystem's label (or the folder it is mounted on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub kind: VolumeKind,
    #[serde(default)]
    pub roles: BTreeSet<Role>,
    /// The physical drive behind it, when the system says: two partitions
    /// of one disk name the same drive (and are not two copies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive: Option<String>,
    /// Its size in bytes, as last seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u64>,
    /// Its free bytes, as last seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<u64>,
    /// Where it is mounted now; `None` when offline. Never stored: the
    /// registry keeps the last mount point in [`LastSeen`].
    #[serde(skip)]
    pub mount: Option<PathBuf>,
    /// The node a fixed disk belongs to; `None` for one that moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<LastSeen>,
    /// Whether it holds a `DCIM` folder: a card or a camera.
    #[serde(default)]
    pub has_dcim: bool,
    /// Kept away from the others (the user says): what an off-site copy
    /// needs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_site: bool,
    /// A RAID array (the user says; Helios cannot always tell). It still
    /// counts as one copy: its redundancy guards against a dead disk, not
    /// against deletion, corruption or theft.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub raid: bool,
    /// What the user set on it as a storage place (a headless node's
    /// config seeds it from a storage folder,
    /// `docs/design/network-backup.md`, section 2): its quota, class and
    /// preference, which placement reads
    /// (`helios_library::backup::plan`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<SupportTerms>,
}

/// A storage place's terms: how much of it Helios may fill, how safe it is,
/// and whether it is preferred among supports of equal class.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportTerms {
    /// Bytes Helios may fill; `None`: no limit set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<u64>,
    /// How safe it is.
    #[serde(default)]
    pub class: SupportClass,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preferred: bool,
}

/// How welcome a node is as a place for copies
/// (`docs/design/network-backup.md`, section 4): a laptop, often away and
/// small, is `avoid`; a desktop or a NAS `normal` or `preferred`. An
/// `avoid` node takes a copy only when nothing else can meet a photo's
/// minimum, and space pressure (S4) frees its copies first.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum NodePlacement {
    Preferred,
    #[default]
    Normal,
    Avoid,
}

/// How safe a support is: `temporary` (a node's spool in the OS temp
/// area, where an import's overflow waits to leave), `unsafe` (a USB
/// stick, a card), `normal` (a PC disk, the default), `protected` (ZFS or
/// RAID). Copies on `temporary` and `unsafe` supports never count.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum SupportClass {
    Temporary,
    Unsafe,
    #[default]
    Normal,
    Protected,
}

impl SupportClass {
    /// Its name in a config file.
    pub fn name(self) -> &'static str {
        match self {
            Self::Temporary => "temporary",
            Self::Unsafe => "unsafe",
            Self::Normal => "normal",
            Self::Protected => "protected",
        }
    }

    /// The class a config names.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "temporary" => Ok(Self::Temporary),
            "unsafe" => Ok(Self::Unsafe),
            "normal" => Ok(Self::Normal),
            "protected" => Ok(Self::Protected),
            other => Err(format!(
                "unknown support class `{other}`: temporary, unsafe, normal or protected"
            )),
        }
    }
}

impl Volume {
    /// Whether it is online (mounted here, now).
    pub fn online(&self) -> bool {
        self.mount.is_some()
    }

    /// A storage place: Helios may write copies there.
    pub fn is_storage(&self) -> bool {
        self.roles.contains(&Role::Storage)
    }

    /// A card or a camera: removable and holding `DCIM`.
    pub fn is_card(&self) -> bool {
        self.has_dcim && self.kind == VolumeKind::Removable
    }

    /// The roles a volume of its kind starts with: a card is an ingest
    /// source. (The library role goes to the volume holding the library
    /// folder, which only the registry knows.)
    pub fn default_roles(&self) -> BTreeSet<Role> {
        if self.is_card() {
            BTreeSet::from([Role::Ingest])
        } else {
            BTreeSet::new()
        }
    }

    /// The volume of one account or source of a non-local connector
    /// (`docs/design/import-connectors.md`, section 2.3): kind
    /// [`VolumeKind::Remote`], id `remote:<connector>:<source>`, never
    /// mounted, no role. Its items are sightings on it, their place the
    /// item id.
    pub fn remote(connector: &str, source: &str, label: &str) -> Self {
        Self {
            id: VolumeId(format!("remote:{connector}:{source}")),
            identified_by: Identity::Remote,
            name: label.to_string(),
            label: Some(label.to_string()),
            kind: VolumeKind::Remote,
            roles: BTreeSet::new(),
            drive: None,
            capacity: None,
            free: None,
            mount: None,
            node: None,
            last_seen: None,
            has_dcim: false,
            off_site: false,
            raid: false,
            support: None,
        }
    }

    /// The connector a remote volume belongs to, from its id.
    pub fn connector(&self) -> Option<&str> {
        if self.kind != VolumeKind::Remote {
            return None;
        }
        self.id.as_str().strip_prefix("remote:")?.split(':').next()
    }
}

/// A card or a camera as the import window shows it: a mounted volume
/// with a `DCIM` folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Its label (the folder it is mounted on, for udisks).
    pub label: String,
    /// Where it is mounted.
    pub root: PathBuf,
    /// Its size in bytes, when the system says.
    pub capacity: Option<u64>,
}

impl Card {
    /// The card a volume is, if it is one and is mounted.
    pub fn of(volume: &Volume) -> Option<Self> {
        if !volume.is_card() {
            return None;
        }
        Some(Self {
            label: volume.label.clone().unwrap_or_else(|| volume.name.clone()),
            root: volume.mount.clone()?,
            capacity: volume.capacity,
        })
    }

    /// The volume a card stands for, weakly identified.
    pub fn volume(&self) -> Volume {
        let mut v = detect::weak(&self.label, self.capacity);
        v.kind = VolumeKind::Removable;
        v.mount = Some(self.root.clone());
        v.has_dcim = true;
        v.roles = v.default_roles();
        v
    }
}

/// Lists the volumes mounted now.
pub trait Volumes: Send + Sync {
    /// Every volume mounted now.
    fn volumes(&self) -> Vec<Volume>;

    /// The cards and cameras among them.
    fn cards(&self) -> Vec<Card> {
        self.cards_of(&self.volumes())
    }

    /// The cards and cameras among `volumes`, a list it gave.
    fn cards_of(&self, volumes: &[Volume]) -> Vec<Card> {
        volumes.iter().filter_map(Card::of).collect()
    }
}

/// A fixed list of cards, as given (tests, a tool).
impl Volumes for Vec<Card> {
    fn volumes(&self) -> Vec<Volume> {
        self.iter().map(Card::volume).collect()
    }

    fn cards(&self) -> Vec<Card> {
        self.clone()
    }

    fn cards_of(&self, _: &[Volume]) -> Vec<Card> {
        self.clone()
    }
}

/// A fixed list of volumes, as given.
impl Volumes for Vec<Volume> {
    fn volumes(&self) -> Vec<Volume> {
        self.clone()
    }
}

/// The machine's volumes.
pub fn system() -> Arc<dyn Volumes> {
    Arc::new(System)
}

struct System;

impl Volumes for System {
    #[cfg(target_os = "linux")]
    fn volumes(&self) -> Vec<Volume> {
        detect::scan(&detect::Roots::system(), &node())
    }

    #[cfg(target_os = "macos")]
    fn volumes(&self) -> Vec<Volume> {
        macos::scan(&node())
    }

    #[cfg(windows)]
    fn volumes(&self) -> Vec<Volume> {
        windows::scan(&node())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    fn volumes(&self) -> Vec<Volume> {
        Vec::new()
    }
}

/// This machine's name as a node: the kernel's host name, else
/// `HOSTNAME`, else `COMPUTERNAME` (Windows), else "localhost".
pub fn node() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok().filter(|h| !h.is_empty()))
        .or_else(|| std::env::var("COMPUTERNAME").ok().filter(|h| !h.is_empty()))
        .unwrap_or_else(|| "localhost".into())
}

/// A capacity as a card says it: decimal gigabytes ("64 GB"), megabytes
/// below one.
pub fn capacity_text(bytes: u64) -> String {
    const GB: f64 = 1e9;
    let gb = bytes as f64 / GB;
    if gb >= 1.0 {
        format!("{} GB", gb.round() as u64)
    } else {
        format!("{} MB", (bytes as f64 / 1e6).round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capacity_reads_as_on_the_card() {
        assert_eq!(capacity_text(64_021_856_256), "64 GB");
        assert_eq!(capacity_text(512_000_000), "512 MB");
    }

    #[test]
    fn a_card_list_is_its_own_cards_and_weak_removable_volumes() {
        let cards = vec![Card {
            label: "EOS_DIGITAL".into(),
            root: "/run/media/u/EOS_DIGITAL".into(),
            capacity: Some(64_000_000_000),
        }];
        let volumes = cards.volumes();
        assert_eq!(volumes[0].identified_by, Identity::Weak);
        assert!(volumes[0].is_card());
        assert_eq!(volumes[0].roles, BTreeSet::from([Role::Ingest]));
        assert_eq!(Card::of(&volumes[0]).as_ref(), cards.first());
        // Through the trait's own filter too.
        assert_eq!(volumes.cards(), cards);
    }
}
