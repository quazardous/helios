//! The one-time refresh of the thumbnails an older reader made from the
//! wrong image of a phone's JPEG.
//!
//! A recent phone's JPEG (Ultra HDR, a Motion Photo) stores further
//! images after its picture: a gain map, grey and often of another ratio,
//! listed by its Multi-Picture Format index or its XMP container. The
//! thumbnail reader once took such an image for the picture when it was
//! stored in three components, so those photos showed a grey thumbnail at
//! the wrong shape. The reader now reads the picture alone
//! (`helios_load::embedded::picture_streams`); the thumbnails it made
//! before stay in the caches until they are dropped.
//!
//! Once per library cache, on a thread of its own a while after the
//! layer starts (never on the interface's thread, never in one burst):
//! each Library JPEG whose copy is at hand has its header read (its first
//! [`HEAD`] bytes), and one that stores further images has its
//! renditions dropped ([`Service::forget`]), made again from the picture
//! when next asked. A thumbnail this node published for its paired nodes
//! is made and published again at once, so they fetch the new one. A
//! photo whose copies are all on other nodes has the thumbnails fetched
//! from them dropped: the node holding it refreshes its own. The
//! cache's mark ([`MARK`]) says it ran; a cache cleared since runs it
//! again, which costs a header read per JPEG.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use helios_vault::{ImageId, Store, Vault};
use serde_json::json;

use super::Service;

/// The file in the thumbnails' folder that says the refresh ran there.
pub const MARK: &str = ".refreshed-secondary-images";

/// How long after the layer starts the refresh begins: the first screen's
/// thumbnails go first.
pub const DELAY: Duration = Duration::from_secs(30);

/// The pause between two files: a background pace, never a burst.
pub const PACE: Duration = Duration::from_millis(5);

/// How much of a JPEG is read to know whether it stores further images:
/// its header, with room for its Exif and XMP segments.
pub const HEAD: u64 = 256 * 1024;

/// What a run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// The JPEGs whose header was read.
    pub read: usize,
    /// Those that store further images: their renditions dropped.
    pub dropped: usize,
    /// The thumbnails published again for the paired nodes.
    pub published: usize,
}

/// Whether `path` names a JPEG.
fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
}

