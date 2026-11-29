//! Import connectors (`docs/design/import-connectors.md`, section 2).
//!
//! A [`Connector`] knows one kind of source: it lists a source's items
//! page by page after an opaque [`Cursor`], gives each item a stable id, a
//! decorative path, metadata, a size and a claimed hash when it has them,
//! says how Helios reads the bytes ([`Access`]) and fetches them. Helios,
//! never the connector, computes the BLAKE3 identity of what it imports.
//!
//! A [`ConnectorProvider`] is a connector's manifest (data, readable
//! without running anything) and its constructor; [`registry`] lists the
//! providers Helios knows, as `helios_node::registry()` lists image
//! modules. The local folder ([`folder`]) and the mounted card ([`card`])
//! are its first two; plugins join it in a later slice.
//!
//! Connectors that need an account declare a connection process
//! (`[[connect]]`): [`connect`] drives it, [`account`] keeps what it
//! found.
//!
//! [`contract`] is the suite every connector passes; [`land`] is the part
//! file fetched bytes land in, hashed as they arrive.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use helios_core::config::Contracts;
use serde::{Deserialize, Serialize};

pub mod account;
pub mod budget;
pub mod camera;
pub mod camera_photo;
pub mod card;
pub mod connect;
pub mod contract;
/// A connector declaring a form and a test step, for tests.
#[doc(hidden)]
pub mod fake;
/// A connector listing an account's albums page by page, for tests.
#[doc(hidden)]
pub mod fake_albums;
pub mod folder;
pub mod keyring;
pub mod land;
pub mod local;
pub mod oauth;
pub mod ranged;

/// The version of the connector interface this crate speaks.
pub const INTERFACE: u32 = 1;

/// The page size a listing asks for when it has no reason to ask for
/// another: 500 items, as the importer protocol's version 2.
pub const PAGE: usize = 500;

/// One kind of source.
pub trait Connector: Send + Sync {
    /// Id, label and what it can do.
    fn describe(&self) -> ConnectorInfo;

    /// The sources present now under an account (cards plugged in, phones
    /// connected), for the import window's Sources column. A connector
    /// without detection returns the sources it was given.
    fn sources(&self, account: Option<&AccountRef>) -> Result<Vec<SourceRef>, ConnectorError>;

    /// One page of at most `page` items of a source, from the start
    /// (`from: None`) or after a cursor. The cursor is opaque: Helios keeps
    /// it and gives it back, possibly to another instance of the
    /// connector, possibly in another run.
    fn list(
        &self,
        source: &SourceRef,
        from: Option<&Cursor>,
        page: usize,
        cancel: &Cancel,
    ) -> Result<Page, ConnectorError>;

    /// What changed since a cursor, when `caps.changes` (a change feed).
    fn changes(
        &self,
        _source: &SourceRef,
        _since: &Cursor,
        _cancel: &Cancel,
    ) -> Result<Page, ConnectorError> {
        Err(ConnectorError::Unsupported)
    }

    /// A small preview without fetching the file, when `caps.thumbnails`:
    /// an encoded picture (JPEG, PNG) at most `max_side` pixels on its
    /// long side, or about.
    fn thumbnail(
        &self,
        _item: &ItemRef,
        _max_side: u32,
    ) -> Result<Option<Vec<u8>>, ConnectorError> {
        Ok(None)
    }

    /// Proves the connection under an account (the `test` step of a
    /// connection process): the account's name as the source knows it
    /// (an e-mail address, a server), or why it fails.
    fn probe(
        &self,
        _account: Option<&AccountRef>,
        _cancel: &Cancel,
    ) -> Result<Probed, ConnectorError> {
        Err(ConnectorError::Unsupported)
    }

    /// One page of at most `page` albums of an account, when
    /// `caps.collections`: from the start (`from: None`) or after a
    /// cursor, as opaque as a listing's. Each album is a source of its
    /// own, its photos listed by [`Connector::list`].
    fn collections(
        &self,
        _account: &AccountRef,
        _from: Option<&Cursor>,
        _page: usize,
        _cancel: &Cancel,
    ) -> Result<Collections, ConnectorError> {
        Err(ConnectorError::Unsupported)
    }

