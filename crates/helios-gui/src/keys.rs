//! Helios's keyboard map (see `docs/gui.md`, "Keyboard shortcuts"): the
//! default layer of egui-pop's keymap. Every binding declares where it
//! listens, egui-pop's key scope (the window it is pressed in, its
//! focused panel), and a `when` clause for the rest; [`crate::keymaps`]
//! adds packages over it.

use crate::contexts::{COMPARISON, CULLING, DARKROOM, ORIENTATION, SUBWORKSPACE};

/// The main window's scope: Compare, culling and the darkroom live
/// there, and their keys never fire from another window (the Import
/// window's Delete must not remove library photos).
pub const MAIN: &str = "window:main";

/// The Library window's scope, for keymap files written before the
/// Library's keys were bound once for every Library topology
/// ([`library_topology`]); the default map no longer uses it.
pub const LIBRARY_WINDOW: &str = "window:library";

/// No declared scope: egui-pop infers it from the clause (a panel's when
/// it requires `focusedPanel`, else every window).
pub const INFERRED: &str = "";

/// In the Library window: its gallery is the window's content, not a
/// panel yet, so the window stands for its topology's display.
pub fn library_window() -> String {
    "appWindow == 'library'".into()
}

/// Where a Library topology has the keys, in whichever window holds it:
/// one of its displays focused (the grid, a Library view, the filmstrip
/// or Compare, [`library`]; each window keeps its own focused panel, so the Import
/// window's keys never reach it), or the Library window, whose content is
/// its topology's display. A Library key is bound once with this clause,
/// and its command acts on the gallery of the window the key was pressed
/// in (`docs/design/ergonomics.md`, principle 13).
pub fn library_topology() -> String {
    library_topology_but(None)
}

/// [`library_topology`], the main window's Library left out while
/// `except` holds there (Compare's arrows, the commander's F5).
pub fn library_topology_but(except: Option<&str>) -> String {
    let library = library();
    let window = library_window();
    match except {
        Some(except) => format!("(({library}) && !({except})) || ({window})"),
        None => format!("({library}) || ({window})"),
    }
}

/// While the library has the focus (its grid or another Library view,
/// the culling strip included, the filmstrip or Compare), anywhere but
/// the darkroom: as in darktable's lighttable. Every Library view
/// (`helios.vault#<n>`) is a gallery of its own, and the keys act on the
/// one focused, as in the Library window. Another Compare
/// (`helios.compare#<n>`) shows its own photos alone: not the Library's.
/// egui-pop leaves plain keys to a text field being typed in.
pub fn library() -> String {
    format!(
        "(focusedPanelKind == 'helios.vault' || focusedPanel == 'helios.filmstrip' || focusedPanel == 'helios.compare') && place != '{DARKROOM}'"
    )
}

/// A grid pane focused while two or more are open (the Compare panes
/// template): the file commander's keys (F5, F6, Tab), not while a text
/// field is typed in.
pub fn commander() -> String {
    format!(
        "focusedPanelKind == 'helios.vault' && {} && !textInputFocus",
        crate::library::commander::PANES_CONTEXT
    )
}

/// In the Compare place: the arrow keys move the active photo.
pub fn comparison() -> String {
    format!("place == '{COMPARISON}'")
}

/// Where the arrows (and Delete, on a Compare) work on a Compare: the
/// Compare place, or another Compare (`helios.compare#<n>`) focused. The
/// command goes to the focused Compare, else the one focused last in the
/// window (`display_surfaces::Surfaces::active_compare`). A Library view
/// focused in the Compare place (the culling strip) keeps its arrows: they
/// move its own cursor.
pub fn compare_arrows() -> String {
    format!(
        "({} && !(focusedPanelKind == 'helios.vault' && focusedPanel != 'helios.vault')) || (focusedPanelKind == 'helios.compare' && focusedPanel != 'helios.compare')",
        comparison()
    )
}

/// While culling (a mode of the context stack): the culling keys work
/// wherever the focus is, the image's included.
pub fn culling() -> String {
    format!("mode.{ORIENTATION} == '{CULLING}'")
}

