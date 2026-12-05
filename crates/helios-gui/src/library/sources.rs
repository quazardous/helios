//! The Library's sources (`docs/design/library.md`, L5, L6, L12): one
//! mode at a time ([`super::explorer`]): the virtual Folders, the
//! Physical folders, Albums, Keywords, Dates or Imports, drawn by egui-pop's
//! places panel (`files::places::PlacesPanel`). Helios says what each
//! section holds and acts on what the user did; the panel draws the rows,
//! the trees (volume, folder, subfolders; `Animals`, `Dog`), the folds and
//! the keyboard (Up and Down through the rows shown, Right and Left to open
//! and fold a branch).
//!
//! - **One selection per scope**: a folder, a collection, a keyword and an
//!   import can be chosen together, each highlighted in its section.
//! - **Rows** get their context menu, drop target (photos dropped on an
//!   album, a quick collection or a keyword) and drag source (a keyword)
//!   through the panel's row hook, from egui-pop's drag session.
//! - **Offline volumes** and their folders are dimmed, still choosable, their
//!   menu items disabled.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use egui::Ui;
use egui_pop::api::bus::drag::{self, Seen};
use egui_pop::api::files::places::{PlaceItem, PlaceSection, PlacesPanel};
use egui_pop::core::tooltip::TooltipExt as _;
use egui_pop::core::ui::UiPop as _;
use helios_core::Message;
use helios_ui::Action;
use helios_vault::collections::{Album, QUICK, QuickCollection};
use helios_vault::keywords;

use super::explorer::{DateNode, DraggedVFolder, Explorer, VFolderRow, move_refusal};
use super::keywords::{DraggedKeyword, KEYWORD_COMMAND, KEYWORD_MERGE_COMMAND, keyword_menu};
use super::path_tree;
use super::{
    AlbumTree, COLLECTION_COMMAND, COLLECTION_CREATE_COMMAND, DropOn, FOLDER_COMMAND, FolderCounts,
    FolderNode, IMPORT_SESSION_COMMAND, ImportSession, Library, NodeTree, QUICK_CREATE_COMMAND,
    VolumeNode, album_menu, day_text, drop_refusal, drop_target, folder_menu, quick_label,
    quick_menu,
};

/// The sections' ids.
const FOLDERS: &str = "folders";
const ALBUMS: &str = "albums";
const KEYWORDS: &str = "keywords";
const IMPORTS: &str = "imports";
const VFOLDERS: &str = "vfolders";
const DATES: &str = "dates";
const TRASH: &str = "trash";

/// The sources' drop-down list's width, as the Filters column's.
const SOURCES_MENU_WIDTH: f32 = 280.0;

/// The sources' drop-down list's height: it scrolls past it. Its
/// content is given this height too, whatever the mode shows: egui sizes
/// a popup once, when it opens, so a list opened on a short mode ("No
/// folder yet") and switched to a longer one would keep the short height,
/// its lower rows drawn past the popup, where a click closes it.
const SOURCES_MENU_HEIGHT: f32 = 480.0;

/// What a row stands for: what its hook and a click act on.
enum Row {
    /// A volume of the folders tree: its menu acts at its mount point, when
    /// it is a known one.
    Volume {
        mount: Option<String>,
        online: bool,
        known: bool,
    },
    Folder {
        path: String,
        online: bool,
        /// On another node: no menu acts on this computer's disk there.
        remote: bool,
    },
    /// A node of the folders tree: no scope of its own, its volumes and
    /// folders are.
    Node,
    Quick {
        quick: QuickCollection,
        target: bool,
        filled: bool,
    },
    Album {
        album: Album,
        movable: bool,
    },
    Keyword(String),
    Import(String),
    /// A virtual folder, by its path.
    VFolder(String),
    /// The virtual tree's root, `/`: every photo.
    VRoot,
    /// A year, a month or a day, by its `captured:` value.
    Date(String),
    /// A photo in the Library trash, by its id: a click chooses it for
    /// Restore.
    Trashed(String),
}

impl Row {
    /// The scope a click on it sets: its command, and the value its
    /// argument takes (null when it is the scope already).
    fn scope(&self) -> Option<(&'static str, &'static str, String)> {
        match self {
            Row::Folder { path, .. } => Some((FOLDER_COMMAND, "path", path.clone())),
            Row::Quick { quick, .. } => Some((COLLECTION_COMMAND, "id", quick.id.clone())),
            Row::Album { album, .. } => Some((COLLECTION_COMMAND, "id", album.id.clone())),
            Row::Keyword(path) => Some((KEYWORD_COMMAND, "path", path.clone())),
            Row::Import(id) => Some((IMPORT_SESSION_COMMAND, "id", id.clone())),
            Row::Volume { .. }
            | Row::Node
            | Row::VFolder(_)
            | Row::VRoot
            | Row::Date(_)
            | Row::Trashed(_) => None,
        }
    }
}

/// The sections, and what each item's id stands for.
#[derive(Default)]
struct Sources {
    sections: Vec<PlaceSection>,
    rows: HashMap<String, Row>,
}

/// A count as an item's badge.
fn count(n: impl ToString) -> String {
    n.to_string()
}

/// A node's count as Explore shows it: its photos, or, while filters
/// narrow the grid, those of them passing the filters out of all
/// (`2 of 3`), in egui-pop's muted badge tone.
fn counted(ctx: &egui::Context, item: PlaceItem, total: u64, passing: Option<u64>) -> PlaceItem {
    match passing {
        None => item.badge(count(total)),
        Some(n) => item
            .badge(crate::i18n::text(
                ctx,
                Message::new("gui-library-count-of", "{ $shown } of { $total }")
                    .with("shown", n.to_string())
                    .with("total", total.to_string()),
            ))
            .badge_tone(egui_pop::core::kit::Tone::Muted),
    }
}

/// Each virtual folder's photos passing the filters, those of the
/// folders below it included, each once: by folder id.
fn vfolders_passing(rows: &[VFolderRow], passing: &HashSet<String>) -> HashMap<u64, u64> {
    let mut below: HashMap<u64, Vec<u64>> = HashMap::new();
    for r in rows {
        if let Some(p) = r.parent {
            below.entry(p).or_default().push(r.id);
        }
    }
    let by_id: HashMap<u64, &VFolderRow> = rows.iter().map(|r| (r.id, r)).collect();
    let mut out = HashMap::new();
    for r in rows {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut stack = vec![r.id];
        while let Some(id) = stack.pop() {
            if let Some(row) = by_id.get(&id) {
                seen.extend(
                    row.photos
                        .iter()
                        .filter(|p| passing.contains(*p))
                        .map(String::as_str),
                );
            }
            stack.extend(below.get(&id).into_iter().flatten());
        }
        out.insert(r.id, seen.len() as u64);
    }
    out
}

impl Library {
    /// The sources: the mode switch, then the mode's tree, one panel.
    pub(super) fn sources_panel(&mut self, ui: &mut Ui) {
        if !self.explorable() {
            self.clear_drop_hover(ui.ctx().cumulative_pass_nr());
            return;
        }
        self.explorer_switch(ui);
        self.sources_tree(ui);
    }

