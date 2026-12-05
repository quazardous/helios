//! The pool that fills the library's thumbnails: a few threads, the
//! cache first, the images in view first. A job carries a photo's id,
//! not a path: on a cache miss the pool asks its [`Source`] (the
//! desktop's is the node's photo-access layer, `helios.photo.rendition.get`)
//! for a picture of the photo at the size wanted, by batches, and reads
//! the file it hands; a photo with no picture comes back with the
//! source's own reason ([`Outcome::Missing`]), so a display tells a
//! node offline from a file it cannot read. The two reasons the pool finds
//! itself, reading the file handed (no preview in it, unreadable), are
//! said in the source's own type ([`Why`]): one type for every reason.
//!
//! A photo the source put back before fetching it ([`Why::is_queued`]:
//! it left the view's sight, the photo-access layer served others first)
//! is queued again at the tail, not shown as missing: the pool asks it
//! again when it comes back in view, or once the rest is read.
//!
//! The time to the first screen (the pool's start to the last thumbnail
//! of the cells first shown, [`Loader::first_screen`]) is logged, and
//! read by [`Loader::time_to_first_screen`].
//!
//! The pool reads no photo file itself: an entry an older reader stored
//! ([`crate::cache::READER`]) is set aside and the source asked again,
//! and put back as it was when nothing comes (a photo with no copy at
//! hand keeps its entry).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::cache::{Key, ThumbCache};
use crate::{LARGE, Rgb8, SMALL, key_of, read};

/// An image whose thumbnail is wanted, by its id: where its picture
/// comes from is the [`Source`]'s to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: String,
}

impl Job {
    /// The job of image `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into() }
    }
}

/// How soon the pool needs what it asks its [`Source`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A cell or a display shows it now.
    Show,
    /// Background work: a large entry filled ahead of Compare.
    Fill,
}

/// A picture a [`Source`] hands for a photo: a file the pool reads at the
/// size it asked (a thumbnail already that size, or any picture file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub file: PathBuf,
    /// Whether the photo's large entry may be filled in the background
    /// after its thumbnail (its copy is at hand); never for a photo whose
    /// pictures come from another node, which renders its large one only
    /// when it is asked.
    pub fill: bool,
}

/// Why a photo has no thumbnail, in a [`Source`]'s own type: its own
/// reasons, and the two the pool finds reading the file it handed.
pub trait Why: Send + 'static {
    /// The file handed holds nothing readable as a picture.
    fn no_preview() -> Self;
    /// The file handed could not be read: why.
    fn unreadable(detail: String) -> Self;
    /// Whether the source put the photo back before fetching it (others
    /// were wanted first): the pool asks it again later, nothing shown.
    fn is_queued(&self) -> bool {
        false
    }
}

/// The reasons of a source with no layer behind it ([`Files`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// It was given no file of the photo.
    NotGiven,
    /// The file holds nothing readable as a picture.
    NoPreview,
    /// The file could not be read: why.
    Unreadable(String),
}

impl Why for Missing {
    fn no_preview() -> Self {
        Self::NoPreview
    }

    fn unreadable(detail: String) -> Self {
        Self::Unreadable(detail)
    }
}

/// Where the pool's pictures come from on a cache miss.
pub trait Source: Send + Sync + 'static {
    /// Why a photo has no picture: the source's reason, handed to the
    /// pool's sink as it is.
    type Why: Why;

    /// A picture of each photo `ids` at `size` pixels on its long side
    /// ([`SMALL`] or [`LARGE`]), asked off the window's thread: each
    /// photo's file, or why there is none.
    fn pictures(
        &self,
        ids: &[String],
        size: u32,
        purpose: Purpose,
    ) -> Vec<(String, Result<Found, Self::Why>)>;

    /// Drops the copies of photos `ids`' thumbnails the source keeps
    /// beside the pool's cache (those fetched from other nodes), before
    /// [`Loader::regenerate`] asks them again; nothing by default.
    fn forget(&self, ids: &[String]) {
        let _ = ids;
    }
}

