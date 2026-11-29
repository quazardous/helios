//! Opening a photo whose file is on another node, full size (the loupe,
//! the darkroom): its original is fetched off the interface's thread
//! through `helios_node_core::shared::original` (a copy at hand, the
//! cached original, or the node's over the object link), then opened as
//! any other.
//!
//! - **While it comes**, the viewport draws its large thumbnail with the
//!   [`FETCHING_ICON`] and a bar over it, named "Fetching from cloudy…
//!   42%" (accessible name and tooltip), and the fetch reports as a job
//!   ([`helios_core::jobs`]): the status bar's Activity shows it. Nothing
//!   pops up.
//! - **Its node offline**, the thumbnail is greyed under the
//!   [`OFFLINE_ICON`] (a struck cloud: a node, not a disk unplugged),
//!   named "On cloudy, offline".
//! - **The cache's limit** is the [`CACHE_MAX`] setting (GB), read as
//!   each fetch starts.
//!
//! The fetch goes through [`OriginalSource`], so a test hands a source of
//! its own; the desktop's is [`VaultSource`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use helios_core::Message;
use helios_node_core::shared::Originals;
use helios_vault::{ImageId, Store, Vault};

use crate::viewport::Notice;

/// The icon over a photo whose original is being fetched from its node.
pub const FETCHING_ICON: &str = "phosphor:cloud-arrow-down";
/// The icon over a photo whose node is offline: a struck cloud.
pub const OFFLINE_ICON: &str = "phosphor:cloud-slash";
/// The setting that limits the originals fetched (GB).
pub const CACHE_MAX: &str = helios_node_core::shared::CACHE_MAX;
/// The kind of the job a fetch reports as.
pub const JOB_KIND: &str = "remote-original";

