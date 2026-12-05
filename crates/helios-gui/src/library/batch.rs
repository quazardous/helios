//! The Library's selection and batch commands (`docs/design/library.md`,
//! L7): select none, invert, select the photos similar to the selected
//! ones (the same capture day, the same stack), and the marks of one
//! photo (rating, colour labels, tags, title) copied and pasted onto
//! others, merged or overwriting, as darktable's metadata copy.
//!
//! The selection is the focus's (each window its own); the copied marks
//! too. A paste runs rating, labels and tags through egui-pop's library
//! steps (a plugin may veto them), as the marks do, and writes them with
//! the title as one group edit (`library.meta.set`): one step of the
//! library's history, "Paste marks on 3 photos", that Ctrl+Z undoes.
//!
//! "Remove from Library" (L8) takes the selection out of the Library:
//! the flag only, no file touched, through the node's
//! `library.images.remove`; the host records the step it answers in the
//! library's history, so Ctrl+Z puts the photos back.
//!
//! "Rotate Left" and "Rotate Right" (L9, Ctrl+[ and Ctrl+], as Lightroom
//! and darktable) and "Reset Rotation" (darktable's) turn the selection
//! through the node's `library.images.rotate`: the photo's `rotation`
//! field, one step of the library's history; the views turn the
//! thumbnails they hold, no picture decoded again.
//!
//! "Save Metadata to Files" (L14, Ctrl+S, as Lightroom) writes the
//! selection's metadata into each copy's XMP sidecar through the node's
//! `library.sidecars.write`: a journaled job, its end said in the bell.
//!
//! "Move to Trash…" and "Delete rejected…" (L8) send photos' files to the
//! system trash: asked first (the node plans the job, the host asks with
//! the count and the place), then run by the node's
//! `library.images.trash` as a journaled job. Not a step of the library's
//! history: the system trash is their undo.

use crate::library_write::WriteAsk;
use egui_pop::views::library::{Change as Mark, ColorLabel};
use serde_json::{Value, json};

use super::{LABELS, Library, MetaEdit, MetaWhat, Op};
use helios_vault::fields::TITLE;
pub use helios_vault::rotation::Turn;

/// Selects photos (`images`: ids, the cursor on the last; `view`: a
/// Library view's gallery, main or a pane's id; none: the one in use):
/// how a panel showing photos of its own (the Stacks) selects them in the
/// Library, through the bus rather than into the Library directly.
pub const SELECT_COMMAND: &str = "helios.library.select";
/// Selects nothing, the cursor gone too (darktable's Ctrl+Shift+A).
pub const SELECT_NONE_COMMAND: &str = "library.select.none";
/// Selects the photos shown that are not selected, and only them
/// (darktable's Ctrl+I).
pub const SELECT_INVERT_COMMAND: &str = "library.select.invert";
/// Selects the photos shown like the selected ones (`by`: `day`, the
/// same capture day, or `stack`, the same stack).
pub const SELECT_SIMILAR_COMMAND: &str = "library.select.similar";
/// Copies a photo's marks (`image`, else the photo under the cursor).
pub const MARKS_COPY_COMMAND: &str = "library.marks.copy";
/// Pastes the copied marks on photos (`images`, else the selection;
/// `marks`, `mode`).
pub const MARKS_PASTE_COMMAND: &str = "library.marks.paste";

/// Takes photos out of the Library (`images`, else the selection), their
/// files untouched (Lightroom's "Remove from Catalog", darktable's
/// "remove"): one undoable step.
pub const REMOVE_COMMAND: &str = "library.remove";

/// Turns photos a quarter counter-clockwise (`images`, else the
/// selection; Lightroom's "Rotate Left", Ctrl+[).
pub const ROTATE_LEFT_COMMAND: &str = "library.rotateLeft";

/// Turns photos a quarter clockwise (`images`, else the selection;
/// Lightroom's "Rotate Right", Ctrl+]).
pub const ROTATE_RIGHT_COMMAND: &str = "library.rotateRight";

/// Turns photos back to their file's orientation (`images`, else the
/// selection; darktable's "reset rotation").
pub const RESET_ROTATION_COMMAND: &str = "library.resetRotation";

/// Writes photos' metadata into their XMP sidecars (`images`, else the
/// selection; Lightroom's "Save Metadata to File", Ctrl+S): the node's
/// `library.sidecars.write`, a journaled job, not a step of the library's
/// history.
pub const SAVE_METADATA_COMMAND: &str = "library.metadata.save";