/// A source of files at hand: each photo's file, given (a test, a reader
/// with no photo-access layer). A photo it was not given has none
/// ([`Missing::NotGiven`]).
#[derive(Clone, Debug, Default)]
pub struct Files {
    files: HashMap<String, PathBuf>,
}

impl Files {
    /// The files `files` (id, path).
    pub fn new(files: impl IntoIterator<Item = (String, PathBuf)>) -> Self {
        Self {
            files: files.into_iter().collect(),
        }
    }
}

impl Source for Files {
    type Why = Missing;

    fn pictures(
        &self,
        ids: &[String],
        _: u32,
        _: Purpose,
    ) -> Vec<(String, Result<Found, Missing>)> {
        ids.iter()
            .map(|id| {
                let found = self.files.get(id).map(|file| Found {
                    file: file.clone(),
                    fill: true,
                });
                (id.clone(), found.ok_or(Missing::NotGiven))
            })
            .collect()
    }
}

/// What became of a job.
#[derive(Debug)]
pub enum Outcome<W> {
    /// The thumbnail, [`SMALL`] pixels on its long side, 8-bit sRGB.
    Thumb(Rgb8),
    /// The [`LARGE`] entry asked by [`Loader::large`]: Compare's and the
    /// loupe's first paint.
    Large(Rgb8),
    /// No picture: the source's reason (it handed none, and the cache
    /// has no thumbnail), or the pool's own in the source's type (the
    /// file handed has no preview, or could not be read).
    Missing(W),
}

/// Where outcomes go, from the pool's threads; `false` once nobody
/// listens (the pool then stops).
pub type Sink<W> = dyn Fn(&str, Outcome<W>) -> bool + Send + Sync;

/// How many thumbnails to show one ask of the source carries at most: a
/// grid of thousands never makes one ask per cell, and a cell in view
/// waits for a few others only.
pub const BATCH: usize = 8;

struct Queue {
    /// [`LARGE`] entries to show (Compare's first paint): before all.
    show_large: VecDeque<Job>,
    /// Thumbnails to make again ([`Loader::regenerate`]): their entries
    /// dropped, then read as a miss, before the other thumbnails.
    regenerate: VecDeque<Job>,
    /// Thumbnails to show, in the order wanted.
    small: VecDeque<Job>,
    /// [`LARGE`] entries to fill once nothing is waiting to be shown.
    large: VecDeque<Job>,
    closed: bool,
    /// Every image loaded: what [`Loader::prefer`] queues again once its
    /// thumbnail was dropped.
    known: HashSet<String>,
    /// The files handed for images by their holder, read in place of
    /// asking the source ([`Loader::large_from`]).
    given: HashMap<String, PathBuf>,
    /// The images whose next [`LARGE`] entry shown is read from their
    /// given file, not the cache ([`Loader::large_from`]).
    fresh: HashSet<String>,
    /// The thumbnails being read, asked of the source.
    reading: HashSet<String>,
    /// The first screen's thumbnails not sent yet, and how many cells it
    /// has, once it is known.
    first: Option<(HashSet<String>, usize)>,
    /// The time from the start to the first screen's last thumbnail.
    first_took: Option<Duration>,
}

struct Shared<W: Why> {
    queue: Mutex<Queue>,
    /// When the pool started: the first screen's time counts from it.
    started: Instant,
    ready: Condvar,
    cache: Option<Arc<ThumbCache>>,
    source: Arc<dyn Source<Why = W>>,
    sink: Box<Sink<W>>,
}

/// The pool: its threads stop when it is dropped (after the job each one
/// is on).
pub struct Loader<W: Why = Missing> {
    shared: Arc<Shared<W>>,
}

/// How many threads read thumbnails: half the CPUs, two to four.
pub fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 4))
}

