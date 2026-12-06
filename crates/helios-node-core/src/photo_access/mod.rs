//! One layer for every read of a photo's bytes (docs/design/photo-access.md).
//!
//! A consumer asks for a photo's **rendition** (a thumbnail, the large
//! thumbnail, the embedded preview, the original, a byte stream) on the
//! bus ([`points`]); the layer collects what each **driver** can offer
//! for the photo's copies ([`Driver`]: the cache, a local disk, a card,
//! another node, a connector), ranks the offers ([`driver::rank`]) and has
//! the best one served. Image bytes never go on the bus: the answer is a
//! [`Handle`] (a path, a cache slot, or a stream ticket on the driver's
//! own channel), and a photo with no picture says why with a [`Reason`].
//!
//! The contract is the types, the points and their facts, and the suite
//! every driver passes ([`contract`]). The node runs the layer's
//! [`service`], with the drivers of the files at hand ([`drivers`]: the
//! cache, a local disk, a removable volume); the CLI and agents reach it
//! through its [`command`]s.

pub mod cache;
pub mod command;
pub mod contract;
pub mod driver;
pub mod drivers;
pub mod node_link;
pub mod originals;
pub mod points;
pub mod reason;
pub mod refresh;
pub mod scheduler;
pub mod service;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use driver::{Availability, Cost, Driver, Limits, Offer, ServeError, Serving, Tier};
pub use originals::{Layer, NoLayer, Originals};
pub use reason::{Reason, ReasonKind};
pub use scheduler::{Class, Direction, Visible};
pub use service::{Best, NotHere, Pending, PendingState, Service};

/// The layer of a node holding `vault` (its catalogue `file`): the
/// service over its copies, with the cache (the library's thumbnails
/// and the originals fetched from other nodes), local disk, removable
/// volume and node-link drivers, answering on `hooks` and saying its
/// facts on `facts`, an original's fetch from another node reported on
/// `jobs`.
///
/// # Errors
/// The bus refused one of its listeners (the layer started twice on it).
pub fn start<S: helios_vault::Store + 'static>(
    vault: std::sync::Arc<helios_vault::Vault<S>>,
    file: &std::path::Path,
    hooks: std::sync::Arc<dyn bus_contract::Bus>,
    facts: std::sync::Arc<helios_core::Bus>,
    jobs: helios_core::jobs::Jobs,
) -> Result<std::sync::Arc<Service>, String>
where
    helios_vault::Vault<S>: Send + Sync,
{
    use std::sync::Arc;
    // The library's caches, moved into place at their owner's first call.
    let caches = cache::Caches::of(file);
    let thumbs = helios_thumbs::ThumbCache::open(&caches.thumbs(), helios_thumbs::DEFAULT_LIMIT)
        .map_err(|e| log::warn!(target: "helios::node", "photo access: no thumbnails: {e}"))
        .ok()
        .map(Arc::new);
    let places: Arc<dyn drivers::Places> = Arc::new(drivers::VaultPlaces::new(vault.clone()));
    let linked = vault.clone();
    let refreshed = vault.clone();
    let key = vault_key(&vault);
    let copies: service::Copies = Arc::new(move |id| vault.locations(id));
    let service = Service::new(copies, hooks, facts);
    service.set_caches(caches.clone());
    if let Some(thumbs) = &thumbs {
        service.set_thumbs(thumbs.clone());
    }
    service.listen()?;
    service.add_driver(Arc::new(drivers::CacheDriver::new(
        thumbs.clone(),
        Some(caches.clone()),
    )))?;
    service.add_driver(Arc::new(drivers::FileDriver::local(
        places.clone(),
        thumbs.clone(),
    )))?;
    service.add_driver(Arc::new(drivers::FileDriver::volume(places, thumbs)))?;
    service.add_driver(Arc::new(node_link::NodeLink::new(
        linked,
        caches,
        true,
        Some(jobs),
    )))?;
    started()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, Arc::downgrade(&service));
    // Thumbnails an older reader made from a phone JPEG's gain map: made
    // again once, in the background.
    refresh::spawn(&service, &refreshed);
    Ok(service)
}

/// The layers [`start`]ed in this process, by the vault they serve.
fn started() -> &'static std::sync::Mutex<std::collections::HashMap<usize, std::sync::Weak<Service>>>
{
    static STARTED: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<usize, std::sync::Weak<Service>>>,
    > = std::sync::OnceLock::new();
    STARTED.get_or_init(Default::default)
}

