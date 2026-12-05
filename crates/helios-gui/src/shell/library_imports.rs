//! The Library's import sessions (`docs/design/library.md`, the Imports
//! section): every import of the import history
//! (`helios_library::import_history`) is a virtual collection of the
//! photos it brought in, nothing copied or moved.
//!
//! - **Listed** in the Library's Imports section, newest first, read
//!   through the node (`import.history.list`, the history reader the
//!   import window uses), when the library opens
//!   ([`Shell::set_import_history`]) and again on events only: an import
//!   of this desktop ends (`import.ended`'s `library.import-session`), or
//!   any client's import is recorded (`library.changed`'s
//!   `library.imports`, on the node's `helios.library.imported`). An idle pass
//!   reads nothing.
//! - **Shown** by [`IMPORT_SESSION_COMMAND`] (`id`; `select`; `view`):
//!   a Library display scoped to the session's `import:` term, with the
//!   other filters; the History entries of the import window send it to
//!   the nearest Library ("Show in Library", `send.to`, which runs
//!   [`SHOW_COMMAND`] with `import`).
//! - **After an import** the user started, with [`SHOW_IMPORT_SETTING`]
//!   on (the default), the Library shows its session, its photos
//!   selected; never for automatic imports, nor while the user edits a
//!   photo, when the import's notice offers it instead.
//! - **A set of photos** by [`SHOW_COMMAND`] (`ids`; `view`): a Library
//!   display on exactly those, all selected (a job's photos: the
//!   Activity's "Show in Library", through `send.to`); with `import`, an
//!   import's session, its photos selected. Neither switches a place:
//!   `send.to` brings the Library that shows them forward.
//! - **Run Workshop…** ([`RUN_WORKSHOP_COMMAND`]): `workshop.run` on the
//!   Library's selection, whatever it comes from.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::PoisonError;

use egui_pop::api::app::AppHandle;
use helios_core::Message;
use helios_library::import_history::Record;
use helios_shell::commands::Origin;
use serde_json::{Value, json};

use super::Shell;
use crate::library::{IMPORT_SESSION_COMMAND, ImportSession, RUN_WORKSHOP_COMMAND, SHOW_COMMAND};

/// The setting: after an import the user started, the Library shows its
/// session with its photos selected (on by default).
pub const SHOW_IMPORT_SETTING: &str = "import.show_in_library";

/// The commands, with their titles (category Library).
pub(super) const COMMANDS: &[(&str, &str)] = &[
    (
        IMPORT_SESSION_COMMAND,
        "Show an import session in the Library (`id`: an import of `import.history.list`; null: the whole library; `view`: the display, main or a Library view's id, else the one in use), its photos all selected with `select: true`; it works with the other filters, nothing is copied or moved. Without `id`, says the session shown",
    ),
    (
        SHOW_COMMAND,
        "Show exactly these photos in the Library (`ids`: image ids, e.g. a job's), the filter cleared and all of them selected; the next filter set shows by it again; or with `import` an import's session, its photos selected (`view`: the display, main or a Library view's id, else the one in use). Without `ids`, says how many the set shown holds",
    ),
];

/// The command running a workshop on the selection, with its title
/// (refused with the switch's key while the workshops are off).
pub(super) const RUN_WORKSHOP: (&str, &str) = (RUN_WORKSHOP_COMMAND, "Run Workshop on Selection…");

/// What the shell keeps of the sessions.
#[derive(Default)]
pub(super) struct Sessions {
    /// Where they are read (the library's import history), once a
    /// library is open.
    pub(super) reader: Option<super::import_history::Reader>,
}

