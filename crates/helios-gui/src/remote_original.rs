//! Opening a photo whose file is on another node, full size (the loupe,
//! the darkroom): its original is brought here by the node's
//! photo-access layer (`photo.get`, `helios.photo.rendition.get`, the
//! original asked: a copy at hand, the cached original, or a copy on
//! another node over the object link, every node holding it tried in
//! turn), then opened as any other. The desktop asks its node's client
//! and follows the node's job; it never opens the vault.
//!
//! - **Its large thumbnail first:** before the original, the node is
//!   asked the photo's 1024 px thumbnail (`thumb.1024`), which the node
//!   holding it renders at the source: a few hundred kilobytes instead of
//!   the whole original, drawn as soon as it comes ([`Fetch::take_large`]).
//! - **While it comes**, the viewport draws its large thumbnail with the
//!   [`FETCHING_ICON`] and a bar over it, named "Fetching from cloudy…
//!   42%" (accessible name and tooltip). The fetch is the node's job
//!   ([`JOB_KIND`], `helios_core::jobs`): the status bar's Activity
//!   shows it. Nothing pops up.
//! - **Its node offline**, the thumbnail is greyed under the
//!   [`OFFLINE_ICON`] (a struck cloud: a node, not a disk unplugged),
//!   named "On cloudy, offline".
//! - **The cache's limit** is the [`CACHE_MAX`] setting (GB), read as
//!   each fetch starts and passed to the node.
//!
//! The fetch goes through [`OriginalSource`], so a test hands a source of
//! its own; the desktop's is [`NodeSource`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui_pop::api::jobs::JobsService;
use helios_core::Message;
use helios_inspect::client::Client;
use helios_node_core::photo_access::{Reason, Rendition, command::GET};
use helios_node_core::shared::{THUMBS_FETCH, original_job};
use helios_vault::ImageId;
use serde_json::{Value, json};

use crate::viewport::Notice;

/// The icon over a photo whose original is being fetched from its node.
pub const FETCHING_ICON: &str = "phosphor:cloud-arrow-down";
/// The icon over a photo whose node is offline: a struck cloud.
pub const OFFLINE_ICON: &str = "phosphor:cloud-slash";
/// The setting that limits the originals fetched (GB).
pub const CACHE_MAX: &str = helios_node_core::shared::CACHE_MAX;
/// The kind of the node's job a fetch reports as.
pub const JOB_KIND: &str = helios_node_core::shared::ORIGINAL_JOB;

/// Where the pictures of a photo not at hand come from: the one access
/// seam of the desktop for them, which the node's client fills
/// ([`NodeSource`]) and a test's source stands in for. The node resolves
/// each ask: a copy at hand, its cache, or the node holding the photo.
/// Every display goes through it:
/// - the darkroom asks the original ([`Fetch`], `library.original.fetch`);
/// - Compare asks the original too (`crate::remote_picture`);
/// - the grid asks the node's thumbnails ([`OriginalSource::thumbnails`],
///   `library.thumbs.fetch`).
///
/// The thumbnail pool reads what it brings, as any photo's file. It is
/// asked off the window's thread.
pub trait OriginalSource: Send + Sync {
    /// The name of the node holding `photo`, when it is on another one.
    fn node(&self, photo: &ImageId) -> Option<String>;

