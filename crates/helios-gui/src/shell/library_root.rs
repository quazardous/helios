//! "Where is your library?": the desktop's library root, chosen
//! explicitly (`crate::platform::resolve_library`). A launch that finds
//! no library (no `--library-root`, no `HELIOS_LIBRARY_ROOT`, no root
//! remembered, no library in the data directory used before the choice)
//! opens this page first, as a focus screen, before the first-run setup:
//! create a new library (a folder, a suggested place, the room left on
//! its disk) or open an existing one (checked as a Helios root). "Switch
//! library…" (the Library menu, [`SWITCH`]) opens the same page.
//!
//! The library is opened before the shell exists (its node starts while
//! the window opens), so the choice does not open it in place: the
//! finish ([`CHOOSE`]) remembers the root (the pointer file,
//! `crate::platform::remember_root`) and Helios starts again on it.
//!
//! A root that had a library which has gone (a disk unplugged, a share
//! offline: `crate::platform::root_unreachable`) is never replaced by a
//! new, empty library: the same kit's other page, "Your library is not
//! reachable" ([`UNREACHABLE_WIZARD`]), opens first instead, with the
//! folder and the reason. Try again ([`RETRY`], also run on its own every
//! few seconds) starts Helios on it once it is back; Locate opens it from
//! its new place; Create makes a new library, said to start empty.
//!
//! Built with the Settings app's wizard kit (egui-pop's `admin::wizard`),
//! like the first-run setup.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_pop::api::admin::ADMIN;
use egui_pop::api::admin::model::hooks::{Hook, Problem};
use egui_pop::api::admin::model::{Action, Callout, Field, FieldKind, Status, Tone, Wizard};
use helios_core::Message;
use serde_json::{Value, Value as Json, json};

use super::Shell;
use crate::platform::{Unreachable, UnreachableLibrary};

/// The wizard's id in the Settings app's manifest.
pub const WIZARD: &str = "helios.library.where";

/// "Switch library…": the page again, to open or create another library.
pub const SWITCH: &str = "helios.library.switch";

/// The page's finish: `mode` (`new` or `open`) and `path`; the root
/// remembered, then Helios starts again on it.
pub const CHOOSE: &str = "helios.library.choose";

/// The `validate` hook of the folder field: the room left for a new
/// library, a folder that is not a library to open.
pub const CHECK: &str = "helios.library.where.check";

/// "Your library is not reachable": the root named had a library that
/// cannot be reached.
pub const UNREACHABLE_WIZARD: &str = "helios.library.unreachable";

/// Try again: the unreachable root checked again; back, Helios starts
/// again on it.
pub const RETRY: &str = "helios.library.retry";

/// The unreachable root and why, as the page shows them (read-only).
pub const STATE: &str = "helios.library.unreachable.state";

/// How often the page checks the unreachable root on its own.
pub const RETRY_EVERY: Duration = Duration::from_secs(3);

/// The draft keys.
pub const MODE: &str = "mode";
pub const PATH: &str = "path";

/// How Helios starts again ([`LibraryRootHost::restart`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartOn {
    /// As it was launched (Try again: the same root, back).
    Same,
    /// On the root remembered, without the `--library-root` or
    /// `HELIOS_LIBRARY_ROOT` it was launched with (a root chosen).
    Remembered,
}

/// What the desktop gives the page: where the root is remembered, and
/// how Helios starts again.
#[derive(Clone)]
pub struct LibraryRootHost {
    /// Helios's config directory, which holds the pointer file.
    pub config: PathBuf,
    /// Starts Helios again once its window closes.
    pub restart: Arc<dyn Fn(RestartOn) + Send + Sync>,
}

/// The page's state in the shell.
#[derive(Default)]
pub(crate) struct LibraryRootState {
    pub(super) host: Option<LibraryRootHost>,
    /// No library was found: the page opens first.
    pub(super) ask: bool,
    pub(super) asked: bool,
    /// The root named that cannot be reached: "Your library is not
    /// reachable" opens instead.
    pub(super) unreachable: Option<UnreachableLibrary>,
    /// When it was last checked ([`RETRY_EVERY`]).
    pub(super) checked: Option<Instant>,
    /// A restart was asked: nothing more is checked.
    pub(super) restarting: bool,
    /// The folder of other files the launch named: "Where is your
    /// library?" opens on it, its reason under the folder.
    pub(super) foreign: Option<PathBuf>,
}

