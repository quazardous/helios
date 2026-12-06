//! The library's thumbnails: the cache beside the catalogue and the pool
//! that fills the library from it (see `helios_thumbs`).
//!
//! The pool's jobs carry a photo's id, never a path: on a cache miss it
//! asks the node's photo-access layer (`photo.get`,
//! `helios.photo.rendition.get`, [`LayerSource`]) for the photo's
//! thumbnail, wherever its copy is (a disk here, a card, another node),
//! and a photo with no picture comes back with the layer's [`Reason`], so
//! the grid's cell tells a node offline from a file that cannot be read.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use helios_node_core::photo_access::scheduler::Visible;
use helios_node_core::photo_access::{
    Reason, Rendition,
    command::{FORGET, GET, VISIBLE},
};
use helios_thumbs::{Found, Job, Outcome, Purpose, Source, ThumbCache};
use serde_json::{Value, json};

use crate::shell::Shell;

/// The pool filling the library's thumbnails, its photos' reasons the
/// photo-access layer's.
pub type Loader = helios_thumbs::Loader<Reason>;

/// The setting that limits the cache's size, in MiB.
pub const CACHE_LIMIT: &str = "system.cache.thumbnails";

/// The cache's size limit, in bytes, from the resolved settings (a
/// machine setting: the machine's layer, or `--set`).
pub fn cache_limit(settings: &crate::config::Settings) -> u64 {
    settings.mib(CACHE_LIMIT)
}

/// Opens the cache of the library whose catalogue is `vault_file`
/// (`.cache/helios/thumbs` beside it, by the library's cache owner),
/// without listing its folder: the pool's
/// threads list it, so the interface thread never waits for it. It is
/// attached to the process's cache service.
///
/// # Errors
/// Its folder cannot be made.
pub fn open_cache(vault_file: &Path, limit: u64) -> Result<Arc<ThumbCache>, String> {
    let file = std::path::absolute(vault_file).unwrap_or_else(|_| vault_file.to_path_buf());
    let cache = ThumbCache::open_unlisted(
        &helios_node_core::photo_access::cache::Caches::of(&file).thumbs(),
        limit,
    )
    .map(Arc::new)?;
    // Counted on the Caches page, cleared by "Clear caches".
    cache.attach();
    Ok(cache)
}

/// How long one ask of thumbnails waits for those that come (rendered
/// from a file here, fetched from another node), in milliseconds.
pub const WAIT_MS: u64 = 30_000;

/// Asks the layer: `photo.get`'s params, its answer or why not.
pub type Ask = dyn Fn(Value) -> Result<Value, String> + Send + Sync;

/// The driver named when the ask itself failed: none (its words then
/// say "Could not fetch it: …", not the name of an inner layer).
const LAYER: &str = "";

/// The pool's source on the desktop: the node's photo-access layer,
/// asked `thumb.256` or `thumb.1024` for a batch of photos (`photo.get`,
/// as the CLI and agents ask it). Each answer is the file the layer
/// handed (the thumbnail rendered here into the library's cache, or the
/// one fetched from the node holding the photo), or its reason.
pub struct LayerSource {
    ask: Arc<Ask>,
    /// Where the thumbnails fetched from other nodes are: a photo whose
    /// thumbnail comes from there has its large one rendered only when
    /// asked, never filled ahead.
    nodes: Option<PathBuf>,
    /// Asks the layer to drop photos' renditions (`photo.forget`'s
    /// params): what a thumbnail made again starts from.
    forget: Option<Arc<Ask>>,
}

impl LayerSource {
    /// The layer asked through `ask`, the other nodes' thumbnails in
    /// `nodes` (the library's cache owner's `node_thumbs`).
    pub fn new(ask: Arc<Ask>, nodes: Option<PathBuf>) -> Self {
        Self {
            ask,
            nodes,
            forget: None,
        }
    }

    /// The layer told to drop photos' renditions through `forget`
    /// (`photo.forget`'s params) before their thumbnails are made again.
    #[must_use]
    pub fn with_forget(mut self, forget: Arc<Ask>) -> Self {
        self.forget = Some(forget);
        self
    }

