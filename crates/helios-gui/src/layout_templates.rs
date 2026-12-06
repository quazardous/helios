//! The layouts Helios ships, as data (`layouts/*.json`): each a layout
//! template (a named arrangement of the panels, egui-pop's own layout
//! document) offered to the workbench as an arrangement template, which
//! switching to it starts from and Reset Layout goes back to. No layout
//! is written in Rust: the code reads these documents and fills in what
//! depends on the panels declared today (the ones a template leaves
//! closed).
//!
//! A template is a value a user's copy can take over:
//! [`LayoutTemplate::duplicate`] makes one under a new name, saying which
//! it came from, and a copy under a shipped name stands in for it
//! ([`resolve`]).
//!
//! `layouts/new-layout.json` holds what Helios makes of a layout the
//! workbench builds fresh ([`NewLayout`]): the Library's Filters above the
//! panels they share a group with, Explore above the Filters in a window
//! of its own, and the palettes gathered against an edge.

use std::sync::LazyLock;

use egui_pop::model::layout::{Anchor, Layout};
use egui_pop::model::panels::PanelSpec;
use serde::{Deserialize, Serialize};

/// What a template does with the panels it does not place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Others {
    /// Closed, every one.
    #[default]
    Closed,
    /// As declared: those closed by default stay closed, the others go to
    /// their default area.
    Defaults,
}

/// A named layout as data (see the module's notes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutTemplate {
    /// Its name, the arrangement's.
    pub name: String,
    /// The template it was duplicated from, for a user's copy; none for
    /// one Helios ships.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// What becomes of the panels it does not place.
    #[serde(default)]
    pub others: Others,
    /// The layout: areas, splits and their shares, tabs, instances, as a
    /// saved arrangement has them. Its `hidden` is filled from `others`
    /// when it lists none.
    pub layout: Layout,
}

impl LayoutTemplate {
    /// Its layout for these panels: the one written, the panels it leaves
    /// out closed as [`Others`] says, in their declaration order.
    pub fn build(&self, specs: &[PanelSpec]) -> Layout {
        let mut layout = self.layout.clone();
        if layout.hidden.is_empty() {
            layout.hidden = specs
                .iter()
                .filter(|s| match self.others {
                    Others::Closed => layout.area_of(&s.id).is_none(),
                    Others::Defaults => !s.open,
                })
                .map(|s| s.id.clone())
                .collect();
        }
        layout
    }

    /// A copy of it named `name`, remembering where it came from: what a
    /// user edits and keeps.
    pub fn duplicate(&self, name: &str) -> LayoutTemplate {
        LayoutTemplate {
            name: name.to_string(),
            from: Some(self.from.clone().unwrap_or_else(|| self.name.clone())),
            ..self.clone()
        }
    }
}

/// The templates Helios ships, one document each.
const SHIPPED: [&str; 7] = [
    include_str!("../layouts/image.json"),
    include_str!("../layouts/library.json"),
    include_str!("../layouts/browse.json"),
    include_str!("../layouts/compare-panes.json"),
    include_str!("../layouts/compare.json"),
    include_str!("../layouts/workspace-graph.json"),
    include_str!("../layouts/darkroom.json"),
];

/// Every template Helios ships, read once.
pub fn shipped() -> &'static [LayoutTemplate] {
    static SHIPPED_TEMPLATES: LazyLock<Vec<LayoutTemplate>> = LazyLock::new(|| {
        SHIPPED
            .iter()
            .map(|text| serde_json::from_str(text).expect("Helios's layout templates parse"))
            .collect()
    });
    &SHIPPED_TEMPLATES
}

/// A shipped template by name.
pub fn template(name: &str) -> Option<LayoutTemplate> {
    shipped().iter().find(|t| t.name == name).cloned()
}

/// The template named `name`: the user's own when one of `own` has that
/// name (a copy overriding a shipped one), else the shipped one.
pub fn resolve(name: &str, own: &[LayoutTemplate]) -> Option<LayoutTemplate> {
    own.iter()
        .find(|t| t.name == name)
        .cloned()
        .or_else(|| template(name))
}

/// One panel put above the others of its tab group, so both stay in
/// view, never two tabs of one group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitOff {
    /// The panel put above.
    pub panel: String,
    /// A panel taken along as a tab beside it, when in the same group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// Its share of the group's height.
    pub share: f32,
}

