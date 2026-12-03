//! The pictures of photos held only on another node, for the displays
//! that draw them (Compare's panes): the photo's original is fetched
//! through its node (`library.original.fetch`, as the darkroom does,
//! [`crate::remote_original`]), then its thumbnail and large entry are
//! read from that file into the thumbnail cache, as any photo's.
//!
//! Before, such a photo had no copy at hand and no thumbnail until the
//! link watch fetched one after its whole library exchange, which for a
//! NAS's first exchange takes hours: Compare drew the file type's
//! placeholder ("JPG") and said nothing. Each step is now recorded where
//! every display reads it ([`crate::no_picture`]): fetching, its node
//! offline, the fetch failed.

use std::collections::VecDeque;
use std::sync::Arc;

use helios_thumbs::{Job, Loader};
use helios_vault::ImageId;

use crate::library::Library;
use crate::no_picture::NoPicture;
use crate::remote_original::{Fetch, OriginalSource, Step};

/// How many originals are fetched at once.
pub const AT_ONCE: usize = 2;

/// How many thumbnails one request to the node fetches.
pub const THUMBS_AT_ONCE: usize = 32;

/// A batch of thumbnails asked of the node: each photo's file, or why
/// not.
type Thumbnails = Vec<(String, Result<std::path::PathBuf, String>)>;

/// The pictures being fetched from other nodes.
pub struct Pictures {
    source: Arc<dyn OriginalSource>,
    fetches: Vec<Fetch>,
    queued: VecDeque<String>,
    /// The grid's thumbnails to fetch, and the batch on its way.
    thumbnails: VecDeque<String>,
    batch: Option<std::sync::mpsc::Receiver<Thumbnails>>,
}

impl Pictures {
    /// Fetches out of `source` (the desktop's node,
    /// [`crate::remote_original::NodeSource`]).
    pub fn new(source: Arc<dyn OriginalSource>) -> Self {
        Self {
            source,
            fetches: Vec::new(),
            queued: VecDeque::new(),
            thumbnails: VecDeque::new(),
            batch: None,
        }
    }

    /// Takes the pictures `library`'s displays wanted, starts their
    /// fetches ([`AT_ONCE`] at a time), and reads how those running went:
    /// a picture fetched is read into the thumbnails by `loader`, a fetch
    /// that ended without it says why. Whether any is still on its way.
    pub fn follow(&mut self, library: &mut Library, loader: Option<&Loader>) -> bool {
        self.queued.extend(library.take_picture_requests());
        while self.fetches.len() < AT_ONCE {
            let Some(id) = self.queued.pop_front() else {
                break;
            };
            match ImageId::from_hex(&id) {
                Ok(image) => self
                    .fetches
                    .push(Fetch::start(self.source.clone(), &id, image)),
                Err(reason) => library.picture_not_fetched(&id, NoPicture::FetchFailed { reason }),
            }
        }
        let mut i = 0;
        while i < self.fetches.len() {
            let step = self.fetches[i].poll();
            if step == Step::Waiting {
                let f = &self.fetches[i];
                if let Some(node) = &f.node {
                    library.set_no_picture(
                        &f.id,
                        Some(NoPicture::Fetching {
                            node: Some(node.clone()),
                        }),
                    );
                }
                i += 1;
                continue;
            }
            let f = self.fetches.remove(i);
            match step {
                Step::Ready(path) => {
                    if let Some(loader) = loader {
                        loader.load([Job {
                            id: f.id.clone(),
                            path: Some(path),
                        }]);
                    }
                    library.picture_fetched(&f.id);
                }
                Step::Offline => library.picture_not_fetched(
                    &f.id,
                    NoPicture::Offline {
                        node: f.node.unwrap_or_else(|| "?".into()),
                    },
                ),
                Step::Failed(reason) => {
                    library.picture_not_fetched(&f.id, NoPicture::FetchFailed { reason });
                }
                Step::Waiting => {}
            }
        }
        self.follow_thumbnails(library, loader);
        !self.fetches.is_empty()
            || !self.queued.is_empty()
            || self.batch.is_some()
            || !self.thumbnails.is_empty()
    }

    /// The grid's cells awaiting their node's thumbnail: fetched by
    /// batches of [`THUMBS_AT_ONCE`] off this thread, each one that came
    /// read by `loader`, each one that did not said.
    fn follow_thumbnails(&mut self, library: &mut Library, loader: Option<&Loader>) {
        self.thumbnails.extend(library.take_thumbnail_requests());
        if let Some(batch) = &self.batch {
            let got = match batch.try_recv() {
                Ok(got) => got,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Vec::new(),
            };
            self.batch = None;
            for (id, got) in got {
                match got {
                    Ok(path) => {
                        if let Some(loader) = loader {
                            loader.load([Job {
                                id: id.clone(),
                                path: Some(path),
                            }]);
                        }
                        library.thumbnail_fetched(&id);
                    }
                    Err(e) => library.picture_not_fetched(&id, not_fetched(e)),
                }
            }
        }
        if self.thumbnails.is_empty() {
            return;
        }
        let n = self.thumbnails.len().min(THUMBS_AT_ONCE);
        let photos: Vec<String> = self.thumbnails.drain(..n).collect();
        let source = self.source.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("helios-node-thumbnails".into())
            .spawn(move || {
                let _ = tx.send(source.thumbnails(&photos));
            });
        match spawned {
            Ok(_) => self.batch = Some(rx),
            Err(e) => {
                log::warn!(target: "helios::picture", "no thread to fetch thumbnails on: {e}");
            }
        }
    }
}

/// Why a fetch did not bring a picture: its node offline, or the error.
fn not_fetched(error: String) -> NoPicture {
    match crate::remote_original::offline_node(&error) {
        Some(node) => NoPicture::Offline {
            node: node.to_string(),
        },
        None => NoPicture::FetchFailed { reason: error },
    }
}
