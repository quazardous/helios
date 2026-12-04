//! The importer protocol (see `docs/extensions.md`, "Importers"): a
//! plugin lists what a source holds (`importer.scan`), Helios checks the
//! answer here and imports the files itself, so a plugin never writes the
//! library.
//!
//! - [`check_source`]: the file or folder the user picked, held to what
//!   the importer declares, before the plugin starts;
//! - [`checked`]: the plugin's answer, each image's path resolved and
//!   held to the source, its metadata to the library's fields; what does
//!   not hold is refused or dropped, and said;
//! - [`Pages`]: the same, page by page, for an importer of interface
//!   version 2, whose scan streams its images (`importer/page`).
//!
//! Version 2 also lets an image carry its edits (`edits`): each a
//! darktable duplicate's edit, as a history (the shape of
//! `helios_xmp::Sidecar::from_history`) or as the path of its `.xmp`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value as Json;

use crate::manifest::{ImporterDecl, SourceKind};

/// The colour labels an image may carry.
pub const LABELS: &[&str] = &["red", "yellow", "green", "blue", "purple"];

/// An error code a plugin answers when the source is not one it reads
/// (the message is shown to the user).
pub const NOT_A_SOURCE: i64 = -32001;

/// The code of a request cancelled (LSP's `RequestCancelled`).
pub const CANCELLED: i64 = -32800;

/// One image the plugin found, checked.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Found {
    /// Absolute, symbolic links resolved.
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where it was taken, as the source knows it; the library checks
    /// the ranges and writes it only where the image has no position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gps: Option<Gps>,
    /// Interface version 2: the image's edits, each an object with its
    /// darktable duplicate `version`, `from` (`library` or `xmp`), `why`
    /// it was chosen, and either a `history` or the `xmp` path.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Json>,
}

/// A position an importer gives: latitude and longitude in decimal
/// degrees (north and east positive), the altitude in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Gps {
    pub lat: f64,
    pub lon: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<f64>,
}

/// The size of a page a host asks an importer of interface version 2
/// for.
pub const PAGE_SIZE: usize = 500;

/// A path of the answer left out, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub path: String,
    pub why: String,
}

/// What a scan found, checked.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Scan {
    pub plugin: String,
    pub importer: String,
    /// The source, as picked (absolute, links resolved).
    pub source: PathBuf,
    pub images: Vec<Found>,
    pub refused: Vec<Refused>,
    /// The plugin's own warnings, then the values dropped.
    pub warnings: Vec<String>,
    /// The other names of the keywords the images carry, by keyword
    /// path (`synonyms` in the final answer); a keyword no image found
    /// carries is left out.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub synonyms: BTreeMap<String, Vec<String>>,
}

/// The picked source, absolute, when it is what the importer reads: a
/// folder holding what it must, or a file whose name it accepts.
pub fn check_source(decl: &ImporterDecl, source: &Path) -> Result<PathBuf, String> {
    let path = real_path(source).map_err(|e| format!("{}: {e}", source.display()))?;
    match decl.source {
        SourceKind::Folder => {
            if !path.is_dir() {
                return Err(format!("{} is not a folder", path.display()));
            }
            let missing: Vec<&str> = decl
                .holds
                .iter()
                .filter(|h| !path.join(h).exists())
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "{} holds no {}: not a folder this importer reads",
                    path.display(),
                    missing.join(", ")
                ));
            }
        }
        SourceKind::File => {
            if !path.is_file() {
                return Err(format!("{} is not a file", path.display()));
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !decl.accepts(name) {
                return Err(format!(
                    "{name}: not a file this importer reads ({})",
                    decl.patterns.join(", ")
                ));
            }
        }
    }
    Ok(path)
}

/// `path` resolved through its links (`canonicalize`), written the way
/// the rest of Helios writes paths: on Windows, without the `\\?\`
/// prefix `canonicalize` adds, so the same file has one path in the vault.
/// Public so tests can build the path a scan records.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    let real = path.canonicalize()?;
    if cfg!(windows)
        && let Some(plain) = real.to_str().and_then(without_verbatim)
    {
        return Ok(PathBuf::from(plain));
    }
    Ok(real)
}

/// A Windows path without its verbatim prefix, when it has one that a
/// plain path can say: `\\?\C:\x` is `C:\x`, `\\?\UNC\server\share\x` is
/// `\\server\share\x`.
fn without_verbatim(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    let b = rest.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        .then(|| rest.to_string())
}