/// Makes a new version of photos from their current edit (`images`,
/// else the selection; Lightroom's "Create Virtual Copy", Ctrl+',
/// darktable's "duplicate", Ctrl+D).
pub const DUPLICATE_COMMAND: &str = "library.duplicate";

/// Makes a new version of photos with no edit (`images`, else the
/// selection; darktable's "duplicate virgin", Ctrl+Shift+D).
pub const DUPLICATE_ORIGINAL_COMMAND: &str = "library.duplicateOriginal";

/// Moves photos' files to the system trash (`images`, else the
/// selection), after a question unless `confirmed` (Lightroom's "Remove
/// and Delete from Disk", darktable's "delete (trash)").
pub const TRASH_COMMAND: &str = "library.trash";

/// Moves the rejected photos shown to the system trash, after a question
/// unless `confirmed` (`images`, the rejected photos the question named;
/// Lightroom's "Delete Rejected Photos").
pub const DELETE_REJECTED_COMMAND: &str = "library.deleteRejected";

/// Photos whose files the user asked moved to the trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashAsk {
    pub images: Vec<String>,
    /// Answered yes already: run it; else ask first.
    pub confirmed: bool,
    /// Asked by "Delete rejected…".
    pub rejected: bool,
}

/// The marks a copy holds and a paste may take.
pub const MARK_KINDS: [&str; 4] = ["rating", "labels", "tags", "title"];

/// What makes photos similar for [`SELECT_SIMILAR_COMMAND`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Similar {
    /// Taken the same day (by the camera's clock).
    Day,
    /// In the same stack.
    Stack,
}

impl Similar {
    /// `day` or `stack`.
    ///
    /// # Errors
    /// Any other word.
    pub fn parse(by: &str) -> Result<Self, String> {
        match by {
            "day" => Ok(Self::Day),
            "stack" => Ok(Self::Stack),
            other => Err(format!("`by`: `{other}` is not day or stack")),
        }
    }
}

/// One photo's marks, as copied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopiedMarks {
    /// The photo they were copied from.
    pub from: String,
    pub rating: i64,
    pub labels: Vec<String>,
    pub tags: Vec<String>,
    pub title: Option<String>,
}

impl CopiedMarks {
    /// As a command answers it.
    pub fn to_json(&self) -> Value {
        json!({
            "from": self.from,
            "rating": self.rating,
            "labels": self.labels,
            "tags": self.tags,
            "title": self.title,
        })
    }
}

/// How a paste meets the marks a photo has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMode {
    /// Labels and tags added to the photo's; the rating and title set
    /// where the copy has one (no stars, no title: left as they are).
    Merge,
    /// Each mark pasted becomes the copy's: labels and tags it lacks
    /// taken off, no stars or no title written as such.
    Overwrite,
}

impl PasteMode {
    /// `merge` or `overwrite`.
    ///
    /// # Errors
    /// Any other word.
    pub fn parse(mode: &str) -> Result<Self, String> {
        match mode {
            "merge" => Ok(Self::Merge),
            "overwrite" => Ok(Self::Overwrite),
            other => Err(format!("`mode`: `{other}` is not merge or overwrite")),
        }
    }
}

impl Library {
    /// Selects nothing: no photo selected, no cursor.
    pub fn select_none(&mut self) {
        self.shown_changed();
        self.view.state.set_selection(Vec::<String>::new(), None);
    }

    /// Selects the photos shown that were not selected; the cursor goes
    /// to the first of them. How many are selected.
    pub fn invert_selection(&mut self) -> usize {
        self.shown_changed();
        let selected: std::collections::HashSet<String> =
            self.view.state.selection().keys().iter().cloned().collect();
        let keys: Vec<String> = self
            .view
            .order
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .filter(|id| !selected.contains(id))
            .collect();
        self.set_selected(keys)
    }

