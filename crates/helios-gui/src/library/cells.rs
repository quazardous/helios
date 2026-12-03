//! A photo's versions as cells of the grid (L10, L-C5 option C): with
//! `library.view.set versions: cells`, a photo with more than one head
//! shows one cell per head, side by side, each drawn from its own render
//! ([`super::versions`]) with its number on a badge. The cells' keys
//! (`<photo>#v<number>`) live in a grid state of their own
//! ([`super::gallery::Gallery`]'s `cells`): the gallery's selection, the
//! marks and the commands stay per photo, as the vault keeps them
//! (L-C5: a version has no marks of its own). Opening a cell makes its
//! head the current one (`library.versions.switch`, one history step),
//! then opens the photo.

use std::collections::HashSet;

use egui_pop::views::library::{
    Badge, LibraryItems, Marks, Signal, Stack, Thumb, ThumbSource, Tone as BadgeTone,
};
use helios_core::Message;

use super::versions::{VersionHead, VersionRenders};
use super::{Items, Library, Thumbs};

/// What separates a photo's id from its version's number in a cell's
/// key (a photo's id is hex: it never holds it).
const SEP: &str = "#v";

/// The longest side the cells' renders are asked at, in pixels.
const CELL_RENDER: u32 = 384;

/// The key of the cell showing head `number` (from 1) of `photo`.
pub fn cell_key(photo: &str, number: usize) -> String {
    format!("{photo}{SEP}{number}")
}

/// The photo a cell's key shows (a photo's own key: itself).
pub fn photo_of(key: &str) -> &str {
    key.split_once(SEP).map_or(key, |(photo, _)| photo)
}

/// The head a cell's key shows, when it shows one.
pub fn number_of(key: &str) -> Option<usize> {
    key.split_once(SEP).and_then(|(_, n)| n.parse().ok())
}

/// Keys mapped to their photos, each once, in order.
fn photos_of(keys: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    keys.iter()
        .map(|k| photo_of(k).to_string())
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

/// The grid's cells: [`Items`] over the photos repeated once per head,
/// `numbers` giving each cell's head (0: a photo's one cell).
pub(super) struct CellItems<'a> {
    pub(super) items: Items<'a>,
    pub(super) numbers: &'a [usize],
    /// The photos with several heads: a stack's top shows as its first.
    pub(super) heads: &'a std::collections::HashMap<String, usize>,
}

impl CellItems<'_> {
    fn number(&self, index: usize) -> usize {
        self.numbers.get(index).copied().unwrap_or(0)
    }
}

impl LibraryItems<String> for CellItems<'_> {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn key(&self, index: usize) -> String {
        let id = &self.items.entry(index).id;
        match self.number(index) {
            0 => id.clone(),
            n => cell_key(id, n),
        }
    }

    /// "IMG_0012.jpg, version 2" for a head's cell.
    fn label(&self, index: usize) -> String {
        let name = self.items.label(index);
        match self.number(index) {
            0 => name,
            n => crate::i18n::text(
                &self.items.words.ctx,
                Message::new("gui-library-version-cell", "{ $name }, version { $number }")
                    .with("name", name)
                    .with("number", n),
            ),
        }
    }

    fn marks(&self, index: usize) -> Marks {
        self.items.marks(index)
    }

    fn stack(&self, index: usize) -> Option<Stack<String>> {
        let mut s = self.items.stack(index)?;
        if self.heads.get(&s.top).is_some_and(|n| *n > 1) {
            s.top = cell_key(&s.top, 1);
        }
        Some(s)
    }

    /// The photo's badges (its versions count left out: each head is a
    /// cell), and the head's number.
    fn badges(&self, index: usize) -> Vec<Badge> {
        let mut badges = self.items.badges(index);
        if let n @ 1.. = self.number(index) {
            badges.push(Badge::new(format!("v{n}")).tone(BadgeTone::Info));
        }
        badges
    }

    fn revision(&self) -> u64 {
        self.items.revision()
    }
}

/// The cells' pictures: a head's own render once it landed, the photo's
/// thumbnail until then.
pub(super) struct CellThumbs<'a> {
    pub(super) thumbs: Thumbs<'a>,
    pub(super) heads: &'a [(String, Vec<VersionHead>)],
    pub(super) renders: &'a VersionRenders,
}

