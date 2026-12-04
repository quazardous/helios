//! The node's commands on its vault's library that are not control
//! verbs: the stacks (`library.stacks.*`), darktable's sidecars kept as
//! versions (`library.importDarktable`, one sidecar file with
//! `library.keepSidecar`) and an image's edit read and saved
//! (`library.edit.head`, `library.edit.save`, a session's step written
//! with `library.edit.add`), its snapshots (`library.snapshots.get`,
//! `.set`), photos' fields set and
//! read (`library.fields.set`, `library.fields.get`), photos taken out
//! of the Library (`library.images.remove`) or turned
//! (`library.images.rotate`), their files moved to the
//! system trash as a journaled job (`library.images.trash`, its jobs
//! read with `library.trash.jobs`), the facet counts of
//! a query (`library.facets`), one value per group of a set of photos
//! from their stored measures (`library.aggregate`), the photos changed outside Helios
//! (`library.changed.list`), the import history listed
//! (`import.history.list`) and one import run again
//! (`import.history.again`, run as `library.import` by whoever serves
//! it), the library's documents (`library.documents.get`, `.set`), its
//! folders counted (`library.folders`) and their anomalies
//! (`library.folders.anomalies`, [`crate::folder_anomalies`]), where
//! the photos' copies are (`library.duplicates`, `library.offline`,
//! [`crate::library_copies`]), how well they are backed up
//! (`library.backup.coverage`, [`crate::backup_coverage`]), the workshop sessions' records
//! (`library.workshop.sessions.list`, `.set`), the albums and the quick
//! collection read (`library.albums.list`) and changed
//! (`library.albums.edit`, answering what changed for an undo history),
//! and such changes undone or done again (`library.changes.apply`).
//! `helios-node` lists them
//! with its verbs; the desktop's node serves them too
//! ([`crate::endpoint`]). They run on the vault the node owns, by whoever
//! the call's origin names; the stacks' changes are announced on the
//! node's bus.
//!
//! An image is named by its id or by an absolute path the vault knows.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::commands::{CommandSpec, Need, object};
use helios_core::Bus;
use helios_library::stacks::{self as suggest, Resolvers, RuleResolver};
use helios_library::vfolders;
use helios_vault::{ImageId, Store, Vault};
use serde_json::{Value, json};

/// The ids of the commands run here.
pub const IDS: &[&str] = &[
    "library.importDarktable",
    "library.keepSidecar",
    "library.edit.head",
    EDIT_HISTORY,
    "library.edit.save",
    "library.edit.add",
    "library.snapshots.get",
    "library.snapshots.set",
    "library.fields.set",
    REMOVE,
    ROTATE,
    DUPLICATE,
    HEADS,
    VERSIONS_LIST,
    VERSIONS_SWITCH,
    VERSIONS_REMOVE,
    TRASH,
    RESTORE,
    TRASH_LIST,
    TRASH_EMPTY,
    COPIES_TRASH,
    TRASH_JOBS,
    SIDECARS_WRITE,
    SIDECARS_JOBS,
    FILES_RENAME,
    FILES_MOVE,
    FILES_UNDO,
    FILES_JOBS,
    FOLDER_RELINK,
    "library.fields.get",
    "library.facets",
    helios_library::aggregate::COMMAND,
    "library.changed.list",
    "library.stacks.list",
    "library.stacks.create",
    "library.stacks.dissolve",
    "library.stacks.expand",
    "library.stacks.top",
    STACKS_GROUP,
    STACKS_UNGROUP,
    KEYWORDS_RENAME,
    KEYWORDS_MERGE,
    KEYWORDS_SYNONYMS_GET,
    KEYWORDS_SYNONYMS_SET,
    META_SET,
    PAIRS_PAIR,
    PAIRS_UNPAIR,
    "library.stacks.suggest",
    "library.stacks.accept",
    "library.stacks.decline",
    "library.stacks.decisions",
    "library.documents.get",
    "library.documents.set",
    "library.folders",
    crate::folder_anomalies::ANOMALIES,
    crate::library_copies::DUPLICATES,
    crate::library_copies::OFFLINE,
    crate::backup_coverage::COVERAGE,
    "library.workshop.sessions.list",
    "library.workshop.sessions.set",
    "library.albums.list",
    "library.albums.edit",
    "library.changes.apply",
    STORAGE_GET,
    HISTORY_LIST,
    AGAIN,
    STORAGE_VOLUMES,
    STORAGE_STATUSES,
    STORAGE_LEVELS,
    STORAGE_SAVE,
    STORAGE_MARK,
    STORAGE_STRATEGY_SET,
    STORAGE_CARD,
    crate::import_profiles::LIST,
    crate::import_profiles::GET,
    crate::import_profiles::SET,
    crate::import_profiles::REMOVE,
    vfolders::LIST,
    vfolders::CREATE,
    vfolders::RENAME,
    vfolders::MOVE,
    vfolders::DELETE,
    vfolders::ADD,
    vfolders::REMOVE,
    vfolders::PHOTOS,
];

/// Takes photos out of the Library (Lightroom's "Remove from Catalog"):
/// their flag only, no file touched; answers the step (`changes`), which
/// the vault's revert undoes.
pub const REMOVE: &str = "library.images.remove";

/// Turns photos a quarter left or right, or back to their file's
/// orientation (`turn`); no file touched, no pixel decoded; answers the
/// step (`changes`), which the vault's revert undoes.
pub const ROTATE: &str = "library.images.rotate";

/// Makes a new head of each photo: a copy of its current edit, or of no
/// edit (`from`: `original`), beside the others (Lightroom's "Create
/// Virtual Copy", darktable's "duplicate").
pub const DUPLICATE: &str = "library.images.duplicate";

/// How many heads each photo with more than one has.
pub const HEADS: &str = "library.versions.heads";

/// A photo's heads, numbered, the current one marked (the versions
/// strip).
pub const VERSIONS_LIST: &str = "library.versions.list";
/// Reads an image's undo history, rebuilt from the step markers of its
/// current head's line of versions (`helios_vault::edit_steps`): the
/// steps an undo walks back (oldest first) and those a redo makes again
/// (the next first), each with the edit it started from (null: the image
/// with no edit) and the one it reached.
pub const EDIT_HISTORY: &str = "library.edit.history";

/// Makes one of a photo's heads its current version: the one an edit
/// opens. Answers the step (`changes`) the vault's revert undoes.
pub const VERSIONS_SWITCH: &str = "library.versions.switch";

/// Removes a copy: one of a photo's heads with the versions only it
/// leads to, never the last. Answers the step (`changes`).
pub const VERSIONS_REMOVE: &str = "library.versions.remove";

/// Groups photos into one stack (Lightroom's "Group into Stack"), the
/// stacks they are in merged into it; answers the stack and the step
/// (`changes`) the vault's revert undoes.
pub const STACKS_GROUP: &str = "library.stacks.group";

/// Ungroups the stacks photos are in, the photos untouched; answers the
/// stacks and the step (`changes`).
pub const STACKS_UNGROUP: &str = "library.stacks.ungroup";

/// Renames a keyword branch (`from`, `to`: `|` paths) on every photo of
/// the Library, the keywords below it along; answers how many photos and
/// the step (`changes`) the vault's revert undoes.
pub const KEYWORDS_RENAME: &str = "library.keywords.rename";

/// Merges a keyword branch (`from`) into another one photos carry
/// (`into`); answers how many photos and the step (`changes`).
pub const KEYWORDS_MERGE: &str = "library.keywords.merge";

/// Every keyword's synonyms (`synonyms`: by path, a list each); a photo
/// is found under its keywords' synonyms.
pub const KEYWORDS_SYNONYMS_GET: &str = "library.keywords.synonyms.get";

/// Sets a keyword's synonyms (`keyword`: a path; `synonyms`: the list,
/// empty for none); answers them as kept and the step (`changes`) the
/// vault's revert undoes.
pub const KEYWORDS_SYNONYMS_SET: &str = "library.keywords.synonyms.set";

/// Sets photos' metadata as a group (`docs/design/library.md`, L13): the
/// fields named set on every photo (`fields`: title, description,
/// creator, copyright, rating, labels, flag; null or "" clears), the
/// fields not named kept as each photo has them, and keywords added or
/// taken off per keyword (`keywords`: `add`, `remove`); answers how many
/// photos changed and the step (`changes`) the vault's revert undoes.
pub const META_SET: &str = "library.meta.set";
/// Pairs RAW+JPEG files (`docs/design/raw-jpeg-pairs.md`): the pairs
/// found among photos (the whole Library when `images` is absent), or two
/// photos as they are (`exact`), each made one photo with the JPEG its
/// camera file, marks merged; answers the pairs with the conflicts kept
/// and the step (`changes`) the vault's revert undoes.
pub const PAIRS_PAIR: &str = "library.pairs.pair";

/// Unpairs photos (or files): each file a photo of its own again, with a
/// copy of the photo's marks and its own versions; answers the files and
/// the step (`changes`).
pub const PAIRS_UNPAIR: &str = "library.pairs.unpair";

/// Reads the library's backup strategy and the volumes it knows.
pub const STORAGE_GET: &str = "library.storage.get";

/// Reads the volumes the library knows (`volumes`, by name) and how many
/// copies of photos each holds (`photos`, by volume id).
pub const STORAGE_VOLUMES: &str = "storage.volumes";

/// Reads every photo's backup status against the library's strategy, by
/// image id (`helios_storage::strategy::statuses`).
pub const STORAGE_STATUSES: &str = "storage.statuses";

/// Reads each backup rule's counts (`helios_storage::strategy::rule_counts`):
/// photos it takes, below their minimum, at their minimum and at their
/// target; and the strategy's rules (its own, or the default rule its
/// `copies` migrate to). Empty without a strategy.
pub const STORAGE_LEVELS: &str = "storage.levels";

/// Saves what the user set on a known volume (name, roles, off site,
/// RAID); answers the volume as kept.
pub const STORAGE_SAVE: &str = "storage.volume.save";

/// Writes the identity file on a volume plugged in at `mount` and moves
/// its record to the marker's id (`helios_storage::registry::mark`).
pub const STORAGE_MARK: &str = "storage.volume.mark";

/// Keeps (or with a null `strategy` removes) the library's backup
/// strategy.
pub const STORAGE_STRATEGY_SET: &str = "storage.strategy.set";

/// Whether a card an import read is safe to format now
/// (`helios_library::import::card_safety`).
pub const STORAGE_CARD: &str = "storage.card.safety";

/// Deletes photos (Lightroom's "Remove and Delete from Disk",
/// darktable's "delete (trash)"): logical, into the Library trash
/// (`helios_library::photo_trash`). The photos leave the Library, no file
/// is touched, every copy stays, no copy quorum is asked; past the
/// trash's quota (`quota_gb`, else 20 GB) the oldest trashed photos are
/// purged, every copy on every node. `plan` only says what it would do.
pub const TRASH: &str = "library.images.trash";

/// Takes photos out of the Library trash, back in the Library.
pub const RESTORE: &str = "library.images.restore";

/// Lists the photos in the Library trash, the oldest first.
pub const TRASH_LIST: &str = "library.trash.list";

/// Empty Trash: purges every photo in the Library trash, every copy on
/// every node.
pub const TRASH_EMPTY: &str = "library.trash.empty";

/// Removes copies of photos that stay in the Library: their files to the
/// system trash as a journaled job, each checked against its photo's copy
/// quorum (refused, or asked when it relies on an offline node); `plan`
/// only says what it would do, `job` resumes a job kept, `anyway` with it
/// sends what the quorum held back (`helios_library::trash`,
/// `helios_library::quorum`).
pub const COPIES_TRASH: &str = "library.copies.trash";

/// Reads the trash jobs kept, or one (`job`), with each file's outcome.
pub const TRASH_JOBS: &str = "library.trash.jobs";

/// "Save Metadata to Files": the Library's metadata (rating, labels,
/// keywords, title, description, creator, copyright, the photo's turn)
/// merged into each copy's XMP sidecar (`photo.ext.xmp`, darktable's),
/// as a journaled job; darktable's history and every property Helios does
/// not own stay as they were. A sidecar changed outside Helios since its
/// last save is not overwritten: its photo is marked changed outside;
/// `job` with `overwrite` writes those anyway (`helios_library::sidecars`).
pub const SIDECARS_WRITE: &str = "library.sidecars.write";

/// Reads the sidecar jobs kept, or one (`job`), with each file's outcome.
pub const SIDECARS_JOBS: &str = "library.sidecars.jobs";

/// Rename: each photo's files named by a pattern of the import's
/// (`{date}-{seq}`…), the extension kept, their sidecars along, as a
/// journaled job (`helios_library::files`). With `preview`, answers the
/// new names and their collisions, nothing moved; a collision refuses
/// the job before anything moves. A node's copies are refused: that
/// node renames its own files.
pub const FILES_RENAME: &str = "library.files.rename";

/// Move to Folder: each photo's files put in a folder of this computer,
/// their sidecars along, as a journaled job; `preview` as for rename.
pub const FILES_MOVE: &str = "library.files.move";

/// Undoes a rename or move job (`job`): its files put back, those whose
/// old place was taken since failed with the reason.
pub const FILES_UNDO: &str = "library.files.undo";

/// Reads the rename and move jobs kept, or one (`job`); `resume` works a
/// job left unfinished again.
pub const FILES_JOBS: &str = "library.files.jobs";

/// Find Missing Folder: the photos under `from` (missing) pointed at the
/// same paths under `to` in one step, the rest looked for under `to` by
/// content.
pub const FOLDER_RELINK: &str = "library.folder.relink";

/// Lists the import history (`helios_library::import_history`).
pub const HISTORY_LIST: &str = "import.history.list";

/// Runs an import of the history again: answered as `library.import` with
/// its record's params, by the node's importer ([`again_params`]).
pub const AGAIN: &str = "import.history.again";

/// The `library.import` params that run again the import of the history
/// that `params` names (`id`).
///
/// # Errors
/// No such import, or one an importer plugin listed.
pub fn again_params<S: Store>(vault: &Vault<S>, params: &Value) -> Result<Value, String> {
    let id = params["id"]
        .as_str()
        .ok_or("`id` is missing: an import of `import.history.list`")?;
    // Its darktable choice too: `library.import` takes it.
    helios_library::import_history::again(vault, id)
}

/// Whether `id` is one of the commands run here.
pub fn handles(id: &str) -> bool {
    IDS.contains(&id)
}

fn string() -> Value {
    json!({ "type": "string" })
}

fn absolute() -> Value {
    json!({ "type": "string", "description": "an absolute path" })
}

/// A keyword's path, levels joined with `|` (`Animals|Dog`).
fn keyword_path(about: &str) -> Value {
    json!({ "type": "string",
            "description": format!("{about}: a keyword path, levels joined with `|`") })
}

