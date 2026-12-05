//! Panel networks: named groups of panel instances that work together,
//! wherever they sit (`docs/design/ergonomics.md`, principles 10 to 12).
//!
//! A network comes from a template ([`crate::panel_registry::LIBRARY`]),
//! has an id (`library#1`), a link colour and a core: the main panel new
//! panels attach to (the Library's display). Its members are panel
//! instances, each in a window. The live list is said on the bus as the
//! fact [`NETWORKS`] (`helios.panels.networks`) each time it changes,
//! and each member panel shows the network's chip: a swatch of its
//! colour, its name read by screen readers and in its tooltip.
//!
//! Today the Library is the one template: the main window's Library
//! panels form one network, the Library window another (its home view,
//! a Results instance, its core), and each commander's pane (the
//! Compare panes template's second grid) one more, with the Filters
//! paired with it: the two sides of the Commander are two networks, F5
//! and F6 copying and moving from the one the user works in to the
//! other ([`crate::library::commander`]). A network keeps
//! its number while it lives; a new one takes the lowest number its
//! template has free. The focus code is unchanged: this names the
//! networks and says them, nothing follows them yet.

use egui::{Color32, Rect, Ui};
use egui_pop::api::AppHandle;
use egui_pop::core::indicator::{Anchor, Indicator};
use helios_core::Message;
use serde_json::{Value as Json, json};

use crate::panel_registry::{self, PanelRole};

/// The fact saying the live networks, each time they change.
pub const NETWORKS: &str = "helios.panels.networks";

/// The fact kinds of this module, declared on the desktop's bus
/// ([`crate::FACTS`]).
pub const FACTS: &[helios_core::FactDecl] = &[helios_core::FactDecl::json(
    NETWORKS,
    "{ networks: [{ id, template, index, colour, core, home, panels: [{ panel, window, role }] }] }",
    "The live panel networks, each with its panels",
)];

/// The window a panel of the main window's workbench is in.
pub const MAIN_WINDOW: &str = "main";

/// The colours networks take, in turn, by number: distinct link colours,
/// as trading terminals' link groups have them.
pub const COLOURS: &[(&str, Color32)] = &[
    ("blue", Color32::from_rgb(66, 133, 244)),
    ("orange", Color32::from_rgb(245, 140, 40)),
    ("green", Color32::from_rgb(60, 170, 90)),
    ("purple", Color32::from_rgb(150, 90, 200)),
    ("red", Color32::from_rgb(220, 70, 70)),
    ("teal", Color32::from_rgb(40, 165, 165)),
];

/// The colour of network number `index` (from 1): its name and value.
pub fn colour(index: usize) -> (&'static str, Color32) {
    COLOURS[index.saturating_sub(1) % COLOURS.len()]
}

/// One panel instance of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Its panel id (`helios.filters`).
    pub panel: String,
    /// The window it is in ([`MAIN_WINDOW`], a focus window's id, a
    /// detached panel's window).
    pub window: String,
    pub role: PanelRole,
}

/// A network as the shell sees it this frame, before it has a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub template: &'static str,
    /// What keeps it the same network from frame to frame: the window
    /// holding its core.
    pub home: String,
    /// Its core panel.
    pub core: String,
    pub members: Vec<Member>,
}

/// A live network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub template: &'static str,
    /// Its number among its template's networks, from 1.
    pub index: usize,
    pub home: String,
    pub core: String,
    pub members: Vec<Member>,
}

impl Network {
    /// Its id (`library#1`).
    pub fn id(&self) -> String {
        format!("{}#{}", self.template, self.index)
    }

    /// Its link colour.
    pub fn colour(&self) -> (&'static str, Color32) {
        colour(self.index)
    }

    /// Whether `panel`, in `window`, is one of its members.
    pub fn holds(&self, panel: &str, window: &str) -> bool {
        self.members
            .iter()
            .any(|m| m.panel == panel && m.window == window)
    }

    /// As the bus says it.
    pub fn to_json(&self) -> Json {
        json!({
            "id": self.id(),
            "template": self.template,
            "index": self.index,
            "colour": self.colour().0,
            "core": self.core,
            "home": self.home,
            "panels": self.members.iter().map(|m| json!({
                "panel": m.panel,
                "window": m.window,
                "role": m.role.as_str(),
            })).collect::<Vec<_>>(),
        })
    }

    /// Its name, translated (`Library 1`).
    pub fn name(&self, ctx: &egui::Context) -> String {
        let m = match self.template {
            panel_registry::LIBRARY => Message::new("gui-network-library", "Library { $index }"),
            _ => Message::plain(self.template),
        };
        crate::i18n::text(ctx, m.with("index", self.index as u64))
    }
}