    /// The file to open `photo` from, `progress` told the bytes come and
    /// the file's size; `on <node>, offline` when its node is not reached.
    ///
    /// # Errors
    /// As `library.original.fetch`.
    fn original(
        &self,
        photo: &ImageId,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, String>;

    /// The 1024 px thumbnail of `photo`, rendered by the node holding it
    /// (`thumb.1024`) when it is on another one: its file, or why not.
    /// None by default: nothing here renders it.
    ///
    /// # Errors
    /// Why it did not come (`on <node>, offline` when its node is not
    /// reached).
    fn large(&self, photo: &ImageId) -> Result<PathBuf, String> {
        Err(format!(
            "nothing here renders the large thumbnail of {}",
            photo.hex()
        ))
    }

    /// The thumbnails of `photos` (ids, hex), fetched from the nodes that
    /// hold them: each photo's file, or why it did not come (`on <node>,
    /// offline` when its node is not reached). None by default: nothing
    /// here fetches them.
    fn thumbnails(&self, photos: &[String]) -> Vec<(String, Result<PathBuf, String>)> {
        photos
            .iter()
            .map(|p| (p.clone(), Err("nothing here fetches it".to_string())))
            .collect()
    }
}

/// One photo's answer of `library.thumbs.fetch`: its file, or why not.
fn thumbnail_of(answer: &Value) -> Result<PathBuf, String> {
    if answer["offline"] == true {
        let node = answer["node"].as_str().unwrap_or("?");
        return Err(format!("on {node}, offline"));
    }
    if let Some(path) = answer["path"].as_str() {
        return Ok(PathBuf::from(path));
    }
    Err(answer["error"]
        .as_str()
        .unwrap_or("its node answered no thumbnail")
        .to_string())
}

/// The desktop's source: its node, asked through its client for the
/// photo's original (`photo.get`), the node's job read from egui-pop's
/// jobs centre for the progress (the centre is the desktop's one listener
/// of the job facts; the fetch subscribes to no bus).
pub struct NodeSource {
    node: Arc<Client>,
    jobs: Option<Arc<JobsService>>,
    cache_max: f64,
}

impl NodeSource {
    /// The originals the node behind `node` brings, its job's progress
    /// read from the jobs centre `jobs` (none: no progress said), its
    /// cache limited to `cache_max` GB.
    pub fn new(node: Arc<Client>, jobs: Option<Arc<JobsService>>, cache_max: f64) -> Self {
        Self {
            node,
            jobs,
            cache_max,
        }
    }

    /// The ask of `photo`'s original, waiting `wait` ms for it.
    fn ask(&self, photo: &ImageId, wait: u64) -> Value {
        self.ask_for(photo, Rendition::Original, wait)
    }

    /// The ask of `photo`'s rendition `want`, waiting `wait` ms for it.
    fn ask_for(&self, photo: &ImageId, want: Rendition, wait: u64) -> Value {
        json!({
            "photos": [photo.hex()],
            "rendition": want.as_str(),
            "purpose": "show",
            "wait": wait,
            "cache_max": self.cache_max,
        })
    }
}

/// How long the ask of a large thumbnail waits for it, in milliseconds:
/// past it, the original is asked without it.
const LARGE_WAIT_MS: u64 = 10_000;

/// How long one ask waits for the original before it is asked again (the
/// same fetch, joined), in milliseconds.
const WAIT_MS: u64 = 30_000;

/// What `photo.get` answered for photo `hex`.
#[derive(Debug, PartialEq)]
enum Answered {
    /// The file to open.
    File(PathBuf),
    /// Still coming, from the node named when it was said.
    Coming(Option<String>),
    /// It cannot come: why (`on <node>, offline` for its node offline).
    Not(String),
}

/// Reads what `photo.get` answered for photo `hex`.
fn answered(answer: &Value, hex: &str) -> Answered {
    let one = &answer["answers"][hex];
    match one["answer"].as_str() {
        Some("ready") => one["handle"]["path"].as_str().map_or_else(
            || Answered::Not(format!("`{GET}` answered no file")),
            |p| Answered::File(PathBuf::from(p)),
        ),
        Some("coming") => Answered::Coming(answer["from"][hex].as_str().map(str::to_string)),
        Some("unavailable") => match serde_json::from_value::<Reason>(one["reason"].clone()) {
            Ok(Reason::NodeOffline { node, .. }) => Answered::Not(format!("on {node}, offline")),
            Ok(reason) => Answered::Not(reason.message().english),
            Err(e) => Answered::Not(format!("`{GET}`: {e}")),
        },
        _ => Answered::Not(format!("`{GET}` answered nothing for {hex}")),
    }
}

impl OriginalSource for NodeSource {
    fn large(&self, photo: &ImageId) -> Result<PathBuf, String> {
        let answer = self
            .node
            .request(
                GET,
                self.ask_for(photo, Rendition::Thumb1024, LARGE_WAIT_MS),
            )
            .map_err(|e| e.message)?;
        match answered(&answer, &photo.hex()) {
            Answered::File(file) => Ok(file),
            Answered::Not(e) => Err(e),
            Answered::Coming(_) => Err(format!(
                "{} did not come in time",
                Rendition::Thumb1024.as_str()
            )),
        }
    }

