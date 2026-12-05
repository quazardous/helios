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
//! - **Trash**: the photos in the Library trash, the oldest first, with
//!   when each was trashed and its size, the total against the trash's
//!   quota, Restore and Empty Trash (`super::trash_view`). Not a scope of
//!   the grid: the vault's queries answer only photos in the Library.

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
    /// The Library trash.
    Trash,
}

impl Explorer {
    /// Every mode, in the switch's order.
    pub const ALL: [Explorer; 7] = [
        Explorer::Folders,
        Explorer::Physical,
        Explorer::Albums,
        Explorer::Keywords,
        Explorer::Dates,
        Explorer::Imports,
        Explorer::Trash,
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
            Explorer::Trash => Message::new("gui-library-explorer-trash", "Trash"),
        }
    }

    /// Every mode's name, as [`EXPLORER_COMMAND`] takes it.
    pub fn names() -> Vec<String> {
        Explorer::ALL
            .iter()
            .filter_map(|m| serde_json::to_value(m).ok())
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    }

    /// Whether it is the default (not kept).
    pub fn is_default(&self) -> bool {
        *self == Explorer::default()
    }
}

/// The command switching the explorer's mode (`mode`), so agents and
/// scenarios drive it as a click does; without `mode`, says it.
pub const EXPLORER_COMMAND: &str = "library.explorer";

/// Runs [`EXPLORER_COMMAND`] on `library`: shows the mode `args.mode`
/// names (one of [`Explorer::ALL`]'s), or none to say it. Answers the
/// mode shown and every mode.
///
/// # Errors
/// `mode` names no mode.
pub fn explorer_command(
    library: &mut super::Library,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if let Some(mode) = mode_of(args)? {
        library.set_explorer(mode);
    }
    Ok(serde_json::json!({
        "mode": library.explorer(),
        "modes": Explorer::names(),
    }))
}

/// The command scoping a gallery to a virtual folder (`vfolder`: its
/// path from the root, null: the root, every photo), a folder on a disk
/// of any node (`folder`, [`folder_of`]; null: none) or a capture date
/// (`date`: a year, a month or a day, `2024-05`; null: every date), as a
/// click in the Explore panel does: the explorer's clicks go through it,
/// on the bus. `gallery` names the gallery (the one in force without).
/// Without `vfolder` or `date`, says the scope.
pub const BROWSE_COMMAND: &str = "library.browse";

/// Runs [`BROWSE_COMMAND`] on `library`: answers the gallery's virtual
/// folder, folder and date after the change.
///
/// # Errors
/// `vfolder`, `date` or `gallery` is neither a string nor null, `folder`
/// names no folder, or `gallery` names a gallery not made.
pub fn browse_command(
    library: &mut super::Library,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (vfolder, date) = browse_args(args)?;
    let folder = browse_folder(&readable_folder(library, args, "folder")?)?;
    let gallery = match args.get("gallery").filter(|v| !v.is_null()) {
        Some(serde_json::Value::String(g)) if library.has_gallery(g) => g.clone(),
        Some(other) => return Err(format!("`gallery`: {other} is no gallery shown")),
        None => library.gallery_id().to_string(),
    };
    library.with_gallery(&gallery, |l| {
        let changed = vfolder.is_some() || date.is_some() || folder.is_some();
        if let Some(path) = vfolder {
            l.set_vfolder(path.as_deref());
        }
        if let Some(place) = &folder {
            l.set_folder(place.as_ref().map(helios_vault::Place::key).as_deref());
        }
        if let Some(key) = date {
            l.set_date(key.as_deref());
        }
        if changed {
            l.record_filter();
        }
        Ok(serde_json::json!({
            "gallery": gallery,
            "vfolder": l.vfolder(),
            "folder": l.folder().map(|k| place_json(&helios_vault::Place::parse(&k))),
            "date": l.date(),
        }))
    })
}