/// The live networks.
#[derive(Debug, Default)]
pub struct Networks {
    live: Vec<Network>,
    /// What the bus was last told.
    said: Option<Json>,
}

impl Networks {
    /// Takes the networks seen this frame: one already live keeps its
    /// number (same template, home and core; else same template and
    /// home, its core changed, as the main window's Library whose grid
    /// closed), a new one takes the lowest its template has free, one no
    /// longer seen is gone. Two networks may share a home window (the
    /// Commander's two sides): their cores tell them apart.
    pub fn update(&mut self, seen: Vec<Seen>) {
        let mut next: Vec<Network> = Vec::with_capacity(seen.len());
        let mut taken = vec![false; self.live.len()];
        let mut unmatched = Vec::new();
        for s in seen {
            let same = self.live.iter().enumerate().position(|(i, n)| {
                !taken[i] && n.template == s.template && n.home == s.home && n.core == s.core
            });
            match same {
                Some(i) => {
                    taken[i] = true;
                    next.push(Network {
                        template: s.template,
                        index: self.live[i].index,
                        home: s.home,
                        core: s.core,
                        members: s.members,
                    });
                }
                None => unmatched.push(s),
            }
        }
        let mut fresh = Vec::new();
        for s in unmatched {
            let moved = self
                .live
                .iter()
                .enumerate()
                .position(|(i, n)| !taken[i] && n.template == s.template && n.home == s.home);
            match moved {
                Some(i) => {
                    taken[i] = true;
                    next.push(Network {
                        template: s.template,
                        index: self.live[i].index,
                        home: s.home,
                        core: s.core,
                        members: s.members,
                    });
                }
                None => fresh.push(s),
            }
        }
        for s in fresh {
            // One more number than there are networks: one is free.
            let index = (1..=next.len() + 1)
                .find(|i| {
                    !next
                        .iter()
                        .any(|n| n.template == s.template && n.index == *i)
                })
                .unwrap_or(1);
            next.push(Network {
                template: s.template,
                index,
                home: s.home,
                core: s.core,
                members: s.members,
            });
        }
        next.sort_by(|a, b| (a.template, a.index).cmp(&(b.template, b.index)));
        self.live = next;
    }

    /// The live networks, by template then number.
    pub fn live(&self) -> &[Network] {
        &self.live
    }

    /// As the bus says them.
    pub fn to_json(&self) -> Json {
        json!({ "networks": self.live.iter().map(Network::to_json).collect::<Vec<_>>() })
    }

    /// The fact's data when the list changed since the bus was last told,
    /// marked as told.
    pub fn news(&mut self) -> Option<Json> {
        let now = self.to_json();
        if self.said.as_ref() == Some(&now) {
            return None;
        }
        self.said = Some(now.clone());
        Some(now)
    }

    /// The network whose chip `panel`, in `window`, shows: its own, while
    /// more than one network lives. With one alone the chip would tell
    /// nothing apart, so none shows.
    pub fn chip_for(&self, panel: &str, window: &str) -> Option<&Network> {
        if self.live.len() < 2 {
            return None;
        }
        self.live.iter().find(|n| n.holds(panel, window))
    }

    /// The network holding the panel instance `panel` (a Filters
    /// instance paired with a view), wherever it is docked, while more
    /// than one lives.
    pub fn chip_for_instance(&self, panel: &str) -> Option<&Network> {
        if self.live.len() < 2 {
            return None;
        }
        self.live
            .iter()
            .find(|n| n.members.iter().any(|m| m.panel == panel))
    }

    /// The network of the panel `panel` as a source of the user's work:
    /// the one holding it as a display or a navigator (an inspector
    /// follows the focus and says nothing of where the user works).
    pub fn working_in(&self, panel: &str) -> Option<&Network> {
        self.live.iter().find(|n| {
            n.members
                .iter()
                .any(|m| m.panel == panel && m.role != PanelRole::Inspector)
        })
    }

    /// The network whose core is `panel` (the Library window's home
    /// view, wherever it is docked), while more than one lives.
    pub fn chip_for_core(&self, panel: &str) -> Option<&Network> {
        if self.live.len() < 2 {
            return None;
        }
        self.live.iter().find(|n| n.core == panel)
    }
}

