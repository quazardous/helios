//! The drivers of the files at hand (the design note, section 4.2): the
//! cache ([`CacheDriver`]), a disk of this machine and a removable volume
//! ([`FileDriver::local`], [`FileDriver::volume`]). The node-link driver
//! is [`super::node_link`]; the connector drivers come in their own
//! slices.
//!
//! The file drivers wrap the vault's place picking: which copies are a
//! card's and in which order a photo's copies are read come from
//! [`ReadOrder`] ([`Places`]), so the layer ranks them as every reader
//! did before it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use helios_thumbs::ThumbCache;
use helios_vault::storage::VolumeId;
use helios_vault::{ImageId, Location, Presence, ReadOrder, Store, Vault};

use super::{
    Availability, Cost, Driver, Handle, Limits, Offer, Reason, Rendition, ServeError, Serving, Tier,
};

/// The cache driver's id.
pub const CACHE: &str = "cache";
/// The local disk driver's id.
pub const LOCAL: &str = "local";
/// The removable volume driver's id.
pub const VOLUME: &str = "volume";

/// The thumbnail sizes, by rendition.
fn thumb_size(want: Rendition) -> Option<u32> {
    match want {
        Rendition::Thumb256 => Some(helios_thumbs::SMALL),
        Rendition::Thumb1024 => Some(helios_thumbs::LARGE),
        _ => None,
    }
}