/// What [`BROWSE_COMMAND`]'s arguments ask: for `vfolder` and `date`,
/// none when not given, `Some(None)` for null (the scope goes).
///
/// # Errors
/// One is neither a string nor null.
pub fn browse_args(args: &serde_json::Value) -> Result<BrowseArgs, String> {
    let one = |key: &str| -> Result<Option<Option<String>>, String> {
        match args.get(key) {
            None => Ok(None),
            Some(serde_json::Value::Null) => Ok(Some(None)),
            Some(serde_json::Value::String(v)) => {
                let v = v.trim_matches('/');
                Ok(Some((!v.is_empty()).then(|| v.to_string())))
            }
            Some(other) => Err(format!("`{key}`: {other} is neither a string nor null")),
        }
    };
    Ok((one("vfolder")?, one("date")?))
}

/// A scope command's arguments, its folder (`field`) given in a readable form
/// (`cloudy:…/Japon/DCIM`, `Japon/DCIM`, as the search's `folder:` key
/// takes it) made the stored key of the folder it names
/// ([`super::folder_terms`]).
///
/// # Errors
/// The form names no folder known.
pub fn readable_folder(
    library: &super::Library,
    args: &serde_json::Value,
    field: &str,
) -> Result<serde_json::Value, String> {
    let mut args = args.clone();
    if let Some(serde_json::Value::String(value)) = args.get(field)
        && !helios_vault::Place::parse(value).is_folder()
        && !value.starts_with(helios_core::place::REMOTE)
    {
        let key = library
            .folder_places()
            .key_of(value)
            .ok_or_else(|| format!("`{field}`: {value:?} names no folder known"))?;
        args[field] = serde_json::Value::String(key);
    }
    Ok(args)
}

/// What [`BROWSE_COMMAND`]'s `folder` asks: none when not given,
/// `Some(None)` for null (the scope goes).
///
/// # Errors
/// It names no folder ([`folder_of`]).
pub fn browse_folder(
    args: &serde_json::Value,
) -> Result<Option<Option<helios_vault::Place>>, String> {
    args.get("folder")
        .map(|f| folder_of(f).map_err(|e| format!("`folder`: {e}")))
        .transpose()
}

/// The folder a scope's argument names, parsed once
/// ([`helios_vault::Place`]): null for none; a text, this computer's
/// absolute folder or another node's folder key
/// (`helios-node:<vault id>/<volume>/<path>`, as saved scopes hold it);
/// or an object `{node, volume, path}` (`node` null or absent: this
/// computer). A node's key never meets the check of this computer's
/// paths.
///
/// # Errors
/// Neither, or a folder that is no absolute path on this computer.
pub fn folder_of(value: &serde_json::Value) -> Result<Option<helios_vault::Place>, String> {
    use serde_json::Value;
    let text = |v: &Value| v.as_str().map(str::to_string);
    let place = match value {
        Value::Null => return Ok(None),
        Value::String(key) => helios_vault::Place::parse(key),
        Value::Object(o) => {
            let path = o.get("path").and_then(text).unwrap_or_default();
            match o.get("node").and_then(text) {
                Some(node) => {
                    helios_vault::Place::remote(node, o.get("volume").and_then(Value::as_str), path)
                }
                None => helios_vault::Place::local(path),
            }
        }
        other => return Err(format!("{other} is not a folder")),
    };
    if place.is_folder() {
        Ok(Some(place))
    } else if place.is_remote() {
        Err(format!(
            "{} names a node, not a folder on it",
            place_json(&place)
        ))
    } else {
        Err(format!("{:?} is not an absolute folder", place.path))
    }
}

/// A folder as [`BROWSE_COMMAND`] answers it: `{node, volume, path}`.
pub fn place_json(place: &helios_vault::Place) -> serde_json::Value {
    serde_json::json!({ "node": place.node, "volume": place.volume, "path": place.path })
}

/// [`browse_args`]'s answer: the `vfolder` and `date` asked, each none
/// when not given and `Some(None)` to drop it.
pub type BrowseArgs = (Option<Option<String>>, Option<Option<String>>);