/// The page: one step, the two choices and the folder.
pub fn wizard(t: &dyn Fn(Message) -> String) -> Wizard {
    Wizard::new(
        WIZARD,
        &t(Message::new("gui-library-where", "Where is your library?")),
        CHOOSE,
    )
    .description(&t(Message::new(
        "gui-library-where-about",
        "The library folder holds Helios's catalogue, previews and settings for your photos.",
    )))
    .step(
        "where",
        &t(Message::new("gui-library-where-step", "Library")),
        |s| {
            s.field(
                Field::draft(
                    WIZARD,
                    MODE,
                    &t(Message::new("gui-library-where-mode", "Library")),
                    FieldKind::Choice,
                )
                .choice(
                    json!("new"),
                    &t(Message::new(
                        "gui-library-where-new",
                        "Create a new library",
                    )),
                )
                .choice(
                    json!("open"),
                    &t(Message::new(
                        "gui-library-where-open",
                        "Open an existing library",
                    )),
                )
                .default_value(json!("new"))
                .required(),
            );
            s.field(
                Field::draft(
                    WIZARD,
                    PATH,
                    &t(Message::new("gui-library-where-folder", "Folder")),
                    FieldKind::Path,
                )
                .open_folder()
                .dialog_title(&t(Message::new(
                    "gui-library-where-choose",
                    "Choose the library's folder",
                )))
                .dialog_purpose("helios.library.root")
                .validate(CHECK)
                .required(),
            );
        },
    )
    .args(json!({ MODE: format!("${{{MODE}}}"), PATH: format!("${{{PATH}}}") }))
    .no_summary()
    .verb(&t(Message::new("gui-library-where-verb", "Continue")))
}

/// "Your library is not reachable": the folder and why, Try again, then
/// Locate (a folder holding a library) or Create (said to start empty).
pub fn unreachable_wizard(t: &dyn Fn(Message) -> String) -> Wizard {
    Wizard::new(
        UNREACHABLE_WIZARD,
        &t(Message::new(
            "gui-library-unreachable",
            "Your library is not reachable",
        )),
        CHOOSE,
    )
    .description(&t(Message::new(
        "gui-library-unreachable-about",
        "Helios does not start an empty library in its place: plug its disk in, or say where it is now.",
    )))
    .step(
        "unreachable",
        &t(Message::new("gui-library-where-step", "Library")),
        |s| {
            s.status(Status::command(
                "unreachableFolder",
                &t(Message::new("gui-library-where-folder", "Folder")),
                STATE,
                "/folder",
            ));
            s.status(Status::command(
                "unreachableWhy",
                &t(Message::new("gui-library-unreachable-why", "Why")),
                STATE,
                "/reason",
            ));
            s.action(
                Action::command(RETRY)
                    .title(&t(Message::new("gui-library-unreachable-retry", "Try again")))
                    .primary(),
            );
            s.field(
                Field::draft(
                    UNREACHABLE_WIZARD,
                    MODE,
                    &t(Message::new("gui-library-unreachable-or", "Or")),
                    FieldKind::Choice,
                )
                .choice(
                    json!("open"),
                    &t(Message::new(
                        "gui-library-unreachable-locate",
                        "Locate the library…",
                    )),
                )
                .choice(
                    json!("new"),
                    &t(Message::new(
                        "gui-library-unreachable-new",
                        "Create a new library…",
                    )),
                )
                .default_value(json!("open"))
                .required(),
            );
            s.field(
                Field::draft(
                    UNREACHABLE_WIZARD,
                    PATH,
                    &t(Message::new("gui-library-where-folder", "Folder")),
                    FieldKind::Path,
                )
                .open_folder()
                .dialog_title(&t(Message::new(
                    "gui-library-where-choose",
                    "Choose the library's folder",
                )))
                .dialog_purpose("helios.library.root")
                .validate(CHECK)
                .required(),
            );
            let mut empty = Callout::new(
                "unreachableNewIsEmpty",
                Tone::Warning,
                &t(Message::new(
                    "gui-library-unreachable-new-empty",
                    "A new library starts empty: the photos, albums and edits of the missing one are not in it.",
                )),
            );
            empty.meta.when = Some(format!("form.{MODE} == 'new'"));
            s.callout(empty);
        },
    )
    .args(json!({ MODE: format!("${{{MODE}}}"), PATH: format!("${{{PATH}}}") }))
    .no_summary()
    .verb(&t(Message::new("gui-library-where-verb", "Continue")))
}

/// Why a folder of other files gets no new library.
pub fn foreign_reason() -> Message {
    // The words of `platform::FOREIGN_FOLDER`, written out for the
    // catalogue's extractor.
    Message::new(
        "gui-library-where-foreign",
        "This folder holds other files, not a Helios library: choose an empty folder or an existing library.",
    )
}

/// The plain reason a root cannot be reached.
pub fn reason(why: Unreachable) -> Message {
    match why {
        Unreachable::Missing => Message::new(
            "gui-library-unreachable-missing",
            "The folder is missing; was a disk unplugged?",
        ),
        Unreachable::NoLibrary => Message::new(
            "gui-library-unreachable-empty",
            "The folder is there but its library is not; is its disk mounted?",
        ),
    }
}

