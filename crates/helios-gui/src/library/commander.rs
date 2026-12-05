//! The Library's file-commander keys (`docs/design/library.md`, section
//! 8), as Total Commander and Midnight Commander have them, between the
//! Compare panes template's two grids. The template's two sides are two
//! Library topologies (`docs/design/ergonomics.md`, "The reference case"):
//! the main grid with Explore and the main Filters, and a commander's
//! pane with Filters of its own. The source is the topology the user
//! works in (the focused panel's: a grid or its Filters, else the pane
//! last pressed in), the target the other one:
//!
//! - **F5** copies the selection to the other pane's target: the photos
//!   are added to the album, quick collection or virtual folder that
//!   pane shows ([`COPY_COMMAND`]);
//! - **F6** moves it there: added to the other pane's target, taken out
//!   of this pane's, one step of the library's history
//!   ([`MOVE_COMMAND`]). Files never move on disk: a move is one of
//!   library membership;
//! - **Tab** hands the keyboard to the other pane ([`SWITCH_COMMAND`]).
//!
//! A pane that shows no target able to take photos (the whole library, a
//! folder on disk, a date, a smart album) leaves the key without effect,
//! and the reason is said in a notice, never a dialog. The commands are
//! the targets' own (`library.collection.add`, `library.quick.add`,
//! `library.vfolder.add` and their removals), as a drop on Explore runs
//! them.

use egui_pop::api::app::AppHandle;
use egui_pop::model::ids::PanelId;
use helios_core::Message;

use super::{Library, MAIN_GALLERY, RESULTS_PANEL};

/// Copies photos (`images`, else the selection of the pane in use) to the
/// other pane's album, quick collection or virtual folder (`pane`: the
/// pane they come from, none: the one in use). F5.
pub const COPY_COMMAND: &str = "library.pane.copy";

/// Moves photos to the other pane's target: in the other pane's album,
/// quick collection or virtual folder, out of this pane's. Files never
/// move on disk. F6.
pub const MOVE_COMMAND: &str = "library.pane.move";

/// Hands the keyboard to the other grid pane, which becomes the pane in
/// use: its topology is the source of F5 and F6 after. Tab.
pub const SWITCH_COMMAND: &str = "library.pane.switch";

/// The context key saying two grid panes or more are open: the
/// commander keys listen while it is `true`.
pub const PANES_CONTEXT: &str = "libraryPanes";

/// Where photos can go, or leave from: what a pane is scoped to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An album (its id).
    Album(String),
    /// A quick collection (its id).
    Quick(String),
    /// A virtual folder (its path from the root).
    VFolder(String),
}

impl Target {
    /// The command adding photos to it and its arguments.
    pub fn add(&self, images: &[String]) -> (&'static str, serde_json::Value) {
        match self {
            Target::Album(id) => (
                super::COLLECTION_ADD_COMMAND,
                serde_json::json!({ "id": id, "images": images }),
            ),
            Target::Quick(id) => (
                super::QUICK_ADD_COMMAND,
                serde_json::json!({ "id": id, "images": images }),
            ),
            Target::VFolder(path) => (
                helios_library::vfolders::ADD,
                serde_json::json!({ "folder": path, "images": images }),
            ),
        }
    }

    /// The command taking photos out of it and its arguments.
    pub fn remove(&self, images: &[String]) -> (&'static str, serde_json::Value) {
        match self {
            Target::Album(id) => (
                super::COLLECTION_REMOVE_COMMAND,
                serde_json::json!({ "id": id, "images": images }),
            ),
            Target::Quick(id) => (
                super::QUICK_REMOVE_COMMAND,
                serde_json::json!({ "id": id, "images": images }),
            ),
            Target::VFolder(path) => (
                helios_library::vfolders::REMOVE,
                serde_json::json!({ "folder": path, "images": images }),
            ),
        }
    }

    /// For answers: `{ kind, id }`.
    pub fn to_json(&self) -> serde_json::Value {
        let (kind, id) = match self {
            Target::Album(id) => ("album", id),
            Target::Quick(id) => ("quick", id),
            Target::VFolder(path) => ("vfolder", path),
        };
        serde_json::json!({ "kind": kind, "id": id })
    }
}