    /// Selects the photos shown similar to the selected ones (else to the
    /// cursor's): taken the same day, or in the same stack. How many are
    /// selected.
    ///
    /// # Errors
    /// Nothing selected, or the selected photos have no capture day (not
    /// read yet) or are in no stack.
    pub fn select_similar(&mut self, by: Similar) -> Result<usize, String> {
        self.shown_changed();
        let places = self.places(&self.targets()?);
        let keys: Vec<String> = match by {
            Similar::Day => {
                let days: Vec<&String> = places
                    .iter()
                    .filter_map(|&i| self.entries[i].day.as_ref())
                    .collect();
                if days.is_empty() {
                    return Err("the selected photos have no capture day".into());
                }
                self.shown_where(|e| e.day.as_ref().is_some_and(|d| days.contains(&d)))
            }
            Similar::Stack => {
                let stacks: Vec<&String> = places
                    .iter()
                    .filter_map(|&i| self.entries[i].stack.as_ref().map(|s| &s.id))
                    .collect();
                if stacks.is_empty() {
                    return Err("the selected photos are in no stack".into());
                }
                self.shown_where(|e| e.stack.as_ref().is_some_and(|s| stacks.contains(&&s.id)))
            }
        };
        Ok(self.set_selected(keys))
    }

    /// The ids of the photos shown that `keep` takes, in order.
    pub(crate) fn shown_where(&self, keep: impl Fn(&super::Entry) -> bool) -> Vec<String> {
        self.view
            .order
            .iter()
            .map(|&i| &self.entries[i])
            .filter(|e| keep(e))
            .map(|e| e.id.clone())
            .collect()
    }

    /// Selects `keys`, the cursor on the first; how many.
    pub(crate) fn set_selected(&mut self, keys: Vec<String>) -> usize {
        self.shown_changed();
        let cursor = keys.first().cloned();
        let count = keys.len();
        self.view.state.set_selection(keys, cursor);
        self.view.state.reveal_cursor();
        count
    }

    /// The marks copied last in this focus.
    pub fn copied_marks(&self) -> Option<&CopiedMarks> {
        self.copied.as_ref()
    }

    /// Copies the marks of `image`, else of the photo under the cursor,
    /// else of the one photo selected.
    ///
    /// # Errors
    /// No such photo, or several selected and no cursor.
    pub fn copy_marks(&mut self, image: Option<&str>) -> Result<&CopiedMarks, String> {
        let i = match image {
            Some(id) => self
                .at(id)
                .ok_or_else(|| format!("the library has no photo {id}"))?,
            None => match self.selected() {
                Some(i) => i,
                None => match self.targets()?.as_slice() {
                    [one] => self.at(one).ok_or("no image selected")?,
                    _ => return Err("several photos are selected: name the `image`".into()),
                },
            },
        };
        let e = &self.entries[i];
        Ok(self.copied.insert(CopiedMarks {
            from: e.id.clone(),
            rating: e.rating,
            labels: e.labels.clone(),
            tags: e.tags.clone(),
            title: e.title.clone(),
        }))
    }

    /// Pastes the copied marks named (`kinds`, of [`MARK_KINDS`]) on
    /// `images`, else on the selection; how many photos.
    ///
    /// # Errors
    /// Nothing copied, no photo to paste on, an unknown mark, or a plugin
    /// vetoed a mark.
    pub fn paste_marks(
        &mut self,
        images: Option<Vec<String>>,
        kinds: &[&str],
        mode: PasteMode,
    ) -> Result<usize, String> {
        if let Some(bad) = kinds.iter().find(|k| !MARK_KINDS.contains(k)) {
            return Err(format!(
                "`{bad}` is not a mark: {} are",
                MARK_KINDS.join(", ")
            ));
        }
        let copy = self
            .copied
            .clone()
            .ok_or("no marks copied: copy a photo's marks first")?;
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let places = self.places(&keys);
        self.gathering = Some(MetaEdit {
            images: self.ids_at(&places),
            what: MetaWhat::Paste,
            ..MetaEdit::default()
        });
        let pasted = self.paste_gathered(&keys, &copy, kinds, mode);
        // What ran is written, as one step, even when a plugin vetoed a
        // later mark.
        if let Some(all) = self.gathering.take() {
            self.send_marks(vec![all]);
        }
        pasted.map(|()| keys.len())
    }