/// The nearest folder that exists at or above `dir`.
fn existing_ancestor(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|p| p.is_dir())
}

/// The room left on the disk that would hold `dir`, in bytes.
pub fn room_left(dir: &Path) -> Option<u64> {
    existing_ancestor(dir).and_then(helios_storage::detect::free_space)
}

/// What is wrong with `path` for `mode`, or the room left for a new one.
pub fn check(mode: &str, path: &Path) -> Result<Option<u64>, String> {
    if !path.is_absolute() {
        return Err(format!("{}: give a full path", path.display()));
    }
    if mode == "open" {
        return crate::platform::check_existing_root(path).map(|()| None);
    }
    if crate::platform::is_library_root(path) {
        return Err(format!(
            "{} already holds a library: open it instead",
            path.display()
        ));
    }
    if crate::platform::is_foreign_folder(path) {
        return Err(crate::platform::FOREIGN_FOLDER.to_owned());
    }
    Ok(room_left(path))
}

/// The [`CHECK`] hook: the folder's problem said in the field (danger),
/// or the room left for a new library (information).
pub fn check_hook(t: impl Fn(Message) -> String + Send + Sync + 'static) -> Hook {
    Hook::Validate(Box::new(move |values| {
        let Some(path) = values
            .get(PATH)
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Vec::new();
        };
        let mode = values.get(MODE).and_then(Json::as_str).unwrap_or("new");
        let (tone, message) = match check(mode, Path::new(path)) {
            Err(e) if e == crate::platform::FOREIGN_FOLDER => (Tone::Danger, t(foreign_reason())),
            Err(e) => (Tone::Danger, e),
            Ok(Some(bytes)) => (
                Tone::Info,
                t(
                    Message::new("gui-library-where-room", "{ $room } free on this disk")
                        .with("room", helios_storage::capacity_text(bytes)),
                ),
            ),
            Ok(None) => return Vec::new(),
        };
        vec![Problem {
            field: PATH.to_owned(),
            tone,
            message,
        }]
    }))
}

impl Shell {
    /// Hands the shell the desktop's library root keeper; `ask`: no
    /// library was found, the page opens first.
    pub fn set_library_root(&mut self, host: LibraryRootHost, ask: bool) {
        self.core.library_root.host = Some(host);
        self.core.library_root.ask = ask;
        self.core.library_root.asked = false;
    }

    /// The root named cannot be reached: "Your library is not reachable"
    /// opens first, and the root is checked again every [`RETRY_EVERY`].
    pub fn set_library_unreachable(&mut self, unreachable: UnreachableLibrary) {
        let state = &mut self.core.library_root;
        state.unreachable = Some(unreachable);
        state.checked = Some(Instant::now());
        state.restarting = false;
        state.ask = true;
        state.asked = false;
    }

    /// `--library-root` or `HELIOS_LIBRARY_ROOT` named a folder of other
    /// files: "Where is your library?" opens first, on that folder, with
    /// why no library is made in it.
    pub fn set_library_foreign(&mut self, root: PathBuf) {
        let state = &mut self.core.library_root;
        state.foreign = Some(root);
        state.ask = true;
        state.asked = false;
    }

    /// The root that cannot be reached, while the page waits.
    pub fn library_unreachable(&self) -> Option<&UnreachableLibrary> {
        self.core.library_root.unreachable.as_ref()
    }

    /// Opens "Your library is not reachable" on the main window, as a
    /// focus screen: Locate offered first, on the folder that is gone.
    pub(super) fn library_unreachable_open(&mut self) -> Result<Value, String> {
        let root = self
            .core
            .library_root
            .unreachable
            .as_ref()
            .map(|u| u.root.display().to_string())
            .ok_or("no library is unreachable")?;
        let app = self.core.app.handle().clone();
        let admin = app.service(&ADMIN).ok_or("no Settings app")?;
        let values: egui_pop::api::admin::model::hooks::Values = [
            (MODE.to_owned(), json!("open")),
            (PATH.to_owned(), json!(root)),
        ]
        .into();
        admin.open_focus_wizard(&app, UNREACHABLE_WIZARD, None, values)?;
        Ok(json!({ "opened": true }))
    }

    /// [`STATE`]: the folder and why, toned as the page's statuses read
    /// them.
    pub(super) fn library_unreachable_state(&self) -> Result<Value, String> {
        let u = self
            .core
            .library_root
            .unreachable
            .as_ref()
            .ok_or("no library is unreachable")?;
        Ok(json!({
            "root": u.root,
            "origin": format!("{:?}", u.origin),
            "folder": { "text": u.root.display().to_string(), "tone": "danger" },
            "reason": { "text": self.text(reason(u.why)), "tone": "danger" },
        }))
    }

