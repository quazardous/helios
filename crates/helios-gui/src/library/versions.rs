//! A photo's versions in the Library (L10, L-C5 B): the versions strip
//! under the cursor's marks, as darktable's duplicate manager and
//! Lightroom's virtual copies. Each head of the photo is a button with
//! its number and name, the current one (the head an edit opens)
//! highlighted; a click makes it current. "Remove Version…" removes a
//! copy after a question. Both go through the node
//! (`library.versions.switch`, `library.versions.remove`) and are steps
//! of the library's history. Each head shows a small render of its own
//! edit ([`crate::head_render::spawn_versions`]), the photo's thumbnail
//! until it lands.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{TextureHandle, Ui};
use egui_pop::core::ui::{TextRole, UiPop as _};
use egui_pop::core::widgets::SelectableRow;
use helios_core::Message;

use super::{Library, Wake, rgb_image};
use crate::head_render::VersionRender;
use crate::library_write::WriteAsk;
use crate::thumb_textures::Turnable;
use helios_node_core::photo_access::Reason;

/// Removes one of a photo's versions, a copy, with the edits only it
/// holds (`image`, else the photo under the cursor; `version`, else its
/// current one), asked first unless `confirmed`; Ctrl+Z brings it back.
pub const REMOVE_VERSION_COMMAND: &str = "library.removeVersion";

/// One head of a photo, as `library.versions.list` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionHead {
    /// Its version id (hex).
    pub version: String,
    /// Its place among the photo's heads, oldest first, from 1.
    pub number: usize,
    pub label: Option<String>,
    /// The head an edit opens.
    pub current: bool,
}

impl VersionHead {
    /// From one entry of `library.versions.list`'s `heads`.
    pub fn from_json(row: &serde_json::Value) -> Option<Self> {
        Some(Self {
            version: row["version"].as_str()?.to_string(),
            number: usize::try_from(row["number"].as_u64()?).ok()?,
            label: row["label"].as_str().map(String::from),
            current: row["current"].as_bool().unwrap_or(false),
        })
    }
}

/// What the strip or a command asked of a photo's versions, for the
/// host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionAsk {
    /// Make `version` the photo's current one.
    Switch { image: String, version: String },
    /// Remove `version`, a copy: asked first unless `confirmed`.
    Remove {
        image: String,
        version: String,
        confirmed: bool,
    },
}

/// How many photos' heads are held for the versions strips and the
/// grid's version cells.
const VERSIONS_HELD: usize = 256;

/// The height of a head's picture in the strip, in points.
const STRIP_PICTURE: f32 = 32.0;

/// How many renders of versions are held at most: the oldest received
/// go first.
const RENDERS_HELD: usize = 128;

/// An image and one of its versions (hex ids).
type VersionOf = (String, String);

/// Where renders of versions are sent, from any thread (see
/// [`crate::head_render::spawn_versions`]): each wakes the window as a
/// thumbnail does.
#[derive(Clone)]
pub struct VersionSink {
    sender: Sender<VersionRender>,
    wake: Arc<Wake>,
}

impl VersionSink {
    /// Sends a render; ignored once the library is gone.
    pub fn send(&self, render: VersionRender) {
        if self.sender.send(render).is_ok() && !self.wake.pending.swap(true, Ordering::SeqCst) {
            self.wake.wake();
        }
    }
}

/// The renders of photos' versions the strips show, by (image, version):
/// a version is never edited in place (an edit makes a new one), so a
/// render stays true to its version until the network changes.
pub(super) struct VersionRenders {
    textures: HashMap<VersionOf, Turnable>,
    /// The order they came in, the oldest first.
    order: Vec<VersionOf>,
    /// Asked and not back yet.
    pending: HashSet<VersionOf>,
    /// Failed: not asked again until the network changes.
    failed: HashSet<VersionOf>,
    /// The longest side each was last asked at: a larger ask (a grid
    /// cell after the strip) renders it again.
    sizes: HashMap<VersionOf, u32>,
    /// What the host is to render: (image, version, longest side).
    wanted: Vec<(String, String, u32)>,
    sender: Sender<VersionRender>,
    receiver: Receiver<VersionRender>,
}

impl Default for VersionRenders {
    fn default() -> Self {
        let (sender, receiver) = channel();
        VersionRenders {
            textures: HashMap::new(),
            order: Vec::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            sizes: HashMap::new(),
            wanted: Vec::new(),
            sender,
            receiver,
        }
    }
}

impl VersionRenders {
    /// The render of `version`, one of `image`'s heads, when it is held.
    pub(super) fn texture(&self, image: &str, version: &str) -> Option<&TextureHandle> {
        self.textures
            .get(&(image.to_string(), version.to_string()))
            .map(Turnable::texture)
    }

