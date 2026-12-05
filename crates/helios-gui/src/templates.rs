//! Workspace templates on the desktop (see `docs/templates.md`): the
//! built-in ones, what they may name here (the modules the desktop links,
//! the composites Helios ships, its panels and commands), their text in
//! the interface's language, and a workspace created from one.
//!
//! A workspace made from a template keeps a copy of it, its composites
//! bundled, among the workspace's own files
//! (`<config>/workspaces/<key>/template.helios-template`), named in its
//! `workspace.json`; its layout is written as the workspace's layout
//! document, which egui-pop loads when the workspace opens.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use egui_pop::i18n::I18n;
use egui_pop::model::panels::PanelSpec;
use helios_core::{Graph, ModuleRef, NodeId};
use helios_load::Kind;
use helios_shell::commands::CommandSpec;
use helios_template::{Built, Bundle, Catalogue, Source};
use serde_json::{Value as Json, json};

/// Where a workspace keeps the template it was made from.
pub const TEMPLATE_DIR: &str = helios_template::workspace::ORIGIN_DIR;

/// The built-in templates.
pub fn builtin() -> Vec<Bundle> {
    helios_template::shipped::templates()
}

/// The templates to create a workspace from: the built-in ones, then the
/// user's (`<config>/templates`) that read.
pub fn all(config: &Path) -> Vec<Bundle> {
    let mut all = builtin();
    all.extend(
        helios_template::workspace::user_templates(config)
            .into_iter()
            .filter_map(Result::ok),
    );
    all
}

/// A built-in template by id.
pub fn find(id: &str) -> Option<Bundle> {
    builtin().into_iter().find(|b| b.template.id == id)
}

/// Modules added for this process beside the linked ones, by name.
static ADDED: std::sync::Mutex<Vec<ModuleRef>> = std::sync::Mutex::new(Vec::new());

/// Adds a module to [`modules`] for the rest of this process: one Helios
/// does not link (a test's stand-in for a module not ported yet). A module
/// of the same name is replaced.
pub fn add_module(module: ModuleRef) {
    let mut added = ADDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    added.retain(|m| m.manifest().name != module.manifest().name);
    added.push(module);
}

/// The modules the desktop links and the composites Helios ships: the
/// raw chain the node runs on a raw (levels, white balance, highlights,
/// demosaicing, camera colours), the tools on a picture, the masks; and
/// those added ([`add_module`]).
pub fn modules() -> Catalogue {
    let mut c = helios_modules::desktop().fold(Catalogue::new(), Catalogue::module);
    for module in ADDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
    {
        c = c.module(module.clone());
    }
    for file in helios_template::shipped::composites() {
        c.add_composite(file);
    }
    c
}

/// A file through a workspace's network (`bundle`'s), to show: the graph
/// and the node the viewport shows. A network taking a raw (a raw or an
/// image source) is given a raw file's sensor mosaic with its camera; a
/// network reading only a raw refuses a picture. A raw the network cannot
/// develop (a picture network, a raw that is not a mosaic) shows its
/// embedded preview: exports go through [`develop_file`], which never
/// takes it.
pub fn open_file(path: &Path, bundle: &Bundle) -> Result<(Graph, NodeId), String> {
    through(path, bundle, true, &|_, _| {})
}

/// The stages of an open said as they end: `(done, total)`, first
/// `(0, total)`. A picture is one stage (its decode); a raw developed
/// two (its sensor data decoded, then its network built); a raw shown
/// from its embedded preview one.
pub type Steps<'a> = &'a dyn Fn(u32, u32);

/// As [`open_file`], its stages said to `steps`.
///
/// # Errors
/// As [`open_file`].
pub fn open_file_stepped(
    path: &Path,
    bundle: &Bundle,
    steps: Steps<'_>,
) -> Result<(Graph, NodeId), String> {
    through(path, bundle, true, steps)
}

/// As [`open_file`], for an export: a raw goes through the raw chain or
/// is refused with the reason, never through its embedded preview.
pub fn develop_file(path: &Path, bundle: &Bundle) -> Result<(Graph, NodeId), String> {
    through(path, bundle, false, &|_, _| {})
}

/// As [`develop_file`], its stages said to `steps` ([`Steps`]).
///
/// # Errors
/// As [`develop_file`].
pub fn develop_file_stepped(
    path: &Path,
    bundle: &Bundle,
    steps: Steps<'_>,
) -> Result<(Graph, NodeId), String> {
    through(path, bundle, false, steps)
}

