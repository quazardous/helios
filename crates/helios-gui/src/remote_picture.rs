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

use helios_vault::ImageId;

use crate::library::Library;
use crate::no_picture::NoPicture;
use crate::remote_original::{Fetch, OriginalSource, Step};
use crate::thumbnails::Loader;

/// How many originals are fetched at once.
pub const AT_ONCE: usize = 2;

/// The pictures being fetched from other nodes.
pub struct Pictures {
    source: Arc<dyn OriginalSource>,
    fetches: Vec<Fetch>,
    queued: VecDeque<String>,
}

impl Pictures {
    /// Fetches out of `source` (the desktop's node,
    /// [`crate::remote_original::NodeSource`]).
    pub fn new(source: Arc<dyn OriginalSource>) -> Self {
        Self {
            source,
            fetches: Vec::new(),
            queued: VecDeque::new(),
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
                        loader.load_from(&f.id, path);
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
        !self.fetches.is_empty() || !self.queued.is_empty()
    }
}
