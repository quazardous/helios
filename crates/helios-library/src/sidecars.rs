//! "Save Metadata to Files" (`docs/design/library.md`, L14 and choice
//! L-C3): the Library's metadata written into each photo's XMP sidecar,
//! on command, as a journaled job.
//!
//! - **Which file.** darktable's name, `photo.ext.xmp`, beside each
//!   present copy of the photo (every copy is equal): merged when it is
//!   there, created when not ([`helios_xmp::metadata`]). Only the
//!   properties Helios owns change; darktable's history and everything
//!   else in the file stay as they were. Raw files are never written.
//! - **Journaled.** [`start`] lists every sidecar as a library document
//!   (`sidecars/<job>`) before any is written; [`work`] records each
//!   outcome as it goes, so a job stopped half way resumes with its
//!   pending and failed files ([`get`], [`list`]).
//! - **Changed outside.** Helios keeps the hash of each sidecar it wrote
//!   ([`HASHES`]). A sidecar another application changed since is not
//!   overwritten: it is recorded [`Outcome::Conflict`] and its photo gets
//!   the "changed outside Helios" mark the Library shows as a badge.
//!   [`overwrite`] writes those files anyway when the user says so.
//! - **Refusals.** A memory card (an import's source) is never written;
//!   a volume not plugged in is refused, said with its name.
//! - **Not a step of the library's history**: it writes files, not the
//!   catalogue.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use helios_core::ContentHash;
use helios_core::jobs::{Jobs, Progress, Start};
use helios_storage::{Role, Volume, registry};
use helios_vault::fields::{
    COPYRIGHT, CREATOR, DESCRIPTION, LABELS, RATING, REJECTED, ROTATION, TAGS, TITLE,
};
use helios_vault::{ImageId, Presence, Store, Vault};
use helios_xmp::metadata::{self, Metadata};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The library documents' namespace of the jobs.
pub const NS: &str = "sidecars";

/// The library documents' namespace of the hashes of the sidecars Helios
/// wrote, keyed by the hash of the sidecar's path (`{path, hash}`).
pub const HASHES: &str = "sidecar_hashes";

/// The kind of a sidecar job on the bus.
pub const KIND: &str = "sidecars";

/// The jobs' ids in this process, after their time.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What became of a sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Not written yet.
    Pending,
    /// Written (or already saying what the Library says).
    Written,
    /// Changed outside Helios since Helios wrote it: not overwritten.
    Conflict,
    /// Never written: on a card, or its volume not plugged in.
    Refused,
    /// Tried and failed; tried again when the job is resumed.
    Failed,
    /// The photo's file is not there.
    Missing,
}

/// One sidecar of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    /// The photo (hex id).
    pub image: String,
    /// The photo's file.
    pub photo: PathBuf,
    /// Its sidecar, `photo.ext.xmp`.
    pub path: PathBuf,
    pub outcome: Outcome,
    /// Why it was refused, failed or held as a conflict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Written although it changed outside Helios: the user said
    /// "Overwrite".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overwrite: bool,
}

/// A sidecar job, as its document keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    /// When it was asked (seconds since the epoch).
    pub at: u64,
    pub by: String,
    pub images: Vec<String>,
    pub files: Vec<File>,
    /// No file left pending or failed.
    #[serde(default)]
    pub done: bool,
}

impl Job {
    /// How many files have `outcome`.
    pub fn count(&self, outcome: Outcome) -> usize {
        self.files.iter().filter(|f| f.outcome == outcome).count()
    }
}

/// The sidecar darktable reads for the file at `photo`: `photo.ext.xmp`.
pub fn sidecar_of(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_os_string();
    name.push(".xmp");
    PathBuf::from(name)
}

/// Why Helios never writes beside a file on `volume`: a memory card.
fn refusal(volume: Option<&Volume>) -> Option<String> {
    let v = volume?;
    (v.is_card() || v.has_dcim || v.roles.contains(&Role::Ingest))
        .then(|| format!("{} is a memory card: Helios never writes to a card", v.name))
}