    /// The marks of a paste, gathered in its one group edit.
    fn paste_gathered(
        &mut self,
        keys: &[String],
        copy: &CopiedMarks,
        kinds: &[&str],
        mode: PasteMode,
    ) -> Result<(), String> {
        let overwrite = mode == PasteMode::Overwrite;
        if kinds.contains(&"rating") && (overwrite || copy.rating > 0) {
            self.mark(Mark::Rate {
                keys: keys.to_vec(),
                rating: u8::try_from(copy.rating.clamp(0, 5)).unwrap_or(0),
            })?;
        }
        if kinds.contains(&"labels") {
            for label in LABELS {
                let on = copy.labels.iter().any(|l| l == label);
                if !on && !overwrite {
                    continue;
                }
                let Some(parsed) = ColorLabel::parse(label) else {
                    continue;
                };
                self.mark(Mark::Label {
                    keys: keys.to_vec(),
                    label: parsed,
                    on,
                })?;
            }
        }
        if kinds.contains(&"tags") {
            let remove: Vec<String> = if overwrite {
                let mut gone: Vec<String> = self
                    .places(keys)
                    .into_iter()
                    .flat_map(|i| self.entries[i].tags.clone())
                    .filter(|t| !copy.tags.contains(t))
                    .collect();
                gone.sort_unstable();
                gone.dedup();
                gone
            } else {
                Vec::new()
            };
            if !copy.tags.is_empty() || !remove.is_empty() {
                self.mark(Mark::Tag {
                    keys: keys.to_vec(),
                    add: copy.tags.clone(),
                    remove,
                })?;
            }
        }
        if kinds.contains(&"title") && (overwrite || copy.title.is_some()) {
            let value = copy.title.clone().map(Value::from);
            for i in self.places(keys) {
                if self.entries[i].title != copy.title {
                    self.show_at(i, TITLE, Op::Set(value.clone()));
                }
            }
            if let Some(all) = &mut self.gathering {
                all.fields
                    .insert(TITLE.into(), value.unwrap_or(Value::Null));
            }
        }
        Ok(())
    }

    /// Queues `images` (those shown), else the selection, to be taken out
    /// of the Library by the host (`library.write`); how many.
    ///
    /// # Errors
    /// No photo to take out.
    pub fn remove_from_library(&mut self, images: Option<Vec<String>>) -> Result<usize, String> {
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.ask_write(WriteAsk::Remove(
            keys,
            crate::library_history::current_batch(),
        ));
        Ok(count)
    }

    /// Turns `images` (those shown), else the photos a write acts on
    /// ([`Library::targets`]): shown turned at once, as a mark is (their
    /// pictures held turned in place, nothing fetched again), and queued
    /// to be written by the host (`library.write`); how many. The host
    /// reads them back once written: a refused write turns them back.
    ///
    /// # Errors
    /// No photo to turn.
    pub fn rotate(&mut self, images: Option<Vec<String>>, turn: Turn) -> Result<usize, String> {
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.show_turn(&keys, turn);
        self.ask_write(WriteAsk::Rotate(
            keys,
            turn,
            crate::library_history::current_batch(),
        ));
        Ok(count)
    }

    /// Shows `keys` turned by `turn` now, before the vault holds it (as
    /// the vault turns them: a photo named twice turns once).
    fn show_turn(&mut self, keys: &[String], turn: Turn) {
        let mut seen = std::collections::HashSet::new();
        for key in keys.iter().filter(|k| seen.insert(k.as_str())) {
            let Some(i) = self.at(key) else { continue };
            let now = self.entries[i].rotation;
            let to = turn.from(now);
            if to != now {
                self.entries[i].rotation = to;
                self.turn_pictures(key);
            }
        }
        self.shown_changed();
    }

    /// Queues `images` (those shown), else the selection, to have their
    /// metadata saved to their sidecars by the host (`library.write`);
    /// how many.
    ///
    /// # Errors
    /// No photo to save.
    pub fn save_metadata(&mut self, images: Option<Vec<String>>) -> Result<usize, String> {
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.ask_write(WriteAsk::SaveMetadata(keys));
        Ok(count)
    }

    /// Queues `images` (those shown), else the selection, to be
    /// duplicated by the host (`library.write`); how many.
    ///
    /// # Errors
    /// No photo to duplicate.
    pub fn duplicate(
        &mut self,
        images: Option<Vec<String>>,
        from: helios_vault::versions::DuplicateFrom,
    ) -> Result<usize, String> {
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.ask_write(WriteAsk::Duplicate(keys, from));
        Ok(count)
    }

    /// Queues `images` (those shown), else the selection, for their files
    /// to go to the trash (`library.write`); how many.
    ///
    /// # Errors
    /// No photo.
    pub fn ask_trash(
        &mut self,
        images: Option<Vec<String>>,
        confirmed: bool,
    ) -> Result<usize, String> {
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.ask_write(WriteAsk::Trash(TrashAsk {
            images: keys,
            confirmed,
            rejected: false,
        }));
        Ok(count)
    }

