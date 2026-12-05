//! The link the Storage page reads and writes through ([`StorageLink`]),
//! and [`NodeStorage`], the link over the desktop's node and the
//! machine's volumes, read and written off the frame.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

use helios_core::jobs::{Jobs, Progress, Report, Start};
use helios_inspect::client::Client;
use helios_library::import::Card;
use helios_shell::handback::{Handback, Wakes};
use helios_storage::strategy::{BackupStatus, Strategy};
use helios_storage::{Volume, VolumeId, Volumes, registry};
use serde_json::{Value, json};

/// What the Storage page reads and writes.
pub trait StorageLink: Send + Sync {
    /// Every volume known: those mounted now (with their mount point and
    /// fresh free space), then the others, offline.
    fn volumes(&self) -> Result<Vec<Volume>, String>;
    /// How many copies of photos the library holds on each volume.
    fn photos(&self) -> Result<HashMap<VolumeId, usize>, String>;
    /// Saves what the user set (name, roles, off site, RAID).
    fn save(&self, volume: &Volume) -> Result<Volume, String>;
    /// Writes the identity file on a mounted volume (the user asked).
    fn mark(&self, volume: &Volume) -> Result<Volume, String>;
    /// The library's backup strategy; `None` when there is none.
    fn strategy(&self) -> Result<Option<Strategy>, String> {
        Ok(None)
    }
    /// Keeps (or with `None` removes) the library's backup strategy.
    fn set_strategy(&self, _strategy: Option<&Strategy>) -> Result<(), String> {
        Err("no backup strategy here".into())
    }
    /// Every image's backup status against the library's strategy, by id
    /// (`helios_storage::strategy::statuses`): one read for the whole
    /// Library.
    fn statuses(&self) -> Result<HashMap<String, BackupStatus>, String> {
        Ok(HashMap::new())
    }
    /// Whether a card an import read is safe to format now
    /// (`helios_library::import::card_safety`, from its files and their
    /// images).
    fn card_safety(&self, card: &Card) -> Result<Card, String> {
        Ok(card.clone())
    }
    /// Reads everything again, off the caller's thread when the link
    /// reads through a node; [`StorageLink::seq`] moves once it is read.
    fn refresh(&self) {}
    /// Moves each time what the link answers changed: the shell shows it
    /// again at its next frame.
    fn seq(&self) -> u64 {
        0
    }
    /// The other nodes the library knows, as `nodes.list` answers them
    /// (offline ones included).
    fn nodes(&self) -> Result<Vec<Value>, String> {
        Ok(Vec::new())
    }
    /// This computer's own, as `nodes.list` answers it (`self`: its
    /// version and status record); `None` from a node older than it.
    fn this_node(&self) -> Option<Value> {
        None
    }
    /// Reaches the known node `id` now (`nodes.ping`), off the caller's
    /// thread: [`StorageLink::nodes`] shows what it answered once read
    /// again.
    fn ping(&self, _id: &str) -> Result<(), String> {
        Err("no node here to reach another from".into())
    }
    /// Adds the node the enrolment file at `enrol` names (`name`, for
    /// what is said meanwhile), off the caller's thread: [`StorageLink::added`]
    /// says how it ended.
    fn add_node(&self, _enrol: &std::path::Path, _name: &str) -> Result<(), String> {
        Err("no node here to add another to".into())
    }
    /// How the last add ended, or that it runs.
    fn added(&self) -> Option<Added> {
        None
    }
    /// Finishes the add of the node `id` that enrolled and did not join
    /// all the way ([`Added::Unfinished`]): its steps after the enrolment
    /// run again, off the caller's thread, with no new enrolment file.
    fn resume_add(&self, _id: &str) -> Result<(), String> {
        Err("no node here to finish adding".into())
    }
    /// What the link's thread hands its reads back through: the interface
    /// gives it the wake each read landing calls (`None`: the link reads
    /// on the caller's thread, nothing to wake).
    fn handback(&self) -> Option<&dyn Wakes> {
        None
    }
    /// The jobs the link's long work reports on (the jobs centre): an add
    /// of a node, step by step.
    fn set_jobs(&self, _jobs: Jobs) {}
    /// The file the last add left was deleted: no more offered.
    fn forget_left(&self) {}
    /// The library's members, as `nodes.members` answers them: each with
    /// its name, whether it is admitted, who admitted it and when, and
    /// its removal when it was removed.
    fn members(&self) -> Result<Vec<Value>, String> {
        Ok(Vec::new())
    }
    /// Removes the member of vault id `vault_id` from the library
    /// (`nodes.members.remove`: a signed removal record), off the
    /// caller's thread: [`StorageLink::members`] shows it removed once
    /// read again.
    fn remove_member(&self, _vault_id: &str) -> Result<(), String> {
        Err("no node here to remove a member from".into())
    }
}