#[expect(
    clippy::disallowed_methods,
    reason = "photo access: decodes the file the layer handed over"
)]
fn through(
    path: &Path,
    bundle: &Bundle,
    preview: bool,
    steps: Steps<'_>,
) -> Result<(Graph, NodeId), String> {
    let catalogue = modules();
    let network = &bundle.template.network;
    let name = &bundle.template.meta.name;
    let raw = Kind::of(path) == Kind::Raw;
    if network.reads_raw() && !raw {
        return Err(format!(
            "{}: “{name}” develops raw files; open this picture in a workspace for pictures",
            path.display(),
        ));
    }
    let built = if raw && network.takes_raw() {
        steps(0, 2);
        let decoded = {
            let _span = helios_core::trace::span("photo.decode", || path.display().to_string());
            helios_load::load(path)
        };
        steps(1, 2);
        let developed = decoded.and_then(|loaded| {
            let _span = helios_core::trace::span("photo.graph", || path.display().to_string());
            let camera = loaded
                .camera
                .ok_or_else(|| format!("{}: no camera to develop it with", path.display()))?
                .to_context();
            bundle.build_with(
                &catalogue,
                Source::Raw {
                    mosaic: &loaded.image,
                    camera: &camera,
                },
                None,
            )
        });
        match developed {
            Ok(built) => {
                steps(2, 2);
                built
            }
            // A raw that is not a mosaic (sRAW, a linear DNG) is shown from
            // its preview where the network takes a picture too.
            Err(_) if preview && !network.reads_raw() => embedded(path, bundle)?,
            Err(e) => return Err(e),
        }
    } else if raw {
        if !preview {
            return Err(format!(
                "{}: “{name}” takes pictures only, its network cannot develop a raw; \
                 export it from a workspace whose network takes raws",
                path.display(),
            ));
        }
        steps(0, 1);
        let built = embedded(path, bundle)?;
        steps(1, 1);
        built
    } else {
        steps(0, 1);
        let loaded = helios_load::load(path)?;
        let built = bundle.build_with(
            &catalogue,
            Source::Picture {
                image: &loaded.image,
                orientation: loaded.orientation,
            },
            None,
        )?;
        steps(1, 1);
        built
    };
    Ok((built.graph, built.view.0))
}

/// A raw's embedded preview through `bundle`'s network, as a picture
/// turned by the raw's EXIF orientation (the preview is stored unturned).
fn embedded(path: &Path, bundle: &Bundle) -> Result<Built, String> {
    let (image, orientation) = helios_load::preview_oriented(path)?;
    let image = image.ok_or_else(|| format!("{}: no preview to show", path.display()))?;
    bundle.build_with(
        &modules(),
        Source::Picture {
            image: &image,
            orientation,
        },
        None,
    )
}

/// The nodes of `graph` that turn the picture by its orientation (a
/// `flip` step: its module reads `photo.orientation`), each with the EXIF
/// orientation tag it is given now.
fn orientation_steps(graph: &Graph) -> Vec<(NodeId, u8)> {
    use helios_photo::camera::fields::ORIENTATION;
    graph
        .ids()
        .filter(|&id| {
            graph
                .manifest(id)
                .ok()
                .flatten()
                .is_some_and(|m| m.context.iter().any(|c| c == ORIENTATION))
        })
        .filter_map(|id| {
            let tag = graph.context(id).ok().flatten()?.get(ORIENTATION)?.as_i64();
            Some((id, tag.and_then(|t| u8::try_from(t).ok()).unwrap_or(1)))
        })
        .collect()
}

/// The EXIF orientation tag the picture of `graph` is turned by now (its
/// first orientation step's), none without such a step.
pub fn orientation(graph: &Graph) -> Option<u8> {
    orientation_steps(graph).first().map(|&(_, tag)| tag)
}

/// Gives every orientation step of `graph` the tag `to` (see
/// [`orientation`]); the steps' other context is kept. Returns whether
/// any changed: a render then shows the picture turned.
///
/// # Errors
/// A node of the graph is gone.
pub fn set_orientation(graph: &mut Graph, to: u8) -> Result<bool, String> {
    use helios_photo::camera::fields::ORIENTATION;
    let mut changed = false;
    for (id, tag) in orientation_steps(graph) {
        if tag == to {
            continue;
        }
        let context = graph
            .context(id)
            .map_err(|e| e.to_string())?
            .cloned()
            .unwrap_or_default()
            .with(ORIENTATION, helios_core::Value::Int(i64::from(to)));
        graph.set_context(id, context).map_err(|e| e.to_string())?;
        changed = true;
    }
    Ok(changed)
}

