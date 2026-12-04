//! The images an extract run sends, read from the library
//! (`docs/design/extractors.md`, section 8): a photo's embedded preview,
//! read from the original the node's photo-access layer has at hand
//! (`docs/design/photo-access.md`).
//!
//! - An extract run is a batch: a photo held only by another node is
//!   not fetched for it (a whole node's library would move over the link
//!   and wake its disks), nor one on a card not plugged in. Its row fails
//!   with the layer's reason, and once the run stops working the log says
//!   each reason once with its count ([`ImageSource::said`]).
//! - A picture (JPEG, PNG, TIFF) is sent as its file: the AI service
//!   scales it down and re-encodes it before it leaves the process.
//! - A raw sends the colour JPEG stream it embeds that is the smallest
//!   one at least [`SIDE`] pixels long (else its largest), decoded at a
//!   DCT scale ([`helios_load::embedded`]) and encoded again as a JPEG.
//! - The version sent is `None` (the embedded preview), part of the
//!   cache key: the head version rendered small comes later.
//!
//! Not yet: the raw's EXIF orientation is not applied to its preview.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use std::sync::{Arc, Mutex, PoisonError};

use helios_library::original::Passed;
use helios_load::Kind;
use helios_load::embedded::{choose, decode_scaled, embedded_jpegs};
use helios_node_core::photo_access::{Service, background_original_on};
use helios_vault::ImageId;

use super::extract::{ImageSource, SentImage};

/// The long side a raw's preview is decoded at, at least: a remote
/// provider gets 1024 px at most (`privacy.remote_image_side`).
pub const SIDE: u32 = 1024;

/// A library's photos as the images an extract run sends, their
/// originals read through the node's layer (none: no photo is read).
pub struct LibraryPreviews {
    photos: Option<Arc<Service>>,
    /// The photos passed over since the runs last said so, by reason.
    passed: Mutex<Passed>,
}

impl LibraryPreviews {
    pub fn new(photos: Option<Arc<Service>>) -> Self {
        Self {
            photos,
            passed: Mutex::default(),
        }
    }

    /// The file a photo is read from: the original the layer has at hand.
    fn path(&self, image: &str) -> Result<PathBuf, String> {
        let id = ImageId::from_hex(image)?;
        background_original_on(self.photos.as_deref(), &id).inspect_err(|why| {
            self.passed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .add(why.clone());
        })
    }
}

impl ImageSource for LibraryPreviews {
    fn image(&self, image: &str) -> Result<SentImage, String> {
        let path = self.path(image)?;
        let bytes = match Kind::of(&path) {
            Kind::Picture => {
                std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?
            }
            Kind::Raw => raw_preview(&path)?,
        };
        Ok(SentImage {
            bytes,
            version: None,
        })
    }

    fn said(&self) {
        let passed =
            std::mem::take(&mut *self.passed.lock().unwrap_or_else(PoisonError::into_inner));
        for line in passed.lines() {
            log::info!(target: "helios::node", "extract runs: not sent, {line}");
        }
    }
}

/// A raw's embedded colour preview, at least [`SIDE`] long when it has
/// one so large, as a JPEG.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: decodes the file the layer handed over"
)]
fn raw_preview(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = helios_load::preview_bytes(path)?;
    let found = embedded_jpegs(&bytes);
    let stream = choose(&found, SIDE)
        .into_iter()
        .find(|e| !e.grey())
        .ok_or_else(|| format!("{}: no embedded preview", path.display()))?;
    let rgb = decode_scaled(&bytes[stream.offset..], SIDE)
        .map_err(|e| format!("{}: its preview: {e}", path.display()))?;
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(rgb)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| format!("{}: encoding its preview: {e}", path.display()))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use helios_vault::{MemoryStore, Vault};

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-library-previews-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_picture_is_sent_as_its_file_and_a_photo_with_no_file_says_why() {
        let dir = dir("picture");
        let file = dir.join("card.png");
        let card = helios_ai::images::test_card(24);
        std::fs::write(&file, &card).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let id = vault.import_file(&file, 1_000).unwrap();
        let bus = Arc::new(helios_core::Bus::new());
        let layer = helios_node_core::photo_access::start(
            vault,
            &dir.join("library.helios"),
            Arc::new(egui_pop_hooks::Kernel::new()),
            bus.clone(),
            helios_core::jobs::Jobs::new(bus),
        )
        .unwrap();
        let source = LibraryPreviews::new(Some(layer));
        let sent = source.image(&id.hex()).unwrap();
        assert_eq!(sent.bytes, card);
        assert_eq!(sent.version, None);

        let Err(unknown) = source.image(&"0".repeat(64)) else {
            panic!("an unknown photo is sent")
        };
        assert_eq!(unknown, "No copy of this photo is known");
        assert!(source.image("nope").is_err());
        // Without a layer, no photo is read.
        assert!(LibraryPreviews::new(None).image(&id.hex()).is_err());
    }

    #[test]
    fn a_raw_sends_its_embedded_preview_as_a_jpeg() {
        let dir = dir("raw");
        // A file read as a raw (by its extension) whose only stream is a
        // colour JPEG.
        let mut jpeg = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            40,
            30,
            image::Rgb([200, 120, 40]),
        ))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
        let mut raw = b"not a raw header".to_vec();
        raw.extend(jpeg.into_inner());
        let file = dir.join("shot.xyz");
        std::fs::write(&file, &raw).unwrap();
        let sent = raw_preview(&file).unwrap();
        let back = image::load_from_memory(&sent).unwrap();
        assert_eq!((back.width(), back.height()), (40, 30));
    }
}
