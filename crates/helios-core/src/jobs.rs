//! Background work as people follow it: `helios.job.*` events on the [`Bus`].
//!
//! The [`scheduler`](crate::scheduler) runs work; this module says how it
//! goes, in the events egui-pop's jobs model folds (its jobs centre, the
//! status bar's jobs item, a job's log console): a job starts with a title
//! and what it will count, reports its progress (done of total, the current
//! item, the step), writes log lines, and ends finished, failed or
//! cancelled. Whatever runs long publishes through it: an export, a batch,
//! the GPU calibration, an import.
//!
//! | Event | Data |
//! |---|---|
//! | `helios.job.started` | `id`, `title`, `kind`, `total`, `steps` (`[{id, title, weight}]`), `parent`, `weight`, `cancellable`, `node`, `promise`, `images` |
//! | `helios.job.progress` | `id`, `done`, `total`, `failed`, `skipped`, `item`, `item_progress`, `step`, `step_done`, `step_total`, `estimate` |
//! | `helios.job.item_failed` | `id`, `item`, `error` |
//! | `helios.job.log` | `id`, `text` |
//! | `helios.job.cancelling` | `id` |
//! | `helios.job.paused` | `id`, `reason` |
//! | `helios.job.resumed` | `id` |
//! | `helios.job.finished`, `helios.job.failed`, `helios.job.cancelled` | `id`, `kind`, `seconds`; `error` when failed; `actions` or `result` when finished with them |
//!
//! A job may name the graph node it works for (`node`, [`Start::node`]):
//! an export names the node it renders. The desktop's Queue panel lists a
//! node's jobs by it.
//!
//! A job is cancelled by its id ([`Jobs::cancel`], what the `job.cancel`
//! command runs): the job gave the way when it started
//! ([`Report::on_cancel`]), usually the scheduler's cancel of its job.
//!
//! ```
//! use std::sync::Arc;
//! use helios_core::Bus;
//! use helios_core::jobs::{Jobs, Progress, Start};
//!
//! let bus = Arc::new(Bus::new());
//! let jobs = Jobs::new(bus.clone());
//! let job = jobs.start(Start::new("import-1", "Import 3 photos", "import").total(3));
//! job.progress(Progress::new().counts(1, 3).item("a.raw"));
//! job.log("a.raw: imported");
//! job.finished();
//! let kinds: Vec<&str> = bus.since(0).iter().map(|e| e.kind).collect();
//! assert_eq!(kinds, ["helios.job.started", "helios.job.progress", "helios.job.log", "helios.job.finished"]);
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde_json::{Map, Value as Json, json};

use crate::bus::{Bus, FactDecl};

/// The bus source of the job events.
pub const SOURCE: &str = "jobs";

pub const STARTED: &str = "helios.job.started";
pub const PROGRESS: &str = "helios.job.progress";
pub const ITEM_FAILED: &str = "helios.job.item_failed";
pub const LOG: &str = "helios.job.log";
pub const CANCELLING: &str = "helios.job.cancelling";
/// Waiting on something outside it (a card taken out): egui-pop shows the
/// job paused.
pub const PAUSED: &str = "helios.job.paused";
pub const RESUMED: &str = "helios.job.resumed";
pub const FINISHED: &str = "helios.job.finished";
pub const FAILED: &str = "helios.job.failed";
pub const CANCELLED: &str = "helios.job.cancelled";

/// The job facts as points of the bus contract: each kind a marker type,
/// its facts published as JSON. They cross between linked nodes
/// (`docs/design/federated-bus.md`, F1): a NAS's import shows in the PC's
/// jobs centre, read-only, with its node as origin.
pub mod points {
    use serde::Serialize;

    use crate::bus::Event;

    /// `helios.job.started`.
    #[derive(Serialize)]
    pub struct Started;

    impl Event for Started {
        const KIND: &'static str = super::STARTED;
    }

    /// `helios.job.progress`.
    #[derive(Serialize)]
    pub struct Progress;

    impl Event for Progress {
        const KIND: &'static str = super::PROGRESS;
    }

    /// `helios.job.item_failed`.
    #[derive(Serialize)]
    pub struct ItemFailed;

    impl Event for ItemFailed {
        const KIND: &'static str = super::ITEM_FAILED;
    }

    /// `helios.job.log`.
    #[derive(Serialize)]
    pub struct Log;

    impl Event for Log {
        const KIND: &'static str = super::LOG;
    }

    /// `helios.job.cancelling`.
    #[derive(Serialize)]
    pub struct Cancelling;

