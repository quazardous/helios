//! Helios's panels on egui-pop's workbench (`egui_pop::api::workbench`):
//! each declared panel is drawn in its area as tabs and splits over
//! `egui_dock`, under its rules (`PanelSpec`: the areas it may be in, its
//! sizes, whether it detaches into an auxiliary window), and the layout
//! changes only through egui-pop's steps (`workbench.move`,
//! `workbench.focus`...). Helios gives each panel its content and offers
//! its layouts as arrangement templates.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use egui::Ui;
use egui_pop::api::history_view::PANEL_HISTORY;
use egui_pop::api::{AppHandle, Ctx, Plugin, PluginError};
use egui_pop::core::ui::UiPop as _;
use egui_pop::model::ids::{PanelId, PluginId};
use egui_pop::model::layout::{Anchor, AnchorEdge, Arrangement, FloatingGroup, Layout, Node};
use egui_pop::model::panels::{Area, Instances, PanelSpec};

use crate::name_rect;

/// Draws a panel's content: told the application and the panel it
/// draws, the instance's id for a panel declared with several
/// (`<panel>#<n>`, see [`crate::multiple`]).
pub type Content = Box<dyn FnMut(&mut Ui, &AppHandle, &PanelId)>;

/// Each panel's content, by panel id; a panel without one shows a
/// placeholder.
pub(crate) type Contents = Rc<RefCell<BTreeMap<String, Content>>>;

pub const PANELS: PluginId = PluginId::from_static("helios.workbench");

/// The image-first arrangement: the image, the filmstrip under it, every
/// other panel closed (small screens, culling).
pub const IMAGE_FIRST: &str = "Image";

/// The library's arrangement, the Commander ([`library`]): Explore and
/// the Filters on the start side, the vault's grid in the centre, the
/// Details and the Stacks on the end side, every other panel closed.
pub const LIBRARY: &str = helios_template::contexts::LIBRARY_ARRANGEMENT;

/// The Library's browsing arrangement: the grid in the centre, the
/// current photo's details beside it, every other panel closed.
pub const BROWSE: &str = "Browse";

/// The Library as a two-pane commander: two grids side by side, each
/// with its own scope, Explore and the Filters driving the pane in use,
/// the Photo details on the end side. Not `Compare` (the photos side by
/// side): that name is the comparison's.
pub const PANES: &str = "Compare panes";

/// The comparison's arrangement: the photos side by side in the centre,
/// the filmstrip under them, every other panel closed.
pub const COMPARISON: &str = helios_template::contexts::COMPARISON_ARRANGEMENT;

/// The workspace's arrangement: its network in the centre, the modules
/// and parameters beside it, every other panel closed.
pub const NETWORK: &str = helios_template::contexts::NETWORK_ARRANGEMENT;

/// A sub-workspace's arrangement: the network's (its nodes in the
/// centre, the modules and parameters beside it), kept apart so a change
/// made inside sub-workspaces stays theirs.
pub const SUBWORKSPACE: &str = helios_template::contexts::SUBWORKSPACE_ARRANGEMENT;

/// The darkroom's arrangement: the workspace's default layout (each
/// panel open by default in its own area), the image shown in the
/// centre.
pub const DARKROOM: &str = helios_template::contexts::DARKROOM_ARRANGEMENT;

/// Helios's panels, declared to egui-pop's workbench.
pub(crate) struct Panels {
    pub specs: Vec<PanelSpec>,
    pub contents: Contents,
}

impl Plugin for Panels {
    fn id(&self) -> PluginId {
        PANELS
    }

    fn title(&self) -> String {
        "Helios areas".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        for spec in &self.specs {
            let contents = self.contents.clone();
            let (id, title) = (spec.id.to_string(), spec.title.clone());
            let draw = move |ui: &mut Ui, app: &AppHandle, drawn: &PanelId| {
                // Named for pictures (`gui.snapshot`) and tests.
                name_rect(ui.ctx(), drawn.as_str(), ui.max_rect());
                let before = ui.memory(egui::Memory::focused);
                match contents.borrow_mut().get_mut(&id) {
                    Some(c) => c(ui, app, drawn),
                    None => placeholder(ui, &id, &title),
                }
                // A widget of the panel took the keyboard: kept through
                // the rest of the pass (`keep_focus_taken`).
                let after = ui.memory(egui::Memory::focused);
                if let Some(taken) = after.filter(|_| after != before) {
                    let window = ui.ctx().viewport_id();
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(focus_taken_id(), (window, taken)));
                }
            };
            if spec.instances == Instances::Multiple {
                ctx.instance_panel(spec.clone(), move |ui, app, instance| {
                    draw(ui, app, &instance.id);
                })?;
            } else {
                let panel = spec.id.clone();
                ctx.panel(spec.clone(), move |ui, app| draw(ui, app, &panel))?;
            }
        }
        ctx.arrangement(IMAGE_FIRST, image_first(&self.specs));
        ctx.arrangement(LIBRARY, library(&self.specs));
        ctx.arrangement(BROWSE, browse(&self.specs));
        ctx.arrangement(PANES, panes(&self.specs));
        ctx.arrangement(COMPARISON, comparison(&self.specs));
        ctx.arrangement(NETWORK, network(&self.specs));
        ctx.arrangement(SUBWORKSPACE, network(&self.specs));
        ctx.arrangement(DARKROOM, darkroom(&self.specs));
        Ok(())
    }
}