    fn thumbnails(&self, photos: &[String]) -> Vec<(String, Result<PathBuf, String>)> {
        match self.node.request(THUMBS_FETCH, json!({ "photos": photos })) {
            Ok(answer) => photos
                .iter()
                .map(|p| (p.clone(), thumbnail_of(&answer["thumbnails"][p.as_str()])))
                .collect(),
            Err(e) => photos
                .iter()
                .map(|p| (p.clone(), Err(e.message.clone())))
                .collect(),
        }
    }

    fn node(&self, photo: &ImageId) -> Option<String> {
        // Asked without waiting: its fetch starts, and the answer names
        // the node it comes from (or the node that is offline).
        let answer = self.node.request(GET, self.ask(photo, 0)).ok()?;
        match answered(&answer, &photo.hex()) {
            Answered::Coming(node) => node,
            Answered::Not(e) => offline_node(&e).map(str::to_string),
            Answered::File(_) => None,
        }
    }

    fn original(
        &self,
        photo: &ImageId,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, String> {
        let job = original_job(&photo.hex());
        let mut said = None;
        loop {
            // Asked again while it comes: the node joins the same fetch.
            let pending = self.node.call(GET, self.ask(photo, WAIT_MS));
            let answer = loop {
                let answer = pending.wait_timeout(Duration::from_millis(50));
                if let Some(counts) = self
                    .jobs
                    .as_ref()
                    .and_then(|jobs| jobs.job(&job))
                    .and_then(|j| Some((j.done, j.total?)))
                    && said != Some(counts)
                {
                    said = Some(counts);
                    progress(counts.0, counts.1);
                }
                if let Some(answer) = answer {
                    break answer.map_err(|e| e.message)?;
                }
            };
            match answered(&answer, &photo.hex()) {
                Answered::File(file) => return Ok(file),
                Answered::Not(e) => return Err(e),
                Answered::Coming(_) => {}
            }
        }
    }
}

/// The limit of the originals' cache in GB, from `app`'s settings now
/// ([`CACHE_MAX`], its default when unset).
pub fn cache_max(app: &egui_pop::api::app::AppHandle) -> f64 {
    let store = app.store();
    let store = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    store
        .get(&format!("settings/{CACHE_MAX}"))
        .and_then(|e| e.value.to_json().as_f64())
        .unwrap_or(helios_node_core::shared::DEFAULT_CACHE_MAX_GB)
}

/// The node a fetch's error says offline: `on <node>, offline…`.
pub fn offline_node(error: &str) -> Option<&str> {
    let rest = error.strip_prefix("on ")?;
    let at = rest.find(", offline")?;
    Some(&rest[..at])
}

/// "Fetching from cloudy… 42%".
pub fn fetching_message(node: &str, percent: Option<u64>) -> Message {
    match percent {
        Some(p) => Message::new(
            "gui-remote-fetching-percent",
            "Fetching from { $node }… { $percent }%",
        )
        .with("node", node)
        .with("percent", p),
        None => Message::new("gui-remote-fetching", "Fetching from { $node }…").with("node", node),
    }
}

/// "On cloudy, offline".
pub fn offline_message(node: &str) -> Message {
    Message::new("gui-remote-offline", "On { $node }, offline").with("node", node)
}

/// What the fetch said from its thread.
enum Said {
    /// The large thumbnail rendered by the node holding the photo.
    Large(PathBuf),
    Node(String),
    Bytes(u64, u64),
    Done(Result<PathBuf, String>),
}

/// Where a fetch is, at a frame.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Still coming.
    Waiting,
    /// The original is at hand: open it.
    Ready(PathBuf),
    /// Its node is offline; the viewport says so.
    Offline,
    /// It failed otherwise: why.
    Failed(String),
}

/// A photo's original being fetched for the viewport.
pub struct Fetch {
    /// The photo, by id (hex) and as an image id.
    pub id: String,
    pub image: ImageId,
    /// The node it comes from, by name, once its source said it.
    pub node: Option<String>,
    /// The large thumbnail come ahead of the original, until taken.
    large: Option<PathBuf>,
    said: Receiver<Said>,
    held: u64,
    total: u64,
    ended: bool,
}

impl Fetch {
    /// Starts fetching `image`'s original out of `source`, on a thread
    /// of its own: its large thumbnail asked first (rendered by the node
    /// holding it, [`OriginalSource::large`]), then its node named, then
    /// its bytes as they come.
    pub fn start(source: Arc<dyn OriginalSource>, id: &str, image: ImageId) -> Fetch {
        let (tx, said) = std::sync::mpsc::channel();
        let photo = image;
        let spawned = std::thread::Builder::new()
            .name("helios-remote-original".into())
            .spawn({
                let tx = tx.clone();
                move || {
                    match source.large(&photo) {
                        Ok(file) => {
                            let _ = tx.send(Said::Large(file));
                        }
                        Err(e) => log::debug!(
                            target: "helios::picture",
                            "no large thumbnail of {} ahead of its original: {e}",
                            photo.hex()
                        ),
                    }
                    if let Some(node) = source.node(&photo) {
                        let _ = tx.send(Said::Node(node));
                    }
                    let mut told = |held, total| {
                        let _ = tx.send(Said::Bytes(held, total));
                    };
                    let done = source.original(&photo, &mut told);
                    let _ = tx.send(Said::Done(done));
                }
            });
        if let Err(e) = spawned {
            let _ = tx.send(Said::Done(Err(format!("no thread to fetch on: {e}"))));
        }
        Fetch {
            id: id.to_string(),
            image,
            node: None,
            large: None,
            said,
            held: 0,
            total: 0,
            ended: false,
        }
    }