fn images() -> Value {
    json!({ "type": "array", "items": { "type": "string" },
            "description": "image ids, or absolute paths the vault knows" })
}

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let stack = || ("stack", string(), true);
    let decision = || ("decision", string(), true);
    let library = |id: &str, label: &str| CommandSpec::new(id, label, "Library").needs(Need::Vault);
    vec![
        library(
            "library.importDarktable",
            "Keep darktable's sidecars as versions",
        )
        .params(object(&[(
            "paths",
            json!({ "type": "array", "items": { "type": "string", "description": "an absolute path" } }),
            true,
        )])),
        library(
            "library.keepSidecar",
            "Keep one darktable sidecar of an image as a version",
        )
        .params(object(&[
            ("image", absolute(), true),
            ("sidecar", absolute(), true),
            (
                "version",
                json!({ "type": "integer", "minimum": 0,
                        "description": "darktable's duplicate number, 0 for the base sidecar" }),
                true,
            ),
            ("exact", json!({ "type": "boolean" }), false),
            ("base", json!({ "type": "boolean" }), false),
        ])),
        library(
            "library.edit.head",
            "Read an image's newest edit, or one of its versions by id",
        )
        .params(object(&[
            ("image", string(), true),
            (
                "version",
                json!({ "type": "string",
                        "description": "one of the image's versions (hex), else its current head" }),
                false,
            ),
        ]))
        .read_only(),
        library(EDIT_HISTORY, "Read an image's undo history, rebuilt from its versions")
            .params(object(&[("image", string(), true)]))
            .read_only(),
        library("library.edit.save", "Save a step of an image's edit").params(object(&[
            ("image", string(), true),
            ("edit", json!({ "type": "object" }), true),
            ("label", string(), true),
        ])),
        library("library.edit.add", "Write a step of an edit session").params(object(&[
            (
                "version",
                json!({ "type": "object",
                        "description": "the version (id, image, parents, edit, origin, at, label, meta)" }),
                true,
            ),
            (
                "step",
                json!({ "type": "integer", "minimum": 1, "description": "the session's step number" }),
                true,
            ),
            ("inProgress", json!({ "type": "boolean" }), false),
            (
                "edited",
                json!({ "type": "boolean",
                        "description": "the edit changes the image from its original (kept as its `edited` field)" }),
                false,
            ),
        ])),
        library("library.snapshots.get", "Read an image's snapshots")
            .params(object(&[("image", string(), true)]))
            .read_only(),
        library("library.snapshots.set", "Keep an image's snapshots").params(object(&[
            ("image", string(), true),
            (
                "snapshots",
                json!({ "type": "array", "items": { "type": "object" },
                        "description": "{id, name, origin, at, version}: version null for the image with no edit" }),
                true,
            ),
        ])),
        library("library.fields.set", "Set photos' fields").params(object(&[(
            "changes",
            json!({ "type": "array", "items": { "type": "object" },
                    "description": "{image, field, value, op}: a field set (value null clears it); \
                                    op `add` or `remove` puts a name in or out of a set field, \
                                    `set_if_absent` sets only an empty field" }),
            true,
        )])),
        library(
            REMOVE,
            "Take photos out of the Library, their files untouched",
        )
        .params(object(&[("images", images(), true)])),
        library(
            ROTATE,
            "Turn photos a quarter left or right, or back to their file's orientation",
        )
        .params(object(&[
            ("images", images(), true),
            (
                "turn",
                json!({ "type": "string", "enum": ["left", "right", "reset"],
                        "description": "left (counter-clockwise), right (clockwise) or reset" }),
                true,
            ),
        ])),
        library(
            DUPLICATE,
            "Make a new version of photos, from their current edit or the original",
        )
        .params(object(&[
            ("images", images(), true),
            (
                "from",
                json!({ "type": "string", "enum": ["current", "original"],
                        "description": "current (the newest head's edit, the default) or original (no edit)" }),
                false,
            ),
        ])),
        library(HEADS, "Count the heads of photos with more than one").read_only(),
        library(
            VERSIONS_LIST,
            "List a photo's versions (its heads), numbered, the current one marked",
        )
        .params(object(&[(
            "image",
            json!({ "type": "string", "description": "a photo id (hex) or a file path" }),
            true,
        )]))
        .read_only(),
        library(
            VERSIONS_SWITCH,
            "Make one of a photo's versions its current one, the one an edit opens",
        )
        .params(object(&[
            (
                "image",
                json!({ "type": "string", "description": "a photo id (hex) or a file path" }),
                true,
            ),
            (
                "version",
                json!({ "type": "string", "description": "the head's version id (hex)" }),
                true,
            ),
        ])),
        library(
            VERSIONS_REMOVE,
            "Remove one of a photo's versions (a copy) with the edits only it holds; undoable",
        )
        .params(object(&[
            (
                "image",
                json!({ "type": "string", "description": "a photo id (hex) or a file path" }),
                true,
            ),
            (
                "version",
                json!({ "type": "string", "description": "the head's version id (hex)" }),
                true,
            ),
        ])),
        library(
            TRASH,
            "Delete photos into the Library trash: no file touched until a purge",
        )
        .params(object(&[
            ("images", images(), true),
            (
                "plan",
                json!({ "type": "boolean",
                        "description": "only say how many photos and bytes would go to the trash" }),
                false,
            ),
            (
                "quota_gb",
                json!({ "type": "number",
                        "description": "the trash's quota in GB (library.trash.quota_gb); 20 when not given" }),
                false,
            ),
        ])),
        library(RESTORE, "Put photos back from the Library trash")
            .params(object(&[("images", images(), true)])),
        library(TRASH_LIST, "List the photos in the Library trash, the oldest first").read_only(),
        library(
            TRASH_EMPTY,
            "Empty the Library trash: every copy of its photos deleted on every node",
        ),
        library(
            COPIES_TRASH,
            "Remove copies of photos that stay in the Library, as a journaled job",
        )
        .params(object(&[
            ("images", images(), false),
            (
                "plan",
                json!({ "type": "boolean",
                        "description": "only say which files would go and which are refused" }),
                false,
            ),
            (
                "job",
                json!({ "type": "string",
                        "description": "a job kept, to resume: its pending and failed files" }),
                false,
            ),
            (
                "anyway",
                json!({ "type": "boolean",
                        "description": "with `job`: \"Delete anyway\", the files the copy quorum held back go too" }),
                false,
            ),
        ])),
        library(TRASH_JOBS, "Read the trash jobs and each file's outcome")
            .params(object(&[("job", string(), false)]))
            .read_only(),
        library(
            SIDECARS_WRITE,
            "Save photos' metadata to their XMP sidecars, as a journaled job",
        )
        .params(object(&[
            ("images", images(), false),
            (
                "job",
                json!({ "type": "string",
                        "description": "a job kept, to resume: its pending and failed files" }),
                false,
            ),
            (
                "overwrite",
                json!({ "type": "boolean",
                        "description": "with `job`: the sidecars changed outside Helios are written too" }),
                false,
            ),
        ])),
        library(SIDECARS_JOBS, "Read the sidecar jobs and each file's outcome")
            .params(object(&[("job", string(), false)]))
            .read_only(),
        library(FILES_RENAME, "Rename photos' files by a pattern, sidecars along, as a journaled job")
            .params(object(&[
                ("images", images(), true),
                (
                    "pattern",
                    json!({ "type": "string",
                            "description": "the new name without its extension: {date}, {time}, {year}, {month}, {day}, {camera}, {maker}, {frame}, {stem}, {seq}, {seq:N}" }),
                    true,
                ),
                (
                    "preview",
                    json!({ "type": "boolean", "description": "answer the new names and collisions, move nothing" }),
                    false,
                ),
            ])),
        library(FILES_MOVE, "Move photos' files to a folder, sidecars along, as a journaled job")
            .params(object(&[
                ("images", images(), true),
                (
                    "folder",
                    json!({ "type": "string", "description": "a folder of this computer, its full path" }),
                    true,
                ),
                (
                    "preview",
                    json!({ "type": "boolean", "description": "answer the new places and collisions, move nothing" }),
                    false,
                ),
            ])),
        library(FILES_UNDO, "Put back the files a rename or move job moved")
            .params(object(&[("job", string(), true)])),
        library(FILES_JOBS, "Read the rename and move jobs, or resume one left unfinished")
            .params(object(&[
                ("job", string(), false),
                (
                    "resume",
                    json!({ "type": "boolean", "description": "with `job`: work its pending and failed files again" }),
                    false,
                ),
            ])),
        library(FOLDER_RELINK, "Find a missing folder at its new place and relink its photos")
            .params(object(&[
                ("from", string(), true),
                ("to", string(), true),
            ])),
        library("library.fields.get", "Read photos' fields")
            .params(object(&[
                ("images", images(), true),
                (
                    "fields",
                    json!({ "type": "array", "items": { "type": "string" } }),
                    true,
                ),
                (
                    "locations",
                    json!({ "type": "boolean",
                            "description": "each row with where its copies are (`locations`)" }),
                    false,
                ),
            ]))
            .read_only(),
        library("library.facets", "Count the photos of a query by facet")
            .params(object(&[
                (
                    "query",
                    json!({ "type": "object",
                            "description": "which photos, as a cursor's query (docs/protocol.md, Cursors)" }),
                    false,
                ),
                (
                    "rule",
                    json!({ "type": "object",
                            "description": "the backup rule the `backup` facet counts against" }),
                    false,
                ),
            ]))
            .read_only(),
        library(
            helios_library::aggregate::COMMAND,
            "Aggregate a stored measure over a set of photos",
        )
        .params(object(&[
            (
                "query",
                json!({ "type": "string",
                        "description": "the photos a search finds (`rating:>=3 camera:~Z`; empty: every photo); `images` instead" }),
                false,
            ),
            ("images", images(), false),
            (
                "measure",
                json!({ "type": "string",
                        "description": "a stored numeric field (`focus`, `clip_white`, `rating`, `iso`…); optional for `count` and `best`" }),
                false,
            ),
            (
                "op",
                json!({ "type": "string", "enum": helios_library::aggregate::Op::ALL }),
                true,
            ),
            (
                "by",
                json!({ "type": "string", "enum": helios_library::aggregate::GroupBy::ALL,
                        "description": "how the set is split (default `all`)" }),
                false,
            ),
            (
                "p",
                json!({ "type": "number", "minimum": 0, "maximum": 100,
                        "description": "the percentile `percentile` computes (required for it)" }),
                false,
            ),
            (
                "gap_minutes",
                json!({ "type": "number", "minimum": 0,
                        "description": "`session`: a new session when a shot starts further than this after the previous shot ended (its capture time plus its exposure time; default 30)" }),
                false,
            ),
        ]))
        .read_only(),
        library(
            "library.changed.list",
            "List the photos changed outside Helios",
        )
        .read_only(),
        library("library.stacks.list", "List the stacks").read_only(),
        library("library.stacks.create", "Stack images").params(object(&[
            ("images", images(), true),
            ("top", json!({ "type": ["string", "null"] }), false),
        ])),
        library("library.stacks.dissolve", "Dissolve a stack").params(object(&[stack()])),
        library("library.stacks.expand", "Expand or collapse a stack").params(object(&[
            stack(),
            ("expanded", json!({ "type": "boolean" }), true),
        ])),
        library("library.stacks.top", "Put an image on top of its stack")
            .params(object(&[stack(), ("image", string(), true)])),
        library(
            STACKS_GROUP,
            "Group photos into one stack, the stacks they are in merged; undoable",
        )
        .params(object(&[
            ("images", images(), true),
            (
                "top",
                json!({ "type": ["string", "null"],
                        "description": "the photo on top, else the first merged stack's top, else the first photo" }),
                false,
            ),
        ])),
        library(
            STACKS_UNGROUP,
            "Ungroup the stacks photos are in, the photos untouched; undoable",
        )
        .params(object(&[("images", images(), true)])),
        library(
            KEYWORDS_RENAME,
            "Rename a keyword branch on every photo, the keywords below it along; undoable",
        )
        .params(object(&[
            ("from", keyword_path("the branch renamed"), true),
            ("to", keyword_path("its new path, no keyword yet"), true),
        ])),
        library(
            KEYWORDS_MERGE,
            "Merge a keyword branch into another on every photo; undoable",
        )
        .params(object(&[
            ("from", keyword_path("the branch merged"), true),
            ("into", keyword_path("the branch it goes into, carried by photos"), true),
        ])),
        library(
            KEYWORDS_SYNONYMS_GET,
            "List every keyword's synonyms, by path",
        )
        .params(object(&[])),
        library(
            KEYWORDS_SYNONYMS_SET,
            "Set a keyword's synonyms, under which its photos are found too; undoable",
        )
        .params(object(&[
            ("keyword", keyword_path("the keyword"), true),
            (
                "synonyms",
                json!({ "type": "array", "items": { "type": "string" },
                        "description": "its other names (no `|`), empty for none" }),
                true,
            ),
        ])),
        library(
            META_SET,
            "Set metadata on photos as a group, the fields not named kept; undoable",
        )
        .params(object(&[
            ("images", images(), true),
            (
                "fields",
                json!({ "type": "object",
                        "description": "a value per field set on every photo: title, description, creator, \
                                        copyright (text; null or \"\" clears), rating (0 to 5), labels \
                                        (a list of colours), flag (pick, reject or none), gps \
                                        ({ lat, lon, alt? } in decimal degrees and metres; null clears)" }),
                false,
            ),
            (
                "keywords",
                json!({ "type": "object",
                        "properties": {
                            "add": { "type": "array", "items": { "type": "string" } },
                            "remove": { "type": "array", "items": { "type": "string" } }
                        },
                        "description": "keyword paths (levels joined with `|`) added to every photo, \
                                        or taken off with those below them" }),
                false,
            ),
            (
                "labels",
                json!({ "type": "object",
                        "properties": {
                            "add": { "type": "array", "items": { "type": "string" } },
                            "remove": { "type": "array", "items": { "type": "string" } }
                        },
                        "description": "colour labels added to or taken off every photo, one by one, \
                                        the others kept" }),
                false,
            ),
        ])),
        library(
            PAIRS_PAIR,
            "Pair RAW+JPEG files: one photo each, the JPEG its camera file, marks merged; undoable",
        )
        .params(object(&[
            (
                "images",
                json!({ "type": ["array", "null"], "items": { "type": "string" },
                        "description": "photos (ids or paths) to find pairs among; the whole Library when absent" }),
                false,
            ),
            (
                "exact",
                json!({ "type": ["boolean", "null"],
                        "description": "pair the two photos given as they are (a raw and a JPEG or HEIF), whatever their names" }),
                false,
            ),
        ])),
        library(
            PAIRS_UNPAIR,
            "Unpair photos: each file a photo of its own again; undoable",
        )
        .params(object(&[("images", images(), true)])),
        library("library.stacks.suggest", "Suggest stacks").params(object(&[
            ("images", images(), false),
            ("resolver", json!({ "type": ["string", "null"] }), false),
            (
                "window",
                json!({ "type": ["number", "null"], "minimum": 0 }),
                false,
            ),
            (
                "distance",
                json!({ "type": ["integer", "null"], "minimum": 0 }),
                false,
            ),
        ])),
        library("library.stacks.accept", "Accept suggested stacks").params(object(&[
            decision(),
            (
                "groups",
                json!({ "type": ["array", "null"], "items": { "type": "integer", "minimum": 0 } }),
                false,
            ),
        ])),
        library("library.stacks.decline", "Decline suggested stacks")
            .params(object(&[decision()])),
        library("library.stacks.decisions", "List the stack suggestions").read_only(),
        library("library.documents.get", "Read a library document")
            .params(object(&[("ns", string(), true), ("key", string(), true)]))
            .read_only(),
        library("library.documents.set", "Keep a library document").params(object(&[
            ("ns", string(), true),
            ("key", string(), true),
            (
                "document",
                json!({ "description": "any JSON value; null removes the document" }),
                true,
            ),
        ])),
        library("library.folders", "Count the photos by folder")
            .params(object(&[(
                "query",
                json!({ "type": "object",
                        "description": "which photos, as a cursor's query (docs/protocol.md, Cursors)" }),
                false,
            )]))
            .read_only(),
        library(
            crate::folder_anomalies::ANOMALIES,
            "Find the folders counted under two volumes, gone or empty",
        )
        .params(object(&[
            (
                "disk",
                json!({ "type": "boolean",
                        "description": "look at this machine's disk for folders gone or empty (true by default)" }),
                false,
            ),
            (
                "limit",
                json!({ "type": "integer", "minimum": 1,
                        "description": "at most this many anomalies (1000 by default)" }),
                false,
            ),
        ]))
        .read_only(),
        library(
            crate::library_copies::DUPLICATES,
            "Find the exact duplicates: photos with two copies on this node, or copies on two nodes",
        )
        .params(object(&[
            (
                "scope",
                json!({ "type": "string", "enum": ["local", "cross", "all"],
                        "description": "local: two copies on this node; cross: copies on two nodes; all (the default): both" }),
                false,
            ),
            (
                "limit",
                json!({ "type": "integer", "minimum": 1,
                        "description": "at most this many groups (1000 by default); the totals count them all" }),
                false,
            ),
        ]))
        .read_only(),
        library(
            crate::library_copies::OFFLINE,
            "Find the photos with no copy this node can read, grouped by why",
        )
        .params(object(&[
            (
                "disk",
                json!({ "type": "boolean",
                        "description": "look at this machine's disk for copies said present (true by default)" }),
                false,
            ),
            (
                "limit",
                json!({ "type": "integer", "minimum": 1,
                        "description": "at most this many examples per group (1000 by default)" }),
                false,
            ),
        ]))
        .read_only(),
        library(
            crate::backup_coverage::COVERAGE,
            "Measure the photos' backups against the backup strategy: the photos short of their minimum, the copies on each support, the cards safe to format",
        )
        .params(object(&[(
            "limit",
            json!({ "type": "integer", "minimum": 1,
                    "description": "at most this many groups of photos short, and examples each (1000 by default)" }),
            false,
        )]))
        .read_only(),
        library(
            "library.workshop.sessions.list",
            "List the workshop sessions' records",
        )
        .read_only(),
        library(
            "library.workshop.sessions.set",
            "Keep or drop a workshop session's record",
        )
        .params(object(&[
            ("id", string(), true),
            (
                "record",
                json!({ "type": ["object", "null"], "description": "null drops the record" }),
                true,
            ),
        ])),
        library(
            "library.albums.list",
            "List the albums, the quick collections (`quicks`) and the target's key (`target`); `quick`: the target's photos",
        )
        .read_only(),
        library("library.albums.edit", "Change an album or a quick collection (quick ops: `id` names it, none: the target)").params(
            object(&[
                (
                    "op",
                    json!({ "type": "string", "enum": ALBUM_OPS }),
                    true,
                ),
                ("id", string(), false),
                ("name", string(), false),
                ("images", images(), false),
                ("set", json!({ "type": ["string", "null"] }), false),
                ("members", json!({ "type": "boolean" }), false),
                ("clear", json!({ "type": "boolean" }), false),
                (
                    "from",
                    json!({ "type": "string", "description": "quickSave: the quick collection saved (none: the target)" }),
                    false,
                ),
                (
                    "rules",
                    json!({ "type": "object", "description": "a smart album's rules (docs/protocol.md, Cursors)" }),
                    false,
                ),
            ]),
        ),
        library(
            "library.changes.apply",
            "Undo or redo a step of the library's history",
        )
        .params(object(&[
            (
                "changes",
                json!({ "type": "object",
                        "description": "what the step changed, as library.albums.edit answers it" }),
                true,
            ),
            (
                "forward",
                json!({ "type": "boolean", "description": "true: done again; false: undone" }),
                true,
            ),
        ])),
        library(
            STORAGE_GET,
            "Read the backup strategy and the volumes the library knows",
        )
        .read_only(),
        CommandSpec::new(HISTORY_LIST, "List the import history", "Library")
            .needs(Need::Vault)
            .params(object(&[
                (
                    "limit",
                    json!({ "type": ["integer", "null"], "minimum": 1 }),
                    false,
                ),
                (
                    "images",
                    json!({ "type": "boolean", "description": "each import's photos (ids) too" }),
                    false,
                ),
            ]))
            .read_only(),
        CommandSpec::new(AGAIN, "Import again", "Library")
            .needs(Need::Vault)
            .params(object(&[(
                "id",
                json!({ "type": "string", "description": "an import's id, from import.history.list" }),
                true,
            )])),
        library(
            STORAGE_VOLUMES,
            "Read the volumes the library knows and its photos on each",
        )
        .read_only(),
        library(
            STORAGE_STATUSES,
            "Read every photo's backup status against the strategy",
        )
        .read_only(),
        library(
            STORAGE_LEVELS,
            "Read each backup rule's photos below their minimum and at their target",
        )
        .read_only(),
        library(STORAGE_SAVE, "Save a volume's name, roles and flags").params(object(&[(
            "volume",
            json!({ "type": "object", "description": "a volume as storage.volumes reads it" }),
            true,
        )])),
        library(STORAGE_MARK, "Write a volume's identity file").params(object(&[
            (
                "volume",
                json!({ "type": "object", "description": "a volume as storage.volumes reads it" }),
                true,
            ),
            ("mount", absolute(), true),
            (
                "library",
                json!({ "type": "string", "description": "the library the marker names" }),
                true,
            ),
        ])),
        library(STORAGE_STRATEGY_SET, "Set the library's backup strategy").params(object(&[(
            "strategy",
            json!({ "type": ["object", "null"], "description": "null removes it" }),
            true,
        )])),
        library(STORAGE_CARD, "Say whether a card is safe to format")
            .params(object(&[
                ("root", absolute(), true),
                ("path", absolute(), true),
                ("label", string(), true),
                (
                    "files",
                    json!({ "type": "array", "items": { "type": "array" },
                            "description": "[path, image id or null] for each file read on the card" }),
                    true,
                ),
            ]))
            .read_only(),
        CommandSpec::new(crate::import_profiles::LIST, "List the import profiles", "Library")
            .needs(Need::Vault)
            .read_only(),
        CommandSpec::new(crate::import_profiles::GET, "Read an import profile", "Library")
            .needs(Need::Vault)
            .params(object(&[("id", profile_id(), true)]))
            .read_only(),
        CommandSpec::new(crate::import_profiles::SET, "Keep an import profile", "Library")
            .needs(Need::Vault)
            .params(object(&[(
                "profile",
                json!({ "type": "object",
                        "description": "added, or the one of its id replaced (an empty id is made of its name)",
                        "properties": {
                            "id": string(),
                            "name": string(),
                            "choices": { "type": "object",
                                         "description": "copy_folders, into, layout, rename, duplicates, darktable, camera_look, filter, apply; a choice missing is the local sources' default" }
                        },
                        "required": ["id", "name", "choices"] }),
                true,
            )])),
        CommandSpec::new(crate::import_profiles::REMOVE, "Remove an import profile", "Library")
            .needs(Need::Vault)
            .params(object(&[("id", profile_id(), true)])),
        library(
            vfolders::LIST,
            "List a virtual folder's folders with their photo counts (`all`: every folder below it)",
        )
        .params(object(&[
            ("parent", vfolder(), false),
            (
                "all",
                json!({ "type": "boolean", "description": "every folder below, not only its children" }),
                false,
            ),
            (
                "photos",
                json!({ "type": "boolean", "description": "each folder's own photos by id, for their presence" }),
                false,
            ),
        ]))
        .read_only(),
        library(vfolders::CREATE, "Make a virtual folder; undoable").params(object(&[
            ("parent", vfolder(), false),
            ("name", string(), true),
        ])),
        library(vfolders::RENAME, "Rename a virtual folder; undoable").params(object(&[
            ("folder", vfolder(), true),
            ("name", string(), true),
        ])),
        library(
            vfolders::MOVE,
            "Move a virtual folder into another; undoable",
        )
        .params(object(&[("folder", vfolder(), true), ("into", vfolder(), false)])),
        library(
            vfolders::DELETE,
            "Delete a virtual folder holding no folder (`photos`: `unlink` to unlink its photos); undoable",
        )
        .params(object(&[
            ("folder", vfolder(), true),
            (
                "photos",
                json!({ "type": "string", "enum": ["unlink"] }),
                false,
            ),
        ])),
        library(
            vfolders::ADD,
            "Link photos to a virtual folder, no file touched; undoable",
        )
        .params(object(&[("folder", vfolder(), true), ("images", vfolder_images(), true)])),
        library(
            vfolders::REMOVE,
            "Unlink photos from a virtual folder, no file touched; undoable",
        )
        .params(object(&[("folder", vfolder(), true), ("images", vfolder_images(), true)])),
        library(
            vfolders::PHOTOS,
            "A virtual folder's photos by id, recursive unless `recursive` is false, paged",
        )
        .params(object(&[
            ("folder", vfolder(), false),
            ("recursive", json!({ "type": "boolean" }), false),
            ("offset", json!({ "type": "integer", "minimum": 0 }), false),
            ("limit", json!({ "type": "integer", "minimum": 0 }), false),
        ]))
        .read_only(),
    ]
}