/// The sidecars of `images`, beside each copy, pending unless refused
/// or missing. `volumes`: the volumes known, those plugged in with their
/// mount point.
///
/// # Errors
/// The vault cannot be read.
pub fn plan<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    volumes: &[Volume],
) -> Result<Vec<File>, String> {
    let mut files = Vec::new();
    for id in images {
        for loc in vault.locations(id)? {
            let volume = loc
                .volume
                .as_ref()
                .and_then(|v| volumes.iter().find(|x| &x.id == v))
                .or_else(|| registry::holding(volumes, &loc.path));
            let mut file = File {
                image: id.hex(),
                path: sidecar_of(&loc.path),
                photo: loc.path.clone(),
                outcome: Outcome::Pending,
                reason: None,
                overwrite: false,
            };
            if let Some(why) = refusal(volume) {
                file.outcome = Outcome::Refused;
                file.reason = Some(why);
            } else if loc.presence == Presence::Offline {
                file.outcome = Outcome::Refused;
                file.reason = Some(format!(
                    "{} is not plugged in",
                    volume.map_or("its volume", |v| v.name.as_str())
                ));
            } else if loc.presence == Presence::Missing {
                file.outcome = Outcome::Missing;
            }
            files.push(file);
        }
    }
    Ok(files)
}

fn save<S: Store>(vault: &Vault<S>, job: &Job) -> Result<(), String> {
    let doc = serde_json::to_value(job).map_err(|e| e.to_string())?;
    vault.set_library_document(NS, &job.id, Some(&doc))
}

/// Plans a job over `images` and keeps it, nothing written yet.
///
/// # Errors
/// No photo, or the vault cannot be read or written.
pub fn start<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    volumes: &[Volume],
    by: &str,
    now: u64,
) -> Result<Job, String> {
    if images.is_empty() {
        return Err("no photo to save the metadata of".into());
    }
    let job = Job {
        id: format!("sidecars-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        at: now,
        by: by.into(),
        images: images.iter().map(ImageId::hex).collect(),
        files: plan(vault, images, volumes)?,
        done: false,
    };
    save(vault, &job)?;
    Ok(job)
}

/// A job kept, by id.
///
/// # Errors
/// The vault cannot be read, or the document is not a job.
pub fn get<S: Store>(vault: &Vault<S>, id: &str) -> Result<Option<Job>, String> {
    vault
        .library_document(NS, id)?
        .map(|doc| serde_json::from_value(doc).map_err(|e| format!("sidecar job {id}: {e}")))
        .transpose()
}

/// Every job kept, the newest first.
///
/// # Errors
/// The vault cannot be read.
pub fn list<S: Store>(vault: &Vault<S>) -> Result<Vec<Job>, String> {
    let mut jobs: Vec<Job> = vault
        .library_documents(NS)?
        .into_iter()
        .filter_map(|(_, doc)| serde_json::from_value(doc).ok())
        .collect();
    jobs.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
    Ok(jobs)
}

/// The user's "Overwrite" on job `id`: its conflicts are pending again,
/// marked [`File::overwrite`], for [`work`] to write.
///
/// # Errors
/// No such job, or the vault cannot be read or written.
pub fn overwrite<S: Store>(vault: &Vault<S>, id: &str) -> Result<Job, String> {
    let mut job = get(vault, id)?.ok_or_else(|| format!("no sidecar job {id}"))?;
    for f in &mut job.files {
        if f.outcome == Outcome::Conflict {
            f.outcome = Outcome::Pending;
            f.overwrite = true;
        }
    }
    job.done = false;
    save(vault, &job)?;
    Ok(job)
}

fn hash_key(path: &Path) -> String {
    ContentHash::of(path.to_string_lossy().as_bytes()).to_string()
}

/// The hash of the sidecar at `path` as Helios last wrote it.
///
/// # Errors
/// The vault cannot be read.
pub fn written_hash<S: Store>(vault: &Vault<S>, path: &Path) -> Result<Option<String>, String> {
    Ok(vault
        .library_document(HASHES, &hash_key(path))?
        .and_then(|d| d["hash"].as_str().map(str::to_string)))
}

/// Carries the hash Helios kept for the sidecar at `from` over to `to`,
/// the sidecar having moved there (a photo renamed or moved with its
/// sidecars, [`crate::files`]): it stays "written by Helios", not
/// "changed outside". Nothing kept for `from`: nothing to carry.
///
/// # Errors
/// The vault cannot be read or written.
pub fn moved<S: Store>(vault: &Vault<S>, from: &Path, to: &Path) -> Result<(), String> {
    let Some(hash) = written_hash(vault, from)? else {
        return Ok(());
    };
    let doc = serde_json::json!({ "path": to, "hash": hash });
    vault.set_library_document(HASHES, &hash_key(to), Some(&doc))?;
    vault.set_library_document(HASHES, &hash_key(from), None)
}

/// The metadata the Library holds for `ids`, as written to a sidecar, in
/// the order of `ids`.
///
/// # Errors
/// The vault cannot be read.
pub fn metadata_of<S: Store>(vault: &Vault<S>, ids: &[ImageId]) -> Result<Vec<Metadata>, String> {
    let orientation = helios_vault::capture::ORIENTATION;
    let rows = vault.fields_of(
        ids,
        &[
            RATING,
            REJECTED,
            LABELS,
            TAGS,
            TITLE,
            DESCRIPTION,
            CREATOR,
            COPYRIGHT,
            ROTATION,
            orientation,
        ],
    )?;
    let text = |row: &std::collections::BTreeMap<String, Value>, name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let words = |row: &std::collections::BTreeMap<String, Value>, name: &str| -> Vec<String> {
        row.get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    Ok(rows
        .iter()
        .map(|row| {
            let rejected = row.get(REJECTED).and_then(Value::as_bool) == Some(true);
            let stars = row.get(RATING).and_then(Value::as_i64).unwrap_or(0);
            let turns = helios_vault::rotation::quarter_turns(row.get(ROTATION));
            let exif = row
                .get(orientation)
                .and_then(Value::as_i64)
                .and_then(|o| u8::try_from(o).ok())
                .filter(|o| (1..=8).contains(o));
            Metadata {
                rating: Some(if rejected {
                    -1
                } else {
                    i8::try_from(stars.clamp(0, 5)).unwrap_or(0)
                }),
                labels: words(row, LABELS),
                title: text(row, TITLE),
                description: text(row, DESCRIPTION),
                creator: text(row, CREATOR),
                rights: text(row, COPYRIGHT),
                keywords: words(row, TAGS),
                synonyms: Vec::new(),
                orientation: (exif.is_some() || turns > 0)
                    .then(|| helios_vault::rotation::compose(exif.unwrap_or(1), turns)),
            }
        })
        .collect())
}

/// Writes `text` at `path` whole: aside, then renamed.
fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .ok_or_else(|| format!("{}: no file name", path.display()))?;
    let mut part = name.to_os_string();
    part.push(".helios-part");
    let aside = path.with_file_name(part);
    std::fs::write(&aside, text)
        .and_then(|()| std::fs::rename(&aside, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&aside);
            format!("{}: {e}", path.display())
        })
}