/// How the last add of a node went.
#[derive(Clone, Debug, PartialEq)]
pub enum Added {
    /// Running its step `step`; `id` is the node's once enrolled.
    Running {
        name: String,
        step: AddStep,
        id: Option<String>,
    },
    /// Added: `nodes.add`'s answer (the node's record, and `file.left`).
    Done { answer: Value },
    /// Refused, with the reason the node or the link gave: nothing was
    /// recorded, a (new) enrolment file is needed.
    Refused { name: String, reason: String },
    /// Enrolled as `id`, then stopped at `step` for `reason`: finished
    /// with [`StorageLink::resume_add`], no new enrolment file.
    Unfinished {
        name: String,
        id: String,
        step: AddStep,
        reason: String,
        /// `nodes.add`'s answer, kept for `file.left`.
        answer: Value,
    },
}

impl Added {
    /// The node being added, or added.
    pub fn name(&self) -> String {
        match self {
            Added::Running { name, .. }
            | Added::Refused { name, .. }
            | Added::Unfinished { name, .. } => name.clone(),
            Added::Done { answer } => answer["name"].as_str().unwrap_or_default().to_string(),
        }
    }
}

/// The steps of adding a node, in order: each with its time limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddStep {
    /// The enrolment file's token handed to the node (`nodes.add`).
    Enrolling,
    /// Both nodes keep the same library.
    Joining,
    /// The first library exchange (`nodes.sync`).
    Exchanging,
    /// The node answers over its link (`nodes.ping`).
    Linking,
}

impl AddStep {
    pub const ALL: [AddStep; 4] = [
        AddStep::Enrolling,
        AddStep::Joining,
        AddStep::Exchanging,
        AddStep::Linking,
    ];

    /// Its id among the job's steps.
    pub fn id(self) -> &'static str {
        match self {
            AddStep::Enrolling => "enrol",
            AddStep::Joining => "join",
            AddStep::Exchanging => "exchange",
            AddStep::Linking => "link",
        }
    }

    /// Its title, in English (the jobs centre's step).
    pub fn title(self) -> &'static str {
        match self {
            AddStep::Enrolling => "Enrolling",
            AddStep::Joining => "Joining the library",
            AddStep::Exchanging => "First exchange",
            AddStep::Linking => "Linked",
        }
    }

    /// How long it may take before it is said failed.
    pub fn within(self) -> Duration {
        match self {
            // Each address the file names is tried in turn, 10 s each.
            AddStep::Enrolling => Duration::from_mins(1),
            AddStep::Joining => Duration::from_secs(15),
            // A library's first exchange carries its records.
            AddStep::Exchanging => Duration::from_mins(3),
            AddStep::Linking => Duration::from_secs(30),
        }
    }
}

/// The link over the desktop's node and the volumes mounted
/// (`library.storage.get` and the `storage.*` commands). The volumes
/// mounted are read on the link's thread too, with the node's answers:
/// asking each for its free space may take seconds (a network drive).
///
/// Nothing here waits for the node on the caller's thread: the reads
/// answer what was last read, and a thread of its own runs the writes in
/// the order made, then reads the volumes, the strategy and the backups
/// again ([`StorageLink::refresh`] asks the same). Each read that comes
/// back moves [`StorageLink::seq`], so the shell shows it at a coming
/// frame.
pub struct NodeStorage {
    /// What a marker names as the library that wrote it.
    library: String,
    node: Weak<Client>,
    cached: Arc<Cached>,
    jobs: Sender<Job>,
}