    impl Event for Cancelling {
        const KIND: &'static str = super::CANCELLING;
    }

    /// `helios.job.paused`.
    #[derive(Serialize)]
    pub struct Paused;

    impl Event for Paused {
        const KIND: &'static str = super::PAUSED;
    }

    /// `helios.job.resumed`.
    #[derive(Serialize)]
    pub struct Resumed;

    impl Event for Resumed {
        const KIND: &'static str = super::RESUMED;
    }

    /// `helios.job.finished`.
    #[derive(Serialize)]
    pub struct Finished;

    impl Event for Finished {
        const KIND: &'static str = super::FINISHED;
    }

    /// `helios.job.failed`.
    #[derive(Serialize)]
    pub struct Failed;

    impl Event for Failed {
        const KIND: &'static str = super::FAILED;
    }

    /// `helios.job.cancelled`.
    #[derive(Serialize)]
    pub struct Cancelled;

    impl Event for Cancelled {
        const KIND: &'static str = super::CANCELLED;
    }
}

/// The job facts, each published with the job's `id`. They cross between
/// linked nodes: a job's title, counts and state are public; its log and
/// the items it failed on name files, so they are private
/// ([`FactDecl::crossable_private`]), and so are the fields of the public
/// ones that may name a file or a path ([`PRIVATE_FIELDS`]).
pub const FACTS: &[FactDecl] = &[
    FactDecl::of::<points::Started>("A job started")
        .shape("{ id, title, kind, cancellable, pausable, total?, steps?, parent?, weight?, node?, promise?, images?, origin? }")
        .crossable(),
    FactDecl::of::<points::Progress>("A job moved on")
        .shape("{ id, done?, total?, item?, item_progress?, step?, step_done?, step_total?, failed?, skipped?, estimate? }")
        .crossable(),
    FactDecl::of::<points::ItemFailed>("One item of a job failed; the job goes on")
        .shape("{ id, item, error }")
        .crossable_private(),
    FactDecl::of::<points::Log>("A line a job wrote to its log")
        .shape("{ id, text }")
        .crossable_private(),
    FactDecl::of::<points::Cancelling>("A job was asked to cancel")
        .shape("{ id }")
        .crossable(),
    FactDecl::of::<points::Paused>("A job waits on something outside it")
        .shape("{ id, reason }")
        .crossable(),
    FactDecl::of::<points::Resumed>("A paused job went on")
        .shape("{ id }")
        .crossable(),
    FactDecl::of::<points::Finished>("A job did what it was asked")
        .shape("{ id, kind, seconds, actions?, result? }")
        .crossable(),
    FactDecl::of::<points::Failed>("A job failed")
        .shape("{ id, kind, seconds, error }")
        .crossable(),
    FactDecl::of::<points::Cancelled>("A job stopped, cancelled")
        .shape("{ id, kind, seconds }")
        .crossable(),
];

/// The fields of the public job facts that may name a file, a path or a
/// photo (the current item, the images, an error's text, the actions and
/// result of a job finished): left out of the facts sent to a linked node
/// that was not granted private data (`nodes.grant.set`), the rest of the
/// fact crossing as it is.
pub const PRIVATE_FIELDS: &[(&str, &[&str])] = &[
    (STARTED, &["images", "promise"]),
    (PROGRESS, &["item"]),
    (FINISHED, &["actions", "result"]),
    (FAILED, &["error"]),
];

type Cancel = Arc<dyn Fn() + Send + Sync>;
type Pause = Arc<dyn Fn(bool) + Send + Sync>;

/// Where jobs report: a bus, and the way to cancel each running job.
/// Cheap to clone; clones share the jobs.
#[derive(Clone)]
pub struct Jobs {
    bus: Arc<Bus>,
    cancels: Arc<Mutex<BTreeMap<String, Cancel>>>,
    pauses: Arc<Mutex<BTreeMap<String, Pause>>>,
    /// The jobs started and not ended, by id, cancellable or not.
    running: Arc<Mutex<BTreeMap<String, usize>>>,
}

impl fmt::Debug for Jobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Jobs")
            .field("cancellable", &self.cancellable())
            .finish_non_exhaustive()
    }
}

impl Jobs {
    /// Jobs reporting on `bus`.
    pub fn new(bus: Arc<Bus>) -> Self {
        Self {
            bus,
            cancels: Arc::default(),
            pauses: Arc::default(),
            running: Arc::default(),
        }
    }

    /// The bus the events go on.
    pub fn bus(&self) -> &Arc<Bus> {
        &self.bus
    }