    /// Starts a picking under an account, when `caps.picks`: the page
    /// the person picks on, which Helios opens in the system browser.
    /// What is picked is then listed under the account's source.
    fn pick(&self, _account: &AccountRef, _cancel: &Cancel) -> Result<Pick, ConnectorError> {
        Err(ConnectorError::Unsupported)
    }

    /// Waits for the person to finish picking, at most until `deadline`:
    /// `true` once done, `false` at the deadline.
    fn picked(
        &self,
        _deadline: std::time::Instant,
        _cancel: &Cancel,
    ) -> Result<bool, ConnectorError> {
        Err(ConnectorError::Unsupported)
    }

    /// Ends the picking (the service forgets it), its items imported or
    /// given up.
    fn end_pick(&self) -> Result<(), ConnectorError> {
        Ok(())
    }

    /// How Helios reads the item's bytes: in place (a mounted folder) or
    /// fetched.
    fn access(&self, item: &ItemRef) -> Access;

    /// Writes the item's bytes into `sink`, from byte `offset` when the
    /// connector can resume (`caps.resume`). Helios owns the sink.
    fn fetch(
        &self,
        item: &ItemRef,
        offset: u64,
        sink: &mut dyn FetchSink,
        cancel: &Cancel,
    ) -> Result<Fetched, ConnectorError>;
}

/// What a connector is and can do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorInfo {
    /// `folder`, `card`, later `google-photos`, `mtp`…
    pub id: String,
    /// Its name, as a text key and its English fallback.
    pub label: Text,
    pub caps: Caps,
}

/// A text shown to the person: its key in the translations and the
/// English it falls back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub key: String,
    pub en: String,
}

impl Text {
    pub fn new(key: &str, en: &str) -> Self {
        Self {
            key: key.to_owned(),
            en: en.to_owned(),
        }
    }
}

/// What a connector can do.
// A table of independent capability flags, read by name, as the manifest
// declares them: not a state machine hiding in booleans.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent capability flags read by name, as the manifest declares them"
)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Caps {
    /// It needs a sign-in.
    pub accounts: bool,
    /// Its sources come and go (cards, phones).
    pub detect: bool,
    /// The hash it claims for its items, if any.
    pub claims: Option<HashAlgo>,
    /// Sizes are known before a fetch.
    pub sizes: bool,
    pub thumbnails: bool,
    /// A fetch can start from an offset.
    pub resume: bool,
    /// A change feed ([`Connector::changes`]).
    pub changes: bool,
    pub originals: Originals,
    /// Its items are picked by the person in the service's own page
    /// ([`Connector::pick`]): the import window offers "Pick photos…".
    pub picks: bool,
    /// It lists an account's albums ([`Connector::collections`]), each a
    /// source the import window can select: the `collections` browser.
    /// A service whose API keeps the albums to itself (Google Photos'
    /// Picker) declares none.
    pub collections: bool,
    /// What its service lets Helios ask, so reading ahead (glances of
    /// items not shown yet) stays within it.
    pub limits: Limits,
}

/// How many requests a connector's service allows, per account: an
/// import's downloads and the read-ahead of glances share one
/// [`budget::Budget`] held to them. `None`: no limit declared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Requests a second.
    pub per_second: Option<u32>,
    /// Requests a minute.
    pub per_minute: Option<u32>,
    /// Requests a day: a hint of the service's daily quota.
    pub per_day: Option<u32>,
    /// Requests under way at once, downloads and thumbnails together.
    pub parallel: Option<u32>,
    /// When the daily quota ([`Limits::per_day`]) starts again: an import
    /// that spent it pauses until then. `None`: a day after the oldest
    /// request counted (a sliding day).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_reset: Option<DayReset>,
}

/// When a service's daily quota starts again ([`Limits::day_reset`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DayReset {
    /// At midnight UTC.
    Utc,
    /// At midnight Pacific time, daylight saving time included (Google's
    /// APIs).
    UsPacific,
}

