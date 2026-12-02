//! The Library trash as Explore shows it (`docs/library.md`, "Trash"):
//! the photos deleted, the oldest first, each with when it was trashed and
//! its size, the total against the trash's quota
//! (`library.trash.quota_gb`), **Restore** (the photos chosen, through
//! [`RESTORE_COMMAND`]) and **Empty Trash** (asked first, through
//! [`EMPTY_TRASH_COMMAND`]).
//!
//! An Explore mode rather than a query key: the vault's queries answer
//! only photos in the Library, and a trashed photo is out of it. The host
//! reads the trash (`library.trash.list`) when the view wants it
//! ([`super::Library::take_trash_wanted`]): first shown, and after each
//! delete, restore or purge.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

/// Puts photos back from the Library trash (`images`: ids, else the
/// photos chosen in the Trash view; `library.images.restore`).
pub const RESTORE_COMMAND: &str = "library.restore";

/// Empty Trash: every photo in the Library trash purged, every copy on
/// every node, asked first unless `confirmed` (`library.trash.empty`).
pub const EMPTY_TRASH_COMMAND: &str = "library.emptyTrash";

/// The setting holding the trash's quota, in GB.
pub const QUOTA_SETTING: &str = helios_library::photo_trash::QUOTA_SETTING;

/// The trash's quota in GB as the settings say now, as f64 bits; NaN
/// bits while unknown (the node's default then).
static QUOTA_GB: AtomicU64 = AtomicU64::new(0x7ff8_0000_0000_0000);

/// Keeps the trash's quota the settings say (`library.trash.quota_gb`),
/// sent with every delete so the node honours it
/// (`crate::settings_changed::listen_trash_quota`).
pub fn set_quota_gb(gb: Option<f64>) {
    QUOTA_GB.store(gb.unwrap_or(f64::NAN).to_bits(), Ordering::Relaxed);
}

/// The trash's quota in GB the settings say, `None` while unknown.
pub fn quota_gb() -> Option<f64> {
    Some(f64::from_bits(QUOTA_GB.load(Ordering::Relaxed))).filter(|g| !g.is_nan())
}

/// One photo in the trash, as `library.trash.list` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// The photo's id (hex).
    pub image: String,
    /// Its file's name, when the node knows one.
    pub name: String,
    /// When it was trashed (seconds since the epoch).
    pub at: u64,
    /// Its size in bytes, as the quota counts it.
    pub size: u64,
}

/// The photos of `library.trash.list`'s answer, in its order (the oldest
/// first).
pub fn trashed_of(answer: &Value) -> Vec<Trashed> {
    answer["photos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let image = p["image"].as_str()?.to_string();
            Some(Trashed {
                name: p["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| image.chars().take(12).collect(), String::from),
                image,
                at: p["at"].as_u64().unwrap_or(0),
                size: p["size"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// The Trash view's state.
#[derive(Debug)]
pub struct TrashView {
    /// The photos in the trash as last read; none until read.
    pub rows: Option<Vec<Trashed>>,
    /// Whether the host must read the trash again.
    pub wanted: bool,
    /// The photos chosen, for Restore.
    pub chosen: BTreeSet<String>,
}

impl Default for TrashView {
    fn default() -> Self {
        Self {
            rows: None,
            wanted: true,
            chosen: BTreeSet::new(),
        }
    }
}

impl TrashView {
    /// The bytes the trash holds.
    pub fn total(&self) -> u64 {
        self.rows.iter().flatten().map(|t| t.size).sum()
    }

    /// The trash as read: the photos chosen that left it are no longer.
    pub fn set(&mut self, rows: Vec<Trashed>) {
        self.chosen.retain(|id| rows.iter().any(|t| &t.image == id));
        self.rows = Some(rows);
    }

    /// Chooses `image`, or unchooses it when chosen.
    pub fn toggle(&mut self, image: &str) {
        if !self.chosen.remove(image) {
            self.chosen.insert(image.to_string());
        }
    }
}

/// The quota in bytes for `gb` (the default when unknown or negative).
pub fn quota_bytes(gb: Option<f64>) -> u64 {
    helios_library::photo_trash::quota_bytes(gb)
}

impl super::Library {
    /// The Trash view's state.
    pub fn trash_view(&self) -> &TrashView {
        &self.trash
    }

    /// Whether Explore has anything to show: photos in the Library, or
    /// photos in its trash (a Library whose every photo was deleted still
    /// reaches its Trash view).
    pub fn explorable(&self) -> bool {
        !self.entries.is_empty() || self.trash.rows.as_ref().is_some_and(|r| !r.is_empty())
    }

    /// Whether the host must read the trash ([`Self::set_trash`]), once.
    pub fn take_trash_wanted(&mut self) -> bool {
        std::mem::replace(&mut self.trash.wanted, false)
    }

    /// Asks the host to read the trash again (a delete, a restore, a
    /// purge).
    pub fn ask_trash_list(&mut self) {
        self.trash.wanted = true;
    }

    /// The trash as the node holds it, the oldest first.
    pub fn set_trash(&mut self, rows: Vec<Trashed>) {
        self.trash.set(rows);
    }

    /// Chooses a photo of the Trash view, or unchooses it.
    pub fn toggle_trashed(&mut self, image: &str) {
        self.trash.toggle(image);
    }

    /// Queues `images`, else the photos chosen in the Trash view, to be
    /// put back in the Library (`library.write`); how many.
    ///
    /// # Errors
    /// No photo.
    pub fn ask_restore(&mut self, images: Option<Vec<String>>) -> Result<usize, String> {
        let keys: Vec<String> =
            images.unwrap_or_else(|| self.trash.chosen.iter().cloned().collect());
        if keys.is_empty() {
            return Err("no photo of the trash chosen".into());
        }
        let count = keys.len();
        self.trash.chosen.clear();
        self.ask_write(crate::library_write::WriteAsk::Restore(keys));
        Ok(count)
    }

    /// Queues Empty Trash (`library.write`): asked first unless
    /// `confirmed`.
    pub fn ask_empty_trash(&mut self, confirmed: bool) {
        self.ask_write(crate::library_write::WriteAsk::EmptyTrash(confirmed));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_list_is_read_in_order_and_a_choice_left_the_trash_is_dropped() {
        let answer = json!({ "photos": [
            { "image": "0a", "name": "a.raf", "at": 10, "size": 100 },
            { "image": "0b", "at": 20, "size": 50 },
        ] });
        let rows = trashed_of(&answer);
        assert_eq!(rows[0].name, "a.raf");
        assert_eq!(rows[1].name, "0b", "no name: its id");
        let mut view = TrashView::default();
        view.toggle("0a");
        view.toggle("0b");
        view.toggle("0b");
        view.set(rows);
        assert_eq!(view.total(), 150);
        assert_eq!(view.chosen.iter().collect::<Vec<_>>(), ["0a"]);
        view.set(trashed_of(&json!({ "photos": [] })));
        assert!(view.chosen.is_empty());
    }

    #[test]
    fn the_quota_follows_the_setting_and_falls_back_to_the_default() {
        set_quota_gb(None);
        assert_eq!(quota_gb(), None);
        assert_eq!(quota_bytes(quota_gb()), 20_000_000_000);
        set_quota_gb(Some(1.5));
        assert_eq!(quota_gb(), Some(1.5));
        set_quota_gb(None);
    }
}
