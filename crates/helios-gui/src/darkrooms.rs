//! Several Darkroom topologies at once, each on its own photo, taking
//! turns at the edit (`docs/design/ergonomics.md`, principle 11).
//!
//! The process has one value store, which holds one photo's values at a
//! time. So one Darkroom topology is **active**: the store holds its
//! photo's values and its viewport follows them. The others keep their
//! work as they left it (their image, their preview, their scopes): an
//! edit made in the active one never reaches them. Their inspectors
//! (Modules, Parameters, Masks) say that a click gives them the turn.
//!
//! Giving the turn to another Darkroom is a photo switch: the host opens
//! its photo again (`image.open`, from the active one's photo), which
//! saves the edit left, parks its undo under its photo and gives the
//! other photo's back ([`helios_values::Store::park_image`],
//! [`helios_values::Store::resume_image`]). Each photo keeps its own
//! undo; one Darkroom alone works as before.
//!
//! An undo asked from an inactive Darkroom would walk the active photo's
//! edit: it is refused, and that Darkroom asks the turn instead
//! ([`crate::command_origin`]); once its photo is open again, the next
//! undo walks its own edit.
//!
//! [`OPEN_IN_NEW_WINDOW`] opens a photo in a Darkroom of its own, in a
//! window of its own ([`WINDOW`]), active at once.

use std::cell::RefCell;

use crate::studio_topologies::MAIN_WINDOW;

/// The command opening a photo in a Darkroom in a new window
/// (`{ photo }`, its id's hex).
pub const OPEN_IN_NEW_WINDOW: &str = "darkroom.open_in_new_window";

/// The id of the Darkroom window: egui-pop keeps its size and place under
/// it.
pub const WINDOW: &str = "darkroom";

/// Whose turn it is, and who asked it.
#[derive(Debug, Default)]
struct Turn {
    /// The home window of the active Darkroom; `None`: the main window's.
    active: Option<String>,
    /// A Darkroom asked the turn (its home window): the shell gives it at
    /// its next frame.
    asked: Option<String>,
}

thread_local! {
    /// The interface's thread's turn: one shell per thread.
    static TURN: RefCell<Turn> = RefCell::default();
}

/// The home window of the active Darkroom ([`MAIN_WINDOW`] or
/// [`WINDOW`]).
pub fn active() -> String {
    TURN.with(|t| {
        t.borrow()
            .active
            .clone()
            .unwrap_or_else(|| MAIN_WINDOW.to_string())
    })
}

/// Whether the Darkroom homed in `window` is the active one.
pub fn is_active(window: &str) -> bool {
    active() == window
}

/// The Darkroom homed in `window` asks the turn, given at the shell's
/// next frame; nothing when it has it.
pub fn ask(window: &str) {
    if is_active(window) {
        return;
    }
    TURN.with(|t| t.borrow_mut().asked = Some(window.to_string()));
}

/// The turn asked since the last call.
pub(crate) fn take_asked() -> Option<String> {
    TURN.with(|t| t.borrow_mut().asked.take())
}

/// The Darkroom homed in `window` has the turn now.
pub(crate) fn set_active(window: &str) {
    TURN.with(|t| {
        t.borrow_mut().active = (window != MAIN_WINDOW).then(|| window.to_string());
    });
}

/// A new shell: the main window's Darkroom active, nothing asked.
pub(crate) fn reset() {
    TURN.with(|t| *t.borrow_mut() = Turn::default());
}

/// The Darkroom whose home `window` (as the topologies name windows) is:
/// the main window's or the Darkroom window's.
pub fn home_of(window: &str) -> Option<&'static str> {
    match window {
        MAIN_WINDOW => Some(MAIN_WINDOW),
        WINDOW => Some(WINDOW),
        _ => None,
    }
}

/// The home window of the Darkroom a Darkroom panel `id` draws: the
/// main window's for the panel itself, the Darkroom window's for an
/// instance (`helios.viewport#2`).
pub fn home_of_panel(id: &str) -> &'static str {
    if id.contains('#') {
        WINDOW
    } else {
        MAIN_WINDOW
    }
}

/// What an inactive Darkroom's inspector says.
pub fn inactive_message() -> helios_core::Message {
    helios_core::Message::new("gui-darkroom-inactive", "Another Darkroom is editing")
}

/// The action under it, giving that Darkroom the turn.
pub fn take_turn_message() -> helios_core::Message {
    helios_core::Message::new("gui-darkroom-take-turn", "Edit this photo")
}

/// What a Darkroom panel opened with no Darkroom of its own says.
pub fn none_message() -> helios_core::Message {
    helios_core::Message::new("gui-darkroom-none", "No Darkroom for this panel")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_is_asked_then_given_and_the_main_window_s_first() {
        reset();
        assert_eq!(active(), MAIN_WINDOW);
        ask(MAIN_WINDOW);
        assert_eq!(take_asked(), None, "the active one asks nothing");
        ask(WINDOW);
        assert_eq!(take_asked().as_deref(), Some(WINDOW));
        assert_eq!(take_asked(), None, "taken once");
        set_active(WINDOW);
        assert!(is_active(WINDOW));
        assert!(!is_active(MAIN_WINDOW));
        assert_eq!(home_of_panel("helios.viewport#2"), WINDOW);
        assert_eq!(home_of_panel("helios.viewport"), MAIN_WINDOW);
        reset();
        assert_eq!(active(), MAIN_WINDOW);
    }
}
