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
//! - **With its progress, when it is known:** the layer says how many
//!   bytes of a fetch have come, of how many (its `coming` fact,
//!   `helios.photo.rendition.coming`, a few a second at most, heard
//!   on the application's bus by [`follow`]); a develop says its stages
//!   done, of how many ([`Pending::step`]: one for a picture, the
//!   decode and the network for a raw, plus the render for Compare).
//!   The stages run one after the other, so the loader is one ring
//!   ([`Stage`]): it fills for the download, then fills again from
//!   empty, in another tone, for the develop. Never a guessed fraction:
//!   a fetch whose size is not known, or a wait nothing reports on,
//!   keeps the busy pip.
//! - **Drawn by the display:** each one knows the rendition it draws (the
//!   viewport its stand-in, a raw's embedded preview or the developed
//!   picture; Compare a pane's thumbnail, large thumbnail or render) and
//!   asks [`loader`] to draw egui-pop's pip in the picture's corner when
//!   a sharper rendition is pending: the ring of its stage, else the busy
//!   pip. It is a symbol: no text on screen, its plain reason in the
//!   tooltip and accessible name ("Loading the full-resolution
//!   picture…", or the stage and how far it is: "Downloading 40%",
//!   "Developing 1/2").
//! - **Gone on the answer:** the ask ends with its answer, whatever it is;
//!   a failure is then said by the display's warning (the layer's reason
//!   over the picture, `crate::no_picture`), never under a loader.
//!
//! One registry per process: the desktop has one node, so one layer.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use helios_core::Message;
use helios_node_core::photo_access::Rendition;

/// The loader's words: its tooltip and accessible name.
pub fn loading() -> Message {
    Message::new(
        "gui-picture-loading-full",
        "Loading the full-resolution picture…",
    )
}

/// The loader's words while the download's size is known.
pub fn downloading(percent: u32) -> Message {
    Message::new(
        "gui-picture-loading-download",
        "Loading the full-resolution picture: downloading { $percent }%",
    )
    .with("percent", percent)
}

/// The loader's words while a develop says its stages.
pub fn developing(done: u32, total: u32) -> Message {
    Message::new(
        "gui-picture-loading-develop",
        "Loading the full-resolution picture: developing { $done }/{ $total }",
    )
    .with("done", done)
    .with("total", total)
}

/// Where a pending rendition stands, when something real is known of
/// it: the stages run one after the other, the download then the
/// develop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// `done` bytes of `total` (never 0) have come.
    Download { done: u64, total: u64 },
    /// `done` stages of `total` (never 0) of the develop have ended.
    Develop { done: u32, total: u32 },
}

impl Stage {
    /// How far it is, 0 to 1.
    pub fn fraction(self) -> f32 {
        let (done, total) = match self {
            Self::Download { done, total } => (done as f64, total as f64),
            Self::Develop { done, total } => (f64::from(done), f64::from(total)),
        };
        (done / total).clamp(0.0, 1.0) as f32
    }

    /// Its words: the stage and how far it is.
    pub fn message(self) -> Message {
        match self {
            Self::Download { .. } => {
                downloading((f64::from(self.fraction()) * 100.0).floor() as u32)
            }
            Self::Develop { done, total } => developing(done.min(total), total),
        }
    }

    /// The kit's tone of its ring: one per stage, so the ring filling
    /// again says a new stage.
    pub fn tone(self) -> egui_pop::core::indicator::Tone {
        use egui_pop::core::indicator::Tone;
        match self {
            Self::Download { .. } => Tone::Info,
            Self::Develop { .. } => Tone::Accent,
        }
    }
}

/// The renditions asked of the layer and not answered yet, by photo.
#[derive(Default)]
pub struct Pending {
    /// Photo id (hex) → its renditions asked and what is known of them.
    asked: Mutex<HashMap<String, Asked>>,
}

/// A photo's pending renditions: each one asked, and its develop's
/// stages when one runs.
#[derive(Default)]
struct Asked {
    /// Each rendition asked and not answered yet.
    renditions: BTreeMap<Rendition, Ask>,
    /// Stages done and total of its develop (its original's).
    steps: Option<(u32, u32)>,
}

