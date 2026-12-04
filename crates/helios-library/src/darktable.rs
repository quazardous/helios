//! darktable's sidecars kept in a vault: each photo's base sidecar and its
//! duplicates (`IMG_0001_01.CR2.xmp`...) become versions of the one image,
//! side by side, and sidecars whose image is missing are kept in the vault
//! as they are, with their import report ([`ORPHANS`]).
//!
//! A darktable duplicate is an edit variant of the same file, which is what
//! a Helios version is: each sidecar becomes a first edit of the image
//! (no parents), so the image has one head per sidecar, none merged into
//! another. The edit records darktable's version number
//! (`darktable.duplicate`): two duplicates with the same history stay two
//! versions, and importing the same sidecar again changes nothing. Only the
//! base sidecar gives the image its rating.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use helios_vault::ImageId;
use helios_xmp::drawn::Frame;
use helios_xmp::files::{Matched, Orphan, SidecarFile};
use serde_json::{Value, json};

/// Who imported a sidecar: the origin of its version and the author of
/// its rating in the audit trail.
pub const IMPORT_XMP: &str = "import:xmp";

/// The library documents (`library/darktable-orphans`) keeping the
/// sidecars whose image is missing, one per sidecar, by its path: its
/// `path`, the `image` it is for and its `version`, its whole text
/// (`sidecar`), what an import makes of it (`import`, the report; `error`
/// when it cannot be read as a sidecar) and when it was kept (`kept_at`).
/// Nothing a user had is lost when the image is not there.
pub const ORPHANS: &str = "darktable-orphans";

/// Reads and imports a sidecar's text once, for the network and the vault.
/// Without its image, an item with a drawn mask is not applied: see
/// [`read_sidecar_for`].
pub fn read_sidecar(xml: &str) -> Result<(helios_xmp::Sidecar, helios_xmp::Imported), String> {
    helios_xmp::import_text(xml, &helios_xmp::Layouts::built_in())
}

/// [`read_sidecar`] for the sidecar of `image`: its drawn masks are placed
/// on the image (see [`import_for`]).
pub fn read_sidecar_for(
    xml: &str,
    image: &Path,
) -> Result<(helios_xmp::Sidecar, helios_xmp::Imported), String> {
    let sidecar = helios_xmp::Sidecar::parse(xml)?;
    let mut imported = import_for(&sidecar, image);
    imported.darktable["sidecar"] = Value::String(xml.to_string());
    Ok((sidecar, imported))
}

/// Imports a darktable edit of `image`, its drawn masks placed where
/// darktable draws them: on the raw's sensor, turned as darktable turns
/// the image (its `flip`, by default the EXIF orientation, see
/// [`helios_xmp::Sidecar::orientation`]); on a picture (JPEG, PNG,
/// TIFF), on its pixels as stored, turned the same way by its EXIF tag.
/// The image's geometry is read only when the edit has drawn masks; for
/// an image that cannot be read, the masked items are not applied, as
/// without the image.
pub fn import_for(sidecar: &helios_xmp::Sidecar, image: &Path) -> helios_xmp::Imported {
    let frame = if sidecar.masks.is_empty() {
        None
    } else {
        frame(sidecar, image)
    };
    helios_xmp::import_with(sidecar, &helios_xmp::Layouts::built_in(), frame.as_ref())
}

/// Where `sidecar`'s drawn masks land on `image`, a raw or a picture.
fn frame(sidecar: &helios_xmp::Sidecar, image: &Path) -> Option<Frame> {
    if helios_load::Kind::of(image) == helios_load::Kind::Picture {
        let (width, height, tag) = match helios_load::picture_geometry(image) {
            Ok(found) => found?,
            Err(e) => {
                log::warn!("darktable masks not placed: {e}");
                return None;
            }
        };
        let exif = helios_xmp::drawn::exif_orientation(i64::from(tag));
        return Some(
            Frame::new(f64::from(width), f64::from(height)).oriented(sidecar.orientation(exif)),
        );
    }
    let (sensor, tag) = match helios_load::sensor(image) {
        Ok(found) => found?,
        Err(e) => {
            log::warn!("darktable masks not placed: {e}");
            return None;
        }
    };
    let exif = helios_xmp::drawn::exif_orientation(i64::from(tag));
    Some(
        Frame {
            width: f64::from(sensor.width),
            height: f64::from(sensor.height),
            x0: f64::from(sensor.crop_x),
            y0: f64::from(sensor.crop_y),
            orientation: 0,
        }
        .oriented(sidecar.orientation(exif)),
    )
}

/// The label of a sidecar's version: darktable's duplicate number and the
/// name darktable shows for it, if any.
fn label(version: u32, name: Option<&str>) -> String {
    let duplicate = if version > 0 {
        format!(" duplicate {version:02}")
    } else {
        String::new()
    };
    match name.filter(|n| !n.is_empty()) {
        Some(name) => format!("{IMPORT_XMP}{duplicate} ({name})"),
        None => format!("{IMPORT_XMP}{duplicate}"),
    }
}