/// A virtual folder: its id or its path from the root.
fn vfolder() -> Value {
    json!({ "type": ["integer", "string"],
            "description": "a virtual folder's id, or its `/`-separated path from the root" })
}

/// Photo ids, as `library.vfolder.add` and `.remove` take them.
fn vfolder_images() -> Value {
    json!({ "type": "array", "items": { "type": "string", "description": "a photo id" } })
}

fn profile_id() -> Value {
    json!({ "type": "string", "description": "a profile's id, from import.profiles.list" })
}

/// The id of the import command, run by the node's importer.
pub const IMPORT: &str = "library.import";

/// `library.import`'s spec: files and folders imported into the library,
/// copied or not. With `paths`, it answers once done with its report;
/// with a `source` and a `rule`, at once with a promise of its outcome
/// ([`crate::import_promise`]).
pub fn import_spec() -> CommandSpec {
    let or_null = |kind: &str| json!({ "type": [kind, "null"] });
    CommandSpec::new(IMPORT, "Import into the library", "Library")
        .params(object(&[
            (
                "paths",
                json!({ "type": "array", "items": absolute(),
                        "description": "imported now: the answer is the import's report" }),
                false,
            ),
            (
                "source",
                json!({ "type": "string",
                        "description": "an absolute path: a folder or a card, imported by `rule`; the answer is a promise" }),
                false,
            ),
            (
                "rule",
                json!({ "description": "what of the source: `all` (the default), `new` (what the library does not know), or `{\"items\": [absolute paths]}`; the answer is a promise",
                        "anyOf": [
                            { "type": "string", "enum": ["all", "new"] },
                            { "type": "object", "properties": { "items": { "type": "array", "items": absolute(), "minItems": 1 } },
                              "required": ["items"], "additionalProperties": false }
                        ] }),
                false,
            ),
            (
                "remote",
                json!({ "type": "string",
                        "description": "photos chosen in a service's page (Google Photos), handed to the node by the process holding their connector: downloaded and imported by `rule` (`all` or `new`); the answer is a promise" }),
                false,
            ),
            ("copy", json!({ "type": "boolean" }), false),
            ("into", json!({ "type": ["string", "null"], "description": "an absolute path" }), false),
            ("rename", json!({ "type": ["string", "null"], "description": "a rename pattern" }), false),
            (
                "layout",
                json!({ "type": ["string", "null"], "enum": ["day", "month", "year", "flat", null] }),
                false,
            ),
            (
                "duplicates",
                json!({ "type": ["string", "null"], "enum": ["skip", "keep", "ask", null] }),
                false,
            ),
            ("signals", or_null("boolean"), false),
            (
                "darktable",
                json!({ "type": ["boolean", "null"],
                        "description": "each photo's darktable sidecars kept as its versions (off when absent)" }),
                false,
            ),
            (
                "camera_look",
                json!({ "type": ["boolean", "null"],
                        "description": "the cameras' default looks put on the raws brought in (on when absent)" }),
                false,
            ),
            ("filter", helios_library::import_profile::filter_schema(), false),
            ("apply", helios_library::import_profile::apply_schema(), false),
            (
                "profile",
                json!({ "type": "string",
                        "description": "an import profile's id (import.profiles.list): its choices, under the options given beside it" }),
                false,
            ),
        ]))
        .needs(Need::Vault)
}

/// An import's options from `library.import`'s params; `cancel` stops it
/// before its next file.
pub fn import_options(
    params: &Value,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
) -> Result<helios_library::import::Options, String> {
    use helios_library::import::{Duplicates, Layout, Options, Placement};
    let mut options = Options::default();
    let into = params["into"].as_str().map(PathBuf::from);
    if params["copy"] == true || into.is_some() {
        options.placement = Placement::Copy { into };
    }
    if let Some(pattern) = params["rename"].as_str() {
        options.rename = Some(helios_library::rename::Pattern::parse(pattern)?);
    }
    if let Some(layout) = params["layout"].as_str() {
        options.layout = Layout::parse(layout)?;
    }
    if let Some(duplicates) = params["duplicates"].as_str() {
        options.duplicates = Duplicates::parse(duplicates)?;
    }
    if let Some(signals) = params["signals"].as_bool() {
        options.signals = signals;
    }
    if let Some(darktable) = params["darktable"].as_bool() {
        options.darktable = darktable;
    }
    helios_library::import_profile::read(params, &mut options)?;
    options.cancel = cancel;
    Ok(options)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `library.images.trash`, `library.images.restore`, `library.trash.list`
/// and `library.trash.empty`: the Library trash.
fn photo_trash<S: Store>(
    vault: &Vault<S>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    use helios_library::photo_trash as bin;
    let purged = |p: &bin::Purged| {
        json!({
            "purged": p.images.len(),
            "bytes": p.bytes,
            "job": p.job.as_ref().map(|j| j.id.clone()),
        })
    };
    let os = helios_library::trash::bin();
    match id {
        TRASH_LIST => {
            // Each with its file's name, for the Trash view.
            let mut photos = Vec::new();
            for t in bin::list(vault)? {
                let name = helios_vault::ImageId::from_hex(&t.image)
                    .ok()
                    .and_then(|id| vault.locations(&id).ok())
                    .and_then(|l| {
                        l.first()?
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    })
                    .unwrap_or_default();
                let mut row = to_json(&t);
                row["name"] = json!(name);
                photos.push(row);
            }
            Ok(json!({ "photos": photos }))
        }
        TRASH_EMPTY => Ok(purged(&bin::empty(vault, &*os, origin, now())?)),
        RESTORE => {
            let ids = named(vault, params, "images")?;
            let changes = bin::restore(vault, &ids, origin, now())?;
            Ok(json!({ "restored": ids.len(), "changes": to_json(&changes) }))
        }
        _ => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            if params["plan"].as_bool() == Some(true) {
                let mut bytes = 0;
                for id in &ids {
                    bytes += vault.image(id)?.map_or(0, |i| i.size);
                }
                return Ok(json!({ "images": ids.len(), "bytes": bytes }));
            }
            let changes = bin::trash(vault, &ids, origin, now())?;
            let quota = bin::quota_bytes(params["quota_gb"].as_f64());
            let over = bin::enforce_quota(vault, quota, &*os, origin, now())?;
            Ok(json!({
                "trashed": ids.len(),
                "removed": changes.images.len(),
                "quota": purged(&over),
                "changes": to_json(&changes),
            }))
        }
    }
}

