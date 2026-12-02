//! A workspace edited on the desktop (see `docs/templates.md`, "Editing
//! a workspace"): its name, description and icon, its network, tools,
//! library and layout, kept as one undoable value of Helios's value
//! store ([`STATE`]), so an edit, a reset to its template or an import of
//! parts is one step of Edit > Undo. Each step is written to the
//! workspace's own files at once (`helios_template::workspace::Files`).
//!
//! The library section (each Library view's zoom, sort, auto-advance,
//! folder and album, the import and export choices) is view state, like
//! the layout: kept in the workspace's files, never an undo step. It is
//! held beside the store ([`Edited`]'s `view`), so no step carries it
//! and no undo or redo puts an older one back.
//!
//! "Save as template…" reviews what goes in, what is stripped and what
//! is asked on create, then writes a bundle among the user's templates;
//! "Add from workspace or template…" picks parts, shows the changes and
//! asks a side for each conflict. The commands take their arguments
//! whole for agents and scripts (`dry_run` says what would happen), and
//! ask for what is missing in the shell's dialogs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use egui_pop::api::dialogs;
use egui_pop::model::ids::{CommandId, PanelId};
use egui_pop::model::keymap::{Action, Layer};
use egui_pop::model::layout::Layout;
use helios_core::Message;
use helios_shell::commands::Origin;
use helios_template::workspace::{self, Extract, Files, Part, Side, State, Translation};
use helios_template::{Bundle, ExportDesc, ImportDesc, LibraryDesc, QueryDesc, SortDesc};
use serde_json::{Value, json};

use super::{Shell, lock};

/// What a step does to the open image's values: each path set, or taken
/// out (`None`).
pub type Moves = BTreeMap<String, Option<helios_core::Value>>;
use crate::dialogs::{Choice, Field, Picker};
use crate::workspace_applied::{self, Changed};

/// The value the workspace's state is kept in.
pub const STATE: &str = "workspace/state";

/// The workspace's commands, with their titles.
/// The commands of [`COMMANDS`] that take `dry_run`.
const DRY_RUN: &[&str] = &[
    "workspace.reset",
    "workspace.saveAsTemplate",
    "workspace.importParts",
    "network.delegate",
    "subworkspace.delete",
];

/// Whether workspace command `id` (of [`COMMANDS`], the network's or the
/// macros') takes `dry_run`: every network edit and macro command does.
pub(super) fn takes_dry_run(id: &str) -> bool {
    DRY_RUN.contains(&id)
        || super::network_edit::COMMANDS.iter().any(|(c, _)| *c == id)
        || super::macro_edit::COMMANDS.iter().any(|(c, _)| *c == id)
}

pub(super) const COMMANDS: &[(&str, &str)] = &[
    (
        "workspace.edit",
        "Edit the workspace (`name`, `description`, `icon`, `changes`)",
    ),
    ("workspace.library", "Library settings of the workspace"),
    (
        "workspace.reset",
        "Reset the workspace to its template (`dry_run`)",
    ),
    (
        "workspace.saveAsTemplate",
        "Save the workspace as a template (`id`, `name`, `description`, `icon`, `dry_run`)",
    ),
    (
        "workspace.parts",
        "List the parts of the workspace, or of a workspace or template (`source`)",
    ),
    (
        "workspace.importParts",
        "Add parts from a workspace or template (`source`, `parts`, `picks`, `dry_run`)",
    ),
    (
        "workspace.importParts.review",
        "Review the parts to add: what changes, and the side to keep for each conflict",
    ),
    (
        "workspace.importParts.apply",
        "Add the parts reviewed, each conflict's side picked",
    ),
    (
        "network.delegate",
        "Delegate nodes of the network to a new sub-workspace (`name`, `nodes`, `dry_run`)",
    ),
    (
        "subworkspace.delete",
        "Delete a sub-workspace, its nodes kept in the network (`id`, `dry_run`)",
    ),
];

/// The workspace open, as the shell edits it.
pub(super) struct Edited {
    pub(super) files: Files,
    pub(super) config: PathBuf,
    /// The state's text as last applied.
    applied: String,
    /// The value store's sequence number of the state as last applied:
    /// the state is read again only when it moved.
    applied_seq: Option<u64>,
    /// The template it was made from, if it was.
    origin: Option<Bundle>,
    /// The value paths the last step set for nodes it brought: the image
    /// keeps them when it goes through the new network.
    kept: BTreeSet<String>,
    /// What its files held when the desktop last wrote or read them
    /// (`State::to_json`, read as `Files::load_on_disk` reads it): a
    /// difference is a change made outside the desktop.
    pub(super) disk: Value,
    /// What its files held, part by part, when the desktop last wrote
    /// or read them: a part whose files hold the same is not compared.
    pub(super) known: helios_template::workspace::Hashes,
    /// Its endpoint for agents and the watcher of its files.
    pub(super) live: Option<super::workspace_live::Live>,
    /// The user's library of composites (`<config>/composites/`) as last
    /// read: when the workspace opened, and after a macro published.
    pub(super) library: Vec<helios_template::CompositeFile>,
    /// The library section in force: view state, outside the value
    /// store, so it is never an undo step (see the module's
    /// documentation).
    view: Option<LibraryDesc>,
}

impl Edited {
    /// What the files held when the desktop last wrote or read them.
    pub(super) fn disk_state(&self) -> Result<State, String> {
        State::from_json(&self.disk)
    }
}

fn descriptor() -> helios_values::Descriptor {
    helios_values::Descriptor::text("workspace", "")
}

