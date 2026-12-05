//! The SQLite driver of the vault: one database file, readable with
//! standard tools. It implements `helios_vault::Store` and passes the
//! vault's contract; nothing above the store knows SQLite is there.
//!
//! Durability: the database runs in WAL mode with `synchronous=NORMAL`, so
//! readers never block the writer and a crash loses at most the last
//! commits, never the file. Several connections (several processes) share
//! one vault through SQLite's own locking: a writer waits up to
//! [`Options::busy_timeout`] for another one, and every write that takes
//! more than one statement runs in one `BEGIN IMMEDIATE` transaction. There
//! is no lock file.
//!
//! Schema: numbered migrations and `PRAGMA user_version`, with a verified
//! snapshot before any change (see the `migrate` module and [`snapshot`]).
//!
//! Integrity: closing a vault leaves a clean-shutdown marker in it, and
//! opening one clears it. A vault opened without the marker was not closed
//! (a crash, a kill, a power cut): `PRAGMA quick_check` runs before it is
//! used, and a vault that fails it opens read-only, with the latest
//! snapshot named ([`OpenError::Damaged`]). With several processes on one
//! vault, the marker is a hint, not a proof: a process that opens while
//! another one runs checks for nothing, and a crash while another process
//! closes cleanly goes unseen until the next scheduled snapshot, whose copy
//! is checked too.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use serde::Serialize;
use serde_json::Value;

use helios_core::ContentHash;
use helios_vault::capture::CAPTURED;
use helios_vault::capture::{CAMERA_MODEL, FILE_TYPE, LENS};
use helios_vault::cull;
use helios_vault::fields::{
    AuditEntry, Backups, Facets, LABELS, Order, PICKED, Query, RATING, REJECTED, Sort, TAGS,
};
use helios_vault::rules::{Condition, Match, Rule, RuleKind};
use helios_vault::storage::VERIFIED;
use helios_vault::storage::VolumeId;
use helios_vault::vfolders::{self, VFolder};
use helios_vault::{
    FileRole, Folder, FolderState, Image, ImageId, LibraryFlag, Location, PhotoFile, Presence,
    Sighting, Store, ToRead, Version, VersionId, parse_hash,
};

pub mod health;
mod migrate;
pub mod snapshot;

/// The fact kinds this crate publishes.
pub const FACTS: &[helios_core::FactDecl] = &[helios_core::FactDecl::of::<Progress>(
    "A database snapshot or migration moved on",
)];

pub use migrate::{Migrated, SCHEMA_VERSION};

/// How a vault database is opened.
#[derive(Clone)]
pub struct Options {
    /// How long a write waits for another connection's write before it
    /// fails as busy.
    pub busy_timeout: Duration,
    /// Told how a long operation (a snapshot, a migration) advances. The
    /// store has no bus of its own: [`Progress`] is a bus event, so the
    /// caller can publish it as it comes.
    pub on_progress: Option<OnProgress>,
    /// How many snapshots are kept: taking one removes the oldest beyond
    /// this (at least one is always kept).
    pub keep_snapshots: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            busy_timeout: Duration::from_secs(5),
            on_progress: None,
            keep_snapshots: 5,
        }
    }
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("busy_timeout", &self.busy_timeout)
            .field("on_progress", &self.on_progress.is_some())
            .field("keep_snapshots", &self.keep_snapshots)
            .finish()
    }
}

/// Receives [`Progress`] reports.
pub type OnProgress = Arc<dyn Fn(&Progress) + Send + Sync>;

/// How far a long operation is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Progress {
    /// "snapshot" (pages copied) or "migration" (steps run).
    pub stage: String,
    pub done: u64,
    pub total: u64,
    /// The step starting, for a migration ("2 add an index").
    pub step: Option<String>,
}

impl helios_core::Event for Progress {
    const KIND: &'static str = "helios.vault.migration_progress";
}

/// Why a vault database could not be opened.
#[derive(Debug)]
pub enum OpenError {
    Sqlite(String),
    /// Written by a newer Helios: this one does not know its schema and
    /// does not touch it (there is no downgrade).
    TooNew {
        found: u32,
        supported: u32,
    },
    /// The snapshot before a migration could not be made or verified;
    /// nothing was migrated.
    Snapshot(String),
    /// A migration step failed; the database stays at the step before.
    Migration {
        version: u32,
        name: &'static str,
        message: String,
        snapshot: Option<PathBuf>,
    },
    /// The database failed its integrity check after an unclean shutdown,
    /// or could not be read at all.
    Damaged(Damaged),
}

/// A vault that failed its integrity check.
#[derive(Debug)]
pub struct Damaged {
    pub path: PathBuf,
    /// What `PRAGMA quick_check` (or SQLite) reported.
    pub problems: Vec<String>,
    /// The latest snapshot, to restore the vault from.
    pub snapshot: Option<PathBuf>,
    /// The vault open read-only, when SQLite can still open it: what is
    /// readable can be read (and exported), every write is refused.
    pub read_only: Option<Box<SqliteStore>>,
}

fn restore_advice(path: &Path, snapshot: Option<&Path>) -> String {
    match snapshot {
        Some(s) => format!(
            "the latest snapshot is {}: close Helios, then replace {} with it",
            s.display(),
            path.display()
        ),
        None => "there is no snapshot to restore from".into(),
    }
}

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown: Vec<&str> = self.problems.iter().take(3).map(String::as_str).collect();
        write!(
            f,
            "the vault {} is damaged ({}{}); {}",
            self.path.display(),
            shown.join("; "),
            if self.problems.len() > 3 {
                format!("; {} more", self.problems.len() - 3)
            } else {
                String::new()
            },
            restore_advice(&self.path, self.snapshot.as_deref())
        )
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "{e}"),
            Self::TooNew { found, supported } => write!(
                f,
                "this vault has schema version {found}, written by a newer Helios; \
                 this one reads up to version {supported} and leaves it untouched"
            ),
            Self::Snapshot(e) => write!(
                f,
                "the vault was not upgraded: its snapshot failed first ({e})"
            ),
            Self::Migration {
                version,
                name,
                message,
                snapshot,
            } => {
                write!(
                    f,
                    "upgrading the vault to version {version} ({name}) failed: {message}"
                )?;
                if let Some(s) = snapshot {
                    write!(f, "; a copy from before the upgrade is in {}", s.display())?;
                }
                Ok(())
            }
            Self::Damaged(d) => d.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<OpenError> for String {
    fn from(e: OpenError) -> Self {
        e.to_string()
    }
}

/// What happened while a vault was opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenReport {
    /// The schema change, when there was one.
    pub migrated: Option<Migrated>,
    /// The vault had not been closed: it was checked, and passed.
    pub unclean_shutdown: bool,
}

/// The settings a connection runs with, as SQLite reports them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pragmas {
    pub journal_mode: String,
    /// 0 OFF, 1 NORMAL, 2 FULL, 3 EXTRA.
    pub synchronous: i64,
    pub busy_timeout_ms: i64,
    pub foreign_keys: bool,
}

pub struct SqliteStore {
    db: Connection,
    /// The database file; none in memory.
    path: Option<PathBuf>,
    options: Options,
    report: OpenReport,
    /// Why writes are refused, for a vault open read-only after a failed
    /// check.
    read_only: Option<String>,
    /// The clean-shutdown marker is already written.
    closed: bool,
}

/// The key of the clean-shutdown marker in `vault_state`.
const CLEAN_SHUTDOWN: &str = "clean_shutdown";

fn closed_cleanly(db: &Connection) -> bool {
    db.query_row(
        "SELECT 1 FROM vault_state WHERE key = ?1",
        [CLEAN_SHUTDOWN],
        |_| Ok(()),
    )
    .is_ok()
}

/// SQLite errors that mean the file itself is broken.
fn corrupt(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
    )
}

fn damaged(path: &Path, problems: Vec<String>) -> OpenError {
    OpenError::Damaged(Damaged {
        path: path.to_path_buf(),
        problems,
        snapshot: None,
        read_only: None,
    })
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore")
            .field("path", &self.path)
            .field("report", &self.report)
            .finish_non_exhaustive()
    }
}