    /// The mode's tree, under the mode switch (the sources' column, or
    /// the Explore panel's scroll).
    pub(super) fn sources_tree(&mut self, ui: &mut Ui) {
        self.clear_drop_hover(ui.ctx().cumulative_pass_nr());
        if !self.explorable() {
            return;
        }
        let ctx = ui.ctx().clone();
        let word = |m: Message| crate::i18n::text(&ctx, m);
        let mode = self.explorer();
        let mut sources = Sources::default();
        match mode {
            Explorer::Folders => self.vfolder_section(&ctx, &mut sources),
            Explorer::Physical => self.folder_section(&ctx, &mut sources),
            Explorer::Albums => self.album_section(&ctx, &mut sources),
            Explorer::Keywords => self.keyword_section(&ctx, &mut sources),
            Explorer::Dates => self.date_section(&ctx, &mut sources),
            Explorer::Imports => self.import_section(&ctx, &mut sources),
            Explorer::Trash => self.trash_section(&ctx, &mut sources),
        }
        if crate::library_vfolders::changed_since(&mut self.vfolders_seen) {
            self.forget_vfolders();
        }
        if mode == Explorer::Folders && self.want_vfolders() {
            ui.ctx().request_repaint();
        }

        // One selection per scope, each highlighted in its section.
        let mut chosen_ids = Vec::new();
        if let Some(f) = self.folder() {
            chosen_ids.push(format!("folder:{f}"));
        }
        if let Some(c) = self.collection() {
            chosen_ids.push(format!("quick:{c}"));
            chosen_ids.push(format!("album:{c}"));
        }
        if let Some(k) = self.keyword() {
            chosen_ids.push(format!("keyword:{k}"));
        }
        if let Some(i) = self.import_session() {
            chosen_ids.push(format!("import:{i}"));
        }
        if let Some(v) = self.vfolder() {
            chosen_ids.push(format!("vfolder:{v}"));
        }
        if let Some(d) = self.date() {
            chosen_ids.push(format!("date:{d}"));
        }
        chosen_ids.extend(self.trash.chosen.iter().map(|id| format!("trash:{id}")));
        let selected: Vec<&str> = chosen_ids.iter().map(String::as_str).collect();

        let selection = self.targets().is_ok();
        let wanted = Cell::new(false);
        let creates: RefCell<Vec<(&'static str, serde_json::Value)>> = RefCell::default();
        let runs: RefCell<Vec<(&'static str, serde_json::Value)>> = RefCell::default();
        let counted = matches!(self.folders, FolderCounts::Read(_));
        let no_album = self.albums.as_ref().is_some_and(Vec::is_empty);
        let trash_chosen = !self.trash.chosen.is_empty();
        let trash_filled = self.trash.rows.as_ref().is_some_and(|r| !r.is_empty());
        let trash_summary = self.trash_summary(&ctx);
        let rows = &sources.rows;
        let hover = &self.drop_hover;
        let name = format!("helios.library.sources.{}", self.view_id);
        let out = PlacesPanel::new(name, &sources.sections)
            .selected_set(&selected)
            .on_row(|_ui, _section, item, r| {
                let Some(row) = rows.get(&item.id) else {
                    return;
                };
                row_hook(row, r, selection, hover, &runs);
            })
            .under_section(|ui, section| match section.id.as_str() {
                // Counted once by the host, when the section is open: one
                // frame more for the host's turn (no spinner: it would
                // repaint on and on).
                FOLDERS if !counted => wanted.set(true),
                ALBUMS => {
                    if no_album {
                        ui.muted(word(Message::new(
                            "gui-library-albums-none",
                            "No album yet",
                        )));
                    }
                    album_buttons(ui, &word, &mut creates.borrow_mut());
                }
                TRASH => {
                    if let Some(line) = &trash_summary {
                        ui.muted(line.clone());
                    }
                    trash_buttons(
                        ui,
                        &word,
                        trash_chosen,
                        trash_filled,
                        &mut creates.borrow_mut(),
                    );
                }
                _ => {}
            })
            .show(ui);

        if wanted.get() && matches!(self.folders, FolderCounts::Unread) {
            self.folders = FolderCounts::Wanted;
            ui.ctx().request_repaint();
        }
        let mut runs = runs.into_inner();
        runs.extend(creates.into_inner());
        // A virtual folder, the root or a date: its term in the filter (a
        // view's filter is kept with its state), through the bus
        // (`library.browse`, as an agent scopes it); again, the term goes.
        let browse = out.chosen.as_ref().and_then(|(_, item)| {
            let same = selected.contains(&item.id.as_str());
            let (key, value) = match sources.rows.get(&item.id)? {
                Row::VFolder(path) => ("vfolder", (!same).then(|| path.clone())),
                Row::VRoot => ("vfolder", None),
                Row::Date(key) => ("date", (!same).then(|| key.clone())),
                _ => return None,
            };
            Some(serde_json::json!({ "gallery": self.view_id, key: value }))
        });
        let trashed = out
            .chosen
            .as_ref()
            .and_then(|(_, item)| match sources.rows.get(&item.id) {
                Some(Row::Trashed(id)) => Some(id.clone()),
                _ => None,
            });
        if let Some(id) = trashed {
            self.toggle_trashed(&id);
        } else if let Some(args) = browse {
            runs.push((super::BROWSE_COMMAND, args));
        } else if let Some((_, item)) = out.chosen
            && let Some((command, key, value)) = sources.rows.get(&item.id).and_then(Row::scope)
        {
            // A click on the scope in force drops it. Through the shell: the
            // scope is kept with the workspace.
            let same = selected.contains(&item.id.as_str());
            runs.push((
                command,
                serde_json::json!({ key: (!same).then_some(value) }),
            ));
        }
        for (command, args) in runs {
            crate::dialogs::request(
                ui.ctx(),
                crate::dialogs::Request::Run(
                    command.into(),
                    args,
                    helios_shell::commands::Origin::User,
                ),
            );
        }
    }

    /// The sources behind a "Sources" drop-down, for the Filters drawn
    /// as a bar: the same panel as in a column, in a list that stays open
    /// while folders and keywords are opened and chosen, until a click
    /// outside it. Nothing while the library is empty.
    pub(super) fn sources_menu(&mut self, ui: &mut Ui) {
        if !self.explorable() {
            return;
        }
        let ctx = ui.ctx().clone();
        let word = |m: Message| crate::i18n::text(&ctx, m);
        let name = word(Message::new("gui-library-sources", "Sources"));
        let tip = word(Message::new(
            "gui-library-sources-tip",
            "Folders, albums, keywords and imports: choose the photos shown",
        ));
        let combo = egui_pop::core::widgets::combo_box(format!(
            "helios.library.sources-menu.{}",
            self.view_id
        ))
        .selected_text(name.clone())
        .height(SOURCES_MENU_HEIGHT)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let menu = ui
            .combo_box(combo, |ui| {
                ui.set_min_width(SOURCES_MENU_WIDTH);
                // One height for every mode (see SOURCES_MENU_HEIGHT).
                ui.set_min_height(SOURCES_MENU_HEIGHT);
                self.sources_panel(ui);
            })
            .response
            .tip(&tip);
        // Named for screen readers (and tests): "Sources".
        menu.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), &name)
        });
    }

    /// The mode switch: one of egui-pop's selectable buttons per mode,
    /// wrapped onto as many lines as the panel's width needs, the mode
    /// shown selected. (egui-pop's segmented control is the target, once
    /// its `Wrap` overflow wraps inside a side panel: today its row runs
    /// past the panel's width, the last modes out of reach.)
    pub(super) fn explorer_switch(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut mode = self.explorer();
        ui.horizontal_wrapped(|ui| {
            for m in Explorer::ALL {
                let label = crate::i18n::text(&ctx, m.label());
                egui_pop::core::widgets::selectable_value(ui, &mut mode, m, label);
            }
        });
        if mode != self.explorer() {
            self.set_explorer(mode);
        }
        ui.divider();
    }

    /// The Folders mode: the virtual tree from the Library's root, each
    /// folder with its photos and those below it, read by the host once
    /// it shows; a click browses a folder (its `vfolder:` term).
    fn vfolder_section(&self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let mut section = PlaceSection::new(VFOLDERS, String::new()).keep();
        if let Some(rows) = self.vfolder_rows() {
            let greyed: HashMap<u64, (&'static str, String)> = self
                .vfolder_absences()
                .into_iter()
                .map(|(id, a)| (id, (a.absence.icon(), word(a.reason))))
                .collect();
            let home = std::env::home_dir().and_then(|h| home_vfolder(rows, &h));
            let passing = self.filter_passing();
            let after = Counts {
                ctx,
                folders: passing.map(|p| vfolders_passing(rows, p)),
                all: passing
                    .map(|p| self.entries.iter().filter(|e| p.contains(&e.id)).count() as u64),
            };
            section = section
                .empty(word(Message::new(
                    "gui-library-vfolders-none",
                    "No folder yet",
                )))
                .items(vfolder_root(
                    &after,
                    rows,
                    home,
                    self.entries.len(),
                    &greyed,
                    &mut out.rows,
                ));
        }
        out.sections.push(section);
    }

    /// The Dates mode: years, months and days of capture with their
    /// photos; a click scopes the grid (its `captured:` term).
    fn date_section(&self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let section = PlaceSection::new(DATES, String::new())
            .keep()
            .empty(word(Message::new(
                "gui-library-dates-none",
                "No capture date read yet",
            )))
            .items(date_items(
                ctx,
                &self.date_nodes(),
                self.dates_passing().as_ref(),
                &mut out.rows,
            ));
        out.sections.push(section);
    }

    /// The Folders section: the volumes, each with its folders, counted by
    /// the vault once the section opens; a click scopes the grid to a
    /// folder (its `folder:` term).
    fn folder_section(&self, ctx: &egui::Context, out: &mut Sources) {
        // Untitled: the mode switch names it.
        let mut section = PlaceSection::new(FOLDERS, String::new()).keep();
        let nodes = self.node_tree().unwrap_or_default();
        // This computer alone: its volumes at the top, as before any
        // other node joined; with others, one row per node above them.
        if let [only] = &nodes[..]
            && only.node.is_none()
        {
            for volume in &only.volumes {
                section = section.item(volume_item(ctx, None, volume, &mut out.rows));
            }
        } else {
            for node in &nodes {
                section = section.item(node_item(ctx, node, &mut out.rows));
            }
        }
        out.sections.push(section);
    }

    /// The Albums section: the quick collections pinned first (⚡, the
    /// target marked "+" as in Lightroom), then the albums by name, a set
    /// holding its members; "New album…" and the others below.
    fn album_section(&self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let mut section = PlaceSection::new(ALBUMS, String::new()).keep();
        // The quick collections, the first always there.
        let first = [QuickCollection {
            id: QUICK.to_string(),
            name: None,
            images: Vec::new(),
        }];
        let quicks = if self.quicks.is_empty() {
            &first[..]
        } else {
            &self.quicks[..]
        };
        for quick in quicks {
            let n = self.quick_count_of(&quick.id);
            let target = quick.id == self.quick_target;
            let tip = if target {
                Message::new(
                    "gui-library-quick-tip",
                    "B adds the selected photos or takes them out",
                )
            } else {
                Message::new(
                    "gui-library-quick-tip-other",
                    "Drop photos here; its menu makes it the target of B",
                )
            };
            let badge = if target { format!("+ {n}") } else { count(n) };
            let id = format!("quick:{}", quick.id);
            section = section.item(
                PlaceItem::new(id.clone(), format!("⚡ {}", quick_label(ctx, quick)))
                    .badge(badge)
                    .detail(word(tip)),
            );
            out.rows.insert(
                id,
                Row::Quick {
                    quick: quick.clone(),
                    target,
                    filled: n > 0,
                },
            );
        }
        if let Some(albums) = self.albums.as_deref() {
            let tree = AlbumTree::of(albums);
            for item in self.album_items(ctx, &tree, albums, &mut out.rows) {
                section = section.item(item);
            }
        }
        out.sections.push(section);
    }

    /// The items of the collections, on the shared tree model
    /// ([`album_tree`]): a set holding its members, open at first, a set
    /// holding one member compacted with it into one row
    /// (`Travel / Japan`), as Visual Studio Code's explorer.
    fn album_items(
        &self,
        ctx: &egui::Context,
        tree: &AlbumTree<'_>,
        albums: &[Album],
        rows: &mut HashMap<String, Row>,
    ) -> Vec<PlaceItem> {
        let shapes = album_tree(albums, |a| self.album_count(a) as u64);
        let by_id: HashMap<&str, &Album> = albums.iter().map(|a| (a.id.as_str(), a)).collect();
        self.album_nodes(ctx, tree, &shapes.children, &by_id, rows)
    }

    /// The items of [`Library::album_items`]'s rows.
    fn album_nodes(
        &self,
        ctx: &egui::Context,
        tree: &AlbumTree<'_>,
        nodes: &[path_tree::PathNode<String>],
        by_id: &HashMap<&str, &Album>,
        rows: &mut HashMap<String, Row>,
    ) -> Vec<PlaceItem> {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let mut items = Vec::new();
        for n in nodes {
            let Some(album) = n.item().and_then(|id| by_id.get(id.as_str())) else {
                continue;
            };
            let id = format!("album:{}", album.id);
            let label = n.label_by(|l| {
                l.item
                    .as_deref()
                    .and_then(|id| by_id.get(id))
                    .map_or_else(|| l.name.clone(), |a| album_name(a))
            });
            let mut item = PlaceItem::new(id.clone(), label).badge(count(self.album_count(album)));
            if album.is_smart() {
                item = item.detail(word(Message::new(
                    "gui-library-album-smart-tip",
                    "Smart album: its rules choose its photos",
                )));
            }
            if album.is_set() {
                item = item
                    .detail(word(Message::new(
                        "gui-library-set-tip",
                        "Album set: its albums' photos together",
                    )))
                    .children(self.album_nodes(ctx, tree, &n.children, by_id, rows))
                    .open_at_first(true);
            }
            rows.insert(
                id,
                Row::Album {
                    album: (*album).clone(),
                    movable: tree.has_sets_for(album),
                },
            );
            items.push(item);
        }
        items
    }

    /// The Keywords section: the keyword tree with each branch's count.
    fn keyword_section(&mut self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let counts = self.keyword_counts().clone();
        // A branch's tip: its path, and its synonyms when it has some.
        let synonyms = self.keyword_synonyms().cloned().unwrap_or_default();
        let detail = |path: &str| match synonyms.get(path) {
            Some(list) => word(
                Message::new(
                    "gui-library-keyword-tip-synonyms",
                    "{ $path } (also { $synonyms })",
                )
                .with("path", path)
                .with("synonyms", list.join(", ")),
            ),
            None => path.to_string(),
        };
        let section = PlaceSection::new(KEYWORDS, String::new())
            .empty(word(Message::new(
                "gui-library-keywords-none",
                "No keyword yet: write levels with | (Animals|Dog)",
            )))
            .items(keyword_items(&counts, &detail, &mut out.rows));
        out.sections.push(section);
    }

    /// The Imports section: every import session of the import history,
    /// newest first (when, source, how many photos).
    /// The Trash mode: the photos in the Library trash, the oldest
    /// first, each with its size and when it was trashed; a click chooses
    /// it for Restore (`super::trash_view`).
    fn trash_section(&self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let mut section = PlaceSection::new(TRASH, String::new()).keep();
        if let Some(rows) = &self.trash.rows {
            section = section.empty(word(Message::new(
                "gui-library-trash-none",
                "The Trash is empty",
            )));
            for t in rows {
                let id = format!("trash:{}", t.image);
                let when = super::seen_text(t.at.saturating_mul(1000));
                let size = super::size_text(ctx, t.size);
                let tip = word(
                    Message::new(
                        "gui-library-trash-item-tip",
                        "Trashed { $time }, { $size }: every copy is kept until the Trash is emptied or runs out of room",
                    )
                    .with("time", when.clone())
                    .with("size", size.clone()),
                );
                section = section.item(
                    PlaceItem::new(id.clone(), t.name.clone())
                        .icon("phosphor:trash")
                        .badge(size)
                        .line(when)
                        .detail(tip),
                );
                out.rows.insert(id, Row::Trashed(t.image.clone()));
            }
        }
        out.sections.push(section);
    }

    /// The Trash view's total against the quota: "3 photos, 1.2 GiB of
    /// 18.6 GiB"; none until the trash is read.
    fn trash_summary(&self, ctx: &egui::Context) -> Option<String> {
        let rows = self.trash.rows.as_ref()?;
        let quota = super::trash_view::quota_bytes(super::trash_view::quota_gb());
        Some(crate::i18n::text(
            ctx,
            Message::new(
                "gui-library-trash-summary",
                "{ $count } photos, { $size } of { $quota }",
            )
            .with("count", rows.len())
            .with("size", super::size_text(ctx, self.trash.total()))
            .with("quota", super::size_text(ctx, quota)),
        ))
    }

    fn import_section(&self, ctx: &egui::Context, out: &mut Sources) {
        let word = |m: Message| crate::i18n::text(ctx, m);
        let section = PlaceSection::new(IMPORTS, String::new())
            .empty(word(Message::new(
                "gui-library-imports-none",
                "No import yet",
            )))
            .items(import_items(&self.imports, &mut out.rows));
        out.sections.push(section);
    }
}