/// What [`NodeStorage`] last read, and the jobs not yet done.
#[derive(Default)]
struct Cached {
    /// Written by the link's thread, read by the frame: each change wakes
    /// the interface.
    read: Handback<Read>,
    /// The jobs centre an add reports on.
    report: Mutex<Option<Jobs>>,
    /// Each step's time limit, scaled (tests).
    limits: Mutex<Option<Duration>>,
    /// Jobs sent and not yet done, and the condition
    /// [`NodeStorage::settle`] waits on.
    pending: Mutex<usize>,
    done: Condvar,
}

#[derive(Default)]
struct Read {
    known: Vec<Volume>,
    photos: HashMap<VolumeId, usize>,
    strategy: Option<Strategy>,
    statuses: HashMap<String, BackupStatus>,
    /// The volumes mounted on this machine, as last read (their free
    /// space asked of each: slow on a network drive).
    mounted: Vec<Volume>,
    /// The other nodes known (`nodes.list`).
    nodes: Vec<Value>,
    /// This computer's own (`nodes.list`'s `self`).
    me: Option<Value>,
    /// How the last add of a node went.
    added: Option<Added>,
    /// The library's members (`nodes.members`).
    members: Vec<Value>,
    seq: u64,
}

enum Job {
    Read,
    AddNode(std::path::PathBuf, String),
    /// Finishes the add of the node (its id) enrolled already.
    ResumeAdd(String),
    Save(Volume),
    Mark(Volume, String),
    Strategy(Option<Strategy>),
    RemoveMember(String),
    /// Reaches the known node (its id) now.
    Ping(String),
}

impl NodeStorage {
    /// The link over `node`, read once at once (off the caller's thread).
    pub fn new(node: &Arc<Client>, mounted: Arc<dyn Volumes>, library: impl Into<String>) -> Self {
        let (jobs, queue) = std::sync::mpsc::channel();
        let cached = Arc::new(Cached::default());
        let (weak, c, m) = (Arc::downgrade(node), cached.clone(), mounted.clone());
        let spawned = std::thread::Builder::new()
            .name("storage-node".into())
            .spawn(move || work(&weak, &*m, &c, &queue));
        if let Err(e) = spawned {
            log::warn!("storage: no thread to reach the node: {e}");
        }
        let link = Self {
            library: library.into(),
            node: Arc::downgrade(node),
            cached,
            jobs,
        };
        link.send(Job::Read);
        link
    }

    fn send(&self, job: Job) {
        *self
            .cached
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        if self.jobs.send(job).is_err() {
            self.cached.finished(1);
        }
    }

    fn read<R>(&self, read: impl FnOnce(&Read) -> R) -> R {
        self.cached.read.read(read)
    }

    /// Changes what was read, waking the interface.
    fn change<R>(&self, change: impl FnOnce(&mut Read) -> R) -> R {
        self.cached.read.deliver(change)
    }

    /// Every add step's time limit set to `limit` (tests: a slow node).
    pub fn with_step_limit(self, limit: Duration) -> Self {
        *self
            .cached
            .limits
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(limit);
        self
    }

    /// Waits until every job sent is done, `timeout` at most: whether it
    /// was.
    pub fn settle(&self, timeout: std::time::Duration) -> bool {
        let pending = self
            .cached
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (left, _) = self
            .cached
            .done
            .wait_timeout_while(pending, timeout, |n| *n > 0)
            .unwrap_or_else(PoisonError::into_inner);
        *left == 0
    }

    /// Whether a job sent is not done yet.
    pub fn busy(&self) -> bool {
        *self
            .cached
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            > 0
    }
}

impl Cached {
    fn finished(&self, n: usize) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        *pending = pending.saturating_sub(n);
        if *pending == 0 {
            self.done.notify_all();
        }
    }
}

