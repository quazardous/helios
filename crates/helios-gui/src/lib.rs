//! Helios's desktop: an egui-pop application around Helios's panels (on
//! egui-pop's workbench), its commands run by Helios's kernel, and the
//! framework's own pictures and recordings of it.

/// The time one pass of an interface-thread point's listeners should take
/// (bus-contract's `PointDecl::budget`): a pass over it is said as
/// `bus.overBudget` and logged, never failed. 4 ms leaves most of a
/// 60 Hz frame to drawing.
pub const INTERFACE_PASS_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

pub mod account_gone;
pub mod activity;
pub mod agent_preset;
pub mod agent_state;
pub mod app_quit;
pub use helios_storage_ui::backup_end;
pub mod caches;
pub mod calibrate;
pub mod camera_icons;
pub mod caption;
pub mod catalogue;
pub mod cli;
pub mod clipboard;
pub mod command_origin;
pub mod command_policy;
pub mod compare_originals;
pub mod comparison;
pub mod config;
pub mod contexts;
pub mod controls;
pub mod darkrooms;
pub mod data_profile;
pub mod decisions;
pub mod destructive;
pub mod dialogs;
pub mod display;
pub mod display_surfaces;
pub mod duplicates;
pub mod edit_marks;
pub mod edit_snapshots;
pub mod ending;
pub mod engine_source;
pub mod event_loop;
pub mod export;
pub mod export_originals;
pub mod export_start;
pub mod graph;
pub mod handle_snap;
pub mod head_render;
pub mod history;
pub mod host;
pub mod i18n;
pub mod image_map;
pub mod image_open;
pub mod import_browser;
pub mod import_end;
pub mod import_remote;
pub mod import_scan;
pub mod importers;
pub mod jobs;
pub mod keymaps;
pub mod keys;
pub mod layout_templates;
pub mod library;
pub mod library_changed;
pub mod library_history;
pub mod library_scope;
pub mod library_vfolders;
pub mod library_views;
pub mod library_write;
pub mod log_panel;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod macro_interface;
pub mod mask_display;
pub mod mask_tree;
pub mod masks;
pub mod modules;
pub mod native_menu;
pub mod navigator;
/// The local node the desktop embeds, from the node's crate.
pub use helios_node_core::node;
pub mod node_jobs;
pub mod notices;
/// The node's volume watch, from the node's crate.
pub use helios_node_core::volumes as node_volumes;
pub mod forget;
pub mod no_picture;
pub mod node_events;
pub mod panel_contracts;
pub mod panel_home;
pub mod panel_registry;
pub mod params;
pub mod persist;
pub mod photo_ops;
pub mod photo_panels;
pub mod platform;
pub mod plugin_controls;
pub mod plugin_refusals;
pub mod plugin_tools;
mod plugins;
pub mod pointer_choice;
pub mod preview;
pub mod privacy;
pub mod queue;
pub mod quick_open;
pub mod quit;
pub mod rebuilt_history;
pub mod recent_filters;
pub mod relay;
pub mod remote_original;
pub mod renditions;
pub mod report;
pub mod reset;
pub mod rule_editor;
pub mod rule_editor_ui;
pub mod schemas;
pub mod scopes;
pub mod settings_changed;
pub mod shell;
pub mod smart_album;
pub mod snapshot;
pub mod splash;
pub mod stack_review;
pub mod stall;
pub mod start;
pub mod status_items;
pub mod studio_topologies;
pub mod workflow_queue;
pub use helios_storage_ui::read as storage_read;
pub mod templates;
pub mod theme;
pub mod theme_editor;
pub mod thumb_textures;
pub mod thumbnails;
pub mod tips;
pub mod values_changed;
pub mod viewport;
pub mod warm;
pub mod window_commands;
mod windows;
mod workbench;
pub mod workshop_run;
pub mod workshops;
pub mod workspace_applied;

pub use shell::{Shell, headless, name_rect};
pub use workbench::{
    BROWSE, COMPARISON, DARKROOM, IMAGE_FIRST, LIBRARY as COMMANDER, PANES, area_named,
    arrangement, beside_the_end_side, gather_palettes,
};

use egui_pop::model::ids::PanelId;
use egui_pop::model::panels::{Area, Instances, PanelSpec};

/// Every fact kind the desktop's buses carry, by the table of the crate
/// that publishes it: what `main` declares on them ([`helios_core::Bus::declare`]).
/// A node's own kinds, relayed, were checked by the node.
pub const FACTS: &[&[helios_core::FactDecl]] = &[
    helios_core::engine::FACTS,
    helios_core::scheduler::FACTS,
    helios_core::jobs::FACTS,
    helios_decision::FACTS,
    helios_export::FACTS,
    helios_library::FACTS,
    helios_node_core::FACTS,
    helios_values::FACTS,
    helios_vault::FACTS,
    helios_vault_sqlite::FACTS,
    host::FACTS,
    panel_contracts::FACTS,
    studio_topologies::FACTS,
    photo_ops::FACTS,
    relay::FACTS,
];

/// A bus of the desktop, its fact kinds declared ([`FACTS`]): a kind
/// published that no table holds stops a debug build.
pub fn bus() -> std::sync::Arc<helios_core::Bus> {
    let bus = helios_core::Bus::new();
    bus.declare(FACTS.iter().copied());
    std::sync::Arc::new(bus)
}

pub use panel_registry::{floatable, follows_photo, multiple};

/// The panels Helios declares today, with the areas each may be moved to
/// (egui-pop's placement rules); each shows a placeholder until its
/// widget lands. Every panel may be detached into a window of its own;
/// the [`floatable`] ones are palettes. They come from the panel registry
/// ([`panel_registry::PANELS`]).
/// The culling panels (Compare, Stacks, Duplicates) and the Navigator
/// start closed: a template's layout, or the user, opens them.
pub fn helios_panels() -> Vec<PanelSpec> {
    helios_panels_with(Experimental::default())
}

/// The experimental features switched on for this run (read once, when
/// the desktop starts): each declares its panel only when on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Experimental {
    /// Workshops (`interface.experimental.workshops`, see
    /// [`workshops`]).
    pub workshops: bool,
}

/// [`helios_panels`], with the panels of the experimental features
/// switched on: the Workshops panel (end side, closed until opened).
pub fn helios_panels_with(experimental: Experimental) -> Vec<PanelSpec> {
    panel_registry::PANELS
        .iter()
        .filter(|p| p.id != workshops::PANEL || experimental.workshops)
        .map(|p| {
            let id = PanelId::new(p.id).expect("Helios's panel ids are valid");
            let mut spec = PanelSpec::new(id, p.title, p.area)
                .only_in(p.areas)
                .kind(p.kind)
                .icon(p.icon);
            if p.palette {
                spec = spec.palette();
            }
            if !p.open {
                spec = spec.closed();
            }
            if p.multiplicity == panel_registry::Multiplicity::Multiple {
                spec = spec.instances(Instances::Multiple);
            }
            // The sizes Helios's areas open at.
            match p.area {
                Area::Center => spec,
                Area::Bottom => spec.default_size(200.0),
                _ => spec.default_size(260.0),
            }
        })
        .collect()
}
