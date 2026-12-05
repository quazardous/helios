//! An image of the library rendered as it is edited: its file through
//! the workspace's network, its head version's edit applied, at the size
//! a view needs. The Compare panel draws a raw from it rather than from
//! the camera's embedded preview, which stays the first paint until the
//! render lands.
//!
//! A render runs on a thread of its own ([`spawn`]), through an engine
//! and its cache; the library keeps each one with the version it shows
//! and drops it when the edit changes.
//!
//! The versions strip (L10) shows a small render of each head of a
//! photo, not only its current one: [`spawn_versions`] renders those on
//! one background thread, one after the other, each kept in the
//! thumbnails' cache under its version's id ([`version_key`]), so a
//! restart reads it again rather than rendering it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use helios_core::{Engine, Image, Region};
use helios_template::Bundle;
use helios_vault::Version;
use helios_vault::edit;
use serde_json::{Value, json};

use crate::persist::Reader;

/// What a render of an image's head version gives back.
#[derive(Clone, Debug)]
pub struct HeadRender {
    /// The image's id (hex).
    pub id: String,
    /// The version rendered (hex); none for an image never edited.
    pub version: Option<String>,
    /// The longest side asked for.
    pub size: u32,
    /// The render, in the working space; or why there is none.
    pub image: Result<Image, String>,
    /// The image's size at full resolution, as rendered (its crop
    /// applied): what Compare counts its 100 % against.
    pub full: Option<[u32; 2]>,
}

/// The scale and region of a render of `extent` whose longest side is at
/// most `size` pixels, never above full resolution.
pub fn plan(extent: Region, size: u32) -> (f64, Region) {
    let long = extent.width.max(extent.height).max(1);
    let scale = (f64::from(size.max(1)) / f64::from(long)).min(1.0);
    let side = |n: u32| ((f64::from(n) * scale).ceil() as u32).max(1);
    let at = |v: i64| (v as f64 * scale).floor() as i64;
    (
        scale,
        Region::new(
            at(extent.x),
            at(extent.y),
            side(extent.width),
            side(extent.height),
        ),
    )
}

/// Renders `image` (its file at `path`) through `bundle`'s network with
/// its head version's edit (`version`, one of its heads by id, else its
/// current one), its longest side at most `size` pixels: the
/// version rendered, the render, and the image's size at full
/// resolution. A raw goes through its sensor data,
/// never its embedded preview (see [`crate::templates::develop_file`]); a
/// part of the edit the network has no place for is left out, as the
/// darkroom does. The head is read through the node (`library.edit.head`,
/// from the reads' cache when it holds it).
pub fn render(
    reader: &Reader,
    engine: &Engine,
    bundle: &Bundle,
    path: &Path,
    image: &str,
    version: Option<&str>,
    size: u32,
) -> Result<(Option<String>, Image, [u32; 2]), String> {
    // The head's develop stages, then the render: one more. Said to the
    // pending renditions, for the pane's loader ([`spawn`]); a version's
    // render (the versions strip) says none.
    let steps = |done, total| {
        if version.is_none() {
            crate::renditions::pending().step(image, done, total + 1);
        }
    };
    let (mut graph, node) = crate::templates::develop_file_stepped(path, bundle, &steps)?;
    let params = match version {
        Some(version) => json!({ "image": image, "version": version }),
        None => json!({ "image": image }),
    };
    let read = reader.read("library.edit.head", params)?;
    let head: Option<Version> = match &read["head"] {
        Value::Null => None,
        row => Some(serde_json::from_value(row.clone()).map_err(|e| e.to_string())?),
    };
    if let Some(head) = &head {
        edit::apply_to_graph(&mut graph, &head.edit)?;
    }
    let extent = graph
        .extent(node)
        .map_err(|e| e.to_string())?
        .ok_or("the image has no extent")?;
    let (scale, region) = plan(extent, size);
    let out = engine
        .render_at(&graph, node, "output", region, scale)
        .map_err(|e| e.to_string())?;
    Ok((head.map(|h| h.id.hex()), out, [extent.width, extent.height]))
}