/// A node's item, open at first: this computer (its glyph and name), or
/// another node by its name with the node glyph, a struck cloud on it
/// while it is not reached (its tip says since when), its volumes and
/// folders below, dimmed then. Never its id.
fn node_item(ctx: &egui::Context, node: &NodeTree, rows: &mut HashMap<String, Row>) -> PlaceItem {
    let word = |m: Message| crate::i18n::text(ctx, m);
    let (name, icon, tip) = if node.node.is_none() {
        (
            word(Message::new("gui-library-node-this", "This computer")),
            "phosphor:desktop",
            word(Message::new(
                "gui-library-node-this-tip",
                "The photos on this computer's disks",
            )),
        )
    } else {
        let name = if node.name.is_empty() {
            word(Message::new("gui-library-node-unnamed", "Unnamed node"))
        } else {
            node.name.clone()
        };
        let tip = if node.online {
            Message::new("gui-library-node-online", "{ $node }: reached").with("node", name.clone())
        } else {
            crate::no_picture::words(&offline(&name, node.last_seen))
        };
        (name, crate::host::NODE_JOB_ICON, word(tip))
    };
    let id = format!("node:{}", node.node.as_deref().unwrap_or_default());
    rows.insert(id.clone(), Row::Node);
    let mut item = PlaceItem::new(id, name)
        .icon(icon)
        .detail(tip)
        .open_at_first(true)
        .dimmed(!node.online);
    // Its state on its glyph: what it is stays drawn, how it is on top.
    if node.node.is_some() && !node.online {
        item = item.badge_icon(
            offline("", None).icon(),
            word(Message::new("gui-library-node-offline-badge", "Offline")),
        );
    }
    for volume in &node.volumes {
        // Another node's folders on no volume there: right under it.
        if node.node.is_some() && volume.id.is_none() {
            item = item.children(
                volume
                    .folders
                    .iter()
                    .map(|top| folder_item(top, true, node.online, true, rows)),
            );
        } else {
            item = item.children([volume_item(ctx, node.node.as_deref(), volume, rows)]);
        }
    }
    item
}

