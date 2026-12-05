//! Where a panel opens: Helios's answer to egui-pop's `pop.panel.home`
//! (`docs/design/ergonomics.md`, rule A and principle 13).
//!
//! egui-pop asks, for each panel opening, which window it goes to, with
//! the window the opening was asked from (its `origin`: the window whose
//! menu, key or command asked it). Helios answers:
//!
//! 1. a panel of a topology ([`crate::panel_registry::PanelDecl::template`])
//!    goes back to its remembered place, while that window is shown;
//! 2. otherwise to the home window of the topology the request came from
//!    (the topology holding the origin window, else the first of its
//!    template whose home is shown), in its declared area;
//! 3. a panel of no topology (the app-wide Notices, Activity, Decisions)
//!    goes to the home window of the topology the request came from, else
//!    to the origin window itself.
//!
//! A window that is not shown (closed, or holding nothing since the main
//! window closed and another moved into it) is never answered; with no
//! answer, egui-pop's own rule A places the panel, which never picks one
//! either.

use std::cell::RefCell;
use std::rc::Rc;

use egui_pop::api::AppHandle;
use egui_pop::api::bus::bus_contract::{ListenOpts, Point as _};
use egui_pop::api::bus::{PanelHome, PanelHomeAsk};
use egui_pop::model::ids::PanelId;
use egui_pop::model::layout::DormantPlace;

use crate::panel_registry;
use crate::studio_topologies::{MAIN_WINDOW, StudioTopologies, StudioTopology};

/// The listener's id on `pop.panel.home`.
pub const LISTENER: &str = "helios.panels.home";

/// What the answer is made of, read when a panel opens.
#[derive(Clone, Debug, Default)]
pub struct Asked<'a> {
    /// The panel opening (an instance, `<panel>#<n>`, is its panel's).
    pub panel: &'a str,
    /// The window it is asked from.
    pub origin: Option<&'a str>,
    /// The window of its remembered place, if it has one.
    pub last: Option<&'a str>,
    /// The windows shown now.
    pub shown: &'a [String],
}

/// The window `asked.panel` opens in, by rule A and principle 13; `None`
/// leaves it to egui-pop's rule A.
pub fn home_for(asked: &Asked<'_>, topologies: &[StudioTopology]) -> Option<String> {
    let shown = |w: &str| asked.shown.iter().any(|s| s == w);
    let template = panel_registry::decl(asked.panel).and_then(|d| d.template);
    // 1. A topology's panel: its remembered place, while its window shows.
    if template.is_some()
        && let Some(last) = asked.last.filter(|w| shown(w))
    {
        return Some(last.to_string());
    }
    // The topology the request came from: the one holding the origin
    // window (its home, or a window one of its panels is in), of the
    // panel's template for a topology's panel.
    let of_template = |n: &&StudioTopology| template.is_none_or(|t| n.template == t);
    let from = asked.origin.and_then(|origin| {
        topologies
            .iter()
            .filter(of_template)
            .filter(|n| shown(&n.home))
            .find(|n| n.home == origin || n.members.iter().any(|m| m.window == origin))
    });
    // 2. Its home window, shown.
    if let Some(n) = from {
        return Some(n.home.clone());
    }
    match template {
        // Never a window holding nothing of its topology: the first of
        // its template whose home shows.
        Some(_) => topologies
            .iter()
            .filter(of_template)
            .find(|n| shown(&n.home))
            .map(|n| n.home.clone()),
        // 3. A panel of no topology: the window it was asked from.
        None => asked.origin.filter(|w| shown(w)).map(str::to_string),
    }
}

/// The window of `panel`'s remembered place (`main` for the main
/// window's areas, floating and detached places), if it has one.
fn last_window(app: &AppHandle, panel: &str) -> Option<String> {
    let id = PanelId::new(panel).ok()?;
    match app.layout().last_place(&id)? {
        DormantPlace::Hidden => None,
        place => Some(place.window().unwrap_or(MAIN_WINDOW).to_string()),
    }
}

