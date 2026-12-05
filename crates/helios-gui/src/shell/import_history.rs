//! The import history on the desktop (`helios_library::import_history`):
//! the imports the library recorded, whoever ran them (this window, the
//! node, the CLI, an agent), listed at the foot of the import window's
//! Sources column, each with "Import again".
//!
//! - `import.history.list` (`limit`): the records, newest first.
//! - `import.history.again` (`id`): the import run again with its
//!   sources and choices, as whoever asks: the person's handed to the
//!   node, answered with its promise; another's queued as
//!   `library.import` is.
//!   An importer plugin's import is run again from its menu entry, an
//!   import from a connector's source (a Google Photos pick) from that
//!   source in the window.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::Role;
use egui_pop::core::a11y;
use egui_pop::core::tooltip::TooltipExt as _;
use egui_pop::core::ui::{TextRole, UiPop as _};
use helios_core::Message;
use helios_library::import_history::{Place, Record};
use helios_shell::commands::Origin;
use helios_ui::Action;
use serde_json::{Value, json};

use super::Shell;
use super::import_sources::MountedCard;

/// The command listing the history.
pub const LIST: &str = "import.history.list";
/// The command running one import of it again.
pub const AGAIN: &str = "import.history.again";

/// How many imports the window lists.
const SHOWN: usize = 10;

/// How often the open window reads the history again: an import ending,
/// here or on the node, shows within it.
const READ_EVERY: Duration = Duration::from_secs(2);

/// Reads the history from the library, newest first.
pub type Reader = Arc<dyn Fn() -> Result<Vec<Record>, String> + Send + Sync>;

/// A [`Reader`] of the history of the library behind `node`
/// (`import.history.list`).
pub fn reader_of(node: Arc<helios_inspect::client::Client>) -> Reader {
    Arc::new(move || {
        let mut listed = node
            .request("import.history.list", serde_json::json!({}))
            .map_err(|e| e.message)?;
        serde_json::from_value(listed["imports"].take()).map_err(|e| e.to_string())
    })
}

/// The window's part: the reader, and the records last read.
#[derive(Default)]
pub(super) struct History {
    reader: Option<Reader>,
    records: Vec<Record>,
    read_at: Option<Instant>,
}

/// How many folders the Sources column's History lists.
const RECENT_FOLDERS: usize = 8;

impl History {
    /// The folders imported from lately, newest first, each once. A
    /// source on a card is the card's: listed once, where it is mounted
    /// now among `mounted` (else where it was last).
    pub(super) fn recent_folders(&self, mounted: &[MountedCard]) -> Vec<std::path::PathBuf> {
        let mut out: Vec<std::path::PathBuf> = Vec::new();
        let mut places: Vec<Place> = Vec::new();
        for r in &self.records {
            if r.importer.is_some() || r.remote.is_some() {
                continue;
            }
            for s in &r.sources {
                // Files chosen one by one are listed by their folder.
                let (folder, place) = r.folder_of(s);
                let path = match place {
                    Some(place) => {
                        if places.contains(&place) {
                            continue;
                        }
                        let path = mounted
                            .iter()
                            .find(|m| m.id == place.volume.0)
                            .map_or_else(|| folder.clone(), |m| m.root.join(&place.rel_path));
                        places.push(place);
                        path
                    }
                    None => folder,
                };
                if !out.contains(&path) {
                    out.push(path);
                }
            }
            if out.len() >= RECENT_FOLDERS {
                break;
            }
        }
        out.truncate(RECENT_FOLDERS);
        out
    }

    /// When `folder` was last imported from (seconds since the epoch).
    /// On a card mounted now (among `mounted`), the card's imports count
    /// wherever it was mounted, and another card's at that path do not.
    pub(super) fn last_import_of(
        &self,
        folder: &std::path::Path,
        mounted: &[MountedCard],
    ) -> Option<u64> {
        let on_card = mounted.iter().find_map(|m| {
            let rel = folder.strip_prefix(&m.root).ok()?;
            Some((m.id.as_str(), rel))
        });
        self.records
            .iter()
            .find(|r| {
                r.error.is_none()
                    && r.sources.iter().any(|s| match (on_card, r.folder_of(s)) {
                        (Some((id, rel)), (_, Some(place))) => {
                            place.volume.0 == id && place.rel_path == rel
                        }
                        (Some(_), (from, None)) | (None, (from, _)) => from == folder,
                    })
            })
            .map(|r| r.when)
    }