    /// The layer of the node behind `node`, the library's thumbnails in
    /// `cache`.
    pub fn of_node(node: Arc<helios_inspect::client::Client>, cache: Option<&ThumbCache>) -> Self {
        let nodes = cache
            .and_then(|c| c.dir().parent())
            .map(|root| helios_node_core::photo_access::cache::Caches::at(root).node_thumbs());
        let forget = node.clone();
        Self::new(
            Arc::new(move |params| node.request(GET, params).map_err(|e| e.message)),
            nodes,
        )
        .with_forget(Arc::new(move |params| {
            forget.request(FORGET, params).map_err(|e| e.message)
        }))
    }

    /// What `photo.get` answered for photo `id`.
    fn answered(&self, answer: &Value, id: &str) -> Result<Found, Reason> {
        let failed = |detail: String| Reason::FetchFailed {
            driver: LAYER.into(),
            detail,
        };
        let one = &answer["answers"][id];
        match one["answer"].as_str() {
            Some("ready") => match one["handle"]["path"].as_str() {
                Some(path) => {
                    let file = PathBuf::from(path);
                    let fill = !self.nodes.as_ref().is_some_and(|n| file.starts_with(n));
                    Ok(Found { file, fill })
                }
                None => Err(failed(format!("`{GET}` answered no file"))),
            },
            // Still coming after the wait: said as it comes, from where.
            Some("coming") => Err(Reason::Coming {
                from: answer["from"][id].as_str().unwrap_or_default().to_string(),
                done: 0,
                total: 0,
            }),
            Some("unavailable") => match serde_json::from_value(one["reason"].clone()) {
                Ok(reason) => Err(reason),
                Err(e) => Err(failed(format!("`{GET}`: {e}"))),
            },
            _ => Err(failed(format!("`{GET}` answered nothing for {id}"))),
        }
    }
}

impl Source for LayerSource {
    type Why = Reason;

    fn pictures(
        &self,
        ids: &[String],
        size: u32,
        purpose: Purpose,
    ) -> Vec<(String, Result<Found, Reason>)> {
        let rendition = if size > helios_thumbs::SMALL {
            Rendition::Thumb1024
        } else {
            Rendition::Thumb256
        };
        let purpose = match purpose {
            Purpose::Show => "show",
            Purpose::Fill => "fill",
        };
        // Pending until answered: a display drawing a smaller rendition
        // of one of them shows its loader meanwhile.
        let asking = crate::renditions::pending().ask(ids, rendition);
        let mut params = json!({
            "photos": ids,
            "rendition": rendition.as_str(),
            "purpose": purpose,
            "wait": WAIT_MS,
        });
        // The grid's cells: dropped by the layer before they start once
        // they leave its sight (said back as `Reason::Queued`, asked
        // again by the pool).
        if rendition == Rendition::Thumb256 && purpose == "show" {
            params["view"] = json!(crate::library::GRID_VIEW);
        }
        let asked = (self.ask)(params);
        drop(asking);
        ids.iter()
            .map(|id| {
                let got = match &asked {
                    Ok(answer) => self.answered(answer, id),
                    Err(e) => Err(Reason::FetchFailed {
                        driver: LAYER.into(),
                        detail: e.clone(),
                    }),
                };
                (id.clone(), got)
            })
            .collect()
    }

    fn forget(&self, ids: &[String]) {
        if let Some(forget) = &self.forget
            && let Err(e) = forget(json!({ "photos": ids }))
        {
            log::warn!(target: "helios::thumbs", "`{FORGET}`: {e}");
        }
    }
}

/// A source of the files at hand, each photo's given (a test, the
/// thumbnail benchmark: no node to ask): a file here is read, a copy on
/// another node awaits its node's thumbnail, a photo with no file has no
/// copy.
pub struct Files {
    files: std::collections::HashMap<String, PathBuf>,
}

impl Files {
    /// The files `files` (id, path).
    pub fn new(files: &[(String, PathBuf)]) -> Arc<Self> {
        Arc::new(Self {
            files: files.iter().cloned().collect(),
        })
    }
}

impl Source for Files {
    type Why = Reason;