fn focus_taken_id() -> egui::Id {
    egui::Id::unique("helios.focus_taken")
}

/// Gives the keyboard back to the widget of a panel that took it this
/// pass, when something drawn after the panel dropped it (call it once
/// the workbench is drawn).
///
/// egui-pop's palettes read the focused widget's response after drawing
/// their panels (Escape there gives the keyboard back), and building a
/// response surrenders the focus of a widget the click did not hover: a
/// tree takes the focus when one of its rows is clicked, so in a palette
/// it lost it in the same pass and its keys (Delete, F2) went nowhere.
/// Docked, nothing reads it after the panel and the focus stays.
pub(crate) fn keep_focus_taken(ctx: &egui::Context) {
    let Some((window, taken)) = ctx.data_mut(|d| {
        let taken = d.get_temp::<(egui::ViewportId, egui::Id)>(focus_taken_id());
        d.remove::<(egui::ViewportId, egui::Id)>(focus_taken_id());
        taken
    }) else {
        return;
    };
    // Only a focus dropped in this window, never one another widget took
    // since.
    if window == ctx.viewport_id() && ctx.memory(egui::Memory::focused).is_none() {
        ctx.memory_mut(|m| m.request_focus(taken));
    }
}

/// A panel waiting for its widget: its title, in the interface's
/// language, as the kit's secondary text.
fn placeholder(ui: &mut Ui, id: &str, title: &str) {
    let title = egui_pop::core::strings::panel_title(ui.ctx(), id, title);
    ui.centered_and_justified(|ui| {
        ui.muted(title);
    });
}

/// The image-first layout of these panels: the image alone in the
/// centre, the filmstrip below, the rest closed.
pub fn image_first(specs: &[PanelSpec]) -> Layout {
    let id = |s: &str| PanelId::new(s).expect("Helios's panel ids are valid");
    let shown = ["helios.viewport", "helios.filmstrip"];
    Layout {
        areas: vec![
            (Area::Center, Node::tab(id("helios.viewport"))),
            (Area::Bottom, Node::tab(id("helios.filmstrip"))),
        ],
        hidden: specs
            .iter()
            .filter(|s| !shown.contains(&s.id.as_str()))
            .map(|s| s.id.clone())
            .collect(),
        ..Layout::default()
    }
}

/// A layout showing these panels where they go, every other one closed.
fn only(specs: &[PanelSpec], shown: &[(Area, &str)]) -> Layout {
    let id = |s: &str| PanelId::new(s).expect("Helios's panel ids are valid");
    Layout {
        areas: shown.iter().map(|(a, p)| (*a, Node::tab(id(p)))).collect(),
        hidden: specs
            .iter()
            .filter(|s| !shown.iter().any(|(_, p)| *p == s.id.as_str()))
            .map(|s| s.id.clone())
            .collect(),
        ..Layout::default()
    }
}