    /// Queues the rejected photos shown (or `images`, those of them still
    /// rejected) for their files to go to the trash; how many.
    ///
    /// # Errors
    /// No rejected photo.
    pub fn ask_delete_rejected(
        &mut self,
        images: Option<Vec<String>>,
        confirmed: bool,
    ) -> Result<usize, String> {
        let rejected = self.shown_where(|e| e.rejected);
        let keys: Vec<String> = match images {
            Some(ids) => ids.into_iter().filter(|i| rejected.contains(i)).collect(),
            None => rejected,
        };
        if keys.is_empty() {
            return Err("no rejected photo shown".into());
        }
        let count = keys.len();
        self.ask_write(WriteAsk::Trash(TrashAsk {
            images: keys,
            confirmed,
            rejected: true,
        }));
        Ok(count)
    }
}

/// Edit > Select None and Invert Selection: a list of the bar's Edit
/// menu ([`select_entries`]).
pub const SELECT_LIST: &str = "helios.library.select";
/// Edit > Select Similar ▸, the submenu holding [`SIMILAR_LIST`].
pub const SIMILAR_MENU: egui_pop::model::ids::MenuId =
    egui_pop::model::ids::MenuId::from_static("helios.library.selectSimilar");
/// Edit > Select Similar ▸'s entries ([`similar_entries`]).
pub const SIMILAR_LIST: &str = "helios.library.selectSimilar";
/// Edit > Copy Marks and the two pastes ([`marks_entries`]).
pub const MARKS_LIST: &str = "helios.library.marks";

