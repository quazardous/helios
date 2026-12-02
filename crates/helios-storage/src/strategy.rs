//! Strategies and how copies count
//! (`docs/storage-backup-research.md`, sections 3.1 and 3.2).
//!
//! Every copy of a photo has the same weight: there is no original or
//! backup status, no backup or archive role. A copy counts by the class
//! of the storage place it is on and by its drive.
//!
//! - A [`Strategy`] says how many verified copies a photo needs,
//!   where they go ([`Destination`]: any storage place, or one volume),
//!   whether one must be off site, and when they are made ([`Trigger`]).
//! - The library has one default strategy, or none (a new library's
//!   default). It is kept in the vault's documents (`storage/strategies`,
//!   key `library`), beside the volumes. v1 has only that one: a
//!   [`Scope`] names where a strategy applies, so per-shoot, per-import
//!   and per-card overrides can be added as more scopes.
//! - [`status`] counts an image's copies ([`BackupStatus`]): its
//!   locations on storage places, present or
//!   offline, verified by hash (the backup job records each copy it read
//!   back, see [`record_verified`]). One per physical drive (a RAID, or two
//!   partitions of one disk, count once); a volume known only by its label
//!   and size never counts; the library copy is counted by the rules
//!   ([`level_copies`]), not here.
//! - [`may_write`] is the write permission: only storage places and
//!   scratch volumes, never a card or an ingest volume. A copy goes to
//!   the place's folder mirroring the source's ([`copy_path`]); Helios
//!   never writes over a file (`helios_library::import::place_numbered`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use helios_vault::{FileRole, ImageId, Location, Presence, Store, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Identity, Role, Volume, VolumeId, VolumeKind, levels};

/// The folder copies went to before storage places, at a volume's root:
/// copies there are still read (the trash weighs them by the copy quorum
/// like any other, [`crate::quorum`]); the catalogue's
/// snapshots still go there ([`catalogue_path`]).
pub const BACKUP_FOLDER: &str = "Helios Backup";
/// The folder archived shoots went to before storage places: copies
/// there are still read, never written.
pub const ARCHIVE_FOLDER: &str = "Helios Archive";

/// Where a strategy's copies may go.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// Any volume with this role: [`Role::Storage`], any storage place
    /// (a strategy kept before reads its `backup` or `archive` so).
    Role(Role),
    /// This volume only.
    Volume(VolumeId),
}

impl Destination {
    /// Whether `volume` is one of this destination's.
    pub fn takes(&self, volume: &Volume) -> bool {
        match self {
            Self::Role(role) => volume.roles.contains(role),
            Self::Volume(id) => volume.id == *id,
        }
    }
}

/// When a strategy's copies are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Right after an import, from the library copy.
    OnImport,
    /// When a destination volume is plugged in.
    OnConnect,
    /// "Back up now".
    ByHand,
}

/// A backup rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strategy {
    pub name: String,
    /// Verified backup copies a photo needs, on distinct drives, besides
    /// its library copy.
    pub copies: u8,
    pub destinations: Vec<Destination>,
    /// One of the copies must be on a volume marked off site.
    #[serde(default)]
    pub off_site_required: bool,
    #[serde(default)]
    pub triggers: BTreeSet<Trigger>,
    /// Its rules, first match wins, the default rule last
    /// (`docs/design/network-backup.md`, section 3). Empty: a strategy
    /// kept before rules, read as its migrated default rule
    /// ([`Strategy::rules`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<levels::Rule>,
    /// The rule of the catalogue's snapshots, a backup item of their own
    /// kind; `None`: [`levels::catalogue_rule`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalogue: Option<levels::Rule>,
    /// Folder affinity (`docs/design/network-backup.md`, section 4): a
    /// virtual folder's copies go whole to one support, and space is
    /// freed by whole folders. On by default; off: photo by photo.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub keep_folders_together: bool,
}

const fn yes() -> bool {
    true
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
const fn is_yes(b: &bool) -> bool {
    *b
}

impl Default for Strategy {
    /// One copy on any storage place, made after each import, when a
    /// storage disk is plugged in and by hand.
    fn default() -> Self {
        Self {
            name: "Backup".into(),
            copies: 1,
            destinations: vec![Destination::Role(Role::Storage)],
            off_site_required: false,
            triggers: BTreeSet::from([Trigger::OnImport, Trigger::OnConnect, Trigger::ByHand]),
            rules: Vec::new(),
            catalogue: None,
            keep_folders_together: true,
        }
    }
}

impl Strategy {
    /// The rules it measures photos against. A strategy kept before rules
    /// (`copies: n`, no `rules`) reads as one default rule whose minimum
    /// and target are `(1 + n) × normal`, the original plus its `n`
    /// copies, each alternative asking for an off-site copy when
    /// `off_site_required` did; `destinations` stay the preference among
    /// supports ([`Strategy::prefers`]).
    pub fn rules(&self) -> Vec<levels::Rule> {
        if !self.rules.is_empty() {
            return self.rules.clone();
        }
        let mut alt = levels::Alternative::of(&[(
            crate::SupportClass::Normal,
            self.copies.saturating_add(1),
        )]);
        alt.off_site = self.off_site_required;
        vec![levels::Rule {
            name: self.name.clone(),
            query: String::new(),
            minimum: vec![alt.clone()],
            target: vec![alt],
            contents: levels::LevelContents::default(),
        }]
    }

    /// Whether it uses rules of its own rather than the migrated `copies`.
    pub fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }

    /// Checks its rules ([`levels::validate`]); a strategy without rules
    /// is valid.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(rule) = &self.catalogue {
            rule.validate()?;
        }
        if self.rules.is_empty() {
            Ok(())
        } else {
            levels::validate(&self.rules)
        }
    }

    /// The rule the catalogue's snapshots are placed by: its own, else
    /// the default ([`levels::catalogue_rule`]).
    pub fn catalogue_rule(&self) -> levels::Rule {
        self.catalogue
            .clone()
            .unwrap_or_else(levels::catalogue_rule)
    }

    /// Whether `volume` is preferred among supports of its class: its
    /// terms say so, or it is one of the strategy's destinations.
    pub fn prefers(&self, volume: &Volume) -> bool {
        volume.support.as_ref().is_some_and(|t| t.preferred)
            || self.destinations.iter().any(|d| d.takes(volume))
    }

    /// Whether it runs on `trigger` ("by hand" always does).
    pub fn runs_on(&self, trigger: Trigger) -> bool {
        trigger == Trigger::ByHand || self.triggers.contains(&trigger)
    }

    /// Whether a photo with `status` needs a copy on `volume`: short of
    /// copies, or of its off-site one when `volume` is off site.
    pub fn needs(&self, status: &BackupStatus, volume: &Volume) -> bool {
        status.have < status.want
            || (self.off_site_required && !status.off_site_ok && volume.off_site)
    }
}

