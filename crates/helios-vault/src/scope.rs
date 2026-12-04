//! What a node may lose: every table and document namespace of the vault,
//! classified once as **library-wide** or **node-local**
//! (`docs/design/network-backup.md`, section 7, "What a lost node loses").
//!
//! - **Library-wide** data is the library itself: it is replicated to the
//!   other nodes and backed up across them, so losing a whole node loses
//!   none of it.
//! - **Node-local** data describes one node or one database file: it stays
//!   where it is, and its loss is accepted.
//!
//! [`SCOPES`] is the one declaration; [`scope_of`] is how replication and
//! backup ask. Two guards keep it whole: one opens a fresh SQLite vault
//! with every migration applied and checks each table it creates is listed
//! here (`helios-vault-sqlite`, `tests/scope.rs`), the other reads every
//! namespace the workspace's code writes and checks each is covered (the
//! tests below). A new table or namespace fails them until it is added
//! here with its scope and a reason.
//!
//! When the scope of something is unclear, it is library-wide: replicating
//! too much costs bytes, losing too much costs the user's work.
//!
//! Per-machine settings (local paths, the GPU chosen, window layouts) and
//! caches (thumbnails, previews) are not in the vault at all: they live in
//! the node's own files, and are node-local by construction.

/// Where a piece of vault data lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The library itself: replicated to the other nodes, backed up
    /// across them.
    Library,
    /// One node's own: stays on it, lost with it.
    Node,
}

/// What an entry names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A table of the SQLite vault.
    Table,
    /// A document namespace (the `documents` table's `ns`).
    Namespace,
    /// Every document namespace that starts with this prefix: the ones
    /// made at run time, one per journal, run or extractor.
    Family,
}

/// One table or namespace of the vault.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub name: &'static str,
    pub kind: Kind,
    pub scope: Scope,
    /// The crate that writes it.
    pub owner: &'static str,
    /// Why it has this scope, in one line.
    pub reason: &'static str,
}

const fn table(
    name: &'static str,
    scope: Scope,
    owner: &'static str,
    reason: &'static str,
) -> Entry {
    Entry {
        name,
        kind: Kind::Table,
        scope,
        owner,
        reason,
    }
}

const fn ns(name: &'static str, scope: Scope, owner: &'static str, reason: &'static str) -> Entry {
    Entry {
        name,
        kind: Kind::Namespace,
        scope,
        owner,
        reason,
    }
}

const fn family(
    name: &'static str,
    scope: Scope,
    owner: &'static str,
    reason: &'static str,
) -> Entry {
    Entry {
        name,
        kind: Kind::Family,
        scope,
        owner,
        reason,
    }
}

use Scope::{Library, Node};

const VAULT: &str = "helios-vault";
const SQLITE: &str = "helios-vault-sqlite";
const LIBRARY: &str = "helios-library";
const GUI: &str = "helios-gui";
const NODE: &str = "helios-node";

