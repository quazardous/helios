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
//! Built with the Settings app's wizard kit (egui-pop's `admin::wizard`),
//! like the first-run setup.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui_pop::api::admin::ADMIN;
use egui_pop::api::admin::model::hooks::{Hook, Problem};
use egui_pop::api::admin::model::{Field, FieldKind, Tone, Wizard};
use helios_core::Message;
use serde_json::{Value, Value as Json, json};

use super::Shell;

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

/// The draft keys.
pub const MODE: &str = "mode";
pub const PATH: &str = "path";

/// What the desktop gives the page: where the root is remembered, and
/// how Helios starts again.
#[derive(Clone)]
pub struct LibraryRootHost {
    /// Helios's config directory, which holds the pointer file.
    pub config: PathBuf,
    /// Starts Helios again once its window closes.
    pub restart: Arc<dyn Fn() + Send + Sync>,
}

/// The page's state in the shell.
#[derive(Default)]
pub(crate) struct LibraryRootState {
    pub(super) host: Option<LibraryRootHost>,
    /// No library was found: the page opens first.
    pub(super) ask: bool,
    pub(super) asked: bool,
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

    /// The page is waiting for a choice before Helios has a library.
    pub fn library_root_asked(&self) -> bool {
        self.core.library_root.ask
    }

    /// Opens the page on the main window, as a focus screen.
    pub(super) fn library_root_open(&mut self) -> Result<Value, String> {
        let app = self.core.app.handle().clone();
        let admin = app.service(&ADMIN).ok_or("no Settings app")?;
        let suggested = crate::platform::suggested_root_with(|n| std::env::var(n).ok())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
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
        let done = match mode {
            "new" => crate::platform::prepare_new_root(&dir),
            "open" => crate::platform::check_existing_root(&dir),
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
        (host.restart)();
        Ok(json!({ "root": dir, "mode": mode, "restarting": true }))
    }

    /// Each frame: the page opened first when no library was found.
    pub(super) fn library_root_tick(&mut self) {
        let state = &mut self.core.library_root;
        if !state.ask || state.asked || state.host.is_none() {
            return;
        }
        state.asked = true;
        log::info!(target: "helios", "no library found: \"Where is your library?\" opens first");
        if let Err(e) = self.library_root_open() {
            log::warn!("library root: {e}");
        }
    }
}
