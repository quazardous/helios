//! Helios as egui-pop plugins: its commands declared (run by the host,
//! see `host`), with their keys and menu entries; the system menu's lists
//! (profiles, recent workspaces), filled by list providers when the menu
//! opens; undo and redo held while a change is in progress; the
//! window's frame opening Helios's system menu. Helios's panels are
//! declared by `workbench`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use egui_pop::api::app::{STEP_REDO, STEP_UNDO};
use egui_pop::api::frame::{FramePlugin, STEP_SYSTEM_MENU};
use egui_pop::api::history::{STEP_JUMP, STEP_RESTORE, STEP_UNDO_STEP};
use egui_pop::api::menus::{ListItem, popup_at};
use egui_pop::api::steps::Before;
use egui_pop::api::zones::{self, Block};
use egui_pop::api::{Ctx, Plugin, PluginError};
use egui_pop::core::strings::StrKey;
use egui_pop::model::commands::CommandSpec;
use egui_pop::model::ids::{BlockId, CommandId, MenuId, PluginId};
use egui_pop::model::keymap::Layer;
use egui_pop::model::menus::MenuItem;
use helios_core::Message;
use helios_shell::commands::{CommandSpec as HeliosSpec, Registry};
use serde_json::json;

/// The system menu, opened by the logo (Alt+Space too).
pub const SYSTEM: MenuId = MenuId::from_static("helios.system");
pub const SYSTEM_RECENT: MenuId = MenuId::from_static("helios.system.recent");
pub const SYSTEM_PROFILES: MenuId = MenuId::from_static("helios.system.profiles");
pub const SYSTEM_THEMES: MenuId = MenuId::from_static("helios.system.themes");
/// A parameter's context menu (its path given by the widget).
pub const PARAM: MenuId = MenuId::from_static("helios.param");

pub const COMMANDS: PluginId = PluginId::from_static("helios.commands");
pub const LISTS: PluginId = PluginId::from_static("helios.lists");
pub const HISTORY: PluginId = PluginId::from_static("helios.history");
pub const FRAME: PluginId = PluginId::from_static("helios.frame");

/// What Helios declares beside its commands' registry entries: default
/// keys (with their `when`), menu entries, ticks, icons, commands kept
/// out of the palette.
#[derive(Default)]
pub struct Declarations {
    /// Keys, command, `when`, scope (`crate::keys::Binding`).
    pub keys: Vec<crate::keys::Binding>,
    pub menus: Vec<MenuItem>,
    /// A command's `checked` clause.
    pub checked: BTreeMap<String, String>,
    /// A command's icon, by name in egui-pop's icon registry: shown in
    /// menus, the palette and wherever the command appears.
    pub icons: BTreeMap<String, String>,
    pub hidden: BTreeSet<String>,
}