/// The window the panel `id` is in, as the networks name windows:
/// [`MAIN_WINDOW`] for the main window's workbench (docked or
/// floating), an application window's id for its own areas (the Library
/// window's), a detached panel's window by its first panel; `None` for a
/// panel not shown.
pub fn window_of(layout: &egui_pop::model::layout::Layout, id: &str) -> Option<String> {
    let p = egui_pop::model::ids::PanelId::new(id).ok()?;
    if layout.area_of(&p).is_some() || layout.floating_of(&p).is_some() {
        return Some(MAIN_WINDOW.to_string());
    }
    // In an application window's own areas (the Library window's).
    if let Some((window, _)) = layout.window_place(&p) {
        return Some(window.to_string());
    }
    layout
        .auxiliary
        .iter()
        .find(|a| a.panel == p || a.tabs.contains(&p))
        .map(|a| a.panel.as_str().to_string())
}

impl Network {
    /// The windows it is in: its home first, then each other window one
    /// of its panels is in.
    pub fn windows(&self) -> Vec<String> {
        let mut out = vec![self.home.clone()];
        for m in &self.members {
            if !out.contains(&m.window) {
                out.push(m.window.clone());
            }
        }
        out
    }
}

/// The networks the main window's workbench and the Library window hold
/// this frame: the main window's Library while its display or its
/// Filters are open, the Library window while it is open.
pub fn seen(app: &AppHandle, library_window: Option<&str>) -> Vec<Seen> {
    let mut seen = Vec::new();
    let layout = app.layout();
    let window_of = |id: &str| window_of(&layout, id);
    // The Library's panels docked in the Library window's own areas
    // belong to its network; the others to the main window's.
    let (in_window, members): (Vec<Member>, Vec<Member>) = panel_registry::PANELS
        .iter()
        .filter(|p| p.template == Some(panel_registry::LIBRARY))
        .filter_map(|p| {
            window_of(p.id).map(|window| Member {
                panel: p.id.to_string(),
                window,
                role: p.role,
            })
        })
        .partition(|m| library_window.is_some_and(|w| m.window == w));
    // Its main panels, the core first: the display, else the Filters.
    let core = [crate::library::RESULTS_PANEL, crate::library::FILTERS_PANEL]
        .into_iter()
        .find(|c| members.iter().any(|m| m.panel == *c));
    if let Some(core) = core {
        seen.push(Seen {
            template: panel_registry::LIBRARY,
            home: MAIN_WINDOW.to_string(),
            core: core.to_string(),
            members,
        });
    }
    if let Some(window) = library_window {
        // Its core: its home view, a Results instance (docked in its
        // centre when it opens, wherever it was moved to since); the
        // other Results instances docked in the window and the Library's
        // panels there are its members too.
        let homes = crate::library_views::home_views(app);
        let mut members: Vec<Member> = homes
            .iter()
            .map(|h| Member {
                panel: h.clone(),
                window: window_of(h).unwrap_or_else(|| window.to_string()),
                role: PanelRole::Display,
            })
            .collect();
        members.extend(
            crate::library_views::open_views(app)
                .into_iter()
                .filter(|v| {
                    !homes.contains(v)
                        && !crate::library_views::is_pane(app, v)
                        && window_of(v).as_deref() == Some(window)
                })
                .map(|v| Member {
                    panel: v,
                    window: window.to_string(),
                    role: PanelRole::Display,
                }),
        );
        // The panels paired with its home views (their Filters, their
        // Photo details), wherever they are docked.
        for panel in [crate::library::FILTERS_PANEL, crate::library::DETAILS_PANEL] {
            let Ok(kind) = egui_pop::model::ids::PanelId::new(panel) else {
                continue;
            };
            for instance in app.panel_instances(&kind) {
                let paired = matches!(
                    crate::library_views::companion_view(app, &instance),
                    Some(crate::library_views::Serves::View(v)) if homes.contains(&v)
                );
                if paired {
                    members.push(Member {
                        panel: instance.to_string(),
                        window: window_of(instance.as_str()).unwrap_or_else(|| window.to_string()),
                        role: panel_registry::decl(panel).map_or(PanelRole::Inspector, |d| d.role),
                    });
                }
            }
        }
        // Without a Results instance (its home view not open yet, or
        // closed), the window holds no network.
        let core = members.first().map(|m| m.panel.clone());
        members.extend(in_window);
        if let Some(core) = core {
            seen.push(Seen {
                template: panel_registry::LIBRARY,
                home: window.to_string(),
                core,
                members,
            });
        }
    }
    // Each commander's pane (the Compare panes template's second grid):
    // a network of its own, the pane its core, with the Filters paired
    // with it, wherever they are docked.
    for pane in crate::library_views::open_views(app)
        .into_iter()
        .filter(|v| crate::library_views::is_pane(app, v))
    {
        let home = window_of(&pane).unwrap_or_else(|| MAIN_WINDOW.to_string());
        let mut members = vec![Member {
            panel: pane.clone(),
            window: home.clone(),
            role: PanelRole::Display,
        }];
        members.extend(paired_with(app, &pane, &window_of));
        seen.push(Seen {
            template: panel_registry::LIBRARY,
            home,
            core: pane,
            members,
        });
    }
    seen
}