/// Where a strategy applies. v1 knows the library default only; overrides
/// (a shoot, an import session, a card, a selection) are scopes to come,
/// the first that applies winning, the strongest among several.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Scope {
    Library,
}

impl Scope {
    /// Its document's key.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Library => "library",
        }
    }
}

/// The strategy kept for `scope`; `None` when there is none (a new
/// library's default).
pub fn load<S: Store>(vault: &Vault<S>, scope: &Scope) -> Result<Option<Strategy>, String> {
    let doc = vault.storage_transaction(|tx| tx.strategy(scope.key()))?;
    doc.map(|d| serde_json::from_value(d).map_err(|e| format!("strategy {}: {e}", scope.key())))
        .transpose()
}

/// Keeps (or with `None` removes) the strategy of `scope`; refuses one
/// whose rules are not valid ([`Strategy::validate`]).
pub fn save<S: Store>(
    vault: &Vault<S>,
    scope: &Scope,
    strategy: Option<&Strategy>,
) -> Result<(), String> {
    if let Some(s) = strategy {
        s.validate()?;
    }
    let doc = strategy
        .map(|s| serde_json::to_value(s).map_err(|e| format!("strategy: {e}")))
        .transpose()?;
    vault.storage_transaction(|tx| tx.set_strategy(scope.key(), doc.as_ref()))
}

/// The strategy an image follows. v1: the library default.
pub fn of_image<S: Store>(vault: &Vault<S>, _image: &ImageId) -> Result<Option<Strategy>, String> {
    load(vault, &Scope::Library)
}

/// An image's backup copies against its strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupStatus {
    /// Verified copies, one per physical drive.
    pub have: u8,
    /// Copies the strategy asks for (0 without one).
    pub want: u8,
    /// Whether the off-site copy is there, or none is asked for.
    pub off_site_ok: bool,
    /// Copies on storage places not verified by hash.
    pub unverified: u8,
}

impl BackupStatus {
    /// Whether it meets its strategy (always, without one).
    pub fn met(&self) -> bool {
        self.have >= self.want && self.off_site_ok
    }
}

/// The key a verified copy is recorded under.
pub fn copy_key(volume: &VolumeId, rel: &Path) -> String {
    format!("{volume}\t{}", rel.display())
}

/// The copies verified by hash, by image: each `(volume, path inside it)`
/// with when it was verified.
pub type Verified = BTreeMap<ImageId, BTreeMap<String, u64>>;