/// The mode [`EXPLORER_COMMAND`]'s `mode` names, none when it is not
/// given.
///
/// # Errors
/// `mode` names no mode.
pub fn mode_of(args: &serde_json::Value) -> Result<Option<Explorer>, String> {
    let Some(mode) = args.get("mode").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    serde_json::from_value(mode.clone()).map(Some).map_err(|_| {
        format!(
            "`mode`: {mode} is not one of {}",
            Explorer::names().join(", ")
        )
    })
}

/// A virtual folder dragged in the explorer (its path): another folder
/// takes it below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedVFolder(pub String);

/// Why the folder at `dragged` cannot go into the one at `into`: itself,
/// or a folder below it.
pub fn move_refusal(dragged: &str, into: &str) -> Option<Message> {
    (into == dragged || into.starts_with(&format!("{dragged}/"))).then(|| {
        Message::new(
            "gui-library-vfolder-drop-into-itself",
            "Not here: a folder cannot go into itself or a folder it holds",
        )
    })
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
    /// Its own photos by id (not those below it), for their presence
    /// ([`super::Library::vfolder_absences`]).
    pub photos: Vec<String>,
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
                photos: f["photos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str().map(String::from))
                    .collect(),
            })
        })
        .collect()
}

/// Why a virtual folder is greyed: every photo in it and in the folders
/// below it is on a support not at hand (a disk unplugged, a node not
/// reached). Told by a symbol of the icon registry and a plain reason in
/// its tip, never by text on the row.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderAbsence {
    /// Why, as the photo-access layer says it: its symbol is a struck
    /// cloud for a node, the plugs for a disk.
    pub absence: helios_node_core::photo_access::Reason,
    /// The reason: the support, when all the photos share one.
    pub reason: Message,
}

/// What a folder's photos say of their presence, the folders below it
/// included: whether one is at hand (or missing: not offline), the first
/// offline one, and whether the offline ones are on several supports.
#[derive(Clone, Default)]
struct Tally<'a> {
    other: bool,
    first: Option<&'a super::Entry>,
    mixed: bool,
}

impl<'a> Tally<'a> {
    /// The support an offline photo is on: its node, else its disk.
    fn support(e: &super::Entry) -> (Option<&str>, Option<&str>) {
        (
            e.offline_node.as_ref().map(|n| n.name.as_str()),
            e.offline_on.as_deref(),
        )
    }

    fn offline(&mut self, e: &'a super::Entry) {
        match self.first {
            None => self.first = Some(e),
            Some(f) => self.mixed |= Self::support(f) != Self::support(e),
        }
    }

    fn merge(&mut self, child: &Tally<'a>) {
        self.other |= child.other;
        self.mixed |= child.mixed;
        if let Some(e) = child.first {
            self.offline(e);
        }
    }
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
        if mode == Explorer::Trash && self.view.explorer != mode {
            self.ask_trash_list();
        }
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

    /// Whether the drawing asked the virtual folders and the host has
    /// not taken the ask yet.
    pub(super) fn vfolders_wanted(&self) -> bool {
        matches!(self.vfolders, VFolderCounts::Wanted)
    }

    /// The virtual folders, as the vault counted them.
    pub fn set_vfolders(&mut self, folders: Vec<VFolderRow>) {
        self.shown_changed();
        self.vfolders_stale = None;
        self.vfolders = VFolderCounts::Read(folders);
    }

    /// The virtual folders are to be read again (one changed, a step of
    /// the history was undone or redone): the tree read last stays shown
    /// until the new one comes.
    pub fn forget_vfolders(&mut self) {
        if let VFolderCounts::Read(rows) = std::mem::take(&mut self.vfolders) {
            self.vfolders_stale = Some(rows);
        }
    }

    /// The virtual folders, as last read.
    pub fn vfolder_rows(&self) -> Option<&[VFolderRow]> {
        match &self.vfolders {
            VFolderCounts::Read(rows) => Some(rows),
            _ => self.vfolders_stale.as_deref(),
        }
    }