/// While the image has the focus, not culling (whose keys are the
/// vault's there): the mask tools.
pub fn image() -> String {
    format!("focusedPanel == 'helios.viewport' && mode.{ORIENTATION} != '{CULLING}'")
}

/// `when`, while egui-pop's in-app file picker is not open (its context
/// key `filePickerEditPath`): the vault's plain keys rest behind it.
pub fn behind_no_picker(when: &str) -> String {
    format!("({when}) && !filePickerEditPath")
}

/// In the darkroom.
pub fn darkroom() -> String {
    format!("place == '{DARKROOM}'")
}

/// While the network's graph has the focus, not culling (whose keys
/// are the vault's everywhere).
pub fn graph() -> String {
    format!("focusedPanel == 'helios.graph' && mode.{ORIENTATION} != '{CULLING}'")
}

/// Inside a sub-workspace, the graph focused: the sub-workspace's own
/// keymap layer.
pub fn subworkspace() -> String {
    format!("place == '{SUBWORKSPACE}' && {}", graph())
}

/// In the darkroom, or wherever the image has the focus: its zoom.
pub fn viewport() -> String {
    format!("focusedPanel == 'helios.viewport' || place == '{DARKROOM}'")
}

/// One binding of the default map: keys, command, `when`, scope (as in
/// keymap files: [`MAIN`], [`INFERRED`]).
pub type Binding = (String, String, String, String);