/// The darkroom layout of these panels (see [`DARKROOM`]): each panel
/// open by default in its own area, as tabs in declaration order, the
/// image shown in the centre; the others closed. egui-pop's History
/// panel (the edit's undo steps) is a tab beside the Modules, on the
/// start side, where darktable and Lightroom keep their history. A
/// darkroom layout the user saved keeps its own tabs: History, closed
/// there, opens from Window > Panels > History.
pub fn darkroom(specs: &[PanelSpec]) -> Layout {
    let image = "helios.viewport";
    let modules = "helios.modules";
    let areas = [Area::Center, Area::StartSide, Area::EndSide, Area::Bottom]
        .into_iter()
        .filter_map(|area| {
            let mut panels: Vec<PanelId> = specs
                .iter()
                .filter(|s| s.open && s.area == area)
                .map(|s| s.id.clone())
                .collect();
            if let Some(at) = panels.iter().position(|p| p.as_str() == modules) {
                panels.insert(at + 1, PANEL_HISTORY);
            }
            // The Library's Filters above its Results, both in view: an
            // explorer's two panels side by side, never tabs of one group.
            let filters = panels
                .iter()
                .position(|p| p.as_str() == crate::library::FILTERS_PANEL)
                .filter(|_| panels.len() > 1)
                .map(|at| panels.remove(at));
            // Explore a tab beside the Filters, the Library's ways into
            // the photos together, the tab bar under them left roomy.
            let explore = filters
                .as_ref()
                .and_then(|_| {
                    panels
                        .iter()
                        .position(|p| p.as_str() == crate::library::EXPLORE_PANEL)
                })
                .filter(|_| panels.len() > 1)
                .map(|at| panels.remove(at));
            let active = panels.iter().position(|p| p.as_str() == image).unwrap_or(0);
            let tabs = Node::Tabs { panels, active };
            let node = match filters {
                Some(filters) => Node::Split {
                    vertical: true,
                    ratio: FILTERS_SHARE,
                    a: Box::new(Node::Tabs {
                        panels: std::iter::once(filters).chain(explore).collect(),
                        active: 0,
                    }),
                    b: Box::new(tabs),
                },
                None => tabs,
            };
            (!matches!(&node, Node::Tabs { panels, .. } if panels.is_empty()))
                .then_some((area, node))
        })
        .collect();
    Layout {
        areas,
        hidden: specs
            .iter()
            .filter(|s| !s.open)
            .map(|s| s.id.clone())
            .collect(),
        ..Layout::default()
    }
}

/// The share of a side's height the Library's Filters panel opens with,
/// above the panels under it.
const FILTERS_SHARE: f32 = 0.4;

/// Puts the Library's Filters panel above the panels it shares a tab
/// group with, when that group is an area's whole node: an explorer's
/// two panels both in view, never two tabs of one group. Whether it moved
/// it. A new layout made from the panels' areas has them as tabs.
pub fn split_filters(layout: &mut Layout) -> bool {
    for (_, node) in &mut layout.areas {
        let Node::Tabs { panels, active } = node else {
            continue;
        };
        let Some(at) = panels
            .iter()
            .position(|p| p.as_str() == crate::library::FILTERS_PANEL)
        else {
            continue;
        };
        if panels.len() < 2 {
            continue;
        }
        let shown_id = panels.get(*active).cloned();
        let filters = panels.remove(at);
        // Explore a tab beside the Filters, the Library's ways into the
        // photos together, the tab bar under them left roomy.
        let explore = panels
            .iter()
            .position(|p| p.as_str() == crate::library::EXPLORE_PANEL)
            .filter(|_| panels.len() > 1)
            .map(|at| panels.remove(at));
        // The tab shown stays shown (the first, if it moved up).
        let shown = shown_id
            .and_then(|id| panels.iter().position(|p| *p == id))
            .unwrap_or(0);
        let rest = Node::Tabs {
            panels: std::mem::take(panels),
            active: shown,
        };
        *node = Node::Split {
            vertical: true,
            ratio: FILTERS_SHARE,
            a: Box::new(Node::Tabs {
                panels: std::iter::once(filters).chain(explore).collect(),
                active: 0,
            }),
            b: Box::new(rest),
        };
        return true;
    }
    false
}

/// The library layout of these panels (see [`LIBRARY`]), the
/// **Commander**: the Library as a file commander. Explore on the start
/// side (its tree) with the Filters under it, both in view; the grid
/// (`helios.vault`) the whole centre; the current photo's Details on the
/// end side, the Stacks a tab beside them. Each panel then resizes,
/// moves, docks, floats and closes as any other, and the layout the user
/// makes is kept with the place, as every place's.
pub fn library(specs: &[PanelSpec]) -> Layout {
    let id = |s: &str| PanelId::new(s).expect("Helios's panel ids are valid");
    let shown = [
        crate::library::EXPLORE_PANEL,
        crate::library::FILTERS_PANEL,
        crate::library::RESULTS_PANEL,
        crate::library::DETAILS_PANEL,
        crate::stack_review::PANEL,
    ];
    Layout {
        areas: vec![
            (
                Area::StartSide,
                Node::Split {
                    vertical: true,
                    ratio: EXPLORE_SHARE,
                    a: Box::new(Node::tab(id(crate::library::EXPLORE_PANEL))),
                    b: Box::new(Node::tab(id(crate::library::FILTERS_PANEL))),
                },
            ),
            (Area::Center, Node::tab(id(crate::library::RESULTS_PANEL))),
            (
                Area::EndSide,
                Node::Tabs {
                    panels: vec![
                        id(crate::library::DETAILS_PANEL),
                        id(crate::stack_review::PANEL),
                    ],
                    active: 0,
                },
            ),
        ],
        hidden: specs
            .iter()
            .filter(|s| !shown.contains(&s.id.as_str()))
            .map(|s| s.id.clone())
            .collect(),
        ..Layout::default()
    }
}