/// Answers `pop.panel.home` on the application's bus, from the live
/// topologies: bound to the interface's thread, where egui-pop asks it.
pub fn listen(app: &AppHandle, topologies: Rc<RefCell<StudioTopologies>>) -> Result<(), String> {
    let bus = app.bus();
    bus.unlisten(&PanelHome::ID, LISTENER);
    bus.listen_local::<PanelHome>(
        LISTENER,
        ListenOpts::new().owner("helios"),
        move |ask: &PanelHomeAsk, home: &mut Option<String>| {
            let Some(app) = egui_pop::api::bus::asking() else {
                return Ok(());
            };
            let shown: Vec<String> = app
                .windows()
                .into_iter()
                .map(|w| w.id.as_str().to_string())
                .collect();
            let last = last_window(&app, &ask.panel);
            let Ok(topologies) = topologies.try_borrow() else {
                return Ok(());
            };
            let asked = Asked {
                panel: &ask.panel,
                origin: ask.origin.as_deref(),
                last: last.as_deref(),
                shown: &shown,
            };
            if let Some(window) = home_for(&asked, topologies.live()) {
                *home = Some(window);
            }
            Ok(())
        },
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel_registry::{LIBRARY, PanelRole};
    use crate::studio_topologies::{Member, Seen};

    const NOTICES: &str = "egui_pop.notices";
    const DETAILS: &str = crate::library::DETAILS_PANEL;

    fn library(home: &str, more: &[(&str, &str)]) -> Seen {
        let mut members = vec![Member {
            panel: crate::library::RESULTS_PANEL.to_string(),
            window: home.to_string(),
            role: PanelRole::Display,
        }];
        members.extend(more.iter().map(|(panel, window)| Member {
            panel: panel.to_string(),
            window: window.to_string(),
            role: PanelRole::Inspector,
        }));
        Seen {
            template: LIBRARY,
            home: home.to_string(),
            core: crate::library::RESULTS_PANEL.to_string(),
            members,
        }
    }

    fn topologies(seen: Vec<Seen>) -> StudioTopologies {
        let mut n = StudioTopologies::default();
        n.update(seen);
        n
    }

    fn shown(ids: &[&str]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    fn answer(
        panel: &str,
        origin: &str,
        last: Option<&str>,
        on: &[&str],
        n: &StudioTopologies,
    ) -> Option<String> {
        let shown = shown(on);
        home_for(
            &Asked {
                panel,
                origin: Some(origin),
                last,
                shown: &shown,
            },
            n.live(),
        )
    }

    #[test]
    fn notices_go_to_the_window_asked_from_never_a_closed_main_window() {
        let n = topologies(vec![library("main", &[]), library("library", &[])]);
        // Asked from the Library window, its last place in the main
        // window: the Library window (a panel of no topology).
        assert_eq!(
            answer(NOTICES, "library", Some("main"), &["main", "library"], &n).as_deref(),
            Some("library")
        );
        // The main window closed, the Library window moved into it.
        assert_eq!(
            answer(NOTICES, "library", Some("main"), &["library"], &n).as_deref(),
            Some("library")
        );
        // Asked from a window gone: no answer, egui-pop's rule A.
        assert_eq!(answer(NOTICES, "gone", None, &["library"], &n), None);
    }

    #[test]
    fn a_topology_s_panel_goes_back_to_its_remembered_place_while_it_shows() {
        let n = topologies(vec![library("main", &[]), library("library", &[])]);
        // Remembered in the main window, asked from the Library window.
        assert_eq!(
            answer(DETAILS, "library", Some("main"), &["main", "library"], &n).as_deref(),
            Some("main")
        );
        // Its window closed: the home of the topology asked from.
        assert_eq!(
            answer(DETAILS, "library", Some("main"), &["library"], &n).as_deref(),
            Some("library")
        );
        // Never remembered: the topology asked from.
        assert_eq!(
            answer(DETAILS, "library", None, &["main", "library"], &n).as_deref(),
            Some("library")
        );
    }

    #[test]
    fn a_secondary_window_of_a_topology_sends_it_home() {
        // A Library panel detached in its own window `zoom`, a member of
        // the main window's topology.
        let n = topologies(vec![library("main", &[(DETAILS, "zoom")])]);
        assert_eq!(
            answer(NOTICES, "zoom", None, &["main", "zoom"], &n).as_deref(),
            Some("main")
        );
        // A window holding nothing of the Library (an import window): a
        // Library panel goes to a home that shows, never there.
        assert_eq!(
            answer(DETAILS, "import", None, &["main", "import"], &n).as_deref(),
            Some("main")
        );
        assert_eq!(answer(DETAILS, "import", None, &["import"], &n), None);
    }
}
