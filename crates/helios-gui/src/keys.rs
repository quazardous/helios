//! Helios's keyboard map (see `docs/gui.md`, "Keyboard shortcuts"): the
//! default layer of egui-pop's keymap. Every binding declares where it
//! listens, egui-pop's key scope (the window it is pressed in, its
//! focused panel), and a `when` clause for the rest; [`crate::keymaps`]
//! adds packages over it.

use crate::contexts::{COMPARISON, CULLING, DARKROOM, ORIENTATION, SUBWORKSPACE};

/// The main window's scope: the library's grid, Compare, culling and the
/// darkroom live there, and their keys never fire from another window
/// (the Import window's Delete must not remove library photos).
pub const MAIN: &str = "window:main";

/// The Library window's scope: its gallery keeps the library's keys.
pub const LIBRARY_WINDOW: &str = "window:library";

/// No declared scope: egui-pop infers it from the clause (a panel's when
/// it requires `focusedPanel`, else every window).
pub const INFERRED: &str = "";

/// In the Library window ([`LIBRARY_WINDOW`]): the library's keys, its
/// gallery being the window's whole content.
pub fn library_window() -> String {
    "appWindow == 'library'".into()
}

/// While the library has the focus (its grid, the filmstrip or Compare),
/// anywhere but the darkroom: as in darktable's lighttable. egui-pop
/// leaves plain keys to a text field being typed in.
pub fn library() -> String {
    format!(
        "(focusedPanel == 'helios.vault' || focusedPanel == 'helios.filmstrip' || focusedPanel == 'helios.compare') && place != '{DARKROOM}'"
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
/// keymap files: [`MAIN`], [`LIBRARY_WINDOW`], [`INFERRED`]).
pub type Binding = (String, String, String, String);

/// The default map. darktable's keys where they fit the credo,
/// Lightroom's culling keys beside them. The library's, Compare's,
/// culling's and the darkroom's keys listen in the main window
/// ([`MAIN`]), the library's also in the Library window
/// ([`LIBRARY_WINDOW`]); the image's and the graph's are their panels'
/// (inferred from `focusedPanel`); the rest are global.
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
    // The Library window shows the library alone: its keys there, with
    // no focus test (its gallery is the window).
    let in_library_window = library_window();
    let commander = commander();
    for (k, command) in &culling_keys {
        for when in [&library, &culling] {
            let when = if matches!(k.as_str(), "Left" | "Right") {
                format!("({when}) && !({arrows})")
            } else if k == "F5" {
                // Between two grid panes F5 copies (below), as in a file
                // commander; 9's neighbours keep the labels at hand.
                format!("({when}) && !({commander})")
            } else {
                when.clone()
            };
            bind_in(MAIN, k, command, &behind_no_picker(&when));
        }
        bind_in(
            LIBRARY_WINDOW,
            k,
            command,
            &behind_no_picker(&in_library_window),
        );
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
    for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
        bind_in(
            scope,
            "Ctrl+Shift+F",
            crate::library::ADVANCED_COMMAND,
            &behind_no_picker(when),
        );
    }
    // Select none and invert, as darktable's lighttable (Ctrl+A is the
    // grid's own). Not while a text field is typed in.
    for (k, command) in [
        ("Ctrl+Shift+A", crate::library::SELECT_NONE_COMMAND),
        ("Ctrl+I", crate::library::SELECT_INVERT_COMMAND),
    ] {
        for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
            bind_in(
                scope,
                k,
                command,
                &format!("{} && !textInputFocus", behind_no_picker(when)),
            );
        }
    }
    // Remove from Library, as Lightroom's and darktable's Delete in the
    // grid: the flag only, undoable, so nothing is asked first. Delete
    // is the image's own while a mask point is picked (above).
    // Not on a Compare panel (any instance): there Delete takes the
    // active photo out of the comparison (below), never out of the
    // Library.
    bind_in(
        MAIN,
        "Delete",
        crate::library::REMOVE_COMMAND,
        &format!(
            "{} && focusedPanelKind != 'helios.compare' && !textInputFocus",
            behind_no_picker(&library)
        ),
    );
    bind_in(
        LIBRARY_WINDOW,
        "Delete",
        crate::library::REMOVE_COMMAND,
        &format!(
            "{} && !textInputFocus",
            behind_no_picker(&in_library_window)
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
        for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
            bind_in(
                scope,
                k,
                command,
                &format!("{} && !textInputFocus", behind_no_picker(when)),
            );
        }
    }
    // Save Metadata to Files, as Lightroom's Ctrl+S in the library.
    for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
        bind_in(
            scope,
            "Ctrl+S",
            crate::library::SAVE_METADATA_COMMAND,
            &format!("{} && !textInputFocus", behind_no_picker(when)),
        );
    }
    // Duplicate, as Lightroom's "Create Virtual Copy" (Ctrl+'); the
    // darktable package adds its Ctrl+D and Ctrl+Shift+D.
    for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
        bind_in(
            scope,
            "Ctrl+Quote",
            crate::library::DUPLICATE_COMMAND,
            &format!("{} && !textInputFocus", behind_no_picker(when)),
        );
    }
    // Group into Stack and Unstack, as Lightroom's Ctrl+G and
    // Ctrl+Shift+G (Ctrl+G is the graph's macro there: another context).
    for (k, command) in [
        ("Ctrl+G", crate::library::GROUP_COMMAND),
        ("Ctrl+Shift+G", crate::library::UNGROUP_COMMAND),
    ] {
        for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
            bind_in(
                scope,
                k,
                command,
                &format!("{} && !textInputFocus", behind_no_picker(when)),
            );
        }
    }
    // Move to Trash… and Delete Rejected…, as Lightroom's "Remove and
    // Delete from Disk" (Ctrl+Alt+Shift+Delete) and "Delete Rejected
    // Photos" (Ctrl+Backspace); both ask first.
    for (k, command) in [
        ("Ctrl+Alt+Shift+Delete", crate::library::TRASH_COMMAND),
        ("Ctrl+Backspace", crate::library::DELETE_REJECTED_COMMAND),
    ] {
        for (scope, when) in [(MAIN, &library), (LIBRARY_WINDOW, &in_library_window)] {
            bind_in(
                scope,
                k,
                command,
                &format!("{} && !textInputFocus", behind_no_picker(when)),
            );
        }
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
