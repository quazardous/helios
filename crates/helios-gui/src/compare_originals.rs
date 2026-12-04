//! The originals Compare renders from: its head renders (a raw drawn
//! from its head version's edit) and the versions strips' renders ask
//! the photo-access layer for the photo's original (`photo.get`,
//! `helios.photo.rendition.get`, through
//! [`crate::remote_original::OriginalSource`]), wherever its copy is: a
//! disk here, a card, the cached original, or another node.
//!
//! - **At hand:** the layer hands its file, rendered at once.
//! - **On another node:** its fetch is followed ([`Fetch`]), the pane
//!   drawing its 1024 px thumbnail meanwhile (the thumbnail pool asks the
//!   layer `thumb.1024`, rendered by the node holding the photo) with
//!   "Fetching from cloudy…" over it; the render runs once the original
//!   is here.
//! - **Cannot come** (a card unplugged, its node offline, no copy known):
//!   the layer's reason is said over the pane and on the grid's cell
//!   ([`crate::no_picture`]), not as an error note.
//!
//! Fetches from other nodes are bounded: [`AT_ONCE`] originals at a time,
//! at most [`QUEUED_MAX`] photos waiting behind them. A photo pushed out
//! of the queue (the grid's version cells scrolled past) has its asks set
//! aside, asked again if it is drawn again.
//!
//! Before, the desktop's own pick of a file filtered out a copy on
//! another node, so a node-only raw said "no copy of image … is present",
//! as a deleted one did, and a separate follower fetched originals only
//! to read thumbnails from them.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use helios_node_core::photo_access::Reason;
use helios_vault::ImageId;

use crate::head_render::VersionJob;
use crate::library::Library;
use crate::no_picture::NoPicture;
use crate::remote_original::{Fetch, Located, OriginalSource, Step};

/// How many originals are fetched from other nodes at once.
pub const AT_ONCE: usize = 2;

/// How many photos wait at most for a fetch: past it, the oldest's asks
/// are set aside.
pub const QUEUED_MAX: usize = 8;

/// A render waiting for a photo's original.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Want {
    /// Its head version, at this longest side (Compare's pane).
    Head(u32),
    /// One of its versions, at this longest side (a versions strip).
    Version(String, u32),
}

/// A photo whose original is waited for, and the renders waiting on it.
struct Waiting {
    id: String,
    image: ImageId,
    wants: Vec<Want>,
}

/// The renders whose original is at hand: the host runs them.
#[derive(Debug, Default, PartialEq)]
pub struct Ready {
    /// Head renders: (image, longest side, its original's file).
    pub heads: Vec<(String, u32, PathBuf)>,
    /// Version renders.
    pub versions: Vec<VersionJob>,
    /// Whether an original is still on its way (the host repaints to
    /// follow it).
    pub busy: bool,
}

/// Compare's originals, asked of the layer behind its source.
pub struct Originals {
    source: Arc<dyn OriginalSource>,
    fetches: Vec<(Fetch, Vec<Want>)>,
    queued: VecDeque<Waiting>,
}

impl Originals {
    /// Asks `source` (the desktop's node,
    /// [`crate::remote_original::NodeSource`]).
    pub fn new(source: Arc<dyn OriginalSource>) -> Self {
        Self {
            source,
            fetches: Vec::new(),
            queued: VecDeque::new(),
        }
    }

    /// Takes the head and version renders `library` asked since the last
    /// call, asks the layer for their originals, and follows the fetches
    /// under way: the renders whose original is at hand, for the host to
    /// run; each photo's reason said in `library` while it comes, or when
    /// it cannot.
    pub fn follow(&mut self, library: &mut Library) -> Ready {
        let mut ready = Ready::default();
        for (id, size) in library.take_head_requests() {
            self.ask(library, &mut ready, &id, Want::Head(size));
        }
        for (id, version, size) in library.take_version_requests() {
            self.ask(library, &mut ready, &id, Want::Version(version, size));
        }
        self.start_queued(library, &mut ready);
        self.poll(library, &mut ready);
        ready.busy = !self.fetches.is_empty() || !self.queued.is_empty();
        ready
    }