/// The link's thread: each batch of jobs waiting, the writes in order,
/// then one read of all the page shows.
fn work(node: &Weak<Client>, mounted: &dyn Volumes, cached: &Cached, queue: &Receiver<Job>) {
    while let Ok(first) = queue.recv() {
        let batch: Vec<Job> = std::iter::once(first).chain(queue.try_iter()).collect();
        let n = batch.len();
        if let Some(node) = node.upgrade() {
            for job in batch {
                let written = match job {
                    Job::Read => Ok(Value::Null),
                    Job::Save(v) => node.request("storage.volume.save", json!({ "volume": v })),
                    Job::Mark(v, library) => node.request(
                        "storage.volume.mark",
                        json!({ "volume": v, "mount": v.mount, "library": library }),
                    ),
                    Job::Strategy(s) => {
                        node.request("storage.strategy.set", json!({ "strategy": s }))
                    }
                    Job::Ping(id) => node.request("nodes.ping", json!({ "id": id })),
                    Job::RemoveMember(vault_id) => {
                        node.request("nodes.members.remove", json!({ "vault_id": vault_id }))
                    }
                    Job::AddNode(enrol, name) => {
                        add_node(&node, cached, &enrol, &name);
                        Ok(Value::Null)
                    }
                    Job::ResumeAdd(id) => {
                        resume_add(&node, cached, &id);
                        Ok(Value::Null)
                    }
                };
                if let Err(e) = written {
                    log::warn!("storage: {}", e.message);
                }
            }
            match read_all(&node) {
                Ok(mut read) => {
                    read.mounted = mounted.volumes();
                    cached.read.deliver(|kept| {
                        read.seq = kept.seq + 1;
                        read.added = kept.added.take();
                        *kept = read;
                    });
                }
                Err(e) => log::warn!("storage: {e}"),
            }
        }
        cached.finished(n);
    }
}

/// The adds started, for their job ids.
static ADDS: AtomicU64 = AtomicU64::new(1);

/// Asks `method` of the node within `step`'s time limit: its answer, or
/// why not, plainly.
fn ask_within(
    node: &Client,
    cached: &Cached,
    step: AddStep,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let limit = cached
        .limits
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_else(|| step.within());
    match node.call(method, params).wait_timeout(limit) {
        Some(Ok(answer)) => Ok(answer),
        Some(Err(e)) => Err(e.message),
        None => Err(format!(
            "{}: no answer within {} s",
            step.title(),
            limit.as_secs().max(1)
        )),
    }
}

/// The add's job in the jobs centre, with its steps, when the link
/// reports on one.
fn add_job(cached: &Cached, name: &str) -> Option<Report> {
    let jobs = cached
        .report
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let n = ADDS.fetch_add(1, Ordering::Relaxed);
    let start = AddStep::ALL.iter().fold(
        Start::new(&format!("node-add-{n}"), &format!("Add {name}"), "node-add")
            .total(AddStep::ALL.len() as u64)
            .not_cancellable(),
        |start, step| start.step(step.id(), step.title(), 1.0),
    );
    Some(jobs.start(start))
}

/// Says step `step` runs: in the job and on Storage › Nodes.
fn running(cached: &Cached, job: Option<&Report>, name: &str, id: Option<&str>, step: AddStep) {
    if let Some(job) = job {
        let done = AddStep::ALL.iter().position(|s| *s == step).unwrap_or(0) as u64;
        job.progress(
            Progress::new()
                .counts(done, AddStep::ALL.len() as u64)
                .step(step.id()),
        );
    }
    cached.read.deliver(|kept| {
        kept.added = Some(Added::Running {
            name: name.to_string(),
            step,
            id: id.map(String::from),
        });
        kept.seq += 1;
    });
}