fn parse(text: &str) -> Result<State, String> {
    serde_json::from_str::<Value>(text)
        .map_err(|e| e.to_string())
        .and_then(|j| State::from_json(&j))
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

/// egui-pop's workspace keymap layer, as compared: keys, command,
/// clause.
fn layer_keys(app: &egui_pop::api::AppHandle) -> Vec<(String, String, String)> {
    app.export_keymap(Layer::Workspace)
        .bindings
        .into_iter()
        .filter_map(|b| Some((b.keys, b.command?, b.when)))
        .collect()
}

fn no_workspace() -> String {
    "no workspace is open".into()
}

impl Shell {
    /// Opens a workspace's state for editing: read from its own files
    /// (its template's until it was edited; the blank network for a
    /// workspace not made from one), its tools and library applied. The
    /// layout shown is kept: egui-pop loaded it.
    pub fn open_workspace(&mut self, config: &Path, dir: &Path) -> Result<(), String> {
        let files = Files::new(config, dir);
        let mut state = files.load()?;
        let settings_file = files.own.join(crate::config::WORKSPACE_FILE);
        // The layout egui-pop loaded, as shown.
        state.bundle.layout = self.own_layout();
        let origin = files.origin().transpose()?;
        let disk = files.load_on_disk()?.to_json();
        let known = files.hashes();
        let text = state.to_json().to_string();
        lock(&self.core.values).declare_with(
            STATE,
            descriptor(),
            helios_core::Value::Text(text.clone()),
        );
        self.apply_workspace(None, &state);
        // The workspace held before (a test opening another) is let go.
        self.release_workspace();
        let (live, problem) = super::workspace_live::Live::start(&files);
        if let Some(e) = problem {
            self.notes.push(format!(
                "the workspace is not reachable by agents through this window: {e}"
            ));
        }
        self.focus.edit = Some(Edited {
            files,
            config: config.into(),
            applied: text,
            applied_seq: None,
            origin,
            kept: BTreeSet::new(),
            disk,
            known,
            live: Some(live),
            library: Vec::new(),
            view: state.bundle.template.library.clone(),
        });
        self.know_workspace_files(true, true);
        // The copy of the layout written with the state is the one shown
        // from now on (one from an older session would read as the
        // desktop's own change at the first reload).
        self.keep_layout_copy();
        self.read_library();
        self.offer_workspace_keys();
        // Said once opened: every part changed, each listener follows.
        self.workspace_applied(Changed::ALL, &state);
        // The workspace's own values of the settings (the Settings app's
        // `workspace` value scope), beside its files.
        crate::config::open_workspace(self.core.app.handle(), Some(settings_file));
        Ok(())
    }

    /// The shortcuts editor offers to change keys for this workspace,
    /// and names where each key comes from: `template` for a key its
    /// template set, egui-pop's `workspace` and `user` for the others.
    fn offer_workspace_keys(&mut self) {
        use helios_profile::{System, local_keys};
        let h = self.core.app.handle().clone();
        h.offer_workspace_keys(true);
        let from_template: BTreeSet<(String, String)> = self
            .focus
            .edit
            .as_ref()
            .and_then(|e| e.origin.as_ref())
            .map(|o| &o.template.tools.keymap)
            .into_iter()
            .flatten()
            .map(|b| (local_keys(&b.keys, System::current()), b.command.clone()))
            .collect();
        let label = self.text(Message::new("gui-keys-from-template", "template"));
        h.name_key_sources(move |b| {
            let Action::Run(command) = &b.action else {
                return None;
            };
            (b.layer == Layer::Workspace
                && from_template.contains(&(b.keys.to_string(), command.to_string())))
            .then(|| label.clone())
        });
    }

    /// egui-pop's workspace layer, as compared: keys, command, clause.
    fn layer_keys(&self) -> Vec<(String, String, String)> {
        layer_keys(self.core.app.handle())
    }

    /// Remembers egui-pop's workspace layer as the workspace's keys
    /// loaded it.
    fn keys_loaded(&mut self) {
        *self.focus.keys_loaded.borrow_mut() = self.layer_keys();
    }

    /// Once per frame: keys changed for the workspace in the shortcuts
    /// editor become the workspace's own, one undo step written to its
    /// files (`tools.keymap`, a removal written `-<command>`).
    pub(super) fn follow_workspace_keys(&mut self) {
        use helios_profile::{System, local_keys};
        if self.focus.edit.is_none() {
            return;
        }
        let now = self.layer_keys();
        if now == *self.focus.keys_loaded.borrow() {
            return;
        }
        let made = self.workspace_step("change the workspace's keys", &Origin::User, |state| {
            let mut next = state.clone();
            let before = &state.bundle.template.tools.keymap;
            next.bundle.template.tools.keymap = now
                .iter()
                .map(|(keys, command, when)| {
                    // A key unchanged keeps how the template wrote it
                    // (`Mod+…`).
                    before
                        .iter()
                        .find(|b| {
                            local_keys(&b.keys, System::current()) == *keys
                                && b.command == *command
                                && b.when == *when
                        })
                        .cloned()
                        .unwrap_or_else(|| helios_template::format::Binding {
                            keys: keys.clone(),
                            command: command.clone(),
                            when: when.clone(),
                        })
                })
                .collect();
            Ok(next)
        });
        if let Err(e) = made {
            self.warn(e);
        }
        self.keys_loaded();
    }

    /// The open workspace as it stands, the layout shown included.
    pub fn workspace_state(&self) -> Option<State> {
        let edit = self.focus.edit.as_ref()?;
        let value = lock(&self.core.values).get(STATE)?.value.clone();
        let helios_core::Value::Text(text) = value else {
            return None;
        };
        let mut state = parse(&text).ok()?;
        state.bundle.layout = self.own_layout();
        state.bundle.template.library.clone_from(&edit.view);
        Some(state)
    }

    /// Keeps the library section (view state): put in place, written to
    /// the workspace's files and said through `workspace.applied`, never
    /// an undo step.
    fn keep_workspace_view(&mut self, view: Option<LibraryDesc>) {
        let Some(before) = self.workspace_state() else {
            return;
        };
        if before.bundle.template.library == view {
            return;
        }
        if let Some(edit) = &mut self.focus.edit {
            edit.view = view;
        }
        let Some(next) = self.workspace_state() else {
            return;
        };
        self.apply_workspace(Some(&before), &next);
        self.write_workspace(&next);
        self.workspace_applied(Changed::between(&before, &next), &next);
    }

    /// The layout shown, Helios's panels only: egui-pop's own (the jobs
    /// centre) belong to the application, not to a workspace.
    pub(super) fn own_layout(&self) -> Layout {
        self.own_panels(self.layout())
    }

    /// A layout with Helios's panels only.
    pub(super) fn own_panels(&self, mut layout: Layout) -> Layout {
        let known = |p: &PanelId| self.core.panels.iter().any(|s| s.id == *p);
        let foreign: Vec<PanelId> = layout
            .placed()
            .into_iter()
            .filter(|p| !known(p))
            .cloned()
            .collect();
        for p in &foreign {
            layout.remove(p);
        }
        layout.hidden.retain(|p| known(p));
        layout
    }

    /// What an image opened goes through: the workspace's network.
    pub fn workspace_bundle(&self) -> Option<Bundle> {
        self.workspace_state().map(|s| s.bundle)
    }

    /// Registers the host's listener of the workspace's network changed
    /// (`darkroom.network`, after the library's renders, on
    /// `workspace.applied`): run once per change of what an image goes
    /// through; the host passes the image shown through the new network
    /// ([`Shell::keep_image_open`]), or opens it again.
    ///
    /// # Errors
    /// The bus refused it.
    pub fn listen_network(&self, run: impl Fn() + 'static) -> Result<(), String> {
        workspace_applied::listen_network(&*self.core.app.handle().bus(), run)
    }

    /// After the workspace's network changed (an edit, an undo, a redo):
    /// the image shown goes through the new network in place, the same
    /// source image, its values and its history kept (see
    /// `helios_values::rebind`). A node it had keeps the image's values;
    /// a new one starts from the network's, except for what the step
    /// moved to it, or everything after an undo or a redo. `Ok(false)`
    /// when no image is shown; an error when the new network cannot take
    /// the image (a raw network for a picture): the host opens it again.
    pub fn keep_image_open(&mut self) -> Result<bool, String> {
        use helios_photo::camera::fields;
        use helios_template::Source;
        let kept = self
            .focus
            .edit
            .as_mut()
            .map(|e| std::mem::take(&mut e.kept))
            .unwrap_or_default();
        let Some(bundle) = self.workspace_bundle() else {
            return Ok(false);
        };
        let Some(before) = self.focus.viewport.borrow().graph().cloned() else {
            return Ok(false);
        };
        let e = |e: helios_core::Error| e.to_string();
        let mut image = None;
        let mut camera = None;
        // A picture's `flip` holds its EXIF orientation, no camera.
        let mut orientation = None;
        for id in before.ids() {
            if image.is_none() {
                image = before.source_image(id).map_err(e)?.cloned();
            }
            let Some(context) = before.context(id).map_err(e)?.filter(|c| !c.is_empty()) else {
                continue;
            };
            if context.get(fields::CFA).is_some() {
                camera.get_or_insert_with(|| context.clone());
            } else if let Some(tag) = context.get(fields::ORIENTATION) {
                orientation = orientation.or_else(|| tag.as_i64());
            }
        }
        let image = image.ok_or("the image shown has no source")?;
        let catalogue = crate::templates::modules();
        // A raw's mosaic comes with its camera; a picture (or a raw's
        // preview) without.
        let network = &bundle.template.network;
        let built = if network.reads_raw() || (camera.is_some() && network.takes_raw()) {
            let camera = camera.ok_or("the image shown has no camera to develop it with")?;
            bundle.build_with(
                &catalogue,
                Source::Raw {
                    mosaic: &image,
                    camera: &camera,
                },
                None,
            )?
        } else if camera.is_some() {
            // A raw's mosaic is no picture: the host opens the file again,
            // from its preview.
            return Err("the new network takes pictures only, not a raw's sensor data".into());
        } else {
            let orientation = orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(1);
            bundle.build_with(
                &catalogue,
                Source::Picture {
                    image: &image,
                    orientation,
                },
                None,
            )?
        };
        let mut graph = built.graph;
        let (node, port) = built.view;
        let rebound = {
            let mut store = lock(&self.core.values);
            let keep = helios_values::Keep {
                all: store.last_replayed(),
                paths: kept,
            };
            helios_values::rebind(&mut store, &before, &mut graph, &keep)?
        };
        for refused in rebound.refused {
            self.notes
                .push(format!("a value does not fit the new network: {refused}"));
        }
        let mut viewport = self.focus.viewport.borrow_mut();
        viewport.set_source(graph, node, &port)?;
        // Its decisions stay; the new network's decision nodes take the
        // book's answers.
        let mut decisions = self.focus.decisions.borrow_mut();
        if let Some(replayed) = viewport.edit_graph(|graph| {
            decisions.adopt(graph);
            decisions.book().replay(graph).map(|_| ())
        }) {
            replayed?;
        }
        decisions.refresh(viewport.graph());
        Ok(true)
    }

    /// What the workspace may name: the modules, the composites Helios
    /// ships, then the user's library, and the panels and commands.
    pub(super) fn workspace_catalogue(&self) -> helios_template::Catalogue {
        let c = crate::templates::catalogue(&self.template_panels(), self.specs());
        match &self.focus.edit {
            Some(e) => helios_template::library::with_library(c, &e.library),
            None => c,
        }
    }

    /// Reads the user's library of composites again, for the catalogue
    /// and the graph's Add menu; a file that does not read is said once.
    pub(super) fn read_library(&mut self) {
        let Some(edit) = &mut self.focus.edit else {
            return;
        };
        let mut library = Vec::new();
        let mut unread = Vec::new();
        for f in helios_template::library::read(&edit.config) {
            match f {
                Ok(f) => library.push(f),
                Err(e) => unread.push(e),
            }
        }
        edit.library.clone_from(&library);
        self.focus
            .workshops
            .borrow_mut()
            .set_library(library.clone());
        self.focus.graph.borrow_mut().set_library(library);
        for e in unread {
            self.notes
                .push(format!("a macro of your library does not read: {e}"));
        }
    }

    /// Applies the state the value store holds when it is not the one
    /// applied (an edit, an undo, a redo): written to the workspace's
    /// files at once, its tools, library, layout and name put in place,
    /// then said once through `workspace.applied` (its followers
    /// listen there). The state is read only when its sequence number
    /// moved.
    pub(super) fn sync_workspace(&mut self) {
        let Some(edit) = &self.focus.edit else {
            return;
        };
        let (seq, text) = {
            let store = lock(&self.core.values);
            let Some(entry) = store.get(STATE) else {
                return;
            };
            if Some(entry.seq) == edit.applied_seq {
                return;
            }
            let helios_core::Value::Text(text) = &entry.value else {
                return;
            };
            (entry.seq, text.clone())
        };
        if text == edit.applied {
            if let Some(edit) = &mut self.focus.edit {
                edit.applied_seq = Some(seq);
            }
            return;
        }
        let (before, next) = match (parse(&edit.applied), parse(&text)) {
            (Ok(mut b), Ok(mut n)) => {
                // The library section is view state: an undo or a redo
                // never puts an older one back.
                b.bundle.template.library.clone_from(&edit.view);
                n.bundle.template.library.clone_from(&edit.view);
                (b, n)
            }
            (Err(e), _) | (_, Err(e)) => {
                return self.warn(e);
            }
        };
        // Files changed outside since the desktop last wrote them are not
        // written over: taken in first, as a step of their own, which
        // writes the result.
        let outside = self.changed_outside();
        // Applied first: the layout written with it is the one shown.
        self.apply_workspace(Some(&before), &next);
        if outside.is_none() {
            self.write_workspace(&next);
        }
        if let Some(edit) = &mut self.focus.edit {
            edit.applied = text;
            edit.applied_seq = Some(seq);
        }
        self.workspace_applied(Changed::between(&before, &next), &next);
        if let Some(theirs) = outside {
            self.reload_workspace(theirs);
        }
    }

    /// `state` applied, `changed` from the one before: passed once
    /// through `workspace.applied`, its listeners in their declared order
    /// (each for the parts it reads), then said on the journal with what
    /// changed and the listeners that ran.
    fn workspace_applied(&mut self, changed: Changed, state: &State) {
        let bus = self.core.app.handle().bus();
        let reactions = workspace_applied::pass(
            &*bus,
            workspace_applied::Workspace {
                changed,
                json: std::sync::Arc::new(state.to_json()),
            },
        );
        self.core.app.handle().publish(
            "helios",
            None,
            workspace_applied::APPLIED,
            json!({ "changed": changed.names(), "ran": reactions.ran }),
        );
        // What its listeners said (a sub-workspace shown that is gone).
        self.absorb_said();
        for e in reactions.failed {
            self.warn(e);
        }
    }

    /// The listeners of `workspace.applied`
    /// ([`crate::workspace_applied`]), each in its declared place.
    pub(super) fn listen_workspace_applied(&mut self) {
        let bus = self.core.app.handle().bus();
        let (app, keys) = (
            self.core.app.handle().clone(),
            self.focus.keys_loaded.clone(),
        );
        let mut listened = vec![workspace_applied::listen_local(
            &*bus,
            workspace_applied::KEYS,
            move |_, _| *keys.borrow_mut() = layer_keys(&app),
        )];
        let (app, list, teller) = (
            self.core.app.handle().clone(),
            self.focus.subworkspaces.clone(),
            self.teller(),
        );
        listened.push(workspace_applied::listen_local(
            &*bus,
            workspace_applied::SUBWORKSPACES,
            move |w, _| {
                list.set(Some(
                    serde_json::from_value(w.json["template"]["subworkspaces"].clone())
                        .unwrap_or_default(),
                ));
                // One shown that is gone is left in the same pass, before
                // the scope follows the place (a toast says it).
                if let Some(id) = crate::contexts::leave_gone(&app, &list) {
                    teller.notify(
                        crate::notices::Source::User,
                        crate::dialogs::Level::Warning,
                        helios_core::Message::new(
                            "gui-subworkspace-gone",
                            "The sub-workspace { $id } is gone: back to where it was entered from",
                        )
                        .with("id", id),
                    );
                }
            },
        ));
        let (app, values, list) = (
            self.core.app.handle().clone(),
            self.core.values.clone(),
            self.focus.subworkspaces.clone(),
        );
        listened.push(workspace_applied::listen_local(
            &*bus,
            workspace_applied::SCOPE,
            move |_, _| crate::contexts::follow_place(&app, &mut lock(&values), &list),
        ));
        let graph = self.focus.graph.clone();
        listened.push(workspace_applied::listen_local(
            &*bus,
            workspace_applied::GRAPH,
            move |w, reactions| match graph.try_borrow_mut() {
                Ok(mut g) => g.follow_workspace(&w.json),
                Err(_) => reactions
                    .failed
                    .push(format!("{}: the graph is busy", workspace_applied::GRAPH)),
            },
        ));
        let workshops = self.focus.workshops.clone();
        listened.push(workspace_applied::listen_local(
            &*bus,
            workspace_applied::WORKSHOPS,
            move |w, reactions| match workshops.try_borrow_mut() {
                Ok(mut p) => p.follow_workspace(&w.json),
                Err(_) => reactions.failed.push(format!(
                    "{}: the Workshops panel is busy",
                    workspace_applied::WORKSHOPS
                )),
            },
        ));
        // The Compare panel's renders went through the old network.
        let library = self.focus.library.clone();
        listened.push(workspace_applied::listen_local(
            &*bus,
            workspace_applied::HEADS,
            move |_, reactions| match library.try_borrow_mut() {
                Ok(mut l) => l.network_changed(),
                Err(_) => reactions
                    .failed
                    .push(format!("{}: the library is busy", workspace_applied::HEADS)),
            },
        ));
        for e in listened.into_iter().filter_map(Result::err) {
            self.notes
                .push(format!("{}: {e}", workspace_applied::APPLIED));
        }
    }

    /// Writes a state to the workspace's files (its layout being
    /// egui-pop's to save), remembered as what the files hold.
    pub(super) fn write_workspace(&mut self, state: &State) {
        // The copy of the layout written with it is the layout shown,
        // never the one the state's step was made with.
        let mut state = state.clone();
        state.bundle.layout = self.own_layout();
        let Some(edit) = &mut self.focus.edit else {
            return;
        };
        match edit.files.save(&state, false) {
            Ok(()) => {
                edit.disk = state.to_json();
                self.know_workspace_files(true, true);
            }
            Err(e) => self.warn(
                Message::new(
                    "gui-workspace-not-saved",
                    "The workspace was not saved: { $error }",
                )
                .with("error", e),
            ),
        }
    }

    /// Puts a state in place: what changed since `before` (everything
    /// but the layout without one).
    fn apply_workspace(&mut self, before: Option<&State>, next: &State) {
        let t = &next.bundle.template;
        let changed = |f: &dyn Fn(&State) -> bool| before.is_none_or(f);
        if changed(&|b| b.bundle.template.tools != t.tools) {
            self.apply_template_tools(&next.meta.name, &t.tools);
        }
        if changed(&|b| b.bundle.template.library != t.library) {
            self.focus
                .import_source
                .replace(t.library.as_ref().and_then(|l| l.import.clone()));
            // A Compare workspace opens in Compare (once, when opened).
            if before.is_none() {
                self.focus.open_in_compare = t.library.as_ref().is_some_and(|l| l.compare);
            }
            let mut lib = self.focus.library.borrow_mut();
            lib.import_offered = self.focus.import_source.borrow().is_some();
            // The workspace's sort (validation refused one it does not
            // know).
            if let Some(sort) =
                crate::library::sort_of(t.library.as_ref().and_then(|l| l.sort.as_ref()))
            {
                lib.set_sort(sort);
            }
            // Each Library view (the main panel, the Library window) its
            // own: what the workspace keeps for one changes that one only
            // (`library.views`; the main panel's at the top, where an
            // older workspace has it).
            let views = |s: &State| -> Vec<String> {
                s.bundle
                    .template
                    .library
                    .iter()
                    .flat_map(|l| l.views.keys().cloned())
                    .collect()
            };
            // The Library window's view too, with no entry of its own:
            // it takes the library's auto-advance.
            let mut ids = vec![
                crate::library::MAIN_GALLERY.to_string(),
                crate::library::WINDOW_GALLERY.to_string(),
            ];
            for id in views(next)
                .into_iter()
                .chain(before.map(views).unwrap_or_default())
            {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for id in ids {
                let view =
                    |s: &State| crate::library::view_of(s.bundle.template.library.as_ref(), &id);
                let now = view(next);
                // Each view's auto-advance and how it shows its results.
                let advance = crate::library::auto_advance_of(t.library.as_ref(), &id);
                let results = now.results.clone().unwrap_or_default();
                lib.with_gallery(&id, |lib| {
                    lib.set_auto_advance(advance);
                    if lib.results() != results {
                        lib.set_results(&results);
                    }
                });
                // The images shown change with the query only: a typed
                // search stays while the other settings change.
                let query_changed = changed(&|b| view(b).query != now.query);
                // The folders tree's choice, kept with the workspace (a
                // new filter drops the folder: put back).
                let folder_changed = query_changed || changed(&|b| view(b).folder != now.folder);
                // And the collection, the Albums section's.
                let collection_changed =
                    query_changed || changed(&|b| view(b).collection != now.collection);
                if !(query_changed || folder_changed || collection_changed) {
                    continue;
                }
                lib.with_gallery(&id, |lib| {
                    if query_changed {
                        lib.set_filter(
                            now.query
                                .as_ref()
                                .map(crate::library::filter_of)
                                .unwrap_or_default(),
                        );
                    }
                    if folder_changed {
                        lib.set_folder(now.folder.as_deref());
                    }
                    if collection_changed {
                        lib.set_collection(now.collection.as_deref());
                    }
                });
            }
        }
        if let Some(b) = before
            && b.bundle.layout != next.bundle.layout
        {
            self.set_layout(next.bundle.layout.clone());
        }
        if changed(&|b| b.meta.name != next.meta.name) {
            self.set_title(&next.meta.name);
        }
    }

    /// One undoable step on the workspace: `make` turns the state as it
    /// stands (the layout shown included) into the next one, which is
    /// written to the value store as one step labelled `label`, then
    /// applied. A change made to its files outside the desktop is taken
    /// in first, as a step of its own.
    pub(super) fn workspace_step(
        &mut self,
        label: &str,
        origin: &Origin,
        make: impl FnOnce(&State) -> Result<State, String>,
    ) -> Result<State, String> {
        self.check_workspace_files();
        self.workspace_step_as_is(label, origin, make)
    }

    /// [`Shell::workspace_step`], the files not looked at first.
    pub(super) fn workspace_step_as_is(
        &mut self,
        label: &str,
        origin: &Origin,
        make: impl FnOnce(&State) -> Result<State, String>,
    ) -> Result<State, String> {
        self.workspace_step_moving(label, origin, |now| {
            make(now).map(|next| (next, Moves::new()))
        })
    }

    /// One undoable step on the workspace that also moves the open
    /// image's values: `make` gives the next state and the values to move
    /// (a path set, or `None` for one its node no longer needs). The
    /// paths set are declared first, as the next network describes them,
    /// and written in the same undo group as the state, so one undo gives
    /// back the network and the image's values together; the image then
    /// goes through the new network in place, keeping them (see
    /// [`Shell::keep_image_open`]). A path taken out stays in the store
    /// for an undo, unsaved while its node is not in the network.
    pub fn workspace_step_moving(
        &mut self,
        label: &str,
        origin: &Origin,
        make: impl FnOnce(&State) -> Result<(State, Moves), String>,
    ) -> Result<State, String> {
        let now = self.workspace_state().ok_or_else(no_workspace)?;
        let (mut next, moves) = make(&now)?;
        // What the step does to the library section is view state: kept
        // at once, outside the step; a step that does nothing else is
        // none.
        let view = std::mem::replace(
            &mut next.bundle.template.library,
            now.bundle.template.library.clone(),
        );
        if view != now.bundle.template.library {
            self.keep_workspace_view(view.clone());
        }
        if next == now && moves.is_empty() {
            next.bundle.template.library = view;
            return Ok(next);
        }
        let set: Vec<(String, helios_core::Value)> = moves
            .into_iter()
            .filter_map(|(p, v)| v.map(|v| (p, v)))
            .collect();
        let descriptors = if set.is_empty() {
            BTreeMap::new()
        } else {
            self.descriptors_in(&next, set.iter().map(|(p, _)| p.as_str()))?
        };
        let now_text = now.to_json().to_string();
        {
            let mut store = lock(&self.core.values);
            for (path, (descriptor, value)) in descriptors {
                if store.get(&path).is_none() {
                    store.declare_with(&path, descriptor, value);
                }
            }
            // The layout shown, so that an undo gives it back as it was.
            store.declare_with(
                STATE,
                descriptor(),
                helios_core::Value::Text(now_text.clone()),
            );
            let group = store.begin_group(origin.clone(), label);
            let state_set = store.set(
                helios_values::Set::new(
                    STATE,
                    helios_values::Change::To(helios_core::Value::Text(next.to_json().to_string())),
                    origin.clone(),
                )
                .gesture(group),
            );
            let mut moved = Ok(());
            for (path, value) in &set {
                if moved.is_err() {
                    break;
                }
                moved = store
                    .set(
                        helios_values::Set::new(
                            path,
                            helios_values::Change::To(value.clone()),
                            origin.clone(),
                        )
                        .gesture(group),
                    )
                    .map(|_| ())
                    .map_err(|e| format!("{path}: {e}"));
            }
            store.end(group);
            state_set.map_err(|e| e.to_string())?;
            moved?;
        }
        if let Some(edit) = &mut self.focus.edit {
            edit.applied = now_text;
            edit.applied_seq = None;
            edit.kept.extend(set.into_iter().map(|(p, _)| p));
        }
        self.sync_workspace();
        next.bundle.template.library = view;
        Ok(next)
    }

    /// The descriptors of value paths (`node/<node>/<param>`,
    /// `bypass/<node>`) as `state`'s network describes them, with each
    /// node's value there: what a step declares before it sets them.
    fn descriptors_in<'a>(
        &self,
        state: &State,
        paths: impl Iterator<Item = &'a str>,
    ) -> Result<BTreeMap<String, (helios_values::Descriptor, helios_core::Value)>, String> {
        let built = state.bundle.build(&self.workspace_catalogue())?;
        let mut scratch = helios_values::Store::new();
        for id in built.graph.ids() {
            helios_values::bind_node(&mut scratch, &built.graph, id)?;
        }
        paths
            .map(|p| {
                let entry = scratch
                    .get(p)
                    .ok_or_else(|| format!("`{p}`: the new network has no such value"))?;
                Ok((
                    p.to_string(),
                    (entry.descriptor.clone(), entry.value.clone()),
                ))
            })
            .collect()
    }

    /// Edits the workspace (`name`, `description`, `icon`, `network`,
    /// `tools`, `library`, `layout`), checked first, as one undo step;
    /// its `library` section is view state, kept outside the step (an
    /// edit of it alone is no step).
    pub fn edit_workspace(&mut self, changes: &Value, origin: &Origin) -> Result<Value, String> {
        let catalogue = self.workspace_catalogue();
        let next = self.workspace_step("edit the workspace", origin, |now| {
            let next = now.edited(changes)?;
            let problems = next.problems(&catalogue);
            if problems.is_empty() {
                Ok(next)
            } else {
                Err(problems.join("; "))
            }
        })?;
        Ok(json!({ "name": next.meta.name }))
    }

    /// Resets the workspace to its template, as one undo step; a dry run
    /// only says whether it changes anything.
    pub fn reset_workspace(&mut self, dry_run: bool, origin: &Origin) -> Result<Value, String> {
        let origin_bundle = self
            .focus
            .edit
            .as_ref()
            .ok_or_else(no_workspace)?
            .origin
            .clone()
            .ok_or("the workspace was not made from a template")?;
        let catalogue = self.workspace_catalogue();
        let now = self.workspace_state().ok_or_else(no_workspace)?;
        let next = now.reset(&origin_bundle, &catalogue)?;
        let answer = json!({
            "template": origin_bundle.template.id,
            "version": origin_bundle.template.version,
            "changed": now != next,
            "dry_run": dry_run,
        });
        if !dry_run {
            self.workspace_step("reset the workspace to its template", origin, |_| Ok(next))?;
        }
        Ok(answer)
    }

    /// The parts of the workspace, or of `source` (a workspace's or a
    /// template's directory, or a template's id).
    pub fn workspace_parts(&self, source: Option<&str>) -> Result<Value, String> {
        let bundle = match source.filter(|s| !s.is_empty()) {
            Some(s) => {
                let config = &self.focus.edit.as_ref().ok_or_else(no_workspace)?.config;
                workspace::source(config, s)?
            }
            None => self.workspace_bundle().ok_or_else(no_workspace)?,
        };
        Ok(json!({ "id": bundle.template.id, "parts": workspace::parts(&bundle) }))
    }

    /// Copies parts of a source into the workspace (`source`, `parts`,
    /// `picks` by conflict id, `dry_run`), as one undo step; refused while
    /// a conflict has no side picked.
    pub fn import_workspace_parts(
        &mut self,
        args: &Value,
        origin: &Origin,
    ) -> Result<Value, String> {
        let name = text(args, "source")
            .filter(|s| !s.is_empty())
            .ok_or("`source` is missing")?;
        let config = self
            .focus
            .edit
            .as_ref()
            .ok_or_else(no_workspace)?
            .config
            .clone();
        let from = workspace::source(&config, name)?;
        let names: Vec<String> = serde_json::from_value(args["parts"].clone()).unwrap_or_default();
        let parts = Part::list(&names)?;
        let picks: BTreeMap<String, Side> = if args["picks"].is_null() {
            BTreeMap::new()
        } else {
            serde_json::from_value(args["picks"].clone()).map_err(|e| format!("picks: {e}"))?
        };
        let catalogue = self.workspace_catalogue();
        if args["dry_run"].as_bool().unwrap_or(false) {
            let now = self.workspace_state().ok_or_else(no_workspace)?;
            let merged = workspace::import(&now, &from, &parts, &picks, &catalogue)?;
            let mut answer = merged.to_json();
            answer["problems"] = json!(merged.state.problems(&catalogue));
            answer["dry_run"] = json!(true);
            return Ok(answer);
        }
        let mut answer = Value::Null;
        self.workspace_step(&format!("add parts from {name}"), origin, |now| {
            let merged = workspace::import(now, &from, &parts, &picks, &catalogue)?;
            let unresolved: Vec<&str> = merged.unresolved().iter().map(|c| c.id.as_str()).collect();
            if !unresolved.is_empty() {
                return Err(format!(
                    "pick a side for each conflict first: {}",
                    unresolved.join(", ")
                ));
            }
            let problems = merged.state.problems(&catalogue);
            if !problems.is_empty() {
                return Err(problems.join("; "));
            }
            answer = merged.to_json();
            Ok(merged.state)
        })?;
        answer["dry_run"] = json!(false);
        Ok(answer)
    }

    /// Delegates nodes of the network to a new sub-workspace (`name`,
    /// `nodes`, `dry_run`), as one undo step; checked first. The answer
    /// gives its id, its parent and the sub-workspaces moved inside it.
    pub fn delegate_nodes(&mut self, args: &Value, origin: &Origin) -> Result<Value, String> {
        let name = text(args, "name")
            .filter(|s| !s.trim().is_empty())
            .ok_or("`name` is missing")?
            .to_string();
        let nodes: Vec<String> =
            serde_json::from_value(args["nodes"].clone()).map_err(|e| format!("nodes: {e}"))?;
        self.subworkspace_step("delegate nodes", args, origin, |now| {
            now.delegated(&name, &nodes)
        })
    }

    /// Deletes a sub-workspace (`id`, `dry_run`), as one undo step: its
    /// nodes stay in the network, the ones nested in it move up, its id
    /// is retired.
    pub fn delete_subworkspace(&mut self, args: &Value, origin: &Origin) -> Result<Value, String> {
        let id = text(args, "id")
            .filter(|s| !s.is_empty())
            .ok_or("`id` is missing")?
            .to_string();
        self.subworkspace_step("delete a sub-workspace", args, origin, |now| {
            now.subworkspace_deleted(&id)
        })
    }

    /// A sub-workspace change as one undo step, checked first; a dry run
    /// answers what it would do (with its `problems`) and changes
    /// nothing.
    fn subworkspace_step(
        &mut self,
        label: &str,
        args: &Value,
        origin: &Origin,
        make: impl Fn(&State) -> Result<(State, Value), String>,
    ) -> Result<Value, String> {
        let catalogue = self.workspace_catalogue();
        if args["dry_run"].as_bool().unwrap_or(false) {
            let now = self.workspace_state().ok_or_else(no_workspace)?;
            let (next, mut answer) = make(&now)?;
            answer["problems"] = json!(next.problems(&catalogue));
            answer["dry_run"] = json!(true);
            return Ok(answer);
        }
        let mut answer = Value::Null;
        self.workspace_step(label, origin, |now| {
            let (next, made) = make(now)?;
            let problems = next.problems(&catalogue);
            if !problems.is_empty() {
                return Err(problems.join("; "));
            }
            answer = made;
            Ok(next)
        })?;
        answer["problems"] = json!([]);
        answer["dry_run"] = json!(false);
        Ok(answer)
    }

    /// Saves the workspace as a template (what an agent passes whole, or
    /// the review form's values): the review, and the bundle written
    /// among the user's templates unless it is a dry run.
    pub fn save_workspace_as_template(&mut self, args: &Value) -> Result<Value, String> {
        let config = self
            .focus
            .edit
            .as_ref()
            .ok_or_else(no_workspace)?
            .config
            .clone();
        let state = self.workspace_state().ok_or_else(no_workspace)?;
        let x = extract_of(args)?;
        let review = workspace::review(&state, &x, &self.workspace_catalogue());
        let mut answer = review.to_json();
        let dry_run = args["dry_run"].as_bool().unwrap_or(false);
        answer["dry_run"] = json!(dry_run);
        if dry_run {
            return Ok(answer);
        }
        let overwrite = args["overwrite"].as_bool().unwrap_or(false);
        let dir = workspace::save_template(&review, &config, overwrite)?;
        if let Err(e) =
            crate::templates::add_texts(&self.core.i18n, std::slice::from_ref(&review.bundle))
        {
            self.notes.push(e);
        }
        self.note(
            Message::new(
                "gui-workspace-template-saved",
                "template { $name } saved in { $path }",
            )
            .with("name", &x.name)
            .with("path", dir.display().to_string()),
        );
        answer["written"] = json!(dir);
        Ok(answer)
    }

    /// Runs one of [`COMMANDS`], asking in a dialog for what is missing.
    pub(super) fn workspace_command(
        &mut self,
        id: &str,
        args: &Value,
        origin: &Origin,
    ) -> Result<Value, String> {
        let has = |k: &str| args.get(k).is_some_and(|v| !v.is_null());
        match id {
            "workspace.edit" => {
                if has("changes") {
                    return self.edit_workspace(&args["changes"], origin);
                }
                let mut changes = serde_json::Map::new();
                for k in ["name", "description", "icon"] {
                    if let Some(v) = args.get(k).filter(|v| !v.is_null()) {
                        changes.insert(k.into(), v.clone());
                    }
                }
                if changes.is_empty() {
                    self.edit_form()?;
                    return Ok(Value::Null);
                }
                self.edit_workspace(&Value::Object(changes), origin)
            }
            "workspace.library" => {
                if !has("source") {
                    self.library_form()?;
                    return Ok(Value::Null);
                }
                // The export's settings are the export dialog's: kept
                // unless given (as a template writes them).
                let export = match &args["export"] {
                    Value::Null => self
                        .workspace_state()
                        .and_then(|s| s.bundle.template.library)
                        .and_then(|l| l.export),
                    written => Some(
                        serde_json::from_value::<ExportDesc>(written.clone())
                            .map_err(|e| format!("export: {e}"))?,
                    ),
                };
                // So is the sort, the Library toolbar's.
                let sort = match &args["sort"] {
                    Value::Null => self
                        .workspace_state()
                        .and_then(|s| s.bundle.template.library)
                        .and_then(|l| l.sort),
                    written => Some(
                        serde_json::from_value::<SortDesc>(written.clone())
                            .map_err(|e| format!("sort: {e}"))?,
                    ),
                };
                // And the folder and the collection, the browse tree's,
                // and how each view shows its results.
                let kept = self
                    .workspace_state()
                    .and_then(|s| s.bundle.template.library)
                    .unwrap_or_default();
                let library = library_of(
                    args,
                    export,
                    sort,
                    kept.folder,
                    kept.collection,
                    kept.views,
                    kept.results,
                )?;
                self.edit_workspace(&json!({ "library": library }), origin)
            }
            "workspace.reset" => {
                self.reset_workspace(args["dry_run"].as_bool().unwrap_or(false), origin)
            }
            "workspace.saveAsTemplate" => {
                if text(args, "id").is_none_or(str::is_empty) {
                    self.template_form()?;
                    return Ok(Value::Null);
                }
                self.save_workspace_as_template(args)
            }
            "workspace.parts" => self.workspace_parts(text(args, "source")),
            "workspace.importParts" => {
                if has("parts") || has("picks") || has("dry_run") {
                    return self.import_workspace_parts(args, origin);
                }
                match text(args, "source").filter(|s| !s.is_empty()) {
                    None => self.sources_picker(),
                    Some(source) => self.parts_form(source),
                }
                Ok(Value::Null)
            }
            "workspace.importParts.review" => {
                self.import_review(args)?;
                Ok(Value::Null)
            }
            "workspace.importParts.apply" => {
                let mut picks = serde_json::Map::new();
                if let Some(o) = args.as_object() {
                    for (k, v) in o {
                        if k != "source" && k != "parts" {
                            picks.insert(k.clone(), v.clone());
                        }
                    }
                }
                let direct = json!({
                    "source": args["source"],
                    "parts": args["parts"],
                    "picks": picks,
                });
                self.import_workspace_parts(&direct, origin)
            }
            "network.delegate" => self.delegate_nodes(args, origin),
            "subworkspace.delete" => self.delete_subworkspace(args, origin),
            m if m.starts_with("macro.") => self.macro_command(m, args, origin),
            w if w.starts_with("workshop.") => self.workshop_command(w, args, origin),
            network if network.starts_with("network.") => {
                self.network_command(network, args, origin)
            }
            other => Err(format!("no workspace command `{other}`")),
        }
    }

    /// A form whose answer runs `command` with `args` and its values.
    pub(super) fn form_with(&mut self, f: crate::dialogs::Form, args: Value) -> Result<(), String> {
        let command = CommandId::new(f.command.as_str()).map_err(|e| e.to_string())?;
        let mut form = dialogs::Form::new(&f.title, &f.verb, command);
        form.args = args;
        for field in &f.fields {
            form = form.field_at(
                &field.key,
                crate::dialogs::descriptor(&field.descriptor),
                crate::dialogs::value(&field.value),
            );
        }
        self.open_dialog(form);
        Ok(())
    }

    /// The name, description and icon, asked.
    fn edit_form(&mut self) -> Result<(), String> {
        let s = self.workspace_state().ok_or_else(no_workspace)?;
        let fields = vec![
            text_field(
                "name",
                &self.text(Message::new("gui-workspace-name", "name")),
                &s.meta.name,
            ),
            text_field(
                "description",
                &self.text(Message::new("gui-workspace-description", "description")),
                &s.meta.description,
            ),
            text_field(
                "icon",
                &self.text(Message::new("gui-workspace-icon", "icon")),
                s.meta.icon.as_deref().unwrap_or_default(),
            ),
        ];
        let f = crate::dialogs::Form {
            title: self.text(Message::new(
                "gui-workspace-edit-title",
                "Edit the workspace",
            )),
            fields,
            verb: self.text(Message::new("gui-workspace-edit-verb", "Save")),
            command: "workspace.edit".into(),
        };
        self.form_with(f, json!({}))
    }

    /// The library settings, asked: the import source (or none), how
    /// files are placed and renamed, what duplicates do, stacks and
    /// auto-advance.
    fn library_form(&mut self) -> Result<(), String> {
        use helios_values::Descriptor;
        let s = self.workspace_state().ok_or_else(no_workspace)?;
        let library = s.bundle.template.library.unwrap_or_default();
        let import = library.import.clone();
        let source = import.as_ref().map_or("none", |i| i.source.as_str());
        let placement = import
            .as_ref()
            .map_or("reference", |i| i.placement.as_str());
        let duplicates = import.as_ref().map_or("skip", |i| i.duplicates.as_str());
        let rename = import
            .as_ref()
            .and_then(|i| i.rename.clone())
            .unwrap_or_default();
        let stacks = import.as_ref().is_some_and(|i| i.suggest_stacks);
        let darktable = import.as_ref().is_none_or(|i| i.darktable);
        let choice = |key: &str, label: String, choices: &[&str], value: &str| Field {
            key: key.into(),
            descriptor: Descriptor::choice(&label, choices, value),
            value: helios_core::Value::Choice(value.into()),
        };
        let boolean = |key: &str, label: String, value: bool| Field {
            key: key.into(),
            descriptor: Descriptor::bool(&label, value),
            value: helios_core::Value::Bool(value),
        };
        let fields = vec![
            choice(
                "source",
                self.text(Message::new(
                    "gui-workspace-library-source",
                    "import source",
                )),
                &["none", "card", "folder"],
                source,
            ),
            choice(
                "placement",
                self.text(Message::new("gui-workspace-library-placement", "placement")),
                &["reference", "copy"],
                placement,
            ),
            text_field(
                "rename",
                &self.text(Message::new(
                    "gui-workspace-library-rename",
                    "rename copies as",
                )),
                &rename,
            ),
            choice(
                "duplicates",
                self.text(Message::new(
                    "gui-workspace-library-duplicates",
                    "exact duplicates",
                )),
                &["skip", "keep", "ask"],
                duplicates,
            ),
            boolean(
                "suggest_stacks",
                self.text(Message::new(
                    "gui-workspace-library-stacks",
                    "suggest stacks after an import",
                )),
                stacks,
            ),
            boolean(
                "darktable",
                self.text(Message::new(
                    "gui-workspace-library-darktable",
                    "read darktable edits (.xmp sidecars) on import",
                )),
                darktable,
            ),
            text_field(
                "query",
                &self.text(Message::new(
                    "gui-workspace-library-query",
                    "opens on (as searched: flag:pick rating:3)",
                )),
                &library
                    .query
                    .as_ref()
                    .map(helios_template::QueryDesc::search_text)
                    .unwrap_or_default(),
            ),
            boolean(
                "auto_advance",
                self.text(Message::new(
                    "gui-workspace-library-advance",
                    "culling advances after each mark",
                )),
                library.auto_advance,
            ),
            boolean(
                "compare",
                self.text(Message::new(
                    "gui-workspace-library-compare",
                    "opens in Compare, photos side by side",
                )),
                library.compare,
            ),
        ];
        let f = crate::dialogs::Form {
            title: self.text(Message::new(
                "gui-workspace-library-title",
                "The workspace's library",
            )),
            fields,
            verb: self.text(Message::new("gui-workspace-edit-verb", "Save")),
            command: "workspace.library".into(),
        };
        self.form_with(f, json!({}))
    }

    /// The review of "Save as template": its id, text and icon, the parts
    /// that go in, what is asked on create; what is stripped said under
    /// the id.
    fn template_form(&mut self) -> Result<(), String> {
        use helios_values::Descriptor;
        let s = self.workspace_state().ok_or_else(no_workspace)?;
        let id = format!(
            "user.{}",
            helios_template::format::slug(&s.meta.name.to_ascii_lowercase())
                .split('-')
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join("-")
        );
        let x = Extract {
            id: id.clone(),
            name: s.meta.name.clone(),
            description: s.meta.description.clone(),
            ..Extract::default()
        };
        let review = workspace::review(&s, &x, &self.workspace_catalogue());
        let stripped: Vec<String> = review.stripped.iter().map(|st| st.detail.clone()).collect();
        let mut id_field = text_field(
            "id",
            &self.text(Message::new("gui-workspace-template-id", "template id")),
            &id,
        );
        id_field.descriptor.description = self.text(
            Message::new("gui-workspace-template-stripped", "Never kept: { $what }")
                .with("what", stripped.join("; ")),
        );
        let boolean = |key: &str, label: String, value: bool| Field {
            key: key.into(),
            descriptor: Descriptor::bool(&label, value),
            value: helios_core::Value::Bool(value),
        };
        let mut fields = vec![
            id_field,
            Field {
                key: "version".into(),
                descriptor: Descriptor::int(
                    &self.text(Message::new("gui-workspace-template-version", "version")),
                    1,
                    9999,
                    1,
                ),
                value: helios_core::Value::Int(1),
            },
            text_field(
                "name",
                &self.text(Message::new("gui-workspace-name", "name")),
                &s.meta.name,
            ),
            text_field(
                "description",
                &self.text(Message::new("gui-workspace-description", "description")),
                &s.meta.description,
            ),
            text_field(
                "icon",
                &self.text(Message::new("gui-workspace-icon", "icon")),
                s.meta.icon.as_deref().unwrap_or_default(),
            ),
            text_field(
                "name_fr",
                &self.text(Message::new(
                    "gui-workspace-template-name-fr",
                    "name in French",
                )),
                "",
            ),
            text_field(
                "description_fr",
                &self.text(Message::new(
                    "gui-workspace-template-description-fr",
                    "description in French",
                )),
                "",
            ),
            boolean(
                "keys",
                self.text(Message::new("gui-workspace-template-keys", "with its keys")),
                true,
            ),
            boolean(
                "toolbox",
                self.text(Message::new(
                    "gui-workspace-template-toolbox",
                    "with its tools",
                )),
                true,
            ),
            boolean(
                "library",
                self.text(Message::new(
                    "gui-workspace-template-library",
                    "with its library settings",
                )),
                true,
            ),
        ];
        for c in &review.candidates {
            fields.push(boolean(
                &format!("ask:{}", c.id),
                self.text(
                    Message::new("gui-workspace-template-ask", "ask on create: { $name }")
                        .with("name", &c.name),
                ),
                true,
            ));
        }
        fields.push(boolean(
            "overwrite",
            self.text(Message::new(
                "gui-workspace-template-overwrite",
                "replace a template of that id",
            )),
            false,
        ));
        let f = crate::dialogs::Form {
            title: self.text(Message::new(
                "gui-workspace-template-title",
                "Save as template",
            )),
            fields,
            verb: self.text(Message::new("gui-workspace-edit-verb", "Save")),
            command: "workspace.saveAsTemplate".into(),
        };
        self.form_with(f, json!({}))
    }

    /// Where parts may come from: the built-in and user templates, the
    /// recent workspaces.
    fn sources_picker(&mut self) {
        let config = self
            .focus
            .edit
            .as_ref()
            .map_or_else(super::config_dir, |e| e.config.clone());
        let mut choices: Vec<Choice> = crate::templates::all(&config)
            .iter()
            .map(|b| Choice {
                value: b.template.id.clone(),
                label: self.text(Message::new(&b.name_key(), &b.template.meta.name)),
                detail: Some(self.text(Message::new(&b.scenario_key(), &b.template.meta.scenario))),
            })
            .collect();
        let own = self.focus.edit.as_ref().map(|e| e.files.own.clone());
        for dir in super::recent_workspaces() {
            if Some(Files::new(&config, &dir).own) == own {
                continue;
            }
            choices.push(Choice {
                value: dir.display().to_string(),
                label: dir
                    .file_name()
                    .map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into()),
                detail: Some(dir.display().to_string()),
            });
        }
        let title = self.text(Message::new(
            "gui-workspace-import-title",
            "Add from a workspace or a template",
        ));
        self.pick(Picker {
            title,
            choices,
            command: "workspace.importParts".into(),
            arg: "source".into(),
        });
    }

    /// The parts of a source to add, asked (each on by default).
    fn parts_form(&mut self, source: &str) {
        use helios_values::Descriptor;
        let fields = Part::ALL
            .iter()
            .map(|p| Field {
                key: p.name().into(),
                descriptor: Descriptor::bool(p.name(), true),
                value: helios_core::Value::Bool(true),
            })
            .collect();
        let f = crate::dialogs::Form {
            title: self.text(
                Message::new(
                    "gui-workspace-import-parts",
                    "Parts to add from { $source }",
                )
                .with("source", source),
            ),
            fields,
            verb: self.text(Message::new("gui-workspace-import-next", "Review")),
            command: "workspace.importParts.review".into(),
        };
        if let Err(e) = self.form_with(f, json!({ "source": source })) {
            self.warn(e);
        }
    }

    /// The import worked out without writing anything: its changes said
    /// in the title, a side asked for each conflict (the workspace's by
    /// default).
    fn import_review(&mut self, args: &Value) -> Result<(), String> {
        use helios_values::Descriptor;
        let source = text(args, "source")
            .ok_or("`source` is missing")?
            .to_string();
        let parts: Vec<String> = Part::ALL
            .iter()
            .filter(|p| args[p.name()].as_bool().unwrap_or(false))
            .map(|p| p.name().to_string())
            .collect();
        if parts.is_empty() {
            return Err(self.text(Message::new("gui-workspace-import-none", "no part chosen")));
        }
        let dry = self.import_workspace_parts(
            &json!({ "source": source, "parts": parts, "dry_run": true }),
            &Origin::User,
        )?;
        let fields = dry["conflicts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let id = c["id"].as_str().unwrap_or_default();
                let mut d = Descriptor::choice(
                    c["what"].as_str().unwrap_or(id),
                    &["ours", "theirs"],
                    "ours",
                );
                d.description = format!("ours: {}; theirs: {}", c["ours"], c["theirs"]);
                Field {
                    key: id.into(),
                    descriptor: d,
                    value: helios_core::Value::Choice("ours".into()),
                }
            })
            .collect();
        let changes = dry["changes"].as_array().map_or(0, Vec::len);
        let f = crate::dialogs::Form {
            title: self.text(
                Message::new(
                    "gui-workspace-import-review",
                    "Add from { $source }: { $changes } changes, { $conflicts } to decide",
                )
                .with("source", source.as_str())
                .with("changes", changes)
                .with("conflicts", dry["conflicts"].as_array().map_or(0, Vec::len)),
            ),
            fields,
            verb: self.text(Message::new("gui-workspace-import-verb", "Add")),
            command: "workspace.importParts.apply".into(),
        };
        self.form_with(f, json!({ "source": source, "parts": parts }))
    }
}

