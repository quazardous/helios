//! Verified snapshots of a vault database.
//!
//! A snapshot is a copy made through SQLite's backup API, so it is
//! consistent even while other connections write. It is written under a
//! temporary name, checked with `PRAGMA quick_check`, synced, and only
//! then renamed into place: a snapshot that exists is a good one. They
//! live next to the database, in `<file>.snapshots/`, named
//! `<sequence>-v<schema version>-<reason>.db` so that their order does not
//! depend on a clock. Taking one removes the oldest beyond
//! [`Options::keep_snapshots`].
//!
//! The catalogue's own schedule ([`take_file`], from a connection of its
//! own, so any thread can take one while the library is in use), the
//! copies on backup disks ([`copy_verified`]) and restoring one
//! ([`request_restore`], applied by [`apply_pending`] before the vault is
//! opened) live here too: a snapshot that exists anywhere was read back
//! and found whole.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use crate::{Options, Progress, err};

/// Where the snapshots of the database at `path` are kept.
pub fn dir(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".snapshots");
    path.with_file_name(name)
}

fn sequence(path: &Path) -> Option<u64> {
    if path.extension().and_then(|e| e.to_str()) != Some("db") {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    name.split('-').next()?.parse().ok()
}

/// The snapshots of the database at `path`, oldest first.
pub fn list(path: &Path) -> Vec<PathBuf> {
    list_in(&dir(path))
}

/// The snapshots in the folder `dir` (next to a database, or a copy on a
/// backup disk), oldest first.
pub fn list_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u64, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| sequence(&p).map(|s| (s, p)))
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// The problems `PRAGMA quick_check` finds; empty when the database is
/// sound.
pub(crate) fn quick_check(db: &Connection) -> Result<Vec<String>, String> {
    let mut statement = db.prepare("PRAGMA quick_check").map_err(err)?;
    let lines = statement
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    Ok(if lines == ["ok"] { Vec::new() } else { lines })
}

/// Copies `db` (the database at `path`) into a new verified snapshot and
/// returns its path.
pub(crate) fn take(
    db: &Connection,
    path: &Path,
    reason: &str,
    options: &Options,
) -> Result<PathBuf, String> {
    let dir = dir(path);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let next = list(path)
        .last()
        .and_then(|p| sequence(p))
        .map_or(1, |s| s + 1);
    let version: u32 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    let reason: String = reason
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let target = dir.join(format!("{next:06}-v{version}-{reason}.db"));
    let partial = target.with_extension("db.partial");
    let _ = std::fs::remove_file(&partial);
    let copied = copy(db, &partial, options);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("snapshot {}: {e}", target.display()));
    }
    rename(&partial, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    // The rename itself must reach the disk. A directory cannot be opened
    // everywhere (Windows): there, the rename is as durable as it gets.
    if let Ok(d) = std::fs::File::open(&dir) {
        let _ = d.sync_all();
    }
    // Rotation, once the new one is safe: the oldest go first.
    prune(&dir, options.keep_snapshots)?;
    Ok(target)
}

/// Removes the oldest snapshots in `dir` beyond `keep` (at least one is
/// always kept, and every one there was verified before it got its name).
pub fn prune(dir: &Path, keep: usize) -> Result<Vec<PathBuf>, String> {
    let all = list_in(dir);
    let excess = all.len().saturating_sub(keep.max(1));
    for old in &all[..excess] {
        std::fs::remove_file(old).map_err(|e| format!("{}: {e}", old.display()))?;
    }
    Ok(all[..excess].to_vec())
}

/// Takes a verified snapshot of the database file at `path` through a
/// connection of its own: the copy is one read transaction, consistent
/// while other connections write.
pub fn take_file(path: &Path, reason: &str, options: &Options) -> Result<PathBuf, String> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    db.busy_timeout(options.busy_timeout).map_err(err)?;
    take(&db, path, reason, options)
}

/// Reads the snapshot (or any vault file) at `file` back: it opens
/// read-only, passes `PRAGMA quick_check` and has a schema version.
pub fn verify(file: &Path) -> Result<(), String> {
    let at = |e: rusqlite::Error| format!("{}: {e}", file.display());
    if !file.is_file() {
        return Err(format!("{}: no such file", file.display()));
    }
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(at)?;
    let version: u32 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(at)?;
    if version == 0 {
        return Err(format!("{}: not a Helios catalogue", file.display()));
    }
    let problems = quick_check(&db).map_err(|e| format!("{}: {e}", file.display()))?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}: fails its check: {}",
            file.display(),
            problems.join("; ")
        ))
    }
}