impl<W: Why> Loader<W> {
    /// Starts `threads` threads reading through `cache` (none: every
    /// thumbnail is asked of `source`), asking `source` on a miss,
    /// sending to `sink`. The threads list the cache's folder first
    /// ([`ThumbCache::list`]), so the caller never waits for it.
    pub fn start(
        cache: Option<Arc<ThumbCache>>,
        threads: usize,
        source: Arc<dyn Source<Why = W>>,
        sink: impl Fn(&str, Outcome<W>) -> bool + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                show_large: VecDeque::new(),
                regenerate: VecDeque::new(),
                small: VecDeque::new(),
                known: HashSet::new(),
                given: HashMap::new(),
                fresh: HashSet::new(),
                large: VecDeque::new(),
                closed: false,
                reading: HashSet::new(),
                first: None,
                first_took: None,
            }),
            started: Instant::now(),
            ready: Condvar::new(),
            cache,
            source,
            sink: Box::new(sink),
        });
        for n in 0..threads.max(1) {
            let shared = shared.clone();
            let _ = std::thread::Builder::new()
                .name(format!("helios-thumbs-{n}"))
                .spawn(move || work(&shared));
        }
        Self { shared }
    }

    /// Queues jobs, after those already queued.
    pub fn load(&self, jobs: impl IntoIterator<Item = Job>) {
        let mut queue = self.shared.queue.lock().expect("the pool's queue");
        for job in jobs {
            queue.known.insert(job.id.clone());
            queue.small.push_back(job);
        }
        drop(queue);
        self.shared.ready.notify_all();
    }

    /// Makes the thumbnails of `ids` again, before the other thumbnails:
    /// on the pool's threads, their cache entries ([`SMALL`] and
    /// [`LARGE`]) and the source's copies ([`Source::forget`]) are
    /// dropped, then each is asked of the source as a miss and sent
    /// ([`Outcome::Thumb`], or [`Outcome::Missing`] and why). What a
    /// thumbnail badly made once (another image of the file read for its
    /// picture) is mended by.
    pub fn regenerate(&self, ids: impl IntoIterator<Item = String>) {
        let mut queue = self.shared.queue.lock().expect("the pool's queue");
        for id in ids {
            queue.known.insert(id.clone());
            queue.small.retain(|j| j.id != id);
            if !queue.regenerate.iter().any(|j| j.id == id) {
                queue.regenerate.push_back(Job::new(id));
            }
        }
        drop(queue);
        self.shared.ready.notify_all();
    }

    /// The images in view, to read before the others (in this order).
    /// One already read whose thumbnail was dropped (its texture freed) is
    /// queued again: read back from the cache.
    pub fn prefer(&self, ids: &[String]) {
        prefer(&self.shared, ids);
    }

    /// [`Loader::prefer`] for a hook that must not keep the pool alive
    /// (the grid's "in view" one).
    pub fn preferrer(&self) -> impl Fn(&[String]) + Send + Sync + 'static {
        let weak: Weak<Shared<W>> = Arc::downgrade(&self.shared);
        move |ids| {
            if let Some(shared) = weak.upgrade() {
                prefer(&shared, ids);
            }
        }
    }

    /// Asks an image's [`LARGE`] thumbnail (Compare's and the loupe's
    /// first paint), before any other job: from the cache, else asked of
    /// the source and stored. Sent as [`Outcome::Large`]; with no picture
    /// handed, or a file that cannot be read, [`Outcome::Missing`] and
    /// the reason; nothing for a file with no preview.
    pub fn large(&self, id: &str) {
        large(&self.shared, id);
    }

    /// Shows `id`'s [`LARGE`] thumbnail read from `path`, a picture made
    /// elsewhere (the 1024 px thumbnail the node holding the photo
    /// rendered at the source), in place of the entry cached: stored, then
    /// sent as [`Loader::large`] sends it. `path` is the image's picture
    /// from then on.
    pub fn large_from(&self, id: &str, path: PathBuf) {
        let mut queue = self.shared.queue.lock().expect("the pool's queue");
        queue.given.insert(id.to_string(), path);
        queue.fresh.insert(id.to_string());
        drop(queue);
        large(&self.shared, id);
    }

    /// [`Loader::large`] for a hook that must not keep the pool alive.
    pub fn larger(&self) -> impl Fn(&str) + Send + Sync + 'static {
        let weak: Weak<Shared<W>> = Arc::downgrade(&self.shared);
        move |id| {
            if let Some(shared) = weak.upgrade() {
                large(&shared, id);
            }
        }
    }

    /// The cells first shown, `ids` (once: a later call is ignored): the
    /// time from the pool's start until each one's thumbnail is sent (or
    /// its reason) is the time to the first screen, logged once and kept
    /// ([`Loader::time_to_first_screen`]). A cell neither queued nor being
    /// read has its thumbnail already (the window read it from the cache).
    pub fn first_screen(&self, ids: &[String]) {
        first_screen(&self.shared, ids);
    }

    /// [`Loader::first_screen`] for a hook that must not keep the pool
    /// alive (the grid's "what it shows" one).
    pub fn first_screener(&self) -> impl Fn(&[String]) + Send + Sync + 'static {
        let weak: Weak<Shared<W>> = Arc::downgrade(&self.shared);
        move |ids| {
            if let Some(shared) = weak.upgrade() {
                first_screen(&shared, ids);
            }
        }
    }

    /// The time to the first screen, once its last thumbnail was sent.
    pub fn time_to_first_screen(&self) -> Option<Duration> {
        self.shared
            .queue
            .lock()
            .expect("the pool's queue")
            .first_took
    }

    /// The jobs still queued (thumbnails to show, large entries to fill).
    pub fn queued(&self) -> (usize, usize) {
        let queue = self.shared.queue.lock().expect("the pool's queue");
        (queue.small.len(), queue.large.len())
    }
}

