//! Where a command comes from: the window, the panel network and the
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
//! - **The window** is named as the panel networks name it
//!   ([`window_name`]): `main` for the main window's workbench, an
//!   application window's id (`library`), a detached panel's id.
//! - **The panel** is the focused panel, when it is in that window.
//! - **The network** is the focused panel's when it belongs to one (a
//!   window showing several networks, such as the Commander's two
//!   sides, gives the command to the network of its focused panel,
//!   principle 13); otherwise the network the window is the home of,
//!   when it is the home of exactly one.
//!
//! What follows the origin: the gallery Library commands act on (the
//! origin network's display), the history Ctrl+Z and the Edit menu walk
//! (`pop.history.target`, [`library_scope_for`]), and where "same
//! network" shows a photo (`crate::display_surfaces::Strategy`).

use std::cell::RefCell;

use egui::ViewportId;
use egui_pop::api::AppHandle;
use serde_json::{Value as Json, json};

use crate::panel_networks::{MAIN_WINDOW, Network, Networks};

/// Where a command was asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOrigin {
    /// The window, named as the networks name it ([`window_name`]).
    pub window: String,
    /// The network it acts in (`library#2`), if any.
    pub network: Option<String>,
    /// The panel focused in that window, if any.
    pub panel: Option<String>,
}

impl CommandOrigin {
    /// As tests and agents read it.
    pub fn to_json(&self) -> Json {
        json!({
            "window": self.window,
            "network": self.network,
            "panel": self.panel,
        })
    }
}

/// The name the networks give the window drawn in `viewport`: a
/// detached panel's id, an application window's id (the main window's
/// is [`MAIN_WINDOW`]).
pub fn window_name(app: &AppHandle, viewport: ViewportId) -> String {
    if let Some(panel) = app.window_panel(viewport) {
        return panel.as_str().to_string();
    }
    app.window_at(viewport)
        .map_or_else(|| MAIN_WINDOW.to_string(), |w| w.as_str().to_string())
}

/// The network a command from `panel` in `window` belongs to: the
/// focused panel's, else the one network whose home `window` is.
pub fn network_of<'a>(
    networks: &'a Networks,
    window: &str,
    panel: Option<&str>,
) -> Option<&'a Network> {
    let live = networks.live();
    if let Some(panel) = panel
        && let Some(n) = live
            .iter()
            .find(|n| n.members.iter().any(|m| m.panel == panel))
    {
        return Some(n);
    }
    let mut homed = live.iter().filter(|n| n.home == window);
    match (homed.next(), homed.next()) {
        (Some(n), None) => Some(n),
        _ => None,
    }
}

/// The origin of a command asked in `viewport`: its window, the panel
/// focused there, their network.
pub fn resolve(app: &AppHandle, networks: &Networks, viewport: ViewportId) -> CommandOrigin {
    let window = window_name(app, viewport);
    let layout = app.layout();
    let panel = app
        .focused_panel()
        .map(|p| p.as_str().to_string())
        .filter(|p| {
            crate::panel_networks::window_of(&layout, p).as_deref() == Some(window.as_str())
        });
    let network = network_of(networks, &window, panel.as_deref()).map(Network::id);
    CommandOrigin {
        window,
        network,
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

/// The history scope a command from `origin` walks when its network
/// has one of its own: a Library network walks the library's
/// ([`crate::library_history::LIBRARY`]). `None`: the focus decides.
pub fn library_scope_for(origin: &CommandOrigin) -> Option<egui_pop::api::history::ScopeId> {
    origin
        .network
        .as_deref()
        .and_then(|id| id.split_once('#'))
        .filter(|(template, _)| *template == crate::panel_registry::LIBRARY)
        .map(|_| crate::library_history::LIBRARY)
}

/// The plugin that resolves undo through the origin network: on
/// egui-pop's `pop.history.target` step, a command asked from another
/// window than the one whose pass runs it (the Library window's Edit
/// menu, answered in the main window's pass) walks its network's
/// history, not the scope the main window focused last.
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
    let Some(origin) = current() else {
        return Before::Go;
    };
    if origin.window == window_name(app, app.egui().viewport_id()) {
        // Asked in the window drawn: egui-pop's focus there is the origin's.
        return Before::Go;
    }
    match library_scope_for(&origin) {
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
    use crate::panel_networks::{Member, Seen};
    use crate::panel_registry::{LIBRARY, PanelRole};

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
    fn networks() -> Networks {
        let mut n = Networks::default();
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
    fn the_focused_panel_s_network_first_else_the_window_s_home() {
        let n = networks();
        let id = |w: &str, p: Option<&str>| network_of(&n, w, p).map(Network::id);
        // The Library window: its home network, focused panel or not.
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
        // A panel of no network in the main window (the viewport): the
        // window's one home network.
        assert_eq!(
            id(MAIN_WINDOW, Some("helios.viewport")).as_deref(),
            Some("library#1")
        );
        // A window holding no network: none.
        assert_eq!(id("import", None), None);
    }

    #[test]
    fn two_networks_in_one_window_are_told_apart_by_the_focused_panel() {
        let mut n = Networks::default();
        n.update(vec![
            seen(MAIN_WINDOW, "helios.vault", &[]),
            seen(MAIN_WINDOW, "helios.vault#3", &[]),
        ]);
        let id = |p: Option<&str>| network_of(&n, MAIN_WINDOW, p).map(Network::id);
        assert_eq!(id(Some("helios.vault")).as_deref(), Some("library#1"));
        assert_eq!(id(Some("helios.vault#3")).as_deref(), Some("library#2"));
        // Nothing focused: the window alone cannot tell, none.
        assert_eq!(id(None), None);
    }

    #[test]
    fn origins_nest_and_leave_with_their_guard() {
        assert_eq!(current(), None);
        let outer = CommandOrigin {
            window: "library".into(),
            network: Some("library#2".into()),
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
                library_scope_for(&outer),
                Some(crate::library_history::LIBRARY)
            );
        }
        assert_eq!(current(), None);
        assert_eq!(library_scope_for(&CommandOrigin::default()), None);
    }
}