    fn cancels(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Cancel>> {
        self.cancels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a job: publishes `helios.job.started`. The job reports through
    /// what this returns until it ends; dropped without an end, it fails.
    pub fn start(&self, start: Start) -> Report {
        let kind = start.kind.clone();
        *self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(start.id.clone())
            .or_default() += 1;
        self.bus.publish_value(SOURCE, None, STARTED, start.data());
        Report {
            jobs: self.clone(),
            id: start.id,
            kind,
            started: Instant::now(),
            ended: AtomicBool::new(false),
        }
    }

    /// Cancels a running job: publishes `helios.job.cancelling`, then runs the
    /// job's cancel; the job says `helios.job.cancelled` once it stopped. Refused
    /// for a job that is not running or cannot be cancelled.
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let cancel = self
            .cancels()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("no running job `{id}` to cancel"))?;
        self.bus
            .publish_value(SOURCE, None, CANCELLING, json!({ "id": id }));
        cancel();
        Ok(())
    }

    fn pauses(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Pause>> {
        self.pauses.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Pauses (`paused` true) or resumes a running job that offered it
    /// ([`Report::on_pause`]); the job says `helios.job.paused` or `helios.job.resumed`
    /// itself. Refused for a job that is not running or cannot pause.
    pub fn pause(&self, id: &str, paused: bool) -> Result<(), String> {
        let pause = self
            .pauses()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("no running job `{id}` to pause or resume"))?;
        pause(paused);
        Ok(())
    }

    /// The running jobs that can be cancelled, by id.
    pub fn cancellable(&self) -> Vec<String> {
        self.cancels().keys().cloned().collect()
    }

    /// The jobs running now (started and not ended), cancellable or not.
    pub fn running(&self) -> Vec<String> {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }
}

/// How a job starts: its id (unique among running jobs), its title for
/// people, its kind (`export`, `batch`, `calibration`, `import`) and what
/// it will count.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// How many items it will do; none: it cannot say (yet).
    pub total: Option<u64>,
    /// Its steps (`id`, `title`, weight): a render is decode 1, process 3,
    /// write 1; the overall estimate weighs them.
    pub steps: Vec<(String, String, f64)>,
    /// The job it is part of, and its weight there.
    pub parent: Option<(String, f64)>,
    pub cancellable: bool,
    /// The user may pause and resume it ([`Report::on_pause`]).
    pub pausable: bool,
    /// The graph node it works for (an export: the node it renders).
    pub node: Option<String>,
    /// The node's promise this job is the work of (an import by rule):
    /// the promise already stands for it, so it is not mirrored as one
    /// more ([`Start::promise`]).
    pub promise: Option<String>,
    /// The photos it works on (their library ids: a batch's, the
    /// trash's), when it knows them ([`Start::images`]).
    pub images: Vec<String>,
    /// Who started it, when it knows (`user`: a person, from a window of
    /// this desktop; `agent`, `cli`), as a promise's request says it
    /// ([`Start::origin`]). The desktop tells a person waiting on it from
    /// work nobody waits on by it.
    pub origin: Option<String>,
}

impl Start {
    pub fn new(id: &str, title: &str, kind: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            total: None,
            steps: Vec::new(),
            parent: None,
            cancellable: true,
            pausable: false,
            node: None,
            promise: None,
            images: Vec::new(),
            origin: None,
        }
    }

    /// Who started it (`user`, `agent`, `cli`).
    pub fn origin(mut self, origin: &str) -> Self {
        self.origin = Some(origin.into());
        self
    }

    pub fn total(mut self, total: u64) -> Self {
        self.total = Some(total);
        self
    }

    pub fn step(mut self, id: &str, title: &str, weight: f64) -> Self {
        self.steps.push((id.into(), title.into(), weight));
        self
    }

    pub fn parent(mut self, id: &str, weight: f64) -> Self {
        self.parent = Some((id.into(), weight));
        self
    }

    /// The graph node it works for: its queue lists it.
    pub fn node(mut self, node: &str) -> Self {
        self.node = Some(node.into());
        self
    }

    /// The promise it is the work of: a mirror of jobs as promises leaves
    /// it out, the promise already standing for it.
    pub fn promise(mut self, promise: &str) -> Self {
        self.promise = Some(promise.into());
        self
    }

    /// The photos it works on, by library id: what its result shows in
    /// the Library ("Show in Library").
    pub fn images(mut self, images: impl IntoIterator<Item = String>) -> Self {
        self.images = images.into_iter().collect();
        self
    }

    /// It cannot be cancelled once started (no Cancel button).
    pub fn not_cancellable(mut self) -> Self {
        self.cancellable = false;
        self
    }

    /// The user may pause and resume it (Pause in the jobs centre): the
    /// job gives the way with [`Report::on_pause`].
    pub fn pausable(mut self) -> Self {
        self.pausable = true;
        self
    }

    fn data(&self) -> Json {
        let mut d = json!({
            "id": self.id,
            "title": self.title,
            "kind": self.kind,
            "cancellable": self.cancellable,
            "pausable": self.pausable,
            "retryable": false,
        });
        if let Some(t) = self.total {
            d["total"] = json!(t);
        }
        if !self.steps.is_empty() {
            d["steps"] = self
                .steps
                .iter()
                .map(|(id, title, weight)| json!({ "id": id, "title": title, "weight": weight }))
                .collect();
        }
        if let Some((parent, weight)) = &self.parent {
            d["parent"] = json!(parent);
            d["weight"] = json!(weight);
        }
        if let Some(node) = &self.node {
            d["node"] = json!(node);
        }
        if let Some(promise) = &self.promise {
            d["promise"] = json!(promise);
        }
        if !self.images.is_empty() {
            d["images"] = json!(self.images);
        }
        if let Some(origin) = &self.origin {
            d["origin"] = json!(origin);
        }
        d
    }
}