/// Reads the sessions again through `imports`' reader, into the
/// Library's Imports section; nothing without a library. A history that
/// cannot be read lists nothing.
fn read_sessions(
    imports: &RefCell<super::import::Imports>,
    library: &RefCell<crate::library::Library>,
) {
    let Some(reader) = imports.borrow().sessions.reader.clone() else {
        return;
    };
    let sessions = reader().map(|r| sessions_of(&r)).unwrap_or_default();
    match library.try_borrow_mut() {
        Ok(mut library) => library.set_imports(sessions),
        Err(_) => log::warn!(
            target: "helios",
            "{}: the Library is busy, its import sessions not read again",
            crate::library_changed::IMPORTS
        ),
    }
}

/// The sessions of the history's records, newest first: those that
/// brought photos in or could not start are left out.
pub fn sessions_of(records: &[Record]) -> Vec<ImportSession> {
    records
        .iter()
        .filter(|r| r.error.is_none())
        .map(|r| ImportSession {
            id: r.id.clone(),
            when: r.when,
            source: r.source_label(),
            // Photos, as the Library counts them: a RAW+JPEG pair is one.
            count: r.photos(),
        })
        .collect()
}

impl Shell {
    /// Runs one of [`COMMANDS`] or [`RUN_WORKSHOP`].
    pub(super) fn library_imports_command(
        &mut self,
        id: &str,
        args: &Value,
        origin: &Origin,
    ) -> Result<Value, String> {
        match id {
            IMPORT_SESSION_COMMAND => self.show_import_session(args),
            SHOW_COMMAND => self.show_photos(args),
            RUN_WORKSHOP_COMMAND => {
                // Whatever the selection comes from.
                self.workshop_command("workshop.run", &json!({ "set": "selection" }), origin)
            }
            other => Err(format!("no library command `{other}`")),
        }
    }

    /// `library.show`: a Library display (`view`, else the one in use) on
    /// exactly the photos `ids`, all selected; with `import`, on that
    /// import's session, its photos selected. Answers how many it shows.
    /// It switches no place: `send.to` brings that display forward.
    fn show_photos(&mut self, args: &Value) -> Result<Value, String> {
        let focused = self.focus.library.borrow().focused_gallery().to_string();
        let gallery = crate::library_views::gallery_arg(self.core.app.handle(), args, &focused)?;
        if let Some(import) = args.get("import") {
            let id = import
                .as_str()
                .filter(|i| !i.is_empty())
                .ok_or_else(|| format!("`import`: {import} is not an import of the history"))?;
            let mut lib = self.focus.library.borrow_mut();
            lib.with_gallery(&gallery, |lib| {
                lib.show_import(Some(id), true);
                lib.record_filter();
            });
            return Ok(json!({ "import": id, "view": gallery }));
        }
        if let Some(ids) = args.get("ids") {
            let ids: Vec<String> = ids
                .as_array()
                .ok_or_else(|| format!("`ids`: {ids} is not a list of image ids"))?
                .iter()
                .map(|id| {
                    id.as_str()
                        .map(String::from)
                        .ok_or_else(|| format!("`ids`: {id} is not an image id"))
                })
                .collect::<Result<_, _>>()?;
            let mut lib = self.focus.library.borrow_mut();
            lib.with_gallery(&gallery, |lib| lib.show_ids(&ids));
        }
        let mut lib = self.focus.library.borrow_mut();
        let (set, shown) = lib.with_gallery(&gallery, |lib| (lib.shown_set(), lib.shown().len()));
        Ok(json!({ "set": set, "shown": shown, "view": gallery }))
    }

    /// `library.importSession`: a Library display (`view`, else the one in
    /// use) scoped to the import session `id` (null: none), its photos
    /// selected with `select`; answers the session shown.
    fn show_import_session(&mut self, args: &Value) -> Result<Value, String> {
        let focused = self.focus.library.borrow().focused_gallery().to_string();
        let gallery = crate::library_views::gallery_arg(self.core.app.handle(), args, &focused)?;
        let mut lib = self.focus.library.borrow_mut();
        lib.with_gallery(&gallery, |lib| show_import_session(lib, args))
    }

