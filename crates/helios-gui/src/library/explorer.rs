//! The Library's explorer (`docs/design/library.md`, "Virtual folders"):
//! the left panel shows one way into the photos at a time, its mode
//! chosen in a switch at its top and kept with each window's state.
//!
//! - **Folders**, the default: the virtual tree from the Library's root,
//!   each folder with its photos counted through the folders below it
//!   (`library.vfolder.list`); a click browses it through the `vfolder:`
//!   key, the folders below it included.
//! - **Physical**: the volumes and the folders on them, as before.
//! - **Albums**, **Keywords**, **Imports**: their trees, as before.
//! - **Dates**: years, months and days, built from the photos' capture
//!   days ([`date_tree`]); a click scopes the grid through `captured:`.

use std::collections::BTreeMap;

use helios_core::Message;
use serde::{Deserialize, Serialize};

/// What the left panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Explorer {
    /// The virtual folders.
    #[default]
    Folders,
    /// The volumes and their folders on disk.
    Physical,
    /// The quick collections, albums and sets.
    Albums,
    Keywords,
    /// Years, months and days of capture.
    Dates,
    /// The import sessions.
    Imports,
}

impl Explorer {
    /// Every mode, in the switch's order.
    pub const ALL: [Explorer; 6] = [
        Explorer::Folders,
        Explorer::Physical,
        Explorer::Albums,
        Explorer::Keywords,
        Explorer::Dates,
        Explorer::Imports,
    ];

    /// Its name in the switch.
    pub fn label(self) -> Message {
        match self {
            Explorer::Folders => Message::new("gui-library-folders", "Folders"),
            Explorer::Physical => Message::new("gui-library-explorer-physical", "Physical"),
            Explorer::Albums => Message::new("gui-library-albums", "Albums"),
            Explorer::Keywords => Message::new("gui-library-keywords", "Keywords"),
            Explorer::Dates => Message::new("gui-library-explorer-dates", "Dates"),
            Explorer::Imports => Message::new("gui-library-imports", "Imports"),
        }
    }

    /// Whether it is the default (not kept).
    pub fn is_default(&self) -> bool {
        *self == Explorer::default()
    }
}

/// A virtual folder as the explorer shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VFolderRow {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    /// Its path from the root, `/`-separated.
    pub path: String,
    /// Its photos and those of the folders below it, each once.
    pub recursive: u64,
}

/// The virtual folders' counts, as far as they are read.
#[derive(Clone, Debug, Default)]
pub enum VFolderCounts {
    /// Not read since the photos or the folders last changed.
    #[default]
    Unread,
    /// The Folders mode shows: the host is to read them.
    Wanted,
    /// The host took the ask ([`super::Library::take_vfolders_wanted`]).
    Asked,
    /// Every folder below the root, each before the folders it holds.
    Read(Vec<VFolderRow>),
}