fn verified_of(doc: &Value) -> BTreeMap<String, u64> {
    doc.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Every image's copies verified by hash.
pub fn verified<S: Store>(vault: &Vault<S>) -> Result<Verified, String> {
    let all = vault.storage_transaction(|tx| tx.all_verified())?;
    Ok(all
        .into_iter()
        .filter_map(|(k, d)| Some((ImageId::from_hex(&k).ok()?, verified_of(&d))))
        .collect())
}

/// Records that the copy of `image` at `rel` on `volume` was read back and
/// matched its hash at `now`.
pub fn record_verified<S: Store>(
    vault: &Vault<S>,
    image: &ImageId,
    volume: &VolumeId,
    rel: &Path,
    now: u64,
) -> Result<(), String> {
    let key = image.hex();
    vault.storage_transaction(|tx| {
        let mut doc = tx.verified(&key)?.unwrap_or_else(|| json!({}));
        if let Some(o) = doc.as_object_mut() {
            o.insert(copy_key(volume, rel), now.into());
        }
        tx.set_verified(&key, Some(&doc))
    })
}

/// A volume's physical drive, as copies count: two partitions of one disk
/// (or two volumes of one RAID) are one.
pub fn drive_of(volume: &Volume) -> String {
    volume
        .drive
        .clone()
        .unwrap_or_else(|| volume.id.as_str().to_string())
}

/// Whether a copy on `volume` counts: a storage place, strongly
/// identified.
fn counts_on(volume: &Volume) -> bool {
    volume.is_storage()
        && volume.identified_by != Identity::Weak
        && volume.kind != VolumeKind::Remote
}

/// An image's backup status from its `locations`, the volumes known and
/// the copies verified (`verified`, its own entry), against `strategy`.
pub fn status(
    locations: &[Location],
    volumes: &[Volume],
    verified: Option<&BTreeMap<String, u64>>,
    strategy: Option<&Strategy>,
) -> BackupStatus {
    let mut drives = BTreeSet::new();
    let mut unverified = BTreeSet::new();
    let mut off_site = false;
    for location in locations {
        if location.presence == Presence::Missing {
            continue;
        }
        let (Some(id), Some(rel)) = (&location.volume, &location.rel_path) else {
            continue;
        };
        let Some(volume) = volumes.iter().find(|v| &v.id == id) else {
            continue;
        };
        if !counts_on(volume) {
            continue;
        }
        let drive = drive_of(volume);
        if verified.is_some_and(|v| v.contains_key(&copy_key(id, rel))) {
            off_site |= volume.off_site;
            drives.insert(drive);
        } else {
            unverified.insert(drive);
        }
    }
    let want = strategy.map_or(0, |s| s.copies);
    BackupStatus {
        have: u8::try_from(drives.len()).unwrap_or(u8::MAX),
        want,
        off_site_ok: off_site || !strategy.is_some_and(|s| s.off_site_required),
        unverified: u8::try_from(unverified.difference(&drives).count()).unwrap_or(u8::MAX),
    }
}

/// What [`status`] measures against, as a vault query takes it
/// (`helios_vault::Backups`): the volumes whose copies count, each with
/// its drive, and the strategy's demands (none without a strategy). A
/// photo's [`helios_vault::BackupState`] in the vault is then the
/// Library's mark of its [`status`].
pub fn rule(volumes: &[Volume], strategy: Option<&Strategy>) -> helios_vault::Backups {
    helios_vault::Backups {
        volumes: volumes
            .iter()
            .filter(|v| counts_on(v))
            .map(|v| helios_vault::BackupVolume {
                id: v.id.clone(),
                drive: drive_of(v),
                off_site: v.off_site,
            })
            .collect(),
        copies: strategy.map_or(0, |s| s.copies),
        off_site_required: strategy.is_some_and(|s| s.off_site_required),
    }
}

/// The vault's backup state of a [`status`]: `none` without any copy,
/// else `met`, else `unverified` while a copy waits for its check, else
/// `short`.
pub fn state_of(status: &BackupStatus) -> helios_vault::BackupState {
    use helios_vault::BackupState;
    if status.have == 0 && status.unverified == 0 {
        BackupState::None
    } else if status.met() {
        BackupState::Met
    } else if status.unverified > 0 {
        BackupState::Unverified
    } else {
        BackupState::Short
    }
}

/// Every image's status against the library strategy, from the vault (one
/// read of its locations and verified copies).
pub fn statuses<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: Option<&Strategy>,
) -> Result<BTreeMap<ImageId, (BackupStatus, Vec<Location>)>, String> {
    let verified = verified(vault)?;
    let mut by_image: BTreeMap<ImageId, Vec<Location>> = BTreeMap::new();
    for image in vault.images()? {
        by_image.entry(image.id).or_default();
    }
    for (id, location) in vault.all_locations()? {
        by_image.entry(id).or_default().push(location);
    }
    Ok(by_image
        .into_iter()
        .map(|(id, locations)| {
            let s = status(&locations, volumes, verified.get(&id), strategy);
            (id, (s, locations))
        })
        .collect())
}

/// Whether a copy at `rel` (a path inside its volume) lies in the folders
/// Helios wrote its copies to before storage places, `Helios Backup/` or
/// `Helios Archive/`.
pub fn is_helios_copy(rel: &Path) -> bool {
    rel.starts_with(BACKUP_FOLDER) || rel.starts_with(ARCHIVE_FOLDER)
}

/// An image's copies as levels count them ([`levels`]): each location not
/// missing on a known volume whose class counts, all of the same weight.
/// A copy in the old `Helios Backup/` folders counts once verified by
/// hash (`verified`); any other file of the image (a copy Helios placed
/// in a storage folder, recorded verified, or a file a scan matched by
/// hash) counts as read. Unsafe copies are kept (they never count).
pub fn level_copies(
    locations: &[Location],
    volumes: &[Volume],
    verified: Option<&BTreeMap<String, u64>>,
) -> Vec<levels::Copy> {
    locations
        .iter()
        .filter_map(|l| level_copy(l, volumes, verified))
        .collect()
}

/// One location as [`level_copies`] counts it: its copy, `None` when it
/// does not count (missing, on no known volume, or an old `Helios
/// Backup/` copy not verified). Each copy carries its support's node
/// ([`levels::node_of`]) for distinct nodes.
pub fn level_copy(
    l: &Location,
    volumes: &[Volume],
    verified: Option<&BTreeMap<String, u64>>,
) -> Option<levels::Copy> {
    if l.presence == Presence::Missing {
        return None;
    }
    let (id, rel) = located(l, volumes)?;
    let volume = volumes.iter().find(|v| v.id == id)?;
    let class = levels::class_of(volume)?;
    let checked =
        !is_helios_copy(&rel) || verified.is_some_and(|v| v.contains_key(&copy_key(&id, &rel)));
    checked.then(|| {
        levels::Copy::new(&drive_of(volume), class, volume.off_site).on(&levels::node_of(volume))
    })
}

/// A location's volume and path inside it: as a scan linked it, else
/// (a file no scan has tied to its volume yet) the volume mounted above
/// it.
pub fn located(l: &Location, volumes: &[Volume]) -> Option<(VolumeId, PathBuf)> {
    match (&l.volume, &l.rel_path) {
        (Some(id), Some(rel)) => Some((id.clone(), rel.clone())),
        (None, _) => {
            let v = crate::registry::holding(volumes, &l.path)?;
            let rel = l.path.strip_prefix(v.mount.as_ref()?).ok()?;
            Some((v.id.clone(), rel.to_path_buf()))
        }
        _ => None,
    }
}