impl DayReset {
    /// The first reset after `now`, both in seconds since the epoch.
    pub fn next_after(self, now: u64) -> u64 {
        const DAY: i64 = 86_400;
        let now = now as i64;
        let offset = |t: i64| match self {
            Self::Utc => 0,
            Self::UsPacific => us_pacific_offset(t),
        };
        // The local day after the one `now` is in, its midnight on the
        // offset of that moment (a day saving change happens at 2 am).
        let next_day = (now + offset(now)).div_euclid(DAY) + 1;
        let guess = next_day * DAY - offset(now);
        (next_day * DAY - offset(guess)) as u64
    }
}

/// Pacific time's offset from UTC at `t` (seconds since the epoch), in
/// seconds: daylight saving from the second Sunday of March, 2 am, to the
/// first Sunday of November, 2 am.
fn us_pacific_offset(t: i64) -> i64 {
    const HOUR: i64 = 3_600;
    let year = civil_from_days(t.div_euclid(86_400)).0;
    let sunday_from = |month: u32, first: u32| {
        let day = days_from_civil(year, month, first);
        // 1970-01-01 was a Thursday: 0 is a Sunday.
        day + (7 - (day + 4).rem_euclid(7)) % 7
    };
    let starts = sunday_from(3, 8) * 86_400 + 10 * HOUR;
    let ends = sunday_from(11, 1) * 86_400 + 9 * HOUR;
    if (starts..ends).contains(&t) {
        -7 * HOUR
    } else {
        -8 * HOUR
    }
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year, month and day of a count of days since 1970-01-01 (Howard
/// Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A hash algorithm a connector may claim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HashAlgo {
    Blake3,
    Md5,
    Sha1,
    Sha256,
    /// One Helios cannot compute: recorded, reported as unchecked.
    Other(String),
}

impl HashAlgo {
    /// Its name, as manifests and the claimed-hash table write it
    /// (`md5`, `sha1`…; an unknown one as given).
    pub fn name(&self) -> &str {
        match self {
            Self::Blake3 => "blake3",
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
            Self::Other(name) => name,
        }
    }
}

/// Whether a source's bytes are the ones uploaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Originals {
    /// The very file (a card, a folder).
    #[default]
    Exact,
    /// Bytes that may differ from the upload (a service re-encoding).
    Rendered,
}

/// One identity on a connector, when it has any.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountRef {
    pub connector: String,
    pub id: String,
}

/// A picking started ([`Connector::pick`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    /// The page the person picks on.
    pub url: String,
    /// The source the picked items are listed under.
    pub source: SourceRef,
}

/// An album of an account's service ([`Connector::collections`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    /// The album as a source: its id the connector's, its label the
    /// album's name; [`Connector::list`] lists its photos.
    pub source: SourceRef,
    /// How many items it holds, when the service says.
    pub count: Option<u64>,
}

/// One page of an account's albums.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collections {
    pub collections: Vec<Collection>,
    /// Where the next page starts: `None` once every album was listed.
    pub next: Option<Cursor>,
}

/// What a connection's test found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probed {
    /// The account's name as the source knows it.
    pub label: Option<String>,
}

/// One place a connector lists: a folder, a card, a phone.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceRef {
    /// The connector it belongs to.
    pub connector: String,
    /// Stable within the connector: for a local source, its path.
    pub id: String,
    /// Its name as shown: a card's label, a folder's name.
    pub label: String,
    /// Where it is mounted, for a local source.
    pub root: Option<PathBuf>,
    /// Its size in bytes, when known (a card's capacity).
    pub capacity: Option<u64>,
    /// The camera its photos come from, when its connector detected it
    /// (a card's first files, a camera over its cable): the host shows
    /// its name and a drawing of its kind ([`camera::Camera`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<camera::Camera>,
}

/// An opaque position in a source's listing, kept by Helios between runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cursor(pub String);

/// A cancellation flag, shared with whoever may stop the work.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// A flag set elsewhere (a scan's stop).
    pub fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// One page of a listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub items: Vec<Item>,
    /// Where the next page starts: `None` once the listing is complete.
    pub next: Option<Cursor>,
    /// Every item of the source was listed.
    pub complete: bool,
}