/// `library.sidecars.write`: a new job worked, or a job resumed.
fn sidecars<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    use helios_library::sidecars::{self, Outcome};
    let id = if let Some(job) = params["job"].as_str() {
        if params["overwrite"].as_bool() == Some(true) {
            sidecars::overwrite(vault, job)?;
        }
        job.to_string()
    } else {
        let ids = named(vault, params, "images")?;
        if ids.is_empty() {
            return Err("`images` names no photo".into());
        }
        let volumes = helios_library::trash::volumes(vault)?;
        sidecars::start(vault, &ids, &volumes, origin, now())?.id
    };
    let jobs = helios_core::jobs::Jobs::new(Arc::clone(bus));
    let job = sidecars::work(vault, &id, Some(&jobs), now())?;
    let of = |outcome: Outcome| {
        job.files
            .iter()
            .filter(|f| f.outcome == outcome)
            .collect::<Vec<_>>()
    };
    Ok(json!({
        "job": job.id,
        "written": job.count(Outcome::Written),
        "missing": job.count(Outcome::Missing),
        "conflicts": to_json(&of(Outcome::Conflict)),
        "refused": to_json(&of(Outcome::Refused)),
        "failed": to_json(&of(Outcome::Failed)),
    }))
}

/// What a rename or move job did, for the host's bell.
fn files_done(job: &helios_library::files::Job) -> Value {
    use helios_library::files::Outcome;
    let of = |outcome: Outcome| {
        job.steps
            .iter()
            .filter(|s| s.outcome == outcome)
            .collect::<Vec<_>>()
    };
    json!({
        "job": job.id,
        "moved": job.count(Outcome::Done),
        "missing": job.count(Outcome::Missing),
        "refused": to_json(&of(Outcome::Refused)),
        "failed": to_json(&of(Outcome::Failed)),
    })
}

/// `library.files.rename`, `.move`, `.undo`, `.jobs` and
/// `library.folder.relink`.
fn files<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    use helios_library::files::{self, Action};
    let volumes = helios_library::trash::volumes(vault)?;
    let jobs = helios_core::jobs::Jobs::new(Arc::clone(bus));
    let text = |field: &str| {
        params[field]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| format!("`{field}` is required"))
    };
    let job = match id {
        FILES_RENAME | FILES_MOVE => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            let action = if id == FILES_RENAME {
                Action::Rename {
                    pattern: text("pattern")?.to_string(),
                }
            } else {
                Action::Move {
                    folder: std::path::PathBuf::from(text("folder")?),
                }
            };
            if params["preview"].as_bool() == Some(true) {
                let steps = files::plan(vault, &ids, &action, &volumes)?;
                return Ok(json!({ "steps": to_json(&steps) }));
            }
            files::start(vault, &ids, action, &volumes, origin, now())?
        }
        FILES_UNDO => files::reverse(vault, text("job")?, origin, now())?,
        FOLDER_RELINK => {
            let done = files::relink(
                vault,
                std::path::Path::new(text("from")?),
                std::path::Path::new(text("to")?),
                &volumes,
                now(),
            )?;
            return Ok(to_json(&done));
        }
        _ => match params["job"].as_str() {
            Some(job) if params["resume"].as_bool() == Some(true) => {
                files::get(vault, job)?.ok_or_else(|| format!("no file job {job}"))?
            }
            Some(job) => {
                return files::get(vault, job)?
                    .map(|job| json!({ "job": to_json(&job) }))
                    .ok_or_else(|| format!("no file job {job}"));
            }
            None => return files::list(vault).map(|jobs| json!({ "jobs": to_json(&jobs) })),
        },
    };
    let job = files::work(vault, &job.id, &volumes, Some(&jobs), now())?;
    Ok(files_done(&job))
}

/// `library.copies.trash`: a plan, a new job worked, or a job resumed.
fn copies<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    use helios_library::trash::{self, Outcome};
    let volumes = trash::volumes(vault)?;
    let id = if let Some(job) = params["job"].as_str() {
        // "Delete anyway": the files the copy quorum held back go too,
        // journaled as such.
        if params["anyway"].as_bool() == Some(true) {
            trash::delete_anyway(vault, job)?;
        }
        job.to_string()
    } else {
        let ids = named(vault, params, "images")?;
        if ids.is_empty() {
            return Err("`images` names no photo".into());
        }
        if params["plan"].as_bool() == Some(true) {
            let files = trash::plan(vault, &ids, &volumes, now())?;
            let job = trash::Job {
                id: String::new(),
                at: now(),
                by: origin.into(),
                images: ids.iter().map(ImageId::hex).collect(),
                files,
                done: false,
            };
            let refused: Vec<_> = job
                .files
                .iter()
                .filter(|f| f.outcome == Outcome::Refused)
                .collect();
            let asked: Vec<_> = job
                .files
                .iter()
                .filter(|f| f.outcome == Outcome::Asked)
                .collect();
            return Ok(json!({
                "images": ids.len(),
                "files": job.count(Outcome::Pending),
                "folders": job.folders(),
                "refused": to_json(&refused),
                "asked": to_json(&asked),
                "held_back": job.held_back().len(),
            }));
        }
        trash::start(vault, &ids, &volumes, origin, now())?.id
    };
    let jobs = helios_core::jobs::Jobs::new(Arc::clone(bus));
    let worked = trash::work(vault, &id, &*trash::bin(), Some(&jobs), now())?;
    let job = &worked.job;
    let of = |outcome: Outcome| {
        job.files
            .iter()
            .filter(|f| f.outcome == outcome)
            .collect::<Vec<_>>()
    };
    Ok(json!({
        "job": job.id,
        "trashed": job.count(Outcome::Trashed),
        "missing": job.count(Outcome::Missing),
        "refused": to_json(&of(Outcome::Refused)),
        "asked": to_json(&of(Outcome::Asked)),
        "held_back": job.held_back().len(),
        "anyway": job.files.iter().filter(|f| f.anyway && f.outcome == Outcome::Trashed).count(),
        "failed": to_json(&of(Outcome::Failed)),
        "removed": worked.changes.images.len(),
    }))
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("library values serialize")
}

/// The changes `library.albums.edit` makes.
const ALBUM_OPS: &[&str] = &[
    "create",
    "rename",
    "delete",
    "createSet",
    "move",
    "add",
    "remove",
    "createSmart",
    "rules",
    "quickToggle",
    "quickClear",
    "quickSave",
    "quickCreate",
    "quickRename",
    "quickDelete",
    "quickTarget",
    "quickAdd",
    "quickRemove",
];

/// Changes an album or the quick collection as `params` asks
/// (`library.albums.edit`). The answer: what changed (`changes`, for an
/// undo history), the album's name (the new one for a creation, the
/// name it had otherwise), how many photos the step put in or took out
/// (`count`) and, for `quickToggle`, whether it put them in (`added`).
fn edit_album<S: Store>(vault: &Vault<S>, params: &Value) -> Result<Value, String> {
    let id = text(params, "id");
    let name = text(params, "name");
    let set = params["set"].as_str();
    let rules = || helios_vault::rules::Rule::parse(&params["rules"]);
    let before = || -> String {
        vault
            .album(id)
            .ok()
            .flatten()
            .map(|a| a.name)
            .unwrap_or_default()
    };
    let photos = || params["images"].as_array().map_or(0, Vec::len);
    let mut added = true;
    let (name, count, changes) = match text(params, "op") {
        "create" => vault
            .create_album(Some(id), name, &named(vault, params, "images")?)
            .map(|(a, c)| (a.name, a.images.len(), c))?,
        "rename" => {
            let was = before();
            (was, 0, vault.rename_album(id, name)?)
        }
        "delete" => {
            let was = before();
            let members = params["members"].as_bool().unwrap_or(false);
            (was, 0, vault.delete_collection(id, members)?)
        }
        "createSet" => vault
            .create_set(Some(id), name, set)
            .map(|(a, c)| (a.name, 0, c))?,
        "move" => (before(), 0, vault.move_collection(id, set)?),
        "add" => (
            before(),
            photos(),
            vault.add_to_album(id, &named(vault, params, "images")?)?,
        ),
        "remove" => (
            before(),
            photos(),
            vault.remove_from_album(id, &named(vault, params, "images")?)?,
        ),
        "createSmart" => vault
            .create_smart_album(Some(id), name, rules()?)
            .map(|(a, c)| (a.name, 0, c))?,
        "rules" => (before(), 0, vault.set_album_rules(id, rules()?)?),
        "quickToggle" => {
            // The photos it moved: those already in are not counted.
            let quick = quick_id(params);
            let held = quick_len(vault, quick);
            let (put, changes) = vault.toggle_quick_in(quick, &named(vault, params, "images")?)?;
            added = put;
            let now = quick_len(vault, quick);
            (quick_name(vault, quick), now.abs_diff(held), changes)
        }
        "quickAdd" | "quickRemove" => {
            let quick = quick_id(params);
            let held = quick_len(vault, quick);
            let images = named(vault, params, "images")?;
            let changes = if text(params, "op") == "quickAdd" {
                vault.add_to_quick(quick, &images)?
            } else {
                added = false;
                vault.remove_from_quick(quick, &images)?
            };
            let now = quick_len(vault, quick);
            (quick_name(vault, quick), now.abs_diff(held), changes)
        }
        "quickClear" => {
            let quick = quick_id(params);
            let count = quick_len(vault, quick);
            (
                quick_name(vault, quick),
                count,
                vault.clear_quick_in(quick)?,
            )
        }
        "quickSave" => vault
            .save_quick_from(
                params["from"].as_str(),
                Some(id),
                name,
                params["clear"].as_bool().unwrap_or(false),
            )
            .map(|(a, c)| (a.name, a.images.len(), c))?,
        "quickCreate" => vault
            .create_quick(Some(id), name, &named(vault, params, "images")?)
            .map(|(q, c)| (q.name.unwrap_or_default(), q.images.len(), c))?,
        "quickRename" => {
            let was = quick_name(vault, Some(id));
            (was, 0, vault.rename_quick(id, name)?)
        }
        "quickDelete" => {
            let was = quick_name(vault, Some(id));
            (was, 0, vault.delete_quick(id)?)
        }
        "quickTarget" => (quick_name(vault, Some(id)), 0, vault.set_quick_target(id)?),
        other => return Err(format!("no album change `{other}`: one of {ALBUM_OPS:?}")),
    };
    Ok(json!({ "name": name, "count": count, "added": added, "changes": to_json(&changes) }))
}

/// The quick collection `library.albums.edit`'s quick ops name (`id`;
/// none: the target).
fn quick_id(params: &Value) -> Option<&str> {
    params["id"].as_str().filter(|i| !i.is_empty())
}

/// How many photos the quick collection `id` (none: the target) holds.
fn quick_len<S: Store>(vault: &Vault<S>, id: Option<&str>) -> usize {
    quick_of(vault, id).map_or(0, |q| q.images.len())
}

/// The name of the quick collection `id` (none: the target); empty for
/// the first one while it has none.
fn quick_name<S: Store>(vault: &Vault<S>, id: Option<&str>) -> String {
    quick_of(vault, id).and_then(|q| q.name).unwrap_or_default()
}

fn quick_of<S: Store>(
    vault: &Vault<S>,
    id: Option<&str>,
) -> Option<helios_vault::collections::QuickCollection> {
    let id = match id {
        Some(id) => id.to_string(),
        None => vault.quick_target().ok()?,
    };
    vault
        .quick_collections()
        .ok()?
        .into_iter()
        .find(|q| q.id == id)
}

/// An image named by its id, or by an absolute path the vault knows.
fn image<S: Store>(vault: &Vault<S>, text: &str) -> Result<ImageId, String> {
    if let Ok(id) = ImageId::from_hex(text) {
        return Ok(id);
    }
    vault
        .at_path(Path::new(text))?
        .map(|(id, _)| id)
        .ok_or_else(|| format!("`{text}` is neither an image id nor a file the vault knows"))
}

fn named<S: Store>(vault: &Vault<S>, params: &Value, field: &str) -> Result<Vec<ImageId>, String> {
    params[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|n| image(vault, n))
        .collect()
}

/// `library.aggregate`: the set (`query` or `images`), the measure, the
/// op and the grouping read from `params`.
fn aggregate<S: Store>(vault: &Vault<S>, params: &Value) -> Result<Value, String> {
    use helios_library::aggregate::{self as agg, GroupBy, Op, Set};
    let set = match (&params["query"], &params["images"]) {
        (Value::Null, Value::Null) => return Err("`query` or `images` is missing".into()),
        (Value::Null, _) => Set::Images(named(vault, params, "images")?),
        (Value::String(q), Value::Null) => Set::Query(q.clone()),
        _ => return Err("`query` and `images` both given: one only".into()),
    };
    let op = text(params, "op");
    let op = Op::parse(op).ok_or_else(|| format!("unknown op `{op}`"))?;
    let by = match params["by"].as_str() {
        None => GroupBy::All,
        Some(b) => GroupBy::parse(b).ok_or_else(|| format!("unknown grouping `{b}`"))?,
    };
    let knobs = agg::Knobs {
        percentile: params["p"].as_f64(),
        gap_minutes: params["gap_minutes"].as_f64(),
    };
    let answer = agg::aggregate_with(vault, &set, params["measure"].as_str(), op, by, knobs)?;
    Ok(to_json(&answer))
}

/// What one change of `library.fields.set` does: its `op` (`set` when
/// not given) with its `value`.
fn op_of(change: &Value) -> Result<helios_vault::fields::Op, String> {
    use helios_vault::fields::Op;
    let value = &change["value"];
    let name = || {
        value
            .as_str()
            .map(String::from)
            .ok_or_else(|| "`add` and `remove` take a name as `value`".to_string())
    };
    Ok(match change["op"].as_str().unwrap_or("set") {
        "set" => Op::Set(Some(value.clone()).filter(|v| !v.is_null())),
        "set_if_absent" => Op::SetIfAbsent(value.clone()),
        "add" => Op::Add(name()?),
        "remove" => Op::Remove(name()?),
        other => {
            return Err(format!(
                "`{other}` is not an op: set, set_if_absent, add or remove"
            ));
        }
    })
}

fn text<'a>(params: &'a Value, field: &str) -> &'a str {
    params[field].as_str().unwrap_or_default()
}