impl SqliteStore {
    fn versions_where(&self, condition: &str, key: &str) -> Result<Vec<Version>, String> {
        type Raw = (
            String,
            String,
            String,
            String,
            String,
            i64,
            Option<String>,
            Option<String>,
        );
        let mut statement = self
            .db
            .prepare(&format!(
                "SELECT id, image, parents, edit, origin, at, label, meta FROM versions WHERE {condition}"
            ))
            .map_err(err)?;
        let rows: Vec<Raw> = statement
            .query_map(params![key], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        rows.into_iter()
            .map(|(id, image, parents, edit, origin, at, label, meta)| {
                let parents: Vec<String> =
                    serde_json::from_str(&parents).map_err(|e| format!("version {id}: {e}"))?;
                Ok(Version {
                    id: VersionId::from_hex(&id)?,
                    image: ImageId::from_hex(&image)?,
                    parents: parents
                        .iter()
                        .map(|p| VersionId::from_hex(p))
                        .collect::<Result<_, _>>()?,
                    edit: serde_json::from_str(&edit).map_err(|e| format!("version {id}: {e}"))?,
                    origin,
                    at: at as u64,
                    label,
                    meta: meta
                        .map(|m| serde_json::from_str(&m))
                        .transpose()
                        .map_err(|e| format!("version {id}: {e}"))?,
                })
            })
            .collect()
    }
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

impl SqliteStore {
    /// Opens (or creates) a vault database file with the default options.
    pub fn open(path: &Path) -> Result<Self, String> {
        Ok(Self::open_with(path, &Options::default())?)
    }

    /// Opens (or creates) a vault database file, bringing its schema to
    /// [`SCHEMA_VERSION`].
    ///
    /// A vault that was not closed is checked first; one that fails the
    /// check is returned read-only inside [`OpenError::Damaged`].
    pub fn open_with(path: &Path, options: &Options) -> Result<Self, OpenError> {
        let db = Connection::open(path).map_err(|e| OpenError::Sqlite(err(e)))?;
        match Self::init(db, Some(path), options) {
            // The read-write connection is closed by now.
            Err(OpenError::Damaged(d)) => Err(OpenError::Damaged(Self::read_only(
                path, options, d.problems,
            ))),
            other => other,
        }
    }

    fn read_only(path: &Path, options: &Options, problems: Vec<String>) -> Damaged {
        let snapshot = snapshot::list(path).pop();
        let refusal = format!(
            "the vault {} failed its integrity check and is open read-only; {}",
            path.display(),
            restore_advice(path, snapshot.as_deref())
        );
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let read_only = Connection::open_with_flags(path, flags).ok().map(|db| {
            let _ = db.busy_timeout(options.busy_timeout);
            let _ = register_functions(&db);
            Box::new(Self {
                db,
                path: Some(path.to_path_buf()),
                options: options.clone(),
                report: OpenReport::default(),
                read_only: Some(refusal),
                closed: false,
            })
        });
        Damaged {
            path: path.to_path_buf(),
            problems,
            snapshot,
            read_only,
        }
    }

    pub fn in_memory() -> Result<Self, String> {
        let db = Connection::open_in_memory().map_err(err)?;
        Ok(Self::init(db, None, &Options::default())?)
    }

    fn init(mut db: Connection, path: Option<&Path>, options: &Options) -> Result<Self, OpenError> {
        let sqlite = |e: rusqlite::Error| match path {
            Some(path) if corrupt(&e) => damaged(path, vec![err(e)]),
            _ => OpenError::Sqlite(err(e)),
        };
        db.busy_timeout(options.busy_timeout).map_err(sqlite)?;
        register_functions(&db).map_err(sqlite)?;
        db.pragma_update(None, "foreign_keys", "ON")
            .map_err(sqlite)?;
        // WAL is kept in the file; an in-memory database answers "memory".
        let _mode: String = db
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(sqlite)?;
        db.pragma_update(None, "synchronous", "NORMAL")
            .map_err(sqlite)?;
        let mut unclean_shutdown = false;
        if let Some(path) = path {
            let fresh = !migrate::has_tables(&db).map_err(sqlite)?;
            if !fresh && !closed_cleanly(&db) {
                unclean_shutdown = true;
                let problems = snapshot::quick_check(&db).unwrap_or_else(|e| vec![e]);
                if !problems.is_empty() {
                    return Err(damaged(path, problems));
                }
            }
        }
        let migrated =
            migrate::migrate(&mut db, path, options, migrate::MIGRATIONS, migrate::VIEWS)?;
        if path.is_some() {
            db.execute("DELETE FROM vault_state WHERE key = ?1", [CLEAN_SHUTDOWN])
                .map_err(sqlite)?;
        }
        Ok(Self {
            db,
            path: path.map(Path::to_path_buf),
            options: options.clone(),
            report: OpenReport {
                migrated,
                unclean_shutdown,
            },
            read_only: None,
            closed: false,
        })
    }

    /// Closes the vault, leaving the clean-shutdown marker; dropping it
    /// does the same, without the error.
    pub fn close(mut self) -> Result<(), String> {
        self.mark_clean()
    }

    fn mark_clean(&mut self) -> Result<(), String> {
        if self.path.is_none() || self.read_only.is_some() || self.closed {
            return Ok(());
        }
        self.closed = true;
        if !self.db.is_autocommit() {
            // A transaction left open is not kept.
            self.db.execute_batch("ROLLBACK").map_err(err)?;
        }
        self.db
            .execute(
                "INSERT INTO vault_state (key, value) VALUES (?1, '1') ON CONFLICT (key) DO NOTHING",
                [CLEAN_SHUTDOWN],
            )
            .map(|_| ())
            .map_err(err)
    }

    fn writable(&self) -> Result<(), String> {
        self.read_only
            .as_ref()
            .map_or(Ok(()), |why| Err(why.clone()))
    }

    /// What happened while the vault was opened.
    pub fn report(&self) -> &OpenReport {
        &self.report
    }

    /// Takes a verified snapshot of the database now (none in memory). Call
    /// it on a schedule: a snapshot is cheap next to losing a catalog.
    pub fn snapshot(&self, reason: &str) -> Result<Option<PathBuf>, String> {
        self.path
            .as_deref()
            .map(|path| snapshot::take(&self.db, path, reason, &self.options))
            .transpose()
    }

    pub fn pragmas(&self) -> Result<Pragmas, String> {
        let get = |name: &str| -> Result<rusqlite::types::Value, String> {
            self.db
                .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
                .map_err(err)
        };
        let int = |name: &str| match get(name)? {
            rusqlite::types::Value::Integer(i) => Ok(i),
            other => Err(format!("PRAGMA {name}: {other:?}")),
        };
        let journal_mode = match get("journal_mode")? {
            rusqlite::types::Value::Text(t) => t,
            other => return Err(format!("PRAGMA journal_mode: {other:?}")),
        };
        Ok(Pragmas {
            journal_mode,
            synchronous: int("synchronous")?,
            busy_timeout_ms: int("busy_timeout")?,
            foreign_keys: int("foreign_keys")? == 1,
        })
    }

    /// Runs `f` in one write transaction: the caller's when one is open,
    /// otherwise its own, taken at once (`BEGIN IMMEDIATE`) so that what
    /// it reads cannot change before it writes.
    fn write<T>(&mut self, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
        self.writable()?;
        if !self.db.is_autocommit() {
            return f(&self.db);
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        // Dropping `tx` on an error rolls it back.
        let value = f(&tx)?;
        tx.commit().map_err(err)?;
        Ok(value)
    }

    /// The photo-file rows `condition` selects, its parameters `keys`.
    fn photo_files_where(
        &self,
        condition: &str,
        keys: &[String],
    ) -> Result<Vec<PhotoFile>, String> {
        let mut statement = self
            .db
            .prepare_cached(&format!(
                "SELECT image, photo, role, rank, added_at, added_by FROM photo_files WHERE {condition}"
            ))
            .map_err(err)?;
        let rows: Vec<(String, String, String, i64, i64, String)> = statement
            .query_map(rusqlite::params_from_iter(keys), |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        rows.into_iter()
            .map(|(image, photo, role, rank, added_at, added_by)| {
                Ok(PhotoFile {
                    image: ImageId::from_hex(&image)?,
                    photo: ImageId::from_hex(&photo)?,
                    role: FileRole::parse(&role)?,
                    rank: u32::try_from(rank).map_err(|e| format!("file {image}: {e}"))?,
                    added_at: added_at as u64,
                    added_by,
                })
            })
            .collect()
    }

    fn row_image(id: String, size: i64, partial: String) -> Result<Image, String> {
        Ok(Image {
            id: ImageId::from_hex(&id)?,
            size: size as u64,
            partial: parse_hash(&partial)?,
        })
    }
}

/// The columns a [`Sighting`] is read from, in [`sighting`]'s order.
const SIGHTING_COLUMNS: &str = "volume, rel_path, path, size, modified, partial, image, taken, \
     camera, lens, first_seen, last_seen, last_verified, presence, seen_by";

type SightingRow = (
    (Option<String>, Option<String>, String, i64, i64),
    (Option<String>, Option<String>, Option<i64>, Option<String>),
    (Option<String>, i64, i64, Option<i64>, String, String),
);

fn sighting(r: &rusqlite::Row) -> rusqlite::Result<SightingRow> {
    Ok((
        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
        (r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?),
        (
            r.get(9)?,
            r.get(10)?,
            r.get(11)?,
            r.get(12)?,
            r.get(13)?,
            r.get(14)?,
        ),
    ))
}

fn to_sighting(
    (
        (volume, rel_path, path, size, modified),
        (partial, image, taken, camera),
        (lens, first_seen, last_seen, last_verified, presence, seen_by),
    ): SightingRow,
) -> Result<Sighting, String> {
    Ok(Sighting {
        volume: volume.map(VolumeId),
        rel_path: rel_path.map(PathBuf::from),
        path: PathBuf::from(path),
        size: size as u64,
        modified: modified as u64,
        partial: partial.map(|p| parse_hash(&p)).transpose()?,
        image: image.map(|i| ImageId::from_hex(&i)).transpose()?,
        taken,
        camera,
        lens,
        first_seen: first_seen as u64,
        last_seen: last_seen as u64,
        last_verified: last_verified.map(|v| v as u64),
        presence: Presence::parse(&presence),
        seen_by,
    })
}

impl SqliteStore {
    /// The sightings a condition selects (its arguments in `args`), by
    /// path.
    fn sightings_where(
        &self,
        condition: &str,
        args: impl rusqlite::Params,
    ) -> Result<Vec<Sighting>, String> {
        let sql = format!(
            "SELECT {SIGHTING_COLUMNS} FROM sightings s WHERE {condition} ORDER BY s.path, s.id"
        );
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let rows = statement
            .query_map(args, sighting)
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        rows.into_iter().map(to_sighting).collect()
    }

    fn locations_where(
        &self,
        condition: &str,
        args: impl rusqlite::Params,
    ) -> Result<Vec<(ImageId, Location)>, String> {
        Ok(self
            .sightings_where(&format!("s.image IS NOT NULL AND ({condition})"), args)?
            .iter()
            .filter_map(Sighting::location)
            .collect())
    }
}

/// A sighting not in the Library: no image yet, or an image out of it.
const OUTSIDE: &str =
    "(image IS NULL OR image NOT IN (SELECT id FROM images WHERE in_library = 1))";

/// The condition (on `s`, with `?1` the volume and `?2` the folder) for
/// sightings in a folder and below: on a volume its path there, else the
/// absolute path. The empty folder is the whole volume. On Windows a
/// path's parts are split by `\` or `/` (a connector may name its items
/// with `/`), as `Path::starts_with` and the memory store see them.
fn under(volume: Option<&VolumeId>, rel_dir: &Path) -> (String, String) {
    let seps: &[char] = if cfg!(windows) { &['\\', '/'] } else { &['/'] };
    let dir = rel_dir.to_string_lossy();
    let dir = dir.trim_end_matches(seps);
    let (place, column) = if volume.is_some() {
        ("s.volume = ?1", "s.rel_path")
    } else {
        ("?1 IS NULL AND s.volume IS NULL", "s.path")
    };
    let after: Vec<String> = seps.iter().map(|sep| format!("?2 || '{sep}'")).collect();
    let condition = format!(
        "{place} AND (?2 = '' OR {column} = ?2 OR substr({column}, 1, length(?2) + 1) IN ({}))",
        after.join(", ")
    );
    (condition, dir.to_string())
}

/// Writes a sighting as a new row.
fn insert_sighting(db: &Connection, s: &Sighting) -> Result<(), String> {
    db.execute(
        &format!(
            "INSERT INTO sightings ({SIGHTING_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"
        ),
        params![
            s.volume.as_ref().map(VolumeId::as_str),
            s.rel_path.as_ref().map(|p| p.to_string_lossy()),
            s.path.to_string_lossy(),
            s.size as i64,
            s.modified as i64,
            s.partial.as_ref().map(ToString::to_string),
            s.image.as_ref().map(ImageId::hex),
            s.taken,
            s.camera,
            s.lens,
            s.first_seen as i64,
            s.last_seen as i64,
            s.last_verified.map(|v| v as i64),
            s.presence.as_str(),
            s.seen_by
        ],
    )
    .map(|_| ())
    .map_err(err)
}

fn image_known(db: &Connection, id: &ImageId) -> Result<Option<String>, String> {
    db.query_row(
        "SELECT partial FROM images WHERE id = ?1",
        params![id.hex()],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}

/// The file name a photo sorts by (on `i`): its first present copy's, by
/// path, else its first copy's; the path's last part, cut at the
/// platform's separator (SQLite has no such function: what is left once
/// every character but the separator is trimmed from its end is its
/// folder).
fn sort_name() -> String {
    let sep = std::path::MAIN_SEPARATOR;
    format!(
        "(SELECT substr(s.path, length(rtrim(s.path, replace(s.path, '{sep}', ''))) + 1)
          FROM sightings s WHERE s.image = i.id
          ORDER BY s.presence <> 'present', s.path LIMIT 1)"
    )
}

/// The `ORDER BY` of a query's order (on `i`, `r` the rating and `c` the
/// capture time): its key in its direction, the photos without one last,
/// then the ties broken ascending, the same way every time (by file name
/// for the capture time, then by id).
fn order_by(order: Order) -> String {
    let key = match order.by {
        Sort::Id => "i.id".to_string(),
        Sort::Captured => "c.number".to_string(),
        Sort::Imported => "i.library_at".to_string(),
        Sort::Name => sort_name(),
        Sort::Rating => "COALESCE(r.number, 0)".to_string(),
        Sort::Edited => "(SELECT MAX(v.at) FROM versions v WHERE v.image = i.id)".to_string(),
        Sort::Size => "i.size".to_string(),
        Sort::Focus => cull_number("i", cull::FOCUS),
    };
    if order.by == Sort::Id && !order.descending {
        return key;
    }
    let direction = if order.descending { "DESC" } else { "ASC" };
    let tie = if order.by == Sort::Captured {
        format!("{} ASC NULLS LAST, ", sort_name())
    } else {
        String::new()
    };
    format!("{key} {direction} NULLS LAST, {tie}i.id")
}

/// The SQL function folding a text for the case-blind match of words
/// ([`helios_vault::fields::fold_case`], registered on every connection).
const FOLD: &str = "helios_fold";

/// Registers [`FOLD`] on a connection.
fn register_functions(db: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    db.create_scalar_function(
        FOLD,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .map(|t| helios_vault::fields::fold_case(&t)))
        },
    )
}

type Sql = rusqlite::types::Value;

/// What the Library calls a photo (on `i`): its first present copy's file
/// name, by path, else the start of its id.
fn shown_name() -> String {
    let sep = std::path::MAIN_SEPARATOR;
    format!(
        "COALESCE((SELECT substr(s.path, length(rtrim(s.path, replace(s.path, '{sep}', ''))) + 1)
          FROM sightings s WHERE s.image = i.id AND s.presence = 'present'
          ORDER BY s.path LIMIT 1), substr(i.id, 1, 12))"
    )
}

/// A photo's presence (on `i`): the best of its copies', missing without
/// any.
const PRESENCE: &str =
    "(SELECT CASE MIN(CASE s.presence WHEN 'present' THEN 0 WHEN 'offline' THEN 1 ELSE 2 END)
     WHEN 0 THEN 'present' WHEN 1 THEN 'offline' ELSE 'missing' END
     FROM sightings s WHERE s.image = i.id)";