/// The schema version (`PRAGMA user_version`) of the database at `file`,
/// read through SQLite on a read-only connection: a live catalogue in WAL
/// mode keeps its newest pages, page 1 included, in its `-wal` file until
/// a checkpoint, so the main file's header can still say 0. Cheap: it
/// reads page 1, nothing else.
pub fn schema_version(file: &Path) -> Result<u32, String> {
    let at = |e: rusqlite::Error| format!("{}: {e}", file.display());
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(at)?;
    db.busy_timeout(Duration::from_secs(1)).map_err(at)?;
    db.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(at)
}

/// Why the vault file at `file` cannot be used as it is: missing, not a
/// database (no SQLite header: garbage, zeroed), truncated (shorter than
/// its header says), or not a Helios catalogue (schema version 0); `None`
/// when it opens. Cheap, no full read: the header, then the schema
/// version through SQLite ([`schema_version`]), right under WAL. The
/// length check runs only without a `-wal` file beside it: while a
/// checkpoint runs, the main file's header can be ahead of its length.
pub fn damaged(file: &Path) -> Option<String> {
    use std::io::Read;
    let at = |why: &str| Some(format!("{}: {why}", file.display()));
    let Ok(mut f) = std::fs::File::open(file) else {
        return at("missing");
    };
    let mut header = [0u8; 100];
    if f.read_exact(&mut header).is_err() || &header[..16] != b"SQLite format 3\0" {
        return at("not a database");
    }
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    if !Path::new(&wal).exists() {
        let be32 = |at: usize| {
            u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        let page = match u16::from_be_bytes([header[16], header[17]]) {
            1 => 65_536,
            n => u64::from(n),
        };
        // The page count at offset 28 holds when the change counter (24)
        // matches the version-valid-for number (92).
        let pages = u64::from(be32(28));
        let len = f.metadata().map_or(0, |m| m.len());
        if be32(24) == be32(92) && pages > 0 && pages * page > len {
            return at("truncated");
        }
    }
    match schema_version(file) {
        Err(e) => Some(e),
        Ok(0) => at("not a Helios catalogue"),
        Ok(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-vault-damaged-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_live_catalogue_in_wal_mode_is_not_damaged_before_its_checkpoint() {
        let dir = dir("wal");
        let file = dir.join("vault.sqlite");
        let db = Connection::open(&file).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE t(x); INSERT INTO t VALUES (1); PRAGMA user_version = 7;",
        )
        .unwrap();
        // The schema version is still in the -wal file only: the main
        // file's header says 0.
        let header = std::fs::read(&file).unwrap();
        assert_eq!(header[60..64], [0, 0, 0, 0]);
        assert!(dir.join("vault.sqlite-wal").is_file());
        assert_eq!(schema_version(&file), Ok(7));
        assert_eq!(damaged(&file), None);
        drop(db);
        // Closed (checkpointed, no -wal): still sound.
        assert_eq!(damaged(&file), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_garbage_zeroed_truncated_or_foreign_files_are_damaged() {
        let dir = dir("bad");
        let says = |file: &Path, why: &str| {
            let found = damaged(file).unwrap_or_default();
            assert!(found.ends_with(why), "{found:?} for {why}");
        };
        says(&dir.join("missing.sqlite"), "missing");
        let garbage = dir.join("garbage.sqlite");
        std::fs::write(&garbage, vec![0x5a; 8192]).unwrap();
        says(&garbage, "not a database");
        let zeroed = dir.join("zeroed.sqlite");
        std::fs::write(&zeroed, vec![0; 8192]).unwrap();
        says(&zeroed, "not a database");

        let good = dir.join("good.sqlite");
        Connection::open(&good)
            .unwrap()
            .execute_batch(
                "CREATE TABLE t(x); PRAGMA user_version = 3;
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50)
                 INSERT INTO t SELECT randomblob(1000) FROM n;",
            )
            .unwrap();
        assert_eq!(damaged(&good), None);
        let bytes = std::fs::read(&good).unwrap();
        let truncated = dir.join("truncated.sqlite");
        std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
        says(&truncated, "truncated");
        let short = dir.join("short.sqlite");
        std::fs::write(&short, &bytes[..50]).unwrap();
        says(&short, "not a database");

        let foreign = dir.join("foreign.sqlite");
        Connection::open(&foreign)
            .unwrap()
            .execute_batch("CREATE TABLE t(x);")
            .unwrap();
        says(&foreign, "not a Helios catalogue");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What a snapshot's file says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub file: PathBuf,
    pub sequence: u64,
    /// The schema version it was taken at.
    pub version: u32,
    /// Why it was taken: `daily`, `by-hand`, `before-v9`...
    pub reason: String,
    /// When it was taken (its file's time), in seconds since the epoch.
    pub taken: u64,
    pub bytes: u64,
}

/// [`Info`] of the snapshot at `file`; `None` for a file not named as one.
pub fn info(file: &Path) -> Option<Info> {
    let sequence = sequence(file)?;
    let stem = file.file_stem()?.to_str()?;
    let mut parts = stem.splitn(3, '-');
    let _ = parts.next();
    let version = parts.next()?.strip_prefix('v')?.parse().ok()?;
    let reason = parts.next().unwrap_or_default().to_string();
    let meta = std::fs::metadata(file).ok()?;
    let taken = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some(Info {
        file: file.to_path_buf(),
        sequence,
        version,
        reason,
        taken,
        bytes: meta.len(),
    })
}

/// Whether a scheduled snapshot of the database at `path` is due: none
/// yet, or the newest older than `every` seconds at `now`.
pub fn due(path: &Path, every: u64, now: u64) -> bool {
    list(path)
        .last()
        .and_then(|f| info(f))
        .is_none_or(|i| now.saturating_sub(i.taken) >= every)
}

/// Copies the snapshot `file` into the folder `to` (a backup disk's),
/// verified: written under a part name, synced, read back and checked,
/// then given its name; then the oldest beyond `keep` there are removed.
/// A copy already there and whole is kept as it is.
pub fn copy_verified(file: &Path, to: &Path, keep: usize) -> Result<PathBuf, String> {
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let name = file
        .file_name()
        .filter(|_| sequence(file).is_some())
        .ok_or_else(|| format!("{}: not a snapshot", file.display()))?;
    let target = to.join(name);
    if target.is_file() && verify(&target).is_ok() {
        prune(to, keep)?;
        return Ok(target);
    }
    std::fs::create_dir_all(to).map_err(|e| at(to, e))?;
    let partial = target.with_extension("db.partial");
    let written = (|| {
        std::fs::copy(file, &partial).map_err(|e| at(&partial, e))?;
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&partial)
            .map_err(|e| at(&partial, e))?;
        // Its age is the snapshot's, not the copy's.
        if let Ok(t) = std::fs::metadata(file).and_then(|m| m.modified()) {
            let _ = f.set_modified(t);
        }
        f.sync_all().map_err(|e| at(&partial, e))?;
        drop(f);
        verify(&partial)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    rename(&partial, &target).map_err(|e| at(&target, e))?;
    if let Ok(d) = std::fs::File::open(to) {
        let _ = d.sync_all();
    }
    prune(to, keep)?;
    Ok(target)
}

/// The file naming the snapshot to restore at the next opening of the
/// database at `path`.
pub fn pending_file(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".restore");
    path.with_file_name(name)
}

/// Asks for the database at `path` to be replaced by `snapshot` the next
/// time it is opened ([`apply_pending`]): the snapshot is verified first,
/// so a broken one is refused now.
pub fn request_restore(path: &Path, snapshot: &Path) -> Result<(), String> {
    verify(snapshot)?;
    let marker = pending_file(path);
    std::fs::write(&marker, snapshot.to_string_lossy().as_bytes())
        .map_err(|e| format!("{}: {e}", marker.display()))
}

/// The snapshot a restore was asked for, if any.
pub fn pending(path: &Path) -> Option<PathBuf> {
    std::fs::read_to_string(pending_file(path))
        .ok()
        .map(|s| PathBuf::from(s.trim_end()))
        .filter(|p| !p.as_os_str().is_empty())
}

/// A restore done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    /// The snapshot put in place.
    pub from: PathBuf,
    /// Where the catalogue it replaced was kept.
    pub aside: PathBuf,
}

/// Applies the restore asked for at `path` ([`request_restore`]), before
/// the database is opened: see [`restore`]. The request is dropped
/// either way, so a failing one does not come back at every start.
pub fn apply_pending(path: &Path, now: u64) -> Result<Option<Restored>, String> {
    let Some(from) = pending(path) else {
        return Ok(None);
    };
    let _ = std::fs::remove_file(pending_file(path));
    restore(path, &from, now).map(Some)
}

/// Replaces the database at `path` (closed: no connection on it) by the
/// snapshot `from`. The snapshot is verified, copied next to the database
/// and verified again; the current database (with its write-ahead log)
/// is kept aside as `<file>.before-restore-<now>`; then the copy takes
/// its name. A step that fails leaves the current database in place.
pub fn restore(path: &Path, from: &Path, now: u64) -> Result<Restored, String> {
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let with = |p: &Path, suffix: &str| {
        let mut name = p.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        p.with_file_name(name)
    };
    verify(from)?;
    let incoming = with(path, ".restoring");
    let _ = std::fs::remove_file(&incoming);
    let copied = (|| {
        std::fs::copy(from, &incoming).map_err(|e| at(&incoming, e))?;
        sync_file(&incoming).map_err(|e| at(&incoming, e))?;
        verify(&incoming)
    })();
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&incoming);
        return Err(e);
    }
    let aside = with(path, &format!(".before-restore-{now}"));
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let (src, dst) = (with(path, suffix), with(&aside, suffix));
        if !src.exists() {
            continue;
        }
        if let Err(e) = std::fs::rename(&src, &dst) {
            for (s, d) in moved.iter().rev() {
                let _ = std::fs::rename(d, s);
            }
            let _ = std::fs::remove_file(&incoming);
            return Err(at(&src, e));
        }
        moved.push((src, dst));
    }
    if let Err(e) = rename(&incoming, path) {
        for (s, d) in moved.iter().rev() {
            let _ = std::fs::rename(d, s);
        }
        return Err(at(path, e));
    }
    if let Some(d) = path.parent().and_then(|d| std::fs::File::open(d).ok()) {
        let _ = d.sync_all();
    }
    Ok(Restored {
        from: from.to_path_buf(),
        aside,
    })
}