impl ThumbSource<String> for CellThumbs<'_> {
    fn thumb(&self, key: &String, size: u32) -> Thumb {
        let photo = photo_of(key);
        let render = number_of(key).and_then(|n| {
            let heads = &self.heads.iter().find(|(id, _)| id == photo)?.1;
            let head = heads.iter().find(|h| h.number == n)?;
            self.renders.texture(photo, &head.version)
        });
        match render {
            Some(t) => {
                let [w, h] = t.size();
                Thumb::Ready {
                    texture: t.id(),
                    size: [w as u32, h as u32],
                }
            }
            None => self.thumbs.thumb(&photo.to_string(), size),
        }
    }

    /// The photos in view, each once: their thumbnails are fed.
    fn wanted(&self, keys: &[String], size: u32) {
        self.thumbs.wanted(&photos_of(keys), size);
    }
}

impl Library {
    /// Whether the gallery in force shows a photo's versions as cells.
    pub(super) fn shows_cells(&self) -> bool {
        self.view.versions == helios_template::VersionsShown::Cells
    }

    /// The cells the grid shows: the entries' places, a photo with
    /// several heads once per head, and each cell's head (0: none).
    pub(super) fn cells_order(&self) -> (Vec<usize>, Vec<usize>) {
        let mut order = Vec::with_capacity(self.view.order.len());
        let mut numbers = Vec::with_capacity(self.view.order.len());
        for &i in &self.view.order {
            match self.heads_of(&self.entries[i].id).filter(|n| *n > 1) {
                Some(n) => {
                    for number in 1..=n {
                        order.push(i);
                        numbers.push(number);
                    }
                }
                None => {
                    order.push(i);
                    numbers.push(0);
                }
            }
        }
        (order, numbers)
    }

    /// The cell a photo selected shows as: its current head's, else its
    /// first's, else its own.
    fn cell_of(&self, photo: &str) -> String {
        if self.heads_of(photo).unwrap_or(1) < 2 {
            return photo.to_string();
        }
        let current = self
            .versions_of(photo)
            .and_then(|heads| heads.iter().find(|h| h.current))
            .map_or(1, |h| h.number);
        cell_key(photo, current)
    }