/// Adds the node the enrolment file `enrol` names: enrols it, then
/// [`finish_add`]. A refused enrolment records nothing.
fn add_node(node: &Client, cached: &Cached, enrol: &std::path::Path, name: &str) {
    let job = add_job(cached, name);
    running(cached, job.as_ref(), name, None, AddStep::Enrolling);
    let enrolled = ask_within(
        node,
        cached,
        AddStep::Enrolling,
        "nodes.add",
        json!({ "enrol": enrol, "exchange": false }),
    );
    let answer = match enrolled {
        Ok(answer) => answer,
        Err(reason) => {
            log::warn!("storage: {name} not added: {reason}");
            if let Some(job) = &job {
                job.failed(&reason);
            }
            cached.read.deliver(|kept| {
                kept.added = Some(Added::Refused {
                    name: name.to_string(),
                    reason,
                });
                kept.seq += 1;
            });
            return;
        }
    };
    let id = answer["id"].as_str().unwrap_or_default().to_string();
    finish_add(node, cached, job, name, &id, answer);
}

/// Finishes the add of the node `id` that enrolled already (no new
/// enrolment file): the steps after the enrolment, in a new job.
fn resume_add(node: &Client, cached: &Cached, id: &str) {
    let answer = match cached.read.read(|kept| kept.added.clone()) {
        Some(Added::Unfinished {
            id: was, answer, ..
        }) if was == id => answer,
        _ => {
            // A node enrolled earlier, its add not followed here: its record.
            let known = node.request("nodes.list", json!({})).ok().and_then(|l| {
                l["nodes"]
                    .as_array()?
                    .iter()
                    .find(|n| n["id"] == id)
                    .cloned()
            });
            let Some(record) = known else {
                log::warn!("storage: no known node `{id}` to finish adding");
                return;
            };
            record
        }
    };
    let name = answer["name"].as_str().unwrap_or(id).to_string();
    let job = add_job(cached, &name);
    if let Some(job) = &job {
        job.log(format!("{name}: enrolled already, its join finished"));
    }
    finish_add(node, cached, job, &name, id, answer);
}

/// The steps after the enrolment of node `id`: the same library, the
/// first exchange, the link. A step that fails leaves the add
/// [`Added::Unfinished`], with its reason.
fn finish_add(
    node: &Client,
    cached: &Cached,
    job: Option<Report>,
    name: &str,
    id: &str,
    answer: Value,
) {
    let steps = [AddStep::Joining, AddStep::Exchanging, AddStep::Linking];
    for step in steps {
        running(cached, job.as_ref(), name, Some(id), step);
        let done = match step {
            AddStep::Joining => ask_within(node, cached, step, "nodes.library", json!({}))
                .and_then(|own| {
                    let ours = own["library_id"].as_str().unwrap_or_default();
                    let theirs = answer["library_id"].as_str().unwrap_or_default();
                    if theirs.is_empty() || ours == theirs {
                        Ok(())
                    } else {
                        Err(format!(
                            "{name} keeps another library ({theirs}) than this computer ({ours})"
                        ))
                    }
                }),
            AddStep::Exchanging if answer["exchanged"] == true => Ok(()),
            AddStep::Exchanging => {
                ask_within(node, cached, step, "nodes.sync", json!({ "id": id })).map(|_| ())
            }
            AddStep::Linking | AddStep::Enrolling => {
                ask_within(node, cached, step, "nodes.ping", json!({ "id": id })).and_then(|ping| {
                    if ping["state"] == "online" {
                        Ok(())
                    } else {
                        Err(ping["reason"]
                            .as_str()
                            .map_or_else(|| format!("{name} does not answer"), String::from))
                    }
                })
            }
        };
        if let Err(reason) = done {
            log::warn!("storage: {name} enrolled, not linked yet: {reason}");
            if let Some(job) = &job {
                job.failed(&format!("{}: {reason}", step.title()));
            }
            cached.read.deliver(|kept| {
                kept.added = Some(Added::Unfinished {
                    name: name.to_string(),
                    id: id.to_string(),
                    step,
                    reason,
                    answer,
                });
                kept.seq += 1;
            });
            return;
        }
    }
    if let Some(job) = &job {
        job.progress(Progress::new().counts(AddStep::ALL.len() as u64, AddStep::ALL.len() as u64));
        job.finished();
    }
    cached.read.deliver(|kept| {
        kept.added = Some(Added::Done { answer });
        kept.seq += 1;
    });
}