/// The default map. darktable's keys where they fit the credo,
/// Lightroom's culling keys beside them. The Library's keys are bound
/// once, for every Library topology, wherever it has the keys
/// ([`library_topology`]); Compare's, culling's and the darkroom's listen
/// in the main window ([`MAIN`]); the image's and the graph's are their
/// panels' (inferred from `focusedPanel`); the rest are global.
pub fn defaults() -> Vec<Binding> {
    let mut keys: Vec<Binding> = Vec::new();
    let mut bind_in = |scope: &str, k: &str, command: &str, when: &str| {
        keys.push((k.into(), command.into(), when.into(), scope.into()));
    };
    let (library, culling, image, viewport) = (library(), culling(), image(), viewport());
    // Culling, in the library and while culling: digits rate (top row
    // and keypad alike), R toggles the reject (darktable), P, X and U
    // flag (Lightroom), F2 to F5 and 6 to 9 label, B puts the selection
    // in or out of the quick collection (Lightroom). F1 stays the palette's
    // (egui-pop's): its red is 6, or F1 with the darktable package.
    let mut culling_keys: Vec<(String, String)> = (0..=5)
        .map(|n| (n.to_string(), format!("vault.rate.{n}")))
        .collect();
    for (k, command) in [
        ("R", "vault.reject"),
        ("P", "vault.flag.pick"),
        ("X", "vault.flag.reject"),
        ("U", "vault.flag.none"),
        ("F2", "vault.label.yellow"),
        ("F3", "vault.label.green"),
        ("F4", "vault.label.blue"),
        ("F5", "vault.label.purple"),
        ("6", "vault.label.red"),
        ("7", "vault.label.yellow"),
        ("8", "vault.label.green"),
        ("9", "vault.label.blue"),
        ("Right", "vault.next"),
        ("Left", "vault.previous"),
        ("S", "vault.stack.toggle"),
        // The quick collection, as Lightroom's B.
        ("B", crate::library::QUICK_TOGGLE_COMMAND),
    ] {
        culling_keys.push((k.into(), command.into()));
    }
    // Not while egui-pop's in-app file picker is open (its context key
    // `filePickerEditPath`): its own keys (F5 reads the folder again)
    // win there, and an image is not rated behind it.
    // In Compare, the arrows move the active photo instead (below).
    let comparison = comparison();
    let arrows = compare_arrows();
    // Each Library topology's keys, bound once: in whichever window it
    // has the keys ([`library_topology`]). Culling, a mode of the main
    // window, keeps its own binding there.
    let in_library = library_topology();
    let commander = commander();
    for (k, command) in &culling_keys {
        // Not in Compare's arrows; between two grid panes F5 copies
        // (below), as in a file commander, 9's neighbours keeping the
        // labels at hand.
        let except = match k.as_str() {
            "Left" | "Right" => Some(arrows.as_str()),
            "F5" => Some(commander.as_str()),
            _ => None,
        };
        bind_in(
            INFERRED,
            k,
            command,
            &behind_no_picker(&library_topology_but(except)),
        );
        let when = match except {
            Some(except) => format!("({culling}) && !({except})"),
            None => culling.clone(),
        };
        bind_in(MAIN, k, command, &behind_no_picker(&when));
    }
    // Compare, as Lightroom's C in the library; in it, the arrows move
    // the active photo, as in Lightroom's Survey view.
    bind_in(
        MAIN,
        "C",
        crate::comparison::COMMAND,
        &behind_no_picker(&library),
    );
    // The recent filters (darktable's collection history, its Ctrl+K):
    // Ctrl+K starts chords here (Ctrl+K Z, Ctrl+K Ctrl+S), so Shift is
    // added. Not while a text field is typed in.
    bind_in(
        MAIN,
        "Ctrl+Shift+K",
        crate::recent_filters::SWITCH_COMMAND,
        &format!("{} && !textInputFocus", behind_no_picker(&library)),
    );
    // The search's Advanced rows (`docs/design/library-search.md`,
    // section 5): also from the search field, where the keys mean nothing.
    bind_in(
        INFERRED,
        "Ctrl+Shift+F",
        crate::library::ADVANCED_COMMAND,
        &behind_no_picker(&in_library),
    );
    // Select none and invert, as darktable's lighttable (Ctrl+A is the
    // grid's own). Not while a text field is typed in.
    for (k, command) in [
        ("Ctrl+Shift+A", crate::library::SELECT_NONE_COMMAND),
        ("Ctrl+I", crate::library::SELECT_INVERT_COMMAND),
    ] {
        bind_in(
            INFERRED,
            k,
            command,
            &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
        );
    }
    // Remove from Library, as Lightroom's and darktable's Delete in the
    // grid: the flag only, undoable, so nothing is asked first. Delete
    // is the image's own while a mask point is picked (above).
    // Not on a Compare panel (any instance): there Delete takes the
    // active photo out of the comparison (below), never out of the
    // Library.
    bind_in(
        INFERRED,
        "Delete",
        crate::library::REMOVE_COMMAND,
        &format!(
            "{} && focusedPanelKind != 'helios.compare' && !textInputFocus",
            behind_no_picker(&in_library)
        ),
    );
    // The file commander's keys between the Compare panes template's
    // two grids (Total Commander, Midnight Commander): F5 copies the
    // selection to the other pane's album or folder, F6 moves it there,
    // Tab hands the keyboard to the other pane.
    for (k, command) in [
        ("F5", crate::library::commander::COPY_COMMAND),
        ("F6", crate::library::commander::MOVE_COMMAND),
        ("Tab", crate::library::commander::SWITCH_COMMAND),
    ] {
        bind_in(MAIN, k, command, &behind_no_picker(&commander));
    }
    // Rotate Left and Right, as Lightroom's and darktable's Ctrl+[ and
    // Ctrl+] in the library (darktable's package keeps them: its keys).
    for (k, command) in [
        ("Ctrl+OpenBracket", crate::library::ROTATE_LEFT_COMMAND),
        ("Ctrl+CloseBracket", crate::library::ROTATE_RIGHT_COMMAND),
    ] {
        bind_in(
            INFERRED,
            k,
            command,
            &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
        );
    }
    // Save Metadata to Files, as Lightroom's Ctrl+S in the library.
    bind_in(
        INFERRED,
        "Ctrl+S",
        crate::library::SAVE_METADATA_COMMAND,
        &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
    );
    // Duplicate, as Lightroom's "Create Virtual Copy" (Ctrl+'); the
    // darktable package adds its Ctrl+D and Ctrl+Shift+D.
    bind_in(
        INFERRED,
        "Ctrl+Quote",
        crate::library::DUPLICATE_COMMAND,
        &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
    );
    // Group into Stack and Unstack, as Lightroom's Ctrl+G and
    // Ctrl+Shift+G (Ctrl+G is the graph's macro there: another context).
    for (k, command) in [
        ("Ctrl+G", crate::library::GROUP_COMMAND),
        ("Ctrl+Shift+G", crate::library::UNGROUP_COMMAND),
    ] {
        bind_in(
            INFERRED,
            k,
            command,
            &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
        );
    }
    // Move to Trash… and Delete Rejected…, as Lightroom's "Remove and
    // Delete from Disk" (Ctrl+Alt+Shift+Delete) and "Delete Rejected
    // Photos" (Ctrl+Backspace); both ask first.
    for (k, command) in [
        ("Ctrl+Alt+Shift+Delete", crate::library::TRASH_COMMAND),
        ("Ctrl+Backspace", crate::library::DELETE_REJECTED_COMMAND),
    ] {
        bind_in(
            INFERRED,
            k,
            command,
            &format!("{} && !textInputFocus", behind_no_picker(&in_library)),
        );
    }
    // Escape leaves Compare, as Lightroom's Survey and Compare views:
    // not while a pushed mode, an overlay, a field, zen mode or a tip's
    // card wants it (egui-pop's own Escape bindings), nor while a mask
    // path is drawn (`mask.cancel` below stops it). Each of those tests
    // makes the clauses exclusive, so the keymap holds no conflict.
    bind_in(
        MAIN,
        "Escape",
        crate::comparison::LEAVE_COMMAND,
        &format!(
            "{} && !modePushed && !overlayOpen && !textInputFocus && !workbenchZen && !tipShown && maskTool != 'path'",
            behind_no_picker(&comparison)
        ),
    );
    bind_in(MAIN, "Right", "compare.next", &behind_no_picker(&arrows));
    bind_in(MAIN, "Left", "compare.previous", &behind_no_picker(&arrows));
    // Delete on the Compare panel takes the active photo out of the
    // comparison (Lightroom's Survey drops a photo from its view).
    bind_in(
        MAIN,
        "Delete",
        crate::comparison::REMOVE_COMMAND,
        &format!(
            "{} && focusedPanelKind == 'helios.compare' && !textInputFocus",
            behind_no_picker(&arrows)
        ),
    );
    // Next and previous image while culling; in the grid Space selects.
    bind_in(MAIN, "Space", "vault.next", &culling);
    bind_in(MAIN, "Backspace", "vault.previous", &culling);
    // Drawing masks, while the image has the focus. Escape and Enter
    // bind only while a path is drawn: otherwise Escape is the
    // viewport's (it cancels a drag).
    for (k, command) in [
        ("C", "mask.add.circle"),
        ("E", "mask.add.ellipse"),
        ("G", "mask.add.gradient"),
        ("P", "mask.add.path"),
        // The mask display, as darktable's mask key.
        ("M", crate::mask_display::COMMAND),
    ] {
        bind_in(INFERRED, k, command, &image);
    }
    bind_in(
        INFERRED,
        "Enter",
        "mask.path.close",
        &format!("{image} && maskTool == 'path'"),
    );
    // While a path is drawn, mask editing is a pushed mode: Escape pops
    // it (egui-pop's `nav.back`), which stops the path; this binding
    // serves a path drawn without the stack. In zen mode Escape leaves
    // it (egui-pop's), and a tip's card shown closes first (egui-pop's
    // `tips.notNow`).
    bind_in(
        INFERRED,
        "Escape",
        "mask.cancel",
        &format!("{image} && maskTool == 'path' && !workbenchZen && !modePushed && !tipShown"),
    );
    bind_in(
        INFERRED,
        "Delete",
        "mask.point.remove",
        &format!("{image} && maskPoint"),
    );
    // The image's zoom, as in darktable: 100 %, fill, fit.
    for (k, command) in [
        ("Alt+1", "viewport.zoom.100"),
        ("Alt+2", "viewport.zoom.fill"),
        ("Alt+3", "viewport.zoom.fit"),
    ] {
        bind_in(MAIN, k, command, &viewport);
    }
    // Ctrl+Plus and Ctrl+Minus are egui-pop's `view.zoom_in` and
    // `view.zoom_out`, for the canvas in use (the image or the node graph
    // under the pointer, `canvasActive`). With no canvas in use, they
    // still zoom the image where it is the subject.
    for (k, command) in [
        ("Ctrl+Equals", "viewport.zoom.in"),
        ("Ctrl+Plus", "viewport.zoom.in"),
        ("Ctrl+Minus", "viewport.zoom.out"),
    ] {
        bind_in(MAIN, k, command, &format!("({viewport}) && !canvasActive"));
    }
    // Sub-workspaces, in the graph, as Houdini goes in and out of a
    // network: I enters the one holding the selected node, U goes up
    // (inside one only: its own layer).
    bind_in(INFERRED, "I", "subworkspace.enter", &graph());
    // Macros, in the graph, as Blender's and Nuke's groups: Ctrl+G makes
    // one of the selected nodes, Ctrl+Alt+G dissolves the selected one,
    // Ctrl+Enter opens it or folds the one the selected node is in.
    bind_in(INFERRED, "Ctrl+G", "macro.make", &graph());
    bind_in(INFERRED, "Ctrl+Alt+G", "macro.dissolve", &graph());
    bind_in(INFERRED, "Ctrl+Enter", "macro.toggle", &graph());
    bind_in(INFERRED, "U", "nav.up", &subworkspace());
    // Navigation, everywhere (egui-pop adds the palette, settings, back,
    // full screen, undo and quit).
    bind_in(INFERRED, "Ctrl+P", crate::quick_open::COMMAND, "");
    // Import photos, as Lightroom's File > Import.
    bind_in(INFERRED, "Ctrl+Shift+I", "library.importWindow", "");
    // The Activity focus: the background jobs, as Ctrl+J opens a
    // browser's downloads.
    bind_in(INFERRED, "Ctrl+Shift+J", crate::activity::COMMAND, "");
    // The History panel (Window > Panels > History): the edit's undo steps.
    bind_in(
        INFERRED,
        "Ctrl+Shift+H",
        &format!("{}.toggle", egui_pop::api::history_view::PANEL_HISTORY),
        "",
    );
    // The Library in its own window (Lightroom's key for the Library).
    bind_in(
        INFERRED,
        "Ctrl+Alt+1",
        crate::shell::LIBRARY_WINDOW_COMMAND,
        "",
    );
    // Close the window in front, as its close button does (egui-pop's
    // `window.close`); Ctrl+Q, egui-pop's, quits from any window.
    bind_in(INFERRED, "Ctrl+W", "window.close", "");
    // Export photos, as Lightroom's File > Export.
    bind_in(INFERRED, "Ctrl+Shift+E", "library.export", "");
    // Bypass the selected module (darktable's and Blender's habit).
    bind_in(INFERRED, crate::modules::KEY, crate::modules::COMMAND, "");
    // Zen mode (egui-pop's, no default key): the image alone, as in
    // VS Code; Escape leaves it.
    bind_in(
        INFERRED,
        "Ctrl+K Z",
        egui_pop::api::workbench::CMD_ZEN.as_str(),
        "",
    );
    bind_in(INFERRED, "Ctrl+K Ctrl+S", "workbench.keybindings", "");
    // Ctrl+B, Ctrl+Alt+B and Ctrl+J fold the start side bar, the end side
    // bar and the bottom panel: egui-pop's layout toggles bind them
    // (workbench.toggle.*), as in VS Code.
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Library's keys are bound once for every Library topology:
    /// none listens in a window named for it.
    #[test]
    fn no_library_key_is_bound_per_window() {
        let keys = defaults();
        assert!(keys.iter().all(|(_, _, _, scope)| scope != LIBRARY_WINDOW));
        let in_library = behind_no_picker(&library_topology());
        let rate: Vec<_> = keys
            .iter()
            .filter(|(k, command, _, _)| k == "3" && command == "vault.rate.3")
            .collect();
        // Once for the Library topologies, once for culling (the main
        // window's mode).
        assert_eq!(rate.len(), 2, "{rate:?}");
        assert!(
            rate.iter()
                .any(|(_, _, when, scope)| *when == in_library && scope == INFERRED)
        );
        assert!(
            rate.iter()
                .any(|(_, _, when, scope)| *when == behind_no_picker(&culling()) && scope == MAIN)
        );
    }
}
