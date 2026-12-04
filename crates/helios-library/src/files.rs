//! Rename, Move to Folder and Find Missing Folder
//! (`docs/design/library.md`, L15, choice L-C8): the only ways Helios
//! moves a photo's files on disk (§7: virtual folders never move a file).
//!
//! - **Rename** names each photo by a pattern of the import's
//!   ([`crate::rename::Pattern`]), its extension kept; **Move** puts its
//!   files in a folder. Every file of the photo goes (the master and its
//!   attached files, so a RAW+JPEG pair stays together), and each file's
//!   sidecars go with it: darktable's `photo.ext.xmp` and its duplicates'
//!   `photo_NN.ext.xmp` ([`helios_xmp::files`]). The hash Helios kept of
//!   a sidecar it wrote follows the sidecar ([`crate::sidecars::moved`]).
//! - **Planned first.** [`plan`] answers every step (`from` → `to`) and
//!   its collisions: a name another step or an existing file already
//!   holds. [`start`] refuses a plan with a collision before anything
//!   moves: no silent `-2`.
//! - **Journaled.** [`start`] keeps the plan as a library document
//!   (`files/<job>`) before any file moves; [`work`] records each outcome
//!   as it goes, so a job stopped half way resumes where it stopped. A
//!   step whose file is already at its new place (moved before the stop,
//!   not yet recorded) is finished, not failed.
//! - **Undone** by the reverse job ([`reverse`]): each moved file goes
//!   back; one whose old place has since been taken fails with the
//!   reason, the others still go back.
//! - **Refusals.** A memory card, a volume not plugged in, and a copy held
//!   by another node (its volume is that node's) are refused, each with
//!   its reason: a node's copies are renamed by that node.
//! - **Find Missing Folder** ([`relink`]): the locations under a folder
//!   gone missing are pointed at its new place in one step (path prefix
//!   swapped, each file checked by size); the files not found there fall
//!   back to [`helios_vault::Vault::repair`] by content.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use helios_core::jobs::{Jobs, Progress, Start};
use helios_storage::{Role, Volume, registry};
use helios_vault::{ImageId, Location, Presence, Store, Vault};
use serde::{Deserialize, Serialize};

use crate::rename::{Naming, Pattern};
use crate::signals::Signals;

/// The library documents' namespace of the jobs.
pub const NS: &str = "files";

/// The kind of a file job on the bus.
pub const KIND: &str = "files";

/// The jobs' ids in this process, after their time.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What a job does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
pub enum Action {
    /// Each photo named by `pattern` ([`Pattern`]).
    Rename { pattern: String },
    /// Each photo's files put in `folder`.
    Move { folder: PathBuf },
    /// The job `of` undone.
    Undo { of: String },
}

/// What became of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Not moved yet.
    Pending,
    /// At its new place, its sidecars with it.
    Done,
    /// Never moved: a card, a volume not plugged in, another node's copy.
    Refused,
    /// Tried and failed; tried again when the job is resumed.
    Failed,
    /// The file is not there.
    Missing,
    /// Its new name is taken (in a plan only: a job holds none).
    Collision,
}

/// A sidecar moving with its file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// One file of a job: a copy of a photo's file, here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// The file's image (hex id).
    pub image: String,
    pub from: PathBuf,
    pub to: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidecars: Vec<Sidecar>,
    pub outcome: Outcome,
    /// Why it was refused, failed or collides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A file job, as its document keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    /// When it was asked (seconds since the epoch).
    pub at: u64,
    pub by: String,
    #[serde(flatten)]
    pub action: Action,
    /// The photos asked (hex ids).
    pub images: Vec<String>,
    pub steps: Vec<Step>,
    /// No step left pending or failed.
    #[serde(default)]
    pub done: bool,
}

impl Job {
    /// How many steps have `outcome`.
    pub fn count(&self, outcome: Outcome) -> usize {
        self.steps.iter().filter(|s| s.outcome == outcome).count()
    }
}

