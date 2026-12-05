//! The renditions of photos asked of the photo-access layer and not
//! answered yet, and the small round loader a display draws over a
//! picture while a sharper one of it is still on its way.
//!
//! - **Recorded at the seam:** the desktop's two askers of the layer
//!   record each ask while it waits ([`Pending::ask`], an [`Asking`] held
//!   until the answer): the thumbnails' pool (`thumb.256`, `thumb.1024`,
//!   [`crate::thumbnails::LayerSource`]) and the originals' source (the
//!   large thumbnail and the original of a photo opened full size,
//!   [`crate::remote_original::NodeSource`]). A display never guesses
//!   what is coming: it reads it here ([`pending`]).
//! - **And at the develop:** an original already on this machine asks
//!   the layer nothing while its raw is decoded and developed, so the
//!   jobs doing it record the original as pending the same way, from
//!   their start to their end whatever it is: the viewer's open
//!   ([`crate::warm::open`]) and Compare's render of a head version
//!   ([`crate::head_render::spawn`]).
//! - **Drawn by the display:** each one knows the rendition it draws (the
//!   viewport its stand-in, a raw's embedded preview or the developed
//!   picture; Compare a pane's thumbnail, large thumbnail or render) and
//!   asks [`loader`] to draw egui-pop's busy pip in the picture's corner
//!   when a sharper rendition is pending. It is a symbol: no text on
//!   screen, its plain reason in the tooltip and accessible name
//!   ("Loading the full-resolution picture…").
//! - **Gone on the answer:** the ask ends with its answer, whatever it is;
//!   a failure is then said by the display's warning (the layer's reason
//!   over the picture, `crate::no_picture`), never under a loader.
//!
//! One registry per process: the desktop has one node, so one layer.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock, PoisonError};

use helios_core::Message;
use helios_node_core::photo_access::Rendition;

/// The loader's words: its tooltip and accessible name.
pub fn loading() -> Message {
    Message::new(
        "gui-picture-loading-full",
        "Loading the full-resolution picture…",
    )
}

/// The renditions asked of the layer and not answered yet, by photo.
#[derive(Default)]
pub struct Pending {
    /// Photo id (hex) → each rendition asked and how many asks wait on it.
    asked: Mutex<HashMap<String, BTreeMap<Rendition, usize>>>,
}

/// The process's registry ([`Pending`]).
pub fn pending() -> &'static Pending {
    static PENDING: OnceLock<Pending> = OnceLock::new();
    PENDING.get_or_init(Pending::default)
}

impl Pending {
    /// Records that `want` of `photos` was asked of the layer: pending
    /// until the returned [`Asking`] is dropped (the answer came, or the
    /// ask failed).
    pub fn ask<'a>(&'a self, photos: &[String], want: Rendition) -> Asking<'a> {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        for photo in photos {
            *asked
                .entry(photo.clone())
                .or_default()
                .entry(want)
                .or_default() += 1;
        }
        Asking {
            of: self,
            photos: photos.to_vec(),
            want,
        }
    }

    /// Records that `photo`'s original is being decoded and developed
    /// here (no ask of the layer: its file is on this machine): pending
    /// as an ask of it ([`Pending::ask`]) until the returned [`Asking`]
    /// is dropped, at the develop's end whatever its outcome.
    pub fn develop<'a>(&'a self, photo: &str) -> Asking<'a> {
        self.ask(&[photo.to_string()], Rendition::Original)
    }

    /// The sharpest rendition of `photo` still pending, if any.
    pub fn sharpest(&self, photo: &str) -> Option<Rendition> {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.get(photo)?.keys().next_back().copied()
    }

    /// Whether a rendition of `photo` sharper than `shown` (none: no
    /// picture drawn yet) is pending.
    pub fn sharper_than(&self, photo: &str, shown: Option<Rendition>) -> bool {
        self.sharpest(photo).is_some_and(|p| Some(p) > shown)
    }

    fn answered(&self, photos: &[String], want: Rendition) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        for photo in photos {
            let Some(renditions) = asked.get_mut(photo) else {
                continue;
            };
            if let Some(n) = renditions.get_mut(&want) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    renditions.remove(&want);
                }
            }
            if renditions.is_empty() {
                asked.remove(photo);
            }
        }
    }
}

/// An ask of the layer under way ([`Pending::ask`]): answered when it
/// is dropped.
#[must_use = "the ask is answered when this is dropped"]
pub struct Asking<'a> {
    of: &'a Pending,
    photos: Vec<String>,
    want: Rendition,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.of.answered(&self.photos, self.want);
    }
}

/// Draws the loader in the bottom end corner of `picture` (where a
/// display draws photo `photo` at rendition `shown`, none when nothing is
/// drawn yet) while a sharper rendition of it is pending: egui-pop's busy
/// pip, recorded as `id` for agents and tests (`indicator::drawn`), named
/// and tooltipped [`loading`]. Whether it was drawn.
pub fn loader(
    ui: &mut egui::Ui,
    picture: egui::Rect,
    photo: &str,
    shown: Option<Rendition>,
    id: &str,
) -> bool {
    use egui_pop::core::indicator::{Anchor, Indicator, Pip};
    if !pending().sharper_than(photo, shown) {
        return false;
    }
    let said = crate::i18n::text(ui.ctx(), loading());
    Indicator::pip(Pip::Busy)
        .id(id)
        .name(said.clone())
        .tooltip(said)
        .paint_at(ui, picture, Anchor::BottomEnd);
    // The answer comes on another thread: look again.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(100));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rendition_is_pending_until_its_ask_is_answered() {
        let pending = Pending::default();
        let photos = vec!["ab".to_string()];
        assert!(!pending.sharper_than("ab", None));
        let large = pending.ask(&photos, Rendition::Thumb1024);
        assert_eq!(pending.sharpest("ab"), Some(Rendition::Thumb1024));
        assert!(pending.sharper_than("ab", None), "nothing drawn yet");
        assert!(pending.sharper_than("ab", Some(Rendition::Thumb256)));
        assert!(
            !pending.sharper_than("ab", Some(Rendition::Thumb1024)),
            "the large thumbnail drawn already"
        );
        let original = pending.ask(&photos, Rendition::Original);
        let again = pending.ask(&photos, Rendition::Original);
        assert_eq!(pending.sharpest("ab"), Some(Rendition::Original));
        drop(original);
        assert_eq!(
            pending.sharpest("ab"),
            Some(Rendition::Original),
            "another ask still waits on it"
        );
        drop(again);
        assert_eq!(pending.sharpest("ab"), Some(Rendition::Thumb1024));
        drop(large);
        assert_eq!(pending.sharpest("ab"), None);
        assert!(pending.asked.lock().unwrap().is_empty(), "nothing kept");
    }
}