/// The share of the start side's height the Commander's Explore panel
/// opens with, above the Filters.
pub const EXPLORE_SHARE: f32 = 0.6;

/// The **Browse** layout of these panels (see [`BROWSE`]): the grid the
/// whole centre, the current photo's details on the end side, every
/// other panel closed.
pub fn browse(specs: &[PanelSpec]) -> Layout {
    only(
        specs,
        &[
            (Area::Center, crate::library::RESULTS_PANEL),
            (Area::EndSide, crate::library::DETAILS_PANEL),
        ],
    )
}

/// The **Compare panes** layout of these panels (see [`PANES`]): two
/// Library topologies side by side, as a two-pane file manager's sides.
/// The first is the Commander's: Explore and the Filters on the start
/// side, the main grid in the centre's left half. The second is a Library
/// view made a pane (`helios.vault#2`, its own scope:
/// [`crate::library_views::pane_state`]) in the centre's right half, its
/// own Filters (`helios.filters#2`) on the end side above the Photo
/// details. Each topology's navigator drives its own grid; F5 and F6 copy
/// and move from the topology the user works in to the other. Photos
/// dragged from one pane onto an album, a virtual folder or a keyword of
/// Explore (or of the other pane's sources) are added there, as from the
/// grid.
pub fn panes(specs: &[PanelSpec]) -> Layout {
    let mut layout = library(specs);
    let second = PanelId::from_static(crate::library_views::SECOND_PANE);
    let filters = PanelId::from_static(crate::library_views::SECOND_PANE_FILTERS);
    let main = PanelId::from_static(crate::library::RESULTS_PANEL);
    for (area, node) in &mut layout.areas {
        match area {
            Area::Center => {
                *node = Node::Split {
                    vertical: false,
                    ratio: 0.5,
                    a: Box::new(Node::tab(main.clone())),
                    b: Box::new(Node::tab(second.clone())),
                };
            }
            Area::EndSide => {
                let below = std::mem::replace(node, Node::tab(filters.clone()));
                *node = Node::Split {
                    vertical: true,
                    ratio: EXPLORE_SHARE,
                    a: Box::new(Node::tab(filters.clone())),
                    b: Box::new(below),
                };
            }
            _ => {}
        }
    }
    // Titled from the start (its first draw puts it in the user's
    // language), not "Library 2".
    let mut instance = egui_pop::model::layout::PanelInstance::new(second)
        .payload(crate::library_views::pane_state());
    instance.title = Some(crate::library_views::pane_title().english);
    layout.instances.push(instance);
    layout.instances.push(
        egui_pop::model::layout::PanelInstance::new(filters)
            .payload(crate::library_views::pane_filters_state()),
    );
    layout
}

/// The comparison's layout of these panels (see [`COMPARISON`]): Compare
/// in the centre, the culling strip under it (a Library view in one row,
/// linked to the main view: `library_views::open_command` with `strip`),
/// the Filmstrip a tab beside it.
pub fn comparison(specs: &[PanelSpec]) -> Layout {
    let mut layout = only(
        specs,
        &[
            (Area::Center, "helios.compare"),
            (Area::Bottom, "helios.filmstrip"),
        ],
    );
    let strip = PanelId::from_static(crate::library_views::DEFAULT_STRIP);
    for (area, node) in &mut layout.areas {
        if let (Area::Bottom, Node::Tabs { panels, active }) = (area, node) {
            panels.insert(0, strip.clone());
            *active = 0;
        }
    }
    // Titled from the start (its first draw puts it in the user's
    // language), not "Library 2".
    let mut instance = egui_pop::model::layout::PanelInstance::new(strip)
        .payload(crate::library_views::strip_state());
    instance.title = Some(crate::library_views::strip_title().english);
    layout.instances.push(instance);
    layout
}