/// The common table expressions measuring each photo's backups against
/// `rule`, the last one named `name` (`image`, `have`, `off_site`,
/// `unverified`); their arguments are pushed to `args`.
fn backup_cte(name: &str, rule: &Backups, args: &mut Vec<Sql>) -> String {
    let volumes = if rule.volumes.is_empty() {
        "SELECT NULL, NULL, 0 WHERE 0".to_string()
    } else {
        vec!["SELECT ?, ?, ?"; rule.volumes.len()].join(" UNION ALL ")
    };
    for v in &rule.volumes {
        args.push(Sql::Text(v.id.as_str().to_string()));
        args.push(Sql::Text(v.drive.clone()));
        args.push(Sql::Integer(i64::from(v.off_site)));
    }
    format!(
        "{name}_v(volume, drive, off_site) AS ({volumes}),
         {name}_c AS (
           SELECT s.image AS image, v.drive AS drive, v.off_site AS off_site,
                  EXISTS (SELECT 1 FROM documents d, json_each(d.value) j
                          WHERE d.ns = '{VERIFIED}' AND d.key = s.image
                            AND j.key = s.volume || char(9) || s.rel_path) AS ok
           FROM sightings s JOIN {name}_v v ON v.volume = s.volume
           WHERE s.image IS NOT NULL AND s.rel_path IS NOT NULL AND s.presence <> 'missing'),
         {name} AS (
           SELECT c.image AS image,
                  COUNT(DISTINCT CASE WHEN c.ok THEN c.drive END) AS have,
                  MAX(CASE WHEN c.ok THEN c.off_site ELSE 0 END) AS off_site,
                  COUNT(DISTINCT CASE WHEN NOT c.ok AND c.drive NOT IN
                      (SELECT o.drive FROM {name}_c o WHERE o.image = c.image AND o.ok)
                    THEN c.drive END) AS unverified
           FROM {name}_c c GROUP BY c.image)"
    )
}

/// A photo's backup state (on the table `name` [`backup_cte`] made,
/// joined), as [`BackupState::of`] decides it.
fn backup_state(name: &str, rule: &Backups) -> String {
    let copies = rule.copies;
    let required = i32::from(!rule.off_site_required);
    format!(
        "CASE WHEN COALESCE({name}.have, 0) = 0 AND COALESCE({name}.unverified, 0) = 0 THEN 'none'
              WHEN COALESCE({name}.have, 0) >= {copies}
                   AND (COALESCE({name}.off_site, 0) = 1 OR {required}) THEN 'met'
              WHEN COALESCE({name}.unverified, 0) > 0 THEN 'unverified'
              ELSE 'short' END"
    )
}

/// `?` marks for `n` values.
fn marks(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// The photos a query selects, as SQL: the common table expressions
/// (without `WITH`, empty when none), then `FROM … WHERE …` on `i`, and
/// the arguments of both in that order. With `facet`, the table `fk`
/// measures each photo's backups against it, joined.
fn matched_sql(
    query: &Query,
    facet: Option<&Backups>,
) -> Result<(String, String, Vec<Sql>), String> {
    query.check()?;
    let mut args: Vec<Sql> = Vec::new();
    let mut ctes = Vec::new();
    if let Some(b) = &query.backup {
        ctes.push(backup_cte("bk", &b.rule, &mut args));
    }
    if let Some(rule) = facet {
        ctes.push(backup_cte("fk", rule, &mut args));
    }
    // The strategy the rules' `backup` conditions are measured against.
    let rules_backup = query.rules.as_ref().is_some_and(tests_backup);
    let rules_rule = query.backup_rule.clone().unwrap_or_default();
    if rules_backup {
        ctes.push(backup_cte("rb", &rules_rule, &mut args));
    }
    // The capture time, joined only to sort by it.
    let captured = if query.order.by == Sort::Captured {
        format!("LEFT JOIN fields c ON c.image = i.id AND c.name = '{CAPTURED}'")
    } else {
        String::new()
    };
    let mut sql = format!(
        "FROM images i
         LEFT JOIN fields r ON r.image = i.id AND r.name = '{RATING}'
         LEFT JOIN fields l ON l.image = i.id AND l.name = '{LABELS}'
         LEFT JOIN fields p ON p.image = i.id AND p.name = '{PICKED}'
         LEFT JOIN fields x ON x.image = i.id AND x.name = '{REJECTED}'
         LEFT JOIN fields t ON t.image = i.id AND t.name = '{TAGS}'
         {captured}"
    );
    if query.backup.is_some() {
        sql.push_str(" LEFT JOIN bk ON bk.image = i.id");
    }
    if facet.is_some() {
        sql.push_str(" LEFT JOIN fk ON fk.image = i.id");
    }
    if rules_backup {
        sql.push_str(" LEFT JOIN rb ON rb.image = i.id");
    }
    sql.push_str(" WHERE i.in_library = 1");
    if let Some(min) = query.min_rating {
        sql.push_str(" AND COALESCE(r.number, 0) >= ?");
        args.push(Sql::Integer(min));
    }
    if let Some(label) = &query.label {
        sql.push_str(" AND EXISTS (SELECT 1 FROM json_each(l.value) WHERE json_each.value = ?)");
        args.push(Sql::Text(label.clone()));
    }
    if !query.labels.is_empty() {
        sql.push_str(" AND EXISTS (SELECT 1 FROM json_each(l.value) WHERE json_each.value IN (");
        sql.push_str(&marks(query.labels.len()));
        sql.push_str("))");
        args.extend(query.labels.iter().cloned().map(Sql::Text));
    }
    for tag in &query.tags {
        sql.push_str(" AND EXISTS (SELECT 1 FROM json_each(t.value) WHERE json_each.value = ?)");
        args.push(Sql::Text(tag.clone()));
    }
    // A keyword branch: the path, or one below it, found as the range
    // of texts from `path|` up to `path}` (`}` follows `|`).
    for branch in &query.keywords {
        sql.push_str(
            " AND EXISTS (SELECT 1 FROM json_each(t.value) WHERE json_each.value = ? \
             OR (json_each.value >= ? AND json_each.value < ?))",
        );
        args.push(Sql::Text(branch.clone()));
        args.push(Sql::Text(format!("{branch}|")));
        args.push(Sql::Text(format!("{branch}}}")));
    }
    // A capture range: the `(name, number)` index finds the images
    // taken in it, in the same statement.
    if query.captured_from.is_some() || query.captured_before.is_some() {
        sql.push_str(" AND i.id IN (SELECT image FROM fields WHERE name = '");
        sql.push_str(CAPTURED);
        sql.push('\'');
        if let Some(from) = query.captured_from {
            sql.push_str(" AND number >= ?");
            args.push(Sql::Integer(from));
        }
        if let Some(before) = query.captured_before {
            sql.push_str(" AND number < ?");
            args.push(Sql::Integer(before));
        }
        sql.push(')');
    }
    if !query.flags.is_empty() {
        let picked = "COALESCE(p.value, '') = 'true'";
        let rejected = "COALESCE(x.value, '') = 'true'";
        let ways: Vec<String> = query
            .flags
            .iter()
            .map(|f| match f.as_str() {
                "pick" => format!("({picked} AND NOT {rejected})"),
                "reject" => rejected.to_string(),
                _ => format!("(NOT {picked} AND NOT {rejected})"),
            })
            .collect();
        sql.push_str(" AND (");
        sql.push_str(&ways.join(" OR "));
        sql.push(')');
    }
    // Words: in the name the Library shows or in a tag, whatever their
    // case (folded by the same Rust function as the memory store's).
    let name = shown_name();
    for word in &query.words {
        let word = helios_vault::fields::fold_case(word);
        let _ = write!(
            sql,
            " AND (instr({FOLD}({name}), ?) > 0
                   OR EXISTS (SELECT 1 FROM json_each(t.value) WHERE instr({FOLD}(json_each.value), ?) > 0))"
        );
        args.push(Sql::Text(word.clone()));
        args.push(Sql::Text(word));
    }
    // Camera, lens, file type: the `(name, value)` index over text fields
    // finds the images with one of the values.
    for (field, values) in [
        (CAMERA_MODEL, &query.cameras),
        (LENS, &query.lenses),
        (FILE_TYPE, &query.file_types),
    ] {
        if values.is_empty() {
            continue;
        }
        let _ = write!(
            sql,
            " AND i.id IN (SELECT image FROM fields WHERE name = '{field}' AND number IS NULL AND value IN ({}))",
            marks(values.len())
        );
        args.extend(
            values
                .iter()
                .map(|v| Sql::Text(Value::from(v.as_str()).to_string())),
        );
    }
    // A folder: the range of paths below it, on the path index.
    if let Some(folder) = &query.folder {
        let prefix = helios_vault::folder_prefix(folder);
        let mut end = prefix.clone();
        let last = end
            .pop()
            .map_or('\0', |c| char::from_u32(c as u32 + 1).unwrap_or(c));
        end.push(last);
        sql.push_str(" AND i.id IN (SELECT image FROM sightings WHERE path >= ? AND path < ? AND image IS NOT NULL)");
        args.push(Sql::Text(prefix));
        args.push(Sql::Text(end));
    }
    // An album: the ids its document holds.
    if let Some(album) = &query.album {
        let _ = write!(
            sql,
            " AND i.id IN (SELECT j.value FROM documents d, json_each(d.value, '$.images') j
                           WHERE d.ns = '{}' AND d.key = ?)",
            helios_vault::collections::COLLECTIONS
        );
        args.push(Sql::Text(album.clone()));
    }
    // A smart album's rule tree: one boolean expression in the same
    // statement.
    if let Some(rule) = &query.rules {
        sql.push_str(" AND ");
        sql.push_str(&rule_sql(rule, &rules_rule, &mut args));
    }
    if !query.presence.is_empty() {
        let _ = write!(sql, " AND {PRESENCE} IN ({})", marks(query.presence.len()));
        args.extend(query.presence.iter().map(|p| Sql::Text(p.as_str().into())));
    }
    // Culling states: any of them, from the culling fields.
    if !query.cull.is_empty() {
        let ways: Vec<String> = query
            .cull
            .iter()
            .map(|state| cull_state_sql("i", state))
            .collect();
        let _ = write!(sql, " AND ({})", ways.join(" OR "));
    }
    if let Some(b) = &query.backup {
        if b.states.is_empty() {
            sql.push_str(" AND 0");
        } else {
            let _ = write!(
                sql,
                " AND ({}) IN ({})",
                backup_state("bk", &b.rule),
                marks(b.states.len())
            );
            args.extend(b.states.iter().map(|s| Sql::Text(s.name().into())));
        }
    }
    Ok((ctes.join(",\n"), sql, args))
}

/// A culling field's number on an image (`alias.id`), NULL when not
/// measured.
fn cull_number(alias: &str, field: &str) -> String {
    format!("(SELECT f.number FROM fields f WHERE f.image = {alias}.id AND f.name = '{field}')")
}

/// Whether an image (`alias.id`) is in a culling state
/// ([`cull::states_of`]), as one SQL expression; the thresholds are
/// constants, written in the text.
fn cull_state_sql(alias: &str, state: &str) -> String {
    let focus = cull_number(alias, cull::FOCUS);
    match state {
        cull::SHARP => format!("({focus} >= {:?})", cull::SOFT_FOCUS),
        cull::SOFT => format!("({focus} < {:?})", cull::SOFT_FOCUS),
        cull::CLIPPED => format!(
            "(COALESCE({} > {:?}, 0) OR COALESCE({} > {:?}, 0))",
            cull_number(alias, cull::CLIP_WHITE),
            cull::CLIPPED_WHITE,
            cull_number(alias, cull::CLIP_BLACK),
            cull::CLIPPED_BLACK
        ),
        _ => format!("({focus} IS NULL)"),
    }
}