/// A library-wide restore done ([`restore_library`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    /// The snapshot read.
    pub from: PathBuf,
    /// Where the catalogue it changed was kept, as it was.
    pub aside: PathBuf,
    /// The tables and document namespaces brought back.
    pub restored: Vec<String>,
    /// The node-local ones left as they were.
    pub kept: Vec<String>,
}

/// Brings the library-wide data of the snapshot `from` (another node's,
/// most often) into the database at `path` (closed: no connection on it),
/// leaving its node-local data as it is: each table and document
/// namespace whose scope is [`helios_vault::scope::Scope::Library`] is
/// replaced by the snapshot's, in one transaction; the node's own state,
/// promises, settings, secrets and identity
/// ([`helios_vault::scope::Scope::Node`]) stay this node's. The snapshot
/// is verified first and must be at this database's schema version; the
/// database is copied aside (`<file>.before-restore-<now>`), verified,
/// before anything changes.
///
/// # Errors
/// A snapshot that fails its check or is at another schema version, or
/// the database's.
pub fn restore_library(path: &Path, from: &Path, now: u64) -> Result<Merged, String> {
    use helios_vault::scope::{Scope, scope_of};
    verify(from)?;
    let at = |e: rusqlite::Error| format!("{}: {e}", path.display());
    let mut db = Connection::open(path).map_err(at)?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".before-restore-{now}"));
    let aside = path.with_file_name(name);
    copy(&db, &aside, &Options::default())?;
    verify(&aside)?;
    let ours: u32 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(at)?;
    db.execute(
        "ATTACH DATABASE ?1 AS snap",
        [from.to_string_lossy().as_ref()],
    )
    .map_err(at)?;
    let merged = (|| {
        let theirs: u32 = db
            .query_row("PRAGMA snap.user_version", [], |r| r.get(0))
            .map_err(at)?;
        if theirs != ours {
            return Err(format!(
                "{}: a snapshot at schema version {theirs} is not brought into a catalogue at \
                 version {ours}",
                from.display()
            ));
        }
        let tables: Vec<String> = db
            .prepare(
                "SELECT name FROM snap.sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%' \
                 AND name IN (SELECT name FROM main.sqlite_master WHERE type = 'table') \
                 ORDER BY name",
            )
            .map_err(at)?
            .query_map([], |r| r.get(0))
            .map_err(at)?
            .collect::<Result<_, _>>()
            .map_err(at)?;
        let tx = db.transaction().map_err(at)?;
        let (mut restored, mut kept) = (Vec::new(), Vec::new());
        for table in tables {
            let quoted = format!("\"{}\"", table.replace('"', "\"\""));
            if table == "documents" {
                let spaces: Vec<String> = tx
                    .prepare(
                        "SELECT ns FROM main.documents UNION SELECT ns FROM snap.documents \
                         ORDER BY 1",
                    )
                    .map_err(at)?
                    .query_map([], |r| r.get(0))
                    .map_err(at)?
                    .collect::<Result<_, _>>()
                    .map_err(at)?;
                for ns in spaces {
                    if scope_of(&ns) == Scope::Node {
                        kept.push(ns);
                        continue;
                    }
                    tx.execute("DELETE FROM main.documents WHERE ns = ?1", [&ns])
                        .map_err(at)?;
                    tx.execute(
                        "INSERT INTO main.documents SELECT * FROM snap.documents WHERE ns = ?1",
                        [&ns],
                    )
                    .map_err(at)?;
                    restored.push(ns);
                }
            } else if scope_of(&table) == Scope::Node {
                kept.push(table);
            } else {
                tx.execute(&format!("DELETE FROM main.{quoted}"), [])
                    .map_err(at)?;
                tx.execute(
                    &format!("INSERT INTO main.{quoted} SELECT * FROM snap.{quoted}"),
                    [],
                )
                .map_err(at)?;
                restored.push(table);
            }
        }
        tx.commit().map_err(at)?;
        Ok((restored, kept))
    })();
    let _ = db.execute("DETACH DATABASE snap", []);
    let (restored, kept) = merged?;
    Ok(Merged {
        from: from.to_path_buf(),
        aside,
        restored,
        kept,
    })
}