/// One progress report: only what is set is sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress(Map<String, Json>);

impl Progress {
    pub fn new() -> Self {
        Self::default()
    }

    fn set(mut self, key: &str, value: Json) -> Self {
        self.0.insert(key.into(), value);
        self
    }

    /// `done` items of `total`.
    pub fn counts(self, done: u64, total: u64) -> Self {
        self.set("done", json!(done)).set("total", json!(total))
    }

    /// `done` items, the total unknown.
    pub fn done(self, done: u64) -> Self {
        self.set("done", json!(done))
    }

    /// The item being worked on (a file name).
    pub fn item(self, item: &str) -> Self {
        self.set("item", json!(item))
    }

    /// How far the current item is, 0 to 1.
    pub fn item_progress(self, fraction: f64) -> Self {
        self.set("item_progress", json!(fraction.clamp(0.0, 1.0)))
    }

    /// The step under way (one of [`Start::step`]'s).
    pub fn step(self, step: &str) -> Self {
        self.set("step", json!(step))
    }

    /// How far the current step is, in its own counts.
    pub fn step_counts(self, done: u64, total: u64) -> Self {
        self.set("step_done", json!(done))
            .set("step_total", json!(total))
    }

    pub fn failed(self, failed: u64) -> Self {
        self.set("failed", json!(failed))
    }

    pub fn skipped(self, skipped: u64) -> Self {
        self.set("skipped", json!(skipped))
    }

    /// The job's own estimate of the whole, 0 to 1, when the counts do
    /// not say it.
    pub fn estimate(self, fraction: f64) -> Self {
        self.set("estimate", json!(fraction.clamp(0.0, 1.0)))
    }
}

/// A running job's voice: its progress, its log and its end. Shared
/// between threads behind an `Arc` if need be.
pub struct Report {
    jobs: Jobs,
    id: String,
    kind: String,
    started: Instant,
    ended: AtomicBool,
}