/// The icons of Helios's commands, by name in egui-pop's icon registry:
/// egui-pop's built-in names where one says what the command does, a
/// Phosphor glyph (`phosphor:<name>`) for the rest. Every command of
/// Helios's registry has one (a theme's `theme.<name>` takes `theme`,
/// set where the themes are declared); egui-pop's own window commands
/// Helios installs take theirs here too.
pub const COMMAND_ICONS: &[(&str, &str)] = &[
    ("activity.show", "phosphor:pulse"),
    ("activity.cancel", "phosphor:x-circle"),
    ("activity.pause", "phosphor:pause"),
    ("activity.resume", "phosphor:play"),
    ("calibrate.open", "phosphor:eyedropper"),
    ("compare.active", "phosphor:check-circle"),
    ("compare.add", "phosphor:plus-circle"),
    ("compare.clear", "phosphor:eraser"),
    ("compare.leave", "phosphor:squares-four"),
    ("compare.next", "chevron-right"),
    ("compare.previous", "chevron-left"),
    ("compare.remove", "phosphor:minus-circle"),
    ("compare.set", "phosphor:square-split-horizontal"),
    ("compare.sync", "phosphor:link"),
    ("controls.catalogue", "phosphor:list-bullets"),
    ("controls.context", "phosphor:crosshair"),
    ("controls.describe", "info"),
    ("controls.find", "search"),
    ("controls.nudge", "phosphor:arrows-left-right"),
    ("controls.reset", "reset"),
    ("controls.reveal", "visible"),
    ("controls.reveal_all", "phosphor:eye"),
    ("controls.set", "phosphor:sliders"),
    ("darkroom.open_in_new_window", "phosphor:app-window"),
    ("decision.accept", "check"),
    ("decision.acceptAbove", "phosphor:checks"),
    ("decision.decide", "phosphor:seal-question"),
    ("decision.list", "phosphor:list-checks"),
    ("edit.resetAll", "reset"),
    ("dialog.answer", "phosphor:chat-text"),
    ("dialog.assumeYes", "phosphor:check-circle"),
    ("dialog.current", "phosphor:app-window"),
    ("gui.record.start", "phosphor:record"),
    ("gui.record.stop", "phosphor:stop"),
    ("gui.snapshot", "phosphor:camera"),
    ("health.checkNow", "phosphor:heartbeat"),
    ("health.fix", "phosphor:wrench"),
    ("health.ignore", "phosphor:bell-slash"),
    ("helios.app.reimport", "phosphor:folder-plus"),
    ("helios.app.reimport.folders", "folder"),
    ("helios.library.choose", "phosphor:folder-open"),
    ("helios.library.retry", "phosphor:arrow-clockwise"),
    ("helios.library.select", "phosphor:selection"),
    ("helios.library.switch", "phosphor:folders"),
    ("helios.library.unreachable.state", "phosphor:plugs"),
    ("helios.quit.confirmed", "phosphor:sign-out"),
    ("helios.quit.unsaved", "phosphor:floppy-disk"),
    ("helios.setUp", "phosphor:wrench"),
    ("helios.window.main", "phosphor:app-window"),
    ("help.health", "phosphor:first-aid"),
    ("import.addSource", "phosphor:folder-plus"),
    ("import.disconnect", "phosphor:plugs"),
    ("import.history.again", "phosphor:arrow-clockwise"),
    ("renditions.regenerate", "phosphor:arrow-clockwise"),
    ("send.to", "phosphor:paper-plane-tilt"),
    ("import.history.list", "phosphor:clock-counter-clockwise"),
    ("import.reconnect", "phosphor:plugs-connected"),
    ("import.signOut", "phosphor:sign-out"),
    ("import.sources.add", "phosphor:plus-circle"),
    ("init.apply", "phosphor:check-circle"),
    ("init.libraryFolder", "folder"),
    ("keymap.package", "phosphor:package"),
    ("keymap.package.remove", "delete"),
    ("library.collection", "phosphor:bookmarks"),
    ("library.collection.add", "phosphor:bookmark-simple"),
    ("library.collection.create", "plus"),
    ("library.collection.delete", "delete"),
    ("library.collection.list", "phosphor:list"),
    ("library.collection.move", "phosphor:folder-simple-plus"),
    ("library.collection.remove", "minus"),
    ("library.collection.rename", "phosphor:pencil-simple"),
    ("library.collection.rules", "phosphor:funnel"),
    ("library.collection.rules.edit", "phosphor:tree-structure"),
    ("library.chooseFolder", "folder"),
    ("library.compare", "phosphor:square-split-horizontal"),
    ("library.copyFiles", "copy"),
    ("library.deleteRejected", "phosphor:trash-simple"),
    ("library.duplicate", "phosphor:copy"),
    ("library.duplicateOriginal", "phosphor:file-dashed"),
    ("library.emptyTrash", "phosphor:trash"),
    ("library.explorer", "phosphor:tree-structure"),
    ("library.browse", "phosphor:folder-open"),
    ("library.export", "phosphor:export"),
    ("library.files.pair", "phosphor:link-simple"),
    ("library.files.unpair", "phosphor:link-simple-break"),
    ("library.fitCameraLook", "phosphor:camera"),
    ("library.folder", "folder"),
    ("library.importFiles", "phosphor:tray-arrow-down"),
    ("library.importSession", "phosphor:clock-counter-clockwise"),
    ("library.show", "phosphor:images"),
    ("library.importSource", "phosphor:tray-arrow-down"),
    ("library.importWindow", "phosphor:tray-arrow-down"),
    ("library.importAutomatic.pause", "phosphor:pause"),
    ("library.filter.advanced", "phosphor:sliders-horizontal"),
    ("library.filter.apply", "phosphor:funnel"),
    ("library.filter.clear", "phosphor:funnel-x"),
    ("library.filter.set", "phosphor:funnel-simple"),
    ("library.filter.pin", "phosphor:push-pin"),
    ("library.filter.recent", "phosphor:list-bullets"),
    ("library.filter.switch", "phosphor:clock-counter-clockwise"),
    ("library.importWith", "phosphor:tray-arrow-down"),
    ("library.keyword", "phosphor:tree-structure"),
    ("library.keyword.add", "phosphor:tag"),
    ("library.keyword.list", "phosphor:list-bullets"),
    ("library.keyword.merge", "phosphor:arrows-merge"),
    ("library.keyword.remove", "phosphor:x-circle"),
    ("library.keyword.rename", "phosphor:pencil-simple"),
    ("library.keyword.synonyms", "phosphor:tag"),
    ("library.marks.copy", "phosphor:copy-simple"),
    ("library.metadata.get", "phosphor:info"),
    ("library.metadata.set", "phosphor:note-pencil"),
    ("library.metadata.template.apply", "phosphor:stamp"),
    ("library.metadata.template.delete", "phosphor:trash"),
    ("library.metadata.template.list", "phosphor:list-bullets"),
    ("library.metadata.save", "phosphor:floppy-disk"),
    ("library.renameFiles", "phosphor:textbox"),
    ("library.moveToFolder", "phosphor:folder-simple-dashed"),
    ("library.findMissingFolder", "phosphor:magnifying-glass"),
    ("library.metadata.template.save", "phosphor:floppy-disk"),
    ("library.marks.paste", "phosphor:stamp"),
    ("library.openFolder", "folder"),
    ("library.pasteFiles", "paste"),
    ("library.pane.copy", "phosphor:copy"),
    ("library.pane.move", "phosphor:arrow-right"),
    ("library.pane.switch", "phosphor:arrows-left-right"),
    ("library.quick.add", "phosphor:bookmark-simple"),
    ("library.quick.clear", "phosphor:broom"),
    ("library.quick.create", "plus"),
    ("library.quick.delete", "delete"),
    ("library.quick.list", "phosphor:list"),
    ("library.quick.move", "phosphor:arrow-right"),
    ("library.quick.open", "phosphor:plus-square"),
    ("library.quick.remove", "minus"),
    ("library.quick.rename", "phosphor:pencil-simple"),
    ("library.quick.saveAs", "phosphor:floppy-disk"),
    ("library.quick.target", "phosphor:target"),
    ("library.quick.toggle", "phosphor:lightning"),
    ("library.remove", "phosphor:minus-circle"),
    ("library.removeVersion", "phosphor:eraser"),
    ("library.restore", "phosphor:arrow-u-up-left"),
    ("library.resetRotation", "phosphor:arrow-u-up-left"),
    ("library.rotateLeft", "phosphor:arrow-counter-clockwise"),
    ("library.rotateRight", "phosphor:arrow-clockwise"),
    ("library.runWorkshop", "phosphor:play"),
    ("library.scanFolder", "phosphor:arrows-clockwise"),
    ("library.select.invert", "phosphor:selection-inverse"),
    ("library.select.none", "phosphor:selection-slash"),
    ("library.select.similar", "phosphor:selection-plus"),
    ("library.sort", "phosphor:sort-ascending"),
    ("library.stack.group", "phosphor:stack"),
    ("library.stack.top", "phosphor:arrow-line-up"),
    ("library.stack.ungroup", "phosphor:stack-minus"),
    ("library.storage", "phosphor:hard-drives"),
    ("library.trash", "phosphor:trash"),
    ("library.view.close", "close"),
    ("library.view.link", "phosphor:link"),
    ("library.view.open", "phosphor:plus-square"),
    ("library.view.selection", "phosphor:selection"),
    ("library.view.set", "phosphor:rows"),
    ("library.window", "phosphor:images-square"),
    ("macro.dissolve", "phosphor:selection-slash"),
    ("macro.fold", "phosphor:package"),
    ("macro.interface", "phosphor:sliders-horizontal"),
    ("macro.make", "phosphor:selection-plus"),
    ("macro.open", "phosphor:arrow-square-in"),
    ("macro.publish", "phosphor:upload-simple"),
    ("macro.toggle", "phosphor:arrows-in-simple"),
    ("macro.upgrade", "phosphor:arrow-circle-up"),
    ("mask.add.circle", "circle"),
    ("mask.add.ellipse", "phosphor:circle-dashed"),
    ("mask.add.gradient", "phosphor:gradient"),
    ("mask.add.parametric", "phosphor:faders"),
    ("mask.add.path", "phosphor:pen-nib"),
    ("mask.cancel", "close"),
    ("mask.handle.move", "phosphor:arrows-out-cardinal"),
    ("mask.member.delete", "delete"),
    ("mask.member.invert", "phosphor:selection-inverse"),
    ("mask.member.lock", "lock"),
    ("mask.member.move", "phosphor:arrows-down-up"),
    ("mask.member.opacity", "phosphor:drop-half"),
    ("mask.member.rename", "phosphor:pencil-simple"),
    ("mask.paste", "phosphor:clipboard-text"),
    ("mask.path.close", "phosphor:polygon"),
    ("mask.point.add", "phosphor:plus-circle"),
    ("mask.point.remove", "phosphor:minus-circle"),
    ("mask.point.smooth", "phosphor:bezier-curve"),
    ("mask.select", "phosphor:cursor"),
    ("network.add", "phosphor:plus-square"),
    ("network.connect", "phosphor:plugs-connected"),
    ("network.delegate", "phosphor:share-network"),
    ("network.disconnect", "phosphor:plugs"),
    ("network.move", "phosphor:arrows-out-cardinal"),
    ("network.paste", "phosphor:clipboard-text"),
    ("network.remove", "delete"),
    ("node.bypass", "phosphor:power"),
    ("node.reset", "reset"),
    ("notice.details", "info"),
    ("param.copyPath", "copy"),
    ("param.copyValue", "copy"),
    ("param.get", "phosphor:eye"),
    ("param.list", "phosphor:list-dashes"),
    ("param.paste", "phosphor:clipboard-text"),
    ("param.redo", "redo"),
    ("param.reset", "reset"),
    ("param.set", "phosphor:sliders"),
    ("param.undo", "undo"),
    ("param.undoAgent", "phosphor:robot"),
    ("photo.commit", "phosphor:check-circle"),
    ("photo.history", "phosphor:clock-counter-clockwise"),
    ("photo.show", "phosphor:monitor"),
    ("profile.export", "phosphor:export"),
    ("profile.import", "phosphor:tray-arrow-down"),
    ("profile.import.apply", "check"),
    ("profile.resolved", "phosphor:list-magnifying-glass"),
    ("profile.use", "phosphor:user-switch"),
    ("scopes.histogram", "phosphor:chart-bar"),
    ("scopes.linear", "phosphor:chart-line"),
    ("scopes.parade", "phosphor:chart-bar-horizontal"),
    ("scopes.stops", "phosphor:aperture"),
    ("scopes.waveform", "phosphor:waveform"),
    ("storage.nodes.add", "phosphor:plus-circle"),
    ("subworkspace.delete", "delete"),
    ("subworkspace.enter", "phosphor:arrow-square-in"),
    ("theme.exportMerged", "phosphor:export"),
    ("theme.select", "theme"),
    ("vault.autoAdvance", "phosphor:fast-forward"),
    ("vault.flag.none", "phosphor:flag"),
    ("vault.flag.pick", "check"),
    ("vault.flag.reject", "close"),
    ("vault.label.blue", "phosphor:tag"),
    ("vault.label.green", "phosphor:tag"),
    ("vault.label.purple", "phosphor:tag"),
    ("vault.label.red", "phosphor:tag"),
    ("vault.label.yellow", "phosphor:tag"),
    ("vault.next", "chevron-right"),
    ("vault.previous", "chevron-left"),
    ("vault.rate", "phosphor:star"),
    ("vault.rate.0", "phosphor:eraser"),
    ("vault.rate.1", "phosphor:star"),
    ("vault.rate.2", "phosphor:star"),
    ("vault.rate.3", "phosphor:star"),
    ("vault.rate.4", "phosphor:star"),
    ("vault.rate.5", "phosphor:star"),
    ("vault.reject", "phosphor:prohibit"),
    ("vault.stack.toggle", "phosphor:stack"),
    ("view.culling", "phosphor:image"),
    ("view.library", "phosphor:squares-four"),
    ("view.network", "phosphor:graph"),
    ("viewport.compare", "phosphor:square-split-horizontal"),
    ("viewport.copyImage", "copy"),
    ("viewport.mask.display", "visible"),
    ("viewport.mask.display.off", "hidden"),
    ("viewport.zoom.100", "phosphor:magnifying-glass"),
    ("viewport.zoom.fill", "phosphor:corners-out"),
    ("viewport.zoom.fit", "phosphor:corners-in"),
    ("viewport.zoom.in", "plus"),
    ("viewport.zoom.out", "minus"),
    ("window.close", "window-close"),
    ("window.maximize", "window-maximize"),
    ("window.minimize", "window-minimize"),
    ("workbench.keybindings", "keyboard"),
    ("workbench.quickOpen", "search"),
    ("workbench.quickOpen.go", "phosphor:arrow-right"),
    ("workbench.quit", "phosphor:sign-out"),
    ("workbench.run", "phosphor:play"),
    ("workbench.systemMenu", "menu"),
    ("workshop.aim", "phosphor:target"),
    ("workshop.answer", "phosphor:chat-text"),
    ("workshop.apply", "check"),
    ("workshop.context", "phosphor:book-open"),
    ("workshop.describe", "info"),
    ("workshop.design", "phosphor:pencil-ruler"),
    ("workshop.generalise", "phosphor:tree-structure"),
    ("workshop.propose", "phosphor:lightbulb"),
    ("workshop.review", "phosphor:list-checks"),
    ("workshop.run", "phosphor:play"),
    ("workshop.save", "save"),
    ("workshop.send_proxy", "phosphor:paper-plane-tilt"),
    ("workshop.session", "phosphor:flask"),
    ("workshop.suggest", "phosphor:sparkle"),
    ("workspace.edit", "edit"),
    ("workspace.importParts", "phosphor:tray-arrow-down"),
    ("workspace.importParts.apply", "check"),
    ("workspace.importParts.review", "phosphor:list-checks"),
    ("workspace.library", "phosphor:images-square"),
    ("workspace.new", "plus"),
    ("workspace.open", "folder"),
    ("workspace.parts", "phosphor:puzzle-piece"),
    ("workspace.reset", "reset"),
    ("workspace.saveAsTemplate", "save"),
];