/// Runs command `id` (params already checked against its schema) on
/// `vault`, made by `origin`.
pub fn run<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    if id == COPIES_TRASH {
        return copies(vault, bus, params, origin);
    }
    if id == SIDECARS_WRITE {
        return sidecars(vault, bus, params, origin);
    }
    if matches!(
        id,
        FILES_RENAME | FILES_MOVE | FILES_UNDO | FILES_JOBS | FOLDER_RELINK
    ) {
        return files(vault, bus, id, params, origin);
    }
    if matches!(id, TRASH | RESTORE | TRASH_LIST | TRASH_EMPTY) {
        return photo_trash(vault, id, params, origin);
    }
    if crate::import_profiles::handles(id) {
        return crate::import_profiles::run(vault, bus, id, params);
    }
    let bus = Some(&**bus);
    match id {
        HISTORY_LIST => {
            let limit = params["limit"].as_u64().map(|n| n as usize);
            helios_library::import_history::list(vault, limit).map(|mut records| {
                // Each import's photos only when asked: a long history
                // of large imports is many ids.
                if params["images"] != true {
                    for r in &mut records {
                        r.images.clear();
                    }
                }
                json!({ "imports": to_json(&records) })
            })
        }
        AGAIN => Err(format!(
            "`{AGAIN}` runs as `{IMPORT}`, by the node's importer"
        )),
        "library.importDarktable" => {
            let paths: Vec<PathBuf> = params["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect();
            let (mut files, mut warnings) = (Vec::new(), Vec::new());
            let kept = helios_library::darktable::import(
                vault,
                &paths,
                now(),
                &mut |line| files.push(line.clone()),
                &mut |path, warning| {
                    warnings.push(json!({ "path": path, "warning": warning }));
                },
            )?;
            Ok(json!({ "kept": kept, "files": files, "warnings": warnings }))
        }
        "library.keepSidecar" => {
            let file = helios_xmp::files::SidecarFile {
                path: PathBuf::from(text(params, "sidecar")),
                version: params["version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0),
                exact: params["exact"].as_bool().unwrap_or(true),
            };
            let base = params["base"].as_bool().unwrap_or(false);
            // Its import's warning is in the answer (`warning`).
            Ok(helios_library::darktable::keep_file(
                vault,
                Path::new(text(params, "image")),
                &file,
                base,
                now(),
                &mut |_, _| {},
            ))
        }
        "library.edit.head" => {
            let id = image(vault, text(params, "image"))?;
            let head = match params["version"].as_str() {
                // A version named, as the versions strip renders each
                // head: one of this image's only.
                Some(version) => {
                    let version = helios_vault::VersionId::from_hex(version)
                        .map_err(|e| format!("`version`: {e}"))?;
                    let found = vault.version(&version)?.filter(|v| v.image == id);
                    Some(found.ok_or_else(|| {
                        format!("{} is not a version of image {}", version.hex(), id.hex())
                    })?)
                }
                None => helios_vault::EditSession::open(vault, id)?.1,
            };
            Ok(json!({
                "image": id.hex(),
                // The whole version, its id also as `version`.
                "head": head.map(|v| {
                    let mut row = to_json(&v);
                    row["version"] = json!(v.id.hex());
                    row
                }),
            }))
        }
        EDIT_HISTORY => {
            let id = image(vault, text(params, "image"))?;
            let (_, head) = helios_vault::EditSession::open(vault, id)?;
            let line = match &head {
                Some(head) => vault.history(&head.id)?,
                None => Vec::new(),
            };
            let mut answer = helios_vault::edit_steps::rebuild(&line).to_json();
            answer["image"] = json!(id.hex());
            Ok(answer)
        }
        "library.edit.save" => {
            let id = image(vault, text(params, "image"))?;
            let (mut session, _) = helios_vault::EditSession::open(vault, id)?;
            let saved = session.save(
                vault,
                params["edit"].clone(),
                text(params, "label"),
                origin,
                now(),
            )?;
            Ok(json!({ "image": id.hex(), "version": saved.map(|v| v.id.hex()) }))
        }
        "library.edit.add" => {
            let version: helios_vault::Version = serde_json::from_value(params["version"].clone())
                .map_err(|e| format!("a version: {e}"))?;
            let step = params["step"].as_u64().unwrap_or(1);
            let in_progress = params["inProgress"].as_bool().unwrap_or(false);
            helios_vault::edit::add_step(vault, &version, step, in_progress)?;
            if let Some(edited) = params["edited"].as_bool() {
                helios_vault::edit::set_edited(vault, &version.image, edited)?;
            }
            Ok(json!({ "image": version.image.hex(), "version": version.id.hex() }))
        }
        "library.snapshots.get" => {
            let id = image(vault, text(params, "image"))?;
            let mut out = Vec::new();
            for s in vault.snapshots(&id)? {
                let mut row = s.to_json();
                // Its version's edit, for the values it shows.
                if let Some(v) = &s.version {
                    match vault.version(v)? {
                        Some(found) => row["edit"] = found.edit,
                        None => row["error"] = json!(format!("no version {}", v.hex())),
                    }
                }
                out.push(row);
            }
            Ok(json!({ "image": id.hex(), "snapshots": out }))
        }
        "library.snapshots.set" => {
            let id = image(vault, text(params, "image"))?;
            let snapshots = params["snapshots"]
                .as_array()
                .into_iter()
                .flatten()
                .map(helios_vault::snapshots::Snapshot::from_json)
                .collect::<Result<Vec<_>, _>>()?;
            vault
                .set_snapshots(&id, &snapshots)
                .map(|()| json!({ "kept": snapshots.len() }))
        }
        "library.fields.set" => {
            let mut commands = Vec::new();
            for change in params["changes"].as_array().into_iter().flatten() {
                let id = image(vault, change["image"].as_str().unwrap_or_default())?;
                let field = change["field"]
                    .as_str()
                    .ok_or("a change names its `field`")?;
                commands.push(helios_vault::Command::with(id, field, op_of(change)?));
            }
            vault
                .apply(&commands, origin, None, now())
                .map(|report| json!({ "report": to_json(&report) }))
        }
        "library.fields.get" => {
            let ids = named(vault, params, "images")?;
            let names: Vec<&str> = params["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if params["locations"] == true {
                let rows = vault.library_rows(&ids, &names)?;
                return Ok(json!({
                    "rows": rows
                        .into_iter()
                        .map(|row| json!({ "id": row.id.hex(), "fields": row.fields,
                                           "locations": crate::cursor::locations_json(&row.locations) }))
                        .collect::<Vec<_>>(),
                }));
            }
            let rows = vault.fields_of(&ids, &names)?;
            Ok(json!({
                "rows": ids
                    .iter()
                    .zip(rows)
                    .map(|(id, fields)| json!({ "id": id.hex(), "fields": fields }))
                    .collect::<Vec<_>>(),
            }))
        }
        REMOVE => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            vault.set_in_library(&ids, false, origin, now()).map(
                |changes| json!({ "removed": changes.images.len(), "changes": to_json(&changes) }),
            )
        }
        ROTATE => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            let turn = helios_vault::rotation::Turn::parse(text(params, "turn"))?;
            vault.rotate(&ids, turn, origin, now()).map(
                |changes| json!({ "rotated": changes.images.len(), "changes": to_json(&changes) }),
            )
        }
        DUPLICATE => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            let from = helios_vault::versions::DuplicateFrom::parse(params["from"].as_str())?;
            let at = now();
            let mut versions = serde_json::Map::new();
            for id in &ids {
                if versions.contains_key(&id.hex()) {
                    continue;
                }
                let copy = vault.duplicate(id, from, origin, at)?;
                versions.insert(id.hex(), json!(copy.id.hex()));
            }
            let counts = vault.head_counts()?;
            let heads: serde_json::Map<String, Value> = ids
                .iter()
                .map(|id| (id.hex(), json!(counts.get(id).copied().unwrap_or(0))))
                .collect();
            Ok(json!({ "duplicated": versions.len(), "versions": versions, "heads": heads }))
        }
        HEADS => {
            let heads: serde_json::Map<String, Value> = vault
                .head_counts()?
                .into_iter()
                .filter(|(_, n)| *n > 1)
                .map(|(id, n)| (id.hex(), json!(n)))
                .collect();
            Ok(json!({ "heads": heads }))
        }
        VERSIONS_LIST => {
            let id = image(vault, text(params, "image"))?;
            let heads: Vec<Value> = vault
                .heads_of(&id)?
                .into_iter()
                .map(|h| {
                    json!({ "version": h.version.hex(), "number": h.number,
                            "label": h.label, "at": h.at, "current": h.current })
                })
                .collect();
            Ok(json!({ "image": id.hex(), "heads": heads }))
        }
        VERSIONS_SWITCH | VERSIONS_REMOVE => {
            let photo = image(vault, text(params, "image"))?;
            let version = helios_vault::VersionId::from_hex(text(params, "version"))
                .map_err(|e| format!("`version`: {e}"))?;
            if id == VERSIONS_SWITCH {
                let changes = vault.switch_version(&photo, &version, origin, now())?;
                Ok(
                    json!({ "image": photo.hex(), "current": version.hex(), "changes": to_json(&changes) }),
                )
            } else {
                let (changes, removed) = vault.remove_head(&photo, &version, origin, now())?;
                let heads = vault.heads_of(&photo)?.len();
                Ok(
                    json!({ "image": photo.hex(), "removed": removed, "heads": heads,
                           "changes": to_json(&changes) }),
                )
            }
        }
        SIDECARS_JOBS => match params["job"].as_str() {
            Some(job) => helios_library::sidecars::get(vault, job)?
                .map(|job| json!({ "job": to_json(&job) }))
                .ok_or_else(|| format!("no sidecar job {job}")),
            None => {
                helios_library::sidecars::list(vault).map(|jobs| json!({ "jobs": to_json(&jobs) }))
            }
        },
        TRASH_JOBS => match params["job"].as_str() {
            Some(job) => helios_library::trash::get(vault, job)?
                .map(|job| json!({ "job": to_json(&job) }))
                .ok_or_else(|| format!("no trash job {job}")),
            None => {
                helios_library::trash::list(vault).map(|jobs| json!({ "jobs": to_json(&jobs) }))
            }
        },
        "library.facets" => {
            let query = crate::cursor::query_of(&params["query"])?;
            let rule = match &params["rule"] {
                Value::Null => None,
                rule => Some(crate::cursor::backups_of(rule)?),
            };
            vault
                .facets(&query, rule.as_ref())
                .map(|facets| json!({ "facets": to_json(&facets) }))
        }
        helios_library::aggregate::COMMAND => aggregate(vault, params),
        "library.changed.list" => vault.changed_outside_images().map(|images| {
            json!({
                "images": images
                    .into_iter()
                    .map(|(id, at)| json!({ "image": id.hex(), "at": at }))
                    .collect::<Vec<_>>(),
            })
        }),
        "library.stacks.list" => vault.stacks().map(|s| json!({ "stacks": to_json(&s) })),
        "library.stacks.create" => {
            let members = named(vault, params, "images")?;
            let top = params["top"]
                .as_str()
                .map(|t| image(vault, t))
                .transpose()?;
            vault
                .create_stack(&members, top, origin, now())
                .map(|s| json!({ "stack": to_json(&s) }))
        }
        "library.stacks.dissolve" => vault
            .dissolve_stack(text(params, "stack"))
            .map(|s| json!({ "stack": to_json(&s) })),
        "library.stacks.expand" => vault
            .set_stack_expanded(
                text(params, "stack"),
                params["expanded"].as_bool().unwrap_or(true),
            )
            .map(|s| json!({ "stack": to_json(&s) })),
        "library.stacks.top" => {
            let top = image(vault, text(params, "image"))?;
            vault
                .set_stack_top_step(text(params, "stack"), &top)
                .map(|(s, changes)| json!({ "stack": to_json(&s), "changes": to_json(&changes) }))
        }
        STACKS_GROUP => {
            let members = named(vault, params, "images")?;
            let top = params["top"]
                .as_str()
                .map(|t| image(vault, t))
                .transpose()?;
            vault
                .group_stack(&members, top, origin, now())
                .map(|(s, changes, merged)| {
                    json!({ "stack": to_json(&s), "merged": merged.len(),
                            "changes": to_json(&changes) })
                })
        }
        KEYWORDS_RENAME | KEYWORDS_MERGE => {
            let from = text(params, "from");
            let moved = if id == KEYWORDS_RENAME {
                vault.rename_keyword(from, text(params, "to"), origin, now())
            } else {
                vault.merge_keyword(from, text(params, "into"), origin, now())
            };
            let mut m = moved?;
            // The saved import sources' keywords follow, in the same step
            // ([`crate::keyword_sources`]).
            let to = text(params, if id == KEYWORDS_RENAME { "to" } else { "into" });
            let (from, to) = (
                helios_vault::keywords::path(from)?,
                helios_vault::keywords::path(to)?,
            );
            let sources = match crate::keyword_sources::follow_move(vault, bus, &from, &to) {
                Ok(Some((change, n))) => {
                    m.changes.documents.push(change);
                    n
                }
                Ok(None) => 0,
                Err(e) => {
                    log::warn!("{}: not rewritten: {e}", crate::keyword_sources::DOCUMENT);
                    0
                }
            };
            Ok(json!({ "photos": m.photos, "sources": sources, "changes": to_json(&m.changes) }))
        }
        KEYWORDS_SYNONYMS_GET => vault
            .keyword_synonyms()
            .map(|all| json!({ "synonyms": all })),
        KEYWORDS_SYNONYMS_SET => {
            let list: Vec<String> = params["synonyms"]
                .as_array()
                .ok_or("`synonyms`: a list of texts")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(String::from)
                        .ok_or("`synonyms`: a list of texts")
                })
                .collect::<Result<_, _>>()?;
            vault
                .set_keyword_synonyms(text(params, "keyword"), &list)
                .map(|(kept, changes)| json!({ "synonyms": kept, "changes": to_json(&changes) }))
        }
        META_SET => {
            let ids = named(vault, params, "images")?;
            if ids.is_empty() {
                return Err("`images` names no photo".into());
            }
            let list = |key: &str| -> Vec<String> {
                params["keywords"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            };
            let (add, remove) = (list("add"), list("remove"));
            let fields = match &params["fields"] {
                Value::Object(map) => map.clone(),
                Value::Null => serde_json::Map::new(),
                other => return Err(format!("`fields`: {other} is not an object")),
            };
            let tags = if remove.is_empty() {
                Vec::new()
            } else {
                vault.fields_of(&ids, &[helios_vault::fields::TAGS])?
            };
            let tags_of = |id: &ImageId| -> Vec<String> {
                ids.iter()
                    .position(|i| i == id)
                    .and_then(|at| tags.get(at))
                    .and_then(|row| row.get(helios_vault::fields::TAGS))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            };
            let labels = |key: &str| -> Vec<String> {
                params["labels"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            };
            let labels = helios_vault::meta::Labels {
                add: labels("add"),
                remove: labels("remove"),
            };
            let commands =
                helios_vault::meta::commands(&ids, &fields, &add, &remove, &labels, &tags_of)?;
            vault.set_meta(&commands, origin, now()).map(
                |changes| json!({ "changed": changes.images.len(), "changes": to_json(&changes) }),
            )
        }
        STACKS_UNGROUP => {
            let members = named(vault, params, "images")?;
            vault.ungroup_stacks(&members).map(|(gone, changes)| {
                json!({ "ungrouped": gone.len(),
                        "stacks": gone.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
                        "changes": to_json(&changes) })
            })
        }
        PAIRS_PAIR => {
            let images = match params["images"] {
                Value::Array(_) => Some(named(vault, params, "images")?),
                _ => None,
            };
            let exact = params["exact"].as_bool().unwrap_or(false);
            helios_library::pairs::pair(vault, images.as_deref(), exact, origin, now()).map(
                |(made, changes)| {
                    json!({ "paired": made.len(), "pairs": to_json(&made),
                            "conflicts": made.iter().map(|p| p.conflicts.len()).sum::<usize>(),
                            "changes": to_json(&changes) })
                },
            )
        }
        PAIRS_UNPAIR => {
            let images = named(vault, params, "images")?;
            vault
                .unpair(&images, origin, now())
                .map(|(files, changes)| {
                    json!({ "unpaired": files.len(), "files": to_json(&files),
                        "changes": to_json(&changes) })
                })
        }
        "library.stacks.suggest" => {
            let selection = named(vault, params, "images")?;
            let window = params["window"].as_f64();
            let distance = params["distance"].as_u64();
            let resolvers = if window.is_some() || distance.is_some() {
                let mut rules = suggest::Rules::default();
                if let Some(window) = window {
                    rules.window = window;
                }
                if let Some(distance) = distance {
                    rules.distance = u32::try_from(distance).unwrap_or(u32::MAX);
                }
                Resolvers::new().with(suggest::RULES, Arc::new(RuleResolver { rules }))
            } else {
                Resolvers::default()
            };
            let resolver = params["resolver"].as_str().unwrap_or(suggest::RULES);
            suggest::suggest(vault, bus, &resolvers, resolver, &selection, now())
                .map(|d| json!({ "decision": suggest::to_json(&d) }))
        }
        "library.stacks.accept" => {
            let groups: Option<Vec<usize>> = params["groups"].as_array().map(|g| {
                g.iter()
                    .filter_map(Value::as_u64)
                    .filter_map(|n| usize::try_from(n).ok())
                    .collect()
            });
            suggest::accept(
                vault,
                bus,
                text(params, "decision"),
                groups.as_deref(),
                origin,
                now(),
            )
            .map(|d| json!({ "decision": suggest::to_json(&d) }))
        }
        "library.stacks.decline" => {
            suggest::decline(vault, bus, text(params, "decision"), origin, now())
                .map(|d| json!({ "decision": suggest::to_json(&d) }))
        }
        "library.stacks.decisions" => {
            suggest::decisions(vault).map(|d| json!({ "decisions": to_json(&d) }))
        }
        "library.documents.get" => vault
            .library_document(text(params, "ns"), text(params, "key"))
            .map(|document| json!({ "document": document })),
        "library.documents.set" => {
            let document = Some(&params["document"]).filter(|d| !d.is_null());
            vault
                .set_library_document(text(params, "ns"), text(params, "key"), document)
                .map(|()| json!({ "kept": document.is_some() }))
        }
        "library.folders" => {
            let query = crate::cursor::query_of(&params["query"])?;
            vault.folders(&query).map(|folders| {
                json!({
                    "folders": folders
                        .into_iter()
                        .map(|(volume, folders)| json!({ "volume": volume.map(|v| v.0), "folders": folders }))
                        .collect::<Vec<_>>(),
                })
            })
        }
        crate::folder_anomalies::ANOMALIES => {
            use crate::folder_anomalies::{LIMIT, anomalies, probe};
            let locations = vault.all_locations()?;
            let disk = params["disk"].as_bool().unwrap_or(true);
            let limit = params["limit"]
                .as_u64()
                .map_or(LIMIT, |n| usize::try_from(n).unwrap_or(LIMIT));
            let probe: &dyn Fn(&Path) -> crate::folder_anomalies::Disk = &probe;
            Ok(anomalies(&locations, disk.then_some(probe), limit))
        }
        crate::library_copies::DUPLICATES => {
            use crate::library_copies::{LIMIT, Scope, duplicates};
            let scope = Scope::parse(params["scope"].as_str())?;
            let limit = params["limit"]
                .as_u64()
                .map_or(LIMIT, |n| usize::try_from(n).unwrap_or(LIMIT));
            Ok(duplicates(
                &vault.all_locations()?,
                &vault.read_order()?,
                scope,
                limit,
            ))
        }
        crate::library_copies::OFFLINE => {
            use crate::library_copies::{LIMIT, offline};
            let disk = params["disk"].as_bool().unwrap_or(true);
            let limit = params["limit"]
                .as_u64()
                .map_or(LIMIT, |n| usize::try_from(n).unwrap_or(LIMIT));
            let exists: &dyn Fn(&Path) -> bool = &|p: &Path| p.exists();
            Ok(offline(
                &vault.all_locations()?,
                disk.then_some(exists),
                limit,
            ))
        }
        crate::backup_coverage::COVERAGE => {
            use crate::backup_coverage::{LIMIT, coverage};
            let limit = params["limit"]
                .as_u64()
                .map_or(LIMIT, |n| usize::try_from(n).unwrap_or(LIMIT));
            let strategy =
                helios_storage::strategy::load(vault, &helios_storage::strategy::Scope::Library)?;
            let volumes = helios_storage::registry::known(vault)?;
            coverage(vault, &volumes, strategy.as_ref(), limit)
        }
        "library.workshop.sessions.list" => vault.workshop_sessions().map(|sessions| {
            json!({
                "sessions": sessions
                    .into_iter()
                    .map(|(id, record)| json!({ "id": id, "record": record }))
                    .collect::<Vec<_>>(),
            })
        }),
        "library.workshop.sessions.set" => {
            let record = Some(&params["record"]).filter(|r| !r.is_null());
            vault
                .set_workshop_session(text(params, "id"), record)
                .map(|()| json!({ "kept": record.is_some() }))
        }
        "library.albums.list" => vault.albums().and_then(|albums| {
            Ok(json!({
                "albums": to_json(&albums),
                "quick": vault.quick_collection()?,
                "quicks": to_json(&vault.quick_collections()?),
                "target": vault.quick_target()?,
            }))
        }),
        "library.albums.edit" => edit_album(vault, params),
        "library.changes.apply" => {
            let changes: helios_vault::Changes = serde_json::from_value(params["changes"].clone())
                .map_err(|e| format!("the changes: {e}"))?;
            let walked = if params["forward"].as_bool().unwrap_or(false) {
                vault.replay(&changes)
            } else {
                vault.revert(&changes)
            };
            // The saved import sources set back or moved again are read
            // again by the import window.
            if walked.is_ok() && crate::keyword_sources::touches(&changes) {
                crate::keyword_sources::announce(bus);
            }
            walked.map(|done| to_json(&done))
        }
        STORAGE_GET => {
            use helios_storage::strategy::{self, Scope};
            let strategy = strategy::load(vault, &Scope::Library)?;
            let volumes = helios_storage::registry::known(vault)?;
            Ok(json!({ "strategy": strategy, "volumes": volumes }))
        }
        STORAGE_VOLUMES | STORAGE_STATUSES | STORAGE_LEVELS | STORAGE_SAVE | STORAGE_MARK
        | STORAGE_STRATEGY_SET | STORAGE_CARD => storage(vault, id, params),
        id if vfolders::COMMANDS.contains(&id) => {
            // The changes ride in the answer: the window's history takes
            // them as one step.
            vfolders::run(vault, id, params).map(|(mut answer, changes)| {
                if !changes.is_empty() {
                    answer["changes"] = to_json(&changes);
                }
                answer
            })
        }
        other => Err(format!("no library command `{other}`")),
    }
}