/// The folders of an answer of `library.vfolder.list` with `all`.
pub fn vfolders_of(answer: &serde_json::Value) -> Vec<VFolderRow> {
    answer["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(VFolderRow {
                id: f["id"].as_u64()?,
                parent: f["parent"].as_u64(),
                name: f["name"].as_str()?.to_string(),
                path: f["path"].as_str()?.to_string(),
                recursive: f["recursive"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// A level of the dates tree: a year, a month or a day, with how many
/// photos were taken then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateNode {
    /// Its `captured:` value: `2024`, `2024-06` or `2024-06-01`.
    pub key: String,
    /// What the row says: the year, the month's number or the day's.
    pub name: String,
    pub count: u64,
    pub children: Vec<DateNode>,
}

/// The dates tree of the photos' capture days (`YYYY-MM-DD`; a photo
/// without one is left out): the newest year first, each year's months
/// and each month's days in their order.
pub fn date_tree<'a>(days: impl IntoIterator<Item = &'a str>) -> Vec<DateNode> {
    let mut by: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, u64>>> = BTreeMap::new();
    for day in days {
        let mut parts = day.splitn(3, '-');
        let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if y.len() != 4 || m.len() != 2 || d.len() < 2 {
            continue;
        }
        let d = &d[..2];
        *by.entry(y)
            .or_default()
            .entry(m)
            .or_default()
            .entry(d)
            .or_default() += 1;
    }
    by.into_iter()
        .rev()
        .map(|(y, months)| {
            let months: Vec<DateNode> = months
                .into_iter()
                .map(|(m, days)| {
                    let days: Vec<DateNode> = days
                        .into_iter()
                        .map(|(d, n)| DateNode {
                            key: format!("{y}-{m}-{d}"),
                            name: format!("{y}-{m}-{d}"),
                            count: n,
                            children: Vec::new(),
                        })
                        .collect();
                    DateNode {
                        key: format!("{y}-{m}"),
                        name: format!("{y}-{m}"),
                        count: days.iter().map(|d| d.count).sum(),
                        children: days,
                    }
                })
                .collect();
            DateNode {
                key: y.to_string(),
                name: y.to_string(),
                count: months.iter().map(|m| m.count).sum(),
                children: months,
            }
        })
        .collect()
}

/// Puts the term `key:value` in a filter's text in place of any term of
/// one of `keys` (none: takes them out), the rest kept.
pub fn with_term(text: &str, keys: &[&str], key: &str, value: Option<&str>) -> String {
    let mut words: Vec<String> = super::tokens(text)
        .into_iter()
        .filter(|t| {
            let lower = t.to_lowercase();
            !keys.iter().any(|k| lower.starts_with(&format!("{k}:")))
        })
        .collect();
    if let Some(value) = value {
        words.push(format!("{key}:{}", super::quoted(value)));
    }
    words.join(" ")
}

/// The value of the first term of one of `keys` in a filter's text.
pub fn term(text: &str, keys: &[&str]) -> Option<String> {
    super::tokens(text).into_iter().find_map(|t| {
        let lower = t.to_lowercase();
        keys.iter().find_map(|k| {
            let k = format!("{k}:");
            lower
                .starts_with(&k)
                .then(|| super::unquoted(&t[k.len()..]))
                .filter(|v| !v.is_empty())
        })
    })
}

/// The keys of a virtual folder term.
pub const VFOLDER_KEYS: &[&str] = &["vfolder", "in"];
/// The keys of a capture date term.
pub const DATE_KEYS: &[&str] = &["captured", "date"];

impl super::Library {
    /// The mode the left panel shows in the gallery in force.
    pub fn explorer(&self) -> Explorer {
        self.view.explorer
    }

    /// Shows another mode in the gallery in force's left panel.
    pub fn set_explorer(&mut self, mode: Explorer) {
        self.view.explorer = mode;
    }

    /// Whether the host must read the virtual folders
    /// ([`super::Library::set_vfolders`]), once.
    pub fn take_vfolders_wanted(&mut self) -> bool {
        let wanted = matches!(self.vfolders, VFolderCounts::Wanted);
        if wanted {
            self.vfolders = VFolderCounts::Asked;
        }
        wanted
    }

    /// The virtual folders, as the vault counted them.
    pub fn set_vfolders(&mut self, folders: Vec<VFolderRow>) {
        self.shown_changed();
        self.vfolders = VFolderCounts::Read(folders);
    }

    /// The virtual folders are to be read again (one changed).
    pub fn forget_vfolders(&mut self) {
        self.vfolders = VFolderCounts::Unread;
    }

    /// The virtual folders, once read.
    pub fn vfolder_rows(&self) -> Option<&[VFolderRow]> {
        match &self.vfolders {
            VFolderCounts::Read(rows) => Some(rows),
            _ => None,
        }
    }

    /// Asks the host for the virtual folders when they are not read.
    pub(super) fn want_vfolders(&mut self) -> bool {
        if matches!(self.vfolders, VFolderCounts::Unread) {
            self.vfolders = VFolderCounts::Wanted;
            return true;
        }
        false
    }

    /// The virtual folder the filter browses (its `vfolder:` term).
    pub fn vfolder(&self) -> Option<String> {
        term(&self.view.filter.text, VFOLDER_KEYS)
    }

    /// Browses a virtual folder and those below it (its `vfolder:` term
    /// in place of any other), or none; the rest of the filter kept.
    pub fn set_vfolder(&mut self, path: Option<&str>) {
        self.set_term(VFOLDER_KEYS, "vfolder", path);
    }

    /// The capture date the filter is scoped to (its `captured:` term).
    pub fn date(&self) -> Option<String> {
        term(&self.view.filter.text, DATE_KEYS)
    }

    /// Scopes the library to a year, a month or a day of capture (its
    /// `captured:` term in place of any other), or to none.
    pub fn set_date(&mut self, key: Option<&str>) {
        self.set_term(DATE_KEYS, "captured", key);
    }

    fn set_term(&mut self, keys: &[&str], key: &str, value: Option<&str>) {
        let filter = egui_pop::views::library::filter::Filter {
            text: with_term(&self.view.filter.text, keys, key, value),
            ..self.view.filter.clone()
        };
        self.set_filter(filter);
    }

    /// The dates tree of the photos in the Library.
    pub fn date_nodes(&self) -> Vec<DateNode> {
        date_tree(self.entries.iter().filter_map(|e| e.day.as_deref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dates_tree_counts_each_year_month_and_day_newest_year_first() {
        let tree = date_tree([
            "2024-06-01",
            "2024-06-01",
            "2024-06-03",
            "2024-07-10",
            "2023-12-31",
            "not a day",
        ]);
        let years: Vec<(&str, u64)> = tree.iter().map(|y| (y.key.as_str(), y.count)).collect();
        assert_eq!(years, [("2024", 4), ("2023", 1)]);
        let months: Vec<(&str, u64)> = tree[0]
            .children
            .iter()
            .map(|m| (m.key.as_str(), m.count))
            .collect();
        assert_eq!(months, [("2024-06", 3), ("2024-07", 1)]);
        let days: Vec<(&str, u64)> = tree[0].children[0]
            .children
            .iter()
            .map(|d| (d.key.as_str(), d.count))
            .collect();
        assert_eq!(days, [("2024-06-01", 2), ("2024-06-03", 1)]);
    }

    #[test]
    fn a_term_replaces_its_key_and_aliases_the_rest_kept() {
        let text = "type:jpg in:Japan rating>=3";
        assert_eq!(term(text, VFOLDER_KEYS).as_deref(), Some("Japan"));
        let moved = with_term(text, VFOLDER_KEYS, "vfolder", Some("Japan/2019 trip"));
        assert_eq!(moved, "type:jpg rating>=3 vfolder:\"Japan/2019 trip\"");
        assert_eq!(
            term(&moved, VFOLDER_KEYS).as_deref(),
            Some("Japan/2019 trip")
        );
        assert_eq!(
            with_term(&moved, VFOLDER_KEYS, "vfolder", None),
            "type:jpg rating>=3"
        );
    }

    #[test]
    fn the_mode_is_folders_by_default_and_keeps_its_name() {
        assert_eq!(Explorer::default(), Explorer::Folders);
        assert_eq!(
            serde_json::to_value(Explorer::Dates).unwrap(),
            serde_json::json!("dates")
        );
    }
}