    /// Shows the renders of `image` turned `turns` quarters clockwise.
    pub(super) fn turn_of(&mut self, image: &str, turns: u8) {
        for ((id, _), t) in &mut self.textures {
            if id == image {
                t.turn(turns);
            }
        }
    }

    /// Drops the renders of `image` whose version `keep` refuses.
    fn drop_of(&mut self, image: &str, keep: impl Fn(&str) -> bool) {
        let gone = |(id, version): &VersionOf| id == image && !keep(version);
        self.textures.retain(|k, _| !gone(k));
        self.order.retain(|k| !gone(k));
        self.failed.retain(|k| !gone(k));
        self.sizes.retain(|k, _| !gone(k));
    }
}

impl Library {
    /// A photo's heads as the node listed them: the strip shows them.
    pub fn set_versions(&mut self, image: String, heads: Vec<VersionHead>) {
        self.shown_changed();
        // A head edited is a new version: the old one's render goes, the
        // others stay.
        self.version_renders
            .drop_of(&image, |v| heads.iter().any(|h| h.version == v));
        self.versions_asked.retain(|id| *id != image);
        self.versions.retain(|(id, _)| *id != image);
        self.versions.push((image, heads));
        // Each view's strip shows the photo under its own cursor: one
        // must not drive another's out.
        if self.versions.len() > VERSIONS_HELD {
            self.versions.remove(0);
        }
    }

    /// The heads listed for `image`, when they are.
    pub fn versions_of(&self, image: &str) -> Option<&[VersionHead]> {
        self.versions
            .iter()
            .find(|(id, _)| id == image)
            .map(|(_, heads)| heads.as_slice())
    }

    /// Where the host sends renders of versions
    /// ([`crate::head_render::spawn_versions`]).
    pub fn version_sink(&self) -> VersionSink {
        VersionSink {
            sender: self.version_renders.sender.clone(),
            wake: self.sink.wake.clone(),
        }
    }

    /// The renders of versions the strips want since the last call:
    /// (image, version, longest side), for the host to run off the
    /// window's thread and send to [`Library::version_sink`].
    pub fn take_version_requests(&mut self) -> Vec<(String, String, u32)> {
        std::mem::take(&mut self.version_renders.wanted)
    }

    /// Asks a render of `version` (one of `image`'s heads) at `size`,
    /// unless one as large is held (or one of no known size, received
    /// without an ask), or one is on its way, or failed.
    pub fn ask_version_render(&mut self, image: &str, version: &str, size: u32) {
        let key = (image.to_string(), version.to_string());
        let r = &mut self.version_renders;
        let held = r.textures.contains_key(&key) && r.sizes.get(&key).is_none_or(|s| *s >= size);
        if held || r.pending.contains(&key) || r.failed.contains(&key) {
            return;
        }
        r.sizes.insert(key.clone(), size);
        r.pending.insert(key);
        r.wanted
            .push((image.to_string(), version.to_string(), size));
    }

    /// The render of `version` (one of `image`'s heads) asked
    /// ([`Library::take_version_requests`]) will not be made now: the
    /// photo's original cannot come, for `why` (said over the photo, not
    /// asked again until the network changes), or, with no reason, its
    /// ask was set aside (asked again when it is drawn again).
    pub fn version_not_rendered(&mut self, image: &str, version: &str, why: Option<Reason>) {
        let key = (image.to_string(), version.to_string());
        self.version_renders.pending.remove(&key);
        if let Some(why) = why {
            self.version_renders.failed.insert(key);
            self.set_no_picture(image, Some(why));
        }
    }

    /// Takes the renders of versions that landed; whether any did.
    pub(super) fn receive_version_renders(&mut self, ctx: &egui::Context) -> bool {
        let mut any = false;
        while let Ok(r) = self.version_renders.receiver.try_recv() {
            any = true;
            let key = (r.id.clone(), r.version.clone());
            self.version_renders.pending.remove(&key);
            match r.picture {
                Ok(picture) => {
                    let texture = Turnable::load(
                        ctx,
                        format!("helios.library.version.{}.{}", r.id, r.version),
                        rgb_image(&picture),
                        self.turns(&r.id),
                    );
                    let renders = &mut self.version_renders;
                    renders.order.retain(|k| *k != key);
                    renders.order.push(key.clone());
                    renders.textures.insert(key, texture);
                    if renders.order.len() > RENDERS_HELD {
                        let oldest = renders.order.remove(0);
                        renders.textures.remove(&oldest);
                    }
                }
                Err(e) => {
                    self.notes.push(e);
                    self.version_renders.failed.insert(key);
                }
            }
        }
        any
    }

