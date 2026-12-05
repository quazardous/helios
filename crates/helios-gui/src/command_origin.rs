//! Where a command comes from: the window, the studio topology and the
//! panel it was asked in (`docs/design/ergonomics.md`, principle 3:
//! commands act where they come from).
//!
//! A command asked from inside a window (a menu, a context menu, a
//! drop, a button) is queued with the window drawing it
//! ([`crate::dialogs::request`]) and run later, in the main window's
//! pass, where the shell answers what the windows asked. The window
//! being drawn then says nothing of where the command came from, so the
//! shell resolves the request's origin ([`resolve`]) and runs the
//! command inside it ([`enter`]): its handlers read it with [`current`],
//! never the main window's state.
//!
//! - **The window** is named as the studio topologies name it
//!   ([`window_name`]): `main` for the main window's workbench, an
//!   application window's id (`library`), a detached panel's id.
//! - **The panel** is the focused panel, when it is in that window.
//! - **The topology** is the focused panel's when it belongs to one (a
//!   window showing several topologies, such as the Commander's two
//!   sides, gives the command to the topology of its focused panel,
//!   principle 13); otherwise the topology the window is the home of,
//!   when it is the home of exactly one; otherwise, for a window that is
//!   home to none (a detached panel's), the one topology whose panels it
//!   holds.
//!
//! What follows the origin: the gallery Library commands act on (the
//! origin topology's display), the history Ctrl+Z and the Edit menu walk
//! (`pop.history.target`, [`history_scope_for`]: a Library's walks the
//! library's history, a Darkroom's the edit's), and where the
//! "linked" double click shows a photo
//! (`crate::display_surfaces::Strategy`).

use std::cell::RefCell;

use egui::ViewportId;
use egui_pop::api::AppHandle;
use serde_json::{Value as Json, json};

use crate::studio_topologies::{MAIN_WINDOW, StudioTopologies, StudioTopology};

/// Where a command was asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOrigin {
    /// The window, named as the topologies name it ([`window_name`]).
    pub window: String,
    /// The topology it acts in (`library#2`), if any.
    pub topology: Option<String>,
    /// The panel focused in that window, if any.
    pub panel: Option<String>,
}

impl CommandOrigin {
    /// As tests and agents read it.
    pub fn to_json(&self) -> Json {
        json!({
            "window": self.window,
            "topology": self.topology,
            "panel": self.panel,
        })
    }
}

/// The name the topologies give the window drawn in `viewport`: a
/// detached panel's id, an application window's id (the main window's
/// is [`MAIN_WINDOW`]).
pub fn window_name(app: &AppHandle, viewport: ViewportId) -> String {
    if let Some(panel) = app.window_panel(viewport) {
        return panel.as_str().to_string();
    }
    app.window_at(viewport)
        .map_or_else(|| MAIN_WINDOW.to_string(), |w| w.as_str().to_string())
}

/// The topology a command from `panel` in `window` belongs to: the
/// focused panel's, else the one topology whose home `window` is, else
/// (a window home to none, as a detached Modules) the one topology
/// whose panels `window` holds.
pub fn topology_of<'a>(
    topologies: &'a StudioTopologies,
    window: &str,
    panel: Option<&str>,
) -> Option<&'a StudioTopology> {
    let live = topologies.live();
    if let Some(panel) = panel
        && let Some(n) = live
            .iter()
            .find(|n| n.members.iter().any(|m| m.panel == panel))
    {
        return Some(n);
    }
    let mut homed = live.iter().filter(|n| n.home == window);
    match (homed.next(), homed.next()) {
        (Some(n), None) => return Some(n),
        (Some(_), Some(_)) => return None,
        _ => {}
    }
    let mut holding = live
        .iter()
        .filter(|n| n.members.iter().any(|m| m.window == window));
    match (holding.next(), holding.next()) {
        (Some(n), None) => Some(n),
        _ => None,
    }
}

/// The origin of a command asked in `viewport`: its window, the panel
/// focused there, their topology.
pub fn resolve(
    app: &AppHandle,
    topologies: &StudioTopologies,
    viewport: ViewportId,
) -> CommandOrigin {
    let window = window_name(app, viewport);
    let layout = app.layout();
    let panel = app
        .focused_panel()
        .map(|p| p.as_str().to_string())
        .filter(|p| {
            crate::studio_topologies::window_of(&layout, p).as_deref() == Some(window.as_str())
        });
    let topology = topology_of(topologies, &window, panel.as_deref()).map(StudioTopology::id);
    CommandOrigin {
        window,
        topology,
        panel,
    }
}

