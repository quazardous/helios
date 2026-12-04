//! What tests and tools build a [`Persist`] with, and reach its vault
//! by. The desktop's own code goes through the node's client and its
//! [`Library`] instead (`cargo xtask check`, the desktop's rule).

use std::sync::Arc;

use helios_core::Bus;
use helios_node_core::desktop::Library;
use helios_vault::{Store, Vault};

use super::Persist;

impl<S: Store + 'static> Persist<S> {
    /// A library on `store` of its own, announcing its changes on `bus`
    /// (tests and tools), its node running the photo-access layer as the
    /// desktop's does: its caches beside a catalogue of its own in the
    /// temp folder, its points on `hooks`, the application bus the caller
    /// (a test, standing for the application) supplies. A test reading a
    /// photo's bytes through it (a thumbnail, an original, an export)
    /// reads them as the desktop does, never "no photo-access layer".
    pub fn new(
        store: S,
        bus: Arc<Bus>,
        hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus>,
    ) -> Self
    where
        Vault<S>: Send + Sync,
    {
        let vault = Arc::new(Vault::new(store).with_bus(bus.clone()));
        let file = std::env::temp_dir()
            .join(format!(
                "helios-persist-{}-{:x}",
                std::process::id(),
                Arc::as_ptr(&vault).addr()
            ))
            .join("library.helios");
        Self::with_photo_access(vault, bus, hooks, &file)
    }

    /// The link to a vault opened by its owner, whose changes are
    /// announced on `bus`.
    pub fn on(vault: Arc<Vault<S>>, bus: Arc<Bus>) -> Self {
        Self::on_library(Library::on(vault, bus))
    }

    /// [`Persist::on`] with the node's photo-access layer started, its
    /// caches beside the catalogue `file` (which need not exist), its
    /// points on `hooks`, the application bus the caller (a test, standing
    /// for the application) supplies: the desktop's reads of a photo's
    /// bytes (its exports among them) ask it, as they ask the desktop's
    /// node.
    pub fn with_photo_access(
        vault: Arc<Vault<S>>,
        bus: Arc<Bus>,
        hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus>,
        file: &std::path::Path,
    ) -> Self
    where
        Vault<S>: Send + Sync,
    {
        Self::on_library(Library::on(vault, bus).with_photo_access(file, hooks))
    }

    /// The vault under the node's library.
    pub fn vault(&self) -> &Arc<Vault<S>> {
        self.library().vault()
    }
}