/// Why a copy at `location` is not moved: a card, not plugged in, or
/// another node's.
fn refusal(location: &Location, volumes: &[Volume]) -> Option<String> {
    if location.is_remote() {
        // A node's copy (`helios-node:<vault>/…`): that node renames
        // its own files, Helios never reaches over to move them.
        return Some("held by another node: rename or move it there".into());
    }
    let volume = location
        .volume
        .as_ref()
        .and_then(|v| volumes.iter().find(|x| &x.id == v))
        .or_else(|| registry::holding(volumes, &location.path));
    if let Some(v) = volume {
        if v.is_card() || v.has_dcim || v.roles.contains(&Role::Ingest) {
            return Some(format!(
                "{} is a memory card: Helios never changes a card",
                v.name
            ));
        }
        if v.mount.is_none()
            && let Some(node) = &v.node
        {
            return Some(format!("held by {node}: rename or move it there"));
        }
    }
    (location.presence == Presence::Offline).then(|| {
        format!(
            "{} is not plugged in",
            volume.map_or("its volume", |v| v.name.as_str())
        )
    })
}

fn file_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{}: not a file name", path.display()))
}

/// The name a sidecar of `from` takes when `from` becomes `to`: the
/// image's name in it (as darktable writes it, `IMG.CR2.xmp`, or a
/// duplicate's `IMG_01.CR2.xmp`) changed to the new one.
pub fn sidecar_name(sidecar: &str, from: &str, to: &str) -> String {
    if let Some(rest) = sidecar.strip_prefix(from) {
        return format!("{to}{rest}");
    }
    // A case variant of the name (`IMG.cr2.XMP` for `IMG.CR2`).
    if sidecar.len() >= from.len()
        && sidecar.is_char_boundary(from.len())
        && sidecar[..from.len()].eq_ignore_ascii_case(from)
    {
        return format!("{to}{}", &sidecar[from.len()..]);
    }
    // A duplicate's: `stem_NN.ext.xmp`.
    let (from_stem, to_stem) = (stem(from), stem(to));
    if let Some(rest) = sidecar.strip_prefix(from_stem) {
        return format!("{to_stem}{rest}");
    }
    sidecar.to_string()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, e)| e)
}

/// The sidecars of the file at `from`, each with its place once `from`
/// is at `to`.
fn sidecars(from: &Path, to: &Path) -> Result<Vec<Sidecar>, String> {
    let (old, new) = (file_name(from)?, file_name(to)?);
    let dir = to.parent().unwrap_or(Path::new("."));
    let found = if from.parent().is_some_and(Path::is_dir) {
        helios_xmp::files::sidecars_of(from)?
    } else {
        Vec::new()
    };
    found
        .into_iter()
        .map(|s| {
            let name = file_name(&s.path)?;
            Ok(Sidecar {
                to: dir.join(sidecar_name(name, old, new)),
                from: s.path,
            })
        })
        .collect()
}

/// The new name of each photo by `pattern`, without its extension, in
/// the order of `images` (the sequence counts from 1 in that order).
fn names<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    pattern: &Pattern,
) -> Result<Vec<String>, String> {
    let captures = vault.captures_of(images)?;
    let mut out = Vec::new();
    for (seq, (id, capture)) in images.iter().zip(captures).enumerate() {
        let master = vault.locations(id)?.into_iter().next();
        let original = master
            .as_ref()
            .and_then(|l| l.path.file_name())
            .and_then(|n| n.to_str())
            .map(|n| stem(n).to_string())
            .unwrap_or_default();
        let signals = Signals {
            taken: capture.as_ref().and_then(|c| c.captured),
            maker: capture.as_ref().and_then(|c| c.make.clone()),
            model: capture.as_ref().and_then(|c| c.model.clone()),
            frame: master
                .as_ref()
                .and_then(|l| crate::signals::name_frame(&l.path)),
            ..Signals::default()
        };
        out.push(pattern.name(&Naming {
            stem: &original,
            signals: &signals,
            seq: seq as u64 + 1,
        }));
    }
    Ok(out)
}