/// Every table and namespace of the vault, with its scope.
pub const SCOPES: &[Entry] = &[
    // The tables.
    table(
        "images",
        Library,
        SQLITE,
        "the photo records and their Library flag",
    ),
    table(
        "fields",
        Library,
        SQLITE,
        "ratings, flags, labels, keywords, titles, capture metadata",
    ),
    table(
        "audit",
        Library,
        SQLITE,
        "the record of every field change: the library's history",
    ),
    table(
        "versions",
        Library,
        SQLITE,
        "the edits and develop histories",
    ),
    table(
        "documents",
        Library,
        SQLITE,
        "the namespaces' container: each namespace has its own scope below",
    ),
    table(
        "vault_state",
        Node,
        SQLITE,
        "facts about this database file (the clean-shutdown marker)",
    ),
    table(
        "photo_files",
        Library,
        SQLITE,
        "which files make a photo (RAW+JPEG pairs, attachments)",
    ),
    table(
        "vfolders",
        Library,
        SQLITE,
        "the Library's virtual folder tree (explorer view), apart from the folders on disk",
    ),
    table(
        "vfolder_photos",
        Library,
        SQLITE,
        "which photos each virtual folder holds",
    ),
    table(
        "sightings",
        Library,
        SQLITE,
        "where each photo's files are, on which volume: the copies and their placement",
    ),
    table(
        "folders",
        Library,
        SQLITE,
        "folders listed or forgotten by the user (unclear: partly a scan cache)",
    ),
    // The namespaces.
    ns(
        "library/collections",
        Library,
        VAULT,
        "albums, smart albums and quick collections",
    ),
    ns(
        "library/quick",
        Library,
        VAULT,
        "the quick collection a key adds to (unclear: a UI pick)",
    ),
    ns(
        "library/capture",
        Library,
        VAULT,
        "the capture backfill's progress (unclear: rebuildable)",
    ),
    ns(
        "library/settings",
        Node,
        VAULT,
        "the library folder's absolute path on this machine (unclear: see the design doc)",
    ),
    ns("stacks", Library, VAULT, "stacks: photos shown as one"),
    ns(
        "signals",
        Library,
        VAULT,
        "each photo's import signals, which stacks are made from",
    ),
    ns(
        "content",
        Library,
        VAULT,
        "a photo's file changed outside Helios, until acknowledged",
    ),
    ns(
        "snapshots",
        Library,
        VAULT,
        "named states of an edit's history",
    ),
    ns(
        "config",
        Library,
        VAULT,
        "the user and project configuration layers, which follow the user",
    ),
    ns(
        "storage/volumes",
        Library,
        VAULT,
        "the supports: every volume the library knows",
    ),
    ns(
        "storage/verified",
        Library,
        VAULT,
        "the copies verified by hash",
    ),
    ns("storage/strategies", Library, VAULT, "the backup rules"),
    ns(
        "storage/node_placement",
        Library,
        VAULT,
        "each node's placement preference for copies",
    ),
    ns(
        "import/accounts",
        Library,
        VAULT,
        "the import accounts (no secret: those are in the keyring)",
    ),
    ns(
        "import/claims",
        Library,
        VAULT,
        "hashes a connector states, checked against the bytes",
    ),
    ns(
        "workshops/sessions",
        Library,
        VAULT,
        "the workshop sessions' records",
    ),
    ns(
        "workshops/books",
        Library,
        VAULT,
        "the workshops' decision books",
    ),
    ns(
        "workshops/runs",
        Library,
        VAULT,
        "the workshop runs' records, for the review",
    ),
    ns(
        "calibration/profiles",
        Library,
        VAULT,
        "the camera profiles made from charts",
    ),
    ns(
        "calibration/defaults",
        Library,
        VAULT,
        "the profile each camera uses by default",
    ),
    ns(
        "look/defaults",
        Library,
        VAULT,
        "the camera look each camera uses by default",
    ),
    ns(
        "node/promises",
        Node,
        VAULT,
        "results to come of this node's long commands: its own jobs",
    ),
    ns(
        "node/promise-sequence",
        Node,
        VAULT,
        "the id sequence of this node's promises",
    ),
    ns(
        "nodes/enrolments",
        Node,
        VAULT,
        "this node's pending enrolment tokens (hashes only)",
    ),
    ns(
        "nodes/known",
        Library,
        VAULT,
        "the nodes of the library and their options, kept across a node's loss",
    ),
    ns(
        "nodes/admissions",
        Library,
        VAULT,
        "the library's admission and removal records of member nodes, signed and append-only",
    ),
    ns(
        "nodes/members",
        Library,
        VAULT,
        "the library's member nodes (vault id, certificate, addresses) and removals",
    ),
    ns(
        "nodes/secrets",
        Node,
        VAULT,
        "this node's pairing secrets for its peers; never replicated",
    ),
    ns(
        "nodes/self",
        Node,
        VAULT,
        "this node's own identity and role",
    ),
    ns(
        "library/files",
        Library,
        LIBRARY,
        "the rename and move jobs, with each file's old and new place",
    ),
    ns(
        "library/sidecar_hashes",
        Library,
        LIBRARY,
        "the hash of each XMP sidecar Helios wrote, to find those changed outside since",
    ),
    ns(
        "library/sidecars",
        Library,
        LIBRARY,
        "the Save Metadata to Files jobs, with each sidecar's outcome",
    ),
    ns(
        "library/trash",
        Library,
        LIBRARY,
        "the trash jobs, with what they moved",
    ),
    ns(
        "library/trashed",
        Library,
        LIBRARY,
        "the photos in the Library trash, with when they were trashed",
    ),
    ns(
        "library/purged",
        Library,
        LIBRARY,
        "the photos purged from the trash, for every node to delete its copies",
    ),
    ns(
        "library/import/history",
        Library,
        LIBRARY,
        "the import history",
    ),
    ns(
        "library/decisions",
        Library,
        LIBRARY,
        "the stack decisions waiting for the user",
    ),
    ns(
        "library/darktable-orphans",
        Library,
        LIBRARY,
        "darktable sidecars whose image is missing",
    ),
    ns(
        "library/cull",
        Library,
        LIBRARY,
        "the cull backfill's progress (unclear: rebuildable)",
    ),
    ns(
        "library/filters",
        Library,
        GUI,
        "the pinned and recent filters (unclear: a UI habit)",
    ),
    ns("library/meta", Library, GUI, "the metadata templates"),
    ns(
        "library/keywords/synonyms",
        Library,
        VAULT,
        "the keywords' synonyms, one document per keyword path",
    ),
    ns(
        "library/scan/known",
        Node,
        NODE,
        "a scan cache of this node's files by absolute path; the next scan rebuilds it",
    ),
    ns(
        "library/vfolders/state",
        Library,
        VAULT,
        "whether the virtual folder tree was seeded with the photos held before it",
    ),
    ns(
        "shared/clock",
        Node,
        VAULT,
        "this node's hybrid logical clock for the library exchange; never exchanged",
    ),
    ns(
        "shared/edits",
        Node,
        VAULT,
        "when each replicated field was edited here, until its next publish; never exchanged",
    ),
    ns(
        "shared/vfolder_ids",
        Node,
        VAULT,
        "this vault's local virtual folder ids by global key; never exchanged",
    ),
    ns(
        "shared/vfolder_keys",
        Node,
        VAULT,
        "the global key each local virtual folder is published under; never exchanged",
    ),
    // The namespaces made at run time.
    family(
        "extract/",
        Library,
        VAULT,
        "extractor results kept on the photos, one per extractor",
    ),
    family(
        "journal/",
        Library,
        NODE,
        "a workflow run's journal (unclear: work in progress another node can take over)",
    ),
    family(
        "workflow/",
        Library,
        NODE,
        "a workflow run's records and run-only results (unclear: as journal/)",
    ),
];