/// The grid panes open, the main one first: the main Results and every
/// Library view made a commander's pane.
pub fn panes(app: &AppHandle) -> Vec<String> {
    let mut out = vec![MAIN_GALLERY.to_string()];
    for view in crate::library_views::open_views(app) {
        let Ok(panel) = PanelId::new(&view) else {
            continue;
        };
        if app.instance_payload(&panel)["pane"] == true {
            out.push(view);
        }
    }
    out
}

/// The panel drawing the pane whose gallery is `gallery`.
pub fn panel_of(gallery: &str) -> String {
    if gallery == MAIN_GALLERY {
        RESULTS_PANEL.to_string()
    } else {
        gallery.to_string()
    }
}

/// The pane after `from` among `panes`, round: the other one of two.
pub fn other(panes: &[String], from: &str) -> Option<String> {
    if panes.len() < 2 {
        return None;
    }
    let at = panes.iter().position(|p| p == from).unwrap_or(0);
    Some(panes[(at + 1) % panes.len()].clone())
}

/// Why the pane `other` takes no photos: none open.
pub fn no_other_pane() -> Message {
    Message::new(
        "gui-library-pane-none",
        "No other pane: Window › Studio › Compare panes opens two",
    )
}

/// What the pane `gallery` is scoped to, as a place photos can go to or
/// leave, else why not.
///
/// # Errors
/// The pane shows the whole library, a folder on disk, a date, an import
/// or a smart album or set: the reason, for a notice.
pub fn target_of(library: &mut Library, gallery: &str) -> Result<Target, Message> {
    library.with_gallery(gallery, |l| {
        if let Some(quick) = l.shown_quick() {
            return Ok(Target::Quick(quick));
        }
        if let Some(id) = l.collection() {
            let album = l
                .albums()
                .and_then(|albums| albums.iter().find(|a| a.id == id).cloned());
            return match album {
                Some(a) => match super::drop_refusal(&a) {
                    Some(why) => Err(why),
                    None => Ok(Target::Album(id)),
                },
                None => Err(Message::new(
                    "gui-library-pane-album-gone",
                    "The pane's album is not there any more",
                )),
            };
        }
        if let Some(path) = l.vfolder() {
            return Ok(Target::VFolder(path));
        }
        if l.folder().is_some() {
            return Err(Message::new(
                "gui-library-pane-disk-folder",
                "Not to a folder on disk: files never move. Show an album or a virtual folder there",
            ));
        }
        Err(Message::new(
            "gui-library-pane-no-target",
            "The pane shows no album, quick collection or virtual folder to put photos in",
        ))
    })
}

/// A move's step label: "Move 3 photos to the other pane".
pub fn move_label(count: usize) -> egui_pop::api::history::Label {
    let m = Message::new(
        "gui-history-pane-move",
        "Move { $count } photos to the other pane",
    )
    .with("count", count);
    egui_pop::api::history::Label {
        text: m.english.clone(),
        key: Some(m.key),
        args: [("count".to_string(), count.to_string())].into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_pane_is_the_next_one_round() {
        let panes = vec![MAIN_GALLERY.to_string(), "helios.vault#2".to_string()];
        assert_eq!(
            other(&panes, MAIN_GALLERY).as_deref(),
            Some("helios.vault#2")
        );
        assert_eq!(
            other(&panes, "helios.vault#2").as_deref(),
            Some(MAIN_GALLERY)
        );
        assert_eq!(other(&panes[..1], MAIN_GALLERY), None);
        assert_eq!(panel_of(MAIN_GALLERY), RESULTS_PANEL);
        assert_eq!(panel_of("helios.vault#2"), "helios.vault#2");
    }

    #[test]
    fn each_target_adds_and_removes_through_its_own_command() {
        let images = ["a".to_string()];
        assert_eq!(
            Target::Album("trip".into()).add(&images).0,
            super::super::COLLECTION_ADD_COMMAND
        );
        assert_eq!(
            Target::Quick("q".into()).remove(&images).0,
            super::super::QUICK_REMOVE_COMMAND
        );
        let (command, args) = Target::VFolder("Japan".into()).add(&images);
        assert_eq!(command, helios_library::vfolders::ADD);
        assert_eq!(args["folder"], "Japan");
    }
}