/// The icons of the commands Helios declares for every panel
/// (`<panel>.moveTo`, `.detach`, `.float`, `.dock`), by verb: the same
/// glyph for a verb whatever the panel, as menus show them side by side.
pub const PANEL_COMMAND_ICONS: &[(&str, &str)] = &[
    ("moveTo", "phosphor:layout"),
    ("detach", "phosphor:app-window"),
    ("float", "phosphor:picture-in-picture"),
    ("dock", "phosphor:arrow-square-in"),
];

/// A command's id, checked.
pub fn command_id(id: &str) -> Result<CommandId, PluginError> {
    CommandId::new(id).map_err(|e| PluginError::Failed(e.to_string()))
}

/// A command of Helios's registry as egui-pop declares it: its `when`,
/// the tick and palette visibility Helios gives it, whether it carries
/// private data ([`crate::privacy`]), whether an agent asks the user
/// before it runs ([`crate::destructive`]), and its arguments' schema
/// ([`crate::schemas`]).
pub fn declared(spec: &HeliosSpec, d: &Declarations) -> Result<CommandSpec, PluginError> {
    let mut s =
        CommandSpec::new(command_id(&spec.id)?, &spec.title, &spec.category).when(&spec.when);
    if let Some(c) = d.checked.get(&spec.id) {
        s = s.checked(c);
    }
    if let Some(icon) = d.icons.get(&spec.id) {
        s = s.icon(icon);
    }
    if d.hidden.contains(&spec.id) {
        s = s.hidden();
    }
    if spec.read_only {
        s = s.read_only();
    }
    if crate::privacy::is_private(&spec.id) {
        s = s.private();
    }
    if spec.dry_run {
        // Declared in its arguments, as egui-pop's commands declare it:
        // the window commands let a dry run through to it alone.
        s = s.args(serde_json::json!({ "dry_run": false }));
    } else if let Some(schema) = crate::schemas::schema(&spec.id) {
        s = s.schema(schema);
    }
    if crate::destructive::is_destructive(&spec.id) {
        s = s.destructive();
    }
    for (arg, value) in crate::destructive::destructive_if(&spec.id) {
        s = s.destructive_if(arg, serde_json::json!(value));
    }
    if !crate::destructive::is_for_agents(&spec.id) {
        s = s.no_agent();
    }
    Ok(s)
}