/// A file the cache holds, as the copy its offer reads.
fn entry(path: PathBuf) -> Option<Location> {
    let meta = std::fs::metadata(&path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    Some(Location {
        path,
        size: meta.len(),
        modified: 0,
        last_verified: 0,
        volume: None,
        rel_path: None,
        presence: Presence::Present,
    })
}

/// The file served in place: its size reported as done, unless the job
/// was cancelled or the file is gone.
fn in_place(path: &Path, job: &Serving, gone: Reason) -> Result<Handle, ServeError> {
    let size = std::fs::metadata(path)
        .map_err(|_| ServeError::Failed(gone))?
        .len();
    job.progress(size, size);
    if job.is_cancelled() {
        return Err(ServeError::Cancelled);
    }
    Ok(Handle::Path {
        path: path.to_path_buf(),
    })
}

/// What the cache holds: thumbnails (`ThumbCache`) and the originals
/// fetched from other nodes (the library's caches, `.cache/helios/originals`).
/// It offers only what it holds, and serves it in place; an original it
/// hands out stays pinned a while ([`super::cache::Caches::served`]).
pub struct CacheDriver {
    thumbs: Option<Arc<ThumbCache>>,
    originals: Option<Arc<super::cache::Caches>>,
}

impl CacheDriver {
    /// The cache of `thumbs` and of the originals kept by `originals`.
    pub fn new(
        thumbs: Option<Arc<ThumbCache>>,
        originals: Option<Arc<super::cache::Caches>>,
    ) -> Self {
        Self { thumbs, originals }
    }

    /// Pins `path` a while when it is a fetched original it hands out.
    fn served(&self, path: &Path, want: Rendition) {
        if want.is_original()
            && let Some(caches) = &self.originals
        {
            caches.served(path);
        }
    }

    fn thumb(&self, photo: &str, size: u32) -> Option<PathBuf> {
        let cache = self.thumbs.as_ref()?;
        let path = cache
            .dir()
            .join(cache.file_of(&helios_thumbs::key_of(photo), size));
        path.is_file().then_some(path)
    }

    /// The fetched original, named as its copies are (`<id>.<ext>`).
    fn original(&self, photo: &str, copies: &[Location]) -> Option<PathBuf> {
        let dir = self.originals.as_ref()?.originals();
        let mut names: Vec<String> = copies
            .iter()
            .filter_map(|c| c.path.extension())
            .map(|e| format!("{photo}.{}", e.to_string_lossy()))
            .collect();
        names.push(photo.to_string());
        names.into_iter().map(|n| dir.join(n)).find(|p| p.is_file())
    }

    fn offer(photo: &str, copy: Location, renditions: Vec<Rendition>) -> Offer {
        Offer {
            driver: CACHE.into(),
            photo: photo.into(),
            copy,
            renditions,
            cost: Cost {
                tier: Tier::Cache,
                first_byte_ms: 0,
                bytes: 0,
            },
            available: Availability::Yes,
        }
    }
}

impl Driver for CacheDriver {
    fn id(&self) -> &'static str {
        CACHE
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        let hex = photo.hex();
        let mut out = Vec::new();
        if let Some(copy) = self.original(&hex, copies).and_then(entry) {
            out.push(Self::offer(
                &hex,
                copy,
                vec![Rendition::Original, Rendition::Stream],
            ));
        }
        for want in [Rendition::Thumb256, Rendition::Thumb1024] {
            let size = thumb_size(want).unwrap_or(helios_thumbs::SMALL);
            if let Some(copy) = self.thumb(&hex, size).and_then(entry) {
                out.push(Self::offer(&hex, copy, vec![want]));
            }
        }
        out
    }

    fn serve(&self, offer: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError> {
        if !offer.renditions.contains(&want) {
            return Err(ServeError::Failed(Reason::NoCopy));
        }
        let evicted = Reason::FetchFailed {
            driver: CACHE.into(),
            detail: "evicted from the cache".into(),
        };
        self.served(&offer.copy.path, want);
        in_place(&offer.copy.path, job, evicted)
    }

    fn at_hand(&self, offer: &Offer, want: Rendition) -> Option<Handle> {
        offer.renditions.contains(&want).then(|| {
            self.served(&offer.copy.path, want);
            Handle::Path {
                path: offer.copy.path.clone(),
            }
        })
    }

    fn limits(&self) -> Limits {
        Limits { per_target: 8 }
    }
}

/// Where a photo's copies are, for the file drivers: the read order, and
/// the volumes' names for the displays.
pub trait Places: Send + Sync {
    /// How a photo's copies are ranked, and which volumes are cards.
    fn order(&self) -> ReadOrder;
    /// A volume's name, for "On Ann's disk, unplugged".
    fn volume_name(&self, volume: &VolumeId) -> String;
}

/// The places of a vault: its read order, read again at most every
/// [`VaultPlaces::FRESH`].
pub struct VaultPlaces<S: Store> {
    vault: Arc<Vault<S>>,
    order: Mutex<Option<(Instant, ReadOrder)>>,
}

impl<S: Store> VaultPlaces<S> {
    /// How long a read order is kept: an ask of thousands of photos reads
    /// the vault's volumes once.
    pub const FRESH: Duration = Duration::from_secs(2);

    pub fn new(vault: Arc<Vault<S>>) -> Self {
        Self {
            vault,
            order: Mutex::default(),
        }
    }
}

impl<S: Store> Places for VaultPlaces<S>
where
    Vault<S>: Send + Sync,
{
    fn order(&self) -> ReadOrder {
        let mut held = self.order.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, order)) = held.as_ref()
            && at.elapsed() < Self::FRESH
        {
            return order.clone();
        }
        let order = self.vault.read_order().unwrap_or_else(|e| {
            log::warn!(target: "helios::node", "photo access: no read order: {e}");
            ReadOrder::default()
        });
        *held = Some((Instant::now(), order.clone()));
        order
    }

    fn volume_name(&self, volume: &VolumeId) -> String {
        self.vault
            .volume_documents()
            .ok()
            .and_then(|docs| docs.into_iter().find(|(id, _)| id == volume.as_str()))
            .and_then(|(_, doc)| doc["name"].as_str().map(str::to_string))
            .unwrap_or_else(|| volume.as_str().to_string())
    }
}

/// The rank [`ReadOrder`] gives a card's or an ingest source's file.
const SOURCE_RANK: u8 = 3;

/// The copies on this machine's files: a disk's ([`FileDriver::local`])
/// or a removable volume's ([`FileDriver::volume`]). Each serves the
/// original in place, and renders the thumbnails at the source into the
/// thumbnail cache.
pub struct FileDriver {
    id: &'static str,
    tier: Tier,
    places: Arc<dyn Places>,
    thumbs: Option<Arc<ThumbCache>>,
}

impl FileDriver {
    /// The copies on a disk of this machine: the library folder, a library
    /// volume, any other folder.
    pub fn local(places: Arc<dyn Places>, thumbs: Option<Arc<ThumbCache>>) -> Self {
        Self {
            id: LOCAL,
            tier: Tier::LocalDisk,
            places,
            thumbs,
        }
    }

    /// The copies on a removable volume (a card, a camera) or an ingest
    /// source: available while it is mounted.
    pub fn volume(places: Arc<dyn Places>, thumbs: Option<Arc<ThumbCache>>) -> Self {
        Self {
            id: VOLUME,
            tier: Tier::Card,
            places,
            thumbs,
        }
    }

    fn mine(&self, order: &ReadOrder, copy: &Location) -> bool {
        !copy.is_remote() && (order.rank(copy) == SOURCE_RANK) == (self.tier == Tier::Card)
    }