impl<W: Why> Drop for Loader<W> {
    fn drop(&mut self) {
        close(&self.shared);
    }
}

fn first_screen<W: Why>(shared: &Shared<W>, ids: &[String]) {
    let mut queue = shared.queue.lock().expect("the pool's queue");
    if queue.first.is_some() || queue.first_took.is_some() || ids.is_empty() {
        return;
    }
    let queued: HashSet<&str> = queue
        .small
        .iter()
        .map(|j| j.id.as_str())
        .chain(queue.reading.iter().map(String::as_str))
        .collect();
    let left: HashSet<String> = ids
        .iter()
        .filter(|id| queued.contains(id.as_str()))
        .cloned()
        .collect();
    queue.first = Some((left, ids.len()));
    first_sent(shared, &mut queue, None);
}

/// The first screen's thumbnail of `id` (if any) was sent: once none is
/// left, its time is kept and logged.
fn first_sent<W: Why>(shared: &Shared<W>, queue: &mut Queue, id: Option<&str>) {
    let Some((left, n)) = &mut queue.first else {
        return;
    };
    if let Some(id) = id {
        left.remove(id);
    }
    if left.is_empty() {
        let n = *n;
        let took = shared.started.elapsed();
        queue.first = None;
        queue.first_took = Some(took);
        log::info!(
            target: "helios::thumbs",
            "first screen: {n} thumbnails in {} ms",
            took.as_millis()
        );
    }
}

fn close<W: Why>(shared: &Shared<W>) {
    shared.queue.lock().expect("the pool's queue").closed = true;
    shared.ready.notify_all();
}

fn large<W: Why>(shared: &Shared<W>, id: &str) {
    let mut queue = shared.queue.lock().expect("the pool's queue");
    queue.show_large.push_back(Job::new(id));
    drop(queue);
    shared.ready.notify_all();
}