/// Every command of Helios's registry, declared to egui-pop: its menus,
/// palette, keymap and traces see them, and the host runs them. A command
/// registered later is declared on its own (`Shell::register`).
pub struct Commands {
    pub registry: Arc<Mutex<Registry>>,
    pub declarations: Rc<RefCell<Declarations>>,
}

impl Plugin for Commands {
    fn id(&self) -> PluginId {
        COMMANDS
    }

    fn title(&self) -> String {
        "Helios".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        let d = self.declarations.borrow();
        let specs: Vec<_> = self
            .registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .specs()
            .cloned()
            .collect();
        for spec in specs {
            ctx.declare(declared(&spec, &d)?)?;
        }
        for (keys, command, when, scope) in &d.keys {
            let scope = egui_pop::model::keymap::KeyScope::parse(scope)
                .map_err(|e| PluginError::Failed(format!("`{keys}` on {command}: {e}")))?;
            let options = egui_pop::model::keymap::BindOptions {
                scope,
                ..Default::default()
            };
            ctx.keybinding_with(keys, command_id(command)?, when, Layer::Default, options)?;
        }
        for item in &d.menus {
            ctx.menu_item(item.clone())?;
        }
        Ok(())
    }
}

/// Where the system menu's lists come from.
#[derive(Clone, Debug, Default)]
pub struct ListSource {
    pub profiles_dir: PathBuf,
    /// The importers installed, File > Import from's entries.
    pub importers: Vec<crate::importers::Entry>,
}

/// The lists of the system menu, filled by egui-pop's list providers.
pub const PROFILES_LIST: &str = "helios.profiles";
pub const RECENT_LIST: &str = "helios.recent";

/// The lists of Helios's menus, asked for each time a menu opens: the
/// saved profiles (the one in use ticked) and the recent workspaces in the
/// system menu, and the commands of a row's menu in the Masks panel under
/// their short labels, in the interface's language.
pub struct Lists {
    pub source: Rc<RefCell<ListSource>>,
    /// The importers' labels are translated through it.
    pub i18n: egui_pop::i18n::I18n,
}

impl Plugin for Lists {
    fn id(&self) -> PluginId {
        LISTS
    }