    /// Before the cells are drawn: their state follows the gallery's,
    /// its zoom, its stacks opened and its selection (unless the cells
    /// selected are already the photos selected, which keeps the head
    /// the user picked and the anchor of a range).
    pub(super) fn cells_before(&mut self) {
        let zoom = self.view.state.zoom();
        self.view.cells.set_zoom(zoom);
        let tops: Vec<String> = (self.view.order.iter())
            .filter_map(|&i| self.entries[i].stack.as_ref())
            .map(|s| s.top.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for top in tops {
            let expanded = self.view.state.is_expanded(&top);
            let key = if self.heads_of(&top).unwrap_or(1) > 1 {
                cell_key(&top, 1)
            } else {
                top
            };
            self.view.cells.set_expanded(key, expanded);
        }
        let photos = self.view.state.selection();
        let (keys, cursor) = (photos.keys().to_vec(), photos.cursor().cloned());
        let cells = self.view.cells.selection();
        let same = photos_of(cells.keys()).into_iter().collect::<HashSet<_>>()
            == keys.iter().cloned().collect::<HashSet<_>>()
            && cells.cursor().map(|c| photo_of(c).to_string()) == cursor;
        if !same {
            let keys: Vec<String> = keys.iter().map(|k| self.cell_of(k)).collect();
            let cursor = cursor.map(|c| self.cell_of(&c));
            self.view.cells.set_selection(keys, cursor);
        }
    }

    /// After the cells are drawn: the gallery takes their zoom and their
    /// selection as photos; their signals are said of photos (a mark on a
    /// head's cell marks the photo), a cell opened switches to its head
    /// first. The heads of the photos in view are listed and rendered.
    pub(super) fn cells_after(&mut self, signals: Vec<Signal<String>>) -> Vec<Signal<String>> {
        let zoom = self.view.cells.zoom();
        if zoom != self.view.state.zoom() {
            self.view.state.set_zoom(zoom);
        }
        let cells = self.view.cells.selection();
        let keys = photos_of(cells.keys());
        let cursor = cells.cursor().map(|c| photo_of(c).to_string());
        let photos = self.view.state.selection();
        if photos.keys() != keys.as_slice() || photos.cursor() != cursor.as_ref() {
            self.view.state.set_selection(keys, cursor);
        }
        let mut out = Vec::with_capacity(signals.len());
        for s in signals {
            out.push(match s {
                Signal::Select { keys, cursor } => Signal::Select {
                    keys: photos_of(&keys),
                    cursor: cursor.map(|c| photo_of(&c).to_string()),
                },
                Signal::Rate { keys, rating } => Signal::Rate {
                    keys: photos_of(&keys),
                    rating,
                },
                Signal::Label { keys, label, on } => Signal::Label {
                    keys: photos_of(&keys),
                    label,
                    on,
                },
                Signal::Flag { keys, flag } => Signal::Flag {
                    keys: photos_of(&keys),
                    flag,
                },
                Signal::Tag { keys, add, remove } => Signal::Tag {
                    keys: photos_of(&keys),
                    add,
                    remove,
                },
                Signal::DragOut { keys } => Signal::DragOut {
                    keys: photos_of(&keys),
                },
                Signal::Stack { top, expanded } => {
                    let top = photo_of(&top).to_string();
                    self.view.state.set_expanded(top.clone(), expanded);
                    Signal::Stack { top, expanded }
                }
                Signal::Activate { key } => match self.open_cell(&key) {
                    Some(photo) => Signal::Activate { key: photo },
                    None => continue,
                },
                other => other,
            });
        }
        self.ask_cells_versions();
        out
    }

    /// A cell opened: its photo, to open now, when its head is the
    /// current one (or no head is named); else the head is made current
    /// and the photo opens once the node switched it
    /// ([`Library::version_switched`]).
    fn open_cell(&mut self, key: &str) -> Option<String> {
        let photo = photo_of(key).to_string();
        let Some(number) = number_of(key) else {
            return Some(photo);
        };
        let head = self
            .versions_of(&photo)
            .and_then(|heads| heads.iter().find(|h| h.number == number))
            .cloned();
        match head {
            Some(head) if !head.current => match self.switch_version(&photo, &head.version) {
                Ok(()) => {
                    self.open_after_switch = Some((photo, head.version));
                    None
                }
                Err(e) => {
                    self.notes.push(e);
                    None
                }
            },
            _ => Some(photo),
        }
    }

    /// A head made current by the node (`Some((photo, version))`), or a
    /// switch refused (`None`): a cell opened waiting on it opens now, or
    /// not at all.
    pub fn version_switched(&mut self, switched: Option<(&str, &str)>) {
        let Some((photo, version)) = &self.open_after_switch else {
            return;
        };
        match switched {
            Some((p, v)) if p == photo && v == version => {
                self.activated = Some(photo.clone());
                self.open_after_switch = None;
                self.shown_changed();
            }
            Some(_) => {}
            None => self.open_after_switch = None,
        }
    }

    /// The heads of the photos with several in view: listed once, each
    /// head rendered.
    fn ask_cells_versions(&mut self) {
        let in_view = self.in_view.borrow().clone();
        for photo in in_view {
            if self.heads_of(&photo).unwrap_or(1) < 2 {
                continue;
            }
            match self.versions_of(&photo).map(<[VersionHead]>::to_vec) {
                Some(heads) => {
                    for head in heads {
                        self.ask_version_render(&photo, &head.version, CELL_RENDER);
                    }
                }
                None => {
                    if !self.versions_asked.contains(&photo) {
                        self.versions_asked.push(photo.clone());
                        self.versions_wanted.push(photo);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_key_names_its_photo_and_head() {
        let key = cell_key("ab12", 3);
        assert_eq!(key, "ab12#v3");
        assert_eq!(photo_of(&key), "ab12");
        assert_eq!(number_of(&key), Some(3));
        assert_eq!(photo_of("ab12"), "ab12");
        assert_eq!(number_of("ab12"), None);
        assert_eq!(
            photos_of(&[key, "ab12#v1".into(), "cd".into()]),
            ["ab12", "cd"]
        );
    }
}