    /// The render of `version`, one of `image`'s heads, when it is held:
    /// its size in pixels.
    pub fn version_render(&self, image: &str, version: &str) -> Option<[usize; 2]> {
        self.version_renders
            .textures
            .get(&(image.to_string(), version.to_string()))
            .map(|t| t.texture().size())
    }

    /// Drops every render of versions: the network changed, or (for
    /// `image` alone) its pictures did, as a rotation turns them.
    pub(super) fn forget_version_renders(&mut self, image: Option<&str>) {
        if let Some(image) = image {
            self.version_renders.drop_of(image, |_| false);
        } else {
            let renders = &mut self.version_renders;
            renders.textures.clear();
            renders.order.clear();
            renders.failed.clear();
            renders.sizes.clear();
        }
    }

    /// Forgets the heads listed: read again when the strip shows.
    pub fn versions_changed(&mut self) {
        self.versions.clear();
        self.versions_asked.clear();
    }

    /// The photo whose heads the strip wants listed, once.
    pub fn take_versions_wanted(&mut self) -> Option<String> {
        let wanted = &mut self.versions_wanted;
        (!wanted.is_empty()).then(|| wanted.remove(0))
    }

    /// Asks `version` made the current one of `image`, for the host.
    ///
    /// # Errors
    /// `image` is not in the library.
    pub fn switch_version(&mut self, image: &str, version: &str) -> Result<(), String> {
        if !self.holds(image) {
            return Err(format!("{image} is not in the library"));
        }
        self.ask_write(WriteAsk::Version(
            VersionAsk::Switch {
                image: image.to_string(),
                version: version.to_string(),
            },
            crate::library_history::current_batch(),
        ));
        Ok(())
    }

    /// Asks a copy removed: `image`, else the photo under the cursor;
    /// `version`, else its current one (from the heads listed). Answers
    /// the photo and the version.
    ///
    /// # Errors
    /// No photo, a photo with one version, or its heads not listed yet.
    pub fn ask_remove_version(
        &mut self,
        image: Option<&str>,
        version: Option<&str>,
        confirmed: bool,
    ) -> Result<(String, String), String> {
        let image = match image {
            Some(id) if self.holds(id) => id.to_string(),
            Some(id) => return Err(format!("{id} is not in the library")),
            None => self
                .selected()
                .and_then(|i| self.entries.get(i))
                .map(|e| e.id.clone())
                .ok_or("no photo under the cursor")?,
        };
        if self.heads_of(&image).unwrap_or(1) < 2 {
            return Err("the photo has one version: there is no copy to remove".into());
        }
        let version = match version {
            Some(v) => v.to_string(),
            None => self
                .versions_of(&image)
                .and_then(|heads| heads.iter().find(|h| h.current))
                .map(|h| h.version.clone())
                .ok_or("the photo's versions are not read yet: name `version`")?,
        };
        self.ask_write(WriteAsk::Version(
            VersionAsk::Remove {
                image: image.clone(),
                version: version.clone(),
                confirmed,
            },
            crate::library_history::current_batch(),
        ));
        Ok((image, version))
    }