/// An item's id: stable within its source, the resume and dedup key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ItemId(pub String);

/// One file a source holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    /// Decorative: shown, used for names, never trusted for identity.
    pub path: String,
    pub size: Option<u64>,
    /// When the bytes last changed, in seconds since 1970.
    pub modified: Option<i64>,
    /// The capture time, when the source knows it, in seconds since 1970.
    pub taken: Option<i64>,
    pub kind: ItemKind,
    pub mime: Option<String>,
    /// The source's opinion, keyed by XMP property names (`tiff:Model`,
    /// `exif:DateTimeOriginal`, `dc:subject`…); the file's own metadata
    /// wins after a fetch.
    pub metadata: BTreeMap<String, String>,
    /// The hash the source states, in its algorithm.
    pub claim: Option<Claim>,
    /// Changes when the item's bytes change (an `ETag`).
    pub revision: Option<String>,
    /// Items the source knows belong together: a RAW+JPEG pair and its
    /// sidecars share one (a DCF object's base name).
    pub group: Option<String>,
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemKind {
    Photo,
    Raw,
    Video,
    Sidecar,
}

/// A hash as a source states it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub algorithm: HashAlgo,
    /// Lowercase hexadecimal.
    pub digest: String,
}

/// An item as Helios asks for it again: its source and id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemRef {
    pub source: SourceRef,
    pub id: ItemId,
}

/// How Helios reads an item's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// The file is here, readable where it is.
    InPlace(PathBuf),
    /// The bytes come through [`Connector::fetch`].
    Fetch,
}

/// Where a fetch writes: Helios's, which hashes as bytes arrive.
pub trait FetchSink {
    fn accept(&mut self, chunk: &[u8]) -> std::io::Result<()>;
}

impl FetchSink for Vec<u8> {
    fn accept(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        self.extend_from_slice(chunk);
        Ok(())
    }
}

/// What a fetch wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub bytes: u64,
    pub mime: Option<String>,
}

/// Why a connector call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectorError {
    Unsupported,
    NotFound,
    /// The item went away.
    Gone,
    Offline,
    /// Retry after a sign-in.
    AuthNeeded,
    /// Retry after listing again (a download link expired).
    Expired,
    RateLimited {
        retry_after: Option<Duration>,
    },
    /// The work was cancelled.
    Cancelled,
    Transient(String),
    Fatal(String),
}