/// Keeps a darktable sidecar's import in a vault: the image file, its edit
/// as a version with origin `import:xmp` (the network
/// [`helios_xmp::Imported::edit`] describes, with the import report under
/// `import` and the darktable edit, items not applied included, under
/// `darktable`), darktable's duplicate number `version` (0 for the base
/// sidecar), and, for the image's `base` sidecar only, its rating, only
/// when the vault has none: a sidecar never overwrites a rating chosen
/// here (darktable's `-1` is a reject), and its position (`exif:GPS…`),
/// only where the image has none and only in range
/// ([`helios_vault::capture::Position::checked`]): an edit is never
/// overwritten. The version is a first edit, so
/// importing the same sidecar again keeps one version; an image already
/// edited gets another head, its edit untouched.
pub fn keep_sidecar<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    image: &Path,
    version: u32,
    base: bool,
    sidecar: &helios_xmp::Sidecar,
    imported: &helios_xmp::Imported,
    now: u64,
) -> Result<Value, String> {
    let id = vault.import_file(image, now)?;
    keep_sidecar_of(vault, id, version, base, sidecar, imported, now)
}

/// [`keep_sidecar`] for an image the vault already has, by its id.
pub fn keep_sidecar_of<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    id: ImageId,
    version: u32,
    base: bool,
    sidecar: &helios_xmp::Sidecar,
    imported: &helios_xmp::Imported,
    now: u64,
) -> Result<Value, String> {
    use helios_vault::fields::{Command, Op, RATING, REJECTED};
    let mut edit = imported.edit();
    edit["import"] = json!(imported.report);
    // Duplicates with the same history stay apart.
    edit["darktable"]["duplicate"] = json!(version);
    let kept = helios_vault::Version::new(id, Vec::new(), edit, IMPORT_XMP, now)
        .labelled(&label(version, sidecar.version_name.as_deref()));
    let added = vault.add_version(&kept)?;
    let rating = match sidecar.rating {
        _ if !base => None,
        Some(-1) => Some(Command::with(id, REJECTED, Op::SetIfAbsent(json!(true)))),
        Some(stars @ 0..=5) => Some(Command::with(id, RATING, Op::SetIfAbsent(json!(stars)))),
        _ => None,
    };
    let rating_set = match rating {
        Some(command) => vault.apply(&[command], IMPORT_XMP, None, now)?.changed > 0,
        None => false,
    };
    let position = sidecar
        .gps
        .filter(|_| base)
        .and_then(|g| helios_vault::capture::Position::checked(g.lat, g.lon, g.alt));
    let gps_set = match position {
        Some(gps) => vault.set_positions(&[(id, gps)])? > 0,
        None => false,
    };
    Ok(json!({
        "image": id.hex(),
        "version": kept.id.hex(),
        "label": kept.label,
        "added": added,
        "rating": sidecar.rating,
        "rating_set": rating_set,
        "gps_set": gps_set,
    }))
}

/// Folder listings, read once per folder, then matched (see
/// [`helios_xmp::files`]).
#[derive(Default)]
pub struct Listings(BTreeMap<PathBuf, Matched>);

impl Listings {
    /// The folder of `image`, matched.
    pub fn folder(&mut self, dir: &Path) -> Result<&Matched, String> {
        if !self.0.contains_key(dir) {
            let matched = helios_xmp::files::scan(dir)?;
            self.0.insert(dir.to_path_buf(), matched);
        }
        Ok(&self.0[dir])
    }

    /// The sidecars of an image file: its base first, then its duplicates.
    pub fn sidecars(&mut self, image: &Path) -> Result<Vec<SidecarFile>, String> {
        let dir = image
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = image
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("{}: not a file name", image.display()))?;
        Ok(self
            .folder(dir)?
            .images
            .get(name)
            .cloned()
            .unwrap_or_default())
    }
}

/// Reads, imports and keeps one sidecar file of `image`; the JSON says
/// what was kept, or the error. `warn` gets the import's summary once.
pub fn keep_file<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    image: &Path,
    file: &SidecarFile,
    base: bool,
    now: u64,
    warn: &mut impl FnMut(&Path, &str),
) -> Value {
    keep_file_by(vault, image, file, base, now, warn, || {
        vault.import_file(image, now)
    })
}

/// [`keep_file`] for an image the vault already has, by its id: what an
/// import does with each sidecar of a file it brought in.
pub fn keep_file_of<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    id: ImageId,
    image: &Path,
    file: &SidecarFile,
    base: bool,
    now: u64,
    warn: &mut impl FnMut(&Path, &str),
) -> Value {
    keep_file_by(vault, image, file, base, now, warn, || Ok(id))
}