/// A volume's item, open at first, its folders below: an
/// offline one dimmed, with the day it was last seen; on `node` (none:
/// this computer).
fn volume_item(
    ctx: &egui::Context,
    node: Option<&str>,
    volume: &VolumeNode,
    rows: &mut HashMap<String, Row>,
) -> PlaceItem {
    let word = |m: Message| crate::i18n::text(ctx, m);
    let name = match (&volume.id, volume.name.is_empty()) {
        (None, _) => word(Message::new(
            "gui-library-folders-elsewhere",
            "Other folders",
        )),
        (Some(_), true) => word(Message::new("gui-library-volume-unnamed", "Unnamed disk")),
        (Some(_), false) => volume.name.clone(),
    };
    let remote = node.is_some();
    let id = match node {
        None => format!("volume:{}", volume.id.as_deref().unwrap_or_default()),
        Some(node) => format!("volume:{node}/{}", volume.id.as_deref().unwrap_or_default()),
    };
    let mut item = PlaceItem::new(id.clone(), name)
        .badge(count(volume.count))
        .open_at_first(true)
        .dimmed(!volume.online)
        .children(
            volume
                .folders
                .iter()
                .map(|top| folder_item(top, true, volume.online, remote, rows)),
        );
    if let Some(icon) = volume.icon {
        item = item.icon(icon);
    }
    // Another node's offline volume: its node's row says why.
    if !volume.online && !remote {
        let day = volume
            .last_seen
            .and_then(|at| i64::try_from(at).ok())
            .and_then(day_text)
            .unwrap_or_else(|| "?".into());
        item = item.line(crate::i18n::text(
            ctx,
            Message::new(
                "gui-library-volume-offline-line",
                "Offline, last seen { $date }",
            )
            .with("date", day),
        ));
    }
    rows.insert(
        id,
        Row::Volume {
            mount: volume.mount.as_ref().map(|m| m.display().to_string()),
            online: volume.online,
            known: volume.id.is_some() && !remote,
        },
    );
    item
}

/// A folder's item and the folders below it (a top folder open at first);
/// dimmed on an offline volume or node; `remote`: on another node.
fn folder_item(
    node: &FolderNode,
    top: bool,
    online: bool,
    remote: bool,
    rows: &mut HashMap<String, Row>,
) -> PlaceItem {
    let id = format!("folder:{}", node.path);
    let item = PlaceItem::new(id.clone(), node.name.clone())
        // Its full path on hover, as Visual Studio Code's explorer.
        .detail(node.full.clone())
        .badge(count(node.count))
        .open_at_first(top)
        .dimmed(!online)
        .children(
            node.children
                .iter()
                .map(|child| folder_item(child, false, online, remote, rows)),
        );
    rows.insert(
        id,
        Row::Folder {
            path: node.path.clone(),
            online,
            remote,
        },
    );
    item
}