/// Every step of `action` over `images`: each copy here of each of the
/// photos' files, pending unless refused, missing or colliding. `volumes`:
/// the volumes known, those plugged in with their mount point.
///
/// # Errors
/// A bad pattern, an undo (see [`reverse`]), or the vault's.
pub fn plan<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    action: &Action,
    volumes: &[Volume],
) -> Result<Vec<Step>, String> {
    let named = match action {
        Action::Rename { pattern } => Some(names(vault, images, &Pattern::parse(pattern)?)?),
        Action::Move { .. } => None,
        Action::Undo { .. } => return Err("an undo is planned from its job".into()),
    };
    let mut steps = Vec::new();
    for (i, photo) in images.iter().enumerate() {
        for file in vault.files(photo)? {
            for loc in vault.locations(&file.image)? {
                let old = file_name(&loc.path)?;
                let to = match (action, &named) {
                    (Action::Move { folder }, _) => folder.join(old),
                    (_, Some(n)) => loc
                        .path
                        .with_file_name(format!("{}.{}", n[i], extension(old))),
                    _ => unreachable!("planned above"),
                };
                let mut step = Step {
                    image: file.image.hex(),
                    sidecars: Vec::new(),
                    from: loc.path.clone(),
                    to,
                    outcome: Outcome::Pending,
                    reason: None,
                };
                if let Some(why) = refusal(&loc, volumes) {
                    step.outcome = Outcome::Refused;
                    step.reason = Some(why);
                } else if loc.presence == Presence::Missing || !loc.path.exists() {
                    step.outcome = Outcome::Missing;
                } else if step.from != step.to {
                    step.sidecars = sidecars(&step.from, &step.to)?;
                }
                steps.push(step);
            }
        }
    }
    collisions(&mut steps);
    Ok(steps)
}

/// Marks the steps whose new place (or a sidecar's) is taken: by a file
/// on disk that is not moving away, or by another step.
fn collisions(steps: &mut [Step]) {
    let leaving: BTreeSet<PathBuf> = steps
        .iter()
        .filter(|s| s.outcome == Outcome::Pending)
        .flat_map(|s| {
            std::iter::once(s.from.clone()).chain(s.sidecars.iter().map(|c| c.from.clone()))
        })
        .collect();
    let mut claimed: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for s in steps.iter() {
        if s.outcome != Outcome::Pending || s.from == s.to {
            continue;
        }
        for to in std::iter::once(&s.to).chain(s.sidecars.iter().map(|c| &c.to)) {
            *claimed.entry(to.clone()).or_default() += 1;
        }
    }
    for s in steps.iter_mut() {
        if s.outcome != Outcome::Pending || s.from == s.to {
            continue;
        }
        let taken = std::iter::once(&s.to)
            .chain(s.sidecars.iter().map(|c| &c.to))
            .find(|to| claimed[*to] > 1 || (to.exists() && !leaving.contains(*to)));
        if let Some(to) = taken {
            let reason = if claimed[to] > 1 {
                format!("{} is the new name of another file", to.display())
            } else {
                format!("{} already exists", to.display())
            };
            s.outcome = Outcome::Collision;
            s.reason = Some(reason);
        }
    }
}

fn save<S: Store>(vault: &Vault<S>, job: &Job) -> Result<(), String> {
    let doc = serde_json::to_value(job).map_err(|e| e.to_string())?;
    vault.set_library_document(NS, &job.id, Some(&doc))
}

fn new_id(now: u64) -> String {
    format!("files-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn refuse_collisions(steps: &[Step]) -> Result<(), String> {
    let colliding: Vec<String> = steps
        .iter()
        .filter(|s| s.outcome == Outcome::Collision)
        .filter_map(|s| s.reason.clone())
        .collect();
    if colliding.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} name collisions, nothing moved: {}",
            colliding.len(),
            colliding.join("; ")
        ))
    }
}

