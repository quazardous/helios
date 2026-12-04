//! The node-link driver (the design note, sections 4.2 and 7.1, PR 4): a
//! photo's copies on the other nodes of the library, reached over their
//! object link.
//!
//! - **It offers each remote copy**, available while its node is online
//!   (the known node's state in the vault, kept by the link watch and the
//!   fetches), else unavailable with [`Reason::NodeOffline`].
//! - **The layer tries every copy:** an offline node is ranked after the
//!   online ones, and a fetch cut on the way marks its node offline and
//!   fails, so the layer moves on to the next node holding the photo.
//! - **The small thumbnail is served at the holder** when it has
//!   published one (the photo record's `thumb`), without moving the
//!   original.
//! - **The large one (`thumb.1024`) is rendered at the holder** when it
//!   is asked (`objects.rendition`): the node holding the original
//!   renders it into its own thumbnail cache, and only its bytes come
//!   here, into the thumbnails fetched from other nodes
//!   ([`Caches::node_thumb_large`]). Never ahead of an ask: a node at rest
//!   renders nothing. A holder that does not serve it fails the serve,
//!   and the layer moves on to the next offer.
//! - **An original** is fetched into the library's caches
//!   (`.cache/helios/originals`, [`Caches`]) as a node job
//!   ([`shared::original_job`]), so Activity shows it, then read from
//!   there. The cache owner keeps the originals' quota: each fetch's end
//!   evicts what is over it, the file fetched pinned, and a file served
//!   stays pinned a while ([`Caches::served`]).
//!
//! The fetches themselves ([`fetch_original`], [`fetch_thumb`]) are also
//! what `library.original.fetch` and the link watch's thumbnails run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use helios_core::jobs::{Jobs, Progress, Start};
use helios_vault::shared::{DOCS, PHOTO};
use helios_vault::{ImageId, Location, Store, Vault};
use serde_json::{Value, json};

use super::cache::{self, Caches};
use super::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Serving, Tier,
};
use crate::shared;

/// The node-link driver's id.
pub const NODE: &str = "node";

/// The time to a remote copy's first byte, estimated: a request round
/// trip on a LAN.
const FIRST_BYTE_MS: u32 = 100;

/// A copy of a photo on another node, as the vault knows it.
#[derive(Clone, Debug)]
pub(crate) struct Remote {
    /// The known node's id, and its name.
    pub node: String,
    pub name: String,
    pub online: bool,
    pub copy: Location,
}

impl Remote {
    /// The name its original is cached under: the copy's own, for its
    /// extension.
    pub fn file(&self, originals: &Caches, photo: &str) -> PathBuf {
        let name = self
            .copy
            .rel_path
            .clone()
            .unwrap_or_else(|| self.copy.path.clone());
        originals.original(photo, &name)
    }
}

/// The copies of `copies` on nodes this one knows, the online ones
/// first, each kept in its order otherwise.
///
/// # Errors
/// The vault's.
pub(crate) fn remotes<S: Store>(
    vault: &Vault<S>,
    copies: &[Location],
) -> Result<Vec<Remote>, String> {
    let known = vault.known_nodes()?;
    let mut out: Vec<Remote> = copies
        .iter()
        .filter(|c| c.is_remote())
        .filter_map(|copy| {
            let vault_id = shared::node_of(&copy.path)?;
            let (node, doc) = known.iter().find(|(_, d)| d["vault_id"] == vault_id)?;
            Some(Remote {
                node: node.clone(),
                name: doc["name"].as_str().unwrap_or(node).to_string(),
                online: doc["state"] == "online",
                copy: copy.clone(),
            })
        })
        .collect();
    out.sort_by_key(|r| !r.online);
    Ok(out)
}

/// What a fetch over the object link got.
pub(crate) enum Got {
    File(PathBuf),
    /// The link went down on the way: the node is offline now.
    Offline(String),
}

/// The part file a fetch into `file` writes first.
pub(crate) fn part_of(file: &Path) -> PathBuf {
    file.with_extension("part")
}