/// The scope of a table or a document namespace: its entry in [`SCOPES`],
/// else the longest family it falls in, else library-wide (a name no one
/// declared, such as a `library/<ns>` a client wrote through the node, is
/// kept rather than lost).
pub fn scope_of(name: &str) -> Scope {
    if let Some(entry) = SCOPES
        .iter()
        .find(|e| e.kind != Kind::Family && e.name == name)
    {
        return entry.scope;
    }
    SCOPES
        .iter()
        .filter(|e| e.kind == Kind::Family && name.starts_with(e.name))
        .max_by_key(|e| e.name.len())
        .map_or(Library, |e| e.scope)
}

/// Whether `name` is declared: listed, or in a family.
pub fn declared(name: &str) -> bool {
    SCOPES.iter().any(|e| match e.kind {
        Kind::Family => name.starts_with(e.name),
        _ => e.name == name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const HOW: &str = "add it to `helios_vault::scope::SCOPES` with its scope \
        (Scope::Library or Scope::Node) and a one-line reason; when unsure, \
        Scope::Library";

    #[test]
    fn no_name_is_listed_twice_and_every_entry_has_a_reason() {
        let mut seen = BTreeSet::new();
        for e in SCOPES {
            assert!(
                seen.insert(e.name),
                "`{}` is listed twice in SCOPES: keep one entry",
                e.name
            );
            assert!(!e.reason.trim().is_empty(), "`{}` has no reason", e.name);
            assert_eq!(
                e.kind == Kind::Family,
                e.name.ends_with('/'),
                "`{}`: a family ends with `/`, nothing else does",
                e.name
            );
        }
    }

    #[test]
    fn scope_of_reads_entries_then_families_then_falls_back_to_the_library() {
        assert_eq!(scope_of("vault_state"), Node);
        assert_eq!(scope_of("node/promises"), Node);
        assert_eq!(scope_of("versions"), Library);
        assert_eq!(scope_of("journal/run-1/meta"), Library);
        assert_eq!(scope_of("extract/faces"), Library);
        assert_eq!(scope_of("library/never-declared"), Library);
        assert!(declared("workflow/runs"));
        assert!(!declared("library/never-declared"));
    }

    /// The workspace's `crates/*/src` files, without the test modules at
    /// their end.
    fn sources() -> Vec<(String, PathBuf, String)> {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut out = Vec::new();
        let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(&crates)
            .unwrap()
            .filter_map(Result::ok)
            .map(|d| {
                (
                    d.file_name().to_string_lossy().into_owned(),
                    d.path().join("src"),
                )
            })
            .filter(|(_, p)| p.is_dir())
            .collect();
        dirs.sort();
        for (krate, dir) in dirs {
            let mut stack = vec![dir];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap().filter_map(Result::ok) {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|x| x == "rs") {
                        let text = std::fs::read_to_string(&path).unwrap();
                        let body = match text.find("#[cfg(test)]") {
                            Some(at) => text[..at].to_string(),
                            None => text,
                        };
                        out.push((krate.clone(), path, body));
                    }
                }
            }
        }
        out
    }

    /// `const NAME: &str = "value";` in a source.
    fn consts(body: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for line in body.lines() {
            let line = line.trim_start();
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            let Some(rest) = line.strip_prefix("const ") else {
                continue;
            };
            let Some((name, rest)) = rest.split_once(": &str = \"") else {
                continue;
            };
            let Some((value, _)) = rest.split_once('"') else {
                continue;
            };
            out.push((name.trim().to_string(), value.to_string()));
        }
        out
    }

    /// The first argument of every call to `call` in `body`.
    fn first_args<'a>(body: &'a str, call: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut rest = body;
        while let Some(at) = rest.find(call) {
            let before = rest[..at].chars().next_back();
            rest = &rest[at + call.len()..];
            let word = call.starts_with(|c: char| c.is_alphanumeric());
            if word && before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let end = rest.find([',', ')']).unwrap_or(rest.len());
            out.push(rest[..end].trim());
        }
        out
    }

    /// Every namespace the workspace's code names when it writes a
    /// document (a store's `set_document`, a vault's library documents,
    /// the node's `library.documents.*` calls): a literal, or a constant
    /// it can resolve. Arguments made at run time (`&format!(..)`, a
    /// variable) are the families' business.
    fn namespaces_in_code() -> BTreeMap<String, String> {
        let files = sources();
        let all: Vec<(String, String, String)> = files
            .iter()
            .flat_map(|(k, p, b)| {
                consts(b)
                    .into_iter()
                    .map(move |(n, v)| (k.clone(), p.display().to_string(), format!("{n}\u{0}{v}")))
            })
            .collect();
        let resolve = |krate: &str, path: &Path, name: &str| -> Option<String> {
            let path = path.display().to_string();
            let pick = |f: &dyn Fn(&(String, String, String)) -> bool| -> Vec<String> {
                all.iter()
                    .filter(|e| f(e))
                    .filter_map(|(_, _, nv)| {
                        let (n, v) = nv.split_once('\u{0}')?;
                        (n == name).then(|| v.to_string())
                    })
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            };
            for found in [
                pick(&|e| e.1 == path),
                pick(&|e| e.0 == krate),
                pick(&|_| true),
            ] {
                if found.len() == 1 {
                    return found.into_iter().next();
                }
            }
            None
        };
        let mut out = BTreeMap::new();
        let mut unresolved = Vec::new();
        for (krate, path, body) in &files {
            let calls = [
                ("set_document(", ""),
                ("set_library_document(", "library/"),
                ("library_document(", "library/"),
                ("library_documents(", "library/"),
                ("\"ns\": ", "library/"),
            ];
            for (call, prefix) in calls {
                for arg in first_args(body, call) {
                    let arg = arg.trim_start_matches('&');
                    let name = if let Some(lit) = arg.strip_prefix('"') {
                        lit.trim_end_matches('"').to_string()
                    } else {
                        let last = arg.rsplit("::").next().unwrap_or(arg);
                        let constant = !last.is_empty()
                            && last
                                .chars()
                                .all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit());
                        if !constant {
                            continue;
                        }
                        let Some(v) = resolve(krate, path, last) else {
                            unresolved.push(format!("{}: {arg}", path.display()));
                            continue;
                        };
                        v
                    };
                    out.insert(format!("{prefix}{name}"), path.display().to_string());
                }
            }
        }
        assert!(
            unresolved.is_empty(),
            "namespace constants this guard cannot resolve to one value: {unresolved:#?}"
        );
        out
    }

    #[test]
    fn every_namespace_the_code_names_is_declared() {
        // Checked last, the other way: a declared namespace the code no longer names is
        // stale. These few are written through an argument the scan does
        // not follow (a variable, a tuple constant).
        const PASSED_AS_ARGUMENTS: &[&str] = &[
            "calibration/profiles",
            "calibration/defaults",
            "look/defaults",
            "library/cull",
            // Written through the library exchange's transaction (`tx.set`).
            "storage/node_placement",
            "nodes/members",
            "nodes/admissions",
        ];
        let found = namespaces_in_code();
        // The guard reads something: a scan that finds nothing proves nothing.
        assert!(found.contains_key("library/collections"), "{found:#?}");
        assert!(found.contains_key("library/trash"), "{found:#?}");
        let missing: Vec<_> = found
            .iter()
            .filter(|(name, _)| !declared(name))
            .map(|(name, at)| format!("`{name}` (named in {at})"))
            .collect();
        assert!(
            missing.is_empty(),
            "vault namespaces with no scope: {missing:#?}\n{HOW}"
        );
        let stale: Vec<_> = SCOPES
            .iter()
            .filter(|e| e.kind == Kind::Namespace)
            .map(|e| e.name)
            .filter(|n| !found.contains_key(*n) && !PASSED_AS_ARGUMENTS.contains(n))
            .collect();
        assert!(
            stale.is_empty(),
            "namespaces in SCOPES that no code writes: {stale:?}; remove them"
        );
    }
}