    /// Reads the records again at the next pass (an import ended).
    pub(super) fn read_again(&mut self) {
        self.read_at = None;
    }

    /// Reads the records again when they are older than [`READ_EVERY`].
    pub(super) fn follow(&mut self) {
        let Some(reader) = &self.reader else { return };
        if self.read_at.is_some_and(|at| at.elapsed() < READ_EVERY) {
            return;
        }
        self.read_at = Some(Instant::now());
        // A history that cannot be read lists nothing; the commands say
        // why.
        self.records = reader().unwrap_or_default();
    }
}

/// The history's words, in the shell's language.
pub(super) struct Words {
    title: String,
    none: String,
    again: String,
    show: String,
}

impl Words {
    pub(super) fn new(t: &dyn Fn(Message) -> String) -> Self {
        Words {
            title: t(Message::new("gui-import-history-imports", "Imports")),
            none: t(Message::new("gui-import-history-none", "No import yet")),
            again: t(Message::new("gui-import-history-again", "Import again")),
            // The Library display's verb: the import sent to it.
            show: t(crate::send_to::label(crate::panel_registry::LIBRARY)
                .unwrap_or_else(|| Message::plain("Library"))),
        }
    }
}

/// A record's line: its source, when, and what came in.
fn line(r: &Record, t: &dyn Fn(Message) -> String) -> String {
    let when = chrono::DateTime::from_timestamp(i64::try_from(r.when).unwrap_or(0), 0)
        .map(|utc| {
            utc.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let what = if r.error.is_some() {
        t(Message::new("gui-import-history-failed", "failed"))
    } else {
        t(Message::new("gui-import-history-added", "{ $count } added").with("count", r.photos()))
    };
    format!("{} · {when} · {what}", r.source_label())
}

/// A record's details, on hover: who asked, every source, the counts.
fn details(r: &Record, t: &dyn Fn(Message) -> String) -> String {
    let mut out = Vec::new();
    if !r.origin.is_empty() {
        out.push(t(Message::new("gui-import-history-by", "By { $origin }")
            .with("origin", r.origin.clone())));
    }
    out.extend(r.sources.iter().map(|s| s.display().to_string()));
    if let Some(remote) = &r.remote {
        out.push(format!("{} ({})", remote.label, remote.connector));
    }
    if let Some(e) = &r.error {
        out.push(e.clone());
    } else {
        let c = &r.counts;
        out.push(t(Message::new(
            "gui-import-history-counts",
            "{ $added } added, { $located } located, { $unchanged } unchanged, { $skipped } skipped, { $failed } failed",
        )
        .with("added", c.added)
        .with("located", c.located)
        .with("unchanged", c.unchanged)
        .with("skipped", c.skipped + c.asked)
        .with("failed", c.failed)));
    }
    out.join("\n")
}

/// The history at the foot of the Sources column: the id of the import
/// asked to run again, if one was.
pub(super) fn history_ui(
    ui: &mut egui::Ui,
    history: &History,
    words: &Words,
    t: &dyn Fn(Message) -> String,
) -> Option<String> {
    history.reader.as_ref()?;
    let mut asked = None;
    // Under the Sources column's History panel, which names it.
    ui.muted(&words.title);
    if history.records.is_empty() {
        ui.muted(&words.none);
    }
    for r in history.records.iter().take(SHOWN) {
        let text = line(r, t);
        ui.horizontal(|ui| {
            let _ = ui.text_role(TextRole::Body, &text).tip(details(r, t));
            // An importer's import is run again from its menu entry, a
            // connector's from its source (listed or picked anew).
            if r.importer.is_none() && r.remote.is_none() {
                let button = helios_ui::row_action(ui, Action::Secondary, &words.again);
                // Each row's button says which import it runs again.
                a11y::name(&button, Role::Button, &format!("{}: {text}", words.again));
                if button.tip(&words.again).clicked() {
                    asked = Some(r.id.clone());
                }
            }
            // Its photos, sent to the nearest Library as its import
            // session (`send.to`).
            if r.error.is_none() {
                let button = helios_ui::row_action(ui, Action::Secondary, &words.show);
                a11y::name(&button, Role::Button, &format!("{}: {text}", words.show));
                if button.tip(&words.show).clicked() {
                    crate::dialogs::request(
                        ui.ctx(),
                        crate::dialogs::Request::Run(
                            crate::send_to::COMMAND.into(),
                            crate::send_to::args(
                                crate::panel_registry::LIBRARY,
                                crate::send_to::import(&r.id),
                            ),
                            Origin::User,
                        ),
                    );
                }
            }
        });
    }
    asked
}

impl Shell {
    /// Where the import window and the history's commands read the
    /// library's import history.
    pub fn set_import_history(&mut self, reader: Reader) {
        self.focus.imports.borrow_mut().sessions.reader = Some(reader.clone());
        {
            let mut w = self.import.get_mut();
            w.history.reader = Some(reader);
            w.history.read_at = None;
        }
        // The Library's import sessions, read once the library opens;
        // then on events only (`shell::library_imports`).
        self.read_import_sessions();
    }

    pub(super) fn history_reader(&self) -> Result<Reader, String> {
        self.import
            .get()
            .history
            .reader
            .clone()
            .ok_or_else(|| "no library open: it keeps the import history".to_string())
    }

    /// `import.history.list`: the records, newest first (`limit`).
    pub(super) fn import_history_list(&self, args: &Value) -> Result<Value, String> {
        let mut records = self.history_reader()?()?;
        if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
            records.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        }
        Ok(json!({ "imports": records }))
    }

    /// `import.history.again`: the import `id` queued again with its
    /// sources and choices, as `origin`.
    pub(super) fn import_again(&mut self, args: &Value, origin: &Origin) -> Result<Value, String> {
        self.can_import()?;
        let id = args
            .get("id")
            .and_then(Value::as_str)
            .ok_or("`id` is missing: an import of `import.history.list`")?;
        let record = self.history_reader()?()?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| format!("no import `{id}` in the history"))?;
        let mut params = record.params()?;
        // A card's source is read where the card is mounted now.
        let mounted = self.import.get().sources.mounted.clone();
        let paths: Vec<std::path::PathBuf> = record
            .sources
            .iter()
            .map(|s| {
                record
                    .place_of(s)
                    .and_then(|place| {
                        mounted
                            .iter()
                            .find(|m| m.id == place.volume.0)
                            .map(|m| m.root.join(&place.rel_path))
                    })
                    .unwrap_or_else(|| s.clone())
            })
            .collect();
        params["paths"] = json!(paths);
        let who = crate::persist::who(origin);
        params["origin"] = json!(who);
        // The window lists the new record once it is written.
        self.import.get_mut().history.read_at = None;
        // The person's goes to the node, answered with its promise.
        if self.core.activity.has_node() && who == crate::persist::WHO {
            return self.import_by_rule(params);
        }
        self.core.imports.push(params.clone());
        Ok(json!({ "queued": params }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_the_source_and_what_came_in() {
        let t = |m: Message| m.english;
        let r = Record {
            sources: vec!["/media/EOS_DIGITAL".into(), "/photos/b".into()],
            counts: helios_library::import_history::Counts {
                added: 3,
                located: 1,
                ..Default::default()
            },
            origin: "agent:tester".into(),
            ..Record::default()
        };
        assert!(line(&r, &t).starts_with("EOS_DIGITAL (+1) · "));
        assert!(details(&r, &t).contains("/photos/b"));
    }

    #[test]
    fn a_connector_import_says_its_source_and_connector() {
        let t = |m: Message| m.english;
        let r = Record {
            remote: Some(helios_library::import_history::Remote {
                connector: "google-photos".into(),
                id: "me".into(),
                label: "Google Photos".into(),
            }),
            ..Record::default()
        };
        assert!(line(&r, &t).starts_with("Google Photos · "));
        assert!(details(&r, &t).contains("Google Photos (google-photos)"));
    }
}