/// Fetches photo `photo`'s original from known node `node` into `file`,
/// in the originals of `originals`, `progress` told the bytes come,
/// stopped once `stop` says so (an error, the part file left for the
/// caller to remove). A link cut on the way marks the node offline. Once
/// in place, the file is pinned a while ([`Caches::served`]) and the cache
/// owner evicts what is over its quota.
///
/// # Errors
/// The bytes received do not hash to the photo (the part removed), the
/// fetch was stopped, or the file cannot be written.
pub(crate) fn fetch_original<S: Store>(
    vault: &Vault<S>,
    node: &str,
    photo: &ImageId,
    file: PathBuf,
    originals: &Caches,
    progress: &mut dyn FnMut(u64),
    stop: &dyn Fn() -> bool,
) -> Result<Got, String> {
    originals.make(&originals.originals())?;
    let part = part_of(&file);
    match crate::nodes::fetch_until(vault, node, photo, &part, progress, stop) {
        Ok(_) => {}
        Err(e) if stop() => return Err(e),
        // The bytes were wrong, not the link (the part removed).
        Err(e) if e.contains(crate::nodes::MISMATCH) => return Err(e),
        Err(e) => {
            crate::nodes::link_down(vault, node)?;
            return Ok(Got::Offline(e));
        }
    }
    if stop() {
        return Err(crate::nodes::STOPPED.to_string());
    }
    std::fs::rename(&part, &file).map_err(|e| format!("{}: {e}", file.display()))?;
    cache::touch(&file);
    // Handed out next: pinned a while, so this eviction spares it.
    originals.served(&file);
    originals.evict_originals();
    Ok(Got::File(file))
}

/// Fetches thumbnail object `thumb` of photo `photo` (hex) from known
/// node `node` into `dir` (the thumbnails fetched from other nodes, the
/// cache owner's [`Caches::node_thumbs`]), as
/// `<photo>.jpg` ([`shared::remote_thumb`]), and records it: its file.
///
/// # Errors
/// The node cannot be reached or refused, the bytes were wrong, or the
/// file cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "a photo-access driver: the node-link driver keeps the node thumbnails' files"
)]
pub(crate) fn fetch_thumb<S: Store>(
    vault: &Vault<S>,
    node: &str,
    thumb: &ImageId,
    photo: &str,
    dir: &Path,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join(format!("{}.part", thumb.hex()));
    let file = shared::remote_thumb(dir, photo);
    crate::nodes::fetch(vault, node, thumb, &part)?;
    // A rename that fails (the `.part` gone) is this thumbnail's failure,
    // left for the next try, not the end of the caller's round.
    if let Err(e) = std::fs::rename(&part, &file) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("cannot keep {}: {e}", file.display()));
    }
    shared::record_thumb(vault, thumb, photo, &file, false)?;
    Ok(file)
}

/// What the driver reads of the vault for its offers, read again at most
/// every [`NodeLink::FRESH`]: an ask of thousands of photos reads the
/// shared documents once.
#[derive(Default)]
struct Index {
    /// Per photo (hex): the vault id of the node that published its
    /// thumbnail, and the thumbnail's hash.
    thumbs: BTreeMap<String, (String, ImageId)>,
}

/// The node-link driver over `vault`.
pub struct NodeLink<S: Store> {
    vault: Arc<Vault<S>>,
    caches: Arc<Caches>,
    thumbs: Option<PathBuf>,
    jobs: Option<Jobs>,
    index: Mutex<Option<(Instant, Arc<Index>)>>,
}