/// The virtual folders under the root as the shared tree model draws
/// them ([`path_tree`]): each with its recursive count and the folders
/// below it, a chain of folders each holding one folder and no photo of
/// its own compacted into one row (`home / david`), as Visual Studio
/// Code's explorer; one whose photos are all offline (`greyed`: its
/// symbol and reason) dimmed, the symbol before its name and the reason
/// in its tip.
fn vfolder_items(
    after: &Counts<'_>,
    rows: &[VFolderRow],
    greyed: &HashMap<u64, (&'static str, String)>,
    out: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    let by_id: HashMap<u64, &VFolderRow> = rows.iter().map(|r| (r.id, r)).collect();
    let tree = path_tree::build(
        rows.iter().map(|r| path_tree::PathEntry {
            segments: r
                .path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            form: 0,
            total: r.recursive,
            item: r.id,
        }),
        true,
    );
    vfolder_nodes(after, &tree.children, &by_id, greyed, out)
}

/// The items of [`vfolder_items`]'s rows.
fn vfolder_nodes(
    after: &Counts<'_>,
    nodes: &[path_tree::PathNode<u64>],
    by_id: &HashMap<u64, &VFolderRow>,
    greyed: &HashMap<u64, (&'static str, String)>,
    out: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    nodes
        .iter()
        .filter_map(|n| {
            // Every virtual folder is a row of its own: each level is named.
            let r = by_id.get(n.item()?)?;
            let id = format!("vfolder:{}", r.path);
            out.insert(id.clone(), Row::VFolder(r.path.clone()));
            let item = after
                .folder(PlaceItem::new(id, n.label()), r)
                .children(vfolder_nodes(after, &n.children, by_id, greyed, out));
            Some(match greyed.get(&r.id) {
                Some((icon, reason)) => item.icon(*icon).dimmed(true).detail(reason.clone()),
                None => item.detail(absolute(&r.path)),
            })
        })
        .collect()
}

/// A virtual path as the explorer shows it: from the root, `/`
/// (`Japan/2019` is `/Japan/2019`). The `vfolder:` key takes it without.
pub fn absolute(path: &str) -> String {
    format!("/{}", path.trim_start_matches('/'))
}

/// The virtual folder mirroring the user's home folder (`home/david` for
/// `/home/david`, as a library made from the disk's root seeds it), if
/// the tree has one.
pub fn home_vfolder<'a>(rows: &'a [VFolderRow], home: &std::path::Path) -> Option<&'a VFolderRow> {
    let home = home.to_str()?.trim_matches('/');
    (!home.is_empty())
        .then(|| rows.iter().find(|r| r.path == home))
        .flatten()
}

/// The Folders mode's rows: a Home shortcut first when the tree mirrors
/// the user's home folder, then the root, `/`, every photo, holding the
/// tree open.
fn vfolder_root(
    after: &Counts<'_>,
    rows: &[VFolderRow],
    home: Option<&VFolderRow>,
    photos: usize,
    greyed: &HashMap<u64, (&'static str, String)>,
    out: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    if rows.is_empty() {
        return Vec::new();
    }
    let ctx = after.ctx;
    let word = |m: Message| crate::i18n::text(ctx, m);
    let mut items = Vec::new();
    if let Some(home) = home {
        // Its own id, apart from the folder's row in the tree: both may
        // show, the folder's highlighted when it is the scope.
        let id = format!("vfolder-home:{}", home.path);
        out.insert(id.clone(), Row::VFolder(home.path.clone()));
        items.push(
            after
                .folder(
                    PlaceItem::new(id, word(Message::new("gui-library-vfolders-home", "Home"))),
                    home,
                )
                .icon("phosphor:house")
                .detail(absolute(&home.path)),
        );
    }
    out.insert(VROOT.to_string(), Row::VRoot);
    items.push(
        counted(ctx, PlaceItem::new(VROOT, "/"), photos as u64, after.all)
            .icon("phosphor:hard-drives")
            .detail(word(Message::new(
                "gui-library-vfolders-root-tip",
                "The Library's root: every photo",
            )))
            .open_at_first(true)
            .children(vfolder_items(after, rows, greyed, out)),
    );
    items
}

/// The virtual tree's root's row id.
const VROOT: &str = "vfolder-root";

/// The dates' tree on the shared model ([`path_tree`]): a year holds
/// its months, a month its days, the newest year first, each year's
/// months and each month's days in their order.
///
/// Not compacted: each level is its own unit, so years, months and days
/// keep their own indent, and a day's row already says its whole date
/// (`2024-06-01`); a chain drawn as one row would repeat it
/// (`2024 / 2024-06 / 2024-06-01`).
fn date_path_tree(nodes: &[DateNode]) -> path_tree::PathTree<String> {
    fn entries(nodes: &[DateNode], out: &mut Vec<path_tree::PathEntry<String>>) {
        for n in nodes {
            out.push(path_tree::PathEntry {
                segments: n.key.split('-').map(String::from).collect(),
                form: 0,
                total: n.count,
                item: n.key.clone(),
            });
            entries(&n.children, out);
        }
    }
    let mut list = Vec::new();
    entries(nodes, &mut list);
    let mut tree = path_tree::build(list, false);
    tree.sort_by(|a, b| {
        let order = a.level().name.cmp(&b.level().name);
        if a.depth() == 1 {
            order.reverse()
        } else {
            order
        }
    });
    tree
}

/// The dates' items: a year holds its months, a month its days; each
/// counted after the filters when `passing` holds the photos passing
/// them, by date.
fn date_items(
    ctx: &egui::Context,
    nodes: &[DateNode],
    passing: Option<&HashMap<String, u64>>,
    out: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    let mut names = HashMap::new();
    let mut stack: Vec<&DateNode> = nodes.iter().collect();
    while let Some(n) = stack.pop() {
        names.insert(n.key.as_str(), n.name.as_str());
        stack.extend(n.children.iter());
    }
    date_nodes(ctx, &date_path_tree(nodes).children, &names, passing, out)
}

/// The items of [`date_items`]'s rows.
fn date_nodes(
    ctx: &egui::Context,
    nodes: &[path_tree::PathNode<String>],
    names: &HashMap<&str, &str>,
    passing: Option<&HashMap<String, u64>>,
    out: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    nodes
        .iter()
        .filter_map(|n| {
            let key = n.item()?;
            let id = format!("date:{key}");
            out.insert(id.clone(), Row::Date(key.clone()));
            let shown = passing.map(|p| p.get(key).copied().unwrap_or(0));
            let label = n.label_by(|l| {
                l.item
                    .as_deref()
                    .and_then(|k| names.get(k))
                    .map_or_else(|| l.name.clone(), |s| (*s).to_string())
            });
            Some(
                counted(ctx, PlaceItem::new(id, label), n.total, shown).children(date_nodes(
                    ctx,
                    &n.children,
                    names,
                    passing,
                    out,
                )),
            )
        })
        .collect()
}

impl Library {
    /// The photos passing the filters by capture date (each year, month
    /// and day), while filters narrow the grid.
    fn dates_passing(&self) -> Option<HashMap<String, u64>> {
        let passing = self.filter_passing()?;
        let tree = super::explorer::date_tree(
            self.entries
                .iter()
                .filter(|e| passing.contains(&e.id))
                .filter_map(|e| e.day.as_deref()),
        );
        let mut out = HashMap::new();
        let mut stack: Vec<&DateNode> = tree.iter().collect();
        while let Some(n) = stack.pop() {
            out.insert(n.key.clone(), n.count);
            stack.extend(n.children.iter());
        }
        Some(out)
    }
}

/// Explore's counts after the filters, for the virtual folders: none
/// while no filter narrows the grid.
struct Counts<'a> {
    ctx: &'a egui::Context,
    /// By folder id.
    folders: Option<HashMap<u64, u64>>,
    /// Every photo's.
    all: Option<u64>,
}

impl Counts<'_> {
    /// No filter: the photos' counts as they are.
    #[cfg(test)]
    fn none(ctx: &egui::Context) -> Counts<'_> {
        Counts {
            ctx,
            folders: None,
            all: None,
        }
    }

    /// A virtual folder's item counted: its photos, after the filters
    /// while they narrow the grid.
    fn folder(&self, item: PlaceItem, row: &VFolderRow) -> PlaceItem {
        let passing = self
            .folders
            .as_ref()
            .map(|f| f.get(&row.id).copied().unwrap_or(0));
        counted(self.ctx, item, row.recursive, passing)
    }
}