fn prefer<W: Why>(shared: &Shared<W>, ids: &[String]) {
    let mut queue = shared.queue.lock().expect("the pool's queue");
    let place: HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut front: Vec<(usize, Job)> = Vec::new();
    let mut rest = VecDeque::with_capacity(queue.small.len());
    let mut queued = HashSet::new();
    for job in std::mem::take(&mut queue.small) {
        match place.get(job.id.as_str()) {
            Some(&i) => {
                queued.insert(job.id.clone());
                front.push((i, job));
            }
            None => rest.push_back(job),
        }
    }
    // Those read already: again, from the cache.
    for (i, id) in ids.iter().enumerate() {
        if !queued.contains(id) && queue.known.contains(id) {
            front.push((i, Job::new(id.clone())));
        }
    }
    if front.is_empty() {
        queue.small = rest;
        return;
    }
    front.sort_by_key(|(i, _)| *i);
    let mut small: VecDeque<Job> = front.into_iter().map(|(_, j)| j).collect();
    small.append(&mut rest);
    queue.small = small;
}

/// What a thread does next.
enum Task {
    ShowLarge(Job),
    Regenerate(Vec<Job>),
    Small(Vec<Job>),
    FillLarge(Job),
}

fn work<W: Why>(shared: &Shared<W>) {
    if let Some(cache) = &shared.cache {
        cache.list();
    }
    loop {
        let task = {
            let mut queue = shared.queue.lock().expect("the pool's queue");
            loop {
                if queue.closed {
                    return;
                }
                if let Some(job) = queue.show_large.pop_front() {
                    break Task::ShowLarge(job);
                }
                if !queue.regenerate.is_empty() {
                    let n = queue.regenerate.len().min(BATCH);
                    let jobs: Vec<Job> = queue.regenerate.drain(..n).collect();
                    queue.reading.extend(jobs.iter().map(|j| j.id.clone()));
                    break Task::Regenerate(jobs);
                }
                if !queue.small.is_empty() {
                    let n = queue.small.len().min(BATCH);
                    let jobs: Vec<Job> = queue.small.drain(..n).collect();
                    queue.reading.extend(jobs.iter().map(|j| j.id.clone()));
                    break Task::Small(jobs);
                }
                if let Some(job) = queue.large.pop_front() {
                    break Task::FillLarge(job);
                }
                queue = shared.ready.wait(queue).expect("the pool's queue");
            }
        };
        let sent = match task {
            Task::FillLarge(job) => {
                fill_large(shared, &job);
                true
            }
            Task::ShowLarge(job) => match show_large(shared, &job) {
                Some(outcome) => (shared.sink)(&job.id, outcome),
                None => true,
            },
            Task::Regenerate(jobs) => {
                drop_entries(shared, &jobs);
                let sent = small(shared, &jobs)
                    .into_iter()
                    .all(|(id, outcome)| (shared.sink)(&id, outcome));
                let mut queue = shared.queue.lock().expect("the pool's queue");
                for job in &jobs {
                    queue.reading.remove(&job.id);
                }
                sent
            }
            Task::Small(jobs) => {
                let sent = small(shared, &jobs)
                    .into_iter()
                    .all(|(id, outcome)| (shared.sink)(&id, outcome));
                let mut queue = shared.queue.lock().expect("the pool's queue");
                for job in &jobs {
                    queue.reading.remove(&job.id);
                    // Put back: still waited for on the first screen.
                    if !queue.small.iter().any(|j| j.id == job.id) {
                        first_sent(shared, &mut queue, Some(&job.id));
                    }
                }
                sent
            }
        };
        if !sent {
            close(shared);
            return;
        }
    }
}

/// The pictures of `ids` at `size`: the file given for one (its holder's),
/// else asked of the source, by one ask.
fn pictures<W: Why>(
    shared: &Shared<W>,
    ids: &[String],
    size: u32,
    purpose: Purpose,
) -> Vec<(String, Result<Found, W>)> {
    let given = shared.queue.lock().expect("the pool's queue").given.clone();
    let (mine, asked): (Vec<String>, Vec<String>) =
        ids.iter().cloned().partition(|id| given.contains_key(id));
    let mut out: Vec<(String, Result<Found, W>)> = mine
        .into_iter()
        .map(|id| {
            let file = given[&id].clone();
            (id, Ok(Found { file, fill: true }))
        })
        .collect();
    if !asked.is_empty() {
        out.extend(shared.source.pictures(&asked, size, purpose));
    }
    out
}