/// For each image, the index in `rules` of the first rule whose query
/// takes it (the default rule for the rest): one vault query per rule
/// with a query. A photo's file (its camera JPEG, a variant) is not in
/// the Library on its own, so no query takes it: it takes its photo's
/// rule (`docs/design/raw-jpeg-pairs.md`, section 6.1).
pub fn rule_of_images<S: Store>(
    vault: &Vault<S>,
    rules: &[levels::Rule],
) -> Result<BTreeMap<ImageId, usize>, String> {
    let mut taken: Vec<Option<BTreeSet<ImageId>>> = Vec::new();
    for rule in rules {
        let Some(tree) = rule.tree()? else {
            taken.push(None);
            continue;
        };
        let cursor = vault.open_cursor(helios_vault::Query {
            rules: Some(tree),
            ..helios_vault::Query::default()
        })?;
        let ids = vault.cursor_ids(cursor.id, 0, usize::MAX);
        vault.close_cursor(cursor.id);
        taken.push(Some(ids?.into_iter().collect()));
    }
    let default = rules.len().saturating_sub(1);
    let mut ids: Vec<ImageId> = vault.images()?.into_iter().map(|i| i.id).collect();
    let photo_of = photo_of_files(vault, &ids)?;
    ids.extend(photo_of.keys().copied());
    Ok(ids
        .iter()
        .map(|id| {
            let photo = photo_of.get(id).unwrap_or(id);
            let index = taken
                .iter()
                .position(|t| t.as_ref().is_none_or(|ids| ids.contains(photo)))
                .unwrap_or(default);
            (*id, index)
        })
        .collect())
}

/// The files of the photos `photos` other than their masters (a pair's
/// camera JPEG), each with the photo it belongs to. The Library lists
/// masters only: these are the files it holds besides them.
fn photo_of_files<S: Store>(
    vault: &Vault<S>,
    photos: &[ImageId],
) -> Result<BTreeMap<ImageId, ImageId>, String> {
    Ok(photo_files(vault, photos)?
        .into_iter()
        .map(|(image, (photo, _))| (image, photo))
        .collect())
}

/// [`photo_of_files`], each file with its role in its photo.
fn photo_files<S: Store>(
    vault: &Vault<S>,
    photos: &[ImageId],
) -> Result<BTreeMap<ImageId, (ImageId, FileRole)>, String> {
    Ok(vault
        .files_of(photos)?
        .into_iter()
        .map(|row| (row.image, (row.photo, row.role)))
        .collect())
}

/// Each file of `files` (from [`photo_files`]) and each master of
/// `masters` as copy contents read it ([`levels::Member`]).
fn members(
    masters: impl IntoIterator<Item = ImageId>,
    files: &BTreeMap<ImageId, (ImageId, FileRole)>,
) -> BTreeMap<ImageId, levels::Member> {
    let with_camera: BTreeSet<ImageId> = files
        .values()
        .filter(|(_, role)| *role == FileRole::Camera)
        .map(|(photo, _)| *photo)
        .collect();
    let mut out: BTreeMap<ImageId, levels::Member> = masters
        .into_iter()
        .map(|id| {
            let camera = with_camera.contains(&id);
            (id, levels::Member::Master { camera })
        })
        .collect();
    for (file, (_, role)) in files {
        let member = match role {
            FileRole::Master => levels::Member::Master { camera: false },
            FileRole::Camera => levels::Member::Camera,
            FileRole::Variant | FileRole::Attachment => levels::Member::Other,
        };
        out.insert(*file, member);
    }
    out
}

/// The locations of the Library photos' other files (a pair's camera
/// JPEG): [`Vault::all_locations`] lists the Library's masters only.
///
/// # Errors
/// The vault's.
pub fn photo_files_locations<S: Store>(
    vault: &Vault<S>,
) -> Result<Vec<(ImageId, Location)>, String> {
    let photos: Vec<ImageId> = vault.images()?.into_iter().map(|i| i.id).collect();
    let mut out = Vec::new();
    for file in photo_of_files(vault, &photos)?.keys() {
        out.extend(vault.locations(file)?.into_iter().map(|l| (*file, l)));
    }
    Ok(out)
}

/// One file of the vault against its photo's rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoLevel {
    /// Its rule's index in [`Strategy::rules`]: its photo's rule.
    pub rule: usize,
    /// The photo it is a file of: its own id for a master (or a one-file
    /// photo), the master's for a camera JPEG or another file.
    pub photo: ImageId,
    /// For a master, its photo's state: the lowest among the photo's
    /// files its rule's contents ask for (copies are counted per file,
    /// the lowest wins). For another file, that file's own state. A file
    /// no level asks for is at its target whatever its copies.
    pub state: levels::LevelState,
    /// Which levels of its rule ask for copies of this file (the rule's
    /// contents, `docs/design/raw-jpeg-pairs.md`, section 6.1).
    pub asked: levels::Asked,
    /// Its copies as levels count them ([`level_copies`]).
    pub copies: Vec<levels::Copy>,
    /// Its size in bytes.
    pub size: u64,
    pub locations: Vec<Location>,
}

impl PhotoLevel {
    /// Whether it is a photo's master (or a one-file photo), not one of
    /// its other files.
    pub fn is_master(&self, id: &ImageId) -> bool {
        self.photo == *id
    }
}

