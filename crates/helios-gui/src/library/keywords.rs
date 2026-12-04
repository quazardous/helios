//! The keyword tree in the Library (`docs/design/library.md`, L12): the
//! photos' tags written as `|` paths (`Animals|Dog`) drawn as a tree in
//! the Keywords section, each branch with how many photos carry a
//! keyword of it.
//!
//! - **Counts** come from the photos the Library holds (their tags are
//!   read with them): no read of the vault, built once after the photos
//!   or their tags change, not every frame.
//! - **A click** scopes the grid to a branch (its `keyword:` term, with
//!   the other filters); a click on it again drops the scope.
//! - **Tagging**: a branch dragged onto a photo of the grid tags it (the
//!   selection when the photo is in it), photos dragged onto a branch
//!   take it; the branch's menu adds it to or removes it from the
//!   selection. Each is a mark of the Library (`library.tag`).
//! - **Rename and merge**: a branch renamed, or merged into another (its
//!   menu, or dropped on the other), on every photo at once, through the
//!   node (`library.keywords.rename`, `.merge`): one step of the
//!   library's history.
//! - **Synonyms**: a keyword's other names (its menu's "Synonyms…", or
//!   `library.keyword.synonyms`), kept beside the path tags by the node
//!   (`library.keywords.synonyms.set`): the search finds its photos
//!   under them too; one step of the library's history. The row's tip
//!   lists them.

use std::collections::BTreeMap;

use egui_pop::api::bus::drag::{self, Seen};
use helios_core::Message;
use helios_vault::keywords::{self, SEPARATOR};

use super::{DraggedPhotos, Library, quoted, tokens};
use crate::library_write::WriteAsk;

/// Scopes the library to a keyword branch (`path`; null: none).
pub const KEYWORD_COMMAND: &str = "library.keyword";
/// Tags photos with a keyword (`keyword`; `images`, else the selection).
pub const KEYWORD_ADD_COMMAND: &str = "library.keyword.add";
/// Takes a keyword branch off photos (`keyword`; `images`, else the
/// selection): the path and those below it.
pub const KEYWORD_REMOVE_COMMAND: &str = "library.keyword.remove";
/// What else a keyword branch's rename or merge updates
/// ([`Library::keyword_references`]; the saved import sources counted by
/// the shell, which holds them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeywordReferences {
    pub templates: usize,
    pub smart_albums: usize,
    pub sources: usize,
}

impl KeywordReferences {
    /// The dialog's note, "Also updates templates: 2, smart albums: 1";
    /// none when nothing else names the branch.
    pub fn note(&self) -> Option<Message> {
        let parts: Vec<Message> = [
            (
                self.templates,
                Message::new(
                    "gui-library-keyword-also-templates",
                    "templates: { $count }",
                ),
            ),
            (
                self.smart_albums,
                Message::new(
                    "gui-library-keyword-also-albums",
                    "smart albums: { $count }",
                ),
            ),
            (
                self.sources,
                Message::new(
                    "gui-library-keyword-also-sources",
                    "saved import sources: { $count }",
                ),
            ),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, m)| m.with("count", n))
        .collect();
        (!parts.is_empty()).then(|| {
            Message::new("gui-library-keyword-also", "Also updates { $what }").with(
                "what",
                helios_core::message::Arg::List(helios_core::message::List {
                    items: parts.into_iter().map(Into::into).collect(),
                    separator: ", ".into(),
                }),
            )
        })
    }
}

/// Renames a branch on every photo (`from`, `to`); without `to`, asks it.
pub const KEYWORD_RENAME_COMMAND: &str = "library.keyword.rename";
/// Merges a branch into another (`from`, `into`); without `into`, asks
/// it.
pub const KEYWORD_MERGE_COMMAND: &str = "library.keyword.merge";
/// Lists the keyword branches with how many photos carry each.
pub const KEYWORD_LIST_COMMAND: &str = "library.keyword.list";
/// Sets a keyword's synonyms (`keyword`, `synonyms`); without
/// `synonyms`, asks them.
pub const KEYWORD_SYNONYMS_COMMAND: &str = "library.keyword.synonyms";

/// A keyword branch dragged out of the Keywords section (its path): the
/// grid's photos and the other branches take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedKeyword(pub String);

/// What the commands asked of the keyword branches, for the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeywordAsk {
    /// Rename the branch `from` to `to`.
    Rename { from: String, to: String },
    /// Merge the branch `from` into `into`.
    Merge { from: String, into: String },
    /// Set the synonyms of `keyword` (none: it has none left).
    Synonyms {
        keyword: String,
        synonyms: Vec<String>,
    },
}

