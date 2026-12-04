//! The node's own settings, declared by the node.

use helios_config::{Concern, Kind, Setting};

/// The node's own settings: its worker threads, its bus's event journal,
/// how long its finished batches are kept, and whether its private bus
/// facts reach other nodes without a grant. `helios-node` reads them
/// when it starts the node.
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "system.scheduler.workers",
        concern: Concern::Machine,
        label: "Worker threads",
        about: "How many jobs run at once on this machine; 0 means one per CPU.",
        kind: Kind::Number {
            min: 0.0,
            max: 1024.0,
            default: 0.0,
            unit: "threads",
            integer: true,
        },
    },
    Setting {
        key: "system.events.journal",
        concern: Concern::Machine,
        label: "Event journal",
        about: "How many recent events the bus keeps for inspection and waits.",
        kind: Kind::Number {
            min: 16.0,
            max: 1_000_000.0,
            default: 1024.0,
            unit: "events",
            integer: true,
        },
    },
    Setting {
        key: "system.workflow.keep_days",
        concern: Concern::Project,
        label: "Finished batches kept",
        about: "How long a finished batch (a run of the workflow level) stays in the vault, failures included, before it is removed whole; 0 removes it when the node next starts.",
        kind: Kind::Number {
            min: 0.0,
            max: 3650.0,
            default: 30.0,
            unit: "days",
            integer: true,
        },
    },
    Setting {
        key: crate::shared::CACHE_MAX,
        concern: Concern::Machine,
        label: "Originals from other nodes",
        about: "Disk space the originals fetched from other nodes (.cache/helios/originals beside the catalogue) may use before evicting the ones opened least recently.",
        kind: Kind::Number {
            min: 1.0,
            max: 100_000.0,
            default: crate::shared::DEFAULT_CACHE_MAX_GB,
            unit: "GB",
            integer: false,
        },
    },
    Setting {
        key: crate::bus_link::PRIVATE_WITHOUT_GRANT,
        concern: Concern::User,
        label: "Other nodes may receive private data (people, places, paths) without a grant",
        about: "Off by default: this node's bus facts that carry private data (an import's files, an export's path, who answered a decision) reach only the linked nodes granted it (nodes.grant.set). On: every node paired both ways receives them. Read at each such fact, no restart.",
        kind: Kind::Toggle {
            default: false,
            on: "on",
            off: "off",
        },
    },
];