    /// How far it is, 0 to 1, once the size is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.held as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }

    /// The notice the viewport draws while it comes, once its node is
    /// known.
    pub fn notice(&self, ctx: &egui::Context) -> Option<Notice> {
        let node = self.node.as_deref()?;
        let percent = self.fraction().map(|f| (f * 100.0).floor() as u64);
        Some(Notice {
            icon: FETCHING_ICON,
            name: crate::i18n::text(ctx, fetching_message(node, percent)),
            fraction: Some(self.fraction().unwrap_or(0.0)),
            greyed: false,
        })
    }

    /// Reads what the fetch said since the last frame and draws it in
    /// `viewport`: its progress, or its node offline (the thumbnail
    /// greyed). Where it is now.
    pub fn follow(
        &mut self,
        ctx: &egui::Context,
        viewport: &mut crate::viewport::Viewport,
    ) -> Step {
        let step = self.poll();
        match &step {
            Step::Waiting => {
                viewport.set_notice(self.notice(ctx));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Step::Offline => viewport.set_notice(Some(Notice {
                icon: OFFLINE_ICON,
                name: crate::i18n::text(ctx, offline_message(self.node.as_deref().unwrap_or("?"))),
                fraction: None,
                greyed: true,
            })),
            Step::Ready(_) | Step::Failed(_) => viewport.set_notice(None),
        }
        step
    }

    /// Reads what the fetch said since the last call, with no viewport
    /// (Compare's pictures, `crate::remote_picture`): where it is now.
    pub fn poll(&mut self) -> Step {
        loop {
            match self.said.try_recv() {
                Ok(Said::Large(file)) => self.large = Some(file),
                Ok(Said::Node(node)) => self.node = Some(node),
                Ok(Said::Bytes(held, total)) => {
                    self.held = held;
                    self.total = total;
                }
                Ok(Said::Done(done)) => return self.end(done),
                Err(TryRecvError::Empty) => return Step::Waiting,
                Err(TryRecvError::Disconnected) => {
                    return self.end(Err("the fetch stopped (a panic)".into()));
                }
            }
        }
    }

    fn end(&mut self, done: Result<PathBuf, String>) -> Step {
        self.ended = true;
        match done {
            Ok(file) => Step::Ready(file),
            Err(e) => {
                let Some(node) = offline_node(&e) else {
                    return Step::Failed(e);
                };
                if self.node.is_none() {
                    self.node = Some(node.to_string());
                }
                Step::Offline
            }
        }
    }

    /// The large thumbnail come ahead of the original (the node holding
    /// the photo rendered it), once: the viewport draws it while the
    /// original comes.
    pub fn take_large(&mut self) -> Option<PathBuf> {
        self.large.take()
    }

    /// Whether it ended (ready, offline or failed).
    pub fn ended(&self) -> bool {
        self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_node_answer_is_a_file_coming_or_its_node_offline() {
        let ready = json!({ "answers": { "ab": { "answer": "ready",
            "handle": { "handle": "path", "path": "/l/.cache/helios/originals/ab.cr3" } } } });
        assert_eq!(
            answered(&ready, "ab"),
            Answered::File(PathBuf::from("/l/.cache/helios/originals/ab.cr3"))
        );
        let coming = json!({ "answers": { "ab": { "answer": "coming", "ticket": "photo-1" } },
            "from": { "ab": "cloudy" } });
        assert_eq!(
            answered(&coming, "ab"),
            Answered::Coming(Some("cloudy".into()))
        );
        let offline = json!({ "answers": { "ab": { "answer": "unavailable",
            "reason": { "reason": "node_offline", "node": "cloudy" } } } });
        let Answered::Not(e) = answered(&offline, "ab") else {
            panic!("not offline");
        };
        assert_eq!(e, "on cloudy, offline");
        assert_eq!(offline_node(&e), Some("cloudy"));
        let none = json!({ "answers": { "ab": { "answer": "unavailable",
            "reason": { "reason": "no_copy" } } } });
        assert_eq!(
            answered(&none, "ab"),
            Answered::Not("No copy of this photo is known".into())
        );
        assert!(matches!(answered(&json!({}), "ab"), Answered::Not(_)));
    }

    #[test]
    fn a_thumbnail_answer_is_a_file_its_node_offline_or_why() {
        assert_eq!(
            thumbnail_of(&json!({ "path": "/l/.cache/helios/thumbs/nodes/ab.jpg" })),
            Ok(PathBuf::from("/l/.cache/helios/thumbs/nodes/ab.jpg"))
        );
        let offline = thumbnail_of(&json!({ "node": "cloudy", "offline": true }));
        assert_eq!(offline_node(&offline.unwrap_err()), Some("cloudy"));
        assert_eq!(
            thumbnail_of(&json!({ "error": "refused" })),
            Err("refused".to_string())
        );
    }

    /// A source that records what it was asked, in order.
    struct Recording {
        asked: std::sync::Mutex<Vec<&'static str>>,
    }

    impl OriginalSource for Recording {
        fn large(&self, _: &ImageId) -> Result<PathBuf, String> {
            self.asked.lock().unwrap().push("thumb.1024");
            Ok(PathBuf::from("/l/.cache/helios/thumbs/nodes/ab.1024.jpg"))
        }

        fn node(&self, _: &ImageId) -> Option<String> {
            self.asked.lock().unwrap().push("node");
            Some("cloudy".into())
        }

        fn original(
            &self,
            _: &ImageId,
            progress: &mut dyn FnMut(u64, u64),
        ) -> Result<PathBuf, String> {
            self.asked.lock().unwrap().push("original");
            progress(1, 2);
            Ok(PathBuf::from("/l/.cache/helios/originals/ab.cr3"))
        }
    }

    /// A large view of a photo on another node asks its 1024 px thumbnail
    /// first, drawn before the original comes.
    #[test]
    fn a_large_view_asks_the_1024_thumbnail_before_the_original() {
        let source = Arc::new(Recording {
            asked: std::sync::Mutex::default(),
        });
        let image = ImageId(helios_core::ContentHash::of(b"a photo on cloudy"));
        let mut fetch = Fetch::start(source.clone(), "ab", image);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let step = loop {
            let step = fetch.poll();
            if step != Step::Waiting || std::time::Instant::now() > deadline {
                break step;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(
            step,
            Step::Ready(PathBuf::from("/l/.cache/helios/originals/ab.cr3"))
        );
        assert_eq!(
            *source.asked.lock().unwrap(),
            ["thumb.1024", "node", "original"]
        );
        assert_eq!(
            fetch.take_large(),
            Some(PathBuf::from("/l/.cache/helios/thumbs/nodes/ab.1024.jpg"))
        );
        assert_eq!(fetch.take_large(), None, "taken once");
    }

    #[test]
    fn the_offline_error_names_its_node() {
        assert_eq!(offline_node("on cloudy, offline"), Some("cloudy"));
        assert_eq!(
            offline_node("on cloudy, offline: ssh: connection refused"),
            Some("cloudy")
        );
        assert_eq!(offline_node("no copy of ab at hand"), None);
    }

    #[test]
    fn the_notices_icons_resolve() {
        for icon in [FETCHING_ICON, OFFLINE_ICON] {
            assert!(egui_pop::core::icon::registry::is_known(icon), "{icon}");
        }
    }
}
