//! helios-gui's integration tests: one module per area, all linked into
//! this one executable. Each test target used to be an executable of its
//! own carrying the whole GUI and GPU stack; a hundred of them filled the
//! box's target and relinked that stack once each.
//!
//! The suite runs under nextest, one process per test, as CI and the box
//! run it. Some modules hold process-wide state that relies on it: a `log`
//! logger (`accounts`, `settings_plugins`); others start this executable
//! again as a child, naming a test by its full path (`dialog_details`,
//! `english_on_a_french_system`, `platform`, `survival`).
//!
//! One module alone: `--test it -E 'test(/^library_filter::/)'`; the box's
//! `test=library_filter` maps to it (tools/bench/Benchfile).

mod absence_symbols;
mod accounts;
mod activity_focus;
mod area_kinds;
mod background_jobs;
mod batch_undo;
mod bus_names;
mod caches;
mod calibrate;
mod calibrate_focus;
mod chrome_snapshots;
mod clipboard;
mod command_line;
mod command_origin;
mod command_policy;
mod compare_focus;
mod compare_heads;
mod compare_originals;
mod conformance;
mod contexts;
mod control_names;
mod culling;
mod darkroom_topology;
mod darkroom_turned;
mod darkroom_two;
mod darktable_library;
mod decisions;
mod develop_raw;
mod dialog_details;
mod dialogs;
mod display_route;
mod display_surfaces;
mod duplicates;
mod edit_marks;
mod edit_snapshots;
mod edited_badge;
mod empty_centre;
mod engine_notices;
mod engine_source;
mod english_on_a_french_system;
mod exit;
mod export;
mod export_layer;
mod fonts;
mod fullscreen;
mod graph_panel;
mod gui;
mod health;
mod history_panel;
mod history_preview;
mod host;
mod image_open;
mod image_tools;
mod import;
mod import_albums;
mod import_auto;
mod import_camera;
mod import_card_identity;
mod import_close;
mod import_end;
mod import_handoff;
mod import_profiles;
mod import_snapshots;
mod import_source_switch;
mod importer_plugins;
mod init_wizard;
mod input;
mod instant_rotate;
mod jobs;
mod keep_image_open;
mod keymap;
mod language;
mod library_changed;
mod library_commander;
mod library_commander_topologies;
mod library_files;
mod library_filter;
mod library_gallery;
mod library_imports;
mod library_root;
mod library_save_metadata;
mod library_scale;
mod library_sort;
mod library_split;
mod library_views;
mod library_window;
mod local_node_jobs;
mod macros_desk;
mod mask_display;
mod mask_handles;
mod mask_tree;
mod masks;
mod modules;
mod node_events;
mod node_jobs;
mod node_layer;
mod node_link_baseline;
mod node_pictures;
mod node_volumes;
mod normalized;
mod notice_origins;
mod notices;
mod palettes;
mod panel_placement;
mod params;
mod persist;
mod photo_open;
mod photo_ops;
mod photo_panels;
mod picture_orientation;
mod platform;
mod plugin_commands;
mod plugin_consent;
mod plugin_controls;
mod plugin_pages;
mod plugin_tools;
mod queue;
mod quick_open;
mod quick_settings;
mod quit;
mod raw_front;
mod remote_folders;
mod remote_open;
mod report;
mod reset;
mod reset_reimport;
mod scale;
mod scenario_files;
mod scopes_size;
mod scopes_snapshots;
mod screen_override;
mod screens;
mod settings_app;
mod settings_plugins;
mod settings_transfer;
mod settings_window;
mod shell_followers;
mod shortcuts;
mod shot;
mod splash_snapshots;
mod stacks;
mod storage;
mod subworkspaces;
mod survival;
mod system_menu;
mod templates;
mod theme_editor;
mod themes;
mod thumb_budget;
mod thumbnails;
mod tips;
mod undo_routing;
mod values_changed;
mod view_undo;
mod viewport;
mod wall_clock;
mod window_close;
mod window_commands;
mod window_keys;
mod window_menu;
mod workshop_design;
mod workshop_run;
mod workshops;
mod workspace_applied;
mod workspace_edit;
mod workspace_history;
mod workspace_keys;
mod workspace_live;
mod workspaces;
mod write_lanes;
mod zero_copy;

/// A fresh application bus for a [`helios_gui::persist::Persist`]'s
/// photo-access layer: the test stands for the application, which
/// supplies the bus.
fn hooks() -> std::sync::Arc<dyn egui_pop::api::bus::bus_contract::Bus> {
    std::sync::Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new())
}