/// Plans a job of `action` over `images` and keeps it, nothing moved
/// yet. A move's folder is made when it is not there.
///
/// # Errors
/// No photo, a name collision, or the vault's.
pub fn start<S: Store>(
    vault: &Vault<S>,
    images: &[ImageId],
    action: Action,
    volumes: &[Volume],
    by: &str,
    now: u64,
) -> Result<Job, String> {
    if images.is_empty() {
        return Err("no photo to rename or move".into());
    }
    if let Action::Move { folder } = &action {
        if !folder.is_absolute() {
            return Err(format!("{}: not a full path", folder.display()));
        }
        let here = Location::seen(folder.join("x"), 0, 0, now);
        if let Some(why) = refusal(&here, volumes) {
            return Err(why);
        }
    }
    let steps = plan(vault, images, &action, volumes)?;
    refuse_collisions(&steps)?;
    let job = Job {
        id: new_id(now),
        at: now,
        by: by.into(),
        action,
        images: images.iter().map(ImageId::hex).collect(),
        steps,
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
        .map(|d| serde_json::from_value(d).map_err(|e| format!("file job {id}: {e}")))
        .transpose()
}

/// Every job kept, the oldest first.
///
/// # Errors
/// The vault cannot be read.
pub fn list<S: Store>(vault: &Vault<S>) -> Result<Vec<Job>, String> {
    let mut jobs: Vec<Job> = vault
        .library_documents(NS)?
        .into_iter()
        .filter_map(|(_, d)| serde_json::from_value(d).ok())
        .collect();
    jobs.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    Ok(jobs)
}

/// The jobs left unfinished (stopped half way, or with failed steps).
///
/// # Errors
/// The vault cannot be read.
pub fn unfinished<S: Store>(vault: &Vault<S>) -> Result<Vec<Job>, String> {
    Ok(list(vault)?.into_iter().filter(|j| !j.done).collect())
}

/// The reverse of the job `of`, kept: each file it moved goes back, its
/// sidecars with it. A step whose old place has since been taken is
/// failed with the reason; the others still go back.
///
/// # Errors
/// No such job, nothing it moved, or the vault's.
pub fn reverse<S: Store>(vault: &Vault<S>, of: &str, by: &str, now: u64) -> Result<Job, String> {
    let job = get(vault, of)?.ok_or_else(|| format!("no file job {of}"))?;
    let steps: Vec<Step> = job
        .steps
        .iter()
        .filter(|s| s.outcome == Outcome::Done)
        .map(|s| Step {
            image: s.image.clone(),
            from: s.to.clone(),
            to: s.from.clone(),
            sidecars: s
                .sidecars
                .iter()
                .map(|c| Sidecar {
                    from: c.to.clone(),
                    to: c.from.clone(),
                })
                .collect(),
            outcome: Outcome::Pending,
            reason: None,
        })
        .collect();
    if steps.is_empty() {
        return Err(format!("file job {of} moved nothing"));
    }
    let undo = Job {
        id: new_id(now),
        at: now,
        by: by.into(),
        action: Action::Undo { of: of.into() },
        images: job.images,
        steps,
        done: false,
    };
    save(vault, &undo)?;
    Ok(undo)
}

/// How a file is copied to another disk: [`std_copy`], or in tests a
/// copy that goes wrong.
type Copy = fn(&Path, &Path) -> Result<(), String>;

/// The plain copy of a file.
fn std_copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
}

/// The size and content hash (blake3, streamed) of a file.
fn fingerprint(path: &Path) -> Result<(u64, blake3::Hash), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let size =
        std::io::copy(&mut file, &mut hasher).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((size, hasher.finalize()))
}

/// Whether two files hold the same bytes (size, then content hash).
fn same_content(a: &Path, b: &Path) -> Result<bool, String> {
    Ok(fingerprint(a)? == fingerprint(b)?)
}