impl<S: Store> NodeLink<S>
where
    Vault<S>: Send + Sync,
{
    /// How long what it read of the vault is kept.
    pub const FRESH: Duration = Duration::from_secs(2);

    /// The copies on the nodes `vault` knows: originals fetched into
    /// `caches` (within its quota), thumbnails too when `thumbs` (else no
    /// thumbnail served), each original's fetch reported on `jobs`.
    pub fn new(
        vault: Arc<Vault<S>>,
        caches: Arc<Caches>,
        thumbs: bool,
        jobs: Option<Jobs>,
    ) -> Self {
        Self {
            vault,
            thumbs: thumbs.then(|| caches.node_thumbs()),
            caches,
            jobs,
            index: Mutex::default(),
        }
    }

    fn index(&self) -> Arc<Index> {
        let mut held = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, index)) = held.as_ref()
            && at.elapsed() < Self::FRESH
        {
            return index.clone();
        }
        let mut index = Index::default();
        match self.vault.shared_documents(DOCS) {
            Ok(docs) => {
                for (_, d) in docs {
                    let value = &d["value"];
                    if d["kind"] != PHOTO {
                        continue;
                    }
                    if let (Some(image), Some(node), Some(Ok(thumb))) = (
                        value["image"].as_str(),
                        value["node"].as_str(),
                        value["thumb"].as_str().map(ImageId::from_hex),
                    ) {
                        index
                            .thumbs
                            .insert(image.to_string(), (node.to_string(), thumb));
                    }
                }
            }
            Err(e) => log::warn!(target: "helios::node", "photo access: node thumbnails: {e}"),
        }
        let index = Arc::new(index);
        *held = Some((Instant::now(), index.clone()));
        index
    }

    /// The node holding `offer`'s copy, as the vault knows it now.
    fn remote(&self, offer: &Offer) -> Option<Remote> {
        remotes(&self.vault, std::slice::from_ref(&offer.copy))
            .ok()?
            .into_iter()
            .next()
    }

    /// The thumbnail fetched from the holder, when it is here.
    #[expect(
        clippy::disallowed_methods,
        reason = "a photo-access driver: the node-link driver keeps the node thumbnails' files"
    )]
    fn thumb_here(&self, photo: &str) -> Option<PathBuf> {
        let file = shared::remote_thumb(self.thumbs.as_ref()?, photo);
        file.is_file().then_some(file)
    }

    /// The large thumbnail rendered by the holder, when it is here.
    fn large_here(&self, photo: &str) -> Option<PathBuf> {
        self.thumbs.as_ref()?;
        let file = self.caches.node_thumb_large(photo);
        file.is_file().then_some(file)
    }

    /// Asks the holder for the large thumbnail, rendered there from the
    /// original it holds: only the rendition's bytes come.
    fn serve_large(
        &self,
        offer: &Offer,
        remote: &Remote,
        job: &Serving,
    ) -> Result<Handle, ServeError> {
        if let Some(path) = self.large_here(&offer.photo) {
            return Ok(Handle::Path { path });
        }
        let photo = ImageId::from_hex(&offer.photo)
            .map_err(|e| failed(format!("`{}`: {e}", offer.photo)))?;
        let file = self.caches.node_thumb_large(&offer.photo);
        self.caches
            .make(&self.caches.node_thumbs())
            .map_err(failed)?;
        job.progress(0, 0);
        if job.is_cancelled() {
            return Err(ServeError::Cancelled);
        }
        let got = crate::nodes::rendition(
            &self.vault,
            &remote.node,
            &photo,
            Rendition::Thumb1024.as_str(),
            &file,
        );
        if job.is_cancelled() {
            let _ = std::fs::remove_file(part_of(&file));
            if got.is_ok() {
                let _ = std::fs::remove_file(&file);
            }
            return Err(ServeError::Cancelled);
        }
        match got {
            Ok(size) => {
                job.progress(size, size);
                Ok(Handle::Path { path: file })
            }
            Err(e) if e.contains("(offline)") => {
                crate::nodes::link_down(&self.vault, &remote.node).map_err(failed)?;
                Err(ServeError::Failed(Reason::NodeOffline {
                    node: remote.name.clone(),
                    since: None,
                }))
            }
            Err(e) => Err(failed(e)),
        }
    }

    fn serve_original(
        &self,
        offer: &Offer,
        remote: &Remote,
        job: &Serving,
    ) -> Result<Handle, ServeError> {
        let photo = ImageId::from_hex(&offer.photo)
            .map_err(|e| failed(format!("`{}`: {e}", offer.photo)))?;
        let originals = &*self.caches;
        let file = remote.file(originals, &offer.photo);
        if file.is_file() {
            cache::touch(&file);
            originals.served(&file);
            job.progress(offer.copy.size, offer.copy.size);
            if job.is_cancelled() {
                return Err(ServeError::Cancelled);
            }
            return Ok(Handle::Path { path: file });
        }
        let size = offer.copy.size;
        let report = self.jobs.as_ref().map(|jobs| {
            jobs.start(
                Start::new(
                    &shared::original_job(&offer.photo),
                    &format!("Fetching from {}", remote.name),
                    shared::ORIGINAL_JOB,
                )
                .images([offer.photo.clone()])
                .total(size)
                .not_cancellable(),
            )
        });
        let got = fetch_original(
            &self.vault,
            &remote.node,
            &photo,
            file.clone(),
            originals,
            &mut |held| {
                if let Some(report) = &report {
                    report.progress(Progress::new().counts(held, size).item(&offer.photo));
                }
                job.progress(held, size);
            },
            &|| job.is_cancelled(),
        );
        match got {
            Ok(Got::File(file)) => {
                if let Some(report) = &report {
                    report.finished_result(json!({ "path": file }));
                }
                Ok(Handle::Path { path: file })
            }
            _ if job.is_cancelled() => {
                let _ = std::fs::remove_file(part_of(&file));
                if let Some(report) = &report {
                    report.cancelled();
                }
                Err(ServeError::Cancelled)
            }
            Ok(Got::Offline(e)) => {
                if let Some(report) = &report {
                    report.failed(&format!("on {}, offline: {e}", remote.name));
                }
                Err(ServeError::Failed(Reason::NodeOffline {
                    node: remote.name.clone(),
                    since: None,
                }))
            }
            Err(e) => {
                if let Some(report) = &report {
                    report.failed(&e);
                }
                Err(failed(e))
            }
        }
    }

    fn serve_thumb(
        &self,
        offer: &Offer,
        remote: &Remote,
        job: &Serving,
    ) -> Result<Handle, ServeError> {
        if let Some(path) = self.thumb_here(&offer.photo) {
            return Ok(Handle::Path { path });
        }
        let index = self.index();
        let (Some(dir), Some((_, thumb))) = (&self.thumbs, index.thumbs.get(&offer.photo)) else {
            return Err(failed("its node has published no thumbnail of it".into()));
        };
        job.progress(0, 0);
        if job.is_cancelled() {
            return Err(ServeError::Cancelled);
        }
        let part = dir.join(format!("{}.part", thumb.hex()));
        let fetched = fetch_thumb(&self.vault, &remote.node, thumb, &offer.photo, dir);
        if job.is_cancelled() {
            let _ = std::fs::remove_file(&part);
            if let Ok(file) = &fetched {
                let _ = std::fs::remove_file(file);
            }
            return Err(ServeError::Cancelled);
        }
        let file = fetched.map_err(failed)?;
        job.progress(1, 1);
        Ok(Handle::Path { path: file })
    }
}