impl std::fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("not supported by this source"),
            Self::NotFound => f.write_str("not found"),
            Self::Gone => f.write_str("no longer there"),
            Self::Offline => f.write_str("offline"),
            Self::AuthNeeded => f.write_str("sign-in needed"),
            Self::Expired => f.write_str("expired"),
            Self::RateLimited {
                retry_after: Some(d),
            } => write!(f, "asked to wait {} s", d.as_secs()),
            Self::RateLimited { retry_after: None } => f.write_str("asked to wait"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Transient(e) | Self::Fatal(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for ConnectorError {}

/// A connector's manifest: what Helios knows of it without running it
/// (section 8.1 of the design).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorManifest {
    pub id: String,
    pub version: String,
    pub label: Text,
    pub description: Text,
    pub caps: Caps,
    /// What it needs from the machine and the person.
    #[serde(default)]
    pub needs: Needs,
    /// Its settings' schema; `null` when it has none.
    #[serde(default)]
    pub settings: serde_json::Value,
    /// The platforms it runs on (`linux`, `windows`, `macos`); empty: all.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// The connector interface version it speaks ([`INTERFACE`]).
    pub interface: u32,
    /// The connection process Helios drives before the first listing
    /// (`[[connect]]`, section 2.4.1); empty for folders and cards.
    #[serde(default)]
    pub connect: Vec<ConnectStep>,
    /// How the import window browses its sources, in the order offered
    /// (section 3.9); empty: [`ConnectorManifest::browsers`] derives them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub browsers: Vec<Browser>,
    /// What the import window's "Add…" wizard asks to set a new source
    /// of it up (section 3.7); `None`: [`ConnectorManifest::setup`]
    /// derives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<Setup>,
}

impl ConnectorManifest {
    /// What setting a new source of it up asks: the declared setup, else
    /// an account's sign-in for a connector that connects one, else
    /// nothing (the "Add…" wizard does not offer it).
    pub fn setup(&self) -> Option<Setup> {
        if let Some(setup) = &self.setup {
            return Some(setup.clone());
        }
        (self.caps.accounts || !self.connect.is_empty()).then(|| Setup {
            asks: SetupAsks::Account,
            icon: "cloud".into(),
            auto: None,
            placement: Placement::CopyOnly,
            naming: Vec::new(),
            one_source_per_account: false,
        })
    }

    /// The browsers its sources are shown in: the ones declared, else
    /// the picker for a connector whose items are picked in the service's
    /// own page, else its albums for one that lists them, else one flat
    /// folder.
    pub fn browsers(&self) -> Vec<Browser> {
        if !self.browsers.is_empty() {
            let mut seen = Vec::with_capacity(self.browsers.len());
            for b in &self.browsers {
                if !seen.contains(b) {
                    seen.push(*b);
                }
            }
            return seen;
        }
        if self.caps.picks {
            vec![Browser::Picker]
        } else if self.caps.collections {
            vec![Browser::Collections]
        } else {
            vec![Browser::Folder]
        }
    }

    /// Where `described` (the caps a connector's `describe` reports)
    /// and this manifest disagree, so the two cannot drift: the caps
    /// themselves, the `picker` browser declared exactly when it picks,
    /// and the `collections` browser offered when it lists albums.
    /// Empty: they agree.
    pub fn disagreements(&self, described: &Caps) -> Vec<String> {
        let mut out = Vec::new();
        if described != &self.caps {
            out.push(format!(
                "`{}`: describe() reports {described:?}, the manifest {:?}",
                self.id, self.caps
            ));
        }
        let browsers = self.browsers();
        if self.caps.picks != browsers.contains(&Browser::Picker) {
            out.push(format!(
                "`{}`: caps.picks is {} but the `picker` browser is {}",
                self.id,
                self.caps.picks,
                if self.caps.picks {
                    "not declared"
                } else {
                    "declared"
                }
            ));
        }
        if self.caps.collections && !browsers.contains(&Browser::Collections) {
            out.push(format!(
                "`{}`: caps.collections without the `collections` browser",
                self.id
            ));
        }
        out
    }
}

/// A way of browsing a source in the import window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Browser {
    /// Its folders and subfolders, one folder's photos (with its
    /// subfolders') at a time.
    Tree,
    /// Every photo in one flat folder.
    Folder,
    /// The albums of a service.
    Collections,
    /// By capture date.
    Timeline,
    /// The service's own picking page ([`Connector::pick`]).
    Picker,
}

impl Browser {
    /// Every browser, in the order the import window offers them.
    pub const ALL: [Self; 5] = [
        Self::Tree,
        Self::Folder,
        Self::Collections,
        Self::Timeline,
        Self::Picker,
    ];

    /// Its name, as manifests and the saved sources write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::Folder => "folder",
            Self::Collections => "collections",
            Self::Timeline => "timeline",
            Self::Picker => "picker",
        }
    }

    /// The browser of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }
}

/// How a new source of a connector is set up: the steps the import
/// window's "Add…" wizard draws for it, so the window names no connector
/// (section 3.7), and which import options its sources are offered, so
/// the import window and its profile editor test no connector either:
/// whether its photos are added in place or copied ([`Placement`]), the
/// fields a copy's name may use, and its automatic import. Its parameters
/// come from its source contract.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    /// What a new source is: the one thing the wizard asks for it.
    pub asks: SetupAsks,
    /// Its icon in the wizard and the Sources column: a Phosphor icon's
    /// name (`folder`, `camera`, `cloud`).
    pub icon: String,
    /// The automatic import its sources are offered; `None`: none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<AutoImport>,
    /// Whether its photos are added where they are or copied.
    pub placement: Placement,
    /// The fields a copy's name pattern may use (`stem`, `date`, `time`,
    /// `camera`…, as [`NAME_FIELDS`] lists them); empty: every one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub naming: Vec<String>,
    /// One source per account is enough (a service whose source is the
    /// account itself): a second source on an account, or on another
    /// account signed in as the same identity, is refused and the
    /// existing one offered instead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub one_source_per_account: bool,
}