/// Reads and imports a sidecar file of the image file `path`, then keeps
/// it as a version of the image `image` gives.
fn keep_file_by<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    path: &Path,
    file: &SidecarFile,
    base: bool,
    now: u64,
    warn: &mut impl FnMut(&Path, &str),
    image: impl FnOnce() -> Result<ImageId, String>,
) -> Value {
    let mut out = json!({ "path": file.path, "version": file.version, "exact": file.exact });
    let kept = std::fs::read_to_string(&file.path)
        .map_err(|e| format!("cannot read {}: {e}", file.path.display()))
        .and_then(|xml| {
            let (sidecar, imported) = read_sidecar_for(&xml, path)?;
            if let Some(warning) = imported.report.summary() {
                warn(&file.path, &warning.english);
                out["warning"] = json!(warning.english);
                out["warning_message"] = json!(warning);
            }
            let id = image()?;
            keep_sidecar_of(vault, id, file.version, base, &sidecar, &imported, now)
        });
    match kept {
        Ok(vault) => out["vault"] = vault,
        Err(e) => out["error"] = json!(e),
    }
    out
}

/// Keeps a sidecar whose image is missing in the vault's [`ORPHANS`]
/// documents; the JSON says whether it was `added` (false when the vault
/// already has the same text for that path), or the error. A sidecar
/// that cannot be read as one is kept too, with the `error`.
pub fn keep_orphan<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    orphan: &Orphan,
    now: u64,
) -> Value {
    let mut out = json!({
        "orphan": orphan.path,
        "image": orphan.image,
        "version": orphan.version,
    });
    let kept = std::fs::read_to_string(&orphan.path)
        .map_err(|e| format!("cannot read {}: {e}", orphan.path.display()))
        .and_then(|xml| {
            let key = orphan.path.to_string_lossy();
            let known = vault.library_document(ORPHANS, &key)?;
            if known.is_some_and(|k| k["sidecar"] == xml.as_str()) {
                return Ok(false);
            }
            let mut doc = json!({
                "path": orphan.path,
                "image": orphan.image,
                "version": orphan.version,
                "kept_at": now,
            });
            match read_sidecar(&xml) {
                Ok((_, imported)) => doc["import"] = json!(imported.report),
                Err(e) => doc["error"] = json!(e),
            }
            doc["sidecar"] = json!(xml);
            vault.set_library_document(ORPHANS, &key, Some(&doc))?;
            Ok(true)
        });
    match kept {
        Ok(added) => out["added"] = json!(added),
        Err(e) => out["error"] = json!(e),
    }
    out
}

/// Imports darktable sidecars into a vault: each path is a folder (its
/// files, not its subfolders) or an image file. Every image file is
/// imported, with a version per sidecar; one JSON line per image goes to
/// `emit` (`image`, `sidecars`, each with its `version` and what was kept
/// or the error), then one per sidecar whose image is missing, kept in
/// the vault (see [`keep_orphan`]): `orphan`, the `image` it is for, its
/// `version`, and `added` or the `error`. Returns whether every sidecar
/// was kept.
pub fn import<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    paths: &[PathBuf],
    now: u64,
    emit: &mut impl FnMut(&Value),
    warn: &mut impl FnMut(&Path, &str),
) -> Result<bool, String> {
    let mut listings = Listings::default();
    let mut all_kept = true;
    for path in paths {
        let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (dir, only) = if path.is_dir() {
            (path.clone(), None)
        } else {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| format!("{}: not a file name", path.display()))?
                .to_string();
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            (dir, Some(name))
        };
        let matched = listings.folder(&dir)?.clone();
        if let Some(only) = &only
            && !matched.images.contains_key(only)
        {
            return Err(format!("{}: no such file", path.display()));
        }
        for (name, files) in &matched.images {
            if only.as_ref().is_some_and(|o| o != name) || !is_image(name) {
                continue;
            }
            let image = dir.join(name);
            let id = vault.import_file(&image, now)?;
            let sidecars: Vec<Value> = files
                .iter()
                .enumerate()
                .map(|(i, file)| {
                    let base = i == 0 && file.version == 0;
                    keep_file(vault, &image, file, base, now, warn)
                })
                .collect();
            all_kept &= sidecars.iter().all(|s| s["error"].is_null());
            let conflicts: Vec<u32> = matched
                .conflicts()
                .iter()
                .filter(|(i, _)| i == name)
                .map(|(_, v)| *v)
                .collect();
            emit(&json!({
                "image": image,
                "id": id.hex(),
                "sidecars": sidecars,
                "conflicts": conflicts,
            }));
        }
        if only.is_none() {
            for orphan in &matched.orphans {
                let line = keep_orphan(vault, orphan, now);
                all_kept &= line["error"].is_null();
                emit(&line);
            }
        }
    }
    Ok(all_kept)
}

/// A file the vault imports (`helios_vault::IMAGE_EXTENSIONS`).
fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| helios_vault::IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duplicate_is_labelled_by_its_number_and_name() {
        assert_eq!(label(0, None), "import:xmp");
        assert_eq!(label(2, Some("bw")), "import:xmp duplicate 02 (bw)");
        assert_eq!(label(1, Some("")), "import:xmp duplicate 01");
    }
}