/// The open Filters and Photo details instances paired with the view
/// `view`, each where it is docked.
fn paired_with(
    app: &AppHandle,
    view: &str,
    window_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<Member> {
    let mut out = Vec::new();
    for panel in [crate::library::FILTERS_PANEL, crate::library::DETAILS_PANEL] {
        let Ok(kind) = egui_pop::model::ids::PanelId::new(panel) else {
            continue;
        };
        for instance in app.panel_instances(&kind) {
            let paired = matches!(
                crate::library_views::companion_view(app, &instance),
                Some(crate::library_views::Serves::View(v)) if v == view
            );
            if paired {
                out.push(Member {
                    panel: instance.to_string(),
                    window: window_of(instance.as_str()).unwrap_or_else(|| MAIN_WINDOW.to_string()),
                    role: panel_registry::decl(panel).map_or(PanelRole::Inspector, |d| d.role),
                });
            }
        }
    }
    out
}

/// The indicator id of the network chip on `host` (a panel id, or a
/// window's for a window drawing its network whole), for tests and
/// agents.
pub fn chip_id(host: &str) -> String {
    format!("network-chip:{host}")
}

/// Paints `network`'s chip on the top end corner of `rect`, the content
/// of `host`: a swatch of its colour, read-only, its name read by screen
/// readers and shown in its tooltip.
pub fn chip(ui: &mut Ui, rect: Rect, host: &str, network: &Network) {
    let ctx = ui.ctx().clone();
    let name = network.name(&ctx);
    let said = crate::i18n::text(
        &ctx,
        Message::new("gui-network-chip", "Network { $name }").with("name", name.as_str()),
    );
    let tip = crate::i18n::text(
        &ctx,
        Message::new(
            "gui-network-chip-tip",
            "Network { $name } ({ $id }): its panels work together, wherever they are",
        )
        .with("name", name.as_str())
        .with("id", network.id()),
    );
    Indicator::swatch(network.colour().1)
        .id(chip_id(host))
        .name(said)
        .tooltip(tip)
        .paint_at(ui, rect, Anchor::TopEnd);
}

/// The fact's JSON Schema.
pub fn schema() -> Json {
    let string = json!({ "type": "string" });
    let panel = json!({
        "type": "object",
        "required": ["panel", "window", "role"],
        "properties": {
            "panel": string,
            "window": string,
            "role": { "enum": ["navigator", "display", "inspector"] },
        },
    });
    json!({
        "type": "object",
        "required": ["networks"],
        "properties": {
            "networks": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["id", "template", "index", "colour", "core", "home", "panels"],
                    "properties": {
                        "id": string,
                        "template": string,
                        "index": { "type": "integer", "minimum": 1 },
                        "colour": { "enum": COLOURS.iter().map(|(n, _)| *n).collect::<Vec<_>>() },
                        "core": string,
                        "home": string,
                        "panels": { "type": "array", "items": panel },
                    },
                },
            },
        },
    })
}