    /// The virtual folders greyed, by id: those whose photos, the
    /// folders below them included, are all offline (an empty folder is
    /// not), from the presence the grid's symbols show.
    pub fn vfolder_absences(&self) -> std::collections::HashMap<u64, FolderAbsence> {
        use std::collections::HashMap;
        let Some(rows) = self.vfolder_rows() else {
            return HashMap::new();
        };
        let mut tally: HashMap<u64, Tally<'_>> = HashMap::with_capacity(rows.len());
        for r in rows {
            let t = tally.entry(r.id).or_default();
            for e in r.photos.iter().filter_map(|p| self.entry(p)) {
                if e.presence == helios_vault::Presence::Offline {
                    t.offline(e);
                } else {
                    t.other = true;
                }
            }
        }
        // Each folder comes before those it holds: backwards, a folder's
        // tally is whole when it is added to its parent's.
        for r in rows.iter().rev() {
            if let Some(parent) = r.parent
                && let Some(child) = tally.get(&r.id).cloned()
                && let Some(p) = tally.get_mut(&parent)
            {
                p.merge(&child);
            }
        }
        tally
            .into_iter()
            .filter(|(_, t)| !t.other)
            .filter_map(|(id, t)| {
                let e = t.first?;
                let absence = super::absence_of(e, self.offline_volume(&e.id).as_ref());
                let reason = if t.mixed {
                    Message::new(
                        "gui-library-vfolder-offline-mixed",
                        "Its photos are on disks or nodes not at hand",
                    )
                } else {
                    crate::no_picture::words(&absence)
                };
                Some((id, FolderAbsence { absence, reason }))
            })
            .collect()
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
    fn the_explorer_command_switches_the_mode_says_it_and_refuses_an_unknown_one() {
        let mut library = crate::library::Library::default();
        let said = explorer_command(&mut library, &serde_json::json!({})).unwrap();
        assert_eq!(said["mode"], "folders");
        assert_eq!(said["modes"].as_array().unwrap().len(), Explorer::ALL.len());
        let set = explorer_command(&mut library, &serde_json::json!({ "mode": "dates" })).unwrap();
        assert_eq!(set["mode"], "dates");
        assert_eq!(library.explorer(), Explorer::Dates);
        let refused = explorer_command(&mut library, &serde_json::json!({ "mode": "nope" }));
        assert!(refused.unwrap_err().contains("physical"));
        assert_eq!(library.explorer(), Explorer::Dates, "unchanged");
    }

    #[test]
    fn a_folder_cannot_move_into_itself_or_below_it_but_beside_it_yes() {
        assert!(move_refusal("Japan", "Japan").is_some());
        assert!(move_refusal("Japan", "Japan/Kyoto").is_some());
        assert!(move_refusal("Japan", "Japanese").is_none());
        assert!(move_refusal("Japan/Kyoto", "Best").is_none());
        assert!(move_refusal("Japan/Kyoto", "Japan").is_none());
    }

    #[test]
    fn the_mode_is_folders_by_default_and_keeps_its_name() {
        assert_eq!(Explorer::default(), Explorer::Folders);
        assert_eq!(
            serde_json::to_value(Explorer::Dates).unwrap(),
            serde_json::json!("dates")
        );
    }

    #[test]
    fn browse_takes_a_path_or_null_and_refuses_another_kind() {
        let args = serde_json::json!({ "vfolder": "/Japan/2019/", "date": null });
        assert_eq!(
            browse_args(&args).unwrap(),
            (Some(Some("Japan/2019".to_string())), Some(None)),
            "the explorer's absolute path is the key's"
        );
        assert_eq!(
            browse_args(&serde_json::json!({ "vfolder": "/" })).unwrap(),
            (Some(None), None),
            "the root: every photo"
        );
        assert_eq!(browse_args(&serde_json::json!({})).unwrap(), (None, None));
        assert!(browse_args(&serde_json::json!({ "date": 2024 })).is_err());
    }
}