/// The folder relative paths are read from, and what the images of an
/// importer that is not a catalogue must lie under: the source, or the
/// folder of a source file.
fn base(decl: &ImporterDecl, source: &Path) -> PathBuf {
    match decl.source {
        SourceKind::Folder => source.to_path_buf(),
        SourceKind::File => source.parent().unwrap_or(source).to_path_buf(),
    }
}

/// Checks a scan's answer: `images` (each a `path`, absolute or relative
/// to the source's folder, with optional `rating`, `rejected`, `labels`,
/// `tags`, `title`, `description`, `gps` (`{lat, lon, alt}`); other keys
/// ignored), `warnings` and `synonyms` (see [`Scan::synonyms`]).
/// An image is refused when its path is missing, not a plain file, not
/// an image (`is_image`), outside the source (unless the importer reads a
/// catalogue, `anywhere`) or listed twice; a value that does not fit its
/// field is dropped with a warning, the image kept.
pub fn checked(
    answer: &Json,
    decl: &ImporterDecl,
    source: &Path,
    is_image: &dyn Fn(&Path) -> bool,
) -> Result<Scan, String> {
    let list = answer
        .get("images")
        .and_then(Json::as_array)
        .ok_or("the scan's answer has no `images` list")?;
    let mut pages = Pages::new(decl, source);
    pages.page(list, is_image);
    pages.finish(answer)
}

/// A scan's answer checked as it comes, page by page (interface
/// version 2): an image listed twice is refused across pages too.
pub struct Pages {
    scan: Scan,
    base: PathBuf,
    anywhere: bool,
    seen: BTreeSet<PathBuf>,
    /// Pages received.
    pub received: u64,
}

impl Pages {
    pub fn new(decl: &ImporterDecl, source: &Path) -> Pages {
        Pages {
            scan: Scan {
                importer: decl.id.clone(),
                source: source.to_path_buf(),
                ..Scan::default()
            },
            base: base(decl, source),
            anywhere: decl.anywhere,
            seen: BTreeSet::new(),
            received: 0,
        }
    }

    /// Checks one page's images.
    pub fn page(&mut self, list: &[Json], is_image: &dyn Fn(&Path) -> bool) {
        self.received += 1;
        let scan = &mut self.scan;
        for item in list {
            let given = item.get("path").and_then(Json::as_str).unwrap_or_default();
            let refuse = |why: &str| Refused {
                path: given.into(),
                why: why.into(),
            };
            if given.is_empty() {
                scan.refused.push(refuse("no path"));
                continue;
            }
            let path = match real_path(&self.base.join(given)) {
                Ok(p) => p,
                Err(e) => {
                    scan.refused.push(refuse(&e.to_string()));
                    continue;
                }
            };
            if !path.is_file() {
                scan.refused.push(refuse("not a plain file"));
            } else if !self.anywhere && !path.starts_with(&self.base) {
                scan.refused.push(refuse("outside the source"));
            } else if !is_image(&path) {
                scan.refused.push(refuse("not an image file"));
            } else if !self.seen.insert(path.clone()) {
                scan.refused.push(refuse("listed twice"));
            } else {
                let found = fields(item, path, &mut scan.warnings);
                scan.images.push(found);
            }
        }
    }

    /// Images accepted so far.
    pub fn images(&self) -> usize {
        self.scan.images.len()
    }

    /// The scan, once the final answer came: its `warnings` first.
    pub fn finish(mut self, answer: &Json) -> Result<Scan, String> {
        if let Some(w) = answer.get("warnings").and_then(Json::as_array) {
            let mut warnings: Vec<String> = w
                .iter()
                .filter_map(Json::as_str)
                .map(String::from)
                .collect();
            warnings.append(&mut self.scan.warnings);
            self.scan.warnings = warnings;
        }
        self.synonyms(answer.get("synonyms"));
        Ok(self.scan)
    }

    /// The final answer's `synonyms` (an object, each keyword path to a
    /// list of names), held to the keywords the images carry; a value
    /// that is not a name is dropped and said.
    fn synonyms(&mut self, given: Option<&Json>) {
        let scan = &mut self.scan;
        let Some(given) = given.filter(|g| !g.is_null()) else {
            return;
        };
        let Some(given) = given.as_object() else {
            scan.warnings.push(format!(
                "synonyms {given} dropped (an object, keyword to names)"
            ));
            return;
        };
        let carried: BTreeSet<&str> = scan
            .images
            .iter()
            .flat_map(|i| i.tags.iter().map(String::as_str))
            .collect();
        for (keyword, names) in given {
            if !carried.contains(keyword.as_str()) {
                continue;
            }
            let mut kept = Vec::new();
            for v in names.as_array().map(Vec::as_slice).unwrap_or_default() {
                match v.as_str().map(str::trim) {
                    Some(n) if !n.is_empty() => kept.push(n.to_string()),
                    _ => scan
                        .warnings
                        .push(format!("{keyword}: synonym {v} dropped")),
                }
            }
            if !names.is_array() {
                scan.warnings
                    .push(format!("{keyword}: synonyms {names} dropped (a list)"));
            }
            if !kept.is_empty() {
                scan.synonyms.insert(keyword.clone(), kept);
            }
        }
    }
}