/// Reads `found` at `size`, stored in the cache under `key`: the cache's
/// own entry (the photo-access layer rendered it there) is counted, not
/// written again.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: decodes the file the layer handed over"
)]
fn read_found(
    cache: Option<&ThumbCache>,
    key: &Key,
    size: u32,
    found: &Found,
) -> Result<Option<Rgb8>, String> {
    let thumb = read::read(&found.file, size)?;
    if let (Some(cache), Some(thumb)) = (cache, &thumb) {
        if found.file == cache.dir().join(cache.file_of(key, size)) {
            cache.adopt(key, size);
        } else {
            let _ = cache.put(key, size, thumb);
        }
    }
    Ok(thumb)
}

/// Thumbnails to show: each from the cache, else asked of the source, the
/// misses in one ask (and stored, their large entries queued when their
/// copy is at hand).
fn small<W: Why>(shared: &Shared<W>, jobs: &[Job]) -> Vec<(String, Outcome<W>)> {
    let cache = shared.cache.as_deref();
    let mut out = Vec::with_capacity(jobs.len());
    let mut misses = Vec::new();
    // Entries an older reader stored, set aside while new ones are asked.
    let mut stale: HashMap<String, Stale> = HashMap::new();
    for job in jobs {
        match cache.and_then(|c| cached(c, &key_of(&job.id), SMALL)) {
            Some(Cached::Current(thumb)) => out.push((job.id.clone(), Outcome::Thumb(thumb))),
            Some(Cached::Stale(old)) => {
                stale.insert(job.id.clone(), old);
                misses.push(job.id.clone());
            }
            None => misses.push(job.id.clone()),
        }
    }
    if misses.is_empty() {
        return out;
    }
    for (id, found) in pictures(shared, &misses, SMALL, Purpose::Show) {
        let key = key_of(&id);
        let outcome = match found {
            Ok(found) => match read_found(cache, &key, SMALL, &found) {
                Ok(Some(thumb)) => {
                    if found.fill && cache.is_some_and(|c| !c.contains(&key, LARGE)) {
                        queue_large(shared, &id);
                    }
                    Outcome::Thumb(thumb)
                }
                Ok(None) => Outcome::Missing(W::no_preview()),
                Err(e) => Outcome::Missing(W::unreadable(e)),
            },
            Err(why) => match (stale.remove(&id), cache) {
                // Nothing new: the old entry back, shown as it was.
                (Some(old), Some(cache)) => Outcome::Thumb(old.put_back(cache, &key)),
                // Put back by the source: asked again at the tail.
                _ if why.is_queued() => {
                    queue_again(shared, &id);
                    continue;
                }
                _ => Outcome::Missing(why),
            },
        };
        out.push((id, outcome));
    }
    out
}

/// A cache entry, and whether it is still right.
enum Cached {
    /// Stored by this reader ([`crate::cache::READER`]).
    Current(Rgb8),
    /// Stored before it: perhaps read sideways (a picture its EXIF
    /// orientation turns), or of a phone picture's grey gain map. Set
    /// aside (its files' bytes kept, the entries removed, so no driver
    /// serves them again) while a new picture is asked.
    Stale(Stale),
}

/// An older reader's entries set aside: the picture, and each size's
/// bytes as stored.
struct Stale {
    thumb: Rgb8,
    jpegs: Vec<(u32, Vec<u8>)>,
}

impl Stale {
    /// Puts the entries back as they were (still unmarked): the picture.
    fn put_back(self, cache: &ThumbCache, key: &Key) -> Rgb8 {
        for (size, jpeg) in &self.jpegs {
            let _ = cache.put_jpeg(key, *size, jpeg);
        }
        self.thumb
    }
}