thread_local! {
    /// The origins entered, innermost last (a command running another).
    static ENTERED: RefCell<Vec<CommandOrigin>> = const { RefCell::new(Vec::new()) };
}

/// Leaves the origin entered when dropped.
#[must_use = "the origin holds while the guard lives"]
pub struct Entered(());

impl Drop for Entered {
    fn drop(&mut self) {
        ENTERED.with(|e| e.borrow_mut().pop());
    }
}

/// Runs what follows in `origin` until the guard drops: [`current`]
/// answers it.
pub fn enter(origin: CommandOrigin) -> Entered {
    ENTERED.with(|e| e.borrow_mut().push(origin));
    Entered(())
}

/// The origin of the command running now, when it was asked from a
/// window and runs later (a menu's, a panel's request); `None` for a
/// command run where it is asked (a key, in its window's own pass), an
/// agent's or a script's.
pub fn current() -> Option<CommandOrigin> {
    ENTERED.with(|e| e.borrow().last().cloned())
}

/// The history scope a command from `origin` walks when its topology
/// has one of its own: a Library topology walks the library's
/// ([`crate::library_history::LIBRARY`]), a Darkroom the edit's
/// ([`crate::history::EDIT`]). `None`: the focus decides.
pub fn history_scope_for(origin: &CommandOrigin) -> Option<egui_pop::api::history::ScopeId> {
    let (template, _) = origin.topology.as_deref()?.split_once('#')?;
    match template {
        crate::panel_registry::LIBRARY => Some(crate::library_history::LIBRARY),
        crate::panel_registry::DARKROOM => Some(crate::history::EDIT),
        _ => None,
    }
}

/// The plugin that resolves undo through the origin topology: on
/// egui-pop's `pop.history.target` step, a command asked from another
/// window than the one whose pass runs it (the Library window's Edit
/// menu, a detached Darkroom panel's, answered in the main window's
/// pass) walks its topology's history, not the scope the main window
/// focused last.
pub struct OriginHooks;

/// [`OriginHooks`]' id.
pub const PLUGIN: egui_pop::model::ids::PluginId =
    egui_pop::model::ids::PluginId::from_static("helios.command_origin");

impl egui_pop::api::Plugin for OriginHooks {
    fn id(&self) -> egui_pop::model::ids::PluginId {
        PLUGIN
    }

    fn title(&self) -> String {
        "Helios command origin".into()
    }

    fn connect(
        &mut self,
        ctx: &mut egui_pop::api::Ctx<'_>,
    ) -> Result<(), egui_pop::api::PluginError> {
        ctx.before(egui_pop::api::history::STEP_TARGET, |app, args| {
            history_target(app, args)
        });
        Ok(())
    }
}