    fn title(&self) -> String {
        "Helios lists".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        ctx.menu_item(MenuItem::list(SYSTEM_PROFILES, "1", 0, PROFILES_LIST))?;
        ctx.menu_item(MenuItem::list(SYSTEM_RECENT, "1", 0, RECENT_LIST))?;
        let source = self.source.clone();
        let use_profile = command_id("profile.use")?;
        ctx.list_provider(PROFILES_LIST, move |_, cx| {
            let dir = source.borrow().profiles_dir.clone();
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    e.file_name()
                        .to_str()?
                        .strip_suffix(".helios-profile")
                        .map(String::from)
                })
                .collect();
            if !names.contains(&"default".to_string()) {
                names.push("default".into());
            }
            names.sort();
            names
                .iter()
                .map(|n| {
                    ListItem::new(n, use_profile.clone(), json!({ "name": n }))
                        .checked(cx.get("heliosProfile") == n)
                })
                .collect()
        });
        // A row's menu in the Masks panel: the commands act on the row
        // (its key comes with the menu's arguments), each under a verb.
        ctx.menu_item(MenuItem::list(
            crate::mask_tree::ROW_MENU,
            "1_member",
            0,
            crate::mask_tree::ROW_LIST,
        ))?;
        ctx.menu_item(MenuItem::list(
            crate::mask_tree::ROW_MENU_ADD,
            "1",
            0,
            crate::mask_tree::ROW_ADD_LIST,
        ))?;
        ctx.list_provider(crate::mask_tree::ROW_LIST, |app, _| {
            labelled(crate::mask_tree::row_entries(&app.egui()))
        });
        // Edit > the Library's selection and marks commands (declared in
        // `Shell::declare_menus`), under their short labels.
        ctx.list_provider(crate::library::SELECT_LIST, |app, _| {
            library_entries(&app.egui(), crate::library::select_entries())
        });
        ctx.list_provider(crate::library::SIMILAR_LIST, |app, _| {
            library_entries(&app.egui(), crate::library::similar_entries())
        });
        ctx.list_provider(crate::library::MARKS_LIST, |app, _| {
            library_entries(&app.egui(), crate::library::marks_entries())
        });
        ctx.list_provider(crate::mask_tree::ROW_ADD_LIST, |app, _| {
            labelled(crate::mask_tree::add_entries(&app.egui()))
        });
        // File > Import from: an entry per importer, its label in the
        // interface's language (the plugin's catalogues).
        ctx.menu_item(MenuItem::list(
            crate::importers::MENU,
            "1",
            0,
            crate::importers::LIST,
        ))?;
        let (source, i18n) = (self.source.clone(), self.i18n.clone());
        let import_with = command_id(crate::importers::COMMAND)?;
        ctx.list_provider(crate::importers::LIST, move |_, _| {
            source
                .borrow()
                .importers
                .iter()
                .map(|e| {
                    ListItem::new(
                        &helios_i18n::message(&i18n, &e.message()),
                        import_with.clone(),
                        json!({ "plugin": e.plugin, "importer": e.importer }),
                    )
                })
                .collect()
        });
        let open = command_id("workspace.open")?;
        ctx.list_provider(RECENT_LIST, move |_, _| {
            let recent = crate::shell::recent_workspaces();
            if recent.is_empty() {
                return vec![
                    ListItem::new("No recent workspace", open.clone(), json!(null)).disabled(),
                ];
            }
            recent
                .iter()
                .map(|p| {
                    ListItem::new(&p.display().to_string(), open.clone(), json!({ "path": p }))
                })
                .collect()
        });
        Ok(())
    }
}

/// Menu entries from labels and command ids, run without arguments of
/// their own (the menu's are given to them).
/// The Library's menu entries as a list's, each labelled in the language
/// of `ctx`, with its command's arguments.
fn library_entries(
    ctx: &egui::Context,
    entries: impl IntoIterator<Item = crate::library::MenuEntry>,
) -> Vec<ListItem> {
    entries
        .into_iter()
        .filter_map(|(label, id, args)| {
            let id = CommandId::new(id).ok()?;
            Some(ListItem::new(&crate::i18n::text(ctx, label), id, args))
        })
        .collect()
}

fn labelled<C: AsRef<str>>(entries: Vec<(String, C)>) -> Vec<ListItem> {
    entries
        .into_iter()
        .filter_map(|(label, id)| {
            let id = CommandId::new(id.as_ref()).ok()?;
            Some(ListItem::new(&label, id, serde_json::Value::Null))
        })
        .collect()
}

/// Undo, redo and a jump wait for a change in progress: while a gesture
/// (a drag) holds values, egui-pop's `edit.undo`, `edit.redo`,
/// `edit.jump`, `edit.undo_step` and `edit.restore` steps (the keys, the
/// History panel, the agents' `history.*`) are vetoed, with the reason, rather than undoing under
/// the user's hand.
pub struct History {
    pub values: Arc<Mutex<helios_values::Store>>,
    /// The catalogues a refusal is said through.
    pub i18n: egui_pop::i18n::I18n,
}

impl Plugin for History {
    fn id(&self) -> PluginId {
        HISTORY
    }

    fn title(&self) -> String {
        "Helios history".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        for step in [
            STEP_UNDO,
            STEP_REDO,
            STEP_JUMP,
            STEP_UNDO_STEP,
            STEP_RESTORE,
        ] {
            let (values, i18n) = (self.values.clone(), self.i18n.clone());
            ctx.before(step, move |_, _| {
                let v = values.lock().unwrap_or_else(PoisonError::into_inner);
                match v.open_gesture() {
                    Some(g) => Before::Veto(helios_i18n::message(
                        &i18n,
                        &Message::new("gui-gesture-in-progress", "{ $gesture } is in progress")
                            .with("gesture", g.to_string()),
                    )),
                    None => Before::Go,
                }
            });
        }
        Ok(())
    }
}

/// The window's frame is egui-pop's (`FramePlugin`): its title bar, its
/// edges and the steps of its buttons. The start of the bar is the
/// frame's: the menu button, Helios's logo (`FramePlugin::logo`, given
/// where the frame plugin is added) and the application's name. Its system menu (the bar's menu button, a
/// right click on the caption, `Alt+Space`) is Helios's, opened as a
/// popup where the frame asks: the `frame.system_menu` step is replaced.
/// Helios's status line is a block of egui-pop's status bar, beside its
/// jobs item; its global items (jobs, decisions, profile) are a block of
/// the bar's `CAPTION` zone, kept in full screen (`crate::caption`).
pub struct Frame {
    pub status: crate::jobs::Status,
    /// The shell's menus of commands, a block of the `WINDOW_OVERLAYS`
    /// zone: each window draws the one asked from it.
    pub(crate) menus: crate::shell::menus::Menus,
}

/// Helios's status line in the status bar (keys pending, a recording,
/// the last note).
pub const BLOCK_STATUS: BlockId = BlockId::from_static("helios.frame.status");