/// Every file of the Library's photos (each master and its other files)
/// against its photo's rule in `strategy` (its
/// own rules, or the default rule migrated from `copies`): a photo's
/// files all take the photo's rule ([`rule_of_images`]), and a master's
/// state is the lowest of its photo's files' states
/// (`docs/design/raw-jpeg-pairs.md`, section 6.1).
pub fn photo_levels<S: Store>(
    vault: &Vault<S>,
    volumes: &[Volume],
    strategy: &Strategy,
) -> Result<BTreeMap<ImageId, PhotoLevel>, String> {
    let rules = strategy.rules();
    let rule_of = rule_of_images(vault, &rules)?;
    let verified = verified(vault)?;
    let mut by_image: BTreeMap<ImageId, (u64, Vec<Location>)> = vault
        .images()?
        .into_iter()
        .map(|i| (i.id, (i.size, Vec::new())))
        .collect();
    for (id, location) in vault.all_locations()? {
        if let Some(e) = by_image.get_mut(&id) {
            e.1.push(location);
        }
    }
    // The photos' other files, off the Library on their own: measured
    // too, each against its photo's rule.
    let ids: Vec<ImageId> = by_image.keys().copied().collect();
    let files = photo_files(vault, &ids)?;
    let member = members(ids, &files);
    let photo_of: BTreeMap<ImageId, ImageId> = files
        .iter()
        .map(|(file, (photo, _))| (*file, *photo))
        .collect();
    for file in photo_of.keys() {
        let Some(image) = vault.image(file)? else {
            continue;
        };
        by_image.insert(*file, (image.size, vault.locations(file)?));
    }
    let mut levels: BTreeMap<ImageId, PhotoLevel> = by_image
        .into_iter()
        .map(|(id, (size, locations))| {
            let copies = level_copies(&locations, volumes, verified.get(&id));
            let rule = rule_of.get(&id).copied().unwrap_or(rules.len() - 1);
            let asked = member
                .get(&id)
                .map_or(levels::Asked::ALL, |m| rules[rule].contents.asked(*m));
            let state = levels::evaluate_asked(&rules[rule], &copies, asked);
            let level = PhotoLevel {
                rule,
                photo: photo_of.get(&id).copied().unwrap_or(id),
                state,
                asked,
                copies,
                size,
                locations,
            };
            (id, level)
        })
        .collect();
    // The photo's state: the lowest of its files'.
    for (file, photo) in &photo_of {
        let Some(state) = levels.get(file).map(|l| l.state) else {
            continue;
        };
        if let Some(master) = levels.get_mut(photo) {
            master.state = master.state.min(state);
        }
    }
    Ok(levels)
}

/// One rule's counts, what the Storage page shows of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RuleCount {
    pub rule: String,
    /// Photos the rule takes (the first rule matching them).
    pub photos: u64,
    pub below_minimum: u64,
    pub at_minimum: u64,
    pub at_target: u64,
}

/// Each rule's counts, in the strategy's order.
pub fn rule_counts(strategy: &Strategy, photos: &BTreeMap<ImageId, PhotoLevel>) -> Vec<RuleCount> {
    let mut counts: Vec<RuleCount> = strategy
        .rules()
        .into_iter()
        .map(|r| RuleCount {
            rule: r.name,
            ..RuleCount::default()
        })
        .collect();
    for (id, p) in photos {
        // A photo counts once: its other files are in its master's state.
        if !p.is_master(id) {
            continue;
        }
        let Some(c) = counts.get_mut(p.rule) else {
            continue;
        };
        c.photos += 1;
        match p.state {
            levels::LevelState::BelowMinimum => c.below_minimum += 1,
            levels::LevelState::AtMinimum => c.at_minimum += 1,
            levels::LevelState::AtTarget => c.at_target += 1,
        }
    }
    counts
}

/// How many bytes of Helios's own copies each volume holds, as the vault
/// knows them: the copies it placed and verified ([`record_verified`]),
/// and those in the old `Helios Backup/` folders. What a quota is
/// measured against; the files a storage folder held before are not.
pub fn usage<S: Store>(vault: &Vault<S>) -> Result<BTreeMap<VolumeId, u64>, String> {
    let verified = verified(vault)?;
    let mut used = BTreeMap::new();
    for (image, l) in vault.all_locations()? {
        if l.presence == Presence::Missing {
            continue;
        }
        if let (Some(id), Some(rel)) = (l.volume, l.rel_path)
            && (is_helios_copy(&rel)
                || verified
                    .get(&image)
                    .is_some_and(|v| v.contains_key(&copy_key(&id, &rel))))
        {
            *used.entry(id).or_insert(0u64) += l.size;
        }
    }
    Ok(used)
}

/// Whether Helios may store copies on `volume`: a storage place or a
/// scratch volume, never a card, an ingest volume or a remote.
pub fn may_store_on(volume: &Volume) -> Result<(), String> {
    if volume.kind == VolumeKind::Remote {
        // Helios cannot verify later what a remote holds, and a
        // re-encoding service never holds the original.
        return Err(format!(
            "{}: a remote source is never a storage place",
            volume.name
        ));
    }
    if volume.is_card() || volume.has_dcim || volume.roles.contains(&Role::Ingest) {
        return Err(format!("{}: Helios never writes to a card", volume.name));
    }
    if ![Role::Storage, Role::Scratch]
        .iter()
        .any(|r| volume.roles.contains(r))
    {
        return Err(format!(
            "{}: not a storage place (mark it as storage on the Storage page, or declare the folder with storage = true)",
            volume.name
        ));
    }
    Ok(())
}