impl KeywordAsk {
    /// The branch it moves, and where to (a synonyms change moves none:
    /// its keyword, twice).
    pub fn paths(&self) -> (&str, &str) {
        match self {
            Self::Rename { from, to } => (from, to),
            Self::Merge { from, into } => (from, into),
            Self::Synonyms { keyword, .. } => (keyword, keyword),
        }
    }
}

/// The branches below `parent` (none: the top), from the counts.
pub fn children<'a>(
    counts: &'a BTreeMap<String, u64>,
    parent: Option<&str>,
) -> Vec<(&'a str, u64)> {
    let in_level = |path: &str, rest: &str| !rest.contains(SEPARATOR) && !path.is_empty();
    match parent {
        None => counts
            .iter()
            .filter(|(p, _)| in_level(p, p))
            .map(|(p, n)| (p.as_str(), *n))
            .collect(),
        Some(parent) => {
            let start = format!("{parent}{SEPARATOR}");
            // `}` follows `|`: the range holds the paths below `parent`.
            let end = format!("{parent}}}");
            counts
                .range(start.clone()..end)
                .filter(|(p, _)| in_level(p, &p[start.len()..]))
                .map(|(p, n)| (p.as_str(), *n))
                .collect()
        }
    }
}

impl Library {
    /// How many photos of the Library carry a keyword of each branch,
    /// built from the photos' tags once after they change.
    pub fn keyword_counts(&mut self) -> &BTreeMap<String, u64> {
        if self.keyword_counts.is_none() {
            let counts = keywords::counts(self.entries.iter().map(|e| e.tags.as_slice()));
            self.keyword_counts = Some(counts);
        }
        self.keyword_counts.as_ref().expect("just built")
    }

    /// A keyword's synonyms, as last read (none read yet: none).
    pub fn synonyms_of(&self, path: &str) -> &[String] {
        self.keyword_synonyms
            .as_ref()
            .and_then(|all| all.get(path))
            .map_or(&[], Vec::as_slice)
    }

    /// Every keyword's synonyms, once read.
    pub fn keyword_synonyms(&self) -> Option<&keywords::Synonyms> {
        self.keyword_synonyms.as_ref()
    }

    /// Shows the synonyms read from the library.
    pub fn set_keyword_synonyms(&mut self, all: keywords::Synonyms) {
        self.shown_changed();
        self.keyword_synonyms = Some(all);
    }

    /// Whether the host is to read the synonyms, once.
    pub fn take_synonyms_wanted(&mut self) -> bool {
        std::mem::replace(&mut self.synonyms_wanted, super::Wanted::No) == super::Wanted::Yes
    }

    /// Asks the host to read the synonyms again (one was set).
    pub fn ask_synonyms(&mut self) {
        self.synonyms_wanted = super::Wanted::Yes;
    }

    /// Asks `keyword`'s synonyms set to `synonyms` (cleaned: trimmed, one
    /// of each); answers them as asked.
    ///
    /// # Errors
    /// Not a keyword path, a synonym holding `|`, or one that is the
    /// keyword's own name.
    pub fn ask_keyword_synonyms(
        &mut self,
        keyword: &str,
        synonyms: &[String],
    ) -> Result<Vec<String>, String> {
        let keyword = keywords::path(keyword)?;
        let synonyms = keywords::clean_synonyms(synonyms.iter().map(String::as_str))?;
        let own = keywords::leaf(&keyword).to_lowercase();
        if let Some(s) = synonyms.iter().find(|s| s.to_lowercase() == own) {
            return Err(format!("“{s}” is the keyword's own name, not a synonym"));
        }
        self.ask_write(WriteAsk::Keyword(
            KeywordAsk::Synonyms {
                keyword,
                synonyms: synonyms.clone(),
            },
            crate::library_history::current_batch(),
        ));
        Ok(synonyms)
    }

    /// The keyword branch the filter is scoped to (its `keyword:` term).
    pub fn keyword(&self) -> Option<String> {
        super::helios_terms(&self.view.filter.text).keywords.pop()
    }

    /// Scopes the library to a keyword branch (its `keyword:` term in the
    /// filter, in place of any other), or to none; the rest of the filter
    /// is kept.
    pub fn set_keyword(&mut self, path: Option<&str>) {
        let mut words: Vec<String> = tokens(&self.view.filter.text)
            .into_iter()
            .filter(|t| !t.to_lowercase().starts_with("keyword:"))
            .collect();
        if let Some(path) = path {
            words.push(format!("keyword:{}", quoted(path)));
        }
        let filter = egui_pop::views::library::filter::Filter {
            text: words.join(" "),
            ..self.view.filter.clone()
        };
        self.set_filter(filter);
    }