/// A menu entry of the selection and marks commands: its label, its
/// command and the command's arguments. The Edit menu (as Lightroom's
/// Edit > Select None, Invert Selection) and the photo views' context
/// menu show the same entries; the keys beside them are the keymap's.
pub type MenuEntry = (helios_core::Message, &'static str, Value);

/// Select None and Invert Selection.
pub fn select_entries() -> [MenuEntry; 2] {
    use helios_core::Message;
    [
        (
            Message::new("gui-library-select-none", "Select None"),
            SELECT_NONE_COMMAND,
            Value::Null,
        ),
        (
            Message::new("gui-library-select-invert", "Invert Selection"),
            SELECT_INVERT_COMMAND,
            Value::Null,
        ),
    ]
}

/// Select Similar ▸: taken the same day, in the same stack.
pub fn similar_entries() -> [MenuEntry; 2] {
    use helios_core::Message;
    [
        (
            Message::new("gui-library-select-similar-day", "Taken the Same Day"),
            SELECT_SIMILAR_COMMAND,
            json!({ "by": "day" }),
        ),
        (
            Message::new("gui-library-select-similar-stack", "In the Same Stack"),
            SELECT_SIMILAR_COMMAND,
            json!({ "by": "stack" }),
        ),
    ]
}

/// Copy Marks, Paste Marks (merged) and Paste Marks, Replacing
/// (overwriting), as darktable's selective metadata paste.
pub fn marks_entries() -> [MenuEntry; 3] {
    use helios_core::Message;
    [
        (
            Message::new("gui-library-marks-copy", "Copy Marks"),
            MARKS_COPY_COMMAND,
            Value::Null,
        ),
        (
            Message::new("gui-library-marks-paste", "Paste Marks"),
            MARKS_PASTE_COMMAND,
            json!({ "mode": "merge" }),
        ),
        (
            Message::new(
                "gui-library-marks-paste-overwrite",
                "Paste Marks, Replacing",
            ),
            MARKS_PASTE_COMMAND,
            json!({ "mode": "overwrite" }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Entry, StackOf};
    use egui_pop::views::library::Flag;

    fn entry(id: &str, day: &str, stack: Option<&str>) -> Entry {
        Entry {
            id: id.into(),
            name: format!("{id}.jpg"),
            day: Some(day.into()),
            stack: stack.map(|s| StackOf {
                id: s.into(),
                top: "b".into(),
                count: 2,
            }),
            ..Entry::default()
        }
    }

    fn library() -> Library {
        let mut lib = Library::default();
        lib.set_entries(vec![
            entry("a", "2024-06-01", None),
            entry("b", "2024-06-01", Some("s")),
            entry("c", "2024-06-02", Some("s")),
            entry("d", "2024-06-03", None),
        ]);
        lib
    }

    /// A picture `w` by `h`, as the thumbnails' cache gives it.
    fn rgb(w: u32, h: u32) -> helios_thumbs::Rgb8 {
        helios_thumbs::Rgb8 {
            width: w,
            height: h,
            pixels: (0..w * h * 3).map(|i| (i % 251) as u8).collect(),
        }
    }

    #[test]
    fn a_turn_shows_at_once_from_the_pictures_held_and_asks_nothing() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let ctx = egui::Context::default();
        let mut lib = library();
        // A stub that never answers: every ask is counted, none answered.
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let on_view = asked.clone();
        lib.set_on_view(move |ids| on_view.borrow_mut().extend(ids.iter().cloned()));
        let on_large = asked.clone();
        lib.set_on_large(move |id| on_large.borrow_mut().push(format!("large {id}")));
        let sink = lib.thumbnails();
        assert!(sink.send_srgb("a".into(), rgb(4, 2)));
        assert!(sink.send_large("a".into(), rgb(8, 4)));
        lib.set_versions(
            "a".into(),
            vec![crate::library::VersionHead {
                version: "v1".into(),
                number: 1,
                label: None,
                current: true,
            }],
        );
        lib.version_sink().send(crate::head_render::VersionRender {
            id: "a".into(),
            version: "v1".into(),
            picture: Ok(rgb(6, 2)),
        });
        lib.receive(&ctx);
        let texture = lib.thumb_texture("a");
        assert_eq!(lib.thumb_size("a"), Some([4, 2]));

        // Rotate Right: turned at once, in the same texture.
        lib.select_ids(&["a".into()]);
        assert_eq!(lib.rotate(None, Turn::Right), Ok(1));
        assert_eq!(lib.entry("a").map(|e| e.rotation), Some(1));
        assert_eq!(lib.thumb_size("a"), Some([2, 4]));
        assert_eq!(lib.thumb_texture("a"), texture, "the texture kept");
        assert_eq!(lib.large_thumbnail("a"), Some([4, 8]));
        assert_eq!(lib.version_render("a", "v1"), Some([2, 6]));
        // Nothing dropped, so nothing asked again.
        lib.receive(&ctx);
        assert!(lib.textures.take_missing().is_empty());
        assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
        // Twice more: a half turn from the pixels as they came.
        assert_eq!(lib.rotate(None, Turn::Right), Ok(1));
        assert_eq!(lib.thumb_size("a"), Some([4, 2]));
        assert_eq!(lib.entry("a").map(|e| e.rotation), Some(2));

        // The write refused, the vault's value read back: turned back.
        lib.show_field("a", helios_vault::rotation::ROTATION, None);
        assert_eq!(lib.entry("a").map(|e| e.rotation), Some(0));
        assert_eq!(lib.thumb_size("a"), Some([4, 2]));
        assert_eq!(lib.large_thumbnail("a"), Some([8, 4]));
        assert_eq!(lib.version_render("a", "v1"), Some([6, 2]));
        // Reset of an upright photo: nothing to turn.
        assert_eq!(lib.rotate(None, Turn::Reset), Ok(1));
        assert_eq!(lib.thumb_texture("a"), texture);
        assert!(asked.borrow().is_empty());
    }

    #[test]
    fn a_turned_picture_shows_the_pixels_turned() {
        let ctx = egui::Context::default();
        let mut picture = crate::thumb_textures::Turnable::load(
            &ctx,
            "t".into(),
            egui::ColorImage::from_rgb([3, 1], &[1, 0, 0, 2, 0, 0, 3, 0, 0]),
            0,
        );
        assert!(picture.turn(1));
        assert_eq!(picture.texture().size(), [1, 3]);
        assert_eq!(picture.turns(), 1);
        assert!(picture.turn(5), "a quarter turn, as 1");
        assert_eq!(picture.turns(), 1);
        let mut fixed = crate::thumb_textures::Turnable::fixed(picture.texture().clone());
        assert!(!fixed.turn(1), "a placeholder never turns");
    }

    #[test]
    fn selection_commands_select_none_invert_and_similar() {
        let mut lib = library();
        lib.select_ids(&["a".into()]);
        assert_eq!(lib.select_similar(Similar::Day), Ok(2));
        assert_eq!(lib.selection(), ["a", "b"]);
        assert_eq!(lib.invert_selection(), 2);
        assert_eq!(lib.selection(), ["c", "d"]);
        lib.select_ids(&["c".into()]);
        assert_eq!(lib.select_similar(Similar::Stack), Ok(2));
        assert_eq!(lib.selection(), ["b", "c"]);
        lib.select_ids(&["d".into()]);
        assert!(lib.select_similar(Similar::Stack).is_err(), "in no stack");
        lib.select_none();
        assert!(lib.selection().is_empty());
        assert!(lib.targets().is_err(), "no cursor left either");
        assert_eq!(lib.invert_selection(), 4);
        assert!(Similar::parse("week").is_err());
    }

    #[test]
    fn duplicate_queues_the_selection_or_the_photos_named() {
        use helios_vault::versions::DuplicateFrom;
        let mut lib = library();
        lib.select_none();
        assert!(lib.duplicate(None, DuplicateFrom::Current).is_err());
        lib.select_ids(&["b".into()]);
        assert_eq!(lib.duplicate(None, DuplicateFrom::Current), Ok(1));
        assert_eq!(
            lib.duplicate(Some(vec!["c".into()]), DuplicateFrom::Original),
            Ok(1)
        );
        assert_eq!(
            lib.asked_duplicates(),
            [
                (vec!["b".to_string()], DuplicateFrom::Current),
                (vec!["c".to_string()], DuplicateFrom::Original)
            ]
        );
        lib.set_heads_of("b", 2);
        assert_eq!(lib.heads_of("b"), Some(2));
        lib.set_heads_of("b", 1);
        assert_eq!(lib.heads_of("b"), None, "one head: no badge");
    }

    #[test]
    fn file_commands_queue_the_selection_or_the_photos_named() {
        let mut lib = library();
        lib.select_none();
        let rename = crate::library::file_ops::FilesAction::Rename(
            crate::library::file_ops::DEFAULT_PATTERN.into(),
        );
        assert!(lib.ask_files(None, rename.clone(), false).is_err());
        lib.select_ids(&["a".into(), "c".into()]);
        assert_eq!(lib.ask_files(None, rename.clone(), false), Ok(2));
        assert!(
            lib.ask_files(
                None,
                crate::library::file_ops::FilesAction::Move(" ".into()),
                false
            )
            .is_err()
        );
        assert_eq!(
            lib.ask_files(
                Some(vec!["d".into()]),
                crate::library::file_ops::FilesAction::Move("/x".into()),
                true
            ),
            Ok(1)
        );
        let relink = crate::library::file_ops::FilesAction::Relink {
            from: "/old".into(),
            to: "/new".into(),
        };
        assert_eq!(lib.ask_files(None, relink.clone(), false), Ok(0));
        assert_eq!(
            lib.asked_files(),
            [
                crate::library::file_ops::FilesAsk {
                    images: vec!["a".into(), "c".into()],
                    action: rename,
                    confirmed: false
                },
                crate::library::file_ops::FilesAsk {
                    images: vec!["d".into()],
                    action: crate::library::file_ops::FilesAction::Move("/x".into()),
                    confirmed: true
                },
                crate::library::file_ops::FilesAsk {
                    images: vec![],
                    action: relink,
                    confirmed: true
                },
            ]
        );
    }

    #[test]
    fn save_metadata_queues_the_selection_or_the_photos_named() {
        let mut lib = library();
        lib.select_none();
        assert!(lib.save_metadata(None).is_err(), "nothing selected");
        lib.select_ids(&["a".into(), "c".into()]);
        assert_eq!(lib.save_metadata(None), Ok(2));
        assert!(lib.save_metadata(Some(vec!["zz".into()])).is_err());
        assert_eq!(lib.save_metadata(Some(vec!["d".into()])), Ok(1));
        assert_eq!(
            lib.asked_metadata_saves(),
            [vec!["a".to_string(), "c".into()], vec!["d".to_string()]]
        );
    }

    #[test]
    fn rotate_queues_the_selection_or_the_photos_named() {
        let mut lib = library();
        lib.select_none();
        assert!(lib.rotate(None, Turn::Right).is_err(), "nothing selected");
        lib.select_ids(&["a".into(), "c".into()]);
        assert_eq!(lib.rotate(None, Turn::Left), Ok(2));
        assert_eq!(
            lib.rotate(Some(vec!["d".into(), "zz".into()]), Turn::Reset),
            Ok(1)
        );
        assert_eq!(
            lib.asked_rotations(),
            [
                (vec!["a".to_string(), "c".into()], Turn::Left, None),
                (vec!["d".to_string()], Turn::Reset, None)
            ]
        );
        assert!(lib.asked_rotations().is_empty());
    }

    #[test]
    fn each_mark_key_is_a_group_edit_and_a_paste_one_for_all_its_marks() {
        let mut lib = library();
        lib.select_ids(&["a".into(), "c".into()]);
        lib.rate(4).unwrap();
        lib.toggle_label("red").unwrap();
        lib.flag(Flag::Pick).unwrap();
        let asked = lib.asked_meta();
        let what: Vec<MetaWhat> = asked.iter().map(|e| e.what).collect();
        assert_eq!(what, [MetaWhat::Rate, MetaWhat::Label, MetaWhat::Flag]);
        assert!(asked.iter().all(|e| e.images == ["a", "c"]), "{asked:?}");
        assert_eq!(asked[0].fields["rating"], json!(4));
        assert_eq!(asked[1].labels_add, ["red"]);
        assert_eq!(asked[2].fields["picked"], json!(true));
        assert_eq!(asked[2].fields["rejected"], Value::Null);
        // Shown at once.
        let a = lib.entry("a").unwrap();
        assert_eq!(
            (a.rating, a.picked, a.labels.as_slice()),
            (4, true, &["red".to_string()][..])
        );

        // A paste: one edit, every mark in it.
        lib.copy_marks(Some("a")).unwrap();
        assert_eq!(
            lib.paste_marks(
                Some(vec!["b".into(), "d".into()]),
                &MARK_KINDS,
                PasteMode::Overwrite
            ),
            Ok(2)
        );
        let asked = lib.asked_meta();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let paste = &asked[0];
        assert_eq!(paste.what, MetaWhat::Paste);
        assert_eq!(paste.images, ["b", "d"]);
        assert_eq!(paste.fields["rating"], json!(4));
        assert_eq!(paste.fields["title"], Value::Null);
        assert_eq!(paste.labels_add, ["red"]);
        assert_eq!(paste.labels_remove, ["yellow", "green", "blue", "purple"]);
        assert_eq!(lib.entry("d").unwrap().rating, 4);
    }

    #[test]
    fn remove_queues_the_selection_or_the_photos_named() {
        let mut lib = library();
        lib.select_none();
        assert!(lib.remove_from_library(None).is_err(), "nothing selected");
        lib.select_ids(&["a".into(), "c".into()]);
        assert_eq!(lib.remove_from_library(None), Ok(2));
        assert_eq!(
            lib.remove_from_library(Some(vec!["d".into(), "zz".into()])),
            Ok(1),
            "a photo not shown is left out"
        );
        assert!(lib.remove_from_library(Some(vec!["zz".into()])).is_err());
        assert_eq!(
            lib.asked_removals(),
            [
                (vec!["a".to_string(), "c".into()], None),
                (vec!["d".to_string()], None)
            ]
        );
        assert!(lib.asked_removals().is_empty());
    }

    #[test]
    fn delete_rejected_takes_only_the_rejected_photos_shown() {
        let mut lib = library();
        assert!(
            lib.ask_delete_rejected(None, false).is_err(),
            "none rejected"
        );
        let reject = |mut e: crate::library::Entry| {
            e.rejected = true;
            e
        };
        lib.set_entries(vec![
            entry("a", "2024-06-01", None),
            reject(entry("b", "2024-06-01", Some("s"))),
            entry("c", "2024-06-02", Some("s")),
            reject(entry("d", "2024-06-03", None)),
        ]);
        lib.select_ids(&["a".into()]);
        assert_eq!(lib.ask_delete_rejected(None, false), Ok(2));
        assert_eq!(
            lib.ask_delete_rejected(Some(vec!["a".into(), "d".into()]), true),
            Ok(1),
            "a photo not rejected is left out"
        );
        assert_eq!(lib.ask_trash(None, false), Ok(1), "the selection");
        let asks = lib.asked_trash_asks();
        assert_eq!(asks[0].images, ["b", "d"]);
        assert!(asks[0].rejected && !asks[0].confirmed);
        assert_eq!(asks[1].images, ["d"]);
        assert!(asks[1].confirmed);
        assert_eq!(asks[2].images, ["a"]);
        assert!(!asks[2].rejected);
    }
}