/// The logo, decoded once per context.
pub(crate) fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("helios.logo");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let png = include_bytes!("../../../packaging/linux/icons/io.github.quazardous.Helios-64.png");
    let rgba = image::load_from_memory(png)
        .expect("the bundled logo decodes")
        .into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let picture = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    let t = ctx.load_texture("helios.logo", picture, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// The logo as the frame's image: the bundled texture, decoded once
/// (`FramePlugin::logo`).
pub(crate) fn logo_image(ctx: &egui::Context) -> egui::ImageSource<'static> {
    egui::ImageSource::Texture(egui::load::SizedTexture::from_handle(&logo(ctx)))
}

impl Plugin for Frame {
    fn id(&self) -> PluginId {
        FRAME
    }

    fn title(&self) -> String {
        "Helios frame".into()
    }

    fn requires(&self) -> Vec<PluginId> {
        vec![FramePlugin::default().id()]
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        ctx.block(
            zones::STATUS_BAR,
            Block::add(
                BLOCK_STATUS,
                100,
                crate::jobs::status_block(self.status.clone()),
            ),
        );
        ctx.block(
            zones::CAPTION,
            Block::add(
                crate::caption::BLOCK,
                100,
                crate::caption::block(self.status.clone()),
            ),
        );
        ctx.block(zones::WINDOW_OVERLAYS, self.menus.block());
        ctx.replace(STEP_SYSTEM_MENU, |app, args| {
            let x = args["x"].as_f64().unwrap_or(0.0) as f32;
            let y = args["y"].as_f64().unwrap_or(0.0) as f32;
            let open = popup_at(app, &SYSTEM, egui::pos2(x, y));
            Ok(json!({ "open": open, "menu": SYSTEM }))
        });
        Ok(())
    }
}

pub const WINDOW_MENU: PluginId = PluginId::from_static("helios.windowMenu");

/// The View and Window menus as Helios lays them out (the owner's
/// structure, 2026-11-17): View holds what is shown (the palette, the
/// activity, the theme and zoom, full screen); Window holds where things
/// are: Panels ▸, a checklist of every panel, ticked while it shows, and
/// Studio ▸ (egui-pop's layout menu: the areas, the saved studios, saving
/// one, the side bars' sides), then the OS windows.
///
/// - A panel of the checklist opens through egui-pop's
///   `workbench.panel.open` (`pop.panel.open`, `place: "last"`), its
///   `origin` filled in with the window whose menu ran it: where rule A
///   sends it ([`crate::panel_home`]), never a window closed; ticked, it
///   closes.
/// - Its sections follow the panels' kind (`PanelSpec::kind`): those that
///   show (view and mixed panels), then those that edit, then "New
///   `<panel>`" for the panels opened many times.
/// - egui-pop's area toggles, its layout submenu and its "New `<panel>`"
///   entries leave View for Window.
///
/// egui-pop's window switcher, which Helios does not offer: Switch to
/// window… (`window.pick`) leaves the Window menu, and it and
/// `window.switch` leave the palette. The Window menu keeps Helios's
/// windows and the list of open ones (whose entries run `window.switch`,
/// still there for them and for agents).
pub struct WindowMenu;

/// The Studio's words for egui-pop's arrangements (the owner's
/// "Studio > panel > tool"): Window ▸ Studio's "Save the Studio layout
/// as…", the save dialog's title and button, the name it suggests.
pub const STUDIO_WORDS: egui_pop::api::arrangements::ArrangementStrings =
    egui_pop::api::arrangements::ArrangementStrings::new(
        StrKey::new("gui-studio-save-as", "Save the Studio layout as…"),
        StrKey::new("gui-studio-save-title", "Save the Studio layout"),
        StrKey::new("gui-studio-save-verb", "Save the layout"),
        StrKey::new("gui-studio-suggested", "Studio layout { $n }"),
    );

/// Window ▸ Panels: the checklist of every panel.
pub const MENU_PANELS: MenuId = MenuId::from_static("helios.window.panels");
/// Its panels that show (view and mixed panels), by title.
pub const LIST_PANELS_VIEWS: &str = "helios.panels.views";
/// Its panels that edit (control panels), by title.
pub const LIST_PANELS_CONTROLS: &str = "helios.panels.controls";
/// Window ▸ Studio: the areas, the saved studios, saving the current one,
/// the side bars' sides.
pub const MENU_STUDIO: MenuId = MenuId::from_static("helios.window.studio");
/// egui-pop's layout menu's lists (`layout_controls`), by group: the
/// saved arrangements, saving the current one, the primary side bar's
/// side, the bottom panel's width.
const STUDIO_LISTS: [(&str, &str); 4] = [
    ("2_studios", "workbench.layout.arrangements"),
    ("3_save", "workbench.layout.save"),
    ("4_side_bar", "workbench.layout.side_bar"),
    ("5_panel", "workbench.layout.panel"),
];
/// The View menu's group egui-pop puts its layout entries in (the area
/// toggles, Customize layout ▸, the arrangements), moved to Window.
const VIEW_LAYOUT_GROUP: &str = "3_layout";

/// The checklist's entries for the panels of one section: every declared
/// panel but the bare ones, ticked while shown; a shown one closes, a
/// closed one opens where it was.
fn panel_entries(app: &egui_pop::api::app::AppHandle, controls: bool) -> Vec<ListItem> {
    use egui_pop::api::workbench::panel_menu::{CMD_PANEL_CLOSE, CMD_PANEL_OPEN};
    use egui_pop::model::panels::PanelKind;
    let mut out: Vec<(String, ListItem)> = app
        .panels()
        .into_iter()
        .filter(|s| !s.bare && (s.kind == PanelKind::Control) == controls)
        .map(|s| {
            let title = panel_label(app, &s);
            let shown = app.panel_visible(&s.id);
            let item = if shown {
                ListItem::new(&title, CMD_PANEL_CLOSE, json!({ "panel": s.id }))
            } else {
                ListItem::new(
                    &title,
                    CMD_PANEL_OPEN,
                    json!({ "panel": s.id, "place": "last" }),
                )
            };
            (title, item.checked(shown))
        })
        .collect();
    out.sort_by_key(|(title, _)| title.to_lowercase());
    out.into_iter().map(|(_, item)| item).collect()
}