/// An album's name as its row says it: a smart album marked ⚙.
fn album_name(album: &Album) -> String {
    let mark = if album.is_smart() { "⚙ " } else { "" };
    format!("{mark}{}", album.name)
}

/// The albums' tree on the shared model ([`path_tree`]): each album
/// under the sets that hold it (by id: two albums may share a name), a
/// set holding one member and nothing of its own compacted with it; the
/// sets first, then the albums, each kind in the vault's order (by
/// name). An album in no set, or in one that is no set, is at the top.
fn album_tree(albums: &[Album], count: impl Fn(&Album) -> u64) -> path_tree::PathTree<String> {
    let by_id: HashMap<&str, &Album> = albums.iter().map(|a| (a.id.as_str(), a)).collect();
    let rank: HashMap<&str, (bool, usize)> = albums
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id.as_str(), (!a.is_set(), i)))
        .collect();
    let entries = albums.iter().map(|a| {
        // Its sets from the top; a loop (never written) stops the walk.
        let mut segments = vec![a.id.clone()];
        let mut at = a;
        while let Some(set) = at
            .set
            .as_deref()
            .and_then(|s| by_id.get(s))
            .filter(|s| s.is_set())
        {
            if segments.contains(&set.id) {
                break;
            }
            segments.insert(0, set.id.clone());
            at = set;
        }
        path_tree::PathEntry {
            segments,
            form: 0,
            total: count(a),
            item: a.id.clone(),
        }
    });
    let mut tree = path_tree::build(entries, true);
    let key = |n: &path_tree::PathNode<String>| {
        n.chain
            .first()
            .and_then(|l| rank.get(l.name.as_str()))
            .copied()
            .unwrap_or((true, usize::MAX))
    };
    tree.sort_by(|a, b| key(a).cmp(&key(b)));
    tree
}

/// The import sessions' tree on the shared model ([`path_tree`]): by
/// source, then by day, then each session (its id), the sources by name,
/// the newest day and session first. A source of one day, or a day of
/// one session, is compacted with it into one row
/// (`card / 2026-12-01 / 14:32`), as Visual Studio Code's explorer.
fn import_tree(sessions: &[ImportSession]) -> path_tree::PathTree<String> {
    let mut tree = path_tree::build(
        sessions.iter().map(|s| path_tree::PathEntry {
            // The session's level sorts by when it ran.
            segments: vec![
                s.source.clone(),
                s.day(),
                format!("{:020}:{}", s.when, s.id),
            ],
            form: 0,
            total: s.count,
            item: s.id.clone(),
        }),
        true,
    );
    tree.sort_by(|a, b| {
        let order = a.chain[0].name.cmp(&b.chain[0].name);
        if a.depth() == 1 {
            order
        } else {
            order.reverse()
        }
    });
    tree
}

/// The import sessions' items: a source holds its days, a day its
/// sessions, each counted (a group, its sessions' photos); a session
/// names its time, its whole line on hover; a click on it scopes the
/// grid to its photos.
fn import_items(sessions: &[ImportSession], rows: &mut HashMap<String, Row>) -> Vec<PlaceItem> {
    let by_id: HashMap<&str, &ImportSession> =
        sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    import_nodes(&import_tree(sessions).children, &by_id, rows)
}

/// The items of [`import_items`]'s rows.
fn import_nodes(
    nodes: &[path_tree::PathNode<String>],
    by_id: &HashMap<&str, &ImportSession>,
    rows: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    nodes
        .iter()
        .map(|n| {
            let label = n.label_by(|l| match l.item.as_deref().and_then(|id| by_id.get(id)) {
                Some(s) => s.time(),
                None => l.name.clone(),
            });
            let session = n.item().and_then(|id| by_id.get(id.as_str()));
            let item = match session {
                Some(s) => {
                    let id = format!("import:{}", s.id);
                    rows.insert(id.clone(), Row::Import(s.id.clone()));
                    PlaceItem::new(id, label).detail(s.line())
                }
                // A source or a day: a group, chosen by none of its own.
                None => PlaceItem::new(format!("import-group:{}", n.segments().join("/")), label)
                    .detail(n.segments().join(path_tree::SEPARATOR)),
            };
            item.badge(count(n.total))
                .children(import_nodes(&n.children, by_id, rows))
        })
        .collect()
}

/// The keyword tree on the shared model ([`path_tree`]): each `|` path
/// split into its levels, the branches merged by their common levels, a
/// branch holding one branch and no photo of its own compacted with it
/// into one row (`Animals / Dog`), as Visual Studio Code's explorer.
fn keyword_tree(counts: &BTreeMap<String, u64>) -> path_tree::PathTree<String> {
    path_tree::build(
        counts.iter().map(|(path, n)| path_tree::PathEntry {
            segments: path.split(keywords::SEPARATOR).map(String::from).collect(),
            form: 0,
            total: *n,
            item: path.clone(),
        }),
        true,
    )
}

/// The keyword branches, each with its count (a photo once however many
/// keywords of the branch it carries), its whole path and other names
/// on hover, and the branches below it.
fn keyword_items(
    counts: &BTreeMap<String, u64>,
    detail: &dyn Fn(&str) -> String,
    rows: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    keyword_nodes(&keyword_tree(counts).children, detail, rows)
}

/// The items of [`keyword_items`]'s rows.
fn keyword_nodes(
    nodes: &[path_tree::PathNode<String>],
    detail: &dyn Fn(&str) -> String,
    rows: &mut HashMap<String, Row>,
) -> Vec<PlaceItem> {
    nodes
        .iter()
        .filter_map(|n| {
            // Every branch is counted: each level is named.
            let path = n.item()?;
            let id = format!("keyword:{path}");
            rows.insert(id.clone(), Row::Keyword(path.clone()));
            Some(
                PlaceItem::new(id, n.label())
                    .badge(count(n.total))
                    .detail(detail(path))
                    .children(keyword_nodes(&n.children, detail, rows)),
            )
        })
        .collect()
}

/// "New album…", "New smart album…", "New set…", "New quick collection…".
fn album_buttons(
    ui: &mut Ui,
    word: &dyn Fn(Message) -> String,
    runs: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.horizontal_wrapped(|ui| {
        let buttons = [
            (
                Message::new("gui-library-album-new", "New album…"),
                COLLECTION_CREATE_COMMAND,
                serde_json::json!({}),
            ),
            (
                Message::new("gui-library-album-new-smart", "New smart album…"),
                COLLECTION_CREATE_COMMAND,
                serde_json::json!({ "kind": helios_vault::collections::SMART }),
            ),
            (
                Message::new("gui-library-set-new", "New set…"),
                COLLECTION_CREATE_COMMAND,
                serde_json::json!({ "kind": helios_vault::collections::SET }),
            ),
            (
                Message::new("gui-library-quick-new", "New quick collection…"),
                QUICK_CREATE_COMMAND,
                serde_json::json!({}),
            ),
        ];
        for (label, command, args) in buttons {
            if helios_ui::action(ui, Action::Secondary, &word(label)).clicked() {
                runs.push((command, args));
            }
        }
    });
}