fn from<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// The volumes known, the photos on each, the strategy and the backups,
/// read through `node`.
fn read_all(node: &Client) -> Result<Read, String> {
    let ask = |method: &str| node.request(method, json!({})).map_err(|e| e.message);
    let stored = ask("library.storage.get")?;
    let volumes = ask("storage.volumes")?;
    let statuses = ask("storage.statuses")?;
    let field = |v: &Value, what: &str| -> Result<Value, String> {
        v.get(what)
            .cloned()
            .ok_or_else(|| format!("no `{what}` read"))
    };
    let photos: HashMap<String, usize> = from(field(&volumes, "photos")?)?;
    let listed = ask("nodes.list").ok();
    Ok(Read {
        known: from(field(&stored, "volumes")?)?,
        strategy: from(field(&stored, "strategy")?)?,
        photos: photos
            .into_iter()
            .map(|(id, n)| (VolumeId(id), n))
            .collect(),
        statuses: from(field(&statuses, "statuses")?)?,
        mounted: Vec::new(),
        // A node with no vault knows no other: none listed.
        nodes: listed
            .as_ref()
            .and_then(|l| l["nodes"].as_array().cloned())
            .unwrap_or_default(),
        me: listed
            .as_ref()
            .and_then(|l| l.get("self"))
            .filter(|me| me.is_object())
            .cloned(),
        members: ask("nodes.members")
            .ok()
            .and_then(|l| l["members"].as_array().cloned())
            .unwrap_or_default(),
        added: None,
        seq: 0,
    })
}

impl StorageLink for NodeStorage {
    fn volumes(&self) -> Result<Vec<Volume>, String> {
        Ok(self.read(|read| registry::merge(read.known.clone(), &read.mounted)))
    }

    fn photos(&self) -> Result<HashMap<VolumeId, usize>, String> {
        Ok(self.read(|read| read.photos.clone()))
    }

    /// Kept as `registry::save` keeps it and shown at once; written in
    /// turn.
    fn save(&self, volume: &Volume) -> Result<Volume, String> {
        let saved = self.change(|read| {
            let record = read
                .known
                .iter_mut()
                .find(|v| v.id == volume.id)
                .ok_or_else(|| format!("no volume {}", volume.id))?;
            let name = volume.name.trim();
            record.name = if name.is_empty() {
                record.label.clone().unwrap_or_else(|| record.name.clone())
            } else {
                name.to_string()
            };
            record.roles.clone_from(&volume.roles);
            record.off_site = volume.off_site;
            record.raid = volume.raid;
            let saved = Volume {
                mount: volume.mount.clone(),
                ..record.clone()
            };
            read.seq += 1;
            Ok::<_, String>(saved)
        })?;
        self.send(Job::Save(saved.clone()));
        Ok(saved)
    }

    /// Written in turn by the node: the volume answered is the one asked,
    /// its new id read back with the others.
    fn mark(&self, volume: &Volume) -> Result<Volume, String> {
        self.send(Job::Mark(volume.clone(), self.library.clone()));
        Ok(volume.clone())
    }

    fn strategy(&self) -> Result<Option<Strategy>, String> {
        Ok(self.read(|read| read.strategy.clone()))
    }

    fn set_strategy(&self, strategy: Option<&Strategy>) -> Result<(), String> {
        self.change(|read| {
            read.strategy = strategy.cloned();
            read.seq += 1;
        });
        self.send(Job::Strategy(strategy.cloned()));
        Ok(())
    }

    fn statuses(&self) -> Result<HashMap<String, BackupStatus>, String> {
        Ok(self.read(|read| read.statuses.clone()))
    }

    /// Asks the node and waits for it: the shell calls it off its frame.
    fn card_safety(&self, card: &Card) -> Result<Card, String> {
        let node = self.node.upgrade().ok_or("the node is gone")?;
        let files: Vec<Value> = card
            .files
            .iter()
            .map(|(path, id)| json!([path, id.as_ref().map(helios_vault::ImageId::hex)]))
            .collect();
        let answer = node
            .request(
                "storage.card.safety",
                json!({ "root": card.root, "path": card.path, "label": card.label, "files": files }),
            )
            .map_err(|e| e.message)?;
        let mut now = card_of(&answer).ok_or("no card answered")?;
        now.files.clone_from(&card.files);
        Ok(now)
    }