/// An image's values, each held to its field; what does not fit is
/// dropped and said in `warnings`.
fn fields(item: &Json, path: PathBuf, warnings: &mut Vec<String>) -> Found {
    let mut found = Found {
        path,
        ..Found::default()
    };
    let at = found.path.display().to_string();
    let mut dropped = |what: &str, v: &Json| warnings.push(format!("{at}: {what} {v} dropped"));
    match item.get("rating") {
        None | Some(Json::Null) => {}
        Some(v) => match v.as_u64().filter(|r| *r <= 5) {
            Some(r) => found.rating = Some(r as u8),
            None => dropped("rating (0 to 5)", v),
        },
    }
    match item.get("rejected") {
        None | Some(Json::Null) => {}
        Some(Json::Bool(b)) => found.rejected = Some(*b),
        Some(v) => dropped("rejected (true or false)", v),
    }
    for (key, out) in [
        ("title", &mut found.title),
        ("description", &mut found.description),
    ] {
        match item.get(key) {
            Some(Json::String(s)) if !s.trim().is_empty() => *out = Some(s.clone()),
            None | Some(Json::Null | Json::String(_)) => {}
            Some(v) => dropped(key, v),
        }
    }
    match item.get("gps") {
        None | Some(Json::Null) => {}
        Some(v) => {
            let n = |k: &str| v.get(k).and_then(Json::as_f64).filter(|x| x.is_finite());
            match (n("lat"), n("lon")) {
                (Some(lat), Some(lon)) => {
                    found.gps = Some(Gps {
                        lat,
                        lon,
                        alt: n("alt"),
                    });
                }
                _ => dropped("gps (`lat` and `lon` numbers)", v),
            }
        }
    }
    let names = |key: &str| -> Vec<Json> {
        match item.get(key) {
            None | Some(Json::Null) => Vec::new(),
            Some(Json::Array(a)) => a.clone(),
            Some(v) => vec![v.clone()],
        }
    };
    for v in names("labels") {
        match v.as_str().map(str::to_lowercase) {
            Some(l) if LABELS.contains(&l.as_str()) => {
                if !found.labels.contains(&l) {
                    found.labels.push(l);
                }
            }
            _ => dropped("label", &v),
        }
    }
    for v in names("edits") {
        let version_ok = v.get("version").and_then(Json::as_u64).is_some();
        let history = v.get("history").is_some_and(Json::is_object);
        let xmp = v
            .get("xmp")
            .and_then(Json::as_str)
            .is_some_and(|x| Path::new(x).is_absolute());
        if version_ok && (history || xmp) {
            found.edits.push(v);
        } else {
            dropped(
                "edit (a `version`, and a `history` or an absolute `xmp` path)",
                &v,
            );
        }
    }
    for v in names("tags") {
        match v.as_str().map(str::trim) {
            Some(t) if !t.is_empty() => {
                if !found.tags.iter().any(|x| x == t) {
                    found.tags.push(t.into());
                }
            }
            _ => dropped("tag", &v),
        }
    }
    found
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_windows_verbatim_path_is_written_plain() {
        assert_eq!(
            without_verbatim(r"\\?\C:\Users\ann\a.jpg").as_deref(),
            Some(r"C:\Users\ann\a.jpg")
        );
        assert_eq!(
            without_verbatim(r"\\?\UNC\nas\photos\a.jpg").as_deref(),
            Some(r"\\nas\photos\a.jpg")
        );
        assert_eq!(without_verbatim(r"\\?\Volume{1234}\a.jpg"), None);
        assert_eq!(without_verbatim(r"C:\a.jpg"), None);
    }
    use serde_json::json;

    fn decl(source: SourceKind, anywhere: bool) -> ImporterDecl {
        ImporterDecl {
            id: "t".into(),
            label: "T".into(),
            source,
            patterns: Vec::new(),
            holds: Vec::new(),
            anywhere,
        }
    }

    fn jpeg(p: &Path) -> bool {
        p.extension().is_some_and(|e| e == "jpg")
    }

    #[test]
    fn an_answer_is_held_to_the_source_and_the_fields() {
        let root = std::env::temp_dir().join(format!("helios-importer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        for f in ["a.jpg", "sub/b.jpg", "notes.txt"] {
            std::fs::write(src.join(f), f).unwrap();
        }
        std::fs::write(root.join("outside.jpg"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("outside.jpg"), src.join("link.jpg")).unwrap();
        let src = src.canonicalize().unwrap();
        let answer = json!({
            "images": [
                {"path": "a.jpg", "rating": 4, "labels": ["Red", "teal"], "tags": [" trip ", ""], "extra": 1},
                {"path": src.join("sub/b.jpg"), "rating": 9, "rejected": true, "title": "B"},
                {"path": "a.jpg"},
                {"path": "notes.txt"},
                {"path": "missing.jpg"},
                {"path": "link.jpg"},
                {"path": "../outside.jpg"},
                {"rating": 1},
            ],
            "warnings": ["one sidecar unreadable"],
        });
        let scan = checked(&answer, &decl(SourceKind::Folder, false), &src, &jpeg).unwrap();
        assert_eq!(scan.images.len(), 2, "{scan:?}");
        let a = &scan.images[0];
        assert_eq!(
            (a.rating, &a.labels, &a.tags),
            (Some(4), &vec!["red".to_string()], &vec!["trip".to_string()])
        );
        let b = &scan.images[1];
        assert_eq!(
            (b.rating, b.rejected, b.title.as_deref()),
            (None, Some(true), Some("B"))
        );
        let why: Vec<&str> = scan.refused.iter().map(|r| r.why.as_str()).collect();
        assert_eq!(why.len(), 6, "{why:?}");
        assert!(why.contains(&"listed twice"), "{why:?}");
        assert!(why.contains(&"not an image file"), "{why:?}");
        assert_eq!(
            why.iter().filter(|w| **w == "outside the source").count(),
            2
        );
        assert!(why.contains(&"no path"), "{why:?}");
        assert_eq!(scan.warnings[0], "one sidecar unreadable");
        assert_eq!(scan.warnings.len(), 4, "{:?}", scan.warnings);
        // A catalogue names images anywhere.
        let scan = checked(&answer, &decl(SourceKind::Folder, true), &src, &jpeg).unwrap();
        assert_eq!(scan.images.len(), 3, "{scan:?}");
        assert!(checked(&json!({}), &decl(SourceKind::Folder, false), &src, &jpeg).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn synonyms_are_kept_for_the_keywords_the_images_carry() {
        let root = std::env::temp_dir().join(format!("helios-importer-syn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), "a").unwrap();
        let src = root.canonicalize().unwrap();
        let answer = json!({
            "images": [{"path": "a.jpg", "tags": ["Animals|Dog"]}],
            "synonyms": {
                "Animals|Dog": [" hound ", 3, ""],
                "Places|Lyon": ["Lugdunum"],
            },
        });
        let scan = checked(&answer, &decl(SourceKind::Folder, false), &src, &jpeg).unwrap();
        assert_eq!(
            scan.synonyms,
            [("Animals|Dog".to_string(), vec!["hound".to_string()])].into(),
            "trimmed, and only for a keyword an image carries"
        );
        assert_eq!(scan.warnings.len(), 2, "{:?}", scan.warnings);
        let bad = json!({"images": [{"path": "a.jpg"}], "synonyms": ["hound"]});
        let scan = checked(&bad, &decl(SourceKind::Folder, false), &src, &jpeg).unwrap();
        assert!(scan.synonyms.is_empty());
        assert_eq!(scan.warnings.len(), 1, "{:?}", scan.warnings);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_source_is_what_the_importer_reads() {
        let root = std::env::temp_dir().join(format!("helios-importer-src-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("library.db"), "").unwrap();
        let mut folder = decl(SourceKind::Folder, true);
        folder.holds = vec!["library.db".into()];
        assert!(check_source(&folder, &root).is_ok());
        folder.holds.push("data.db".into());
        let e = check_source(&folder, &root).unwrap_err();
        assert!(e.contains("data.db"), "{e}");
        assert!(check_source(&folder, &root.join("library.db")).is_err());
        let mut file = decl(SourceKind::File, true);
        file.patterns = vec!["*.db".into()];
        assert!(check_source(&file, &root.join("library.db")).is_ok());
        file.patterns = vec!["*.lrcat".into()];
        assert!(check_source(&file, &root.join("library.db")).is_err());
        assert!(check_source(&file, &root.join("nothing")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