/// A vault's key among the layers started: its address. A layer holds its
/// vault, so while the layer lives no other vault takes that address.
fn vault_key<S: helios_vault::Store>(vault: &helios_vault::Vault<S>) -> usize {
    std::ptr::from_ref(vault).addr()
}

/// The layer [`start`]ed on `vault` in this process, while it runs: for a
/// step that is handed the vault alone (an import's promise, run on its
/// own thread).
pub fn of_vault<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
) -> Option<std::sync::Arc<Service>> {
    started()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&vault_key(vault))
        .and_then(std::sync::Weak::upgrade)
}

/// The original of photo `photo` for a background run (the culling and
/// capture backfills): the file the layer has at hand now (the library's
/// copy, a card's while it is plugged in, an original fetched earlier),
/// never a fetch from another node, which would move a whole node's
/// library for a measure.
///
/// # Errors
/// Why it cannot be read now, in the layer's words ("On Ann's card,
/// unplugged"), or the node it is on, not fetched.
pub fn background_original(
    service: &Service,
    photo: &helios_vault::ImageId,
) -> Result<PathBuf, String> {
    match service.at_hand(photo, Rendition::Original) {
        Ok(Handle::Path { path }) => Ok(path),
        Ok(other) => Err(format!("served as {other:?}, not a file")),
        Err(NotHere::Unavailable(reason)) => Err(reason.message().english),
        Err(NotHere::On(node)) => Err(format!("On {node}, not fetched for a background run")),
    }
}

/// [`background_original`] on the layer `service`, when the node runs
/// one; without it no photo is read.
///
/// # Errors
/// As [`background_original`], or no layer.
pub fn background_original_on(
    service: Option<&Service>,
    photo: &helios_vault::ImageId,
) -> Result<PathBuf, String> {
    service.map_or_else(
        || Err("no photo access layer on this node".to_string()),
        |service| background_original(service, photo),
    )
}

/// What a consumer wants of a photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Rendition {
    /// The 256 px thumbnail.
    #[serde(rename = "thumb.256")]
    Thumb256,
    /// The 1024 px thumbnail.
    #[serde(rename = "thumb.1024")]
    Thumb1024,
    /// The largest preview embedded in the file.
    #[serde(rename = "preview")]
    Preview,
    /// The original file, kept as a local copy (a path or a cache slot).
    #[serde(rename = "original")]
    Original,
    /// The original's bytes, read once on the driver's channel: no local
    /// copy kept (the CLI to stdout, an export straight to its target).
    #[serde(rename = "stream")]
    Stream,
}

impl Rendition {
    /// Every rendition, smallest first.
    pub const ALL: [Self; 5] = [
        Self::Thumb256,
        Self::Thumb1024,
        Self::Preview,
        Self::Original,
        Self::Stream,
    ];

    /// Its name on the bus and in the CLI (`thumb.256`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Thumb256 => "thumb.256",
            Self::Thumb1024 => "thumb.1024",
            Self::Preview => "preview",
            Self::Original => "original",
            Self::Stream => "stream",
        }
    }

    /// The rendition named `name` (`thumb.1024`).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == name)
    }

    /// Whether it is the original's bytes, not a picture derived from them.
    pub fn is_original(self) -> bool {
        matches!(self, Self::Original | Self::Stream)
    }
}

/// How soon a consumer needs it: the priority class of its ask.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// On screen now: served first.
    Show,
    /// Likely next (a neighbour of the photo shown).
    Near,
    /// Background work (filling the cache).
    #[default]
    Fill,
}

/// A fetch under way, named in a `coming` answer and in the facts that
/// follow it until it ends.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ticket(pub String);

/// An entry of the cache service (`helios-cache`), on its disk tier.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CacheSlot {
    /// The cache kind (`thumb.256`, `photo.original`).
    pub kind: String,
    /// The entry's key in that kind (the photo's id for content identity).
    pub key: String,
}

/// Where a served rendition's bytes are: never the bytes themselves,
/// which stay off the bus (the design note, section 3.2: no shared
/// memory).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "handle", rename_all = "snake_case")]
pub enum Handle {
    /// A file on this machine: the copy itself, or a file the layer wrote.
    Path { path: PathBuf },
    /// An entry of the cache service.
    Slot { slot: CacheSlot },
    /// The bytes, read once from `driver`'s own channel under `ticket`; no
    /// local copy kept.
    Stream { driver: String, ticket: Ticket },
}