/// The fields of a copy's name pattern, as `{field}` in it.
pub const NAME_FIELDS: [&str; 10] = [
    "stem", "date", "time", "year", "month", "day", "camera", "maker", "frame", "seq",
];

impl Setup {
    /// Whether a copy's name may use `field` (`stem`, `date`…).
    pub fn names_with(&self, field: &str) -> bool {
        self.naming.is_empty() || self.naming.iter().any(|f| f == field)
    }

    /// Whether every `{field}` of the name pattern `pattern` is one its
    /// copies may be named with.
    pub fn names_pattern(&self, pattern: &str) -> bool {
        pattern
            .split('{')
            .skip(1)
            .filter_map(|rest| rest.split_once('}'))
            .all(|(field, _)| self.names_with(field))
    }
}

/// Where a connector's photos go at import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
    /// Added where they are unless the profile copies them (a folder).
    #[default]
    Add,
    /// Copied unless the person adds them in place (a card, wiped later).
    Copy,
    /// Always copied: they are not files on this machine (a service).
    CopyOnly,
}

impl Placement {
    /// Whether a profile's copy choice is asked for its sources.
    pub fn asks(self) -> bool {
        self != Self::CopyOnly
    }
}

/// What a new source of a connector is set up from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupAsks {
    /// A folder on this machine, typed or chosen.
    Path,
    /// A removable volume among those mounted (a card, a camera).
    Volume,
    /// An account of the connector, picked or signed in to.
    #[default]
    Account,
}

impl SetupAsks {
    /// Its name, as the `import.sources.add` command's documentation
    /// and errors say it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Volume => "volume",
            Self::Account => "account",
        }
    }
}

/// When a source imports on its own, as its connector offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AutoImport {
    /// When its volume is plugged in.
    Plugged,
    /// When new files appear in it.
    NewFiles,
}

/// What a connector needs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Needs {
    pub account: bool,
    pub network: bool,
    pub usb: bool,
}

/// One step of a declared connection process, which Helios drives itself
/// so every connector gets the same screens, states and tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectStep {
    /// Names the step, so a reconnection replays only the steps that
    /// failed.
    pub id: String,
    #[serde(flatten)]
    pub kind: StepKind,
}

/// What a connection step asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum StepKind {
    /// The system browser on the consent page, PKCE and a loopback
    /// redirect.
    Oauth {
        authorize: String,
        token: String,
        #[serde(default)]
        scopes: Vec<String>,
        /// Where a token is revoked on signing out, when the service has
        /// one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revoke: Option<String>,
        /// The client id, when the connector ships one; the environment
        /// and the account's own override it ([`oauth`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    /// A form built from a schema; its secret fields go to the keyring.
    Form { schema: serde_json::Value },
    /// An instruction to follow on the device, and a wait for it.
    Device {
        instruction: Text,
        #[serde(default = "device_timeout")]
        timeout_secs: u64,
    },
    /// A fingerprint to confirm once, remembered per account.
    Trust,
    /// A code shown on one side and typed on the other.
    Code,
    /// A call proving the connection, as the last step.
    Test,
}

fn device_timeout() -> u64 {
    120
}

/// A connector's settings, as its manifest's schema describes them.
pub type Settings = serde_json::Value;

/// The cards and cameras mounted now.
pub type CardsFn = Arc<dyn Fn() -> Vec<helios_storage::Card> + Send + Sync>;
/// The folders a host gives the folder connector as its sources.
pub type PlacesFn = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// An account's access token, by account id.
pub type TokenFn = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// The values the person gave an account's or a source's settings
/// (`level`), by key, for the account or source `id`, the keys of
/// `contract` read: secrets from the keyring as the call is made. What a
/// plugin's connector hands its plugin with each call.
pub type ValuesFn = Arc<
    dyn Fn(
            helios_core::config::Level,
            &str,
            &helios_core::config::Contract,
        ) -> serde_json::Map<String, serde_json::Value>
        + Send
        + Sync,