/// The `storage.*` commands: the Storage page's reads and writes.
fn storage<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    use helios_storage::strategy::{self, Scope, Strategy};
    use helios_storage::{Volume, registry};
    let volume = |key: &str| -> Result<Volume, String> {
        serde_json::from_value(params[key].clone()).map_err(|e| format!("`{key}`: {e}"))
    };
    match id {
        STORAGE_VOLUMES => {
            let volumes = registry::known(vault)?;
            let mut photos = std::collections::BTreeMap::<String, usize>::new();
            for (_, location) in vault.all_locations()? {
                if let Some(v) = location.volume {
                    *photos.entry(v.as_str().to_string()).or_default() += 1;
                }
            }
            Ok(json!({ "volumes": volumes, "photos": photos }))
        }
        STORAGE_STATUSES => {
            let s = strategy::load(vault, &Scope::Library)?;
            let volumes = registry::known(vault)?;
            let statuses: serde_json::Map<String, Value> =
                strategy::statuses(vault, &volumes, s.as_ref())?
                    .into_iter()
                    .map(|(id, (status, _))| (id.hex(), json!(status)))
                    .collect();
            Ok(json!({ "statuses": statuses }))
        }
        STORAGE_LEVELS => {
            let Some(s) = strategy::load(vault, &Scope::Library)? else {
                return Ok(json!({ "rules": [], "counts": [] }));
            };
            let volumes = registry::known(vault)?;
            let photos = strategy::photo_levels(vault, &volumes, &s)?;
            Ok(json!({ "rules": s.rules(), "counts": strategy::rule_counts(&s, &photos) }))
        }
        STORAGE_SAVE => Ok(json!(registry::save(vault, &volume("volume")?)?)),
        STORAGE_MARK => {
            let mut v = volume("volume")?;
            v.mount = Some(params["mount"].as_str().ok_or("`mount` is missing")?.into());
            let library = params["library"].as_str().ok_or("`library` is missing")?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            Ok(json!(registry::mark(vault, &v, library, now)?))
        }
        STORAGE_STRATEGY_SET => {
            let s: Option<Strategy> = serde_json::from_value(params["strategy"].clone())
                .map_err(|e| format!("`strategy`: {e}"))?;
            strategy::save(vault, &Scope::Library, s.as_ref())?;
            Ok(json!({ "set": s.is_some() }))
        }
        STORAGE_CARD => {
            let path = |key: &str| -> Result<PathBuf, String> {
                params[key]
                    .as_str()
                    .map(PathBuf::from)
                    .ok_or_else(|| format!("`{key}` is missing"))
            };
            let files = params["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| {
                    let file = PathBuf::from(f.get(0)?.as_str()?);
                    let id = f
                        .get(1)
                        .and_then(Value::as_str)
                        .and_then(|h| ImageId::from_hex(h).ok());
                    Some((file, id))
                })
                .collect();
            let card = helios_library::import::card_safety(
                vault,
                &path("root")?,
                &path("path")?,
                params["label"].as_str().ok_or("`label` is missing")?,
                files,
            )?;
            Ok(json!(card))
        }
        other => Err(format!("no storage command `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use crate::commands::validate;

    use super::*;

    #[test]
    fn every_command_is_declared_once_with_a_schema_its_example_fits() {
        let ids: Vec<String> = specs().iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, IDS);
        let examples = [
            json!({ "paths": ["/photos"] }),
            json!({ "image": "/p/a.raf", "sidecar": "/p/a.raf.xmp", "version": 0, "base": true }),
            json!({ "image": "0a" }),
            json!({ "image": "0a" }),
            json!({ "image": "0a", "edit": {}, "label": "macro.make" }),
            json!({ "version": { "id": "0a" }, "step": 1, "inProgress": false }),
            json!({ "image": "0a" }),
            json!({ "image": "0a", "snapshots": [{ "id": 1, "name": "A", "version": null }] }),
            json!({ "changes": [{ "image": "0a", "field": "rating", "value": 3 }] }),
            json!({ "images": ["0a"] }),
            json!({ "images": ["0a"], "turn": "right" }),
            json!({ "images": ["0a"], "from": "original" }),
            json!({}),
            json!({ "image": "0a" }),
            json!({ "image": "0a", "version": "0b" }),
            json!({ "image": "0a", "version": "0b" }),
            json!({ "images": ["0a"], "plan": true }),
            json!({ "images": ["0a"] }),
            json!({}),
            json!({}),
            json!({ "images": ["0a"], "plan": true }),
            json!({ "job": "trash-1700000000-1" }),
            json!({ "images": ["0a"] }),
            json!({ "job": "sidecars-1700000000-1" }),
            json!({ "images": ["0a"], "pattern": "{date}-{seq}", "preview": true }),
            json!({ "images": ["0a"], "folder": "/p/out" }),
            json!({ "job": "files-1700000000-1" }),
            json!({ "job": "files-1700000000-1", "resume": true }),
            json!({ "from": "/p/old", "to": "/p/new" }),
            json!({ "images": ["/p/a.raf", "0a"], "fields": ["rating", "label"] }),
            json!({ "query": {} }),
            json!({ "query": "rating:>=3", "measure": "focus", "op": "max", "by": "stack" }),
            json!({}),
            json!({}),
            json!({ "images": ["/p/a.raf", "0a"], "top": null }),
            json!({ "stack": "s" }),
            json!({ "stack": "s", "expanded": false }),
            json!({ "stack": "s", "image": "/p/a.raf" }),
            json!({ "images": ["/p/a.raf", "0a"], "top": "0a" }),
            json!({ "images": ["0a"] }),
            json!({ "from": "Animals", "to": "Fauna" }),
            json!({ "from": "Animals|Dog", "into": "Pets|Dog" }),
            json!({}),
            json!({ "keyword": "Animals|Dog", "synonyms": ["hound"] }),
            json!({ "images": ["0a", "0b"], "fields": { "creator": "Ann", "rating": 4, "flag": "pick" },
                    "keywords": { "add": ["Trips|2026"], "remove": ["Animals"] },
                    "labels": { "add": ["red"] } }),
            json!({ "images": ["/p/a.cr3", "/p/a.jpg"], "exact": true }),
            json!({ "images": ["/p/a.cr3"] }),
            json!({ "images": [], "resolver": null, "window": 3.0, "distance": 8 }),
            json!({ "decision": "d", "groups": [0, 2] }),
            json!({ "decision": "d" }),
            json!({}),
            json!({ "ns": "filters", "key": "history" }),
            json!({ "ns": "filters", "key": "history", "document": { "pinned": [] } }),
            json!({ "query": {} }),
            json!({ "disk": false, "limit": 50 }),
            json!({ "scope": "local", "limit": 50 }),
            json!({ "disk": false, "limit": 50 }),
            json!({ "limit": 50 }),
            json!({}),
            json!({ "id": "w1", "record": null }),
            json!({}),
            json!({ "op": "quickToggle", "images": [] }),
            json!({ "changes": { "images": [], "documents": [] }, "forward": false }),
            json!({}),
            json!({ "limit": 10, "images": true }),
            json!({ "id": "1700000000000-42-0" }),
            json!({}),
            json!({}),
            json!({}),
            json!({ "volume": { "id": "uuid:a", "name": "Backup" } }),
            json!({ "volume": { "id": "label:B" }, "mount": "/media/b", "library": "/photos" }),
            json!({ "strategy": null }),
            json!({ "root": "/photos", "path": "/media/card", "label": "EOS_DIGITAL",
                    "files": [["/media/card/DCIM/a.cr3", null]] }),
            json!({}),
            json!({ "id": "everyday" }),
            json!({ "profile": { "id": "", "name": "Monthly",
                                 "choices": { "copy_folders": true, "layout": "month" } } }),
            json!({ "id": "monthly" }),
            json!({ "parent": "Japan", "all": true }),
            json!({ "parent": 0, "name": "Japan" }),
            json!({ "folder": 1, "name": "Nippon" }),
            json!({ "folder": "Japan/2019", "into": 0 }),
            json!({ "folder": 2, "photos": "unlink" }),
            json!({ "folder": 1, "images": ["0a"] }),
            json!({ "folder": 1, "images": ["0a"] }),
            json!({ "folder": 1, "recursive": false, "offset": 0, "limit": 50 }),
        ];
        assert_eq!(examples.len(), IDS.len(), "one example per command");
        for (spec, example) in specs().iter().zip(examples) {
            validate(&spec.params, &example).unwrap_or_else(|e| panic!("{}: {e}", spec.id));
        }
    }

    #[test]
    fn documents_folders_and_workshop_sessions_are_kept_and_read() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user").unwrap();
        let key = json!({ "ns": "filters", "key": "history" });
        assert_eq!(
            call("library.documents.get", key.clone()),
            json!({ "document": null })
        );
        let doc = json!({ "pinned": ["rating >= 3"] });
        let mut set = key.clone();
        set["document"] = doc.clone();
        assert_eq!(call("library.documents.set", set), json!({ "kept": true }));
        assert_eq!(
            call("library.documents.get", key.clone()),
            json!({ "document": doc })
        );
        let mut removed = key.clone();
        removed["document"] = Value::Null;
        call("library.documents.set", removed);
        assert_eq!(
            call("library.documents.get", key),
            json!({ "document": null })
        );

        assert_eq!(call("library.folders", json!({})), json!({ "folders": [] }));

        let record = json!({ "kept": true, "steps": [] });
        call(
            "library.workshop.sessions.set",
            json!({ "id": "w1", "record": record }),
        );
        call(
            "library.workshop.sessions.set",
            json!({ "id": "w2", "record": { "kept": false } }),
        );
        call(
            "library.workshop.sessions.set",
            json!({ "id": "w2", "record": null }),
        );
        assert_eq!(
            call("library.workshop.sessions.list", json!({})),
            json!({ "sessions": [{ "id": "w1", "record": record }] })
        );
    }

    #[test]
    fn an_edit_session_steps_through_the_node_and_its_snapshots_are_kept() {
        use helios_vault::{EditSession, Version};
        let bus = Arc::new(Bus::new());
        let vault = Vault::new(helios_vault::MemoryStore::default()).with_bus(bus.clone());
        let dir = std::env::temp_dir().join(format!("helios-edit-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.raw");
        std::fs::write(&path, b"an edited photo").unwrap();
        let image = vault.import_file(&path, 1).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let heard = bus.subscribe();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user").unwrap();
        let hex = image.hex();
        assert_eq!(
            call("library.edit.head", json!({ "image": hex }))["head"],
            Value::Null
        );
        // The desktop's session steps on its side, the node writes them.
        let mut session = EditSession::resume(image, None);
        let first = session
            .step(json!({ "modules": [] }), "exposure", "user", 1)
            .unwrap();
        let second = session
            .step_in_progress(json!({ "modules": [1] }), "drag", "user", 2)
            .unwrap();
        for (version, step, in_progress) in [(&first, 1, false), (&second, 2, true)] {
            let written = call(
                "library.edit.add",
                json!({ "version": to_json(version), "step": step, "inProgress": in_progress }),
            );
            assert_eq!(written["version"], version.id.hex());
        }
        let saved: Vec<_> = heard
            .try_iter()
            .filter(|e| e.kind == "helios.edit.saved")
            .collect();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1].payload["in_progress"], true);
        assert_eq!(saved[1].payload["label"], "drag (in progress)");
        let head = call("library.edit.head", json!({ "image": hex }))["head"].clone();
        assert_eq!(head["version"], second.id.hex());
        let read: Version = serde_json::from_value(head).unwrap();
        assert_eq!(read, second);
        // One of its versions by id, as the versions strip renders it.
        let named = call(
            "library.edit.head",
            json!({ "image": hex, "version": first.id.hex() }),
        )["head"]
            .clone();
        assert_eq!(named["version"], first.id.hex());
        let unknown = run(
            &vault,
            &bus,
            "library.edit.head",
            &json!({ "image": hex, "version": "00".repeat(32) }),
            "user",
        );
        assert!(unknown.is_err(), "not a version of the image: {unknown:?}");
        // A step whose parent is not written is refused.
        let mut stray = EditSession::resume(image, Some(&second));
        stray
            .step(json!({ "modules": [2] }), "a", "user", 3)
            .unwrap();
        let orphan = stray
            .step(json!({ "modules": [3] }), "b", "user", 4)
            .unwrap();
        let refused = run(
            &vault,
            &bus,
            "library.edit.add",
            &json!({ "version": to_json(&orphan), "step": 2 }),
            "user",
        );
        assert!(refused.is_err());

        let snapshots = json!([
            { "id": 1, "name": "Before", "origin": "user", "at": 5, "version": null },
            { "id": 2, "name": "After", "origin": "user", "at": 6, "version": first.id.hex() },
        ]);
        assert_eq!(
            call(
                "library.snapshots.set",
                json!({ "image": hex, "snapshots": snapshots })
            )["kept"],
            2
        );
        let got = call("library.snapshots.get", json!({ "image": hex }))["snapshots"].clone();
        assert_eq!(got[0]["edit"], Value::Null);
        assert_eq!(got[1]["name"], "After");
        assert_eq!(got[1]["edit"], first.edit);
        call(
            "library.snapshots.set",
            json!({ "image": hex, "snapshots": [] }),
        );
        assert_eq!(
            call("library.snapshots.get", json!({ "image": hex }))["snapshots"],
            json!([])
        );
    }

    #[test]
    fn quick_collections_are_made_targeted_and_listed() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user").unwrap();
        let made = call(
            "library.albums.edit",
            json!({ "op": "quickCreate", "id": "picks", "name": "Picks", "images": [] }),
        );
        assert_eq!(made["name"], "Picks");
        call(
            "library.albums.edit",
            json!({ "op": "quickTarget", "id": "picks" }),
        );
        let listed = call("library.albums.list", json!({}));
        assert_eq!(listed["target"], "picks");
        let ids: Vec<&str> = listed["quicks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["quick", "picks"]);
        assert!(listed["quicks"][0].get("name").is_none(), "{listed}");
        let renamed = call(
            "library.albums.edit",
            json!({ "op": "quickRename", "id": "quick", "name": "First" }),
        );
        assert_eq!(renamed["name"], "", "the first had no name");
        let gone = call(
            "library.albums.edit",
            json!({ "op": "quickDelete", "id": "picks" }),
        );
        assert_eq!(gone["name"], "Picks");
        assert_eq!(call("library.albums.list", json!({}))["target"], "quick");
        assert!(
            run(
                &vault,
                &bus,
                "library.albums.edit",
                &json!({ "op": "quickDelete", "id": "quick" }),
                "user"
            )
            .is_err()
        );
    }

    #[test]
    fn albums_are_changed_and_listed_and_their_changes_read_back() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user").unwrap();
        let made = call(
            "library.albums.edit",
            json!({ "op": "create", "id": "trip", "name": "Trip", "images": [] }),
        );
        assert_eq!(made["name"], "Trip");
        let changes: helios_vault::Changes =
            serde_json::from_value(made["changes"].clone()).unwrap();
        assert!(!changes.is_empty(), "{made}");
        // Read back as it was: an undo walks these.
        assert_eq!(to_json(&changes), made["changes"]);
        let renamed = call(
            "library.albums.edit",
            json!({ "op": "rename", "id": "trip", "name": "Journey" }),
        );
        assert_eq!(renamed["name"], "Trip", "the name it had");
        // Undone and done again through the node, as the desktop's
        // history walks it.
        for forward in [false, true] {
            let walked = call(
                "library.changes.apply",
                json!({ "changes": renamed["changes"], "forward": forward }),
            );
            let _: helios_vault::Replayed = serde_json::from_value(walked).unwrap();
            let name = vault.albums().unwrap()[0].name.clone();
            assert_eq!(name, if forward { "Journey" } else { "Trip" });
        }
        let listed = call("library.albums.list", json!({}));
        assert_eq!(listed["quick"], json!([]));
        let albums: Vec<_> = listed["albums"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| helios_vault::collections::Album::from_json(a).unwrap())
            .collect();
        assert_eq!(albums.len(), 1);
        assert_eq!(
            (albums[0].id.as_str(), albums[0].name.as_str()),
            ("trip", "Journey")
        );
        let wrong = run(
            &vault,
            &bus,
            "library.albums.edit",
            &json!({ "op": "nope" }),
            "user",
        );
        assert!(wrong.is_err());
    }

    #[test]
    fn duplicates_are_new_heads_the_counts_follow() {
        let bus = Arc::new(Bus::new());
        let vault = Vault::new(helios_vault::MemoryStore::default()).with_bus(bus.clone());
        let dir = std::env::temp_dir().join(format!("helios-duplicate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.raw");
        std::fs::write(&path, b"a photo copied").unwrap();
        let image = vault.import_file(&path, 1).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let hex = image.hex();
        assert_eq!(call(HEADS, json!({})).unwrap(), json!({ "heads": {} }));
        let once = call(DUPLICATE, json!({ "images": [hex, hex] })).unwrap();
        assert_eq!(once["duplicated"], 1, "named twice, copied once: {once}");
        assert_eq!(
            once["heads"][&hex], 1,
            "a first copy of a photo never edited"
        );
        let twice = call(DUPLICATE, json!({ "images": [hex], "from": "original" })).unwrap();
        assert_eq!(twice["heads"][&hex], 2);
        assert_ne!(twice["versions"][&hex], once["versions"][&hex]);
        assert_eq!(
            call(HEADS, json!({})).unwrap(),
            json!({ "heads": { hex.clone(): 2 } })
        );
        assert!(call(DUPLICATE, json!({ "images": [hex], "from": "nope" })).is_err());
        assert!(call(DUPLICATE, json!({ "images": [] })).is_err());
    }

    #[test]
    fn a_copy_is_listed_switched_removed_and_undone_through_the_node() {
        let bus = Arc::new(Bus::new());
        let vault = Vault::new(helios_vault::MemoryStore::default()).with_bus(bus.clone());
        let dir = std::env::temp_dir().join(format!("helios-copies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.raw");
        std::fs::write(&path, b"a photo with copies").unwrap();
        let image = vault.import_file(&path, 1).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let hex = image.hex();
        call(DUPLICATE, json!({ "images": [hex] })).unwrap();
        let copy = call(DUPLICATE, json!({ "images": [hex], "from": "original" })).unwrap();
        let copy = copy["versions"][&hex].as_str().unwrap().to_string();
        let list = call(VERSIONS_LIST, json!({ "image": hex })).unwrap();
        let heads = list["heads"].as_array().unwrap();
        assert_eq!(heads.len(), 2, "{list}");
        assert_eq!(heads[0]["number"], 1);
        assert_eq!(heads[1]["current"], true, "the newest is current: {list}");
        let first = heads[0]["version"].as_str().unwrap().to_string();
        // Switched: the first is current, and the step undoes.
        let switched = call(VERSIONS_SWITCH, json!({ "image": hex, "version": first })).unwrap();
        let list = call(VERSIONS_LIST, json!({ "image": hex })).unwrap();
        assert_eq!(list["heads"][0]["current"], true, "{list}");
        let head = call("library.edit.head", json!({ "image": hex })).unwrap();
        assert_eq!(head["head"]["version"], json!(first), "an edit opens it");
        let undo: helios_vault::Changes =
            serde_json::from_value(switched["changes"].clone()).unwrap();
        vault.revert(&undo).unwrap();
        let list = call(VERSIONS_LIST, json!({ "image": hex })).unwrap();
        assert_eq!(list["heads"][1]["current"], true, "undone: {list}");
        // Removed: one head left, and undo brings the copy back.
        let removed = call(VERSIONS_REMOVE, json!({ "image": hex, "version": copy })).unwrap();
        assert_eq!(removed["removed"], 1, "{removed}");
        assert_eq!(removed["heads"], 1);
        assert!(
            call(VERSIONS_REMOVE, json!({ "image": hex, "version": first })).is_err(),
            "a photo keeps one version"
        );
        let undo: helios_vault::Changes =
            serde_json::from_value(removed["changes"].clone()).unwrap();
        vault.revert(&undo).unwrap();
        assert_eq!(call(HEADS, json!({})).unwrap()["heads"][&hex], 2);
        assert!(call(VERSIONS_SWITCH, json!({ "image": hex, "version": "zz" })).is_err());
    }

    /// A rename moves the branch in the saved import sources' keywords in
    /// the same step, said and announced; its undo sets them back.
    #[test]
    fn a_keyword_rename_rewrites_the_saved_sources_and_its_undo_restores_them() {
        use crate::keyword_sources::DOCUMENT;
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let dir = std::env::temp_dir().join(format!("helios-kw-sources-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.raw");
        std::fs::write(&path, "photo").unwrap();
        let id = vault.import_file(&path, 1).unwrap().hex();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        call(
            "library.fields.set",
            json!({ "changes": [{ "image": id, "field": "tags", "value": ["Animals|Dog"] }] }),
        )
        .unwrap();
        let saved = "[[source]]\nconnector = \"local\"\npath = \"/cards\"\n\n\
                     [source.choices.apply]\nkeywords = [\"Animals|Dog\", \"Trips\"]\n";
        vault.set_config_layer(DOCUMENT, Some(saved)).unwrap();
        let heard = bus.subscribe();
        let renamed = call(KEYWORDS_RENAME, json!({ "from": "Animals", "to": "Fauna" })).unwrap();
        assert_eq!(renamed["sources"], 1, "{renamed}");
        let now = vault.config_layer(DOCUMENT).unwrap().unwrap();
        assert!(now.contains("\"Fauna|Dog\""), "{now}");
        assert!(!now.contains("Animals"), "{now}");
        let said = |heard: &std::sync::mpsc::Receiver<helios_core::Envelope>| {
            heard.try_iter().any(|e| {
                e.kind == <crate::settings::LayerChanged as helios_core::Event>::KIND
                    && e.payload["layer"] == DOCUMENT
            })
        };
        assert!(said(&heard), "the import window is told");
        call(
            "library.changes.apply",
            json!({ "changes": renamed["changes"], "forward": false }),
        )
        .unwrap();
        assert_eq!(
            vault.config_layer(DOCUMENT).unwrap().as_deref(),
            Some(saved)
        );
        assert!(said(&heard), "and told of the undo");
        call(
            "library.changes.apply",
            json!({ "changes": renamed["changes"], "forward": true }),
        )
        .unwrap();
        assert_eq!(vault.config_layer(DOCUMENT).unwrap(), Some(now), "redone");
    }

    #[test]
    fn a_keyword_branch_is_renamed_and_merged_each_step_undone() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let dir = std::env::temp_dir().join(format!("helios-keywords-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ids: Vec<String> = (0..2)
            .map(|i| {
                let path = dir.join(format!("shot{i}.raw"));
                std::fs::write(&path, format!("photo {i}")).unwrap();
                vault.import_file(&path, 1).unwrap().hex()
            })
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let tags = |i: usize| {
            let got = call(
                "library.fields.get",
                json!({ "images": [ids[i]], "fields": ["tags"] }),
            )
            .unwrap();
            got["rows"][0]["fields"]["tags"].clone()
        };
        call(
            "library.fields.set",
            json!({ "changes": [
                { "image": ids[0], "field": "tags", "value": ["Animals|Dog"] },
                { "image": ids[1], "field": "tags", "value": ["Pets|Dog", "Animals"] },
            ] }),
        )
        .unwrap();
        let undo = |answer: &Value| {
            let changes: helios_vault::Changes =
                serde_json::from_value(answer["changes"].clone()).unwrap();
            vault.revert(&changes).unwrap();
        };
        assert!(
            call(
                KEYWORDS_RENAME,
                json!({ "from": "Animals|Dog", "to": "Pets|Dog" })
            )
            .is_err(),
            "a keyword already: a merge"
        );
        let renamed = call(KEYWORDS_RENAME, json!({ "from": "Animals", "to": "Fauna" })).unwrap();
        assert_eq!(renamed["photos"], 2, "{renamed}");
        assert_eq!(tags(0), json!(["Fauna|Dog"]));
        let merged = call(
            KEYWORDS_MERGE,
            json!({ "from": "Fauna|Dog", "into": "Pets|Dog" }),
        )
        .unwrap();
        assert_eq!(merged["photos"], 1, "{merged}");
        assert_eq!(tags(0), json!(["Pets|Dog"]));
        undo(&merged);
        undo(&renamed);
        assert_eq!(tags(0), json!(["Animals|Dog"]));
        assert_eq!(tags(1), json!(["Animals", "Pets|Dog"]));
        assert!(
            call(
                KEYWORDS_MERGE,
                json!({ "from": "Animals", "into": "Nowhere" })
            )
            .is_err()
        );
        // Synonyms: the photo is found under them, the step undone.
        let found = |text: &str| {
            vault
                .open_cursor(helios_vault::Query {
                    rules: Some(helios_vault::rules::parse_text(text).unwrap()),
                    ..helios_vault::Query::default()
                })
                .unwrap()
                .count
        };
        assert_eq!(found("tag:hound"), 0);
        let set = call(
            KEYWORDS_SYNONYMS_SET,
            json!({ "keyword": "Animals|Dog", "synonyms": ["hound", " Hound "] }),
        )
        .unwrap();
        assert_eq!(set["synonyms"], json!(["hound"]), "{set}");
        assert_eq!(
            call(KEYWORDS_SYNONYMS_GET, json!({})).unwrap()["synonyms"],
            json!({ "Animals|Dog": ["hound"] })
        );
        assert_eq!(found("tag:hound"), 1);
        assert!(
            call(
                KEYWORDS_SYNONYMS_SET,
                json!({ "keyword": "Animals|Dog", "synonyms": ["a|b"] })
            )
            .is_err()
        );
        undo(&set);
        assert_eq!(found("tag:hound"), 0, "undone");
        // A group edit over both photos: one step, keywords per keyword.
        let field = |i: usize, name: &str| {
            call(
                "library.fields.get",
                json!({ "images": [ids[i]], "fields": [name] }),
            )
            .unwrap()["rows"][0]["fields"][name]
                .clone()
        };
        let set = call(
            META_SET,
            json!({ "images": [ids[0], ids[1]],
                    "fields": { "creator": "Ann", "flag": "pick" },
                    "keywords": { "add": ["Trips"], "remove": ["Animals"] } }),
        )
        .unwrap();
        assert_eq!(set["changed"], 2, "{set}");
        assert_eq!(field(1, "creator"), json!("Ann"));
        assert_eq!(field(0, "picked"), json!(true));
        assert_eq!(tags(0), json!(["Trips"]));
        assert_eq!(tags(1), json!(["Pets|Dog", "Trips"]));
        undo(&set);
        assert_eq!(field(0, "creator"), Value::Null);
        assert_eq!(tags(1), json!(["Animals", "Pets|Dog"]));
        assert!(
            call(
                META_SET,
                json!({ "images": [ids[0]], "fields": { "lens": "x" } })
            )
            .is_err(),
            "a field read from the file"
        );
    }

    #[test]
    fn marks_as_group_edits_are_one_step_each_undone_to_each_photo_s_own() {
        // The marks the desktop sends (a rating, a flag, a colour label):
        // each a `library.meta.set`, its undo giving each photo its own.
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let dir = std::env::temp_dir().join(format!("helios-marks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ids: Vec<String> = (0..2)
            .map(|i| {
                let path = dir.join(format!("shot{i}.raw"));
                std::fs::write(&path, format!("photo {i}")).unwrap();
                vault.import_file(&path, 1).unwrap().hex()
            })
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let marks = |i: usize| {
            let got = call(
                "library.fields.get",
                json!({ "images": [ids[i]],
                        "fields": ["rating", "rejected", "picked", "labels"] }),
            )
            .unwrap();
            let f = &got["rows"][0]["fields"];
            (
                f["rating"].clone(),
                f["rejected"].clone(),
                f["picked"].clone(),
                f["labels"].clone(),
            )
        };
        let changes = |answer: &Value| -> helios_vault::Changes {
            serde_json::from_value(answer["changes"].clone()).unwrap()
        };
        // Mixed: the first two stars and red, the second rejected.
        call(
            "library.fields.set",
            json!({ "changes": [
                { "image": ids[0], "field": "rating", "value": 2 },
                { "image": ids[0], "field": "labels", "value": ["red"] },
                { "image": ids[1], "field": "rejected", "value": true },
            ] }),
        )
        .unwrap();
        let before = (marks(0), marks(1));

        // A rating takes the reject back, as in darktable.
        let rated = call(
            META_SET,
            json!({ "images": [ids[0], ids[1]],
                    "fields": { "rating": 4, "rejected": null } }),
        )
        .unwrap();
        assert_eq!(rated["changed"], 2, "{rated}");
        assert_eq!(marks(0).0, json!(4));
        assert_eq!((marks(1).0, marks(1).1), (json!(4), Value::Null));
        // A pick clears the field of the reject, not set to false.
        let picked = call(
            META_SET,
            json!({ "images": [ids[0], ids[1]],
                    "fields": { "picked": true, "rejected": null } }),
        )
        .unwrap();
        assert_eq!(marks(1).2, json!(true));
        // A label added beside the others.
        let labelled = call(
            META_SET,
            json!({ "images": [ids[0], ids[1]], "labels": { "add": ["blue"] } }),
        )
        .unwrap();
        // Labels are kept sorted (`fields::normalize`).
        assert_eq!(marks(0).3, json!(["blue", "red"]));
        assert_eq!(marks(1).3, json!(["blue"]));

        // Each undone in turn: each photo its own marks back.
        for step in [&labelled, &picked, &rated] {
            vault.revert(&changes(step)).unwrap();
        }
        assert_eq!((marks(0), marks(1)), before);
        // Redone: the marks again.
        for step in [&rated, &picked, &labelled] {
            vault.replay(&changes(step)).unwrap();
        }
        assert_eq!(marks(0).0, json!(4));
        assert_eq!(marks(1).2, json!(true));
        assert_eq!(marks(1).3, json!(["blue"]));

        // A flag cleared on a photo never flagged changes nothing: no step.
        for step in [&labelled, &picked, &rated] {
            vault.revert(&changes(step)).unwrap();
        }
        let cleared = call(
            META_SET,
            json!({ "images": [ids[0]], "fields": { "picked": null, "rejected": null } }),
        )
        .unwrap();
        assert_eq!(cleared["changed"], 0, "{cleared}");
        assert!(changes(&cleared).is_empty());
    }

    #[test]
    fn photos_are_grouped_topped_and_ungrouped_each_step_undone() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let dir = std::env::temp_dir().join(format!("helios-group-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ids: Vec<String> = (0..3)
            .map(|i| {
                let path = dir.join(format!("shot{i}.raw"));
                std::fs::write(&path, format!("photo {i}")).unwrap();
                vault.import_file(&path, 1).unwrap().hex()
            })
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let undo = |answer: &Value| {
            let changes: helios_vault::Changes =
                serde_json::from_value(answer["changes"].clone()).unwrap();
            vault.revert(&changes).unwrap();
        };
        let stacks = || call("library.stacks.list", json!({})).unwrap()["stacks"].clone();
        let grouped = call(STACKS_GROUP, json!({ "images": [ids[0], ids[1]] })).unwrap();
        let stack = grouped["stack"]["id"].as_str().unwrap().to_string();
        assert_eq!(grouped["stack"]["top"], json!(ids[0]), "{grouped}");
        // The third joins: the stack is merged into a new one.
        let merged = call(
            STACKS_GROUP,
            json!({ "images": [ids[2], ids[1]], "top": ids[2] }),
        )
        .unwrap();
        assert_eq!(merged["merged"], 1, "{merged}");
        assert_eq!(stacks()[0]["members"].as_array().unwrap().len(), 3);
        undo(&merged);
        assert_eq!(stacks()[0]["id"], json!(stack), "undone: {}", stacks());
        let topped = call(
            "library.stacks.top",
            json!({ "stack": stack, "image": ids[1] }),
        )
        .unwrap();
        assert_eq!(stacks()[0]["top"], json!(ids[1]));
        undo(&topped);
        assert_eq!(stacks()[0]["top"], json!(ids[0]), "undone");
        let ungrouped = call(STACKS_UNGROUP, json!({ "images": [ids[1]] })).unwrap();
        assert_eq!(ungrouped["ungrouped"], 1, "{ungrouped}");
        assert_eq!(stacks(), json!([]));
        assert!(call(STACKS_UNGROUP, json!({ "images": [ids[1]] })).is_err());
        undo(&ungrouped);
        assert_eq!(stacks()[0]["id"], json!(stack), "undone");
        assert!(call(STACKS_GROUP, json!({ "images": [ids[2]] })).is_err());
    }

    #[test]
    fn raw_and_jpeg_files_are_paired_and_unpaired_each_step_undone() {
        use helios_vault::fields::RATING;
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let dir = std::env::temp_dir().join(format!("helios-pairs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ids: Vec<String> = ["IMG_1.CR3", "IMG_1.JPG", "other.jpg"]
            .iter()
            .map(|name| {
                let path = dir.join(name);
                std::fs::write(&path, format!("photo {name}")).unwrap();
                vault.import_file(&path, 1).unwrap().hex()
            })
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user");
        let set = |n: usize, stars: i64| {
            call(
                "library.fields.set",
                json!({ "changes": [{ "image": ids[n], "field": RATING, "value": stars }] }),
            )
            .unwrap();
        };
        set(0, 2);
        set(1, 4);
        let shown = |vault: &Vault<helios_vault::MemoryStore>| {
            helios_library::pairs::library_photos(vault).unwrap().len()
        };
        assert_eq!(shown(&vault), 3);
        // The whole Library: the one pair found by name.
        let paired = call(PAIRS_PAIR, json!({})).unwrap();
        assert_eq!(paired["paired"], 1, "{paired}");
        assert_eq!(paired["pairs"][0]["photo"], json!(ids[0]));
        assert_eq!(paired["conflicts"], 1, "two ratings");
        assert_eq!(shown(&vault), 2, "one photo for the pair");
        assert!(call(PAIRS_PAIR, json!({})).is_err(), "no pair left");
        let changes: helios_vault::Changes =
            serde_json::from_value(paired["changes"].clone()).unwrap();
        // Unpair through the node: two photos again.
        let unpaired = call(PAIRS_UNPAIR, json!({ "images": [ids[0]] })).unwrap();
        assert_eq!(unpaired["unpaired"], 1, "{unpaired}");
        assert_eq!(unpaired["files"][0]["file"], json!(ids[1]));
        assert_eq!(shown(&vault), 3);
        assert!(call(PAIRS_UNPAIR, json!({ "images": [ids[0]] })).is_err());
        let undo: helios_vault::Changes =
            serde_json::from_value(unpaired["changes"].clone()).unwrap();
        vault.revert(&undo).unwrap();
        assert_eq!(shown(&vault), 2, "the unpair undone");
        vault.revert(&changes).unwrap();
        assert_eq!(shown(&vault), 3, "the pair undone");
        // Two photos as they are: a JPEG of another name; two JPEGs refused.
        let exact = call(
            PAIRS_PAIR,
            json!({ "images": [ids[2], ids[0]], "exact": true }),
        )
        .unwrap();
        assert_eq!(exact["pairs"][0]["file"], json!(ids[2]), "{exact}");
        assert!(
            call(
                PAIRS_PAIR,
                json!({ "images": [ids[1], ids[2]], "exact": true })
            )
            .is_err()
        );
    }

    #[test]
    fn stacks_are_made_and_listed_on_the_vault() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let listed = run(&vault, &bus, "library.stacks.list", &json!({}), "cli").unwrap();
        assert_eq!(listed, json!({ "stacks": [] }));
        let refused = run(
            &vault,
            &bus,
            "library.stacks.create",
            &json!({ "images": ["/nowhere/a.raf"] }),
            "cli",
        );
        assert!(refused.unwrap_err().contains("neither an image id"));
    }

    #[test]
    fn the_storage_page_reads_and_writes_volumes_and_the_strategy_through_the_node() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        let bus = Arc::new(Bus::new());
        let call = |id: &str, params: Value| run(&vault, &bus, id, &params, "user").unwrap();
        let disk = helios_storage::Volume {
            id: helios_storage::VolumeId("uuid:backup".into()),
            identified_by: helios_storage::Identity::Uuid,
            kind: helios_storage::VolumeKind::External,
            mount: Some("/media/backup".into()),
            ..helios_storage::detect::weak("Backup", None)
        };
        helios_storage::scan::scan(&vault, &[disk], "pc", 1, None).unwrap();

        let read = call(STORAGE_VOLUMES, json!({}));
        assert_eq!(read["volumes"][0]["name"], "Backup", "{read}");
        assert_eq!(read["photos"], json!({}));

        let mut volume = read["volumes"][0].clone();
        volume["name"] = json!("Vault disk");
        // An old client's `backup` role is saved as the storage role.
        volume["roles"] = json!(["backup"]);
        let saved = call(STORAGE_SAVE, json!({ "volume": volume }));
        assert_eq!(saved["name"], "Vault disk");
        let again = call(STORAGE_VOLUMES, json!({}));
        assert_eq!(again["volumes"][0]["roles"], json!(["storage"]));

        let strategy = json!(helios_storage::strategy::Strategy::default());
        assert_eq!(
            call(STORAGE_STRATEGY_SET, json!({ "strategy": strategy })),
            json!({ "set": true })
        );
        assert_eq!(call(STORAGE_GET, json!({}))["strategy"], strategy);
        // Its rules: the default rule `copies: 1` migrates to.
        let levels = call(STORAGE_LEVELS, json!({}));
        assert_eq!(levels["rules"][0]["minimum"], json!([{ "normal": 2 }]));
        assert_eq!(levels["counts"][0]["rule"], "Backup", "{levels}");
        assert_eq!(
            call(STORAGE_STRATEGY_SET, json!({ "strategy": null })),
            json!({ "set": false })
        );
        assert_eq!(call(STORAGE_GET, json!({}))["strategy"], Value::Null);
        assert_eq!(call(STORAGE_STATUSES, json!({})), json!({ "statuses": {} }));

        let card = call(
            STORAGE_CARD,
            json!({ "root": "/photos", "path": "/media/card", "label": "EOS_DIGITAL", "files": [] }),
        );
        assert_eq!(card["label"], "EOS_DIGITAL");
        assert!(run(&vault, &bus, STORAGE_SAVE, &json!({}), "user").is_err());
    }
}