    /// Whether the Library shows the session of an import the user
    /// started, once it ends ([`SHOW_IMPORT_SETTING`], on by default).
    pub fn shows_imports_in_library(&self) -> bool {
        shows_imports_in_library(self.core.app.handle())
    }

    /// The Library's import sessions read now (the library opened).
    pub(super) fn read_import_sessions(&self) {
        read_sessions(&self.focus.imports, &self.focus.library);
    }

    /// `library.imports`, the shell's listener of `library.changed`: an
    /// import recorded in the history (any client's, the node's
    /// `helios.library.imported`), the sessions are read again, in the pass
    /// that says it.
    pub(super) fn listen_import_sessions(&self) -> Result<(), String> {
        let (imports, library) = (self.focus.imports.clone(), self.focus.library.clone());
        crate::library_changed::listen_changed(
            &*self.core.app.handle().bus(),
            crate::library_changed::IMPORTS,
            move |_| read_sessions(&imports, &library),
        )
    }

    /// `library.import-session`, the shell's listener of the import's
    /// points: an import ended, the sessions are read again; one the
    /// user started is shown in the Library, or offered while the user
    /// edits a photo. Whether its photos are to be selected goes to
    /// `select` (read by `library.select-imported`).
    pub(super) fn listen_import_session(&self) -> Result<(), String> {
        let ended = SessionEnded {
            imports: self.focus.imports.clone(),
            library: self.focus.library.clone(),
            teller: self.teller(),
        };
        crate::import_end::listen_local(
            &*self.core.app.handle().bus(),
            crate::import_end::SESSION,
            move |end, r| r.select = ended.heard(&end.request, &end.line()),
        )
    }

    /// An import the user started here was handed to the node: its
    /// request, as the end line names it.
    pub(super) fn user_import_started(&mut self, request: Value) {
        self.focus.imports.borrow_mut().started.push(request);
    }
}

/// `library.importSession` on `library`'s gallery in force: scoped to
/// the import session `id` (null: none), its photos selected with
/// `select`; answers the session shown. No place switches.
fn show_import_session(
    library: &mut crate::library::Library,
    args: &Value,
) -> Result<Value, String> {
    if let Some(id) = args.get("id") {
        let id = match id {
            Value::Null => None,
            Value::String(id) if !id.is_empty() => Some(id.clone()),
            other => return Err(format!("`id`: {other} is not an import of the history")),
        };
        let select = args["select"].as_bool().unwrap_or(false);
        library.show_import(id.as_deref(), select);
        library.record_filter();
    }
    Ok(json!({ "id": library.import_session() }))
}

/// Whether the Library shows the session of an import the user started,
/// once it ends ([`SHOW_IMPORT_SETTING`], on by default).
fn shows_imports_in_library(app: &AppHandle) -> bool {
    let store = app.store();
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    store
        .get(&format!("settings/{SHOW_IMPORT_SETTING}"))
        .and_then(|e| e.value.as_bool())
        .unwrap_or(true)
}

/// What `library.import-session` holds of the shell.
struct SessionEnded {
    imports: Rc<RefCell<super::import::Imports>>,
    library: Rc<RefCell<crate::library::Library>>,
    teller: super::said::Teller,
}

impl SessionEnded {
    /// An import ended (its request, as asked, and its end line): the
    /// sessions are read again; one the user started is shown in the
    /// Library, or offered while the user edits a photo. Whether its
    /// photos are to be selected.
    fn heard(&self, request: &Value, line: &Value) -> bool {
        // Its session listed at once.
        read_sessions(&self.imports, &self.library);
        let started_here = {
            let mut imports = self.imports.borrow_mut();
            let started = &mut imports.started;
            match started.iter().position(|r| r == request) {
                Some(at) => {
                    started.remove(at);
                    true
                }
                None => false,
            }
        };
        let app = &self.teller.app;
        let by_user = started_here || request["origin"] == crate::persist::WHO;
        if !by_user || !shows_imports_in_library(app) || line.get("ended").is_none() {
            return false;
        }
        let Some(history) = line["ended"]["history"].as_str().map(String::from) else {
            // No session to show: its photos are selected all the same.
            return true;
        };
        if crate::contexts::darkroom(app).is_some() {
            self.offer(&history);
            return false;
        }
        // Shown in the display in use, where the user started it; no
        // place switches.
        let shown = match self.library.try_borrow_mut() {
            Ok(mut lib) => show_import_session(&mut lib, &json!({ "id": history, "select": true })),
            Err(_) => Err("the Library is busy".to_string()),
        };
        if let Err(e) = shown {
            self.teller.notify(
                crate::notices::Source::User,
                crate::dialogs::Level::Warning,
                Message::from(format!("{IMPORT_SESSION_COMMAND}: {e}")),
            );
        }
        true
    }