>;

/// What the host gives connectors.
#[derive(Clone, Default)]
pub struct ConnectorServices {
    /// The cards mounted, as the host last polled them; `None`: the card
    /// connector asks the system itself.
    pub cards: Option<CardsFn>,
    /// The folders the person keeps (recent, favourites): the folder
    /// connector's sources.
    pub places: Option<PlacesFn>,
    /// A valid access token for an account, by id, renewed when it
    /// expired (`oauth::OAuth::access_token`): what a connector signed in
    /// through an `oauth` step calls its service with.
    pub token: Option<TokenFn>,
    /// The accounts' and sources' configuration values; `None`: their
    /// contracts' defaults.
    pub values: Option<ValuesFn>,
}

impl std::fmt::Debug for ConnectorServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectorServices")
            .field("cards", &self.cards.is_some())
            .field("places", &self.places.is_some())
            .field("token", &self.token.is_some())
            .field("values", &self.values.is_some())
            .finish()
    }
}

/// A connector's manifest and constructor.
pub trait ConnectorProvider: Send + Sync {
    /// Data, readable without running the connector.
    fn manifest(&self) -> ConnectorManifest;

    /// What configures it, each account it connects and each source it
    /// reads (the configuration contract, [`helios_core::config`]);
    /// nothing by default.
    fn config(&self) -> Contracts {
        Contracts::default()
    }

    fn create(
        &self,
        settings: &Settings,
        services: &ConnectorServices,
    ) -> Result<Box<dyn Connector>, ConnectorError>;
}

/// A provider in the registry.
pub type ProviderRef = Arc<dyn ConnectorProvider>;

