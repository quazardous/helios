//! A test node's photo-access layer, as the desktop's node runs one: the
//! fixtures that serve a library through a `VaultService` give it the
//! layer, so a command reading a photo's bytes (a calibration fit, a
//! workshop run, an import's camera looks) reads them as the desktop does,
//! not "This node runs no photo access layer".

use std::sync::Arc;

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_node_core::endpoint::VaultService;
use helios_node_core::photo_access;
use helios_vault::{Store, Vault};

/// `service` answering the photo-access commands with `vault`'s layer:
/// the one already started on it, else one started now, its caches beside
/// a catalogue of its own in the temp folder. One layer per vault, shared
/// by its clients.
pub fn with_layer<S: Store + 'static>(
    service: VaultService<S>,
    vault: &Arc<Vault<S>>,
    bus: &Arc<Bus>,
) -> VaultService<S>
where
    Vault<S>: Send + Sync,
{
    let layer = photo_access::of_vault(vault).or_else(|| {
        let file = std::env::temp_dir()
            .join(format!(
                "helios-it-layer-{}-{:x}",
                std::process::id(),
                Arc::as_ptr(vault).addr()
            ))
            .join("library.helios");
        photo_access::start(
            vault.clone(),
            &file,
            Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new()),
            bus.clone(),
            Jobs::new(bus.clone()),
        )
        .map_err(|e| eprintln!("test node: photo access: {e}"))
        .ok()
    });
    match layer {
        Some(layer) => service.with_photos(layer),
        None => service,
    }
}

/// A [`helios_gui::persist::Persist`] on `store` whose node runs its
/// photo-access layer, as the desktop's: its caches beside a catalogue of
/// its own in the temp folder.
pub fn persist<S: Store + 'static>(store: S, bus: &Arc<Bus>) -> helios_gui::persist::Persist<S>
where
    Vault<S>: Send + Sync,
{
    let vault = Arc::new(Vault::new(store).with_bus(bus.clone()));
    let file = std::env::temp_dir()
        .join(format!(
            "helios-it-layer-{}-{:x}",
            std::process::id(),
            Arc::as_ptr(&vault).addr()
        ))
        .join("library.helios");
    helios_gui::persist::Persist::with_photo_access(
        vault,
        bus.clone(),
        Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new()),
        &file,
    )
}