/// The Trash view's actions, as a file manager's trash has them:
/// Restore (the photos chosen) and Empty Trash… (asked first), each
/// through its command.
fn trash_buttons(
    ui: &mut Ui,
    word: &dyn Fn(Message) -> String,
    chosen: bool,
    filled: bool,
    runs: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.horizontal_wrapped(|ui| {
        let restore = ui
            .add_enabled_ui(chosen, |ui| {
                helios_ui::action(
                    ui,
                    Action::Secondary,
                    &word(Message::new("gui-library-trash-restore", "Restore")),
                )
            })
            .inner
            .tip(word(Message::new(
                "gui-library-trash-restore-tip",
                "Put the photos chosen back in the Library",
            )));
        if restore.clicked() {
            runs.push((super::RESTORE_COMMAND, serde_json::json!({})));
        }
        let empty = ui
            .add_enabled_ui(filled, |ui| {
                helios_ui::action(
                    ui,
                    Action::Danger,
                    &word(Message::new("gui-library-trash-empty", "Empty Trash…")),
                )
            })
            .inner
            .tip(word(Message::new(
                "gui-library-trash-empty-tip",
                "Delete every photo in the Trash for good, every copy on every node",
            )));
        if empty.clicked() {
            runs.push((super::EMPTY_TRASH_COMMAND, serde_json::json!({})));
        }
    });
}