    /// While the user edits a photo: a notice offering the import's
    /// session, sent to the nearest Library ("Show in Library", the
    /// Library display's verb, `send.to`).
    fn offer(&self, history: &str) {
        let message = Message::new(
            "gui-import-session-ended",
            "The import ended: its photos are in the Library",
        );
        let label = self.teller.text(
            crate::send_to::label(crate::panel_registry::LIBRARY)
                .unwrap_or_else(|| Message::plain("Library")),
        );
        let text = self.teller.text(message.clone());
        // The user's own import: its photos, this session's, a toast away.
        let notice = crate::notices::from(
            egui_pop::model::notice::Notice::success(text.clone()),
            &crate::notices::Source::User,
        )
        .subject(format!("import:{history}"))
        .action_with(
            crate::send_to::COMMAND,
            label.clone(),
            crate::send_to::args(
                crate::panel_registry::LIBRARY,
                crate::send_to::import(history),
            ),
        );
        self.teller.report(
            crate::dialogs::Level::Info,
            (text, message.key),
            notice,
            Some((label, IMPORT_SESSION_COMMAND.to_string())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_counts_its_photos_and_a_failed_import_is_none() {
        let ok = Record {
            id: "a".into(),
            when: 10,
            sources: vec!["/media/EOS_DIGITAL".into()],
            counts: helios_library::import_history::Counts {
                added: 3,
                located: 1,
                ..Default::default()
            },
            ..Record::default()
        };
        let failed = Record {
            id: "b".into(),
            error: Some("gone".into()),
            ..Record::default()
        };
        let sessions = sessions_of(&[ok, failed]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].count, 4);
        assert_eq!(sessions[0].source, "EOS_DIGITAL");
        assert!(sessions[0].line().ends_with(" · EOS_DIGITAL · 4"));
    }

    /// A card of two RAW+JPEG pairs, a lone raw and a lone JPEG, its files
    /// handed one by one: one session of four photos named by the card,
    /// whether the listing kept its photos or left them out.
    #[test]
    fn a_session_counts_a_pair_once_and_is_named_by_the_card() {
        let dcim = std::path::Path::new("/tmp/journey/card/DCIM/100HELIO");
        let mut r = Record {
            id: "a".into(),
            when: 10,
            sources: [
                "IMG_0001.JPG",
                "IMG_0001.NEF",
                "IMG_0002.JPG",
                "IMG_0002.PEF",
                "IMG_0003.RW2",
                "IMG_0004.JPG",
            ]
            .iter()
            .map(|n| dcim.join(n))
            .collect(),
            counts: helios_library::import_history::Counts {
                files: 6,
                added: 6,
                paired: 2,
                ..Default::default()
            },
            ..Record::default()
        };
        let sessions = sessions_of(std::slice::from_ref(&r));
        assert_eq!(
            (sessions[0].count, sessions[0].source.as_str()),
            (4, "card")
        );
        assert!(
            sessions[0].line().ends_with(" · card · 4"),
            "{}",
            sessions[0].line()
        );
        r.images = vec!["1".into(), "2".into(), "3".into(), "4".into()];
        assert_eq!(sessions_of(&[r])[0].count, 4);
    }
}