/// Renders on a thread of its own and hands the result to `send`; an
/// error when no thread could be started. The image's original is
/// pending while it renders ([`crate::renditions`]): Compare draws its
/// loader over the pane meanwhile.
pub fn spawn(
    reader: Reader,
    engine: Arc<Engine>,
    bundle: Bundle,
    path: PathBuf,
    id: String,
    size: u32,
    send: impl FnOnce(HeadRender) + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("helios-head-render".into())
        .spawn(move || {
            let developing = crate::renditions::pending().develop(&id);
            let rendered = render(&reader, &engine, &bundle, &path, &id, None, size);
            // Over before the render is handed over: the pane drawing it
            // then shows no loader.
            drop(developing);
            let (version, image, full) = match rendered {
                Ok((version, image, full)) => (version, Ok(image), Some(full)),
                Err(e) => (None, Err(e), None),
            };
            send(HeadRender {
                id,
                version,
                size,
                image,
                full,
            });
        })
        .map(|_| ())
        .map_err(|e| format!("no thread to render the image: {e}"))
}

/// A small render of one of an image's versions, for the versions
/// strip: sRGB, as the thumbnails' cache keeps it.
#[derive(Clone, Debug)]
pub struct VersionRender {
    /// The image's id (hex).
    pub id: String,
    /// The version rendered (hex).
    pub version: String,
    /// The render; or why there is none.
    pub picture: Result<helios_thumbs::Rgb8, String>,
}

/// What the strip asks rendered: an image, one of its versions, the
/// file it is read from, and the render's longest side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionJob {
    pub id: String,
    pub version: String,
    pub path: PathBuf,
    pub size: u32,
}

/// The thumbnails' cache key of `version`'s render (one of `image`'s
/// versions) through `bundle`'s network: another version, or another
/// network, is another entry.
pub fn version_key(bundle: &Bundle, image: &str, version: &str) -> helios_thumbs::Key {
    let network = serde_json::to_vec(&bundle.template.network).unwrap_or_default();
    helios_thumbs::Key::rendered(image, version, &network)
}

/// An image in the working space as the cache keeps a picture: 8-bit
/// sRGB, three bytes a pixel.
pub fn rgb8(image: &Image) -> helios_thumbs::Rgb8 {
    let picture = crate::library::srgb(image);
    let [w, h] = picture.size;
    helios_thumbs::Rgb8 {
        width: u32::try_from(w).unwrap_or(0),
        height: u32::try_from(h).unwrap_or(0),
        pixels: picture
            .pixels
            .iter()
            .flat_map(|p| [p.r(), p.g(), p.b()])
            .collect(),
    }
}

/// Renders the versions in `jobs` on one background thread, one after
/// the other, and hands each to `send`: read from `cache` when it holds
/// the render, else rendered and kept there. An error when no thread
/// could be started.
pub fn spawn_versions(
    reader: Reader,
    engine: Arc<Engine>,
    bundle: Bundle,
    cache: Option<Arc<helios_thumbs::ThumbCache>>,
    jobs: Vec<VersionJob>,
    send: impl Fn(VersionRender) + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("helios-version-render".into())
        .spawn(move || {
            for job in jobs {
                let key = version_key(&bundle, &job.id, &job.version);
                let kept = cache.as_ref().and_then(|c| c.get(&key, job.size));
                let picture = match kept {
                    Some(picture) => Ok(picture),
                    None => render(
                        &reader,
                        &engine,
                        &bundle,
                        &job.path,
                        &job.id,
                        Some(&job.version),
                        job.size,
                    )
                    .map(|(_, image, _)| {
                        let picture = rgb8(&image);
                        if let Some(cache) = &cache {
                            // A render not kept is made again next time.
                            let _ = cache.put(&key, job.size, &picture);
                        }
                        picture
                    }),
                };
                send(VersionRender {
                    id: job.id,
                    version: job.version,
                    picture,
                });
            }
        })
        .map(|_| ())
        .map_err(|e| format!("no thread to render the versions: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_is_planned_at_the_size_asked_never_above_full_resolution() {
        let (scale, r) = plan(Region::sized(6000, 4000), 1500);
        assert!((scale - 0.25).abs() < 1e-12);
        assert_eq!((r.width, r.height), (1500, 1000));
        let (scale, r) = plan(Region::sized(100, 40), 1500);
        assert!((scale - 1.0).abs() < f64::EPSILON);
        assert_eq!((r.width, r.height), (100, 40));
    }

    #[test]
    fn a_version_render_is_keyed_by_its_version_and_the_network() {
        let bundle = helios_template::workspace::blank();
        let one = version_key(&bundle, "aa", "v1");
        assert_eq!(one, version_key(&bundle, "aa", "v1"), "found again");
        assert_ne!(one, version_key(&bundle, "aa", "v2"), "another version");
        assert_ne!(one, helios_thumbs::Key::preview("aa"), "not the preview");
        let mut other = bundle.clone();
        other.template.network.sources.push("another".into());
        assert_ne!(one, version_key(&other, "aa", "v1"), "another network");
    }
}