/// A rule tree as one SQL expression on `i`, never NULL (each condition
/// answers 0 or 1, so `none` negates what the memory store negates); its
/// arguments pushed to `args` in the order of the text.
fn rule_sql(rule: &Rule, backups: &Backups, args: &mut Vec<Sql>) -> String {
    match rule {
        Rule::Group { mode, rules } => {
            if rules.is_empty() {
                return if *mode == Match::Any { "0" } else { "1" }.into();
            }
            let parts: Vec<String> = rules.iter().map(|r| rule_sql(r, backups, args)).collect();
            match mode {
                Match::All => format!("({})", parts.join(" AND ")),
                Match::Any => format!("({})", parts.join(" OR ")),
                Match::None => format!("NOT ({})", parts.join(" OR ")),
            }
        }
        Rule::Condition(c) => condition_sql(c, backups, args),
    }
}

/// Whether a rule tree holds a `backup` condition (its query then
/// measures each photo's backups, the table `rb`).
fn tests_backup(rule: &Rule) -> bool {
    match rule {
        Rule::Condition(c) => c.field.kind == RuleKind::Backup,
        Rule::Group { rules, .. } => rules.iter().any(tests_backup),
    }
}

fn condition_sql(c: &Condition, backups: &Backups, args: &mut Vec<Sql>) -> String {
    let field = c.field.field;
    let positive = match c.field.kind {
        RuleKind::Number | RuleKind::Date => {
            let test = if c.op == "between" {
                let (low, high) = c.bounds();
                args.push(Sql::Real(low));
                args.push(Sql::Real(high));
                "BETWEEN ? AND ?".to_string()
            } else {
                args.push(Sql::Real(c.number()));
                let op = if c.op == "=" { "==" } else { c.op };
                format!("{op} ?")
            };
            // An unrated photo counts as 0; any other field missing never
            // matches.
            return if field == RATING {
                format!(
                    "(COALESCE((SELECT f.number FROM fields f WHERE f.image = i.id AND f.name = '{field}'), 0) {test})"
                )
            } else {
                format!(
                    "EXISTS (SELECT 1 FROM fields f WHERE f.image = i.id AND f.name = '{field}' AND f.number {test})"
                )
            };
        }
        RuleKind::Set => {
            args.push(Sql::Text(c.text().to_string()));
            format!(
                "EXISTS (SELECT 1 FROM fields f, json_each(f.value) j
                         WHERE f.image = i.id AND f.name = '{field}' AND j.value = ?)"
            )
        }
        RuleKind::Text if c.op == "contains" => {
            args.push(Sql::Text(helios_vault::fields::fold_case(c.text())));
            return format!(
                "EXISTS (SELECT 1 FROM fields f WHERE f.image = i.id AND f.name = '{field}'
                         AND f.number IS NULL AND instr({FOLD}(json_extract(f.value, '$')), ?) > 0)"
            );
        }
        RuleKind::Text => {
            args.push(Sql::Text(Value::from(c.text()).to_string()));
            format!(
                "EXISTS (SELECT 1 FROM fields f WHERE f.image = i.id AND f.name = '{field}'
                         AND f.number IS NULL AND f.value = ?)"
            )
        }
        RuleKind::Flag => {
            let yes = |name: &str| {
                format!(
                    "EXISTS (SELECT 1 FROM fields f WHERE f.image = i.id AND f.name = '{name}' AND f.value = 'true')"
                )
            };
            let (picked, rejected) = (yes(PICKED), yes(REJECTED));
            match c.text() {
                "pick" => format!("({picked} AND NOT {rejected})"),
                "reject" => rejected,
                _ => format!("(NOT {picked} AND NOT {rejected})"),
            }
        }
        RuleKind::Folder => {
            let prefix = helios_vault::folder_prefix(c.text());
            let mut end = prefix.clone();
            let last = end
                .pop()
                .map_or('\0', |ch| char::from_u32(ch as u32 + 1).unwrap_or(ch));
            end.push(last);
            args.push(Sql::Text(prefix));
            args.push(Sql::Text(end));
            "EXISTS (SELECT 1 FROM sightings s WHERE s.image = i.id AND s.path >= ? AND s.path < ?)"
                .to_string()
        }
        RuleKind::Import => {
            args.push(Sql::Text(c.text().to_string()));
            format!(
                "EXISTS (SELECT 1 FROM documents d, json_each(d.value, '$.images') j
                         WHERE d.ns = '{}' AND d.key = ? AND j.value = i.id)",
                helios_vault::rules::IMPORT_HISTORY
            )
        }
        RuleKind::Imported => {
            // Any session holding the photo, at its time.
            let test = if c.op == "between" {
                let (low, high) = c.bounds();
                args.push(Sql::Real(low));
                args.push(Sql::Real(high));
                "BETWEEN ? AND ?".to_string()
            } else {
                args.push(Sql::Real(c.number()));
                let op = if c.op == "=" { "==" } else { c.op };
                format!("{op} ?")
            };
            return format!(
                "EXISTS (SELECT 1 FROM documents d, json_each(d.value, '$.images') j
                         WHERE d.ns = '{}' AND j.value = i.id
                         AND json_extract(d.value, '$.when') {test})",
                helios_vault::rules::IMPORT_HISTORY
            );
        }
        RuleKind::Album => {
            args.push(Sql::Text(c.text().to_string()));
            format!(
                "EXISTS (SELECT 1 FROM documents d, json_each(d.value, '$.images') j
                         WHERE d.ns = '{}' AND d.key = ? AND j.value = i.id)",
                helios_vault::collections::COLLECTIONS
            )
        }
        RuleKind::VFolder => {
            // The folder at the path, one name after the other from the
            // root, then (`in`) every folder below it.
            let mut at = format!("{}", helios_vault::vfolders::ROOT);
            for name in helios_vault::vfolders::path_names(c.text()) {
                args.push(Sql::Text(helios_vault::fields::fold_case(&name)));
                at = format!(
                    "(SELECT v.id FROM vfolders v WHERE v.parent = {at} AND {FOLD}(v.name) = ?)"
                );
            }
            let below = if matches!(c.op, "in" | "not_in") {
                " UNION SELECT v.id FROM vfolders v JOIN under u ON v.parent = u.id"
            } else {
                ""
            };
            format!(
                "EXISTS (WITH RECURSIVE under(id) AS (SELECT {at}{below})
                         SELECT 1 FROM vfolder_photos l JOIN under u ON l.folder = u.id
                         WHERE l.photo = i.id)"
            )
        }
        RuleKind::Presence => {
            args.push(Sql::Text(c.text().to_string()));
            format!("({PRESENCE} = ?)")
        }
        RuleKind::Backup => {
            let states = helios_vault::rules::backup_states(c.text());
            let marks = marks(states.len());
            args.extend(states.iter().map(|s| Sql::Text(s.name().into())));
            format!("(({}) IN ({marks}))", backup_state("rb", backups))
        }
        RuleKind::Cull => format!("COALESCE({}, 0)", cull_state_sql("i", c.text())),
        RuleKind::Gps => format!(
            "({} IS {}NULL)",
            cull_number("i", c.field.field),
            if c.text() == "yes" { "NOT " } else { "" }
        ),
        RuleKind::Words => {
            let word = helios_vault::fields::fold_case(c.text());
            args.push(Sql::Text(word.clone()));
            args.push(Sql::Text(word));
            format!(
                "(instr({FOLD}({}), ?) > 0
                  OR EXISTS (SELECT 1 FROM fields f, json_each(f.value) j
                             WHERE f.image = i.id AND f.name = '{TAGS}' AND instr({FOLD}(j.value), ?) > 0))",
                shown_name()
            )
        }
        RuleKind::Keyword => {
            let branch = c.text();
            args.push(Sql::Text(branch.to_string()));
            args.push(Sql::Text(format!("{branch}|")));
            args.push(Sql::Text(format!("{branch}}}")));
            format!(
                "EXISTS (SELECT 1 FROM fields f, json_each(f.value) j
                         WHERE f.image = i.id AND f.name = '{TAGS}'
                         AND (j.value = ? OR (j.value >= ? AND j.value < ?)))"
            )
        }
    };
    // `lacks`, `is_not`, `not_in`: the photo without the value too.
    if matches!(c.op, "has" | "is" | "in" | "contains") {
        positive
    } else {
        format!("NOT {positive}")
    }
}

/// The statement a query selects with, and its arguments.
fn select_sql(query: &Query) -> Result<(String, Vec<Sql>), String> {
    let (ctes, from, args) = matched_sql(query, None)?;
    let with = if ctes.is_empty() {
        String::new()
    } else {
        format!("WITH {ctes} ")
    };
    let order = order_by(query.order);
    Ok((format!("{with}SELECT i.id {from} ORDER BY {order}"), args))
}

/// The one statement counting a query's facets: rows of (facet, value,
/// count).
fn facets_sql(query: &Query, backups: Option<&Backups>) -> Result<(String, Vec<Sql>), String> {
    let (ctes, from, args) = matched_sql(query, backups)?;
    let backup = backups.map_or_else(|| "NULL".to_string(), |rule| backup_state("fk", rule));
    let matched = format!(
        "m AS (SELECT i.id AS id, CAST(COALESCE(r.number, 0) AS INTEGER) AS rating,
                      l.value AS labels,
                      CASE WHEN COALESCE(x.value, '') = 'true' THEN 'reject'
                           WHEN COALESCE(p.value, '') = 'true' THEN 'pick' ELSE 'none' END AS flag,
                      {PRESENCE} AS presence, {backup} AS backup,
                      {focus} AS focus, ({clipped}) AS clipped
               {from})",
        focus = cull_number("i", cull::FOCUS),
        clipped = cull_state_sql("i", cull::CLIPPED),
    );
    let ctes = if ctes.is_empty() {
        matched
    } else {
        format!("{ctes},\n{matched}")
    };
    let text = |facet: &str, field: &str| {
        format!(
            "SELECT '{facet}', json_extract(f.value, '$'), COUNT(*) FROM m
             JOIN fields f ON f.image = m.id AND f.name = '{field}' AND f.number IS NULL GROUP BY 2"
        )
    };
    let parts = [
        "SELECT 'rating', rating, COUNT(*) FROM m GROUP BY 2".to_string(),
        "SELECT 'label', j.value, COUNT(*) FROM m, json_each(m.labels) j GROUP BY 2".to_string(),
        "SELECT 'flag', flag, COUNT(*) FROM m GROUP BY 2".to_string(),
        text("camera", CAMERA_MODEL),
        text("lens", LENS),
        text("file_type", FILE_TYPE),
        "SELECT 'presence', presence, COUNT(*) FROM m GROUP BY 2".to_string(),
        "SELECT 'backup', backup, COUNT(*) FROM m WHERE backup IS NOT NULL GROUP BY 2".to_string(),
        format!(
            "SELECT 'cull', CASE WHEN focus IS NULL THEN '{}' WHEN focus < {:?} THEN '{}' ELSE '{}' END,
                    COUNT(*) FROM m GROUP BY 2",
            cull::UNMEASURED,
            cull::SOFT_FOCUS,
            cull::SOFT,
            cull::SHARP
        ),
        format!(
            "SELECT 'cull', '{}', COUNT(*) FROM m WHERE clipped GROUP BY 2",
            cull::CLIPPED
        ),
    ];
    Ok((
        format!("WITH {ctes}\n{}", parts.join("\nUNION ALL\n")),
        args,
    ))
}

/// The folders tree's flat scan (`docs/design/library.md`, L5): each
/// matched photo's copies, `(image, volume, path)`, one row a copy.
/// [`roll_up`] counts them up their folders in Rust: a recursive
/// statement doing the same in SQL ([`folders_sql_with`], kept for the
/// tests) took 2 s on a library of 10k photos, this scan 15 ms.
fn sightings_sql(query: &Query) -> Result<(String, Vec<Sql>), String> {
    let (ctes, from, args) = matched_sql(query, None)?;
    let matched = format!("m AS (SELECT i.id AS id {from})");
    let ctes = if ctes.is_empty() {
        matched
    } else {
        format!("{ctes},\n{matched}")
    };
    Ok((
        format!(
            "WITH {ctes}
             SELECT s.image, s.volume, s.path FROM m JOIN sightings s ON s.image = m.id"
        ),
        args,
    ))
}

/// The folder `path` is in, its separator kept (`/a/b/` for
/// `/a/b/c.jpg`); empty when it has no separator.
fn dir_of(path: &str, sep: char) -> &str {
    path.rfind(sep).map_or("", |i| &path[..i + sep.len_utf8()])
}