/// A rendition of a photo asked and not answered yet.
struct Ask {
    /// How many asks wait on it.
    waiting: usize,
    /// When the first of them was made: a cell says it waits only past
    /// a short delay ([`crate::cell_fetch`]).
    started: Instant,
    /// Bytes done and total of its fetch, once the layer said them.
    bytes: Option<(u64, u64)>,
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
        let now = Instant::now();
        for photo in photos {
            asked
                .entry(photo.clone())
                .or_default()
                .renditions
                .entry(want)
                .or_insert(Ask {
                    waiting: 0,
                    started: now,
                    bytes: None,
                })
                .waiting += 1;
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

    /// Records that `done` bytes of `total` (0: not known) of `want` of
    /// `photo` have come (the layer's `coming` fact). Kept while it is
    /// asked; nothing for a rendition not asked here.
    pub fn bytes(&self, photo: &str, want: Rendition, done: u64, total: u64) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ask) = asked
            .get_mut(photo)
            .and_then(|a| a.renditions.get_mut(&want))
        {
            ask.bytes = Some((done, total));
        }
    }

    /// Records that `done` stages of `total` of `photo`'s develop have
    /// ended ([`Pending::develop`]). Nothing when no develop of it is
    /// pending (a warm-up nobody waits on).
    pub fn step(&self, photo: &str, done: u32, total: u32) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = asked
            .get_mut(photo)
            .filter(|a| a.renditions.contains_key(&Rendition::Original))
        {
            a.steps = Some((done, total));
        }
    }

    /// Where `photo`'s sharpest pending rendition stands, when something
    /// real is known: its develop once it said its stages, else its
    /// download once its size is known. None otherwise (the busy pip).
    pub fn stage(&self, photo: &str) -> Option<Stage> {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let a = asked.get(photo)?;
        let (&sharpest, ask) = a.renditions.last_key_value()?;
        if sharpest == Rendition::Original
            && let Some((done, total)) = a.steps
            && total > 0
        {
            return Some(Stage::Develop { done, total });
        }
        match ask.bytes {
            Some((done, total)) if total > 0 => Some(Stage::Download { done, total }),
            _ => None,
        }
    }

    /// The sharpest rendition of `photo` still pending, if any.
    pub fn sharpest(&self, photo: &str) -> Option<Rendition> {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.get(photo)?.renditions.keys().next_back().copied()
    }

    /// Since when `want` of `photo` has been asked and not answered, if
    /// it is: a cell says it waits only past a short delay
    /// ([`crate::cell_fetch`]).
    pub fn since(&self, photo: &str, want: Rendition) -> Option<Instant> {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked
            .get(photo)?
            .renditions
            .get(&want)
            .map(|ask| ask.started)
    }

    /// Whether any ask of `want` waits: the poller of the layer's states
    /// sleeps otherwise.
    pub fn any(&self, want: Rendition) -> bool {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.values().any(|a| a.renditions.contains_key(&want))
    }

    /// Whether a rendition of `photo` sharper than `shown` (none: no
    /// picture drawn yet) is pending.
    pub fn sharper_than(&self, photo: &str, shown: Option<Rendition>) -> bool {
        self.sharpest(photo).is_some_and(|p| Some(p) > shown)
    }

    fn answered(&self, photos: &[String], want: Rendition) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        for photo in photos {
            let Some(a) = asked.get_mut(photo) else {
                continue;
            };
            if let Some(ask) = a.renditions.get_mut(&want) {
                ask.waiting = ask.waiting.saturating_sub(1);
                if ask.waiting == 0 {
                    // What was known of it (its bytes, its develop's
                    // stages) goes with its last ask.
                    a.renditions.remove(&want);
                    if want == Rendition::Original {
                        a.steps = None;
                    }
                }
            }
            if a.renditions.is_empty() {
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

/// The listener of the layer's `coming` facts on the application's bus
/// ([`follow`]).
pub const LISTENER: &str = "helios.renditions-progress";

/// Hears, as [`LISTENER`] on the application's bus `bus`, the layer's
/// `coming` facts (the desktop's own node's, and those relayed from
/// another node): each fetch's bytes done of total, kept for the
/// photo's pending rendition ([`Pending::bytes`]). A fact that does not
/// name its rendition is left out: its fetch cannot be told apart.
///
/// # Errors
/// The bus refused the listener.
pub fn follow(
    bus: &dyn egui_pop::api::bus::bus_contract::Bus,
) -> Result<(), egui_pop::api::bus::bus_contract::Refused> {
    use helios_node_core::photo_access::points::Coming;
    let opts = egui_pop::api::bus::bus_contract::ListenOpts::new().owner(BUS_OWNER);
    bus.listen::<helios_core::FactPoint<Coming>>(LISTENER, opts, |fact, ()| {
        if let Ok(coming) = serde_json::from_value::<Coming>(fact.payload.clone())
            && let Some(want) = coming.rendition
        {
            pending().bytes(&coming.photo, want, coming.done, coming.total);
        }
        Ok(())
    })
}

/// The owner of [`follow`]'s listener.
pub const BUS_OWNER: &str = "helios.renditions";

/// Draws the loader in the bottom end corner of `picture` (where a
/// display draws photo `photo` at rendition `shown`, none when nothing is
/// drawn yet) while a sharper rendition of it is pending: egui-pop's
/// progress pip in its stage's tone when its [`Stage`] is known, named
/// and tooltipped with it ([`Stage::message`]), else the busy pip, named
/// and tooltipped [`loading`]; recorded as `id` for agents and tests
/// (`indicator::drawn`). Whether it was drawn.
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
    let stage = pending().stage(photo);
    let said = crate::i18n::text(ui.ctx(), stage.map_or_else(loading, Stage::message));
    let mark = match stage {
        Some(stage) => Indicator::pip(Pip::Progress(stage.fraction())).tone(stage.tone()),
        None => Indicator::pip(Pip::Busy),
    };
    mark.id(id)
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
        assert!(pending.since("ab", Rendition::Thumb1024).is_some());
        assert!(pending.any(Rendition::Thumb1024));
        drop(large);
        assert_eq!(pending.sharpest("ab"), None);
        assert_eq!(pending.since("ab", Rendition::Thumb1024), None);
        assert!(!pending.any(Rendition::Thumb1024));
        assert!(pending.asked.lock().unwrap().is_empty(), "nothing kept");
    }

    /// The download's bytes, then the develop's stages, each known only
    /// while its rendition is asked; a size not known says nothing.
    #[test]
    fn a_pending_rendition_s_stage_is_what_is_known_of_it() {
        let pending = Pending::default();
        let photos = vec!["ab".to_string()];
        pending.bytes("ab", Rendition::Original, 10, 100);
        assert_eq!(pending.stage("ab"), None, "nothing asked: nothing kept");
        let fetch = pending.ask(&photos, Rendition::Original);
        assert_eq!(pending.stage("ab"), None, "nothing known yet");
        pending.bytes("ab", Rendition::Original, 10, 0);
        assert_eq!(pending.stage("ab"), None, "its size not known");
        pending.bytes("ab", Rendition::Thumb1024, 5, 10);
        assert_eq!(pending.stage("ab"), None, "not the sharpest's bytes");
        pending.bytes("ab", Rendition::Original, 40, 100);
        let stage = pending.stage("ab").unwrap();
        assert_eq!(
            stage,
            Stage::Download {
                done: 40,
                total: 100
            }
        );
        assert!((stage.fraction() - 0.4).abs() < 1e-6);
        assert_eq!(
            stage.message().english,
            "Loading the full-resolution picture: downloading 40%"
        );
        // The develop starts while the fetch's ask still holds: it
        // takes over, from empty, in its own tone.
        let develop = pending.develop("ab");
        pending.step("ab", 0, 2);
        let stage = pending.stage("ab").unwrap();
        assert_eq!(stage, Stage::Develop { done: 0, total: 2 });
        assert_eq!(stage.fraction(), 0.0);
        assert_ne!(stage.tone(), Stage::Download { done: 0, total: 1 }.tone());
        pending.step("ab", 1, 2);
        assert_eq!(
            pending.stage("ab").unwrap().message().english,
            "Loading the full-resolution picture: developing 1/2"
        );
        drop(fetch);
        assert_eq!(
            pending.stage("ab"),
            Some(Stage::Develop { done: 1, total: 2 })
        );
        drop(develop);
        assert_eq!(pending.stage("ab"), None);
        assert!(pending.asked.lock().unwrap().is_empty(), "nothing kept");
        // A develop nobody waits on says nothing.
        pending.step("ab", 1, 2);
        assert!(pending.asked.lock().unwrap().is_empty());
    }
}