/// What Helios makes of a layout the workbench builds fresh
/// (`layouts/new-layout.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewLayout {
    /// The Library's Filters above the panels they share a group with,
    /// Explore a tab beside them.
    pub filters: SplitOff,
    /// Explore's share of a group's height above the Filters, where a
    /// window docks both in one group (the Library window's).
    pub explore_share: f32,
    /// Where its palettes, gathered in one group, stick at first.
    pub palettes: Anchor,
}

/// What Helios makes of a fresh layout, read once.
pub fn new_layout() -> &'static NewLayout {
    static NEW_LAYOUT: LazyLock<NewLayout> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../layouts/new-layout.json"))
            .expect("Helios's new-layout rules parse")
    });
    &NEW_LAYOUT
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shipped template parses, is named once, and places only
    /// panels Helios or egui-pop declare.
    #[test]
    fn the_shipped_templates_parse_with_distinct_names() {
        let all = shipped();
        let mut names: Vec<_> = all.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len(), "{names:?}");
        assert!(all.iter().all(|t| t.from.is_none()));
        let specs = crate::helios_panels();
        for t in all {
            let layout = t.build(&specs);
            for (_, node) in &layout.areas {
                for p in node.panels() {
                    let kind = p.as_str().split_once('#').map_or(p.as_str(), |(k, _)| k);
                    assert!(
                        specs.iter().any(|s| s.id.as_str() == kind)
                            || kind.starts_with("egui_pop."),
                        "{}: {p}",
                        t.name
                    );
                }
            }
        }
        let _ = new_layout();
    }

    /// A copy keeps the layout under its own name, says where it came
    /// from, and stands in for the shipped one of that name.
    #[test]
    fn a_copy_overrides_the_shipped_template() {
        let library = template(crate::workbench::LIBRARY).unwrap();
        let mine = library.duplicate("Mine");
        assert_eq!(mine.from.as_deref(), Some(crate::workbench::LIBRARY));
        assert_eq!(mine.layout, library.layout);
        assert_eq!(mine.duplicate("Again").from, mine.from);
        let mut over = library.duplicate(crate::workbench::LIBRARY);
        over.others = Others::Defaults;
        let found = resolve(crate::workbench::LIBRARY, &[over.clone()]).unwrap();
        assert_eq!(found, over);
        assert_eq!(
            resolve(crate::workbench::BROWSE, &[over]),
            template(crate::workbench::BROWSE)
        );
        // Written back as data, it reads the same.
        let text = serde_json::to_string(&mine).unwrap();
        assert_eq!(serde_json::from_str::<LayoutTemplate>(&text).unwrap(), mine);
    }

    /// The Darkroom keeps the panels' declared defaults: every panel open
    /// by default is placed, in its own area, a new one included (its
    /// line goes in `layouts/darkroom.json`).
    #[test]
    fn the_darkroom_places_every_panel_open_by_default() {
        let specs = crate::helios_panels();
        let layout = template(crate::workbench::DARKROOM).unwrap().build(&specs);
        for s in specs.iter().filter(|s| s.open) {
            assert_eq!(layout.area_of(&s.id), Some(s.area), "{}", s.id);
        }
        for s in specs.iter().filter(|s| !s.open) {
            assert!(layout.hidden.contains(&s.id), "{}", s.id);
        }
    }

    /// The instances the templates open carry what their views keep, the
    /// same as the views make it.
    #[test]
    fn template_instances_match_their_views() {
        let panes = template(crate::workbench::PANES).unwrap().layout;
        let pane = |id: &str| {
            panes
                .instances
                .iter()
                .find(|i| i.id.as_str() == id)
                .cloned()
                .unwrap()
        };
        let second = pane(crate::library_views::SECOND_PANE);
        assert_eq!(second.payload, crate::library_views::pane_state());
        assert_eq!(
            second.title,
            Some(crate::library_views::pane_title().english)
        );
        assert_eq!(
            pane(crate::library_views::SECOND_PANE_FILTERS).payload,
            crate::library_views::pane_filters_state()
        );
        let compare = template(crate::workbench::COMPARISON).unwrap().layout;
        let strip = &compare.instances[0];
        assert_eq!(strip.id.as_str(), crate::library_views::DEFAULT_STRIP);
        assert_eq!(strip.payload, crate::library_views::strip_state());
        assert_eq!(
            strip.title,
            Some(crate::library_views::strip_title().english)
        );
    }
}