/// The connectors Helios knows, by id. In id order, which puts cards
/// before folders, as the import window shows them.
pub fn registry() -> BTreeMap<&'static str, ProviderRef> {
    BTreeMap::from([
        (card::ID, Arc::new(card::CardProvider) as ProviderRef),
        (folder::ID, Arc::new(folder::FolderProvider) as ProviderRef),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bundled connector reports, through `describe`, the caps its
    /// manifest declares, and its browsers agree with them.
    #[test]
    fn every_bundled_connector_describes_what_its_manifest_declares() {
        let mut providers: Vec<ProviderRef> = registry().into_values().collect();
        providers.push(Arc::new(fake::FakeProvider));
        providers.push(Arc::new(fake_albums::AlbumsProvider::new(
            &[("Trip", 1)],
            2,
        )));
        for provider in providers {
            let manifest = provider.manifest();
            let connector = provider
                .create(&Settings::Null, &ConnectorServices::default())
                .unwrap();
            let caps = connector.describe().caps;
            assert_eq!(manifest.disagreements(&caps), Vec::<String>::new());
        }
    }

    #[test]
    fn a_picker_without_picks_or_picks_without_a_picker_disagree() {
        let mut m = fake::FakeProvider.manifest();
        m.browsers = vec![Browser::Picker];
        let caps = m.caps.clone();
        assert_eq!(m.disagreements(&caps).len(), 1);
        m.caps.picks = true;
        assert_eq!(m.disagreements(&caps).len(), 1, "describe() lags");
        assert!(m.disagreements(&m.caps.clone()).is_empty());
        m.browsers = vec![Browser::Folder];
        assert_eq!(m.disagreements(&m.caps.clone()).len(), 1);
    }

    #[test]
    fn a_daily_quota_starts_again_at_midnight_pacific_time() {
        let p = DayReset::UsPacific;
        // Noon in November (PST): 08:00 UTC the next day.
        assert_eq!(p.next_after(1_795_636_800), 1_795_680_000);
        // Noon in July (PDT): 07:00 UTC the next day.
        assert_eq!(p.next_after(1_782_907_200), 1_782_975_600);
        // 1 am PST on the day summer time starts (2026-03-08): the next
        // midnight is already PDT.
        assert_eq!(p.next_after(1_772_960_400), 1_773_039_600);
        // 1:30 am PDT on the day it ends (2026-11-01): the next midnight
        // is PST.
        assert_eq!(p.next_after(1_793_521_800), 1_793_606_400);
        assert_eq!(DayReset::Utc.next_after(1_795_636_800), 1_795_651_200);
    }

    #[test]
    fn the_registry_lists_cards_then_folders_each_under_its_manifest_id() {
        let registry = registry();
        assert_eq!(
            registry.keys().copied().collect::<Vec<_>>(),
            ["card", "folder"]
        );
        for (id, provider) in &registry {
            let manifest = provider.manifest();
            assert_eq!(manifest.id, *id);
            assert_eq!(manifest.interface, INTERFACE);
            // Folders and cards declare no connection process.
            assert!(manifest.connect.is_empty());
            assert!(manifest.browsers().contains(&Browser::Timeline), "{id}");
            let connector = provider
                .create(&Settings::Null, &ConnectorServices::default())
                .unwrap();
            assert_eq!(connector.describe().id, *id);
            assert_eq!(connector.describe().caps, manifest.caps);
            // Each declares its sources' choices, soundly, and nothing
            // for itself or accounts it does not have.
            let config = provider.config();
            assert_eq!(config.problems(), Vec::<String>::new(), "{id}");
            assert!(config.own.is_empty() && config.account.is_empty());
            for key in [
                "copy",
                "into",
                "layout",
                "rename",
                "duplicates",
                "darktable",
                "camera_look",
            ] {
                assert!(config.source.get(key).is_some(), "{id}: {key}");
            }
        }
        // A card's photos are copied unless the person switches; a
        // folder's are added where they are.
        let copy = |id: &str| registry[id].config().source.defaults()["copy"].clone();
        assert_eq!(copy("card"), serde_json::json!(true));
        assert_eq!(copy("folder"), serde_json::json!(false));
    }

    #[test]
    fn a_declared_connection_process_reads_as_data() {
        let manifest: ConnectorManifest = serde_json::from_value(serde_json::json!({
            "id": "nas",
            "version": "1.0.0",
            "label": { "key": "connect-nas", "en": "NAS" },
            "description": { "key": "connect-nas-about", "en": "A share" },
            "caps": { "sizes": true },
            "interface": 1,
            "connect": [
                { "id": "server", "kind": "form", "schema": { "host": "string" } },
                { "id": "cert", "kind": "trust" },
                { "id": "allow", "kind": "device",
                  "instruction": { "key": "k", "en": "Allow access on the phone" } },
                { "id": "probe", "kind": "test" }
            ]
        }))
        .unwrap();
        let kinds: Vec<_> = manifest.connect.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(kinds, ["server", "cert", "allow", "probe"]);
        assert!(matches!(
            manifest.connect[2].kind,
            StepKind::Device {
                timeout_secs: 120,
                ..
            }
        ));
        assert_eq!(manifest.connect[3].kind, StepKind::Test);
        assert!(manifest.caps.sizes && !manifest.caps.detect);
        // A round trip keeps it whole.
        let again: ConnectorManifest =
            serde_json::from_value(serde_json::to_value(&manifest).unwrap()).unwrap();
        assert_eq!(again, manifest);
    }

    #[test]
    fn a_setup_declares_how_its_photos_are_placed_and_named() {
        let registry = registry();
        let setup = |id: &str| registry[id].manifest().setup().unwrap();
        assert_eq!(setup(card::ID).placement, Placement::Copy);
        assert_eq!(setup(folder::ID).placement, Placement::Add);
        assert!(setup(folder::ID).names_pattern("{date}_{camera}_{stem}"));
        let read: Setup = serde_json::from_value(serde_json::json!({
            "asks": "account", "icon": "cloud", "placement": "copy-only",
            "naming": ["stem", "date", "seq"]
        }))
        .unwrap();
        assert!(!read.placement.asks());
        assert!(read.names_pattern("{date}-{seq}"));
        assert!(!read.names_pattern("{date}_{time}_{camera}"));
        // A connector that connects an account is copied, as derived.
        let mut manifest = registry[folder::ID].manifest();
        manifest.setup = None;
        manifest.caps.accounts = true;
        assert_eq!(manifest.setup().unwrap().placement, Placement::CopyOnly);
    }
}