    fn pictures(&self, ids: &[String], _: u32, _: Purpose) -> Vec<(String, Result<Found, Reason>)> {
        ids.iter()
            .map(|id| {
                let got = match self.files.get(id) {
                    Some(p) if helios_vault::is_remote(p) => Err(Reason::Awaiting {
                        node: String::new(),
                    }),
                    Some(p) => Ok(Found {
                        file: p.clone(),
                        fill: true,
                    }),
                    None => Err(Reason::NoCopy),
                };
                (id.clone(), got)
            })
            .collect()
    }
}

/// Starts filling the library's thumbnails: every image without one, the
/// cache first (an offline photo shows its cached thumbnail), `source`
/// asked on a miss (the desktop's: [`LayerSource`]), the cells in view
/// first. Cells whose textures were freed (beyond the textures' budget)
/// are read again from the cache when they come back in view; Compare
/// asks the cache's large entries for its first paint. The pool stops
/// when the returned loader is dropped.
pub fn start(
    shell: &Shell,
    cache: Option<Arc<ThumbCache>>,
    source: Arc<dyn Source<Why = Reason>>,
) -> Loader {
    let sink = shell.library_thumbnails();
    let cache_for_frames = cache.clone();
    let loader = Loader::start(
        cache,
        helios_thumbs::workers(),
        source,
        move |id, outcome| match outcome {
            Outcome::Thumb(rgb) => sink.send_srgb(id.to_string(), rgb),
            Outcome::Large(rgb) => sink.send_large(id.to_string(), rgb),
            // The placeholder, its reason said over it and logged once by
            // the library (`crate::no_picture`).
            Outcome::Missing(why) => sink.send_missing(id.to_string(), why),
        },
    );
    let mut library = shell.library_mut();
    // The cells drawn without a thumbnail are read from the cache on the
    // frame that drew them; the pool reads the rest.
    library.set_thumb_cache(cache_for_frames);
    // A placeholder shown for a photo with no picture then (its node
    // offline, its thumbnail not come yet) is asked again.
    let again: Vec<String> = library
        .entries
        .iter()
        .filter(|e| library.has_placeholder(&e.id) && library.no_picture(&e.id).is_some())
        .map(|e| e.id.clone())
        .collect();
    for id in &again {
        library.forget_placeholder(id);
    }
    let jobs: Vec<Job> = library
        .entries
        .iter()
        .filter(|e| !library.has_thumbnail(&e.id))
        .map(|e| Job::new(e.id.clone()))
        .collect();
    loader.load(jobs);
    // The cells already in view, then each change of them.
    loader.prefer(&library.in_view());
    library.set_on_view(loader.preferrer());
    library.set_on_large(loader.larger());
    // The cells first shown: the time to the first screen, logged.
    let first = loader.first_screener();
    library.set_on_visible(move |visible| first(&visible.ids));
    loader
}

/// How often the grid tells the layer what it shows, at most: a scroll's
/// frames are folded into one declaration, the last one always sent.
pub const VISIBLE_EVERY: Duration = Duration::from_millis(100);

/// Tells the photo-access layer what the grid shows through `declare`
/// (`photo.visible`'s params, on a thread of its own, at most every
/// [`VISIBLE_EVERY`]), so the photos in sight are fetched first and those
/// that scrolled away are dropped before they start; and `loader` the
/// first screen, for its time.
pub fn publish_visible(shell: &Shell, loader: &Loader, declare: Arc<Ask>) {
    let send = debounced(declare, VISIBLE_EVERY);
    let first = loader.first_screener();
    shell.library_mut().set_on_visible(move |visible| {
        first(&visible.ids);
        send(visible);
    });
}

/// Hands each declaration to `declare` on a thread of its own: the first
/// of a burst waits `every` for the others, and the last of them is sent.
pub fn debounced(declare: Arc<Ask>, every: Duration) -> impl Fn(&Visible) + 'static {
    let (tx, rx) = std::sync::mpsc::channel::<Visible>();
    let spawned = std::thread::Builder::new()
        .name("helios-visible".into())
        .spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                let until = Instant::now() + every;
                let mut open = true;
                loop {
                    let left = until.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(left) {
                        Ok(newer) => latest = newer,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            open = false;
                            break;
                        }
                    }
                }
                match serde_json::to_value(&latest) {
                    Ok(params) => {
                        if let Err(e) = declare(params) {
                            log::debug!(target: "helios::thumbs", "`{VISIBLE}`: {e}");
                        }
                    }
                    Err(e) => log::debug!(target: "helios::thumbs", "`{VISIBLE}`: {e}"),
                }
                if !open {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!(target: "helios::thumbs", "no thread to say what the grid shows: {e}");
    }
    move |visible: &Visible| {
        let _ = tx.send(visible.clone());
    }
}