/// Whether `dir` (ending with its separator) is a root, with nothing
/// above it: `/`; on Windows also a drive's (`C:\`) and a network
/// share's (`\\server\share\`), as `Path::parent` sees them.
fn is_root(dir: &str, sep: char) -> bool {
    if dir.len() == sep.len_utf8() {
        return true;
    }
    if sep != '\\' {
        return false;
    }
    let b = dir.as_bytes();
    (b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        || (dir.starts_with("\\\\") && dir.bytes().filter(|&c| c == b'\\').count() == 4)
}

/// The folders of `path` from its own up to its root, each with its
/// separator kept (`/a/b/`, `/a/`, `/`).
fn folders_up<'a>(path: &'a str, sep: char, mut each: impl FnMut(&'a str)) {
    let mut dir = dir_of(path, sep);
    while !dir.is_empty() {
        each(dir);
        if is_root(dir, sep) {
            break;
        }
        dir = dir_of(&dir[..dir.len() - sep.len_utf8()], sep);
    }
}

/// A folder's key as the tree shows it: a root keeps its separator
/// (`/`, `C:\`), any other folder loses it (`/a/b`).
fn folder_key(dir: &str, sep: char) -> &str {
    if is_root(dir, sep) {
        dir
    } else {
        &dir[..dir.len() - sep.len_utf8()]
    }
}

/// The folders tree's counts from the flat scan's rows `(image, volume,
/// path)`, paths separated by `sep`: each folder holding a copy and each
/// folder above it, apart for each volume, with how many photos have a
/// copy there or below (a photo with two copies in one folder counts
/// once).
fn roll_up(
    mut rows: Vec<(String, Option<String>, String)>,
    sep: char,
) -> helios_vault::VolumeFolders {
    // By photo: only a photo with several copies needs a dedupe.
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut counts: BTreeMap<Option<String>, HashMap<String, u64>> = BTreeMap::new();
    let mut add = |volume: &Option<String>, dir: &str| {
        let on = match counts.get_mut(volume) {
            Some(on) => on,
            None => counts.entry(volume.clone()).or_default(),
        };
        match on.get_mut(dir) {
            Some(n) => *n += 1,
            None => {
                on.insert(dir.to_string(), 1);
            }
        }
    };
    let mut start = 0;
    while start < rows.len() {
        let image = &rows[start].0;
        let end = start
            + rows[start..]
                .iter()
                .position(|r| &r.0 != image)
                .unwrap_or(rows.len() - start);
        if end - start == 1 {
            // One copy: its folders differ from each other.
            let (_, volume, path) = &rows[start];
            folders_up(path, sep, |dir| add(volume, dir));
        } else {
            let mut seen: Vec<(&Option<String>, &str)> = Vec::new();
            for (_, volume, path) in &rows[start..end] {
                folders_up(path, sep, |dir| seen.push((volume, dir)));
            }
            seen.sort_unstable();
            seen.dedup();
            for (volume, dir) in seen {
                add(volume, dir);
            }
        }
        start = end;
    }
    counts
        .into_iter()
        .map(|(volume, on)| {
            // In the order of the folders with their separator, as SQL
            // grouped them: two spellings of one key (`//` and `/`), the
            // last wins.
            let mut dirs: Vec<(String, u64)> = on.into_iter().collect();
            dirs.sort_unstable();
            let folders = dirs
                .into_iter()
                .map(|(dir, n)| (folder_key(&dir, sep).to_string(), n))
                .collect();
            (volume.map(VolumeId), folders)
        })
        .collect()
}

/// The folders tree's counts in one recursive statement: each matched
/// photo's copies give their volume and folder (the path cut after its
/// last separator), then each folder above it, recursively; `UNION`
/// keeps one row per photo, volume and folder, so a count is the photos
/// on that volume there or below. Replaced by [`roll_up`], 50 times
/// faster; kept as the reference the roll-up is tested against.
#[cfg(test)]
fn folders_sql_with(query: &Query, sep: char) -> Result<(String, Vec<Sql>), String> {
    let (ctes, from, args) = matched_sql(query, None)?;
    // The path up to its last separator, kept: what `rtrim` leaves once
    // it took every trailing character but the separator.
    let dir = |x: &str| format!("rtrim({x}, replace({x}, '{sep}', ''))");
    let up = "substr(dir, 1, length(dir) - 1)";
    // A root keeps its separator and has nothing above it: `/`; on
    // Windows also a drive's (`C:\`) and a network share's
    // (`\\server\share\`), as `Path::parent` sees them.
    let root = if sep == '\\' {
        "(length(dir) = 1 OR dir GLOB '[A-Za-z]:\\' \
         OR (dir LIKE '\\\\%' AND length(dir) - length(replace(dir, '\\', '')) = 4))"
    } else {
        "length(dir) = 1"
    };
    let matched = format!(
        "m AS (SELECT i.id AS id {from}),
         dirs(id, vol, dir) AS (
             SELECT s.image, s.volume, {} FROM m JOIN sightings s ON s.image = m.id
             UNION
             SELECT id, vol, {} FROM dirs WHERE NOT {root})",
        dir("s.path"),
        dir(up)
    );
    let ctes = if ctes.is_empty() {
        matched
    } else {
        format!("{ctes},\n{matched}")
    };
    Ok((
        format!(
            "WITH RECURSIVE {ctes}
             SELECT vol, CASE WHEN {root} THEN dir ELSE {up} END, COUNT(*)
             FROM dirs WHERE dir <> '' GROUP BY vol, dir"
        ),
        args,
    ))
}

impl SqliteStore {
    /// A query as this store runs it: a smart album's rules in place of
    /// its id ([`helios_vault::rules::resolve`]), its keyword terms
    /// widened through their synonyms
    /// ([`helios_vault::keywords::with_synonyms`]).
    fn resolved<'a>(&self, query: &'a Query) -> Result<std::borrow::Cow<'a, Query>, String> {
        let query = helios_vault::rules::resolve(query, || {
            helios_vault::Store::documents(self, helios_vault::collections::COLLECTIONS)
        })?;
        helios_vault::keywords::with_synonyms(query, || {
            helios_vault::Store::documents(self, helios_vault::keywords::SYNONYMS_NS)
        })
    }

    /// The plan SQLite chooses for a query's select, one step a line:
    /// what a test reads to check an index serves it.
    pub fn explain_select(&self, query: &Query) -> Result<String, String> {
        let query = &*self.resolved(query)?;
        let (sql, args) = select_sql(query)?;
        let mut statement = self
            .db
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .map_err(err)?;
        let steps = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                r.get::<_, String>(3)
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(steps.join("\n"))
    }
}

impl Store for SqliteStore {
    fn add_image(&mut self, image: &Image) -> Result<bool, String> {
        self.writable()?;
        let added = self
            .db
            .execute(
                "INSERT OR IGNORE INTO images (id, size, partial, in_library) VALUES (?1, ?2, ?3, 0)",
                params![image.id.hex(), image.size as i64, image.partial.to_string()],
            )
            .map_err(err)?;
        Ok(added == 1)
    }