fn text_field(key: &str, label: &str, value: &str) -> Field {
    Field {
        key: key.into(),
        descriptor: helios_values::Descriptor::text(label, value),
        value: helios_core::Value::Text(value.into()),
    }
}

/// The library settings a form or an agent gives; the query as the
/// search field takes it (`flag:pick`) or written as in a template.
fn library_of(
    args: &Value,
    export: Option<ExportDesc>,
    sort: Option<SortDesc>,
    folder: Option<String>,
    collection: Option<String>,
    views: BTreeMap<String, helios_template::ViewDesc>,
    results: Option<helios_template::ResultsDesc>,
) -> Result<Value, String> {
    let t = |k: &str, default: &str| text(args, k).unwrap_or(default).to_string();
    let source = t("source", "none");
    let import = (source != "none").then(|| ImportDesc {
        source,
        placement: t("placement", "reference"),
        rename: text(args, "rename")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(String::from),
        duplicates: t("duplicates", "skip"),
        suggest_stacks: args["suggest_stacks"].as_bool().unwrap_or(false),
        darktable: args["darktable"].as_bool().unwrap_or(true),
    });
    let query = match &args["query"] {
        Value::Null => None,
        Value::String(typed) => crate::library::query_typed(typed)?,
        written => Some(
            serde_json::from_value::<QueryDesc>(written.clone())
                .map_err(|e| format!("query: {e}"))?,
        )
        .filter(|q| !q.is_empty()),
    };
    let auto_advance = args["auto_advance"].as_bool().unwrap_or(false);
    let compare = args["compare"].as_bool().unwrap_or(false);
    if import.is_none()
        && query.is_none()
        && !auto_advance
        && !compare
        && export.is_none()
        && sort.is_none()
        && folder.is_none()
        && collection.is_none()
        && views.is_empty()
        && results.is_none()
    {
        return Ok(Value::Null);
    }
    Ok(json!(LibraryDesc {
        import,
        query,
        auto_advance,
        compare,
        export,
        sort,
        folder,
        collection,
        views,
        results,
    }))
}

