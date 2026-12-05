//! A Helios node without a window (docs/design/node-client-split.md): it
//! owns the vault ([`node::LocalNode`]), flushes it on its own schedule,
//! watches the volumes of the machine it runs on ([`volumes`]) and runs the
//! work that outlives a window ([`jobs`]: the backups and the health
//! check), the check's inputs gathered by [`health::HealthInputs`], and
//! keeps the person's and the libraries' settings layers ([`settings`]),
//! and says which init steps are done ([`init`]). Long work answers with
//! promises, durable handles to its result ([`promises`]).
//! Its verbs are named commands ([`commands`]), listed with their params'
//! schema and run by id. The desktop embeds one in its process; `helios-node --vault` runs the same
//! node headless.

pub mod backup_coverage;
pub mod broker;
pub mod bus_link;
pub mod calibrate;
pub mod catalogue;
pub mod commands;
pub mod compat;
pub mod conflicts;
pub mod cross_requests;
pub mod cursor;
pub mod desktop;
pub mod endpoint;
pub mod enrol;
pub mod folder_anomalies;
pub mod health;
pub mod image_states;
pub mod import_profiles;
pub mod import_promise;
pub mod init;
pub mod job_promises;
pub mod jobs;
pub mod keyword_sources;
pub mod lan;
pub mod library;
pub mod library_copies;
pub mod link;
pub mod map;
pub mod members;
pub mod node;
pub mod node_quit;
pub mod nodes;
pub mod objects;
pub mod phases;
pub mod photo_access;
pub mod placement;
pub mod power_aware;
pub mod promises;
pub mod quit;
pub mod reads;
pub mod reset;
pub mod settings;
pub mod shared;
pub mod signed;
pub mod status;
pub mod tls;
pub mod trees;
pub mod volumes;
pub mod warm;
pub mod workshops;

/// The fact kinds this crate publishes.
pub const FACTS: &[helios_core::FactDecl] = {
    use helios_core::FactDecl;
    use image_states::facts;
    const STATE: &str = "{ photo, development, state, size, priority, reason?, bytes? }";
    &[
        FactDecl::of::<endpoint::CommandRan<'static>>("A command is run, by whom"),
        FactDecl::of::<endpoint::CommandRefused<'static>>(
            "A command run refused, by whom, and why",
        ),
        // An import's report names its files: private between nodes.
        FactDecl::of::<endpoint::Imported<'static>>("An import done through the node ended")
            .crossable_private(),
        FactDecl::of::<settings::LayerChanged>("A settings layer the node keeps changed")
            .relayable(),
        FactDecl::of::<node_quit::ListenerBegan>(
            "A listener of the node's quit began: the one the quit waits on now",
        )
        .relayable(),
        FactDecl::of::<node_quit::QuitEnded>(
            "The node's quit ended: each listener finished, late (cut or not) or failed",
        )
        .relayable(),
        FactDecl::of::<status::StatusLearned>(
            "A known node's status record was learned: its kind, version, system, space and health",
        )
        .relayable(),
        FactDecl::of::<nodes::ThumbsArrived>(
            "The thumbnails of other nodes' photos came, fetched by the link watch",
        ),
        FactDecl::of::<nodes::PeerOnline>(
            "A known node came online: reached by a ping or over its object link",
        )
        .relayable(),
        FactDecl::of::<nodes::PeerOffline>(
            "A known node went offline (not reached, refused or asleep), and why",
        )
        .relayable(),
        // A read model's change (view tier): this process's panels only.
        FactDecl::of::<trees::Changed>(
            "A tree of the tree service was built anew, or its source's state changed",
        ),
        // Their typed points are this crate's own (`volumes::POINTS`).
        FactDecl::of::<volumes::Mounted>(
            "A volume mounted: plugged in, or there at the first look",
        )
        .fact_only(),
        FactDecl::of::<volumes::Unmounted>("A volume gone: unplugged, or unmounted").fact_only(),
        FactDecl::json(
            facts::REQUESTED,
            STATE,
            "An image state nobody computes yet was asked for",
        ),
        FactDecl::json(
            facts::COMPUTING,
            STATE,
            "An image state's computation started",
        ),
        FactDecl::json(facts::READY, STATE, "An image state is ready"),
        FactDecl::json(facts::FAILED, STATE, "An image state's computation failed"),
        FactDecl::json(
            facts::CANCELLED,
            STATE,
            "Every asker of an image state cancelled",
        ),
        FactDecl::json(facts::EVICTED, STATE, "A ready image state was let go"),
        FactDecl::json(warm::facts::SHOWN, "{ photo }", "A surface shows the photo"),
        FactDecl::json(
            warm::facts::NEAR,
            "{ photo }",
            "The photo is likely shown next: worth warming",
        ),
        FactDecl::json(
            warm::facts::HIDDEN,
            "{ photo }",
            "The photo is neither shown nor near any more",
        ),
        FactDecl::of::<photo_access::points::Ready>(
            "A fetch of a photo's rendition ended with its bytes: their handle",
        )
        .relayable(),
        FactDecl::of::<photo_access::points::Coming>(
            "A fetch of a photo's rendition goes on: bytes done of total, coalesced",
        )
        .relayable(),
        FactDecl::of::<photo_access::points::Unavailable>(
            "A photo's rendition cannot come, or no longer can: why",
        )
        .relayable(),
        FactDecl::json(
            warm::facts::WARM_UNUSED,
            "{ photo }",
            "A photo warmed was hidden without being shown: wasted work",
        ),
    ]
};