fn failed(detail: String) -> ServeError {
    ServeError::Failed(Reason::FetchFailed {
        driver: NODE.into(),
        detail,
    })
}

impl<S: Store> Driver for NodeLink<S>
where
    Vault<S>: Send + Sync,
{
    fn id(&self) -> &'static str {
        NODE
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        if !copies.iter().any(Location::is_remote) {
            return Vec::new();
        }
        let hex = photo.hex();
        let remotes = remotes(&self.vault, copies).unwrap_or_else(|e| {
            log::warn!(target: "helios::node", "photo access: known nodes: {e}");
            Vec::new()
        });
        let index = self.index();
        let published = index.thumbs.get(&hex).map(|(node, _)| node.as_str());
        remotes
            .into_iter()
            .map(|remote| {
                let holder = shared::node_of(&remote.copy.path);
                let at_source = self.thumbs.is_some() && holder.as_deref() == published;
                let mut renditions = Vec::new();
                if at_source {
                    renditions.push(Rendition::Thumb256);
                }
                // Every holder renders the large one from its original.
                if self.thumbs.is_some() {
                    renditions.push(Rendition::Thumb1024);
                }
                Offer {
                    driver: NODE.into(),
                    photo: hex.clone(),
                    renditions,
                    cost: Cost {
                        tier: Tier::LanNode,
                        first_byte_ms: FIRST_BYTE_MS,
                        bytes: remote.copy.size,
                    },
                    available: if remote.online {
                        Availability::Yes
                    } else {
                        Availability::No {
                            reason: Reason::NodeOffline {
                                node: remote.name.clone(),
                                since: None,
                            },
                        }
                    },
                    copy: remote.copy,
                }
            })
            .collect()
    }

    fn serve(&self, offer: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError> {
        if let Availability::No { reason } = &offer.available {
            return Err(ServeError::Failed(reason.clone()));
        }
        let Some(remote) = self.remote(offer) else {
            return Err(failed("on a node this one does not know".into()));
        };
        // Gone offline since the offer: said as the offer would.
        if !remote.online {
            return Err(ServeError::Failed(Reason::NodeOffline {
                node: remote.name,
                since: None,
            }));
        }
        match want {
            Rendition::Original | Rendition::Stream => self.serve_original(offer, &remote, job),
            Rendition::Thumb256 if offer.renditions.contains(&want) => {
                self.serve_thumb(offer, &remote, job)
            }
            Rendition::Thumb1024 if offer.renditions.contains(&want) => {
                self.serve_large(offer, &remote, job)
            }
            _ => Err(failed(format!(
                "its node does not serve the {} yet",
                want.as_str()
            ))),
        }
    }

    fn at_hand(&self, offer: &Offer, want: Rendition) -> Option<Handle> {
        match want {
            Rendition::Thumb256 => self
                .thumb_here(&offer.photo)
                .map(|path| Handle::Path { path }),
            Rendition::Thumb1024 => self
                .large_here(&offer.photo)
                .map(|path| Handle::Path { path }),
            _ => None,
        }
    }

    fn source(&self, offer: &Offer) -> String {
        self.remote(offer)
            .map_or_else(|| NODE.to_string(), |r| r.name)
    }

    fn limits(&self) -> Limits {
        // The object socket carries one transfer per connection: two
        // originals in flight, as the remote original's fetch had.
        Limits { per_target: 2 }
    }
}

/// The answer `library.original.fetch` gave for a remote copy, from the
/// node-link driver's fetch: kept for the clients of that command.
pub(crate) fn offline_answer(photo: &str, name: &str, reason: Option<&str>) -> Value {
    match reason {
        Some(reason) => json!({ "photo": photo, "node": name, "offline": true, "reason": reason }),
        None => json!({ "photo": photo, "node": name, "offline": true }),
    }
}