/// The workspace's network layout of these panels (see [`NETWORK`]).
pub fn network(specs: &[PanelSpec]) -> Layout {
    only(
        specs,
        &[
            (Area::Center, "helios.graph"),
            (Area::StartSide, "helios.modules"),
            (Area::EndSide, "helios.params"),
        ],
    )
}

/// Where the palettes a new layout gathers stick at first: the
/// workbench's end edge, at the top.
const GATHERED: Anchor = Anchor {
    x: AnchorEdge::End,
    y: AnchorEdge::Start,
    offset: [0.0, 0.0],
};

/// Gathers a new layout's palettes where Helios opens them (2026-10-28):
/// stacked in one group against the end edge, at the top, out of the
/// image's way, as an image editor's palettes start against the screen's
/// edge. The group is anchored there (egui-pop's `Anchor`), so it keeps
/// to that edge as the window is resized, and moves, docks or comes
/// apart as any group does. Once the areas are drawn, the shell moves it
/// beside the end side bar ([`beside_the_end_side`]).
///
/// egui-pop floats each palette of a new layout alone, cascaded from the
/// workbench's top left (`FloatingGroup::cascade`), over the image: a
/// layout whose palettes are exactly that is taken for a new one. Any
/// other (loaded, arranged, moved by the user) is left as it is. Gives
/// the group's first panel when it gathered them.
pub fn gather_palettes(layout: &mut Layout) -> Option<PanelId> {
    let cascaded = !layout.floating.is_empty()
        && layout.floating.iter().enumerate().all(|(n, g)| {
            g.is_lone()
                && g.pos == FloatingGroup::cascade(n)
                && g.anchor.is_none()
                && !g.pinned
                && g.size.is_none()
        });
    if !cascaded {
        return None;
    }
    let members: Vec<_> = layout.floating.drain(..).flat_map(|g| g.members).collect();
    let lead = members[0].panel.clone();
    layout.floating.push(FloatingGroup {
        members,
        arrangement: Arrangement::Stack,
        active: 0,
        // Unused on the anchored axes: the edges place it.
        pos: [0.0, 0.0],
        pinned: false,
        anchor: GATHERED,
        size: None,
    });
    Some(lead)
}

/// Moves the palettes [`gather_palettes`] put at the workbench's end edge
/// to `offset` points from it, the end side bar's width: they then lie
/// against the image's end edge, the end side bar left in sight. A group
/// moved, anchored elsewhere or gone since is left as it is. Says whether
/// it changed the layout.
pub fn beside_the_end_side(layout: &mut Layout, lead: &PanelId, offset: f32) -> bool {
    match layout.floating_mut(lead) {
        Some(g) if g.anchor == GATHERED && offset > 0.0 => {
            g.anchor.offset[0] = offset;
            true
        }
        _ => false,
    }
}