/// The head of the file at `path`.
fn head(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(HEAD)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// Runs the refresh once on a thread of its own, [`DELAY`] after now,
/// unless the cache's mark says it ran; not at all once the layer or its
/// vault is gone by then.
pub fn spawn<S: Store + 'static>(service: &Arc<Service>, vault: &Arc<Vault<S>>)
where
    Vault<S>: Send + Sync,
{
    let weak: Weak<Service> = Arc::downgrade(service);
    let vault: Weak<Vault<S>> = Arc::downgrade(vault);
    let spawned = std::thread::Builder::new()
        .name("helios-renditions-refresh".into())
        .spawn(move || {
            std::thread::sleep(DELAY);
            let (Some(service), Some(vault)) = (weak.upgrade(), vault.upgrade()) else {
                return;
            };
            match run(&service, &vault, PACE) {
                Ok(Some(done)) if done.dropped > 0 => log::info!(
                    target: "helios::node",
                    "thumbnails refreshed: {} of {} JPEGs store further images (a gain map), their thumbnails made again from the picture, {} published again",
                    done.dropped,
                    done.read,
                    done.published
                ),
                Ok(_) => {}
                Err(e) => log::warn!(target: "helios::node", "thumbnails' refresh: {e}"),
            }
        });
    if let Err(e) = spawned {
        log::warn!(target: "helios::node", "no thread for the thumbnails' refresh: {e}");
    }
}

/// The refresh, at `pace` between two files: `None` when the cache's mark
/// says it ran (or the layer keeps no thumbnails), else what it did. The
/// mark is written once every JPEG was seen.
///
/// # Errors
/// The vault's, or the mark cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: a driver: the layer's one-time refresh makes again the thumbnail of a copy it has at hand"
)]
pub fn run<S: Store>(
    service: &Service,
    vault: &Vault<S>,
    pace: Duration,
) -> Result<Option<Refreshed>, String> {
    let Some(thumbs) = service.thumbs() else {
        return Ok(None);
    };
    let mark = thumbs.dir().join(MARK);
    if mark.is_file() {
        return Ok(None);
    }
    let mut jpegs: BTreeSet<ImageId> = BTreeSet::new();
    let mut here: BTreeSet<ImageId> = BTreeSet::new();
    for (id, location) in vault.all_locations()? {
        if is_jpeg(&location.path) {
            if !location.is_remote() {
                here.insert(id);
            }
            jpegs.insert(id);
        }
    }
    let published: BTreeSet<String> = vault
        .shared_documents(helios_vault::shared::THUMBS)?
        .into_iter()
        .filter(|(_, d)| d["own"] == json!(true))
        .filter_map(|(_, d)| d["photo"].as_str().map(str::to_string))
        .collect();
    let mut done = Refreshed::default();
    for id in &jpegs {
        let hex = id.hex();
        if !here.contains(id) {
            // On other nodes only: the thumbnails fetched from them.
            service.forget_fetched(&hex);
            continue;
        }
        let Ok(path) = super::background_original(service, id) else {
            continue;
        };
        let Ok(head) = head(&path) else {
            continue;
        };
        done.read += 1;
        if helios_load::embedded::has_secondary_images(&head) {
            service.forget(std::slice::from_ref(&hex));
            done.dropped += 1;
            if published.contains(&hex)
                && let Ok(Some(thumb)) = helios_thumbs::read::read(&path, helios_thumbs::SMALL)
            {
                let key = helios_thumbs::key_of(&hex);
                thumbs.put(&key, helios_thumbs::SMALL, &thumb)?;
                let jpeg = thumbs
                    .dir()
                    .join(thumbs.file_of(&key, helios_thumbs::SMALL));
                crate::shared::publish_thumbnail(vault, id, &jpeg)?;
                done.published += 1;
            }
        }
        std::thread::sleep(pace);
    }
    std::fs::write(&mark, b"").map_err(|e| format!("{}: {e}", mark.display()))?;
    Ok(Some(done))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::PathBuf;

    use helios_vault::MemoryStore;

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-renditions-refresh-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn jpeg(w: u32, h: u32, v: u8) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, _| image::Rgb([v, (x % 200) as u8, 40]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    /// An Ultra HDR JPEG: an MPF index in its header, a gain map after.
    fn ultra_hdr(w: u32, h: u32) -> Vec<u8> {
        let primary = jpeg(w, h, 200);
        let mut file = primary[..2].to_vec();
        let body = b"MPF\0MM\0*\0";
        file.extend([0xFF, 0xE2]);
        file.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        file.extend_from_slice(body);
        file.extend_from_slice(&primary[2..]);
        file.extend(jpeg(w / 2, h / 8, 128));
        file
    }

    #[test]
    fn the_thumbnails_of_jpegs_storing_further_images_are_dropped_once() {
        let dir = dir("once");
        let phone = dir.join("PXL_1.jpg");
        std::fs::write(&phone, ultra_hdr(400, 300)).unwrap();
        let plain = dir.join("plain.jpg");
        std::fs::write(&plain, jpeg(400, 300, 90)).unwrap();
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let phone_id = vault.import_file(&phone, 1_000).unwrap();
        let plain_id = vault.import_file(&plain, 1_000).unwrap();
        let bus = Arc::new(helios_core::Bus::new());
        let service = super::super::start(
            vault.clone(),
            &dir.join("library.helios"),
            Arc::new(egui_pop_hooks::Kernel::new()),
            bus.clone(),
            helios_core::jobs::Jobs::new(bus),
        )
        .unwrap();
        let thumbs = service.thumbs().unwrap().clone();
        let grey = helios_thumbs::Rgb8 {
            width: 256,
            height: 32,
            pixels: vec![128; 256 * 32 * 3],
        };
        for id in [&phone_id, &plain_id] {
            let key = helios_thumbs::key_of(&id.hex());
            thumbs.put(&key, helios_thumbs::SMALL, &grey).unwrap();
            thumbs.put(&key, helios_thumbs::LARGE, &grey).unwrap();
        }
        let done = run(&service, &vault, Duration::ZERO).unwrap().unwrap();
        assert_eq!(
            done,
            Refreshed {
                read: 2,
                dropped: 1,
                published: 0
            }
        );
        let entry = |id: &ImageId, size| {
            thumbs
                .dir()
                .join(thumbs.file_of(&helios_thumbs::key_of(&id.hex()), size))
                .is_file()
        };
        for size in [helios_thumbs::SMALL, helios_thumbs::LARGE] {
            assert!(!entry(&phone_id, size), "the phone JPEG's, dropped");
            assert!(entry(&plain_id, size), "the plain JPEG's, kept");
        }
        // Once: the mark says it ran.
        assert!(thumbs.dir().join(MARK).is_file());
        assert_eq!(run(&service, &vault, Duration::ZERO).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