/// A panel's title as menus show it, in the interface's language: an
/// instance not renamed reads its kind's title and its number
/// ("Compare 2").
fn panel_label(
    app: &egui_pop::api::app::AppHandle,
    spec: &egui_pop::model::panels::PanelSpec,
) -> String {
    let ctx = app.egui();
    if spec.id.is_instance() {
        match app
            .layout()
            .instance(&spec.id)
            .and_then(|i| i.title.clone())
        {
            Some(t) => t,
            None => format!(
                "{} {}",
                egui_pop::core::strings::panel_title(&ctx, spec.id.kind().as_str(), &spec.title),
                spec.id.instance_number()
            ),
        }
    } else {
        egui_pop::core::strings::panel_title(&ctx, spec.id.as_str(), &spec.title)
    }
}

/// View ▸ Zen's list: one entry, [`zen_label`]. The list stays while
/// egui-pop names a checkable menu row by its declared title for
/// assistive technology, not by `pop.command.label`.
pub const LIST_ZEN: &str = "helios.zen";

/// "Zen: Compare": zen mode's title, naming the panel it shows, or would
/// show now ([`AppHandle::zen_target`], the choice `workbench.zen` itself
/// makes, so the label and the result cannot disagree): the focused
/// view, the panel Helios names on `pop.zen.panel`, else the centre's
/// active tab ("Zen: Library"). "Zen: centre" only with no tab in the
/// centre. Helios answers it on `pop.command.label`
/// ([`crate::display_surfaces::listen_zen_label`]), so the View menu's
/// entry and the shortcut's tooltip read it.
///
/// [`AppHandle::zen_target`]: egui_pop::api::app::AppHandle::zen_target
pub fn zen_label(app: &egui_pop::api::app::AppHandle) -> String {
    let ctx = app.egui();
    let panel = if app.zen() {
        app.zen_panel()
    } else {
        app.zen_target()
    }
    .or_else(|| {
        app.layout()
            .active_in(egui_pop::model::panels::Area::Center)
            .first()
            .map(|p| (*p).clone())
    });
    let title = panel.and_then(|p| {
        app.panels()
            .into_iter()
            .find(|s| s.id == p)
            .map(|s| panel_label(app, &s))
    });
    match title {
        Some(t) => egui_pop::core::strings::tr_args(&ctx, &ZEN_ON, &[("panel", &t)]),
        None => egui_pop::core::strings::tr(&ctx, &ZEN_CENTRE),
    }
}

/// View ▸ Culling strip's list: one entry, ticked while a culling strip
/// is open ([`strip_entry`]).
pub const LIST_STRIP: &str = "helios.cullingStrip";

/// The culling strip's View entry.
const STRIP_ENTRY: StrKey = StrKey::new("gui-view-culling-strip", "Culling strip");

/// View ▸ Culling strip: opens a culling strip under Compare
/// (`library.view.open` with `strip`), or closes the one open
/// (`library.view.close`), ticked while one is.
pub fn strip_entry(app: &egui_pop::api::app::AppHandle) -> ListItem {
    use crate::library_views::{CLOSE_COMMAND, OPEN_COMMAND, open_strips};
    let label = egui_pop::core::strings::tr(&app.egui(), &STRIP_ENTRY);
    let item = match open_strips(app).into_iter().next() {
        Some(view) => ListItem::new(
            &label,
            CommandId::from_static(CLOSE_COMMAND),
            json!({ "view": view }),
        )
        .checked(true),
        None => ListItem::new(
            &label,
            CommandId::from_static(OPEN_COMMAND),
            json!({ "strip": true }),
        ),
    };
    item.icon("phosphor:film-strip")
}

/// Zen's entry naming its panel.
const ZEN_ON: StrKey = StrKey::new("gui-zen-panel", "Zen: { $panel }");
/// Zen's entry when the centre has no tab to name.
const ZEN_CENTRE: StrKey = StrKey::new("gui-zen-centre", "Zen: centre");

/// The switcher's commands, kept out of Helios's menus and palette.
pub const SWITCHER: [CommandId; 2] = [
    egui_pop::api::windows::CMD_PICK,
    egui_pop::api::windows::CMD_SWITCH,
];

impl Plugin for WindowMenu {
    fn id(&self) -> PluginId {
        WINDOW_MENU
    }

    fn title(&self) -> String {
        "Helios window menu".into()
    }