    fn image(&self, id: &ImageId) -> Result<Option<Image>, String> {
        let row = self
            .db
            .query_row(
                "SELECT id, size, partial FROM images WHERE id = ?1",
                params![id.hex()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(err)?;
        row.map(|(i, s, p)| Self::row_image(i, s, p)).transpose()
    }

    fn images(&self) -> Result<Vec<Image>, String> {
        let mut statement = self
            .db
            .prepare("SELECT id, size, partial FROM images WHERE in_library = 1 ORDER BY id")
            .map_err(err)?;
        let rows = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<Result<Vec<(String, i64, String)>, _>>()
            .map_err(err)?;
        rows.into_iter()
            .map(|(i, s, p)| Self::row_image(i, s, p))
            .collect()
    }

    fn library_flag(&self, id: &ImageId) -> Result<Option<LibraryFlag>, String> {
        self.db
            .query_row(
                "SELECT in_library, library_at, library_by FROM images WHERE id = ?1",
                params![id.hex()],
                |r| {
                    Ok(LibraryFlag {
                        in_library: r.get::<_, i64>(0)? != 0,
                        at: r.get::<_, Option<i64>>(1)?.map(|a| a as u64),
                        by: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(err)
    }

    fn set_library_flag(&mut self, id: &ImageId, flag: &LibraryFlag) -> Result<(), String> {
        self.writable()?;
        let set = self
            .db
            .execute(
                "UPDATE images SET in_library = ?2, library_at = ?3, library_by = ?4 WHERE id = ?1",
                params![
                    id.hex(),
                    i64::from(flag.in_library),
                    flag.at.map(|a| a as i64),
                    flag.by
                ],
            )
            .map_err(err)?;
        if set == 0 {
            return Err(format!("no image {}", id.hex()));
        }
        Ok(())
    }

    fn put_location(&mut self, id: &ImageId, location: &Location) -> Result<(), String> {
        self.write(|db| {
            let partial = image_known(db, id)?.ok_or_else(|| format!("no image {}", id.hex()))?;
            let partial = parse_hash(&partial)?;
            let path = location.path.to_string_lossy();
            let volume = location.volume.as_ref().map(VolumeId::as_str);
            let rel = location.rel_path.as_ref().map(|p| p.to_string_lossy());
            // The row at this path, else the one at its place on its
            // volume; both go, the new row replaces them.
            let place = "path = ?1 OR (?2 IS NOT NULL AND ?3 IS NOT NULL AND volume = ?2 AND rel_path = ?3)";
            let old = db
                .query_row(
                    &format!(
                        "SELECT {SIGHTING_COLUMNS} FROM sightings WHERE {place}
                         ORDER BY path = ?1 DESC, id LIMIT 1"
                    ),
                    params![path, volume, rel],
                    sighting,
                )
                .optional()
                .map_err(err)?
                .map(to_sighting)
                .transpose()?;
            db.execute(
                &format!("DELETE FROM sightings WHERE {place}"),
                params![path, volume, rel],
            )
            .map_err(err)?;
            insert_sighting(
                db,
                &Sighting::of_location(id, location, partial, old.as_ref()),
            )
        })
    }

    fn locations(&self, id: &ImageId) -> Result<Vec<Location>, String> {
        Ok(self
            .locations_where("s.image = ?1", params![id.hex()])?
            .into_iter()
            .map(|(_, l)| l)
            .collect())
    }

    fn at_path(&self, path: &Path) -> Result<Option<(ImageId, Location)>, String> {
        Ok(self
            .locations_where("s.path = ?1", params![path.to_string_lossy()])?
            .into_iter()
            .next())
    }

    fn all_locations(&self) -> Result<Vec<(ImageId, Location)>, String> {
        self.locations_where(
            "s.image IN (SELECT id FROM images WHERE in_library = 1)",
            [],
        )
    }

    fn remove_location(&mut self, path: &Path) -> Result<bool, String> {
        self.writable()?;
        let removed = self
            .db
            .execute(
                "DELETE FROM sightings WHERE path = ?1 AND image IS NOT NULL",
                params![path.to_string_lossy()],
            )
            .map_err(err)?;
        Ok(removed > 0)
    }

    fn put_sighting(&mut self, s: &Sighting) -> Result<(), String> {
        s.check()?;
        self.write(|db| {
            if let Some(id) = &s.image
                && image_known(db, id)?.is_none()
            {
                return Err(format!("no image {}", id.hex()));
            }
            let path = s.path.to_string_lossy();
            let volume = s.volume.as_ref().map(VolumeId::as_str);
            let rel = s.rel_path.as_ref().map(|p| p.to_string_lossy());
            let place = "(?1 IS NULL AND volume IS NULL AND path = ?3)
                 OR (?1 IS NOT NULL AND volume = ?1 AND rel_path = ?2)";
            let first: Option<i64> = db
                .query_row(
                    &format!("SELECT MIN(first_seen) FROM sightings WHERE {place}"),
                    params![volume, rel, path],
                    |r| r.get(0),
                )
                .map_err(err)?;
            db.execute(
                &format!("DELETE FROM sightings WHERE {place}"),
                params![volume, rel, path],
            )
            .map_err(err)?;
            let mut new = s.clone();
            if let Some(first) = first {
                new.first_seen = new.first_seen.min(first as u64);
            }
            insert_sighting(db, &new)
        })
    }

    fn sightings_of(&self, id: &ImageId) -> Result<Vec<Sighting>, String> {
        self.sightings_where("s.image = ?1", params![id.hex()])
    }

    fn sightings_like(&self, size: u64, partial: &ContentHash) -> Result<Vec<Sighting>, String> {
        self.sightings_where(
            "s.size = ?1 AND s.partial = ?2",
            params![size as i64, partial.to_string()],
        )
    }

    fn sighting_at(
        &self,
        volume: Option<&VolumeId>,
        rel_path: Option<&Path>,
        path: &Path,
    ) -> Result<Option<Sighting>, String> {
        let volume = volume.map(VolumeId::as_str);
        let rel = rel_path.map(|p| p.to_string_lossy());
        Ok(self
            .sightings_where(
                "(?1 IS NULL AND s.volume IS NULL AND s.path = ?3)
                 OR (?1 IS NOT NULL AND s.volume = ?1 AND s.rel_path = ?2)",
                params![volume, rel, path.to_string_lossy()],
            )?
            .into_iter()
            .next())
    }

    fn sightings_under(
        &self,
        volume: Option<&VolumeId>,
        rel_dir: &Path,
    ) -> Result<Vec<Sighting>, String> {
        let (condition, dir) = under(volume, rel_dir);
        self.sightings_where(&condition, params![volume.map(VolumeId::as_str), dir])
    }

    fn sightings_to_read(
        &self,
        read: ToRead,
        volume: Option<&VolumeId>,
        limit: usize,
    ) -> Result<Vec<Sighting>, String> {
        let (what, order) = match read {
            ToRead::Partial => ("s.partial IS NULL", "s.last_seen DESC, s.path"),
            ToRead::Library => (
                "s.image IN (SELECT id FROM images WHERE in_library = 1)",
                "COALESCE(s.last_verified, 0), s.path",
            ),
            ToRead::Confirm => (
                "s.image IS NULL AND s.partial IS NOT NULL AND EXISTS
                 (SELECT 1 FROM images i WHERE i.size = s.size AND i.partial = s.partial)",
                "s.last_seen DESC, s.path",
            ),
        };
        let sql = format!(
            "SELECT {SIGHTING_COLUMNS} FROM sightings s
             WHERE s.presence = 'present' AND (?1 IS NULL OR s.volume = ?1) AND {what}
             ORDER BY {order} LIMIT ?2"
        );
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let rows = statement
            .query_map(
                params![volume.map(VolumeId::as_str), limit as i64],
                sighting,
            )
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        rows.into_iter().map(to_sighting).collect()
    }

    fn forget_sightings(
        &mut self,
        volume: Option<&VolumeId>,
        rel_dir: Option<&Path>,
    ) -> Result<usize, String> {
        let (condition, dir) = under(volume, rel_dir.unwrap_or(Path::new("")));
        let condition = condition.replace("s.", "");
        self.write(|db| {
            db.execute(
                &format!("DELETE FROM sightings WHERE ({condition}) AND {OUTSIDE}"),
                params![volume.map(VolumeId::as_str), dir],
            )
            .map_err(err)
        })
    }

    fn move_sightings(&mut self, from: &VolumeId, to: &VolumeId) -> Result<usize, String> {
        self.write(|db| {
            let moved = db
                .execute(
                    "UPDATE OR IGNORE sightings SET volume = ?2 WHERE volume = ?1",
                    params![from.as_str(), to.as_str()],
                )
                .map_err(err)?;
            db.execute(
                "DELETE FROM sightings WHERE volume = ?1",
                params![from.as_str()],
            )
            .map_err(err)?;
            Ok(moved)
        })
    }

    fn prune_sightings(&mut self, limit: usize, missing_before: u64) -> Result<usize, String> {
        self.write(|db| {
            let missing = db
                .execute(
                    &format!(
                        "DELETE FROM sightings WHERE presence = 'missing' AND last_seen < ?1
                         AND {OUTSIDE}"
                    ),
                    params![missing_before as i64],
                )
                .map_err(err)?;
            let count: i64 = db
                .query_row(
                    &format!("SELECT COUNT(*) FROM sightings WHERE {OUTSIDE}"),
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let over = (count - limit as i64).max(0);
            let capped = db
                .execute(
                    &format!(
                        "DELETE FROM sightings WHERE id IN (SELECT id FROM sightings
                         WHERE {OUTSIDE} ORDER BY last_seen, path LIMIT ?1)"
                    ),
                    params![over],
                )
                .map_err(err)?;
            Ok(missing + capped)
        })
    }

    fn put_folder(&mut self, f: &Folder) -> Result<(), String> {
        self.write(|db| {
            let volume = f.volume.as_ref().map(VolumeId::as_str);
            let dir = f.rel_dir.to_string_lossy();
            db.execute(
                "DELETE FROM folders WHERE volume IS ?1 AND rel_dir = ?2",
                params![volume, dir],
            )
            .map_err(err)?;
            db.execute(
                "INSERT INTO folders (volume, rel_dir, last_listed, files, state)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    volume,
                    dir,
                    f.last_listed.map(|v| v as i64),
                    f.files.map(|v| v as i64),
                    f.state.as_str()
                ],
            )
            .map(|_| ())
            .map_err(err)
        })
    }

    fn folder(&self, volume: Option<&VolumeId>, rel_dir: &Path) -> Result<Option<Folder>, String> {
        self.db
            .query_row(
                "SELECT last_listed, files, state FROM folders WHERE volume IS ?1 AND rel_dir = ?2",
                params![volume.map(VolumeId::as_str), rel_dir.to_string_lossy()],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(err)
            .map(|row| {
                row.map(|(last_listed, files, state)| Folder {
                    volume: volume.cloned(),
                    rel_dir: rel_dir.to_path_buf(),
                    last_listed: last_listed.map(|v| v as u64),
                    files: files.map(|v| v as u64),
                    state: FolderState::parse(&state),
                })
            })
    }

    fn vfolders(&self) -> Result<Vec<VFolder>, String> {
        let mut statement = self
            .db
            .prepare_cached("SELECT id, parent, name, position FROM vfolders ORDER BY id")
            .map_err(err)?;
        statement
            .query_map([], |r| {
                Ok(VFolder {
                    id: r.get::<_, i64>(0)? as u64,
                    parent: r.get::<_, Option<i64>>(1)?.map(|p| p as u64),
                    name: r.get(2)?,
                    position: r.get(3)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)
    }

    fn put_vfolder(&mut self, f: &VFolder) -> Result<(), String> {
        if f.id == vfolders::ROOT {
            return Err("the virtual root's row is never replaced".into());
        }
        let parent = f
            .parent
            .ok_or_else(|| "a virtual folder has a parent".to_string())?;
        self.write(|db| {
            let known: Option<i64> = db
                .query_row(
                    "SELECT id FROM vfolders WHERE id = ?1",
                    params![parent as i64],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            if known.is_none() {
                return Err(format!("no virtual folder {parent}"));
            }
            db.execute(
                "INSERT INTO vfolders (id, parent, name, position) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (id) DO UPDATE SET parent = ?2, name = ?3, position = ?4",
                params![f.id as i64, parent as i64, f.name, f.position],
            )
            .map(|_| ())
            .map_err(err)
        })
    }

    fn remove_vfolder(&mut self, id: vfolders::FolderId) -> Result<bool, String> {
        if id == vfolders::ROOT {
            return Err("the virtual root is never removed".into());
        }
        self.write(|db| {
            let held: bool = db
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM vfolders WHERE parent = ?1)
                         OR EXISTS (SELECT 1 FROM vfolder_photos WHERE folder = ?1)",
                    params![id as i64],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if held {
                return Err(format!("virtual folder {id} still holds folders or photos"));
            }
            db.execute("DELETE FROM vfolders WHERE id = ?1", params![id as i64])
                .map(|n| n == 1)
                .map_err(err)
        })
    }

    fn vfolder_links(&self) -> Result<Vec<(vfolders::FolderId, ImageId)>, String> {
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT l.folder, l.photo FROM vfolder_photos l
                 JOIN images i ON i.id = l.photo AND i.in_library
                 ORDER BY l.folder, l.photo",
            )
            .map_err(err)?;
        let rows = statement
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        rows.into_iter()
            .map(|(f, p)| Ok((f as u64, ImageId::from_hex(&p)?)))
            .collect()
    }

    fn link_vfolder(
        &mut self,
        folder: vfolders::FolderId,
        photo: &ImageId,
    ) -> Result<bool, String> {
        self.write(|db| {
            let known: Option<i64> = db
                .query_row(
                    "SELECT id FROM vfolders WHERE id = ?1",
                    params![folder as i64],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            if known.is_none() {
                return Err(format!("no virtual folder {folder}"));
            }
            if image_known(db, photo)?.is_none() {
                return Err(format!("no image {}", photo.hex()));
            }
            db.execute(
                "INSERT OR IGNORE INTO vfolder_photos (folder, photo) VALUES (?1, ?2)",
                params![folder as i64, photo.hex()],
            )
            .map(|n| n == 1)
            .map_err(err)
        })
    }

    fn unlink_vfolder(
        &mut self,
        folder: vfolders::FolderId,
        photo: &ImageId,
    ) -> Result<bool, String> {
        self.write(|db| {
            db.execute(
                "DELETE FROM vfolder_photos WHERE folder = ?1 AND photo = ?2",
                params![folder as i64, photo.hex()],
            )
            .map(|n| n == 1)
            .map_err(err)
        })
    }

    fn remove_image(&mut self, id: &ImageId) -> Result<bool, String> {
        self.write(|db| {
            let named = |table: &str| {
                db.query_row(
                    &format!("SELECT 1 FROM {table} WHERE image = ?1 LIMIT 1"),
                    params![id.hex()],
                    |_| Ok(()),
                )
                .optional()
                .map_err(err)
            };
            if named("sightings")?.is_some() || named("versions")?.is_some() {
                return Err(format!(
                    "image {} still has locations or versions",
                    id.hex()
                ));
            }
            db.execute("DELETE FROM fields WHERE image = ?1", params![id.hex()])
                .map_err(err)?;
            db.execute(
                "DELETE FROM vfolder_photos WHERE photo = ?1",
                params![id.hex()],
            )
            .map_err(err)?;
            db.execute(
                "DELETE FROM photo_files WHERE image = ?1 OR photo = ?1",
                params![id.hex()],
            )
            .map_err(err)?;
            let removed = db
                .execute("DELETE FROM images WHERE id = ?1", params![id.hex()])
                .map_err(err)?;
            Ok(removed == 1)
        })
    }

    fn put_photo_file(&mut self, file: &PhotoFile) -> Result<(), String> {
        if file.role == FileRole::Master {
            return Err("a photo's master has no file row".into());
        }
        self.write(|db| {
            for id in [&file.image, &file.photo] {
                if image_known(db, id)?.is_none() {
                    return Err(format!("no image {}", id.hex()));
                }
            }
            db.execute(
                "INSERT INTO photo_files (image, photo, role, rank, added_at, added_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (image) DO UPDATE SET photo = ?2, role = ?3, rank = ?4,
                     added_at = ?5, added_by = ?6",
                params![
                    file.image.hex(),
                    file.photo.hex(),
                    file.role.as_str(),
                    i64::from(file.rank),
                    file.added_at as i64,
                    file.added_by
                ],
            )
            .map_err(err)?;
            Ok(())
        })
    }

    fn remove_photo_file(&mut self, image: &ImageId) -> Result<bool, String> {
        self.write(|db| {
            let removed = db
                .execute(
                    "DELETE FROM photo_files WHERE image = ?1",
                    params![image.hex()],
                )
                .map_err(err)?;
            Ok(removed == 1)
        })
    }

    fn photo_of(&self, image: &ImageId) -> Result<Option<PhotoFile>, String> {
        self.photo_files_where("image = ?1", &[image.hex()])
            .map(|mut rows| rows.pop())
    }

    fn photo_files(&self, photo: &ImageId) -> Result<Vec<PhotoFile>, String> {
        self.photo_files_where("photo = ?1", &[photo.hex()])
    }

    fn photo_files_of(&self, photos: &[ImageId]) -> Result<Vec<PhotoFile>, String> {
        // One statement per window; a window past SQLite's bound on
        // parameters is read in parts.
        let mut all = Vec::new();
        for part in photos.chunks(900) {
            let keys: Vec<String> = part.iter().map(ImageId::hex).collect();
            all.extend(
                self.photo_files_where(&format!("photo IN ({})", marks(keys.len())), &keys)?,
            );
        }
        Ok(all)
    }

    fn field(&self, id: &ImageId, name: &str) -> Result<Option<Value>, String> {
        let text: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM fields WHERE image = ?1 AND name = ?2",
                params![id.hex(), name],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        text.map(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
            .transpose()
    }

    fn set_field(&mut self, id: &ImageId, name: &str, value: Option<&Value>) -> Result<(), String> {
        self.write(|db| {
            let known = db
                .prepare_cached("SELECT 1 FROM images WHERE id = ?1")
                .and_then(|mut st| st.query_row(params![id.hex()], |_| Ok(())).optional())
                .map_err(err)?;
            if known.is_none() {
                return Err(format!("no image {}", id.hex()));
            }
            match value {
                // Cached: a backfill sets every capture field of thousands
                // of images.
                Some(v) => db
                    .prepare_cached(
                        "INSERT INTO fields (image, name, value, number) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (image, name) DO UPDATE SET value = ?3, number = ?4",
                    )
                    .and_then(|mut st| {
                        st.execute(params![id.hex(), name, v.to_string(), v.as_f64()])
                    }),
                None => db
                    .prepare_cached("DELETE FROM fields WHERE image = ?1 AND name = ?2")
                    .and_then(|mut st| st.execute(params![id.hex(), name])),
            }
            .map_err(err)?;
            Ok(())
        })
    }

    fn fields_of(
        &self,
        ids: &[ImageId],
        names: &[&str],
    ) -> Result<Vec<BTreeMap<String, Value>>, String> {
        if ids.is_empty() || names.is_empty() {
            return Ok(vec![BTreeMap::new(); ids.len()]);
        }
        let image_marks = vec!["?"; ids.len()].join(", ");
        let name_marks = vec!["?"; names.len()].join(", ");
        let sql = format!(
            "SELECT image, name, value FROM fields WHERE image IN ({image_marks}) AND name IN ({name_marks})"
        );
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let args: Vec<String> = ids
            .iter()
            .map(ImageId::hex)
            .chain(names.iter().map(std::string::ToString::to_string))
            .collect();
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut by_image: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
        for (image, name, value) in rows {
            let value = serde_json::from_str(&value).map_err(|e| e.to_string())?;
            by_image.entry(image).or_default().insert(name, value);
        }
        Ok(ids
            .iter()
            .map(|id| by_image.remove(&id.hex()).unwrap_or_default())
            .collect())
    }

    /// One statement: the images joined with their sightings, each row
    /// carrying the image's asked fields as a JSON array of name and
    /// stored value.
    fn library_rows(
        &self,
        ids: &[ImageId],
        names: &[&str],
    ) -> Result<Vec<helios_vault::LibraryRows>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let columns = SIGHTING_COLUMNS
            .split(',')
            .map(|c| format!("s.{}", c.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        let image_marks = vec!["?"; ids.len()].join(", ");
        // No name asked: the fields' subquery selects nothing.
        let name_marks = if names.is_empty() {
            "NULL".to_string()
        } else {
            vec!["?"; names.len()].join(", ")
        };
        let sql = format!(
            "SELECT {columns}, i.id, \
                 (SELECT json_group_array(json_array(f.name, f.value)) FROM fields f \
                  WHERE f.image = i.id AND f.name IN ({name_marks})) \
             FROM images i LEFT JOIN sightings s ON s.image = i.id \
             WHERE i.id IN ({image_marks}) \
             ORDER BY i.id, s.path, s.id"
        );
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        // The names' marks come first in the statement.
        let args: Vec<String> = names
            .iter()
            .map(std::string::ToString::to_string)
            .chain(ids.iter().map(ImageId::hex))
            .collect();
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                let seen = r.get::<_, Option<String>>(2)?.is_some();
                Ok((
                    r.get::<_, String>(15)?,
                    r.get::<_, Option<String>>(16)?,
                    seen.then(|| sighting(r)).transpose()?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut by_image: HashMap<String, helios_vault::LibraryRows> = HashMap::new();
        for (image, fields, seen) in rows {
            let entry = match by_image.entry(image) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let mut values = BTreeMap::new();
                    let pairs: Vec<(String, String)> = match fields {
                        Some(json) => serde_json::from_str(&json).map_err(|e| e.to_string())?,
                        None => Vec::new(),
                    };
                    for (name, value) in pairs {
                        let value = serde_json::from_str(&value).map_err(|e| e.to_string())?;
                        values.insert(name, value);
                    }
                    e.insert((values, Vec::new()))
                }
            };
            if let Some(seen) = seen
                && let Some((_, location)) = to_sighting(seen)?.location()
            {
                entry.1.push(location);
            }
        }
        Ok(ids
            .iter()
            .map(|id| by_image.remove(&id.hex()).unwrap_or_default())
            .collect())
    }

    fn facets(&self, query: &Query, backups: Option<&Backups>) -> Result<Facets, String> {
        let query = &*self.resolved(query)?;
        let (sql, args) = facets_sql(query, backups)?;
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                let value = match r.get::<_, Sql>(1)? {
                    Sql::Integer(n) => n.to_string(),
                    Sql::Real(n) => n.to_string(),
                    Sql::Text(t) => t,
                    _ => String::new(),
                };
                Ok((r.get::<_, String>(0)?, value, r.get::<_, i64>(2)?))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut facets = Facets::default();
        for (facet, value, n) in rows {
            facets.add(&facet, &value, u64::try_from(n).unwrap_or(0));
        }
        Ok(facets)
    }

    fn folders(&self, query: &Query) -> Result<helios_vault::VolumeFolders, String> {
        let query = &*self.resolved(query)?;
        let (sql, args) = sightings_sql(query)?;
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(roll_up(rows, std::path::MAIN_SEPARATOR))
    }

    fn select(&self, query: &Query) -> Result<Vec<ImageId>, String> {
        let query = &*self.resolved(query)?;
        let (sql, args) = select_sql(query)?;
        let mut statement = self.db.prepare(&sql).map_err(err)?;
        let ids = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                r.get::<_, String>(0)
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        ids.iter().map(|id| ImageId::from_hex(id)).collect()
    }

    fn add_audit(&mut self, entry: &AuditEntry) -> Result<u64, String> {
        self.write(|db| {
            db.execute(
                "INSERT INTO audit (at, who, job, image, field, old, new) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    entry.at as i64,
                    entry.who,
                    entry.job.map(|j| j as i64),
                    entry.image.hex(),
                    entry.field,
                    entry.old.as_ref().map(Value::to_string),
                    entry.new.as_ref().map(Value::to_string)
                ],
            )
            .map_err(err)?;
            Ok(db.last_insert_rowid() as u64)
        })
    }

    fn audit(&self, id: &ImageId) -> Result<Vec<AuditEntry>, String> {
        type Raw = (
            i64,
            i64,
            String,
            Option<i64>,
            String,
            Option<String>,
            Option<String>,
        );
        let mut statement = self
            .db
            .prepare("SELECT seq, at, who, job, field, old, new FROM audit WHERE image = ?1 ORDER BY seq")
            .map_err(err)?;
        let rows = statement
            .query_map(params![id.hex()], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<Raw>, _>>()
            .map_err(err)?;
        let json = |t: Option<String>| {
            t.map(|t| serde_json::from_str(&t).map_err(|e: serde_json::Error| e.to_string()))
                .transpose()
        };
        rows.into_iter()
            .map(|(seq, at, who, job, field, old, new)| {
                Ok(AuditEntry {
                    seq: seq as u64,
                    at: at as u64,
                    who,
                    job: job.map(|j| j as u64),
                    image: *id,
                    field,
                    old: json(old)?,
                    new: json(new)?,
                })
            })
            .collect()
    }

    fn audit_after(&self, after: u64, limit: usize) -> Result<Vec<AuditEntry>, String> {
        type Raw = (
            i64,
            i64,
            String,
            Option<i64>,
            String,
            String,
            Option<String>,
            Option<String>,
        );
        let mut statement = self
            .db
            .prepare(
                "SELECT seq, at, who, job, image, field, old, new FROM audit \
                 WHERE seq > ?1 ORDER BY seq LIMIT ?2",
            )
            .map_err(err)?;
        let rows = statement
            .query_map(
                params![
                    i64::try_from(after).unwrap_or(i64::MAX),
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .map_err(err)?
            .collect::<Result<Vec<Raw>, _>>()
            .map_err(err)?;
        let json = |t: Option<String>| {
            t.map(|t| serde_json::from_str(&t).map_err(|e: serde_json::Error| e.to_string()))
                .transpose()
        };
        rows.into_iter()
            .map(|(seq, at, who, job, image, field, old, new)| {
                Ok(AuditEntry {
                    seq: seq as u64,
                    at: at as u64,
                    who,
                    job: job.map(|j| j as u64),
                    image: ImageId::from_hex(&image)?,
                    field,
                    old: json(old)?,
                    new: json(new)?,
                })
            })
            .collect()
    }

    fn put_version(&mut self, v: &Version) -> Result<bool, String> {
        self.writable()?;
        let parents: Vec<String> = v.parents.iter().map(VersionId::hex).collect();
        let added = self
            .db
            .execute(
                "INSERT OR IGNORE INTO versions (id, image, parents, edit, origin, at, label, meta) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    v.id.hex(),
                    v.image.hex(),
                    serde_json::to_string(&parents).expect("ids serialize"),
                    v.edit.to_string(),
                    v.origin,
                    v.at as i64,
                    v.label,
                    v.meta.as_ref().map(Value::to_string)
                ],
            )
            .map_err(err)?;
        Ok(added == 1)
    }

    fn version(&self, id: &VersionId) -> Result<Option<Version>, String> {
        self.versions_where("id = ?1", &id.hex())
            .map(|mut v| v.pop())
    }

    fn versions(&self, image: &ImageId) -> Result<Vec<Version>, String> {
        self.versions_where("image = ?1", &image.hex())
    }

    fn remove_version(&mut self, id: &VersionId) -> Result<bool, String> {
        self.write(|db| {
            // Parents are a JSON array of ids: a child names this one.
            let child = db
                .query_row(
                    "SELECT 1 FROM versions WHERE parents LIKE ?1 LIMIT 1",
                    params![format!("%\"{}\"%", id.hex())],
                    |_| Ok(()),
                )
                .optional()
                .map_err(err)?;
            if child.is_some() {
                return Err(format!("version {} is a parent", id.hex()));
            }
            let removed = db
                .execute("DELETE FROM versions WHERE id = ?1", params![id.hex()])
                .map_err(err)?;
            Ok(removed == 1)
        })
    }

    fn head_counts(&self) -> Result<std::collections::BTreeMap<ImageId, usize>, String> {
        // The links only, not the edits: one pass over the table.
        let mut statement = self
            .db
            .prepare("SELECT image, id, parents FROM versions")
            .map_err(err)?;
        let rows: Vec<(String, String, String)> = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        let links = rows
            .into_iter()
            .map(|(image, id, parents)| {
                let parents: Vec<String> =
                    serde_json::from_str(&parents).map_err(|e| format!("version {id}: {e}"))?;
                Ok((
                    ImageId::from_hex(&image)?,
                    VersionId::from_hex(&id)?,
                    parents
                        .iter()
                        .map(|p| VersionId::from_hex(p))
                        .collect::<Result<Vec<_>, String>>()?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(helios_vault::versions::count_heads(links))
    }

    fn document(&self, ns: &str, key: &str) -> Result<Option<Value>, String> {
        let text: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM documents WHERE ns = ?1 AND key = ?2",
                params![ns, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        text.map(|t| serde_json::from_str(&t).map_err(|e| format!("document {ns}/{key}: {e}")))
            .transpose()
    }

    fn set_document(&mut self, ns: &str, key: &str, value: Option<&Value>) -> Result<(), String> {
        self.writable()?;
        match value {
            Some(v) => self.db.execute(
                "INSERT INTO documents (ns, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (ns, key) DO UPDATE SET value = excluded.value",
                params![ns, key, v.to_string()],
            ),
            None => self.db.execute(
                "DELETE FROM documents WHERE ns = ?1 AND key = ?2",
                params![ns, key],
            ),
        }
        .map(|_| ())
        .map_err(err)
    }

    fn documents(&self, ns: &str) -> Result<Vec<(String, Value)>, String> {
        let mut statement = self
            .db
            .prepare("SELECT key, value FROM documents WHERE ns = ?1 ORDER BY key")
            .map_err(err)?;
        let rows: Vec<(String, String)> = statement
            .query_map(params![ns], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        rows.into_iter()
            .map(|(k, t)| {
                serde_json::from_str(&t)
                    .map(|v| (k.clone(), v))
                    .map_err(|e| format!("document {ns}/{k}: {e}"))
            })
            .collect()
    }

    fn begin(&mut self) -> Result<(), String> {
        self.writable()?;
        if !self.db.is_autocommit() {
            return Err("a transaction is already open".into());
        }
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(err)
    }

    fn commit(&mut self) -> Result<(), String> {
        if self.db.is_autocommit() {
            return Err("no transaction to commit".into());
        }
        self.db.execute_batch("COMMIT").map_err(err)
    }

    fn rollback(&mut self) -> Result<(), String> {
        if self.db.is_autocommit() {
            return Err("no transaction to roll back".into());
        }
        self.db.execute_batch("ROLLBACK").map_err(err)
    }

    /// A passive checkpoint: the write-ahead log's committed pages are
    /// copied into the database file and synced. Nothing in memory, nor
    /// inside a transaction (its writes are not committed yet).
    fn flush(&mut self) -> Result<(), String> {
        if self.path.is_none() || !self.db.is_autocommit() {
            return Ok(());
        }
        self.db
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .map_err(err)
    }

    /// The clean-shutdown marker written (a transaction left open is
    /// rolled back), the log checkpointed, and the store read-only from
    /// then on: a late writer is refused rather than writing after the
    /// marker.
    fn shut_down(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let marked = self.mark_clean();
        self.closed = true;
        let flushed = self.flush();
        self.read_only
            .get_or_insert_with(|| "the vault is closed".to_string());
        marked.and(flushed)
    }

    /// A second connection to the database file, for reads only: in WAL
    /// mode its reads see every committed write and wait for none. None in
    /// memory (another connection would be another database), nor for a
    /// vault open read-only or closed.
    fn reader(&self) -> Option<Self> {
        let path = self.path.as_deref()?;
        if self.read_only.is_some() || self.closed {
            return None;
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(path, flags).ok()?;
        db.busy_timeout(self.options.busy_timeout).ok()?;
        register_functions(&db).ok()?;
        // It never writes: SQLite refuses it should it try.
        db.pragma_update(None, "query_only", true).ok()?;
        Some(Self {
            db,
            path: Some(path.to_path_buf()),
            options: self.options.clone(),
            report: OpenReport::default(),
            read_only: Some("a read connection of the vault does not write".into()),
            closed: true,
        })
    }

    /// The rows this connection changed since it opened
    /// (`sqlite3_total_changes64`) and the file's `data_version`, which
    /// moves when another connection, of this process or another,
    /// commits. Reading them costs no I/O.
    fn change_mark(&self) -> Option<helios_vault::ChangeMark> {
        let version: i64 = self
            .db
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .ok()?;
        Some(helios_vault::ChangeMark(
            self.db.total_changes(),
            version.cast_unsigned(),
        ))
    }

    /// One read transaction around `f`, so that its statements read the
    /// same committed state (on the writer, inside its own transaction,
    /// they already do).
    fn view<T>(&self, f: impl FnOnce(&Self) -> Result<T, String>) -> Result<T, String> {
        if !self.db.is_autocommit() {
            return f(self);
        }
        self.db.execute_batch("BEGIN DEFERRED").map_err(err)?;
        let value = f(self);
        // A read transaction has nothing to keep: ending it either way
        // only lets the next read see later commits.
        let ended = self.db.execute_batch("COMMIT").map_err(err);
        let value = value?;
        ended?;
        Ok(value)
    }
}

impl Drop for SqliteStore {
    fn drop(&mut self) {
        // Nothing to tell anyone at this point: a vault whose marker could
        // not be written is checked at its next opening.
        let _ = self.mark_clean();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folders' counts as the recursive statement gave them, with
    /// separator `sep`: the reference the roll-up must equal.
    fn folders_by_statement(store: &SqliteStore, sep: char) -> helios_vault::VolumeFolders {
        let (sql, args) = folders_sql_with(&Query::default(), sep).unwrap();
        let mut statement = store.db.prepare(&sql).unwrap();
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let mut folders = helios_vault::VolumeFolders::new();
        for (volume, dir, n) in rows {
            folders
                .entry(volume.map(VolumeId))
                .or_default()
                .insert(dir, u64::try_from(n).unwrap());
        }
        folders
    }

    /// The folders' counts by the flat scan and the roll-up, with
    /// separator `sep`.
    fn folders_by_roll_up(store: &SqliteStore, sep: char) -> helios_vault::VolumeFolders {
        let (sql, args) = sightings_sql(&Query::default()).unwrap();
        let mut statement = store.db.prepare(&sql).unwrap();
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        roll_up(rows, sep)
    }

    /// A photo `n` in the library with a copy at each of `paths`, on
    /// `volume`.
    fn photo_at(store: &mut SqliteStore, n: u32, volume: Option<&str>, paths: &[&str]) {
        let mut hash = [0u8; 32];
        hash[..4].copy_from_slice(&n.to_be_bytes());
        let image = Image {
            id: ImageId(ContentHash(hash)),
            size: 100,
            partial: ContentHash(hash),
        };
        store.add_to_library(&image).unwrap();
        for path in paths {
            let mut s = Sighting::seen(PathBuf::from(path), 100, 1, 1, "import");
            s.image = Some(image.id);
            s.volume = volume.map(|v| VolumeId(v.into()));
            s.rel_path = volume.map(|_| PathBuf::from(path.trim_start_matches(['/', '\\'])));
            store.put_sighting(&s).unwrap();
        }
    }

    /// A library of `photos` photos over `folders` leaf folders, nested
    /// three to six deep under two volumes and no volume, about one in
    /// twenty with a second copy, and nine in ten on another node
    /// (`helios-node:<vault id>/<support>/<path>`), as the desktop's.
    fn generated(photos: u32, folders: u32) -> SqliteStore {
        let mut store = SqliteStore::in_memory().unwrap();
        let leaf = |f: u32| {
            let depth = 1 + f % 4;
            let mut path = String::new();
            for level in 0..depth {
                let _ = write!(path, "/d{}", (f >> level) % 7 + level * 10);
            }
            let _ = write!(path, "/f{f}");
            path
        };
        for n in 0..photos {
            let f = n % folders;
            let here = format!("/home/ann/Pictures{}/p{n}.nef", leaf(f));
            let (volume, path) = match n % 10 {
                0 => (Some("uuid:lib"), here),
                1..=4 => (
                    Some("uuid:zfs"),
                    format!("helios-node:26c3ae0d/uuid:zfs/M20{}/p{n}.nef", leaf(f)),
                ),
                5..=7 => (
                    None,
                    format!(
                        "helios-node:26c3ae0d/node:26c3ae0d/red_leader/nas{}/p{n}.nef",
                        leaf(f)
                    ),
                ),
                _ => (
                    None,
                    format!("helios-node:9f00aa11/uuid:card/DCIM{}/p{n}.jpg", leaf(f)),
                ),
            };
            let mut paths = vec![path];
            if n % 20 == 3 {
                // A second copy: in the same folder, and in another.
                paths.push(paths[0].replace(".nef", "-copy.nef"));
                paths.push(format!("/media/backup{}/p{n}.nef", leaf(f + 1)));
            }
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            photo_at(&mut store, n, volume, &paths);
        }
        store
    }

    /// The roll-up counts as the recursive statement did, on nested
    /// folders, copies in two folders or twice in one, other nodes'
    /// places, odd spellings (no separator, a doubled one) and Windows
    /// paths read with Windows' separator.
    #[test]
    fn the_roll_up_counts_as_the_recursive_statement() {
        let mut store = generated(600, 40);
        photo_at(&mut store, 10_000, None, &["loose.jpg", "rel/a.jpg"]);
        photo_at(
            &mut store,
            10_001,
            Some("uuid:lib"),
            &["/a//b/c.jpg", "/a/b/d.jpg"],
        );
        photo_at(
            &mut store,
            10_002,
            None,
            &["helios-node:26c3ae0d/x.jpg", "/"],
        );
        photo_at(
            &mut store,
            10_003,
            Some("uuid:win"),
            &[
                r"C:\Users\ann\Pictures\a.jpg",
                r"C:\Users\ann\Pictures\raw\b.cr3",
                r"\\nas\photos\2026\c.jpg",
                r"\x.jpg",
            ],
        );
        for sep in ['/', '\\'] {
            let want = folders_by_statement(&store, sep);
            let rows = want.values().map(BTreeMap::len).sum::<usize>();
            assert!(rows > if sep == '/' { 100 } else { 5 }, "{sep}: {rows}");
            assert_eq!(folders_by_roll_up(&store, sep), want, "separator {sep:?}");
        }
        assert_eq!(
            store.folders(&Query::default()).unwrap(),
            folders_by_statement(&store, std::path::MAIN_SEPARATOR)
        );
    }

    /// The folders' counts on a library the desktop's size (10k photos,
    /// about 385 folders): the recursive statement and the roll-up, timed
    /// (`cargo test --config 'profile.dev.package.helios-vault-sqlite.opt-level=3'
    /// -p helios-vault-sqlite folders_timed -- --ignored --nocapture`).
    #[test]
    #[ignore = "a timing, run by hand"]
    fn folders_timed() {
        let store = generated(10_300, 160);
        let started = std::time::Instant::now();
        let want = folders_by_statement(&store, '/');
        let statement = started.elapsed();
        let started = std::time::Instant::now();
        let got = store.folders(&Query::default()).unwrap();
        let rolled = started.elapsed();
        assert_eq!(got, want);
        let started = std::time::Instant::now();
        folders_by_roll_up(&store, '/');
        let again = started.elapsed();
        let rows: usize = got.values().map(BTreeMap::len).sum();
        println!(
            "folders: {rows} rows; recursive statement {statement:?}, scan and roll-up {rolled:?} (again {again:?})"
        );
    }

    /// The folders of Windows paths, read the way a Windows build reads
    /// them: a drive's root and a share's are tops, `C:\` not `C:`.
    #[test]
    fn windows_folders_stop_at_the_drive_and_the_share() {
        let mut store = SqliteStore::in_memory().unwrap();
        for (n, path) in [
            r"C:\Users\ann\Pictures\a.jpg",
            r"C:\Users\ann\Pictures\raw\b.cr3",
            r"\\nas\photos\2026\c.jpg",
        ]
        .into_iter()
        .enumerate()
        {
            let n = u8::try_from(n).unwrap() + 1;
            let image = Image {
                id: ImageId(ContentHash([n; 32])),
                size: 100,
                partial: ContentHash([n + 10; 32]),
            };
            store.add_to_library(&image).unwrap();
            let mut s = Sighting::seen(PathBuf::from(path), 100, 1, 1, "import");
            s.image = Some(image.id);
            store.put_sighting(&s).unwrap();
        }
        let (sql, args) = folders_sql_with(&Query::default(), '\\').unwrap();
        let mut statement = store.db.prepare(&sql).unwrap();
        let mut rows: Vec<(String, i64)> = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        let want: Vec<(String, i64)> = [
            (r"C:\", 2),
            (r"C:\Users", 2),
            (r"C:\Users\ann", 2),
            (r"C:\Users\ann\Pictures", 2),
            (r"C:\Users\ann\Pictures\raw", 1),
            (r"\\nas\photos\", 1),
            (r"\\nas\photos\2026", 1),
        ]
        .into_iter()
        .map(|(d, n)| (d.to_string(), n))
        .collect();
        assert_eq!(rows, want);
    }
}