/// Writes one sidecar: its outcome and why.
fn write_one<S: Store>(
    vault: &Vault<S>,
    file: &File,
    meta: &Metadata,
) -> Result<(Outcome, Option<String>), String> {
    if !file.photo.exists() {
        return Ok((Outcome::Missing, None));
    }
    let existing = match std::fs::read(&file.path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Ok((
                Outcome::Failed,
                Some(format!("{}: {e}", file.path.display())),
            ));
        }
    };
    let text = match &existing {
        Some(bytes) => {
            let theirs = ContentHash::of(bytes).to_string();
            let ours = written_hash(vault, &file.path)?;
            if !file.overwrite && ours.as_ref().is_some_and(|h| *h != theirs) {
                return Ok((
                    Outcome::Conflict,
                    Some("changed outside Helios since the last save".into()),
                ));
            }
            match std::str::from_utf8(bytes) {
                Ok(t) => t.to_string(),
                Err(_) => return Ok((Outcome::Failed, Some("not UTF-8 text".into()))),
            }
        }
        None => metadata::empty(
            &file
                .photo
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
    };
    let merged = match metadata::merge(&text, meta) {
        Ok(m) => m,
        Err(e) => return Ok((Outcome::Failed, Some(e))),
    };
    if existing.as_deref() != Some(merged.as_bytes())
        && let Err(e) = write_whole(&file.path, &merged)
    {
        return Ok((Outcome::Failed, Some(e)));
    }
    let doc = serde_json::json!({
        "path": file.path,
        "hash": ContentHash::of(merged.as_bytes()).to_string(),
    });
    vault.set_library_document(HASHES, &hash_key(&file.path), Some(&doc))?;
    Ok((Outcome::Written, None))
}