impl fmt::Debug for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Report")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("ended", &self.ended.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl Report {
    pub fn id(&self) -> &str {
        &self.id
    }

    fn publish(&self, kind: &'static str, mut data: Json) {
        data["id"] = json!(self.id);
        self.jobs.bus.publish_value(SOURCE, None, kind, data);
    }

    /// How [`Jobs::cancel`] stops this job (the scheduler's cancel of its
    /// job, a flag the work checks between items), until it ends.
    pub fn on_cancel(&self, cancel: impl Fn() + Send + Sync + 'static) {
        if !self.ended.load(Ordering::SeqCst) {
            self.jobs
                .cancels()
                .insert(self.id.clone(), Arc::new(cancel));
        }
    }

    /// How [`Jobs::pause`] pauses (`true`) and resumes this job, until it
    /// ends.
    pub fn on_pause(&self, pause: impl Fn(bool) + Send + Sync + 'static) {
        if !self.ended.load(Ordering::SeqCst) {
            self.jobs.pauses().insert(self.id.clone(), Arc::new(pause));
        }
    }

    pub fn progress(&self, progress: Progress) {
        self.publish(PROGRESS, Json::Object(progress.0));
    }

    /// Lines of the job's log (its console).
    pub fn log(&self, text: impl AsRef<str>) {
        self.publish(LOG, json!({ "text": text.as_ref() }));
    }

    /// An item failed; the job goes on.
    pub fn item_failed(&self, item: &str, error: &str) {
        self.publish(ITEM_FAILED, json!({ "item": item, "error": error }));
    }

    /// Waits on something outside it, saying what (`reason`, also a log
    /// line): "Reinsert `EOS_DIGITAL` to go on". It can still be cancelled.
    pub fn paused(&self, reason: &str) {
        self.log(reason);
        self.publish(PAUSED, json!({ "reason": reason }));
    }

    /// Goes on after [`Report::paused`].
    pub fn resumed(&self) {
        self.publish(RESUMED, json!({}));
    }

    /// The seconds since the job started.
    pub fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Ends the job once: later ends are ignored.
    fn end(&self, kind: &'static str, mut data: Json) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        self.jobs.cancels().remove(&self.id);
        self.jobs.pauses().remove(&self.id);
        {
            let mut running = self
                .jobs
                .running
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(n) = running.get_mut(&self.id) {
                *n -= 1;
                if *n == 0 {
                    running.remove(&self.id);
                }
            }
        }
        data["kind"] = json!(self.kind);
        data["seconds"] = json!(self.seconds());
        self.publish(kind, data);
    }

    /// It did what it was asked.
    pub fn finished(&self) {
        self.end(FINISHED, json!({}));
    }

    /// It did, and offers what to do next (`[{title, command, args}]`:
    /// "Show in folder").
    pub fn finished_with(&self, actions: Json) {
        self.end(FINISHED, json!({ "actions": actions }));
    }

    /// It did, with what it made (`result`: `{folder}` where its files
    /// went), which the node's promise of the job settles with.
    pub fn finished_result(&self, result: Json) {
        self.end(FINISHED, json!({ "result": result }));
    }

    /// It failed, saying why.
    pub fn failed(&self, error: &str) {
        self.end(FAILED, json!({ "error": error }));
    }

    /// It stopped because it was cancelled.
    pub fn cancelled(&self) {
        self.end(CANCELLED, json!({}));
    }

    /// Whether it ended.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

impl Drop for Report {
    /// A job never left running in people's eyes: dropped without an
    /// end, it failed.
    fn drop(&mut self) {
        self.end(
            FAILED,
            json!({ "error": "stopped without saying how it ended" }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_reports_its_progress_and_ends_once() {
        let bus = Arc::new(Bus::new());
        let jobs = Jobs::new(bus.clone());
        let job = jobs.start(
            Start::new("e1", "Export", "export")
                .total(2)
                .step("render", "Render", 3.0)
                .node("exposure"),
        );
        job.progress(Progress::new().counts(1, 2).item("a.jpg").step("render"));
        job.item_failed("b.jpg", "disk full");
        job.failed("disk full");
        job.finished();
        drop(job);
        let events = bus.since(0);
        let kinds: Vec<&str> = events.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            [
                "helios.job.started",
                "helios.job.progress",
                "helios.job.item_failed",
                "helios.job.failed"
            ]
        );
        assert_eq!(events[0].payload["total"], 2);
        assert_eq!(events[0].payload["steps"][0]["weight"], 3.0);
        assert_eq!(events[0].payload["node"], "exposure");
        assert_eq!(events[1].payload["item"], "a.jpg");
        assert_eq!(events[1].payload["id"], "e1");
        assert_eq!(events[3].payload["kind"], "export");
        assert!(events[3].payload["seconds"].as_f64().is_some());
    }

    #[test]
    fn a_job_is_cancelled_by_its_id_until_it_ends() {
        let bus = Arc::new(Bus::new());
        let jobs = Jobs::new(bus.clone());
        let job = jobs.start(Start::new("b1", "Batch", "batch"));
        let asked = Arc::new(AtomicBool::new(false));
        let flag = asked.clone();
        job.on_cancel(move || flag.store(true, Ordering::SeqCst));
        assert_eq!(jobs.cancellable(), ["b1"]);
        jobs.cancel("b1").unwrap();
        assert!(asked.load(Ordering::SeqCst));
        job.cancelled();
        assert!(jobs.cancel("b1").is_err(), "ended: nothing to cancel");
        let kinds: Vec<&str> = bus.since(0).iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            [
                "helios.job.started",
                "helios.job.cancelling",
                "helios.job.cancelled"
            ]
        );
    }

    #[test]
    fn a_job_dropped_without_an_end_failed() {
        let bus = Arc::new(Bus::new());
        drop(Jobs::new(bus.clone()).start(Start::new("x", "X", "test")));
        assert_eq!(bus.since(0).last().unwrap().kind, "helios.job.failed");
    }
}