/// Whether Helios may write `path` on `volume`: [`may_store_on`], and
/// only inside the volume (a storage folder: inside that folder), by a
/// plain relative path. It never writes over a file: the caller places
/// with no overwrite (`helios_library::import::place_numbered`).
pub fn may_write(volume: &Volume, path: &Path) -> Result<(), String> {
    may_store_on(volume)?;
    let mount = volume
        .mount
        .as_ref()
        .ok_or_else(|| format!("{}: not plugged in", volume.name))?;
    let inside = path.strip_prefix(mount).is_ok_and(|rest| {
        rest.components().next().is_some()
            && rest
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
    });
    if inside {
        Ok(())
    } else {
        Err(format!(
            "{}: outside the storage place {}",
            path.display(),
            mount.display()
        ))
    }
}

/// The volumes `strategy` copies to that are plugged in now, writable and
/// strongly identified (a weak copy would never count), off-site ones
/// first when an off-site copy is asked for.
pub fn destinations_online(strategy: &Strategy, volumes: &[Volume]) -> Vec<Volume> {
    let mut found: Vec<Volume> = volumes
        .iter()
        .filter(|v| v.online() && v.identified_by != Identity::Weak)
        .filter(|v| strategy.destinations.iter().any(|d| d.takes(v)))
        .filter(|v| may_store_on(v).is_ok())
        .cloned()
        .collect();
    if strategy.off_site_required {
        found.sort_by_key(|v| !v.off_site);
    }
    found
}

/// Where a copy of a file goes on a storage place mounted at `mount`:
/// the place's folder plus the file's path relative to its source root
/// (the library folder, or the storage or declared folder it lies in),
/// so the source's folders are mirrored. A name taken by another file is
/// numbered when placed, never written over.
pub fn copy_path(mount: &Path, source_relative: &Path) -> PathBuf {
    mount.join(source_relative)
}

/// The folder catalogue snapshots go to, inside [`BACKUP_FOLDER`].
pub const CATALOGUE_FOLDER: &str = "catalogue";

/// Where the snapshots of the catalogue named `library` (its database
/// file's stem: several libraries can share a disk) go on a volume
/// mounted at `mount`: `Helios Backup/catalogue/<library>/`.
pub fn catalogue_path(mount: &Path, library: &str) -> PathBuf {
    mount
        .join(BACKUP_FOLDER)
        .join(CATALOGUE_FOLDER)
        .join(library)
}