    /// Whether `copy` can be read now: from the map's presence and one
    /// stat.
    fn availability(&self, copy: &Location) -> Availability {
        if copy.presence == Presence::Present && copy.path.is_file() {
            return Availability::Yes;
        }
        let reason = match (&copy.volume, copy.presence) {
            (Some(volume), Presence::Present | Presence::Offline) => Reason::VolumeUnplugged {
                volume: self.places.volume_name(volume),
            },
            (_, Presence::Missing) => Reason::NoCopy,
            (None, _) => Reason::Unreadable {
                detail: format!("{} is not there", copy.path.display()),
            },
        };
        Availability::No { reason }
    }

    /// Renders thumbnail `want` of `offer`'s file into the cache.
    #[expect(
        clippy::disallowed_methods,
        reason = "photo access: a driver, which reads the copy it serves"
    )]
    fn thumb(&self, offer: &Offer, size: u32, job: &Serving) -> Result<Handle, ServeError> {
        let Some(cache) = &self.thumbs else {
            return Err(ServeError::Failed(Reason::Unreadable {
                detail: "this node keeps no thumbnail cache".into(),
            }));
        };
        job.progress(0, 0);
        if job.is_cancelled() {
            return Err(ServeError::Cancelled);
        }
        let unreadable = |detail: String| ServeError::Failed(Reason::Unreadable { detail });
        let thumb = match helios_thumbs::read::read(&offer.copy.path, size) {
            Ok(Some(thumb)) => thumb,
            Ok(None) => return Err(ServeError::Failed(Reason::NoPreview)),
            Err(e) => return Err(unreadable(e)),
        };
        if job.is_cancelled() {
            return Err(ServeError::Cancelled);
        }
        let key = helios_thumbs::key_of(&offer.photo);
        cache.put(&key, size, &thumb).map_err(unreadable)?;
        job.progress(1, 1);
        Ok(Handle::Path {
            path: cache.dir().join(cache.file_of(&key, size)),
        })
    }
}