    fn refresh(&self) {
        self.send(Job::Read);
    }

    fn seq(&self) -> u64 {
        self.read(|read| read.seq)
    }

    fn nodes(&self) -> Result<Vec<Value>, String> {
        Ok(self.read(|read| read.nodes.clone()))
    }

    fn this_node(&self) -> Option<Value> {
        self.read(|read| read.me.clone())
    }

    fn ping(&self, id: &str) -> Result<(), String> {
        if id.is_empty() {
            return Err("no node named".into());
        }
        self.send(Job::Ping(id.to_string()));
        Ok(())
    }

    fn add_node(&self, enrol: &std::path::Path, name: &str) -> Result<(), String> {
        self.change(|read| {
            if matches!(read.added, Some(Added::Running { .. })) {
                return Err("a node is being added already".to_string());
            }
            read.added = Some(Added::Running {
                name: name.into(),
                step: AddStep::Enrolling,
                id: None,
            });
            read.seq += 1;
            Ok(())
        })?;
        self.send(Job::AddNode(enrol.to_path_buf(), name.into()));
        Ok(())
    }

    fn added(&self) -> Option<Added> {
        self.read(|read| read.added.clone())
    }

    fn resume_add(&self, id: &str) -> Result<(), String> {
        self.change(|read| match &read.added {
            Some(Added::Running { .. }) => Err("a node is being added already".to_string()),
            Some(Added::Unfinished { id: was, name, .. }) if was == id => {
                read.added = Some(Added::Running {
                    name: name.clone(),
                    step: AddStep::Joining,
                    id: Some(id.to_string()),
                });
                read.seq += 1;
                Ok(())
            }
            _ if read.nodes.iter().any(|n| n["id"] == id) => Ok(()),
            _ => Err(format!("no node `{id}` enrolled to finish adding")),
        })?;
        self.send(Job::ResumeAdd(id.to_string()));
        Ok(())
    }

    fn handback(&self) -> Option<&dyn Wakes> {
        Some(&self.cached.read)
    }

    fn set_jobs(&self, jobs: Jobs) {
        *self
            .cached
            .report
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(jobs);
    }

    fn members(&self) -> Result<Vec<Value>, String> {
        Ok(self.read(|read| read.members.clone()))
    }

    fn remove_member(&self, vault_id: &str) -> Result<(), String> {
        if vault_id.is_empty() {
            return Err("no member named".into());
        }
        self.send(Job::RemoveMember(vault_id.to_string()));
        Ok(())
    }

    fn forget_left(&self) {
        self.change(|read| {
            if let Some(Added::Done { answer } | Added::Unfinished { answer, .. }) = &mut read.added
            {
                answer["file"]["left"] = Value::Null;
                read.seq += 1;
            }
        });
    }
}

/// A card from an import's report line (`helios_library::import::Card`
/// as it serializes).
pub fn card_of(v: &Value) -> Option<Card> {
    let files = v["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let path = std::path::PathBuf::from(f.get(0)?.as_str()?);
            let id = f
                .get(1)
                .and_then(Value::as_str)
                .and_then(|h| helios_vault::ImageId::from_hex(h).ok());
            Some((path, id))
        })
        .collect();
    Some(Card {
        path: v["path"].as_str()?.into(),
        label: v["label"].as_str()?.to_string(),
        photos: v["photos"].as_u64().unwrap_or(0),
        missing: v["missing"].as_u64().unwrap_or(0),
        want: v["want"]
            .as_u64()
            .and_then(|w| u8::try_from(w).ok())
            .unwrap_or(0),
        short: v["short"].as_u64().unwrap_or(0),
        waiting: v["waiting"].as_u64().unwrap_or(0),
        kept_single: v["kept_single"].as_u64().unwrap_or(0),
        safe_to_format: v["safe_to_format"] == true,
        root: v["root"].as_str()?.into(),
        files,
    })
}