/// `photo.visible` asked of the node behind `node`.
pub fn declare_to(node: Arc<helios_inspect::client::Client>) -> Arc<Ask> {
    Arc::new(move |params| node.request(VISIBLE, params).map_err(|e| e.message))
}

/// Asks again the thumbnails of the photos `ids`, fetched from other
/// nodes since (the link watch's `helios.node.thumbs.arrived`): a cell
/// that shows its placeholder, or nothing yet, gets the thumbnail, with
/// no restart. How many were asked.
pub fn arrived(shell: &mut Shell, loader: &Loader, ids: &[String]) -> usize {
    let mut library = shell.library_mut();
    let known: Vec<String> = ids
        .iter()
        .filter(|id| library.entry(id).is_some())
        .cloned()
        .collect();
    for id in &known {
        library.forget_placeholder(id);
    }
    let jobs: Vec<Job> = known
        .into_iter()
        .filter(|id| !library.has_thumbnail(id))
        .map(Job::new)
        .collect();
    let asked = jobs.len();
    loader.load(jobs);
    asked
}

/// Hands the thumbnails the library was asked to make again
/// (`renditions.regenerate`) to `loader`, which drops them on each tier
/// and reads them anew on its threads: how many.
pub fn regenerate(shell: &mut Shell, loader: &Loader) -> usize {
    let again = shell.library_mut().take_regenerate();
    let n = again.len();
    if n > 0 {
        loader.regenerate(again);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(answer: Value) -> LayerSource {
        LayerSource::new(
            Arc::new(move |_| Ok(answer.clone())),
            Some(PathBuf::from("/l/.cache/helios/thumbs/nodes")),
        )
    }

    fn ask(source: &LayerSource, size: u32) -> Result<Found, Reason> {
        source
            .pictures(&["ab".to_string()], size, Purpose::Show)
            .remove(0)
            .1
    }

    #[test]
    fn the_layer_s_answers_become_files_or_reasons() {
        let ready = |path: &str| {
            json!({ "answers": { "ab": { "answer": "ready",
                "handle": { "handle": "path", "path": path } } } })
        };
        let here = ask(&source(ready("/l/.cache/helios/thumbs/ab/ab.256.jpg")), 256).unwrap();
        assert!(here.fill, "rendered here: its large one filled ahead");
        let node = ask(&source(ready("/l/.cache/helios/thumbs/nodes/ab.jpg")), 256).unwrap();
        assert!(
            !node.fill,
            "a node's thumbnail: its large one only when asked"
        );
        let offline = json!({ "answers": { "ab": { "answer": "unavailable",
            "reason": { "reason": "node_offline", "node": "cloudy" } } } });
        assert_eq!(
            ask(&source(offline), 256),
            Err(Reason::NodeOffline {
                node: "cloudy".into(),
                since: None
            })
        );
        let coming = json!({ "answers": { "ab": { "answer": "coming", "ticket": "t1" } },
            "from": { "ab": "cloudy" } });
        assert!(matches!(
            ask(&source(coming), 1024),
            Err(Reason::Coming { from, .. }) if from == "cloudy"
        ));
    }

    #[test]
    fn the_grid_tells_offline_from_unreadable() {
        let offline = Reason::NodeOffline {
            node: "cloudy".into(),
            since: None,
        };
        let unreadable = Reason::Unreadable {
            detail: "truncated".into(),
        };
        assert_ne!(offline.icon(), unreadable.icon());
        assert_ne!(offline.kind(), unreadable.kind());
        assert_eq!(
            crate::no_picture::words(&offline).english,
            "On cloudy, offline"
        );
        assert_eq!(
            crate::no_picture::words(&unreadable).english,
            "Its file cannot be read: truncated"
        );
    }
}