fn copy(db: &Connection, to: &Path, options: &Options) -> Result<(), String> {
    let mut dest = Connection::open(to).map_err(err)?;
    // The vault's own snapshots are written with every sync.
    dest.pragma_update(None, "synchronous", "FULL")
        .map_err(err)?;
    {
        let backup = Backup::new(db, &mut dest).map_err(err)?;
        let mut waits: u128 = 0;
        // Without anyone to tell, the copy is one step: one read
        // transaction, never restarted by a write from elsewhere.
        let pages = if options.on_progress.is_some() {
            1024
        } else {
            -1
        };
        loop {
            let step = backup.step(pages).map_err(err)?;
            if matches!(step, StepResult::Done | StepResult::More)
                && let Some(report) = &options.on_progress
            {
                let p = backup.progress();
                report(&Progress {
                    stage: "snapshot".into(),
                    done: (p.pagecount - p.remaining) as u64,
                    total: p.pagecount as u64,
                    step: None,
                });
            }
            match step {
                StepResult::Done => break,
                StepResult::More => {}
                // Another connection holds a lock the copy needs: wait a
                // little, as long as the busy timeout allows.
                _ => {
                    waits += 1;
                    if waits * 10 > options.busy_timeout.as_millis() {
                        return Err("the database stayed busy".into());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
    // One self-contained file: no write-ahead log next to it.
    let _mode: String = dest
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .map_err(err)?;
    let problems = quick_check(&dest)?;
    if !problems.is_empty() {
        return Err(format!("the copy fails its check: {}", problems.join("; ")));
    }
    dest.close().map_err(|(_, e)| err(e))?;
    sync_file(to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Renames `from` to `to`. On Windows a file just closed can stay held
/// for a moment (an indexer or a virus scanner opens new files), and the
/// rename fails with a sharing violation: it is tried again for up to a
/// second.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
    let held = |e: &std::io::Error| cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33));
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if held(&e) && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

/// Flushes the file at `path` to the disk. It is opened for writing:
/// Windows refuses to flush a handle opened read-only ("Access is
/// denied").
fn sync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()
}