/// Moves `from` to another disk: copied to a temporary name beside `to`,
/// synced, checked against the original (size and content hash), renamed
/// into place, and only then the original deleted. A copy that does not
/// match is removed and the original kept: the step fails, never loses
/// the file.
fn copy_across(from: &Path, to: &Path, copy: Copy) -> Result<(), String> {
    let name = to
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let part = to.with_file_name(format!(".{name}.helios-part"));
    let _ = std::fs::remove_file(&part);
    let checked = (|| {
        copy(from, &part)?;
        std::fs::File::open(&part)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("{}: {e}", part.display()))?;
        if !same_content(from, &part)? {
            return Err(format!(
                "the copy of {} to {} does not match the original: the original is kept",
                from.display(),
                to.display()
            ));
        }
        if to.exists() {
            return Err(format!("{} already exists", to.display()));
        }
        std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
    })();
    if let Err(e) = checked {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Some(dir) = to.parent()
        && let Ok(d) = std::fs::File::open(dir)
    {
        // The new name made durable before the original goes.
        let _ = d.sync_all();
    }
    std::fs::remove_file(from).map_err(|e| format!("{}: {e}", from.display()))
}

/// Moves one file: renamed on the same disk, else (another disk, or
/// `across` given) copied and checked first ([`copy_across`]). Refuses
/// a taken place.
fn move_file(from: &Path, to: &Path, across: Option<Copy>) -> Result<(), String> {
    if to.exists() {
        return Err(format!("{} already exists", to.display()));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    match across {
        Some(copy) => copy_across(from, to, copy),
        None if std::fs::rename(from, to).is_ok() => Ok(()),
        None => copy_across(from, to, std_copy),
    }
}

/// Moves a step's file and sidecars. A file already at its new place
/// (moved before a stop) counts as moved; one at both places (stopped
/// between the copy and the delete) has its original deleted once the
/// two are the same bytes.
fn move_step(step: &Step, across: Option<Copy>) -> Result<(), String> {
    let pairs = std::iter::once((&step.from, &step.to))
        .chain(step.sidecars.iter().map(|c| (&c.from, &c.to)));
    for (from, to) in pairs {
        if to.exists() && !from.exists() {
            continue;
        }
        if to.exists() && from.exists() && step.from != step.to && same_content(from, to)? {
            std::fs::remove_file(from).map_err(|e| format!("{}: {e}", from.display()))?;
            continue;
        }
        move_file(from, to, across)?;
    }
    Ok(())
}

/// The location of `image` at `step.from`, moved to `step.to`: its path,
/// and its volume and path inside it again.
fn relocated(old: &Location, to: &Path, volumes: &[Volume], now: u64) -> Result<Location, String> {
    let (size, modified) = stat(to)?;
    let mut loc = Location::seen(to.to_path_buf(), size, modified, now);
    loc.size = old.size.max(size);
    if let Some(v) = registry::holding(volumes, to)
        && let Some(mount) = &v.mount
        && let Ok(rel) = to.strip_prefix(mount)
    {
        loc.volume = Some(v.id.clone());
        loc.rel_path = Some(rel.to_path_buf());
    }
    Ok(loc)
}

fn stat(path: &Path) -> Result<(u64, u64), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// Works the job `id`: each pending or failed step moved, its sidecars
/// with it, its location and its sidecars' kept hashes updated, its
/// outcome recorded as it goes. Announced on `jobs` as a job of [`KIND`].
///
/// # Errors
/// No such job, or the vault cannot be read or written.
pub fn work<S: Store>(
    vault: &Vault<S>,
    id: &str,
    volumes: &[Volume],
    jobs: Option<&Jobs>,
    now: u64,
) -> Result<Job, String> {
    work_with(vault, id, volumes, jobs, now, None)
}

/// [`work`], every file copied by `across` as to another disk when given.
fn work_with<S: Store>(
    vault: &Vault<S>,
    id: &str,
    volumes: &[Volume],
    jobs: Option<&Jobs>,
    now: u64,
    across: Option<Copy>,
) -> Result<Job, String> {
    let mut job = get(vault, id)?.ok_or_else(|| format!("no file job {id}"))?;
    let todo: Vec<usize> = (0..job.steps.len())
        .filter(|&i| matches!(job.steps[i].outcome, Outcome::Pending | Outcome::Failed))
        .collect();
    let total = todo.len() as u64;
    let what = match &job.action {
        Action::Rename { .. } => format!("Rename {total} files"),
        Action::Move { folder } => format!("Move {total} files to {}", folder.display()),
        Action::Undo { .. } => format!("Put {total} files back"),
    };
    let report = jobs.map(|j| {
        j.start(
            Start::new(id, &what, KIND)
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
                    .item(&job.steps[i].from.to_string_lossy())
                    .failed(failed),
            );
        }
        let step = job.steps[i].clone();
        let image = ImageId::from_hex(&step.image)?;
        let outcome = match move_step(&step, across) {
            Ok(()) => {
                let old = vault
                    .locations(&image)?
                    .into_iter()
                    .find(|l| l.path == step.from || l.path == step.to)
                    .unwrap_or_else(|| Location::seen(step.from.clone(), 0, 0, now));
                let loc = relocated(&old, &step.to, volumes, now)?;
                vault.update_locations(&[(image, old.path.clone(), loc)])?;
                for c in &step.sidecars {
                    crate::sidecars::moved(vault, &c.from, &c.to)?;
                }
                (Outcome::Done, None)
            }
            Err(e) => {
                failed += 1;
                if let Some(r) = &report {
                    r.item_failed(&step.from.to_string_lossy(), &e);
                }
                (Outcome::Failed, Some(e))
            }
        };
        let s = &mut job.steps[i];
        (s.outcome, s.reason) = outcome;
        // Each outcome kept as it comes: a job stopped here resumes
        // after it.
        save(vault, &job)?;
    }
    job.done = job.count(Outcome::Pending) == 0 && job.count(Outcome::Failed) == 0;
    save(vault, &job)?;
    if let Some(r) = report {
        r.progress(Progress::new().counts(total, total).failed(failed));
        r.log(format!(
            "{} files moved, {} refused, {} missing, {} failed",
            job.count(Outcome::Done),
            job.count(Outcome::Refused),
            job.count(Outcome::Missing),
            job.count(Outcome::Failed)
        ));
        r.finished();
    }
    Ok(job)
}

/// What Find Missing Folder did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Relinked {
    /// Files found under the new folder by their path.
    pub found: u64,
    /// Files found elsewhere under it by their content.
    pub by_content: u64,
    /// Files still missing.
    pub missing: u64,
}