    /// Asks the original of photo `id` for `want`.
    fn ask(&mut self, library: &mut Library, ready: &mut Ready, id: &str, want: Want) {
        // Already waited for: the render joins it.
        if let Some((_, wants)) = self.fetches.iter_mut().find(|(f, _)| f.id == id) {
            wants.push(want);
            return;
        }
        if let Some(w) = self.queued.iter_mut().find(|w| w.id == id) {
            w.wants.push(want);
            return;
        }
        let Ok(image) = ImageId::from_hex(id) else {
            let why = NoPicture::Unavailable(Reason::NoCopy);
            return answer(library, ready, id, vec![want], Answer::No(why));
        };
        let waiting = Waiting {
            id: id.to_string(),
            image,
            wants: vec![want],
        };
        // A copy the library knows on another node waits its turn while
        // [`AT_ONCE`] fetches run: its ask starts a fetch. Any other is
        // asked now, a file at hand rendered at once.
        if library.on_node(id).is_some() && self.fetches.len() >= AT_ONCE {
            self.queued.push_back(waiting);
            while self.queued.len() > QUEUED_MAX {
                if let Some(old) = self.queued.pop_front() {
                    answer(library, ready, &old.id, old.wants, Answer::SetAside);
                }
            }
        } else {
            self.locate(library, ready, waiting);
        }
    }

    /// Asks the layer where `waiting`'s original is, without waiting.
    fn locate(&mut self, library: &mut Library, ready: &mut Ready, waiting: Waiting) {
        let Waiting { id, image, wants } = waiting;
        match self.source.locate(&image) {
            Located::File(file) => answer(library, ready, &id, wants, Answer::File(file)),
            Located::Coming => {
                library.set_no_picture(&id, Some(NoPicture::Fetching { node: None }));
                let fetch = Fetch::start(self.source.clone(), &id, image);
                self.fetches.push((fetch, wants));
            }
            Located::Unavailable(reason) => {
                let why = crate::thumbnails::no_picture(reason).unwrap_or(NoPicture::Awaiting);
                answer(library, ready, &id, wants, Answer::No(why));
            }
        }
    }

    /// Asks the photos queued, while fewer than [`AT_ONCE`] fetches run.
    fn start_queued(&mut self, library: &mut Library, ready: &mut Ready) {
        while self.fetches.len() < AT_ONCE {
            let Some(waiting) = self.queued.pop_front() else {
                break;
            };
            self.locate(library, ready, waiting);
        }
    }

    /// Reads how the fetches under way went.
    fn poll(&mut self, library: &mut Library, ready: &mut Ready) {
        let mut i = 0;
        while i < self.fetches.len() {
            let step = self.fetches[i].0.poll();
            if step == Step::Waiting {
                let f = &self.fetches[i].0;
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
            let (f, wants) = self.fetches.remove(i);
            let got = match step {
                Step::Ready(file) => Answer::File(file),
                Step::Offline => Answer::No(NoPicture::Offline {
                    node: f.node.unwrap_or_else(|| "?".into()),
                }),
                Step::Failed(reason) => Answer::No(NoPicture::FetchFailed { reason }),
                Step::Waiting => Answer::SetAside,
            };
            answer(library, ready, &f.id, wants, got);
        }
    }
}

/// What came of a photo's original.
enum Answer {
    /// At hand: its file.
    File(PathBuf),
    /// It cannot come now: why.
    No(NoPicture),
    /// Its asks set aside (pushed out of the queue).
    SetAside,
}

/// Hands `wants`, waiting on photo `id`'s original, what came of it: the
/// renders to run, or why they are not.
fn answer(library: &mut Library, ready: &mut Ready, id: &str, wants: Vec<Want>, got: Answer) {
    if let Answer::File(_) = &got {
        library.original_at_hand(id);
    }
    for want in wants {
        match (&got, want) {
            (Answer::File(path), Want::Head(size)) => {
                ready.heads.push((id.to_string(), size, path.clone()));
            }
            (Answer::File(path), Want::Version(version, size)) => {
                ready.versions.push(VersionJob {
                    id: id.to_string(),
                    version,
                    path: path.clone(),
                    size,
                });
            }
            (Answer::No(why), Want::Head(_)) => library.head_not_rendered(id, Some(why.clone())),
            (Answer::No(why), Want::Version(version, _)) => {
                library.version_not_rendered(id, &version, Some(why.clone()));
            }
            (Answer::SetAside, Want::Head(_)) => library.head_not_rendered(id, None),
            (Answer::SetAside, Want::Version(version, _)) => {
                library.version_not_rendered(id, &version, None);
            }
        }
    }
}