    fn requires(&self) -> Vec<PluginId> {
        vec![egui_pop::api::windows::WindowsPlugin.id()]
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        use egui_pop::api::app::MENU_VIEW;
        use egui_pop::api::hooks::Hook;
        use egui_pop::api::layout_controls::TOGGLES;
        use egui_pop::api::windows::{CMD_PICK, MENU_WINDOW};
        use egui_pop::api::workbench::CMD_ZEN;
        use egui_pop::api::workbench::panel_menu::LIST_NEW_INSTANCES;
        use egui_pop::model::ids::HookId;
        use egui_pop::model::menus::Item;
        // View keeps what is shown; where the panels are goes to Window.
        ctx.hook(Hook::menu(
            HookId::from_static("helios.viewMenu.noLayout"),
            MENU_VIEW,
            |items| {
                items.retain(|item| {
                    item.group != VIEW_LAYOUT_GROUP
                        && !matches!(&item.item, Item::List { name } if name == LIST_NEW_INSTANCES)
                });
            },
        ))?;
        // View ▸ Zen names the panel zen will show ("Zen: Compare"): the
        // entry becomes a list of one, labelled each time the menu opens.
        ctx.hook(Hook::menu(
            HookId::from_static("helios.viewMenu.zenNamed"),
            MENU_VIEW,
            |items| {
                for item in items.iter_mut() {
                    if matches!(&item.item, Item::Command { id, .. } if *id == CMD_ZEN) {
                        item.item = Item::List {
                            name: LIST_ZEN.to_string(),
                        };
                    }
                }
            },
        ))?;
        ctx.list_provider(LIST_ZEN, |app, _| {
            vec![ListItem::new(&zen_label(app), CMD_ZEN, json!({})).checked(app.zen())]
        });
        // View ▸ Culling strip, beside the photo's entries.
        ctx.menu_item(MenuItem::list(MENU_VIEW, "2_photo", 10, LIST_STRIP))?;
        ctx.list_provider(LIST_STRIP, |app, _| vec![strip_entry(app)]);
        ctx.menu_item(MenuItem::submenu(
            MENU_WINDOW,
            "0_panels",
            0,
            MENU_PANELS,
            "Panels",
        ))?;
        ctx.menu_item(MenuItem::submenu(
            MENU_WINDOW,
            "0_panels",
            1,
            MENU_STUDIO,
            "Studio",
        ))?;
        // Studio ▸ holds egui-pop's layout menu's entries (its submenu
        // keeps egui-pop's own label, so Helios names its own): the
        // areas, then its lists.
        for (order, (_, command, key)) in TOGGLES.into_iter().enumerate() {
            ctx.menu_item(
                MenuItem::command(MENU_STUDIO, "1_areas", order as i32, command).checked(key),
            )?;
        }
        for (group, list) in STUDIO_LISTS {
            ctx.menu_item(MenuItem::list(MENU_STUDIO, group, 0, list))?;
        }
        // First, Open panel… (Ctrl+Shift+O): every panel in the palette,
        // the one chosen opened where it was.
        ctx.menu_item(MenuItem::command(
            MENU_PANELS,
            "0_pick",
            0,
            egui_pop::api::workbench::panel_menu::CMD_PANEL_PICK,
        ))?;
        ctx.menu_item(MenuItem::list(MENU_PANELS, "1_views", 0, LIST_PANELS_VIEWS))?;
        ctx.menu_item(MenuItem::list(
            MENU_PANELS,
            "2_controls",
            0,
            LIST_PANELS_CONTROLS,
        ))?;
        ctx.menu_item(MenuItem::list(MENU_PANELS, "3_new", 0, LIST_NEW_INSTANCES))?;
        ctx.list_provider(LIST_PANELS_VIEWS, |app, _| panel_entries(app, false));
        ctx.list_provider(LIST_PANELS_CONTROLS, |app, _| panel_entries(app, true));
        ctx.hook(Hook::menu(
            HookId::from_static("helios.windowMenu.noSwitcher"),
            MENU_WINDOW,
            |items| {
                items.retain(
                    |item| !matches!(&item.item, Item::Command { id, .. } if *id == CMD_PICK),
                );
            },
        ))?;
        ctx.hook(Hook::palette(
            HookId::from_static("helios.palette.noSwitcher"),
            |entries| entries.retain(|e| !SWITCHER.contains(&e.command)),
        ))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::COMMAND_ICONS;

    #[test]
    fn every_command_icon_resolves() {
        assert!(
            egui_pop::core::icon::registry::phosphor_available(),
            "Helios builds egui-pop with its `phosphor` feature"
        );
        for (id, icon) in COMMAND_ICONS {
            assert!(
                egui_pop::core::icon::registry::is_known(icon),
                "{id}: `{icon}` is not in egui-pop's icon registry"
            );
        }
        for (verb, icon) in super::PANEL_COMMAND_ICONS {
            assert!(
                egui_pop::core::icon::registry::is_known(icon),
                "<panel>.{verb}: `{icon}` is not in egui-pop's icon registry"
            );
        }
        // The Phosphor names are checked, not only the built-in ones.
        assert!(
            COMMAND_ICONS
                .iter()
                .any(|(_, i)| i.starts_with("phosphor:"))
        );
    }

    #[test]
    fn every_panel_has_an_icon_that_resolves() {
        // The folded side bars and the activity bar show it instead of
        // the title's first letter.
        // The experimental panels included.
        let all = crate::Experimental { workshops: true };
        for spec in crate::helios_panels_with(all) {
            let id = spec.id.as_str();
            assert!(!spec.icon.is_empty(), "panel {id} has no icon");
            assert!(
                egui_pop::core::icon::registry::is_known(&spec.icon),
                "panel {id}: `{}` is not in egui-pop's icon registry",
                spec.icon
            );
        }
        // Every icon names a panel Helios declares.
        let ids: Vec<String> = crate::helios_panels_with(all)
            .iter()
            .map(|p| p.id.as_str().to_string())
            .collect();
        for id in crate::panel_registry::PANELS.iter().map(|p| p.id) {
            assert!(ids.iter().any(|p| p == id), "{id} is not a Helios panel");
        }
    }

    #[test]
    fn every_registered_command_has_an_icon_that_resolves() {
        // Helios's registry as the desktop declares it to egui-pop, the
        // experimental panels' commands included: each shows an icon in
        // menus, the palette and toolbars.
        let all = crate::Experimental { workshops: true };
        let shell = crate::Shell::new(crate::helios_panels_with(all), None);
        let declared = shell.app().handle().commands();
        let mut missing = Vec::new();
        for spec in shell.specs() {
            let id = spec.id.as_str();
            let icon = declared
                .iter()
                .find(|(c, _)| c.id.as_str() == id)
                .and_then(|(c, _)| c.icon.clone());
            match icon {
                None => missing.push(id.to_string()),
                Some(icon) => assert!(
                    egui_pop::core::icon::registry::is_known(&icon),
                    "{id}: `{icon}` is not in egui-pop's icon registry"
                ),
            }
        }
        assert!(missing.is_empty(), "commands without an icon: {missing:?}");
    }

    #[test]
    fn every_command_with_an_icon_is_one_of_helios() {
        // A command's English title is `command-<id, dots as dashes>`: an
        // icon on an id no command has would never show. egui-pop's own
        // commands Helios installs (its WindowsPlugin's) take Helios's
        // icon too: their title comes from egui-pop.
        let catalog = include_str!("../../../i18n/en/commands.ftl");
        let close = egui_pop::api::windows::CMD_CLOSE;
        let egui_pop_own = [close.as_str()];
        let mut seen = std::collections::BTreeSet::new();
        for (id, _) in COMMAND_ICONS {
            assert!(seen.insert(*id), "{id} has two icons");
            let key = format!("\ncommand-{} =", id.replace(['.', '_'], "-"));
            assert!(
                catalog.contains(&key) || egui_pop_own.contains(id),
                "{id} is not one of Helios's commands"
            );
        }
    }
}