/// The folders the catalogue's snapshots are copied to: on each
/// destination of `strategy` plugged in ([`destinations_online`]), the
/// [`catalogue_path`], when Helios may write there ([`may_write`]).
pub fn catalogue_destinations(
    strategy: &Strategy,
    volumes: &[Volume],
    library: &str,
) -> Vec<(Volume, PathBuf)> {
    destinations_online(strategy, volumes)
        .into_iter()
        .filter_map(|v| {
            let folder = catalogue_path(v.mount.as_deref()?, library);
            may_write(&v, &folder).ok()?;
            Some((v, folder))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use helios_vault::MemoryStore;

    use super::*;
    use crate::{VolumeKind, detect};

    fn disk(id: &str, roles: &[Role]) -> Volume {
        Volume {
            id: VolumeId(id.into()),
            identified_by: Identity::Uuid,
            kind: VolumeKind::External,
            roles: roles.iter().copied().collect(),
            ..detect::weak(id, Some(1_000))
        }
    }

    fn at(volume: &str, rel: &str, presence: Presence) -> Location {
        Location {
            volume: Some(VolumeId(volume.into())),
            rel_path: Some(rel.into()),
            presence,
            ..Location::seen(PathBuf::from("/x").join(rel), 1, 1, 1)
        }
    }

    fn verified(entries: &[(&str, &str)]) -> BTreeMap<String, u64> {
        entries
            .iter()
            .map(|(v, r)| (copy_key(&VolumeId((*v).into()), Path::new(r)), 5))
            .collect()
    }

    /// The vault's backup filter (`docs/design/library.md`, L4) takes the
    /// photos whose [`status`] marks them so, for every state: what the
    /// Library's `backup:` words matched in the window, now in the query.
    #[test]
    fn the_vault_filter_takes_what_each_status_marks() {
        use helios_vault::{BackupFilter, BackupState, Image, Query, parse_hash};
        let library = disk("uuid:lib", &[Role::Library]);
        let a = disk("uuid:a", &[Role::Storage]);
        let b1 = Volume {
            drive: Some("sdb".into()),
            ..disk("uuid:b1", &[Role::Storage])
        };
        let b2 = Volume {
            drive: Some("sdb".into()),
            ..disk("uuid:b2", &[Role::Storage])
        };
        let far = Volume {
            off_site: true,
            ..disk("uuid:far", &[Role::Storage])
        };
        let weak = Volume {
            identified_by: Identity::Weak,
            ..disk("weak:w", &[Role::Storage])
        };
        let volumes = [library, a, b1, b2, far, weak];
        let mut store = MemoryStore::default();
        let ids: Vec<ImageId> = (1..=6u8)
            .map(|n| {
                let hash = parse_hash(&format!("{n:02x}").repeat(32)).unwrap();
                let image = Image {
                    id: ImageId(hash),
                    size: 10,
                    partial: hash,
                };
                store.add_to_library(&image).unwrap();
                image.id
            })
            .collect();
        // (image, volume, verified, presence)
        let copies = [
            (0, "uuid:a", true, Presence::Present),
            (1, "uuid:b1", true, Presence::Present),
            (1, "uuid:b2", false, Presence::Present),
            (2, "uuid:a", false, Presence::Offline),
            (4, "uuid:a", true, Presence::Present),
            (4, "uuid:far", true, Presence::Offline),
            (5, "weak:w", true, Presence::Present),
            (5, "uuid:a", true, Presence::Missing),
        ];
        for (n, id) in ids.iter().enumerate() {
            let rel = format!("2024/{n}.raf");
            store
                .put_location(id, &at("uuid:lib", &rel, Presence::Present))
                .unwrap();
        }
        for (n, volume, _, presence) in copies {
            let rel = format!("Helios Backup/{volume}/{n}.raf");
            store
                .put_location(&ids[n], &at(volume, &rel, presence))
                .unwrap();
        }
        let vault = Vault::new(store);
        for (n, volume, checked, _) in copies {
            let rel = format!("Helios Backup/{volume}/{n}.raf");
            if checked {
                record_verified(
                    &vault,
                    &ids[n],
                    &VolumeId(volume.into()),
                    Path::new(&rel),
                    5,
                )
                .unwrap();
            }
        }
        for strategy in [
            None,
            Some(Strategy::default()),
            Some(Strategy {
                copies: 2,
                off_site_required: true,
                ..Strategy::default()
            }),
        ] {
            let marks: BTreeMap<ImageId, BackupState> =
                statuses(&vault, &volumes, strategy.as_ref())
                    .unwrap()
                    .into_iter()
                    .map(|(id, (s, _))| (id, state_of(&s)))
                    .collect();
            let rule = rule(&volumes, strategy.as_ref());
            for state in BackupState::ALL {
                let query = Query {
                    backup: Some(BackupFilter {
                        rule: rule.clone(),
                        states: vec![state],
                    }),
                    ..Query::default()
                };
                let cursor = vault.open_cursor(query).unwrap();
                let got = vault.cursor_ids(cursor.id, 0, 99).unwrap();
                let want: Vec<ImageId> = marks
                    .iter()
                    .filter(|(_, s)| **s == state)
                    .map(|(id, _)| *id)
                    .collect();
                assert_eq!(got, want, "{strategy:?}: {state:?}");
                let facets = vault.facets(&Query::default(), Some(&rule)).unwrap();
                assert_eq!(facets.count("backup", state.name()), want.len() as u64);
            }
        }
    }

    #[test]
    fn copies_count_per_drive_raid_once_weak_never_library_excluded() {
        let library = disk("uuid:lib", &[Role::Library]);
        let a = disk("uuid:a", &[Role::Storage]);
        // Two partitions of one disk.
        let b1 = Volume {
            drive: Some("sdb".into()),
            ..disk("uuid:b1", &[Role::Storage])
        };
        let b2 = Volume {
            drive: Some("sdb".into()),
            ..disk("uuid:b2", &[Role::Storage])
        };
        // Two volumes of one RAID array.
        let r1 = Volume {
            raid: true,
            drive: Some("md0".into()),
            off_site: true,
            ..disk("uuid:r1", &[Role::Storage])
        };
        let r2 = Volume {
            raid: true,
            drive: Some("md0".into()),
            ..disk("uuid:r2", &[Role::Storage])
        };
        let weak = Volume {
            identified_by: Identity::Weak,
            ..disk("weak:w", &[Role::Storage])
        };
        let scratch = disk("uuid:s", &[Role::Scratch]);
        let volumes = [library, a, b1, b2, r1, r2, weak, scratch];
        let locations = [
            at("uuid:lib", "2024/x.raf", Presence::Present),
            at("uuid:a", "Helios Backup/2024/x.raf", Presence::Offline),
            at("uuid:b1", "Helios Backup/2024/x.raf", Presence::Present),
            at("uuid:b2", "Helios Archive/2024/x.raf", Presence::Present),
            at("uuid:r1", "Helios Backup/2024/x.raf", Presence::Present),
            at("uuid:r2", "Helios Backup/2024/x.raf", Presence::Present),
            at("weak:w", "Helios Backup/2024/x.raf", Presence::Present),
            at("uuid:s", "Helios Backup/2024/x.raf", Presence::Present),
        ];
        let all: Vec<(&str, &str)> = locations
            .iter()
            .map(|l| {
                (
                    l.volume.as_ref().unwrap().as_str(),
                    l.rel_path.as_ref().unwrap().to_str().unwrap(),
                )
            })
            .collect();
        let strategy = Strategy {
            copies: 3,
            off_site_required: true,
            ..Strategy::default()
        };
        let s = status(&locations, &volumes, Some(&verified(&all)), Some(&strategy));
        // a (offline still counts), sdb once, md0 once; never the library,
        // the weak or the scratch volume.
        assert_eq!(s.have, 3, "{s:?}");
        assert_eq!(s.want, 3);
        assert!(s.off_site_ok && s.met());

        // Unverified copies do not count, and are told apart.
        let s = status(
            &locations,
            &volumes,
            Some(&verified(&[("uuid:a", "Helios Backup/2024/x.raf")])),
            Some(&strategy),
        );
        assert_eq!((s.have, s.unverified), (1, 2), "{s:?}");
        assert!(!s.off_site_ok && !s.met());

        // A missing copy never counts; no strategy wants nothing.
        let gone = [at("uuid:a", "Helios Backup/2024/x.raf", Presence::Missing)];
        let s = status(&gone, &volumes, Some(&verified(&all)), None);
        assert_eq!((s.have, s.want, s.off_site_ok), (0, 0, true));
        assert!(s.met());
    }

    #[test]
    fn writes_go_only_inside_storage_places() {
        let mut storage = disk("uuid:a", &[Role::Storage]);
        storage.mount = Some("/media/A".into());
        // Anywhere inside the place, mirroring the source's folders.
        assert!(may_write(&storage, Path::new("/media/A/2024/shoot/x.raf")).is_ok());
        assert!(may_write(&storage, Path::new("/media/A/Helios Backup/x.raf")).is_ok());
        assert!(may_write(&storage, Path::new("/media/A/../x.raf")).is_err());
        assert!(may_write(&storage, Path::new("/media/B/x.raf")).is_err());
        assert!(may_write(&storage, Path::new("/media/A")).is_err());
        assert_eq!(
            copy_path(Path::new("/media/A"), Path::new("2024/shoot/x.raf")),
            Path::new("/media/A/2024/shoot/x.raf")
        );
        let mut none = disk("uuid:n", &[]);
        none.mount = Some("/media/N".into());
        assert!(may_write(&none, Path::new("/media/N/x.raf")).is_err());
        let mut card = disk("uuid:c", &[Role::Storage]);
        card.kind = VolumeKind::Removable;
        card.has_dcim = true;
        card.mount = Some("/media/C".into());
        assert!(may_write(&card, Path::new("/media/C/x.raf")).is_err());
        let ingest = disk("uuid:i", &[Role::Storage, Role::Ingest]);
        assert!(may_store_on(&ingest).is_err());
    }

    /// A vault kept before storage places named `backup` and `archive`
    /// roles: both read as storage, in a volume and in a strategy.
    #[test]
    fn old_backup_and_archive_roles_read_as_storage() {
        let roles: BTreeSet<Role> =
            serde_json::from_value(json!(["backup", "archive", "library"])).unwrap();
        assert_eq!(roles, BTreeSet::from([Role::Library, Role::Storage]));
        let d: Destination = serde_json::from_value(json!({ "role": "archive" })).unwrap();
        assert_eq!(d, Destination::Role(Role::Storage));
        assert_eq!(
            serde_json::to_value(Role::Storage).unwrap(),
            json!("storage")
        );
    }

    #[test]
    fn catalogue_snapshots_go_to_the_destinations_plugged_in() {
        let mut a = disk("uuid:a", &[Role::Storage]);
        a.mount = Some("/media/A".into());
        let b = disk("uuid:b", &[Role::Storage]);
        let mut none = disk("uuid:n", &[]);
        none.mount = Some("/media/N".into());
        let s = Strategy::default();
        let found = catalogue_destinations(&s, &[a, b, none], "library");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0.id, VolumeId("uuid:a".into()));
        assert_eq!(
            found[0].1,
            Path::new("/media/A/Helios Backup/catalogue/library")
        );
        assert!(may_write(&found[0].0, &found[0].1).is_ok());
    }

    #[test]
    fn the_library_strategy_is_kept_in_the_vault() {
        let vault = Vault::new(MemoryStore::default());
        assert_eq!(
            load(&vault, &Scope::Library).unwrap(),
            None,
            "none at first"
        );
        let strategy = Strategy {
            copies: 2,
            destinations: vec![
                Destination::Role(Role::Storage),
                Destination::Volume(VolumeId("uuid:nas".into())),
            ],
            off_site_required: true,
            ..Strategy::default()
        };
        save(&vault, &Scope::Library, Some(&strategy)).unwrap();
        assert_eq!(load(&vault, &Scope::Library).unwrap(), Some(strategy));
        save(&vault, &Scope::Library, None).unwrap();
        assert_eq!(load(&vault, &Scope::Library).unwrap(), None);
    }

    #[test]
    fn a_strategy_kept_before_rules_reads_as_its_default_rule() {
        use crate::SupportClass::Normal;
        use crate::levels::{Alternative, Copy, LevelState, evaluate};
        // As a library kept it before rules: no `rules` key.
        let old: Strategy = serde_json::from_value(json!({
            "name": "Backup",
            "copies": 2,
            "destinations": [{ "volume": "uuid:nas" }],
            "off_site_required": true,
            "triggers": ["by_hand"],
        }))
        .unwrap();
        assert!(!old.has_rules());
        let rules = old.rules();
        let [rule] = rules.as_slice() else {
            panic!("one default rule: {rules:?}")
        };
        assert!(rule.catches_all());
        let want = vec![Alternative::of(&[(Normal, 3)]).off_site()];
        assert_eq!((&rule.minimum, &rule.target), (&want, &want));
        crate::levels::validate(&rules).unwrap();
        // The original plus two copies, one off site.
        let near = |d: &str| Copy::new(d, Normal, false);
        let far = Copy::new("far", Normal, true);
        assert_eq!(
            evaluate(rule, &[near("lib"), near("a"), near("b")]),
            LevelState::BelowMinimum
        );
        assert_eq!(
            evaluate(rule, &[near("lib"), near("a"), far]),
            LevelState::AtTarget
        );
        // The destination stays a preference.
        let nas = disk("uuid:nas", &[Role::Storage]);
        let other = disk("uuid:b", &[Role::Storage]);
        assert!(old.prefers(&nas) && !old.prefers(&other));
        // Its JSON is unchanged: no `rules` key is written back.
        assert!(serde_json::to_value(&old).unwrap().get("rules").is_none());
    }

    #[test]
    fn a_strategy_with_bad_rules_is_not_kept() {
        let vault = Vault::new(MemoryStore::default());
        let mut s = Strategy {
            rules: Strategy::default().rules(),
            ..Strategy::default()
        };
        s.rules[0].minimum.clear();
        assert!(save(&vault, &Scope::Library, Some(&s)).is_err());
        assert_eq!(load(&vault, &Scope::Library).unwrap(), None);
        s.rules = Strategy::default().rules();
        save(&vault, &Scope::Library, Some(&s)).unwrap();
        assert_eq!(load(&vault, &Scope::Library).unwrap(), Some(s));
    }
}