/// Where a photo's original comes from: the seam the desktop's vault
/// fills ([`VaultSource`]) and a test's source stands in for. It is
/// asked on the fetch's thread.
pub trait OriginalSource: Send + Sync {
    /// The file to open `photo` from, `progress` told the bytes come and
    /// the file's size; `on <node>, offline` when its node is not reached.
    ///
    /// # Errors
    /// As `helios_node_core::shared::original`.
    fn original(
        &self,
        photo: &ImageId,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, String>;
}

/// The desktop's source: the catalogue `vault_file`, opened on the
/// fetch's thread (a vault's connection stays on its thread), and its
/// originals' cache beside it.
pub struct VaultSource {
    vault_file: PathBuf,
    originals: Originals,
}

impl VaultSource {
    /// The originals of the catalogue `vault_file`, kept beside it,
    /// limited to `limit` bytes.
    pub fn new(vault_file: &std::path::Path, limit: u64) -> Self {
        Self {
            vault_file: vault_file.to_path_buf(),
            originals: Originals::of(vault_file, limit),
        }
    }
}

impl OriginalSource for VaultSource {
    fn original(
        &self,
        photo: &ImageId,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, String> {
        let store = helios_vault_sqlite::SqliteStore::open(&self.vault_file)?;
        let vault = Vault::new(store);
        helios_node_core::shared::original(&vault, photo, &self.originals, progress)
    }
}

/// The name of the node holding photo `photo` in `vault`, when it is on
/// one it knows.
pub fn node_name<S: Store>(vault: &Vault<S>, photo: &ImageId) -> Option<String> {
    let locations = vault.locations(photo).ok()?;
    let vault_id = locations
        .iter()
        .find_map(|l| helios_node_core::shared::node_of(&l.path))?;
    let nodes = vault.known_nodes().ok()?;
    let (node, doc) = nodes.into_iter().find(|(_, d)| d["vault_id"] == vault_id)?;
    Some(doc["name"].as_str().unwrap_or(&node).to_string())
}

/// The limit of the originals' cache in bytes, from `app`'s settings now
/// ([`CACHE_MAX`], its default when unset).
pub fn cache_limit(app: &egui_pop::api::app::AppHandle) -> u64 {
    let store = app.store();
    let store = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let gb = store
        .get(&format!("settings/{CACHE_MAX}"))
        .and_then(|e| e.value.to_json().as_f64())
        .unwrap_or(helios_node_core::shared::DEFAULT_CACHE_MAX_GB);
    helios_node_core::shared::cache_max_bytes(gb)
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
    /// The node it comes from, by name.
    pub node: String,
    said: Receiver<Said>,
    held: u64,
    total: u64,
    report: Option<helios_core::jobs::Report>,
    ended: bool,
}

impl Fetch {
    /// Starts fetching `image`'s original, from node `node` (its name),
    /// out of `source` on a thread of its own, reported as a job on
    /// `jobs` (titled with `title`) when given.
    pub fn start(
        source: Arc<dyn OriginalSource>,
        id: &str,
        image: ImageId,
        node: String,
        jobs: Option<&helios_core::jobs::Jobs>,
        title: &str,
    ) -> Fetch {
        let report = jobs.map(|jobs| {
            jobs.start(
                helios_core::jobs::Start::new(&format!("{JOB_KIND}-{id}"), title, JOB_KIND)
                    .images([id.to_string()])
                    .not_cancellable(),
            )
        });
        let (tx, said) = std::sync::mpsc::channel();
        let photo = image.clone();
        let spawned = std::thread::Builder::new()
            .name("helios-remote-original".into())
            .spawn({
                let tx = tx.clone();
                move || {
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
            node,
            said,
            held: 0,
            total: 0,
            report,
            ended: false,
        }
    }

    /// How far it is, 0 to 1, once the size is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.held as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }

    /// The notice the viewport draws while it comes.
    pub fn notice(&self, ctx: &egui::Context) -> Notice {
        let percent = self.fraction().map(|f| (f * 100.0).floor() as u64);
        Notice {
            icon: FETCHING_ICON,
            name: crate::i18n::text(ctx, fetching_message(&self.node, percent)),
            fraction: Some(self.fraction().unwrap_or(0.0)),
            greyed: false,
        }
    }

    /// Reads what the fetch said since the last frame and draws it in
    /// `viewport`: its progress, or its node offline (the thumbnail
    /// greyed). Where it is now.
    pub fn follow(
        &mut self,
        ctx: &egui::Context,
        viewport: &mut crate::viewport::Viewport,
    ) -> Step {
        let mut step = Step::Waiting;
        loop {
            match self.said.try_recv() {
                Ok(Said::Bytes(held, total)) => {
                    self.held = held;
                    self.total = total;
                }
                Ok(Said::Done(done)) => {
                    step = self.end(done);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    step = self.end(Err("the fetch stopped (a panic)".into()));
                    break;
                }
            }
        }
        match &step {
            Step::Waiting => {
                if let Some(r) = &self.report
                    && self.total > 0
                {
                    r.progress(
                        helios_core::jobs::Progress::new()
                            .counts(self.held, self.total)
                            .item(&self.id),
                    );
                }
                viewport.set_notice(Some(self.notice(ctx)));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Step::Offline => viewport.set_notice(Some(Notice {
                icon: OFFLINE_ICON,
                name: crate::i18n::text(ctx, offline_message(&self.node)),
                fraction: None,
                greyed: true,
            })),
            Step::Ready(_) | Step::Failed(_) => viewport.set_notice(None),
        }
        step
    }

    fn end(&mut self, done: Result<PathBuf, String>) -> Step {
        self.ended = true;
        match done {
            Ok(file) => {
                if let Some(r) = &self.report {
                    r.finished_result(serde_json::json!({ "path": file }));
                }
                Step::Ready(file)
            }
            Err(e) => {
                if let Some(r) = &self.report {
                    r.failed(&e);
                }
                let Some(node) = offline_node(&e) else {
                    return Step::Failed(e);
                };
                if self.node == "?" {
                    self.node = node.to_string();
                }
                Step::Offline
            }
        }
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
