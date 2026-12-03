//! The import history: one record per import, kept in the vault
//! (library documents `import/history`), written by [`crate::import`]
//! itself so every runner leaves one: the desktop, the headless node
//! (`helios-node --vault`), the CLI, an importer plugin, an automatic
//! import.
//!
//! A record says what was imported (the sources), how (the choices, as
//! `library.import` takes them), what came of it (the counts, or the
//! error of an import that could not start), when, and who asked (the
//! origin: `user`, `cli`, `agent:NAME`…). "Import again" runs the same
//! import from it ([`Record::params`]): a card's new photos come in, the
//! ones the library has are skipped as duplicates.
//!
//! An import from a connector's source (a Google Photos pick, any source
//! whose items are fetched, [`crate::fetch`]) is recorded too, by
//! [`record_remote`]: its source is the connector's ([`Remote`]), not a
//! path. It is run again from the import window, where the source is
//! listed or picked anew.
//!
//! The newest [`KEPT`] records are kept; older ones are dropped as new
//! ones are written.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use helios_connect::SourceRef;
use helios_storage::VolumeId;
use helios_vault::{Store, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::import::{Options, Placement, Report};

/// The library documents' namespace the records are kept in.
pub const NS: &str = "import/history";

/// How many records are kept.
pub const KEPT: usize = 200;

/// Records written by this process: the key's last part, so two imports
/// ending in the same second keep a record each.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// What an import did, in numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub files: u64,
    pub added: u64,
    pub located: u64,
    pub unchanged: u64,
    pub skipped: u64,
    pub asked: u64,
    pub failed: u64,
    pub copied: u64,
    pub cancelled: bool,
    /// RAW+JPEG pairs made one photo: each pair's JPEG is counted in
    /// `added` but is its raw's file, not a photo of its own.
    #[serde(skip_serializing_if = "is_zero")]
    pub paired: u64,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl From<&Report> for Counts {
    fn from(r: &Report) -> Self {
        Counts {
            files: r.files,
            added: r.added,
            located: r.located,
            unchanged: r.unchanged,
            skipped: r.skipped,
            asked: r.asked,
            failed: r.failed,
            copied: r.copied,
            cancelled: r.cancelled,
            paired: r.paired,
        }
    }
}

/// The connector's source an import fetched its items from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    /// The connector's id (`google-photos`…).
    pub connector: String,
    /// The source's id within the connector (an account).
    pub id: String,
    /// Its name as shown.
    pub label: String,
}

impl From<&SourceRef> for Remote {
    fn from(s: &SourceRef) -> Self {
        Remote {
            connector: s.connector.clone(),
            id: s.id.clone(),
            label: s.label.clone(),
        }
    }
}

/// Where a source was on a removable volume.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// The volume's id (`uuid:…`, `weak:<label>:<size>`).
    pub volume: VolumeId,
    /// The source's path inside it (empty: its root).
    pub rel_path: PathBuf,
}

/// One import.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Its key: the time it started, then the process and a number, so
    /// keys sort by time.
    pub id: String,
    /// When it started, in seconds since the epoch.
    pub when: u64,
    /// Who asked for it: `user`, `cli`, `control`, `agent:NAME`,
    /// `script:NAME`, `auto:SOURCE` (an automatic import of the saved
    /// source named so); empty when the caller did not say.
    pub origin: String,
    /// The folders, cards and files imported. Empty for an importer
    /// plugin's import, whose files its own scan listed.
    pub sources: Vec<PathBuf>,
    /// The sources on a removable volume (a card, a camera, an external
    /// disk), by path: the volume and the path inside it. The same card
    /// mounted elsewhere is the same source ([`Record::place_of`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<PathBuf, Place>,
    /// The importer plugin that listed the files, if one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub importer: Option<String>,
    /// The connector's source whose items were fetched, for an import
    /// from one; its `sources` are then empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<Remote>,
    /// The choices, as `library.import` takes them: `copy`, `into`,
    /// `rename`, `layout`, `duplicates`, `signals`, `darktable`.
    pub choices: Value,
    /// The metadata template its `apply` named, as the import copied it
    /// in when it started: the values the photos were given. Kept apart
    /// from the choices, which are arguments only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<crate::import_profile::Copied>,
    pub counts: Counts,
    /// Why it could not start (a source that cannot be listed), if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The photos it brought into the Library or found again (their ids,
    /// hex): the import session the Library shows as a collection, which
    /// smart albums' `import` and `imported` rules read in the vault
    /// (`helios_vault::rules`). Nothing is copied or moved for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