/// What "Save as template" is asked, from an agent's arguments or the
/// review form's values (`keys`, `toolbox`, `library` off leave them out;
/// `ask:<id>` on asks it; `name_fr`, `description_fr` the French text).
fn extract_of(args: &Value) -> Result<Extract, String> {
    let s = |k: &str| text(args, k).unwrap_or_default().trim().to_string();
    let mut translations: BTreeMap<String, Translation> = if args["translations"].is_null() {
        BTreeMap::new()
    } else {
        serde_json::from_value(args["translations"].clone())
            .map_err(|e| format!("translations: {e}"))?
    };
    if !s("name_fr").is_empty() {
        translations.insert(
            "fr".into(),
            Translation {
                name: s("name_fr"),
                description: s("description_fr"),
            },
        );
    }
    let mut without: Vec<Part> = if args["without"].is_null() {
        Vec::new()
    } else {
        serde_json::from_value(args["without"].clone()).map_err(|e| format!("without: {e}"))?
    };
    for p in [Part::Keys, Part::Toolbox, Part::Library] {
        if args[p.name()].as_bool() == Some(false) && !without.contains(&p) {
            without.push(p);
        }
    }
    let mut ask: Option<Vec<String>> = if args["ask"].is_null() {
        None
    } else {
        Some(serde_json::from_value(args["ask"].clone()).map_err(|e| format!("ask: {e}"))?)
    };
    if let Some(o) = args.as_object() {
        for (k, v) in o {
            if let Some(id) = k.strip_prefix("ask:") {
                let list = ask.get_or_insert_with(Vec::new);
                if v.as_bool() == Some(true) {
                    list.push(id.to_string());
                }
            }
        }
    }
    Ok(Extract {
        id: s("id"),
        version: args["version"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1),
        name: s("name"),
        description: s("description"),
        icon: Some(s("icon")).filter(|i| !i.is_empty()),
        translations,
        without,
        ask,
    })
}