/// An area by its name: egui-pop's (`center`, `start_side`, `end_side`,
/// `bottom`), or the one Helios's layouts used before them (`editors`,
/// `primary_side_bar`, `secondary_side_bar`, `bottom_panel`).
pub fn area_named(name: &str) -> Option<Area> {
    egui_pop::api::workbench::area_from(name).or(match name {
        "editors" => Some(Area::Center),
        "primary_side_bar" => Some(Area::StartSide),
        "secondary_side_bar" => Some(Area::EndSide),
        "bottom_panel" => Some(Area::Bottom),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> PanelId {
        PanelId::new(s).unwrap()
    }

    /// The Commander: Explore (above the Filters) on the start side, the
    /// grid alone in the centre, the Details with the Stacks beside them
    /// on the end side, the Details shown; every other panel closed.
    #[test]
    fn the_library_template_is_the_commander() {
        let specs = crate::helios_panels();
        let layout = library(&specs);
        let explore = id(crate::library::EXPLORE_PANEL);
        let details = id(crate::library::DETAILS_PANEL);
        assert_eq!(layout.area_of(&explore), Some(Area::StartSide));
        assert_eq!(
            layout.area_of(&id(crate::library::FILTERS_PANEL)),
            Some(Area::StartSide)
        );
        assert_eq!(
            layout.area_of(&id(crate::library::RESULTS_PANEL)),
            Some(Area::Center)
        );
        assert_eq!(layout.area_of(&details), Some(Area::EndSide));
        assert_eq!(
            layout.area_of(&id(crate::stack_review::PANEL)),
            Some(Area::EndSide)
        );
        assert!(layout.active_in(Area::EndSide).contains(&&details));
        assert!(layout.active_in(Area::StartSide).contains(&&explore));
        let center: Vec<_> = layout
            .areas
            .iter()
            .filter(|(a, _)| *a == Area::Center)
            .collect();
        assert!(
            matches!(center.as_slice(), [(_, Node::Tabs { panels, .. })] if panels.len() == 1),
            "the grid alone in the centre: {center:?}"
        );
        for spec in &specs {
            let placed = layout.area_of(&spec.id).is_some();
            assert_ne!(placed, layout.hidden.contains(&spec.id), "{}", spec.id);
        }
    }

    /// Wherever a fresh layout shows the Filters, it shows Explore and
    /// the Photo details too: the Filters only filter, the sources are
    /// Explore's and the marks the Details' (ergonomics, principle 2).
    #[test]
    fn a_fresh_layout_with_the_filters_shows_explore_and_the_details() {
        let specs = crate::helios_panels();
        let filters = id(crate::library::FILTERS_PANEL);
        for (name, layout) in [
            ("darkroom", darkroom(&specs)),
            ("library", library(&specs)),
            ("panes", panes(&specs)),
        ] {
            assert!(layout.area_of(&filters).is_some(), "{name}: the Filters");
            for panel in [crate::library::EXPLORE_PANEL, crate::library::DETAILS_PANEL] {
                assert!(layout.area_of(&id(panel)).is_some(), "{name}: {panel}");
            }
        }
    }

    /// Browse: the grid and the Photo details alone; Compare panes: the
    /// Commander with two grids side by side, the second a pane of its
    /// own (its own scope).
    #[test]
    fn the_browse_and_compare_panes_templates() {
        let specs = crate::helios_panels();
        let layout = browse(&specs);
        assert_eq!(
            layout.area_of(&id(crate::library::RESULTS_PANEL)),
            Some(Area::Center)
        );
        assert_eq!(
            layout.area_of(&id(crate::library::DETAILS_PANEL)),
            Some(Area::EndSide)
        );
        assert_eq!(layout.area_of(&id(crate::library::EXPLORE_PANEL)), None);
        assert_eq!(layout.area_of(&id(crate::library::FILTERS_PANEL)), None);

        let layout = panes(&specs);
        let second = id(crate::library_views::SECOND_PANE);
        assert_eq!(layout.area_of(&second), Some(Area::Center));
        assert_eq!(
            layout.area_of(&id(crate::library::RESULTS_PANEL)),
            Some(Area::Center)
        );
        assert_eq!(
            layout.area_of(&id(crate::library::EXPLORE_PANEL)),
            Some(Area::StartSide)
        );
        let instance = layout
            .instances
            .iter()
            .find(|i| i.id == second)
            .expect("the second pane's instance");
        assert_eq!(instance.payload["pane"], true);
        // Its topology's navigator: its own Filters, on the end side,
        // paired both ways.
        let filters = id(crate::library_views::SECOND_PANE_FILTERS);
        assert_eq!(layout.area_of(&filters), Some(Area::EndSide));
        assert_eq!(
            instance.payload["companions"][crate::library::FILTERS_PANEL],
            filters.as_str()
        );
        let paired = layout
            .instances
            .iter()
            .find(|i| i.id == filters)
            .expect("the second pane's Filters instance");
        assert_eq!(paired.payload["view"], second.as_str());
        assert_eq!(
            layout.area_of(&id(crate::library::DETAILS_PANEL)),
            Some(Area::EndSide)
        );
        assert_ne!(PANES, COMPARISON, "the photos' Compare keeps its name");
    }

    /// The two panels go on any side, never in the centre, open by
    /// default: the darkroom's layout, made from the panels' areas, has
    /// them beside the Filters, which only filter.
    #[test]
    fn explore_and_details_are_side_panels_open_by_default() {
        let specs = crate::helios_panels();
        for (panel, area) in [
            (crate::library::EXPLORE_PANEL, Area::StartSide),
            (crate::library::DETAILS_PANEL, Area::EndSide),
        ] {
            let spec = specs.iter().find(|s| s.id.as_str() == panel).unwrap();
            assert_eq!(spec.area, area, "{panel}");
            assert!(spec.open, "{panel}");
            assert_eq!(darkroom(&specs).area_of(&spec.id), Some(area), "{panel}");
            assert!(!spec.allows(Area::Center), "{panel}");
            assert!(spec.allows(Area::StartSide) && spec.allows(Area::EndSide));
        }
    }
}