    /// The versions strip of the photo under the cursor, when it has more
    /// than one: each head with its number and name, the current one
    /// highlighted; a click makes it current.
    pub(super) fn versions_strip(&mut self, ui: &mut Ui, image: &str) {
        if self.heads_of(image).unwrap_or(1) < 2 {
            return;
        }
        let Some(heads) = self.versions_of(image).map(<[VersionHead]>::to_vec) else {
            if !self.versions_asked.iter().any(|id| id == image) {
                self.versions_asked.push(image.to_string());
                self.versions_wanted.push(image.to_string());
            }
            return;
        };
        let title = crate::i18n::text(
            ui.ctx(),
            Message::new("gui-library-versions-strip", "Versions"),
        );
        let copy = crate::i18n::text(ui.ctx(), Message::new("gui-library-version-copy", "Copy"));
        let thumbnail = self.textures.get(image).map(|t| (t.id(), t.size_vec2()));
        // Each head's own render, the photo's thumbnail until it lands.
        let size = (STRIP_PICTURE * ui.ctx().pixels_per_point()).ceil() as u32;
        let pictures: Vec<_> = heads
            .iter()
            .map(|head| {
                let key = (image.to_string(), head.version.clone());
                if let Some(t) = self
                    .version_renders
                    .textures
                    .get(&key)
                    .map(Turnable::texture)
                {
                    Some((t.id(), t.size_vec2()))
                } else {
                    self.ask_version_render(image, &head.version, size.clamp(16, 256));
                    thumbnail
                }
            })
            .collect();
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            ui.text_role(TextRole::Body, title);
            for (head, texture) in heads.iter().zip(pictures) {
                let name = format!(
                    "{} {}",
                    head.number,
                    head.label.as_deref().map_or(copy.as_str(), |l| {
                        if l == helios_vault::versions::DUPLICATE_LABEL {
                            copy.as_str()
                        } else {
                            l
                        }
                    })
                );
                // The kit's selectable row, the current head selected;
                // its render before its number and name.
                let button = match texture {
                    Some((id, size)) => {
                        let scale = STRIP_PICTURE / size.x.max(size.y).max(1.0);
                        SelectableRow::new(
                            head.current,
                            (
                                egui::Image::new(egui::load::SizedTexture::new(id, size * scale)),
                                name.clone(),
                            ),
                        )
                    }
                    None => SelectableRow::new(head.current, name.clone()),
                }
                .name(name);
                if ui.add(button).clicked() && !head.current {
                    picked = Some(head.version.clone());
                }
            }
        });
        if let Some(version) = picked
            && let Err(e) = self.switch_version(image, &version)
        {
            self.notes.push(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heads() -> Vec<VersionHead> {
        vec![
            VersionHead {
                version: "v1".into(),
                number: 1,
                label: None,
                current: false,
            },
            VersionHead {
                version: "v2".into(),
                number: 2,
                label: Some("Duplicate".into()),
                current: true,
            },
        ]
    }

    #[test]
    fn a_head_edited_drops_its_own_render_only() {
        let ctx = egui::Context::default();
        let mut lib = Library::default();
        lib.set_versions("b".into(), heads());
        let sink = lib.version_sink();
        for v in ["v1", "v2"] {
            sink.send(VersionRender {
                id: "b".into(),
                version: v.into(),
                picture: Ok(helios_thumbs::Rgb8 {
                    width: 2,
                    height: 1,
                    pixels: vec![9; 6],
                }),
            });
        }
        assert!(lib.receive_version_renders(&ctx));
        assert_eq!(lib.version_render("b", "v1"), Some([2, 1]));
        // Head 2 edited: a new version in its place.
        let mut edited = heads();
        edited[1].version = "v2b".into();
        lib.set_versions("b".into(), edited);
        assert_eq!(lib.version_render("b", "v1"), Some([2, 1]), "kept");
        assert_eq!(lib.version_render("b", "v2"), None, "dropped");
        // Asked once, not again while on its way.
        lib.ask_version_render("b", "v2b", 64);
        lib.ask_version_render("b", "v2b", 64);
        lib.ask_version_render("b", "v1", 64);
        assert_eq!(
            lib.take_version_requests(),
            [("b".to_string(), "v2b".to_string(), 64)]
        );
        // The network changed: every render goes.
        lib.network_changed();
        assert_eq!(lib.version_render("b", "v1"), None);
    }

    #[test]
    fn the_strip_lists_heads_switches_and_asks_a_copy_removed() {
        let mut lib = Library::default();
        lib.set_entries(
            ["a", "b", "c"]
                .into_iter()
                .map(|id| crate::library::Entry {
                    id: id.into(),
                    name: format!("{id}.jpg"),
                    ..crate::library::Entry::default()
                })
                .collect(),
        );
        assert!(
            lib.ask_remove_version(Some("b"), None, false).is_err(),
            "one version"
        );
        lib.set_heads_of("b", 2);
        assert!(
            lib.ask_remove_version(Some("b"), None, false).is_err(),
            "the heads not read yet"
        );
        lib.set_versions("b".into(), heads());
        assert_eq!(lib.versions_of("b").map(<[_]>::len), Some(2));
        assert_eq!(lib.versions_of("c"), None);
        lib.switch_version("b", "v1").unwrap();
        assert!(lib.switch_version("nope", "v1").is_err());
        assert_eq!(
            lib.ask_remove_version(Some("b"), None, false),
            Ok(("b".into(), "v2".into())),
            "the current one by default"
        );
        assert_eq!(
            lib.asked_version_asks()
                .into_iter()
                .map(|(ask, _)| ask)
                .collect::<Vec<_>>(),
            [
                VersionAsk::Switch {
                    image: "b".into(),
                    version: "v1".into()
                },
                VersionAsk::Remove {
                    image: "b".into(),
                    version: "v2".into(),
                    confirmed: false
                }
            ]
        );
        lib.versions_changed();
        assert_eq!(lib.versions_of("b"), None, "read again");
        let row =
            serde_json::json!({ "version": "v9", "number": 3, "label": null, "current": true });
        assert_eq!(
            VersionHead::from_json(&row),
            Some(VersionHead {
                version: "v9".into(),
                number: 3,
                label: None,
                current: true
            })
        );
    }
}