/// The answer to one photo of an ask, known at once without waiting on
/// I/O: the ask's listener reads the cache and the availability facts
/// only, and any fetch becomes [`Answer::Coming`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    /// Here now.
    Ready { handle: Handle },
    /// Being fetched: `helios.photo.rendition.ready` or `.unavailable`
    /// names `ticket` when it ends.
    Coming { ticket: Ticket },
    /// It cannot come, and why.
    Unavailable { reason: Reason },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renditions_are_named_as_the_bus_and_the_cli_name_them() {
        for r in Rendition::ALL {
            assert_eq!(Rendition::parse(r.as_str()), Some(r));
            assert_eq!(serde_json::to_value(r).unwrap(), json!(r.as_str()));
        }
        assert_eq!(Rendition::parse("thumb.512"), None);
        assert!(Rendition::Stream.is_original() && !Rendition::Preview.is_original());
    }

    /// The kinds of exception to the photo-access bans: each exception is
    /// an `#[expect(clippy::disallowed_methods)]` whose reason reads
    /// "photo access: " then its kind.
    const KINDS: &[&str] = &[
        // The layer's drivers, and the read order they stand on.
        "a driver",
        "the read order itself",
        // The file a consumer was handed by the layer, decoded.
        "decodes the file the layer handed over",
        // The paths docs/design/photo-access.md (7.1) keeps out: import,
        // fixity, backup, the node's thumbnail publishing.
        "kept out of the layer on purpose",
        // A file named for someone else (an agent, another application,
        // the fixity feed), none of its bytes read.
        "names a file, reads none of its bytes",
        // Files that are not a library's photos.
        "a test's own fixture files",
        "a tool's own files",
        "a file its user names",
        "the decoders' own crate",
    ];

    /// Every exception to the photo-access bans, file by file: a new one
    /// is a choice a review sees here, not a silent `#[expect]`.
    const EXCEPTIONS: &[(&str, usize)] = &[
        ("crates/helios-corpus/src/lib.rs", 1),
        ("crates/helios-gui/examples/thumb_bench.rs", 1),
        ("crates/helios-gui/src/agent_state.rs", 2),
        ("crates/helios-gui/src/clipboard/images.rs", 1),
        ("crates/helios-gui/src/library.rs", 1),
        ("crates/helios-gui/src/shell/calibrate_focus.rs", 1),
        ("crates/helios-gui/src/templates.rs", 1),
        ("crates/helios-gui/tests/it/develop_raw.rs", 1),
        ("crates/helios-gui/tests/it/thumbnails.rs", 1),
        ("crates/helios-library/src/signals.rs", 1),
        ("crates/helios-library/src/thumb_check.rs", 2),
        ("crates/helios-library/tests/library.rs", 1),
        ("crates/helios-load/src/lib.rs", 1),
        ("crates/helios-load/tests/colour.rs", 1),
        ("crates/helios-load/tests/load.rs", 1),
        ("crates/helios-load/tests/orientation.rs", 1),
        ("crates/helios-load/tests/roundtrip.rs", 1),
        ("crates/helios-node-core/src/calibrate.rs", 2),
        ("crates/helios-node-core/src/calibrate/look.rs", 1),
        ("crates/helios-node-core/src/library_copies.rs", 1),
        ("crates/helios-node-core/src/objects.rs", 1),
        ("crates/helios-node-core/src/photo_access/cache.rs", 1),
        ("crates/helios-node-core/src/photo_access/drivers.rs", 1),
        ("crates/helios-node-core/src/photo_access/node_link.rs", 2),
        ("crates/helios-node-core/src/photo_access/refresh.rs", 1),
        ("crates/helios-node-core/src/shared.rs", 1),
        ("crates/helios-node-core/src/workshops.rs", 1),
        ("crates/helios-node/src/lib.rs", 1),
        ("crates/helios-node/src/main.rs", 1),
        ("crates/helios-node/src/workflow/library_source.rs", 1),
        ("crates/helios-node/src/workflow/runs.rs", 1),
        ("crates/helios-node/tests/batch.rs", 1),
        ("crates/helios-parity/src/bin/mask-parity.rs", 1),
        ("crates/helios-parity/src/bin/raw-parity.rs", 1),
        ("crates/helios-parity/tests/corpus.rs", 1),
        ("crates/helios-parity/tests/raw.rs", 1),
        ("crates/helios-thumbs/src/pool.rs", 1),
        ("crates/helios-thumbs/src/read.rs", 1),
        ("crates/helios-thumbs/tests/sparse.rs", 1),
        ("crates/helios-thumbs/tests/times.rs", 1),
        ("crates/helios-vault/src/read_order.rs", 2),
    ];

    /// The Rust files under `dir`, `/`-separated paths from `root`.
    fn rust_files(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() && name != "target" && name != ".git" {
                rust_files(root, &path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let rel = path.strip_prefix(root).unwrap_or(&path);
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }

    /// No consumer reaches a photo's file itself: Clippy bans every entry
    /// point that picks a copy or reads a photo's file, in the workspace
    /// and in the UI crates (each reads its nearest `clippy.toml`). The
    /// grid's thumbnails (`shared::remote_thumb`); the read order's and
    /// the vault's picks of a copy (`ReadOrder::file` and `pick`,
    /// `Vault::file_to_read`); the decoders' file entry points
    /// (`helios_load::load` and `preview_bytes`, `helios_thumbs::read::read`);
    /// Compare's renders (`Library::file`, in the UI crates). Each
    /// exception is a reasoned `#[expect]` of a known kind ([`KINDS`]),
    /// counted file by file ([`EXCEPTIONS`]).
    #[test]
    fn clippy_bans_the_old_entry_points_outside_the_layer() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bans = |file: &str, paths: &[&str]| {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            for path in paths {
                assert!(
                    text.contains(&format!("path = \"{path}\"")),
                    "{file} bans `{path}`"
                );
            }
        };
        let workspace = [
            "helios_node_core::shared::remote_thumb",
            "helios_vault::Vault::file_to_read",
            "helios_vault::read_order::ReadOrder::file",
            "helios_vault::read_order::ReadOrder::pick",
            "helios_load::load",
            "helios_load::preview_bytes",
            "helios_thumbs::read::read",
        ];
        bans("clippy.toml", &workspace);
        for ui in [
            "helios-feature-host",
            "helios-gui",
            "helios-rack",
            "helios-storage-ui",
            "helios-ui",
        ] {
            let file = format!("crates/{ui}/clippy.toml");
            bans(&file, &workspace);
            bans(&file, &["helios_gui::library::Library::file"]);
        }

        // Every exception, of a known kind, where the table says.
        let mut files = Vec::new();
        for dir in ["crates", "plugins", "xtask"] {
            rust_files(&root, &root.join(dir), &mut files);
        }
        files.sort();
        let mut found = Vec::new();
        for file in &files {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            let reasons: Vec<&str> = text.split("reason = \"photo access: ").skip(1).collect();
            for reason in &reasons {
                assert!(
                    KINDS.iter().any(|k| reason.starts_with(k)),
                    "{file}: an exception of no known kind: `{}`",
                    reason.split('"').next().unwrap_or_default()
                );
            }
            if !reasons.is_empty() {
                found.push((file.as_str(), reasons.len()));
            }
        }
        assert_eq!(
            found, EXCEPTIONS,
            "the photo-access exceptions, file by file"
        );

        // The pickers nothing needs any more are gone: the desktop's, the
        // vault's place to open, `library.original.fetch` and the
        // original's source it read.
        let desktop =
            std::fs::read_to_string(root.join("crates/helios-node-core/src/desktop.rs")).unwrap();
        for gone in ["fn place_to_open", "fn file_to_read"] {
            assert!(!desktop.contains(gone), "the desktop's `{gone}` is gone");
        }
        let order =
            std::fs::read_to_string(root.join("crates/helios-vault/src/read_order.rs")).unwrap();
        for gone in ["fn place_to_open", "fn place<"] {
            assert!(!order.contains(gone), "the read order's `{gone}` is gone");
        }
        let shared =
            std::fs::read_to_string(root.join("crates/helios-node-core/src/shared.rs")).unwrap();
        for gone in ["library.original.fetch", "enum Source", "fn fetch_original"] {
            assert!(!shared.contains(gone), "`{gone}` is gone from `shared`");
        }

        // Compare's head renders and versions strips ask the layer too:
        // the library's snapshot of a file here is banned in the UI crates
        // (above), kept only where a file is named, not read (the agents'
        // snapshot, the clipboard's reference, the map's fixity feed, in
        // `EXCEPTIONS`); the follower that read thumbnails from fetched
        // originals is gone.
        let gui = root.join("crates/helios-gui/src");
        assert!(
            !gui.join("remote_picture.rs").exists(),
            "`remote_picture` is gone"
        );
        let pool = std::fs::read_to_string(root.join("crates/helios-thumbs/src/pool.rs")).unwrap();
        assert!(
            !pool.contains("fn load_from"),
            "the pool's `load_from` is gone"
        );
        for file in ["main.rs", "compare_originals.rs"] {
            let text = std::fs::read_to_string(gui.join(file)).unwrap();
            assert!(
                !text.contains(".file(&"),
                "{file} reads no library snapshot"
            );
        }
        // An export names each copy as the layer would serve it and asks
        // the layer for each original: its plan picks no file, its render
        // opens none of the plan's paths itself.
        let plan =
            std::fs::read_to_string(root.join("crates/helios-library/src/export.rs")).unwrap();
        for gone in ["read_order", ".file(&", "locations("] {
            assert!(!plan.contains(gone), "the export's plan uses no `{gone}`");
        }
        let export = std::fs::read_to_string(gui.join("export.rs")).unwrap();
        assert!(
            !export.contains("item.source"),
            "the export renders the layer's file, not the plan's path"
        );
        assert!(export.contains("originals.file("), "it asks the layer");
        // The culling and capture backfills read the file their caller's
        // layer names: they rank no copy and filter no location.
        let library = root.join("crates/helios-library/src");
        for file in ["cull.rs", "capture.rs"] {
            let text = std::fs::read_to_string(library.join(file)).unwrap();
            for gone in ["read_order", ".file(&", "locations("] {
                assert!(!text.contains(gone), "{file} uses no `{gone}`");
            }
            assert!(text.contains("original(id)"), "{file} asks its `Original`");
        }
        // Calibration, the workshops, the camera looks at import and the
        // workflow source read the original the layer hands them: no
        // pick of a copy, no location filtered by hand. The interactive
        // ones fetch a node's original, two at a time; the batch ones
        // read only the file at hand.
        let consumers = [
            (
                "crates/helios-node-core/src/calibrate.rs",
                "originals.fetch(",
            ),
            (
                "crates/helios-node-core/src/calibrate/look.rs",
                "at_hand(originals",
            ),
            (
                "crates/helios-node-core/src/calibrate/look/together.rs",
                "at_hand(originals",
            ),
            (
                "crates/helios-node-core/src/calibrate/look/defaults.rs",
                "original(&image)",
            ),
            (
                "crates/helios-node-core/src/workshops.rs",
                "originals.fetch(",
            ),
            (
                "crates/helios-node/src/workflow/library_source.rs",
                "background_original_on(",
            ),
        ];
        for (file, asks) in consumers {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap();
            for gone in ["file_to_read", "read_order()?.file", ".is_file()"] {
                assert!(!code.contains(gone), "{file} uses no `{gone}`");
            }
            // The workshops read the locations for the photo's name only.
            if !file.ends_with("workshops.rs") {
                assert!(!code.contains("locations("), "{file} uses no `locations(`");
            }
            assert!(code.contains(asks), "{file} asks the layer (`{asks}`)");
        }
        assert_eq!(originals::AT_ONCE, 2, "Compare's and export's bound");
    }

    #[test]
    fn show_comes_before_near_before_fill() {
        assert!(Purpose::Show < Purpose::Near && Purpose::Near < Purpose::Fill);
    }

    #[test]
    fn answers_and_handles_carry_their_tag() {
        let ready = Answer::Ready {
            handle: Handle::Path {
                path: "/photos/a.nef".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({ "answer": "ready", "handle": { "handle": "path", "path": "/photos/a.nef" } })
        );
        let stream = Answer::Coming {
            ticket: Ticket("t1".into()),
        };
        let back: Answer = serde_json::from_value(serde_json::to_value(&stream).unwrap()).unwrap();
        assert_eq!(back, stream);
        let slot = Handle::Slot {
            slot: CacheSlot {
                kind: "thumb.1024".into(),
                key: "ab".into(),
            },
        };
        let back: Handle = serde_json::from_value(serde_json::to_value(&slot).unwrap()).unwrap();
        assert_eq!(back, slot);
    }
}