/// What a row adds to the panel's: its context menu, and the drag session's
/// drop target or drag source it is.
fn row_hook(
    row: &Row,
    r: &egui::Response,
    selection: bool,
    hover: &Cell<Option<(DropOn, bool)>>,
    runs: &RefCell<Vec<(&'static str, serde_json::Value)>>,
) {
    match row {
        Row::Volume {
            mount,
            online,
            known,
        } => {
            // Known volumes only: "Other folders" is no place on disk.
            if *known {
                folder_menu(r, mount.as_deref(), *online && mount.is_some());
            }
        }
        Row::Folder {
            path,
            online,
            remote,
        } => folder_menu(r, Some(path), *online && !*remote),
        Row::Quick {
            quick,
            target,
            filled,
        } => {
            quick_menu(r, quick, *target, selection, *filled);
            drop_target(r, DropOn::Quick(quick.id.clone()), None, hover);
        }
        Row::Album { album, movable } => {
            album_menu(r, album, selection, *movable);
            drop_target(
                r,
                DropOn::Album(album.id.clone()),
                drop_refusal(album),
                hover,
            );
        }
        Row::Keyword(path) => keyword_row(r, path, selection, hover, runs),
        Row::VFolder(path) => vfolder_row(r, path, hover, runs),
        Row::Import(_) | Row::Date(_) | Row::VRoot | Row::Node | Row::Trashed(_) => {}
    }
}

/// A virtual folder's row: photos dropped on it are linked to it; dragged
/// onto another folder, it moves below it (refused into itself or a
/// folder it holds, the reason beside the pointer). Each drop is one step
/// of the Library's history, through the command an agent runs.
fn vfolder_row(
    r: &egui::Response,
    path: &str,
    hover: &Cell<Option<(DropOn, bool)>>,
    runs: &RefCell<Vec<(&'static str, serde_json::Value)>>,
) {
    let ctx = &r.ctx;
    if r.interact(egui::Sense::drag()).drag_started() {
        let name = helios_vault::vfolders::path_names(path)
            .pop()
            .unwrap_or_default();
        let ghost =
            crate::panel_registry::ghost(crate::panel_registry::Payload::Folder, None, 1, &name);
        drag::start_with(ctx, "vfolder", DraggedVFolder(path.to_string()), ghost);
    }
    drop_target(r, DropOn::VFolder(path.to_string()), None, hover);
    let refusal = |d: &DraggedVFolder| move_refusal(&d.0, path);
    match crate::panel_registry::drop_target::<DraggedVFolder>(
        ctx,
        super::EXPLORE_PANEL,
        crate::panel_registry::DropOn::Element("virtual-folder-row"),
        crate::panel_registry::Payload::Folder,
        &format!("library.vfolder-move:{path}"),
        r.rect,
        |d| refusal(d).map(|m| crate::i18n::text(ctx, m)),
    ) {
        Seen::Over { payload, .. } => {
            let text = match refusal(&payload) {
                Some(m) => crate::i18n::text(ctx, m),
                None => crate::i18n::text(
                    ctx,
                    Message::new("gui-library-vfolder-drop-move", "Move “{ $name }” here").with(
                        "name",
                        helios_vault::vfolders::path_names(&payload.0)
                            .pop()
                            .unwrap_or_default(),
                    ),
                ),
            };
            super::drop_hint(
                ctx,
                &format!("library.vfolder-move:{path}"),
                drag::Action::Move,
                refusal(&payload).is_none(),
                text,
            );
        }
        Seen::Refused { reason, .. } => crate::dialogs::request(
            ctx,
            crate::dialogs::Request::Notify(crate::dialogs::Level::Warning, Message::from(reason)),
        ),
        Seen::Dropped(dragged) if refusal(&dragged).is_none() => {
            runs.borrow_mut().push((
                helios_library::vfolders::MOVE,
                serde_json::json!({ "folder": dragged.0, "into": path }),
            ));
        }
        _ => {}
    }
}

/// A keyword's row: dragged onto photos or other rows, it tags them or
/// merges into them; photos dropped on it take it.
fn keyword_row(
    r: &egui::Response,
    path: &str,
    selection: bool,
    hover: &Cell<Option<(DropOn, bool)>>,
    runs: &RefCell<Vec<(&'static str, serde_json::Value)>>,
) {
    let ctx = &r.ctx;
    if r.interact(egui::Sense::drag()).drag_started() {
        let name = path
            .rsplit(helios_vault::keywords::SEPARATOR)
            .next()
            .unwrap_or(path);
        let ghost =
            crate::panel_registry::ghost(crate::panel_registry::Payload::Keyword, None, 1, name);
        drag::start_with(ctx, "keyword", DraggedKeyword(path.to_string()), ghost);
    }
    keyword_menu(r, path, selection);
    drop_target(r, DropOn::Keyword(path.to_string()), None, hover);
    // Another branch let go on it merges into it; the branch carried is no
    // target of its own (a drop on itself is neither taken nor refused).
    let own = drag::payload::<DraggedKeyword>(ctx).is_some_and(|d| d.0 == path);
    if !own
        && let Seen::Dropped(dragged) = crate::panel_registry::drop_target::<DraggedKeyword>(
            ctx,
            super::EXPLORE_PANEL,
            crate::panel_registry::DropOn::Element("keyword-row"),
            crate::panel_registry::Payload::Keyword,
            &format!("library.keyword-merge:{path}"),
            r.rect,
            |_| None,
        )
        && dragged.0 != path
    {
        runs.borrow_mut().push((
            KEYWORD_MERGE_COMMAND,
            serde_json::json!({ "from": dragged.0, "into": path }),
        ));
    }
}

/// Node `name` not reached, last reached at `last_seen` (milliseconds
/// since the epoch), as the photo-access layer says it.
fn offline(name: &str, last_seen: Option<u64>) -> helios_node_core::photo_access::Reason {
    helios_node_core::photo_access::Reason::NodeOffline {
        node: name.to_string(),
        since: last_seen.map(|ms| ms / 1000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, parent: Option<u64>, path: &str) -> VFolderRow {
        VFolderRow {
            id,
            parent,
            name: path.rsplit('/').next().unwrap_or_default().to_string(),
            path: path.to_string(),
            recursive: 1,
            photos: Vec::new(),
        }
    }

    fn labels<T>(nodes: &[path_tree::PathNode<T>]) -> Vec<(String, u64)> {
        nodes.iter().map(|n| (n.label(), n.total)).collect()
    }

    fn pair(label: &str, n: u64) -> (String, u64) {
        (label.to_string(), n)
    }

    #[test]
    fn path_tree_keywords_merge_their_levels_and_compact_a_lone_branch() {
        let photos: Vec<Vec<String>> = [
            &["Animals|Dog|Puppy", "Places|France|Paris|Louvre"][..],
            &["Animals|Dog", "Animals|Cat"],
            &["Animals|Dog|Puppy"],
            &["sea"],
        ]
        .iter()
        .map(|t| t.iter().map(|s| (*s).to_string()).collect())
        .collect();
        let counts = keywords::counts(photos.iter().map(Vec::as_slice));
        let tree = keyword_tree(&counts);
        assert_eq!(
            labels(&tree.children),
            [
                pair("Animals", 3),
                pair("Places / France / Paris / Louvre", 1),
                pair("sea", 1)
            ],
            "one Animals for every photo carrying it, counted once each"
        );
        let places = &tree.children[1];
        assert_eq!(
            places.item().map(String::as_str),
            Some("Places|France|Paris|Louvre"),
            "a click on the chain scopes to its last branch"
        );
        let animals = &tree.children[0];
        // Dog has photos of its own (photo 2): its chain stops there.
        assert_eq!(labels(&animals.children), [pair("Cat", 1), pair("Dog", 3)]);
        assert_eq!(labels(&animals.children[1].children), [pair("Puppy", 2)]);
    }

    #[test]
    fn path_tree_dates_keep_year_month_and_day_newest_year_first() {
        let nodes = super::super::explorer::date_tree([
            "2023-03-04",
            "2024-06-01",
            "2024-06-01",
            "2024-06-15",
            "2024-07-02",
        ]);
        let tree = date_path_tree(&nodes);
        assert_eq!(labels(&tree.children), [pair("2024", 4), pair("2023", 1)]);
        // 2023 holds one month of one day: still three rows, not one.
        let y2023 = &tree.children[1];
        assert_eq!(y2023.item().map(String::as_str), Some("2023"));
        assert_eq!(labels(&y2023.children), [pair("03", 1)]);
        assert_eq!(
            y2023.children[0].children[0].item().map(String::as_str),
            Some("2023-03-04")
        );
        let y2024 = &tree.children[0];
        assert_eq!(labels(&y2024.children), [pair("06", 3), pair("07", 1)]);
        assert_eq!(
            labels(&y2024.children[0].children),
            [pair("01", 2), pair("15", 1)]
        );
    }

    fn session(id: &str, source: &str, when: u64, count: u64) -> ImportSession {
        ImportSession {
            id: id.into(),
            when,
            source: source.into(),
            count,
        }
    }

    #[test]
    fn path_tree_imports_group_by_source_then_day_newest_first() {
        // Noon UTC: the same day in every time zone the box runs in.
        let day = |d: u64| 1_764_590_400 + d * 86_400;
        let sessions = [
            session("s1", "card", day(0), 3),
            session("s2", "card", day(0) + 600, 2),
            session("s3", "card", day(1), 4),
            session("s4", "Google Photos", day(1), 7),
        ];
        let tree = import_tree(&sessions);
        let by_id: HashMap<&str, &ImportSession> =
            sessions.iter().map(|s| (s.id.as_str(), s)).collect();
        let shown = |n: &path_tree::PathNode<String>| {
            n.label_by(|l| match l.item.as_deref().and_then(|id| by_id.get(id)) {
                Some(s) => s.time(),
                None => l.name.clone(),
            })
        };
        // Google Photos: one day of one session, one row.
        let google = &tree.children[0];
        assert_eq!(
            shown(google),
            format!(
                "Google Photos / {} / {}",
                sessions[3].day(),
                sessions[3].time()
            )
        );
        assert_eq!(google.total, 7);
        assert_eq!(google.item().map(String::as_str), Some("s4"));
        // The card: its photos of every session, the newest day first, a
        // day of one session compacted with it.
        let card = &tree.children[1];
        assert_eq!(shown(card), "card");
        assert_eq!(card.total, 9);
        let days: Vec<(String, u64)> = card.children.iter().map(|n| (shown(n), n.total)).collect();
        assert_eq!(
            days,
            [
                (format!("{} / {}", sessions[2].day(), sessions[2].time()), 4),
                (sessions[0].day(), 5)
            ]
        );
        let first: Vec<String> = card.children[1].children.iter().map(shown).collect();
        assert_eq!(
            first,
            [sessions[1].time(), sessions[0].time()],
            "newest first"
        );
    }

    fn album(id: &str, kind: &'static str, set: Option<&str>) -> Album {
        Album {
            kind,
            id: id.into(),
            name: id.to_uppercase(),
            images: Vec::new(),
            rules: None,
            set: set.map(String::from),
            count: None,
        }
    }

    #[test]
    fn path_tree_albums_nest_in_their_sets_a_lone_member_compacted() {
        use helios_vault::collections::{ALBUM, SET};
        let albums = [
            album("best", ALBUM, None),
            album("inner", SET, Some("travel")),
            album("japan", ALBUM, Some("inner")),
            album("lone", SET, None),
            album("kyoto", ALBUM, Some("lone")),
            album("travel", SET, None),
            album("home", ALBUM, Some("travel")),
            album("stray", ALBUM, Some("best")),
        ];
        let tree = album_tree(&albums, |a| match a.id.as_str() {
            "japan" | "inner" | "kyoto" | "lone" => 2,
            "travel" => 3,
            _ => 1,
        });
        // The sets first, then the albums, in the vault's order; an album
        // in no set (stray: best is no set) at the top.
        assert_eq!(
            labels(&tree.children),
            [
                pair("lone / kyoto", 2),
                pair("travel", 3),
                pair("best", 1),
                pair("stray", 1)
            ]
        );
        let travel = &tree.children[1];
        assert_eq!(
            labels(&travel.children),
            [pair("inner / japan", 2), pair("home", 1)]
        );
        assert_eq!(travel.children[0].item().map(String::as_str), Some("japan"));
    }

    #[test]
    fn a_virtual_path_is_shown_from_the_root() {
        assert_eq!(absolute("home/david/Images"), "/home/david/Images");
        assert_eq!(absolute("/Japan"), "/Japan");
        assert_eq!(absolute(""), "/");
    }

    #[test]
    fn home_is_the_folder_mirroring_the_user_s_home() {
        let rows = [
            row(2, Some(1), "home"),
            row(3, Some(2), "home/david"),
            row(4, Some(3), "home/david/Images"),
        ];
        let home = home_vfolder(&rows, std::path::Path::new("/home/david"));
        assert_eq!(home.map(|r| r.id), Some(3));
        assert!(home_vfolder(&rows, std::path::Path::new("/Users/someone")).is_none());
        assert!(home_vfolder(&rows, std::path::Path::new("/")).is_none());
    }

    #[test]
    fn the_folders_hang_under_the_root_with_home_first() {
        let rows = [row(2, Some(1), "home"), row(3, Some(2), "home/david")];
        let ctx = egui::Context::default();
        let mut out = HashMap::new();
        let items = vfolder_root(
            &Counts::none(&ctx),
            &rows,
            Some(&rows[1]),
            7,
            &HashMap::new(),
            &mut out,
        );
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Home");
        assert_eq!(items[0].detail.as_deref(), Some("/home/david"));
        assert_eq!(items[1].name, "/");
        assert_eq!(items[1].badge.as_deref(), Some("7"));
        // `home` holds `david` alone: one row, as Visual Studio Code
        // compacts it; its tip, the whole path.
        assert_eq!(items[1].children[0].name, "home / david");
        assert_eq!(items[1].children[0].detail.as_deref(), Some("/home/david"));
        assert!(items[1].children[0].children.is_empty());
        assert!(matches!(out.get(VROOT), Some(Row::VRoot)));
        assert!(
            vfolder_root(&Counts::none(&ctx), &[], None, 0, &HashMap::new(), &mut out).is_empty(),
            "no folder: the mode's own line"
        );
    }
}