    /// [`RETRY`]: the root checked again. Back (its library there):
    /// Helios starts again on it, launched as it was. Else why, again.
    pub(super) fn library_retry(&mut self) -> Result<Value, String> {
        let state = &mut self.core.library_root;
        state.checked = Some(Instant::now());
        let (Some(u), Some(host)) = (state.unreachable.as_mut(), state.host.clone()) else {
            return Err("no library is unreachable".into());
        };
        if state.restarting {
            return Ok(json!({ "reachable": true, "restarting": true }));
        }
        if crate::platform::is_library_root(&u.root) {
            log::info!(
                target: "helios",
                "library reachable again: {}; Helios starts again on it",
                u.root.display()
            );
            state.restarting = true;
            state.ask = false;
            (host.restart)(RestartOn::Same);
            return Ok(json!({ "reachable": true, "restarting": true }));
        }
        u.why = if u.root.is_dir() {
            Unreachable::NoLibrary
        } else {
            Unreachable::Missing
        };
        Ok(json!({ "reachable": false, "why": format!("{:?}", u.why) }))
    }

    /// The page is waiting for a choice before Helios has a library.
    pub fn library_root_asked(&self) -> bool {
        self.core.library_root.ask
    }

    /// Opens the page on the main window, as a focus screen.
    pub(super) fn library_root_open(&mut self) -> Result<Value, String> {
        let app = self.core.app.handle().clone();
        let admin = app.service(&ADMIN).ok_or("no Settings app")?;
        // The folder of other files the launch named, its reason under
        // it; else the suggested place.
        let suggested = match &self.core.library_root.foreign {
            Some(p) => p.display().to_string(),
            None => crate::platform::suggested_root_with(|n| std::env::var(n).ok())
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        };
        let values: egui_pop::api::admin::model::hooks::Values = [
            (MODE.to_owned(), json!("new")),
            (PATH.to_owned(), json!(suggested)),
        ]
        .into();
        admin.open_focus_wizard(&app, WIZARD, None, values)?;
        Ok(json!({ "opened": true }))
    }

    /// [`CHOOSE`]: `mode` (`new`: the folder made, empty or missing;
    /// `open`: a Helios root) and `path`; the root remembered, then
    /// Helios starts again on it.
    pub(super) fn library_root_choose(&mut self, args: &Value) -> Result<Value, String> {
        let host = self
            .core
            .library_root
            .host
            .clone()
            .ok_or("the library root cannot be changed here")?;
        let path = args[PATH]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .ok_or("`path`: the library's folder")?;
        let dir = PathBuf::from(path);
        let mode = args[MODE].as_str().unwrap_or("new");
        // A new library there: whatever was recorded there is gone by the
        // person's choice. An existing one: recorded, so an empty mount
        // point there later is not taken for a new place.
        let done = match mode {
            "new" => crate::platform::prepare_new_root(&dir)
                .and_then(|()| crate::platform::forget_root(&host.config, &dir)),
            "open" => crate::platform::check_existing_root(&dir)
                .and_then(|()| crate::platform::record_root(&host.config, &dir)),
            other => Err(format!("`mode`: new or open, not `{other}`")),
        }
        .and_then(|()| crate::platform::remember_root(&host.config, &dir));
        if let Err(e) = done {
            self.notify(crate::dialogs::Level::Error, Message::plain(e.clone()));
            return Err(e);
        }
        log::info!(
            target: "helios",
            "library root chosen ({mode}): {}; Helios starts again on it",
            dir.display()
        );
        self.core.library_root.ask = false;
        self.core.library_root.restarting = true;
        (host.restart)(RestartOn::Remembered);
        Ok(json!({ "root": dir, "mode": mode, "restarting": true }))
    }

    /// Each frame: the page opened first when no library was found, or
    /// "Your library is not reachable" when the root named has gone; that
    /// root checked again every [`RETRY_EVERY`].
    pub(super) fn library_root_tick(&mut self) {
        let state = &mut self.core.library_root;
        if state.host.is_none() || state.restarting {
            return;
        }
        if state.unreachable.is_some()
            && state.checked.is_none_or(|t| t.elapsed() >= RETRY_EVERY)
            && let Err(e) = self.library_retry()
        {
            log::warn!("library root: {e}");
        }
        let state = &mut self.core.library_root;
        if !state.ask || state.asked || state.restarting {
            return;
        }
        state.asked = true;
        let opened = if let Some(u) = &state.unreachable {
            log::warn!(
                target: "helios",
                "library not reachable ({:?}, from {:?}): {}; nothing is made in its place",
                u.why,
                u.origin,
                u.root.display()
            );
            self.library_unreachable_open()
        } else {
            log::info!(target: "helios", "no library found: \"Where is your library?\" opens first");
            self.library_root_open()
        };
        if let Err(e) = opened {
            log::warn!("library root: {e}");
        }
    }
}