fn cached(cache: &ThumbCache, key: &Key, size: u32) -> Option<Cached> {
    let (thumb, current) = cache.get_marked(key, size)?;
    if current {
        return Some(Cached::Current(thumb));
    }
    let jpegs = [SMALL, LARGE]
        .into_iter()
        .filter(|s| cache.contains(key, *s))
        .filter_map(|s| {
            Some((
                s,
                std::fs::read(cache.dir().join(cache.file_of(key, s))).ok()?,
            ))
        })
        .collect();
    cache.remove(key, SMALL);
    cache.remove(key, LARGE);
    Some(Cached::Stale(Stale { thumb, jpegs }))
}

/// Drops the entries of `jobs`' thumbnails: the cache's, both sizes, and
/// the source's copies.
fn drop_entries<W: Why>(shared: &Shared<W>, jobs: &[Job]) {
    let ids: Vec<String> = jobs.iter().map(|j| j.id.clone()).collect();
    if let Some(cache) = shared.cache.as_deref() {
        for id in &ids {
            let key = key_of(id);
            cache.drop_entry(&key, SMALL);
            cache.drop_entry(&key, LARGE);
        }
    }
    {
        let mut queue = shared.queue.lock().expect("the pool's queue");
        for id in &ids {
            queue.given.remove(id);
            queue.fresh.remove(id);
        }
    }
    shared.source.forget(&ids);
}

/// A thumbnail the source put back: queued again at the tail.
fn queue_again<W: Why>(shared: &Shared<W>, id: &str) {
    let mut queue = shared.queue.lock().expect("the pool's queue");
    if !queue.small.iter().any(|j| j.id == id) {
        queue.small.push_back(Job::new(id));
    }
    drop(queue);
    shared.ready.notify_all();
}

fn queue_large<W: Why>(shared: &Shared<W>, id: &str) {
    shared
        .queue
        .lock()
        .expect("the pool's queue")
        .large
        .push_back(Job::new(id));
}

fn fill_large<W: Why>(shared: &Shared<W>, job: &Job) {
    let Some(cache) = shared.cache.as_deref() else {
        return;
    };
    let key = key_of(&job.id);
    if cache.contains(&key, LARGE) {
        return;
    }
    let ids = [job.id.clone()];
    if let Some((_, Ok(found))) = pictures(shared, &ids, LARGE, Purpose::Fill).pop() {
        let _ = read_found(Some(cache), &key, LARGE, &found);
    }
}

/// A [`LARGE`] thumbnail to show: from the cache, else asked of the
/// source (and stored). Never silent when it cannot come: no picture
/// handed, or a file that cannot be read, is [`Outcome::Missing`] with
/// the reason; a file with no preview says nothing (its small thumbnail
/// already said so).
fn show_large<W: Why>(shared: &Shared<W>, job: &Job) -> Option<Outcome<W>> {
    let key = key_of(&job.id);
    let cache = shared.cache.as_deref();
    let fresh = shared
        .queue
        .lock()
        .expect("the pool's queue")
        .fresh
        .remove(&job.id);
    let mut stale = None;
    if !fresh && let Some(cache) = cache {
        match cached(cache, &key, LARGE) {
            Some(Cached::Current(rgb)) => return Some(Outcome::Large(rgb)),
            Some(Cached::Stale(old)) => stale = Some(old),
            None => {}
        }
    }
    let ids = [job.id.clone()];
    let found = match pictures(shared, &ids, LARGE, Purpose::Show).pop() {
        Some((_, Ok(found))) => found,
        Some((_, Err(why))) if why.is_queued() => return None,
        Some((_, Err(why))) => {
            return Some(match (stale, cache) {
                (Some(old), Some(cache)) => Outcome::Large(old.put_back(cache, &key)),
                _ => Outcome::Missing(why),
            });
        }
        None => return None,
    };
    match read_found(cache, &key, LARGE, &found) {
        Ok(Some(thumb)) => Some(Outcome::Large(thumb)),
        Ok(None) => None,
        Err(e) => Some(Outcome::Missing(W::unreadable(e))),
    }
}