/// [`OriginHooks`]' before-hook on `pop.history.target`.
fn history_target(app: &AppHandle, args: &Json) -> egui_pop::api::steps::Before {
    use egui_pop::api::steps::Before;
    let drawn = window_name(app, app.egui().viewport_id());
    let origin = current();
    // An undo of the edit asked from a Darkroom that is not editing
    // would walk the other photo's: that Darkroom asks the turn instead
    // ([`crate::darkrooms`]).
    let asking = origin
        .as_ref()
        .map_or(drawn.as_str(), |o| o.window.as_str());
    let edit = args.get("scope").and_then(Json::as_str) == Some(crate::history::EDIT.as_str())
        || origin.as_ref().and_then(history_scope_for) == Some(crate::history::EDIT);
    if edit
        && let Some(home) = crate::darkrooms::home_of(asking)
        && !crate::darkrooms::is_active(home)
        && (home != MAIN_WINDOW || crate::contexts::darkroom(app).is_some())
    {
        crate::darkrooms::ask(home);
        return Before::Veto(format!(
            "the Darkroom in `{home}` was not editing: it takes the turn first"
        ));
    }
    let Some(origin) = origin else {
        return Before::Go;
    };
    if origin.window == drawn {
        // Asked in the window drawn: egui-pop's focus there is the origin's.
        return Before::Go;
    }
    match history_scope_for(&origin) {
        Some(scope) if args.get("scope").and_then(Json::as_str) != Some(scope.as_str()) => {
            let mut out = args.clone();
            out["scope"] = json!(scope.as_str());
            out["rule"] = json!("origin");
            Before::Redirect(out)
        }
        _ => Before::Go,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel_registry::{LIBRARY, PanelRole};
    use crate::studio_topologies::{Member, Seen};

    fn member(panel: &str, window: &str) -> Member {
        Member {
            panel: panel.to_string(),
            window: window.to_string(),
            role: PanelRole::Display,
        }
    }

    fn seen(home: &str, core: &str, more: &[(&str, &str)]) -> Seen {
        let mut members = vec![member(core, home)];
        members.extend(more.iter().map(|(p, w)| member(p, w)));
        Seen {
            template: LIBRARY,
            home: home.to_string(),
            core: core.to_string(),
            members,
        }
    }

    /// The main window's Library, the Library window's, and a
    /// commander's pane sharing the main window.
    fn topologies() -> StudioTopologies {
        let mut n = StudioTopologies::default();
        n.update(vec![
            seen(
                MAIN_WINDOW,
                "helios.vault",
                &[("helios.filters", MAIN_WINDOW)],
            ),
            seen("library", "helios.vault#2", &[]),
        ]);
        n
    }

    #[test]
    fn the_focused_panel_s_topology_first_else_the_window_s_home() {
        let n = topologies();
        let id = |w: &str, p: Option<&str>| topology_of(&n, w, p).map(StudioTopology::id);
        // The Library window: its home topology, focused panel or not.
        assert_eq!(id("library", None).as_deref(), Some("library#2"));
        assert_eq!(
            id("library", Some("helios.vault#2")).as_deref(),
            Some("library#2")
        );
        // The main window: its Library's, by its Filters focused.
        assert_eq!(
            id(MAIN_WINDOW, Some("helios.filters")).as_deref(),
            Some("library#1")
        );
        // A panel of no topology in the main window (the viewport): the
        // window's one home topology.
        assert_eq!(
            id(MAIN_WINDOW, Some("helios.viewport")).as_deref(),
            Some("library#1")
        );
        // A window holding no topology: none.
        assert_eq!(id("import", None), None);
    }

    #[test]
    fn two_topologies_in_one_window_are_told_apart_by_the_focused_panel() {
        let mut n = StudioTopologies::default();
        n.update(vec![
            seen(MAIN_WINDOW, "helios.vault", &[]),
            seen(MAIN_WINDOW, "helios.vault#3", &[]),
        ]);
        let id = |p: Option<&str>| topology_of(&n, MAIN_WINDOW, p).map(StudioTopology::id);
        assert_eq!(id(Some("helios.vault")).as_deref(), Some("library#1"));
        assert_eq!(id(Some("helios.vault#3")).as_deref(), Some("library#2"));
        // Nothing focused: the window alone cannot tell, none.
        assert_eq!(id(None), None);
    }

    /// A Darkroom beside the main window's Library, its Modules detached
    /// into a window of their own: a command from that window is the
    /// Darkroom's, and its undo walks the edit's history.
    #[test]
    fn a_detached_darkroom_panel_s_commands_are_the_darkroom_s() {
        use crate::panel_registry::DARKROOM_TEMPLATE;
        let mut n = StudioTopologies::default();
        let where_ = |p: &str| {
            Some(
                if p == "helios.modules" {
                    "helios.modules"
                } else {
                    MAIN_WINDOW
                }
                .to_string(),
            )
        };
        n.update(vec![
            seen(MAIN_WINDOW, "helios.vault", &[]),
            crate::studio_topologies::templated(&DARKROOM_TEMPLATE, &where_).unwrap(),
        ]);
        let darkroom = topology_of(&n, "helios.modules", None).map(StudioTopology::id);
        assert_eq!(darkroom.as_deref(), Some("darkroom#1"));
        let origin = CommandOrigin {
            window: "helios.modules".into(),
            topology: darkroom,
            panel: None,
        };
        assert_eq!(history_scope_for(&origin), Some(crate::history::EDIT));
        // The main window, home to both: its focused panel tells them
        // apart, the image the Darkroom's.
        let id = |p: Option<&str>| topology_of(&n, MAIN_WINDOW, p).map(StudioTopology::id);
        assert_eq!(id(Some("helios.viewport")).as_deref(), Some("darkroom#1"));
        assert_eq!(id(Some("helios.vault")).as_deref(), Some("library#1"));
        assert_eq!(id(None), None);
    }

    #[test]
    fn origins_nest_and_leave_with_their_guard() {
        assert_eq!(current(), None);
        let outer = CommandOrigin {
            window: "library".into(),
            topology: Some("library#2".into()),
            panel: None,
        };
        {
            let _o = enter(outer.clone());
            assert_eq!(current().as_ref(), Some(&outer));
            {
                let _i = enter(CommandOrigin::default());
                assert_eq!(current(), Some(CommandOrigin::default()));
            }
            assert_eq!(current().as_ref(), Some(&outer));
            assert_eq!(
                history_scope_for(&outer),
                Some(crate::library_history::LIBRARY)
            );
        }
        assert_eq!(current(), None);
        assert_eq!(history_scope_for(&CommandOrigin::default()), None);
    }
}