/// An example of the fact: the main window's Library and the Library
/// window.
pub fn example() -> Json {
    json!({
        "networks": [
            {
                "id": "library#1",
                "template": "library",
                "index": 1,
                "colour": "blue",
                "core": "helios.vault",
                "home": "main",
                "panels": [
                    { "panel": "helios.vault", "window": "main", "role": "display" },
                    { "panel": "helios.filters", "window": "main", "role": "navigator" },
                ],
            },
            {
                "id": "library#2",
                "template": "library",
                "index": 2,
                "colour": "orange",
                "core": "helios.vault#2",
                "home": "library",
                "panels": [
                    { "panel": "helios.vault#2", "window": "library", "role": "display" },
                ],
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use helios_core::schema::validate;

    use super::*;

    fn library(home: &str) -> Seen {
        Seen {
            template: panel_registry::LIBRARY,
            home: home.to_string(),
            core: crate::library::RESULTS_PANEL.to_string(),
            members: vec![Member {
                panel: crate::library::RESULTS_PANEL.to_string(),
                window: home.to_string(),
                role: PanelRole::Display,
            }],
        }
    }

    #[test]
    fn the_networks_fact_has_a_schema_its_example_fits() {
        assert_eq!(validate(&schema(), &example()), Ok(()));
        assert!(validate(&schema(), &json!({ "networks": [{ "id": "x" }] })).is_err());
        assert!(FACTS.iter().all(|f| f.kind.starts_with("helios.")));
        assert!(
            crate::FACTS
                .iter()
                .any(|t| t.iter().any(|f| f.kind == NETWORKS))
        );
    }

    #[test]
    fn what_the_bus_is_told_fits_the_schema() {
        let mut networks = Networks::default();
        networks.update(vec![library("main"), library("library")]);
        let said = networks.news().expect("first news");
        assert_eq!(validate(&schema(), &said), Ok(()));
        assert_eq!(said["networks"][0]["id"], "library#1");
        assert_eq!(said["networks"][1]["id"], "library#2");
        assert!(networks.news().is_none(), "said once");
    }

    #[test]
    fn a_network_keeps_its_number_and_a_new_one_takes_the_lowest_free() {
        let mut networks = Networks::default();
        networks.update(vec![library("main")]);
        networks.update(vec![library("main"), library("library")]);
        let ids = |n: &Networks| n.live().iter().map(Network::id).collect::<Vec<_>>();
        assert_eq!(ids(&networks), ["library#1", "library#2"]);
        // The first goes: the second keeps its number.
        networks.update(vec![library("library")]);
        assert_eq!(ids(&networks), ["library#2"]);
        // A new one takes the free number.
        networks.update(vec![library("library"), library("main")]);
        assert_eq!(networks.live()[0].home, "main");
        assert_eq!(ids(&networks), ["library#1", "library#2"]);
        assert_ne!(networks.live()[0].colour(), networks.live()[1].colour());
    }

    /// The Commander's two sides share the main window: their cores tell
    /// them apart, each keeping its number; the main window's network
    /// keeps its own when its core changes.
    #[test]
    fn two_networks_in_one_window_keep_their_numbers() {
        let pane = |core: &str| Seen {
            core: core.to_string(),
            members: vec![Member {
                panel: core.to_string(),
                window: MAIN_WINDOW.to_string(),
                role: PanelRole::Display,
            }],
            ..library(MAIN_WINDOW)
        };
        let mut networks = Networks::default();
        networks.update(vec![library(MAIN_WINDOW), pane("helios.vault#2")]);
        let id_of = |n: &Networks, core: &str| {
            n.live()
                .iter()
                .find(|x| x.core == core)
                .map(Network::id)
                .unwrap()
        };
        assert_eq!(id_of(&networks, crate::library::RESULTS_PANEL), "library#1");
        assert_eq!(id_of(&networks, "helios.vault#2"), "library#2");
        // Seen in the other order: the same numbers.
        networks.update(vec![pane("helios.vault#2"), library(MAIN_WINDOW)]);
        assert_eq!(id_of(&networks, crate::library::RESULTS_PANEL), "library#1");
        assert_eq!(id_of(&networks, "helios.vault#2"), "library#2");
        // The main grid closed, its Filters the core: still number 1.
        networks.update(vec![
            pane(crate::library::FILTERS_PANEL),
            pane("helios.vault#2"),
        ]);
        assert_eq!(id_of(&networks, crate::library::FILTERS_PANEL), "library#1");
        assert_eq!(id_of(&networks, "helios.vault#2"), "library#2");
        // Where the user works: a display or a navigator, never an
        // inspector.
        assert_eq!(
            networks
                .working_in("helios.vault#2")
                .map(Network::id)
                .as_deref(),
            Some("library#2")
        );
        assert!(networks.working_in("helios.scopes").is_none());
    }

    #[test]
    fn the_chip_shows_only_while_networks_are_to_tell_apart() {
        let mut networks = Networks::default();
        networks.update(vec![library("main")]);
        assert!(
            networks
                .chip_for(crate::library::RESULTS_PANEL, MAIN_WINDOW)
                .is_none()
        );
        networks.update(vec![library("main"), library("library")]);
        let chip = networks.chip_for(crate::library::RESULTS_PANEL, MAIN_WINDOW);
        assert_eq!(chip.map(Network::id).as_deref(), Some("library#1"));
        assert_eq!(
            networks
                .chip_for_core(crate::library::RESULTS_PANEL)
                .map(Network::id)
                .as_deref(),
            Some("library#1")
        );
        assert!(networks.chip_for("helios.scopes", MAIN_WINDOW).is_none());
    }
}