/// Turns the picture of a graph just built from its file ([`open_file`],
/// [`develop_file`]) by the library's quarter turns clockwise (the
/// vault's `rotation`, `docs/design/library.md` L9): its orientation
/// steps are given the file's orientation composed with the turns
/// ([`helios_vault::rotation::compose`]). The edit is not changed: a turn
/// is the library's, and a `flip` the user set still wins.
///
/// # Errors
/// A node of the graph is gone.
pub fn turn(graph: &mut Graph, turns: u8) -> Result<(), String> {
    if turns.is_multiple_of(4) {
        return Ok(());
    }
    if let Some(exif) = orientation(graph) {
        set_orientation(graph, helios_vault::rotation::compose(exif, turns))?;
    }
    Ok(())
}

/// What a template may name on this desktop: [`modules`], and the panels
/// and commands given (the shell's).
pub fn catalogue(panels: &[PanelSpec], commands: Vec<CommandSpec>) -> Catalogue {
    modules()
        .panels(panels.to_vec())
        .commands(commands.into_iter().map(|c| c.id))
}

/// Adds the templates' text to the interface's catalogues, each under
/// its own keys (a plugin's rule: `<id>-…`).
pub fn add_texts(i18n: &I18n, bundles: &[Bundle]) -> Result<(), String> {
    for b in bundles {
        let catalogues: Vec<helios_i18n::plugins::PluginCatalogue> = b
            .texts
            .iter()
            .map(|t| helios_i18n::plugins::PluginCatalogue {
                locale: t.locale.clone(),
                name: t.name.clone(),
                source: t.source.clone(),
            })
            .collect();
        helios_i18n::plugins::add(i18n, &b.template.id, &[], &catalogues)
            .map_err(|e| format!("template {}: {e}", b.template.id))?;
    }
    Ok(())
}

/// A workspace's own files: `<config>/workspaces/<key>`.
pub fn workspace_dir(config: &Path, workspace: &Path) -> PathBuf {
    helios_template::workspace::Files::new(config, workspace).own
}

/// The layout document egui-pop keeps for a workspace, under the
/// interface's settings (`<config>/ui`).
pub fn layout_file(config: &Path, workspace: &Path) -> PathBuf {
    helios_template::workspace::Files::new(config, workspace).layout
}

/// A workspace created from a template.
pub struct Created {
    /// The workspace's directory, as opened.
    pub workspace: PathBuf,
    /// The template, as built.
    pub built: Built,
}

/// Creates a workspace from a template: the directory (made when
/// missing), a copy of the template among the workspace's own files, its
/// layout as the workspace's layout document. Refused, before anything
/// is written, when the template does not check against `catalogue`.
pub fn create_workspace(
    template: &Bundle,
    catalogue: &Catalogue,
    workspace: &Path,
    config: &Path,
) -> Result<Created, String> {
    create_answered(template, &BTreeMap::new(), catalogue, workspace, config)
}

/// As [`create_workspace`], the template's parameters answered (by id).
pub fn create_answered(
    template: &Bundle,
    answers: &BTreeMap<String, Json>,
    catalogue: &Catalogue,
    workspace: &Path,
    config: &Path,
) -> Result<Created, String> {
    helios_template::workspace::create(template, answers, catalogue, workspace, config)
        .map(|(workspace, built)| Created { workspace, built })
}

/// The template a workspace was made from, if it was.
pub fn workspace_template(config: &Path, workspace: &Path) -> Option<Result<Bundle, String>> {
    let dir = workspace_dir(config, workspace).join(TEMPLATE_DIR);
    dir.is_dir().then(|| Bundle::load(&dir))
}

/// A JSON object read from a file; an empty one when it is missing or
/// unreadable.
pub fn read_json(path: &Path) -> Json {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Json>(&t).ok())
        .filter(Json::is_object)
        .unwrap_or_else(|| json!({}))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// The desktop's templates see exactly the catalogue's desktop modules
    /// (plus those a test adds), under the catalogue's ids.
    #[test]
    fn modules_are_the_catalogues_desktop_ones() {
        let desktop: BTreeSet<String> = helios_modules::desktop()
            .map(|m| m.manifest().name.clone())
            .collect();
        let ids: BTreeSet<&str> = helios_modules::ids().collect();
        let added: BTreeSet<String> = super::ADDED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|m| m.manifest().name.clone())
            .collect();
        let seen: BTreeSet<String> = super::modules().module_names().map(String::from).collect();
        for id in &desktop {
            assert!(
                seen.contains(id),
                "{id} missing from the desktop's catalogue"
            );
            assert!(ids.contains(id.as_str()));
        }
        for name in &seen {
            assert!(
                desktop.contains(name) || added.contains(name),
                "{name} not in the module catalogue"
            );
        }
    }
}