/// The photos an import's `report` brought into the Library or changed
/// there (added or located), by id.
fn images_of(report: &Report) -> Vec<String> {
    let mut out: Vec<String> = report
        .changes
        .images
        .iter()
        .filter(|c| c.changed() && c.after.as_ref().is_some_and(|rows| rows.library.in_library))
        .map(|c| c.image.hex())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

impl Record {
    /// Where `source`, one of its sources, was on a removable volume.
    pub fn place_of(&self, source: &std::path::Path) -> Option<&Place> {
        self.places.get(source)
    }

    /// The folder `source`, one of its sources, imported from: the source
    /// itself, or its folder when it is a file (the import window hands
    /// the files chosen on a card one by one), with that folder's place
    /// on a removable volume.
    pub fn folder_of(&self, source: &std::path::Path) -> (PathBuf, Option<Place>) {
        let place = self.place_of(source).cloned();
        let file = source.is_file()
            || source.extension().is_some_and(|e| {
                helios_vault::IMAGE_EXTENSIONS
                    .contains(&e.to_string_lossy().to_ascii_lowercase().as_str())
            });
        if !file {
            return (source.to_path_buf(), place);
        }
        let folder = source
            .parent()
            .map_or_else(PathBuf::new, std::path::Path::to_path_buf);
        let place = place.map(|p| Place {
            rel_path: p
                .rel_path
                .parent()
                .map_or_else(PathBuf::new, std::path::Path::to_path_buf),
            volume: p.volume,
        });
        (folder, place)
    }

    /// The params of `library.import` that run this import again, or why
    /// it cannot be: an importer plugin's import is run again from the
    /// import window, its plugin listing the files anew, and so is an
    /// import from a connector's source, listed or picked anew there.
    /// A metadata template is named, not given: the import run again
    /// copies it in as it is then ([`Record::template`] says what the
    /// first run gave).
    ///
    /// # Errors
    /// An importer's import, a connector's, or a record with no source.
    pub fn params(&self) -> Result<Value, String> {
        if let Some(remote) = &self.remote {
            return Err(format!(
                "this import came from `{}` through the connector `{}`: run it again from the import window",
                remote.label, remote.connector
            ));
        }
        if let Some(importer) = &self.importer {
            return Err(format!(
                "this import came through the importer `{importer}`: run it again from the import window"
            ));
        }
        if self.sources.is_empty() {
            return Err("this import has no source to import again".into());
        }
        let mut params = match &self.choices {
            Value::Object(o) => Value::Object(o.clone()),
            _ => json!({}),
        };
        params["paths"] = json!(self.sources);
        Ok(params)
    }

    /// How many photos it brought into the Library or found again, as
    /// the Library counts them: a RAW+JPEG pair is one photo. Its
    /// [`Record::images`] when they were kept (a listing may leave them
    /// out), else its counts, each pair's JPEG taken off.
    pub fn photos(&self) -> u64 {
        if self.images.is_empty() {
            (self.counts.added + self.counts.located).saturating_sub(self.counts.paired)
        } else {
            self.images.len() as u64
        }
    }

    /// The folders and cards it imported from, as the person picked them,
    /// each once, in order: a folder as given; files chosen one by one by
    /// their folder ([`Record::folder_of`]), or by their card (the folder
    /// holding `DCIM`) when they lie in its `DCIM`, as the import window
    /// hands a card's files.
    pub fn picked(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for s in &self.sources {
            let (folder, _) = self.folder_of(s);
            let card = (folder != *s)
                .then(|| {
                    folder.ancestors().find(|a| {
                        a.file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("DCIM"))
                    })
                })
                .flatten()
                .and_then(std::path::Path::parent)
                .filter(|card| card.file_name().is_some())
                .map(std::path::Path::to_path_buf);
            let picked = card.unwrap_or(folder);
            if !out.contains(&picked) {
                out.push(picked);
            }
        }
        out
    }

    /// Its sources as a person reads them: the connector's source, the
    /// importer, else the first folder or card picked ([`Record::picked`])
    /// by its name, and how many more.
    pub fn source_label(&self) -> String {
        let name = |p: &PathBuf| {
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        if let Some(remote) = &self.remote {
            return remote.label.clone();
        }
        if let Some(importer) = &self.importer {
            return importer.clone();
        }
        let picked = self.picked();
        match picked.as_slice() {
            [] => String::new(),
            [one] => name(one),
            [first, more @ ..] => format!("{} (+{})", name(first), more.len()),
        }
    }
}

/// An import's choices, as `library.import` takes them.
pub fn choices(options: &Options) -> Value {
    let mut c = json!({
        "layout": options.layout.as_str(),
        "duplicates": options.duplicates.as_str(),
        "signals": options.signals,
        "darktable": options.darktable,
    });
    if let Placement::Copy { into } = &options.placement {
        c["copy"] = json!(true);
        if let Some(into) = into {
            c["into"] = json!(into);
        }
    }
    if let Some(rename) = &options.rename {
        c["rename"] = json!(rename.text());
    }
    crate::import_profile::write(options, &mut c);
    c
}

/// The template `options` copied in, if it did.
fn copied(options: &Options) -> Option<crate::import_profile::Copied> {
    options.apply.as_ref().and_then(|a| a.copied.clone())
}

/// Records an import that ended (`outcome`: its report, or the error it
/// could not start for), then drops the records past [`KEPT`].
///
/// # Errors
/// The vault's.
pub fn record<S: Store>(
    vault: &Vault<S>,
    sources: &[PathBuf],
    options: &Options,
    now: u64,
    outcome: Result<&Report, &str>,
) -> Result<Record, String> {
    record_on(vault, sources, &[], options, now, outcome)
}

/// [`record`], `mounted` the removable volumes mounted as the import ran
/// ([`crate::import::Options::places`]): each source on one keeps its
/// place there.
///
/// # Errors
/// The vault's.
pub fn record_on<S: Store>(
    vault: &Vault<S>,
    sources: &[PathBuf],
    mounted: &[crate::import::Mounted],
    options: &Options,
    now: u64,
    outcome: Result<&Report, &str>,
) -> Result<Record, String> {
    // The choices with the template's values the import gave (a template
    // not found leaves its name only: the outcome says why).
    let options = &*crate::import_profile::resolved(vault, options)
        .unwrap_or(std::borrow::Cow::Borrowed(options));
    let places = sources
        .iter()
        .filter_map(|s| {
            let absolute = std::path::absolute(s).ok()?;
            let (volume, rel_path) = crate::import::place_of(mounted, &absolute)?;
            Some((s.clone(), Place { volume, rel_path }))
        })
        .collect();
    let importer = options.listed.as_ref().map(|l| l.by.clone());
    let record = Record {
        id: key(now),
        when: now,
        origin: options.origin.clone().unwrap_or_default(),
        // An importer's files are its scan's: not kept, as many as they
        // may be.
        sources: if importer.is_some() {
            Vec::new()
        } else {
            sources.to_vec()
        },
        places: if importer.is_some() {
            BTreeMap::new()
        } else {
            places
        },
        importer,
        remote: None,
        choices: choices(options),
        template: copied(options),
        counts: outcome.map(Counts::from).unwrap_or_default(),
        error: outcome.err().map(String::from),
        images: outcome.map(images_of).unwrap_or_default(),
    };
    write(vault, record)
}

/// Records an import from a connector's `source` that ended (`outcome`:
/// its report, or the error it could not start for), then drops the
/// records past [`KEPT`].
///
/// # Errors
/// The vault's.
pub fn record_remote<S: Store>(
    vault: &Vault<S>,
    source: &SourceRef,
    options: &Options,
    now: u64,
    outcome: Result<&Report, &str>,
) -> Result<Record, String> {
    let mut c = choices(options);
    // A fetched item is always a copy in the library folder: the record
    // says what was done, whatever was asked.
    c["copy"] = json!(true);
    let record = Record {
        id: key(now),
        when: now,
        origin: options.origin.clone().unwrap_or_default(),
        remote: Some(Remote::from(source)),
        choices: c,
        template: copied(options),
        counts: outcome.map(Counts::from).unwrap_or_default(),
        error: outcome.err().map(String::from),
        images: outcome.map(images_of).unwrap_or_default(),
        ..Record::default()
    };
    write(vault, record)
}

/// Points the records of the connector's source `from` at `to`: two
/// accounts found to be one identity, merged into `to`; the records keep
/// every import's origin under the source that stays. Returns how many
/// records changed.
///
/// # Errors
/// The vault's.
pub fn repoint_remote<S: Store>(
    vault: &Vault<S>,
    connector: &str,
    from: &str,
    to: &Remote,
) -> Result<usize, String> {
    let mut changed = 0;
    for (key, doc) in vault.library_documents(NS)? {
        let Ok(mut record) = serde_json::from_value::<Record>(doc) else {
            continue;
        };
        let Some(remote) = record.remote.as_mut() else {
            continue;
        };
        if remote.connector != connector || remote.id != from {
            continue;
        }
        remote.clone_from(to);
        record.id.clone_from(&key);
        let doc = serde_json::to_value(&record).map_err(|e| e.to_string())?;
        vault.set_library_document(NS, &key, Some(&doc))?;
        changed += 1;
    }
    Ok(changed)
}

/// A new record's key: the time, the process and a number, so keys sort
/// by time and two imports ending in the same second keep a record each.
fn key(now: u64) -> String {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{now:011}-{:07}-{n:09}", std::process::id())
}

/// Writes `record`, then drops the records past [`KEPT`].
fn write<S: Store>(vault: &Vault<S>, record: Record) -> Result<Record, String> {
    let doc = serde_json::to_value(&record).map_err(|e| e.to_string())?;
    vault.set_library_document(NS, &record.id, Some(&doc))?;
    let mut keys: Vec<String> = vault
        .library_documents(NS)?
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    if keys.len() > KEPT {
        keys.sort_unstable();
        for key in &keys[..keys.len() - KEPT] {
            vault.set_library_document(NS, key, None)?;
        }
    }
    Ok(record)
}

/// The records, newest first, at most `limit` of them.
///
/// # Errors
/// The vault's.
pub fn list<S: Store>(vault: &Vault<S>, limit: Option<usize>) -> Result<Vec<Record>, String> {
    let mut records: Vec<Record> = vault
        .library_documents(NS)?
        .into_iter()
        .filter_map(|(key, doc)| {
            let mut r: Record = serde_json::from_value(doc).ok()?;
            r.id = key;
            Some(r)
        })
        .collect();
    records.sort_by(|a, b| b.id.cmp(&a.id));
    records.truncate(limit.unwrap_or(KEPT));
    Ok(records)
}

/// One record, by its id.
///
/// # Errors
/// The vault's, or no record of that id.
pub fn get<S: Store>(vault: &Vault<S>, id: &str) -> Result<Record, String> {
    let doc = vault
        .library_document(NS, id)?
        .ok_or_else(|| format!("no import `{id}` in the history"))?;
    let mut record: Record = serde_json::from_value(doc).map_err(|e| e.to_string())?;
    record.id = id.to_string();
    Ok(record)
}

/// The `library.import` params that run import `id` again.
///
/// # Errors
/// No such record, or one that cannot run again ([`Record::params`]).
pub fn again<S: Store>(vault: &Vault<S>, id: &str) -> Result<Value, String> {
    get(vault, id)?.params()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{Duplicates, Layout, Listed};
    use crate::rename::Pattern;
    use helios_vault::MemoryStore;

    fn report(added: u64) -> Report {
        Report {
            files: added + 1,
            added,
            skipped: 1,
            ..Report::default()
        }
    }

    /// Files chosen one by one are their folder's import, on a card too.
    #[test]
    fn a_file_source_is_imported_from_its_folder() {
        let volume = VolumeId("uuid:card".into());
        let file = PathBuf::from("/media/CARD/DCIM/100HELIO/IMG_0001.NEF");
        let folder = PathBuf::from("/media/CARD/DCIM");
        let r = Record {
            sources: vec![file.clone(), folder.clone()],
            places: BTreeMap::from([(
                file.clone(),
                Place {
                    volume: volume.clone(),
                    rel_path: "DCIM/100HELIO/IMG_0001.NEF".into(),
                },
            )]),
            ..Record::default()
        };
        let (from, place) = r.folder_of(&file);
        assert_eq!(from, PathBuf::from("/media/CARD/DCIM/100HELIO"));
        assert_eq!(
            place,
            Some(Place {
                volume,
                rel_path: "DCIM/100HELIO".into()
            })
        );
        assert_eq!(r.folder_of(&folder), (folder, None));
    }

    /// A card's files handed one by one are its import: named by the
    /// card, a RAW+JPEG pair counted once, whether its photos were kept
    /// or a listing left them out.
    #[test]
    fn a_card_handed_file_by_file_is_named_by_the_card_and_counts_its_photos() {
        let dcim = PathBuf::from("/tmp/journey/card/DCIM/100HELIO");
        let names = [
            "IMG_0001.JPG",
            "IMG_0001.NEF",
            "IMG_0002.JPG",
            "IMG_0002.PEF",
            "IMG_0003.RW2",
            "IMG_0004.JPG",
        ];
        let mut r = Record {
            sources: names.iter().map(|n| dcim.join(n)).collect(),
            counts: Counts {
                files: 6,
                added: 6,
                paired: 2,
                ..Counts::default()
            },
            images: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            ..Record::default()
        };
        assert_eq!(r.picked(), vec![PathBuf::from("/tmp/journey/card")]);
        assert_eq!(r.source_label(), "card");
        assert_eq!(r.photos(), 4);
        r.images.clear();
        assert_eq!(r.photos(), 4, "the counts, each pair's JPEG taken off");

        // A folder picked is named as given, even inside a DCIM; two
        // places picked say how many more.
        let r = Record {
            sources: vec![dcim.clone(), "/photos/b/x.jpg".into()],
            ..Record::default()
        };
        assert_eq!(r.source_label(), "100HELIO (+1)");
        // A record written before pairs were counted keeps its count.
        let old: Record =
            serde_json::from_value(json!({ "counts": { "added": 3, "located": 1 } })).unwrap();
        assert_eq!(old.photos(), 4);
    }

    #[test]
    fn an_import_is_recorded_with_its_choices_and_runs_again_with_them() {
        let vault = Vault::new(MemoryStore::default());
        let options = Options {
            placement: Placement::Copy {
                into: Some("/photos".into()),
            },
            rename: Some(Pattern::parse("{date}-{seq:3}").unwrap()),
            layout: Layout::Month,
            duplicates: Duplicates::Keep,
            origin: Some("agent:tester".into()),
            ..Options::default()
        };
        let card = PathBuf::from("/media/EOS_DIGITAL");
        let r = record(
            &vault,
            std::slice::from_ref(&card),
            &options,
            1000,
            Ok(&report(3)),
        )
        .unwrap();
        let listed = list(&vault, None).unwrap();
        assert_eq!(listed, std::slice::from_ref(&r));
        assert_eq!(r.origin, "agent:tester");
        assert_eq!(
            (r.counts.added, r.counts.skipped, r.counts.files),
            (3, 1, 4)
        );
        assert_eq!(r.source_label(), "EOS_DIGITAL");
        let params = again(&vault, &r.id).unwrap();
        assert_eq!(params["paths"], json!([card]));
        assert_eq!(params["copy"], true);
        assert_eq!(params["into"], "/photos");
        assert_eq!(params["rename"], "{date}-{seq:3}");
        assert_eq!(params["layout"], "month");
        assert_eq!(params["duplicates"], "keep");
        // The params make the same choices again.
        let rename = Pattern::parse(params["rename"].as_str().unwrap()).unwrap();
        assert_eq!(Some(rename), options.rename);
    }

    #[test]
    fn an_import_from_a_connector_is_recorded_with_its_source_and_runs_again_from_the_window() {
        let vault = Vault::new(MemoryStore::default());
        let options = Options {
            // Asked to reference: a fetched item is a copy all the same.
            placement: Placement::Reference,
            origin: Some("user".into()),
            ..Options::default()
        };
        let source = SourceRef {
            connector: "google-photos".into(),
            id: "me@example.org".into(),
            label: "Google Photos (me)".into(),
            root: None,
            capacity: None,
            camera: None,
        };
        let r = record_remote(&vault, &source, &options, 1000, Ok(&report(2))).unwrap();
        assert_eq!(list(&vault, None).unwrap(), std::slice::from_ref(&r));
        assert_eq!(
            r.remote,
            Some(Remote {
                connector: "google-photos".into(),
                id: "me@example.org".into(),
                label: "Google Photos (me)".into(),
            })
        );
        assert!(r.sources.is_empty());
        assert_eq!((r.origin.as_str(), r.counts.added), ("user", 2));
        assert_eq!(r.choices["copy"], true);
        assert_eq!(r.source_label(), "Google Photos (me)");
        let refused = again(&vault, &r.id).unwrap_err();
        assert!(refused.contains("import window"), "{refused}");
        // One that could not start says why.
        let failed = record_remote(&vault, &source, &options, 1001, Err("offline")).unwrap();
        assert_eq!(failed.error.as_deref(), Some("offline"));
    }

    #[test]
    fn the_history_is_newest_first_and_bounded() {
        let vault = Vault::new(MemoryStore::default());
        let options = Options::default();
        for when in 0..(KEPT as u64 + 5) {
            record(&vault, &["/a".into()], &options, when, Ok(&report(1))).unwrap();
        }
        let listed = list(&vault, None).unwrap();
        assert_eq!(listed.len(), KEPT);
        assert_eq!(listed[0].when, KEPT as u64 + 4, "newest first");
        assert_eq!(listed[KEPT - 1].when, 5, "the oldest dropped");
        assert_eq!(list(&vault, Some(2)).unwrap().len(), 2);
    }

    #[test]
    fn a_failed_import_is_recorded_and_an_importers_is_not_run_again() {
        let vault = Vault::new(MemoryStore::default());
        let failed = record(
            &vault,
            &["/gone".into()],
            &Options::default(),
            10,
            Err("/gone: not found"),
        )
        .unwrap();
        assert_eq!(failed.error.as_deref(), Some("/gone: not found"));
        assert!(
            again(&vault, &failed.id).is_ok(),
            "a failed import is tried again"
        );
        let options = Options {
            listed: Some(Listed {
                by: "lightroom".into(),
                files: std::collections::BTreeMap::default(),
                synonyms: std::collections::BTreeMap::default(),
            }),
            ..Options::default()
        };
        let through = record(&vault, &["/x.jpg".into()], &options, 11, Ok(&report(1))).unwrap();
        assert!(through.sources.is_empty());
        assert!(
            again(&vault, &through.id)
                .unwrap_err()
                .contains("lightroom")
        );
        assert!(again(&vault, "nope").is_err());
    }
}