    /// Tags `images` (else the selection) with `keyword`; how many photos.
    ///
    /// # Errors
    /// Not a keyword path, no photo, or a plugin refused the mark.
    pub fn add_keyword(
        &mut self,
        keyword: &str,
        images: Option<Vec<String>>,
    ) -> Result<usize, String> {
        let keyword = keywords::path(keyword)?;
        let keys = self.named_or_targets(images)?;
        let count = keys.len();
        self.mark(egui_pop::views::library::Change::Tag {
            keys,
            add: vec![keyword],
            remove: Vec::new(),
        })?;
        Ok(count)
    }

    /// Takes the branch `keyword` (the path and those below it) off
    /// `images` (else the selection); how many photos had it.
    ///
    /// # Errors
    /// Not a keyword path, no photo, none carrying it, or a plugin
    /// refused the mark.
    pub fn remove_keyword(
        &mut self,
        keyword: &str,
        images: Option<Vec<String>>,
    ) -> Result<usize, String> {
        let keyword = keywords::path(keyword)?;
        let keys = self.named_or_targets(images)?;
        let mut remove: Vec<String> = Vec::new();
        let mut count = 0;
        for k in &keys {
            let Some(e) = self.entry(k) else { continue };
            let mut had = false;
            for t in e.tags.iter().filter(|t| keywords::in_branch(t, &keyword)) {
                had = true;
                if !remove.contains(t) {
                    remove.push(t.clone());
                }
            }
            count += usize::from(had);
        }
        if count == 0 {
            return Err(format!("none of the photos has the keyword “{keyword}”"));
        }
        self.mark(egui_pop::views::library::Change::Tag {
            keys,
            add: Vec::new(),
            remove,
        })?;
        Ok(count)
    }

    /// Asks the branch `from` renamed `to` (a keyword no photo carries
    /// yet), on every photo; how many photos carry it.
    ///
    /// # Errors
    /// Not keyword paths, no photo with `from`, `to` carried already (a
    /// merge), or `to` inside `from`.
    pub fn ask_rename_keyword(&mut self, from: &str, to: &str) -> Result<u64, String> {
        let (from, to) = (keywords::path(from)?, keywords::path(to)?);
        let count = self.check_move(&from, &to)?;
        if self.keyword_counts().contains_key(&to) {
            return Err(format!(
                "“{to}” is a keyword already: merge into it instead"
            ));
        }
        self.ask_keyword(KeywordAsk::Rename { from, to });
        Ok(count)
    }

    /// Asks the branch `from` merged into `into` (a keyword photos
    /// carry), on every photo; how many photos carry `from`.
    ///
    /// # Errors
    /// Not keyword paths, no photo with `from` or with `into`, or `into`
    /// inside `from`.
    pub fn ask_merge_keyword(&mut self, from: &str, into: &str) -> Result<u64, String> {
        let (from, into) = (keywords::path(from)?, keywords::path(into)?);
        let count = self.check_move(&from, &into)?;
        if !self.keyword_counts().contains_key(&into) {
            return Err(format!("no photo has the keyword “{into}”: rename instead"));
        }
        self.ask_keyword(KeywordAsk::Merge { from, into });
        Ok(count)
    }

    /// What else names the branch `from`, as the library's copies hold
    /// them: the metadata templates and the smart albums a rename or a
    /// merge rewrites along (zero while they are not read yet).
    pub fn keyword_references(&self, from: &str) -> KeywordReferences {
        let templates = self.templates().map_or(0, |list| {
            list.iter()
                .filter(|t| t.keywords.iter().any(|k| keywords::in_branch(k, from)))
                .count()
        });
        // A rule moved anywhere else differs exactly when it names the
        // branch.
        let elsewhere = format!("{from}{SEPARATOR}{SEPARATOR}");
        let smart_albums = self.albums().map_or(0, |list| {
            list.iter()
                .filter_map(|a| a.rules.as_ref())
                .filter(|r| keywords::moved_rule(r, from, &elsewhere) != **r)
                .count()
        });
        KeywordReferences {
            templates,
            smart_albums,
            sources: 0,
        }
    }

    /// How many photos carry `from`, when it may move to `to`.
    fn check_move(&mut self, from: &str, to: &str) -> Result<u64, String> {
        if keywords::in_branch(to, from) {
            return Err(format!(
                "“{to}” is in “{from}”: a branch cannot go inside itself"
            ));
        }
        self.keyword_counts()
            .get(from)
            .copied()
            .ok_or_else(|| format!("no photo has the keyword “{from}”"))
    }