/// Works the job `id`: each pending or failed sidecar written, its
/// outcome recorded as it goes; each conflict marks its photo changed
/// outside Helios. Announced on `jobs` as a job of [`KIND`].
///
/// # Errors
/// No such job, or the vault cannot be read or written.
pub fn work<S: Store>(
    vault: &Vault<S>,
    id: &str,
    jobs: Option<&Jobs>,
    now: u64,
) -> Result<Job, String> {
    let mut job = get(vault, id)?.ok_or_else(|| format!("no sidecar job {id}"))?;
    let todo: Vec<usize> = (0..job.files.len())
        .filter(|&i| matches!(job.files[i].outcome, Outcome::Pending | Outcome::Failed))
        .collect();
    let total = todo.len() as u64;
    let report = jobs.map(|j| {
        j.start(
            Start::new(id, &format!("Save metadata to {total} files"), KIND)
                .total(total)
                .images(job.images.iter().cloned())
                .not_cancellable(),
        )
    });
    let mut failed = 0;
    for (done, &i) in todo.iter().enumerate() {
        if let Some(r) = &report {
            r.progress(
                Progress::new()
                    .counts(done as u64, total)
                    .item(&job.files[i].path.to_string_lossy())
                    .failed(failed),
            );
        }
        let image = ImageId::from_hex(&job.files[i].image)?;
        let meta = metadata_of(vault, &[image])?.pop().unwrap_or_default();
        let (outcome, reason) = write_one(vault, &job.files[i], &meta)?;
        match outcome {
            Outcome::Failed => {
                failed += 1;
                if let Some(r) = &report {
                    r.item_failed(
                        &job.files[i].path.to_string_lossy(),
                        reason.as_deref().unwrap_or(""),
                    );
                }
            }
            Outcome::Conflict => vault.mark_changed_outside(&image, now)?,
            _ => {}
        }
        let file = &mut job.files[i];
        file.outcome = outcome;
        file.reason = reason;
        if outcome == Outcome::Written {
            file.overwrite = false;
        }
        // Each outcome kept as it comes: a job stopped here resumes
        // after it.
        save(vault, &job)?;
    }
    job.done = job.count(Outcome::Pending) == 0 && job.count(Outcome::Failed) == 0;
    save(vault, &job)?;
    if let Some(r) = report {
        r.progress(Progress::new().counts(total, total).failed(failed));
        r.log(format!(
            "metadata saved to {} files, {} changed outside Helios, {} refused, {} failed",
            job.count(Outcome::Written),
            job.count(Outcome::Conflict),
            job.count(Outcome::Refused),
            job.count(Outcome::Failed)
        ));
        r.finished();
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use helios_vault::fields::Command;
    use helios_vault::rotation::Turn;
    use helios_vault_sqlite::SqliteStore;
    use serde_json::json;

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-sidecars-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A vault with one photo at `dir/a.jpg`, marked.
    fn marked(dir: &Path) -> (Vault<SqliteStore>, ImageId, PathBuf) {
        let vault = Vault::new(SqliteStore::open(&dir.join("v.db")).unwrap());
        let photo = dir.join("a.jpg");
        std::fs::write(&photo, b"jpeg").unwrap();
        let id = vault.import_file(&photo, 1).unwrap();
        vault
            .apply(
                &[
                    Command::set(id, RATING, json!(4)),
                    Command::add(id, LABELS, "green"),
                    Command::set(id, TAGS, json!(["Animals|Dog"])),
                    Command::set(id, TITLE, json!("Rex")),
                ],
                "user",
                None,
                2,
            )
            .unwrap();
        vault.rotate(&[id], Turn::Right, "user", 3).unwrap();
        (vault, id, photo)
    }

    #[test]
    fn the_marks_are_written_beside_the_photo_and_read_back() {
        let dir = temp("write");
        let (vault, id, photo) = marked(&dir);
        let job = start(&vault, &[id], &[], "user", 10).unwrap();
        assert_eq!(job.count(Outcome::Pending), 1);
        assert!(!sidecar_of(&photo).exists(), "nothing written by planning");
        let job = work(&vault, &job.id, None, 11).unwrap();
        assert!(job.done);
        assert_eq!(job.count(Outcome::Written), 1);
        let path = dir.join("a.jpg.xmp");
        let back = metadata::read(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.rating, Some(4));
        assert_eq!(back.labels, ["green"]);
        assert_eq!(back.keywords, ["Animals|Dog"]);
        assert_eq!(back.title.as_deref(), Some("Rex"));
        assert_eq!(back.orientation, Some(6), "a quarter turn right");
        assert_eq!(get(&vault, &job.id).unwrap().unwrap(), job);
        // Saved again, the file stays as it is.
        let again = start(&vault, &[id], &[], "user", 12).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            work(&vault, &again.id, None, 13)
                .unwrap()
                .count(Outcome::Written),
            1
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn darktable_s_sidecar_is_merged_not_replaced() {
        let dir = temp("merge");
        let (vault, id, photo) = marked(&dir);
        let theirs = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    xmlns:darktable=\"http://darktable.sf.net/\"\n   xmp:Rating=\"1\"\n   darktable:history_end=\"0\">\n   <darktable:history>\n    <rdf:Seq/>\n   </darktable:history>\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n";
        std::fs::write(sidecar_of(&photo), theirs).unwrap();
        let job = start(&vault, &[id], &[], "user", 10).unwrap();
        work(&vault, &job.id, None, 11).unwrap();
        let written = std::fs::read_to_string(sidecar_of(&photo)).unwrap();
        assert!(
            written.contains("   darktable:history_end=\"0\""),
            "{written}"
        );
        assert!(
            written.contains("   <darktable:history>\n    <rdf:Seq/>\n   </darktable:history>")
        );
        assert_eq!(metadata::read(&written).unwrap().rating, Some(4));
    }

    #[test]
    fn a_sidecar_changed_outside_is_held_marked_then_overwritten_when_asked() {
        let dir = temp("conflict");
        let (vault, id, photo) = marked(&dir);
        let job = start(&vault, &[id], &[], "user", 10).unwrap();
        work(&vault, &job.id, None, 11).unwrap();
        // darktable rates it 2 meanwhile.
        let path = sidecar_of(&photo);
        let theirs = std::fs::read_to_string(&path)
            .unwrap()
            .replace("xmp:Rating=\"4\"", "xmp:Rating=\"2\"");
        std::fs::write(&path, &theirs).unwrap();
        vault
            .apply(&[Command::set(id, RATING, json!(5))], "user", None, 12)
            .unwrap();
        let job = start(&vault, &[id], &[], "user", 13).unwrap();
        let job = work(&vault, &job.id, None, 14).unwrap();
        assert_eq!(job.count(Outcome::Conflict), 1);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            theirs,
            "not overwritten"
        );
        assert_eq!(vault.changed_outside_images().unwrap(), [(id, 14)]);
        // "Overwrite": written, the Library's rating in it.
        overwrite(&vault, &job.id).unwrap();
        let job = work(&vault, &job.id, None, 15).unwrap();
        assert_eq!(job.count(Outcome::Written), 1);
        let back = metadata::read(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.rating, Some(5));
    }

    #[test]
    fn a_missing_photo_and_a_job_resumed() {
        let dir = temp("resume");
        let (vault, id, photo) = marked(&dir);
        let job = start(&vault, &[id], &[], "user", 10).unwrap();
        std::fs::remove_file(&photo).unwrap();
        let job = work(&vault, &job.id, None, 11).unwrap();
        assert_eq!(job.count(Outcome::Missing), 1);
        assert!(!sidecar_of(&photo).exists());
        // A job stopped before its files: resumed by id, from its journal.
        std::fs::write(&photo, b"jpeg").unwrap();
        let job = start(&vault, &[id], &[], "user", 12).unwrap();
        assert_eq!(list(&vault).unwrap()[0].id, job.id);
        assert_eq!(
            work(&vault, &job.id, None, 13)
                .unwrap()
                .count(Outcome::Written),
            1
        );
    }

    #[test]
    fn a_rejected_photo_is_minus_one() {
        let dir = temp("rejected");
        let (vault, id, _) = marked(&dir);
        vault
            .apply(&[Command::set(id, REJECTED, json!(true))], "user", None, 4)
            .unwrap();
        assert_eq!(metadata_of(&vault, &[id]).unwrap()[0].rating, Some(-1));
    }
}
