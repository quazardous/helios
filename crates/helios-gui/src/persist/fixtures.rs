//! What tests and tools build a [`Persist`] with, and reach its vault
//! by. The desktop's own code goes through the node's client and its
//! [`Library`] instead (`cargo xtask check`, the desktop's rule).

use std::sync::{Arc, Condvar, Mutex, PoisonError};

use helios_inspect::client::Client;
use helios_inspect::rpc::{Call, Error, Group, Service};
use serde_json::Value;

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
    /// announced on `bus`, its node running the tree service as the
    /// desktop's does.
    pub fn on(vault: Arc<Vault<S>>, bus: Arc<Bus>) -> Self
    where
        Vault<S>: Send + Sync,
    {
        Self::on_library(Library::on(vault, bus).with_trees())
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
        Self::on_library(
            Library::on(vault, bus)
                .with_photo_access(file, hooks)
                .with_trees(),
        )
    }

    /// The vault under the node's library.
    pub fn vault(&self) -> &Arc<Vault<S>> {
        self.library().vault()
    }

    /// Holds the node's calls of `method` sent from now on until the
    /// [`Held`] returned opens (tests: a write that takes long). The
    /// library's other calls go through at once, and every call's method
    /// is noted in the order the node starts them.
    pub fn hold_calls(&mut self, method: &str) -> Held {
        let held = Held {
            method: method.to_string(),
            ..Held::default()
        };
        let service = Arc::new(Holding {
            inner: Arc::new(
                self.library()
                    .service(&format!("desktop-{}", std::process::id())),
            ),
            held: held.clone(),
        });
        self.node = Arc::new(Client::in_process(service).with_origin(super::WHO));
        held
    }
}

/// The calls [`Persist::hold_calls`] holds, and the calls the node started.
#[derive(Clone, Default)]
pub struct Held {
    method: String,
    state: Arc<(Mutex<HeldState>, Condvar)>,
}

#[derive(Default)]
struct HeldState {
    open: bool,
    started: Vec<String>,
}

impl Held {
    fn lock(&self) -> std::sync::MutexGuard<'_, HeldState> {
        self.state.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the calls held, and every one after, through.
    pub fn open(&self) {
        self.lock().open = true;
        self.state.1.notify_all();
    }

    /// The methods of the calls the node started, in that order (a call
    /// held counts once it started waiting).
    pub fn started(&self) -> Vec<String> {
        self.lock().started.clone()
    }
}

/// The node's service, with [`Held`]'s method held.
struct Holding {
    inner: Arc<dyn Service>,
    held: Held,
}

impl Service for Holding {
    fn call(&self, method: &str, params: Value, call: &Call) -> Result<Value, Error> {
        let mut state = self.held.lock();
        state.started.push(method.to_string());
        if method == self.held.method {
            while !state.open {
                state = self
                    .held
                    .state
                    .1
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        drop(state);
        self.inner.call(method, params, call)
    }

    fn cancellable(&self, method: &str) -> bool {
        self.inner.cancellable(method)
    }

    fn group(&self, params: &Value) -> Option<Group> {
        self.inner.group(params)
    }
}