    /// Queues a move for the host; a scope on the branch follows it.
    fn ask_keyword(&mut self, ask: KeywordAsk) {
        let (from, to) = ask.paths();
        if let Some(moved) = self
            .keyword()
            .and_then(|scope| keywords::moved(&scope, from, to))
        {
            self.set_keyword(Some(&moved));
        }
        self.ask_write(WriteAsk::Keyword(
            ask,
            crate::library_history::current_batch(),
        ));
    }

    /// A keyword branch let go over a photo of the grid, in whichever
    /// window it was dragged from (egui-pop's drag session): the photo
    /// takes it (the selection, when the photo is in it), as a mark of
    /// the Library. Each photo in view is a drop target while a branch is
    /// carried. `grid` is the grid's response; its cells' ids follow
    /// egui-pop's (`grid.id.with(("cell", key))`).
    pub(super) fn drop_keyword_on_grid(&self, grid: &egui::Response) {
        let ctx = &grid.ctx;
        // Carried, or just let go: a drop is taken in the pass after.
        if drag::payload::<DraggedKeyword>(ctx).is_none()
            && drag::ended::<DraggedKeyword>(ctx).is_none()
        {
            return;
        }
        let selection = self.view.state.selection();
        let images_of = |cell: &String| {
            if selection.contains(cell) {
                selection.keys().to_vec()
            } else {
                vec![cell.clone()]
            }
        };
        for key in self.in_view.borrow().iter() {
            let Some(cell) = ctx.read_response(grid.id.with(("cell", key))) else {
                continue;
            };
            let rect = cell.rect.intersect(grid.rect);
            if !rect.is_positive() {
                continue;
            }
            match drag::target::<DraggedKeyword>(ctx, &format!("library.cell:{key}"), rect, |_| {
                None
            }) {
                Seen::Over { payload, .. } => {
                    let text = crate::i18n::text(
                        ctx,
                        Message::new(
                            "gui-library-keyword-drop",
                            "Tag { $count } photos with { $keyword }",
                        )
                        .with("count", images_of(key).len())
                        .with("keyword", payload.0.as_str()),
                    );
                    // Its symbol on the drag's ghost, its title beside it.
                    super::drop_hint(
                        ctx,
                        &format!("library.cell:{key}"),
                        drag::Action::Tag,
                        true,
                        text,
                    );
                }
                Seen::Dropped(keyword) => {
                    crate::dialogs::request(
                        ctx,
                        crate::dialogs::Request::Run(
                            KEYWORD_ADD_COMMAND.into(),
                            serde_json::json!({ "keyword": keyword.0, "images": images_of(key) }),
                            helios_shell::commands::Origin::User,
                        ),
                    );
                }
                _ => {}
            }
        }
    }
}

/// A keyword row's context menu: tag or untag the selected photos
/// (greyed with none), rename or merge the branch, edit its synonyms.
pub(super) fn keyword_menu(row: &egui::Response, path: &str, selection: bool) {
    use crate::dialogs::MenuItem;
    if !row.secondary_clicked() {
        return;
    }
    let ctx = &row.ctx;
    let word = |m: Message| crate::i18n::text(ctx, m);
    let keyword = serde_json::json!({ "keyword": path });
    let branch = serde_json::json!({ "from": path });
    crate::dialogs::context_menu(
        row,
        vec![
            MenuItem::run(KEYWORD_ADD_COMMAND, keyword.clone())
                .labeled(word(Message::new(
                    "gui-library-keyword-add",
                    "Add to the selected photos",
                )))
                .enabled(selection),
            MenuItem::run(KEYWORD_REMOVE_COMMAND, keyword)
                .labeled(word(Message::new(
                    "gui-library-keyword-remove",
                    "Remove from the selected photos",
                )))
                .enabled(selection),
            MenuItem::Separator,
            MenuItem::run(KEYWORD_RENAME_COMMAND, branch.clone())
                .labeled(word(Message::new("gui-library-keyword-rename", "Rename…"))),
            MenuItem::run(KEYWORD_MERGE_COMMAND, branch).labeled(word(Message::new(
                "gui-library-keyword-merge",
                "Merge into…",
            ))),
            MenuItem::run(
                KEYWORD_SYNONYMS_COMMAND,
                serde_json::json!({ "keyword": path }),
            )
            .labeled(word(Message::new(
                "gui-library-keyword-synonyms",
                "Synonyms…",
            ))),
        ],
    );
}