impl Driver for FileDriver {
    fn id(&self) -> &'static str {
        self.id
    }

    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer> {
        let order = self.places.order();
        let mut mine: Vec<&Location> = copies.iter().filter(|c| self.mine(&order, c)).collect();
        mine.sort_by_key(|c| order.rank(c));
        let card = if self.tier == Tier::Card { 50 } else { 0 };
        mine.into_iter()
            .map(|copy| Offer {
                driver: self.id.into(),
                photo: photo.hex(),
                copy: copy.clone(),
                renditions: vec![Rendition::Thumb256, Rendition::Thumb1024],
                cost: Cost {
                    tier: self.tier,
                    first_byte_ms: card + u32::from(order.rank(copy)),
                    bytes: 0,
                },
                available: self.availability(copy),
            })
            .collect()
    }

    fn serve(&self, offer: &Offer, want: Rendition, job: &Serving) -> Result<Handle, ServeError> {
        if let Availability::No { reason } = &offer.available {
            return Err(ServeError::Failed(reason.clone()));
        }
        // Gone since the offer (a card pulled out): said as the offer would.
        if let Availability::No { reason } = self.availability(&offer.copy) {
            return Err(ServeError::Failed(reason));
        }
        match want {
            Rendition::Original | Rendition::Stream => {
                let gone = Reason::Unreadable {
                    detail: format!("{} is not there", offer.copy.path.display()),
                };
                in_place(&offer.copy.path, job, gone)
            }
            Rendition::Thumb256 | Rendition::Thumb1024 => {
                self.thumb(offer, thumb_size(want).unwrap_or(helios_thumbs::SMALL), job)
            }
            // The embedded preview is not served on its own yet.
            Rendition::Preview => Err(ServeError::Failed(Reason::NoPreview)),
        }
    }

    fn at_hand(&self, offer: &Offer, want: Rendition) -> Option<Handle> {
        (want.is_original() && offer.available.is_available()).then(|| Handle::Path {
            path: offer.copy.path.clone(),
        })
    }

    fn limits(&self) -> Limits {
        Limits {
            per_target: if self.tier == Tier::Card {
                1
            } else {
                helios_thumbs::workers().max(1)
            },
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use helios_core::ContentHash;

    use super::super::contract::{self, Fixture};
    use super::*;

    /// Places with a fixed order and names.
    pub(crate) struct Fixed {
        pub order: ReadOrder,
        pub names: BTreeMap<String, String>,
    }

    impl Places for Fixed {
        fn order(&self) -> ReadOrder {
            self.order.clone()
        }
        fn volume_name(&self, volume: &VolumeId) -> String {
            self.names
                .get(volume.as_str())
                .cloned()
                .unwrap_or_else(|| volume.as_str().into())
        }
    }

    /// The card volume of [`fixed`], named "Ann's card".
    pub(crate) const CARD: &str = "uuid:card";

    pub(crate) fn fixed() -> Arc<dyn Places> {
        let mut order = ReadOrder::default();
        order.sources.insert(VolumeId(CARD.into()));
        Arc::new(Fixed {
            order,
            names: BTreeMap::from([(CARD.into(), "Ann's card".into())]),
        })
    }

    pub(crate) fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helios-photo-drivers-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn copy(path: &Path, volume: Option<&str>, presence: Presence) -> Location {
        Location {
            path: path.to_path_buf(),
            size: std::fs::metadata(path).map_or(0, |m| m.len()),
            modified: 0,
            last_verified: 0,
            volume: volume.map(|v| VolumeId(v.into())),
            rel_path: None,
            presence,
        }
    }

    const BYTES: &[u8] = b"a photo's bytes, served in place";

    fn photo() -> ImageId {
        ImageId(ContentHash::of(BYTES))
    }

    #[test]
    fn the_cache_driver_passes_the_contract() {
        let dir = folder("cache");
        let caches = super::super::cache::Caches::at(&dir);
        let originals = caches.originals();
        std::fs::create_dir_all(&originals).unwrap();
        let held = originals.join(format!("{}.jpg", photo().hex()));
        std::fs::write(&held, BYTES).unwrap();
        let fixture = Fixture {
            photo: photo(),
            available: copy(&held, None, Presence::Present),
            unavailable: copy(&dir.join("away.jpg"), None, Presence::Missing),
            scratch: vec![originals.clone()],
            read: Box::new(contract::read_path),
            renditions: Vec::new(),
        };
        let driver = Arc::new(CacheDriver::new(None, Some(caches)));
        contract::check(driver, &fixture).unwrap();
    }

    #[test]
    fn the_local_driver_passes_the_contract() {
        let dir = folder("local");
        let here = dir.join("a.jpg");
        std::fs::write(&here, BYTES).unwrap();
        let fixture = Fixture {
            photo: photo(),
            available: copy(&here, None, Presence::Present),
            unavailable: copy(&dir.join("gone.jpg"), None, Presence::Missing),
            scratch: vec![dir.clone()],
            read: Box::new(contract::read_path),
            renditions: Vec::new(),
        };
        contract::check(Arc::new(FileDriver::local(fixed(), None)), &fixture).unwrap();
    }

    #[test]
    fn the_volume_driver_passes_the_contract() {
        let dir = folder("volume");
        let here = dir.join("DCIM/a.jpg");
        std::fs::create_dir_all(here.parent().unwrap()).unwrap();
        std::fs::write(&here, BYTES).unwrap();
        let fixture = Fixture {
            photo: photo(),
            available: copy(&here, Some(CARD), Presence::Present),
            unavailable: copy(&dir.join("unplugged/b.jpg"), Some(CARD), Presence::Offline),
            scratch: vec![dir.clone()],
            read: Box::new(contract::read_path),
            renditions: Vec::new(),
        };
        let driver = FileDriver::volume(fixed(), None);
        let offers = driver.offers(&photo(), std::slice::from_ref(&fixture.unavailable));
        assert_eq!(
            offers[0].available,
            Availability::No {
                reason: Reason::VolumeUnplugged {
                    volume: "Ann's card".into()
                }
            }
        );
        contract::check(Arc::new(driver), &fixture).unwrap();
    }

    #[test]
    fn a_disk_driver_leaves_a_card_s_copies_to_the_volume_driver() {
        let dir = folder("split");
        let (disk, card) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&disk, BYTES).unwrap();
        std::fs::write(&card, BYTES).unwrap();
        let copies = [
            copy(&disk, None, Presence::Present),
            copy(&card, Some(CARD), Presence::Present),
        ];
        let local = FileDriver::local(fixed(), None).offers(&photo(), &copies);
        let volume = FileDriver::volume(fixed(), None).offers(&photo(), &copies);
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].copy.path, disk);
        assert_eq!(volume.len(), 1);
        assert_eq!(volume[0].copy.path, card);
        assert_eq!(volume[0].cost.tier, Tier::Card);
    }
}