/// Find Missing Folder: every location under `from` whose file is gone is
/// pointed at the same path under `to` when a file of its size is there
/// (one step, announced as locations changed); the images still missing
/// are then looked for under `to` by content ([`Vault::repair`]).
///
/// # Errors
/// `to` is not a folder, or the vault's.
pub fn relink<S: Store>(
    vault: &Vault<S>,
    from: &Path,
    to: &Path,
    volumes: &[Volume],
    now: u64,
) -> Result<Relinked, String> {
    if !to.is_dir() {
        return Err(format!("{} is not a folder", to.display()));
    }
    let mut updates = Vec::new();
    let mut missing = 0u64;
    for (id, loc) in vault.all_locations()? {
        // A copy at hand is only skipped while its file is there: a folder
        // moved outside Helios is missing before any scan says so.
        if loc.presence == Presence::Offline
            || loc.is_remote()
            || (loc.present() && loc.path.exists())
        {
            continue;
        }
        let Ok(rel) = loc.path.strip_prefix(from) else {
            continue;
        };
        let at = to.join(rel);
        match stat(&at) {
            Ok((size, _)) if size == loc.size => {
                let new = relocated(&loc, &at, volumes, now)?;
                updates.push((id, loc.path.clone(), new));
            }
            _ => missing += 1,
        }
    }
    let found = updates.len() as u64;
    vault.update_locations(&updates)?;
    let mut by_content = 0;
    if missing > 0 {
        let repaired = vault.repair(&[to], now)?;
        by_content = repaired.relinked;
        missing = missing.saturating_sub(by_content);
    }
    Ok(Relinked {
        found,
        by_content,
        missing,
    })
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