/// Photos dropped on a keyword row take it.
pub(super) fn drop_args(path: &str, photos: &DraggedPhotos) -> serde_json::Value {
    serde_json::json!({ "keyword": path, "images": photos.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, tags: &[&str]) -> super::super::Entry {
        super::super::Entry {
            id: id.into(),
            name: format!("{id}.jpg"),
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            ..super::super::Entry::default()
        }
    }

    #[test]
    fn the_tree_counts_each_photo_once_per_branch() {
        let mut lib = Library::default();
        lib.set_entries(vec![
            entry("a", &["Animals|Dog", "Animals|Cat"]),
            entry("b", &["Animals|Dog|Puppy", "sea"]),
            entry("c", &[]),
        ]);
        let counts = lib.keyword_counts().clone();
        assert_eq!(counts["Animals"], 2);
        assert_eq!(counts["Animals|Dog"], 2);
        assert_eq!(counts["Animals|Dog|Puppy"], 1);
        assert_eq!(
            children(&counts, None),
            [("Animals", 2), ("sea", 1)],
            "the top"
        );
        assert_eq!(
            children(&counts, Some("Animals")),
            [("Animals|Cat", 1), ("Animals|Dog", 2)]
        );
        assert_eq!(children(&counts, Some("Animals|Cat")), []);
        // A tag changes: built again.
        lib.show_field("c", "tags", Some(&serde_json::json!(["Animals|Bird"])));
        assert_eq!(lib.keyword_counts()["Animals"], 3);
    }

    /// After a keyword step (or its undo) the copies of what names
    /// keywords besides the photos are read again: a stale template list
    /// or filter history written back would undo the rename.
    #[test]
    fn a_keyword_step_reads_its_references_again() {
        let mut lib = Library::default();
        let drain = |lib: &mut Library| {
            [
                lib.take_albums_wanted(),
                lib.take_synonyms_wanted(),
                lib.take_templates_wanted(),
                lib.take_filter_history_wanted(),
            ]
        };
        drain(&mut lib);
        assert_eq!(drain(&mut lib), [false; 4]);
        lib.ask_keyword_references();
        assert_eq!(drain(&mut lib), [true; 4]);
        lib.ask_albums();
        assert_eq!(drain(&mut lib), [true; 4], "an undo too");
    }

    #[test]
    fn a_branch_scopes_tags_untags_and_is_asked_moved() {
        let mut lib = Library::default();
        lib.set_entries(vec![
            entry("a", &["Animals|Dog"]),
            entry("b", &["Pets|Dog"]),
        ]);
        lib.set_keyword(Some("Animals|Dog"));
        assert_eq!(lib.keyword().as_deref(), Some("Animals|Dog"));
        assert_eq!(
            super::super::query_of(lib.filter()).rules,
            Some(helios_vault::rules::parse_text("keyword:Animals|Dog").unwrap())
        );
        assert_eq!(lib.add_keyword("Pets | Cat", Some(vec!["a".into()])), Ok(1));
        assert_eq!(lib.entry("a").unwrap().tags, ["Animals|Dog", "Pets|Cat"]);
        assert_eq!(lib.remove_keyword("Pets", Some(vec!["a".into()])), Ok(1));
        assert_eq!(lib.entry("a").unwrap().tags, ["Animals|Dog"]);
        assert!(
            lib.remove_keyword("Pets|Cat", Some(vec!["a".into()]))
                .is_err()
        );

        assert!(
            lib.ask_rename_keyword("Animals", "Pets").is_err(),
            "a merge"
        );
        assert!(lib.ask_rename_keyword("Animals", "Animals|All").is_err());
        assert!(lib.ask_merge_keyword("Animals", "Nowhere").is_err());
        assert_eq!(lib.ask_rename_keyword("Animals", "Fauna"), Ok(1));
        assert_eq!(
            lib.keyword().as_deref(),
            Some("Fauna|Dog"),
            "the scope follows"
        );
        assert_eq!(lib.ask_merge_keyword("Animals|Dog", "Pets|Dog"), Ok(1));
        let asks: Vec<KeywordAsk> = lib
            .asked_keyword_asks()
            .into_iter()
            .map(|(a, _)| a)
            .collect();
        assert_eq!(
            asks,
            [
                KeywordAsk::Rename {
                    from: "Animals".into(),
                    to: "Fauna".into()
                },
                KeywordAsk::Merge {
                    from: "Animals|Dog".into(),
                    into: "Pets|Dog".into()
                },
            ]
        );
        lib.set_keyword(None);
        assert_eq!(lib.keyword(), None);
    }
}
