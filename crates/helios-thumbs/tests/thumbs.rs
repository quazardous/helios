//! The thumbnail cache, its fast read and its pool.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use helios_thumbs::read::{choose, embedded_jpegs};
use helios_thumbs::{
    Files, Key, LARGE, Loader, Missing, Outcome, Rgb8, SMALL, ThumbCache, placeholder,
};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-thumbs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A JPEG of a smooth gradient, `w`×`h`.
fn gradient_jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            (x * 255 / w) as u8,
            (y * 255 / h) as u8,
            ((x + y) * 127 / (w + h)) as u8,
        ])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// A thumbnail of noise (it compresses badly: a large entry).
fn noise(seed: u32) -> Rgb8 {
    let mut s = seed.wrapping_mul(2_654_435_761).max(1);
    let pixels = (0..SMALL * 170 * 3)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as u8
        })
        .collect();
    Rgb8 {
        width: SMALL,
        height: 170,
        pixels,
    }
}

/// A photo whose thumbnail is wanted, and its file at hand (none: no
/// copy at hand), which the pool's source hands.
#[derive(Clone)]
struct Job {
    id: String,
    path: Option<PathBuf>,
}

/// The source handing `jobs`' files.
fn files(jobs: &[Job]) -> std::sync::Arc<Files> {
    std::sync::Arc::new(Files::new(
        jobs.iter()
            .filter_map(|j| Some((j.id.clone(), j.path.clone()?))),
    ))
}

/// The pool's jobs of `jobs`.
fn ids(jobs: &[Job]) -> Vec<helios_thumbs::Job> {
    jobs.iter()
        .map(|j| helios_thumbs::Job::new(&j.id))
        .collect()
}

/// The outcome of one job, within a deadline.
fn one(loader_cache: Option<std::sync::Arc<ThumbCache>>, job: Job) -> Outcome<Missing> {
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let jobs = [job];
    let loader = Loader::start(loader_cache, 1, files(&jobs), move |id, outcome| {
        tx.lock().unwrap().send((id.to_string(), outcome)).is_ok()
    });
    loader.load(ids(&jobs));
    let (_, outcome) = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("an outcome within 30 s");
    outcome
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn the_fast_read_takes_the_smallest_embedded_jpeg_large_enough() {
    // A "raw": junk, a 160 px thumbnail, a 1000 px and a 3000 px preview.
    let mut file = vec![0u8; 4096];
    let small = gradient_jpeg(160, 120);
    let middle = gradient_jpeg(1000, 667);
    let large = gradient_jpeg(3000, 2000);
    let mut at = Vec::new();
    for part in [&small, &middle, &large] {
        at.push(file.len());
        file.extend_from_slice(part);
        file.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0x00, 1, 2, 3]);
    }
    let found = embedded_jpegs(&file);
    assert_eq!(found.len(), 3, "{found:?}");
    let order = choose(&found, SMALL);
    assert_eq!((order[0].offset, order[0].width), (at[1], 1000));
    assert_eq!(choose(&found, 2000)[0].width, 3000);
    // None large enough: the largest.
    assert_eq!(choose(&found[..1], SMALL)[0].width, 160);
    let rgb = helios_thumbs::read::from_bytes(file, helios_load::Kind::Raw, SMALL).unwrap();
    assert_eq!((rgb.width, rgb.height), (256, 171));
    assert_eq!(rgb.pixels.len(), (256 * 171 * 3) as usize);
}

/// A grey JPEG, `w`×`h`, every pixel `v`: one component, as a phone's
/// Ultra HDR gain map or depth map is stored.
fn grey_jpeg(w: u32, h: u32, v: u8) -> Vec<u8> {
    let img = image::GrayImage::from_pixel(w, h, image::Luma([v]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// A phone's JPEG: its colour picture, then a smaller grey gain map
/// appended after it (as an Ultra HDR or Motion Photo file holds it).
fn phone_jpeg(gain: u8) -> Vec<u8> {
    let mut file = gradient_jpeg(2000, 1500);
    file.extend_from_slice(&grey_jpeg(1000, 750, gain));
    file
}

/// The mean distance of a thumbnail's red and blue from its green: 0 for
/// a grey picture.
fn chroma(rgb: &Rgb8) -> f64 {
    let n = rgb.pixels.len() / 3;
    let sum: u64 = rgb
        .pixels
        .chunks_exact(3)
        .map(|p| u64::from(p[0].abs_diff(p[1])) + u64::from(p[2].abs_diff(p[1])))
        .sum();
    sum as f64 / n as f64
}

#[test]
fn a_phone_jpeg_s_thumbnail_is_its_colour_picture_not_its_gain_map() {
    use helios_load::Kind;
    for gain in [128u8, 255] {
        let file = phone_jpeg(gain);
        let found = embedded_jpegs(&file);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(!found[0].grey() && found[1].grey(), "{found:?}");
        // The gain map is the smallest stream large enough: colour first.
        assert_eq!(choose(&found, SMALL)[0].width, 2000);
        let rgb = helios_thumbs::read::from_bytes(file, Kind::Picture, SMALL).unwrap();
        assert_eq!((rgb.width, rgb.height), (256, 192));
        // A gain map all white was a blank white cell.
        let mean = rgb.pixels.iter().map(|&v| f64::from(v)).sum::<f64>() / rgb.pixels.len() as f64;
        assert!(mean < 200.0, "gain {gain}: mean {mean}, a blank cell");
        assert!(chroma(&rgb) > 20.0, "gain {gain}: chroma {}", chroma(&rgb));
    }
    // A grey picture's only stream is still read.
    let grey =
        helios_thumbs::read::from_bytes(grey_jpeg(800, 600, 90), Kind::Picture, SMALL).unwrap();
    assert_eq!((grey.width, grey.height), (256, 192));
    assert!(chroma(&grey) < 1.0);
}

/// A JPEG segment: `marker`, its length, `body`.
fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// An Exif block (little-endian) saying orientation `tag` in IFD0, and
/// holding `thumb` as its IFD1 thumbnail.
fn exif_block(tag: u16, thumb: &[u8]) -> Vec<u8> {
    let mut b = b"Exif\0\0II*\0".to_vec();
    let entry = |b: &mut Vec<u8>, id: u16, kind: u16, value: u32| {
        b.extend(id.to_le_bytes());
        b.extend(kind.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(value.to_le_bytes());
    };
    // IFD0 at 8 (18 bytes), IFD1 at 26 (30 bytes), the thumbnail at 56.
    b.extend(8u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    entry(&mut b, 0x0112, 3, u32::from(tag));
    b.extend(26u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    entry(&mut b, 0x0201, 4, 56);
    entry(&mut b, 0x0202, 4, u32::try_from(thumb.len()).unwrap());
    b.extend(0u32.to_le_bytes());
    b.extend_from_slice(thumb);
    b
}

/// A letterboxed Exif thumbnail, `w`×`h`: black bands above and below a
/// colour gradient (a phone's 5:3 thumbnail of a 16:9 photo).
fn banded_jpeg(w: u32, h: u32) -> Vec<u8> {
    let band = h / 8;
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        if y < band || y >= h - band {
            image::Rgb([0, 0, 0])
        } else {
            image::Rgb([(x * 255 / w) as u8, 60, 200])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// An Ultra HDR JPEG as a Pixel 7a writes it: its colour picture (`w`×`h`,
/// 16:9 in the owner's file, EXIF orientation `tag`) with a 5:3 Exif
/// thumbnail (bands above and below), its header naming the gain map
/// (XMP `hdrgm`, an MPF index in APP2), then the gain map appended: a
/// grey picture at half the size, in three components (`gain_rgb`, as in
/// the owner's file) or one.
fn ultra_hdr_jpeg(w: u32, h: u32, tag: u16, gain_rgb: bool) -> Vec<u8> {
    let primary = gradient_jpeg(w, h);
    let mut file = primary[..2].to_vec();
    file.extend(segment(0xE1, &exif_block(tag, &banded_jpeg(480, 288))));
    file.extend(segment(
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" hdrgm:Version=\"1.0\"/>",
    ));
    file.extend(segment(0xE2, b"MPF\0MM\0*\0\0\0\x08"));
    file.extend_from_slice(&primary[2..]);
    let (gw, gh) = (w / 2, h / 2);
    let gain = if gain_rgb {
        let img = image::RgbImage::from_fn(gw, gh, |x, _| {
            let v = (x * 255 / gw) as u8;
            image::Rgb([v, v, v])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
            .encode_image(&img)
            .unwrap();
        out
    } else {
        grey_jpeg(gw, gh, 128)
    };
    file.extend_from_slice(&gain);
    file
}

/// An Ultra HDR JPEG's thumbnails (both sizes) and its glance are its
/// primary picture: its ratio (16:9) and colours, never the 3-component
/// grey gain map (the owner's Pixel 7a file) nor the 5:3 Exif thumbnail
/// with its bands.
#[test]
fn an_ultra_hdr_jpeg_s_thumbnail_is_its_primary_picture_not_its_gain_map() {
    use helios_load::Kind;
    for gain_rgb in [true, false] {
        let components = if gain_rgb { 3 } else { 1 };
        let file = ultra_hdr_jpeg(2048, 1152, 1, gain_rgb);
        assert!(helios_load::embedded::has_secondary_images(&file));
        for size in [SMALL, LARGE] {
            let rgb = helios_thumbs::read::from_bytes(file.clone(), Kind::Picture, size).unwrap();
            assert_eq!(
                (rgb.width, rgb.height),
                (size, size * 9 / 16),
                "gain in {components} components, {size} px: the picture's ratio"
            );
            assert!(
                chroma(&rgb) > 20.0,
                "gain in {components} components, {size} px: chroma {}",
                chroma(&rgb)
            );
            // No band: the top row is the picture's, not black.
            let top: u32 = rgb.pixels[..(rgb.width * 3) as usize]
                .iter()
                .map(|&v| u32::from(v))
                .sum();
            assert!(top > rgb.width * 3 * 20, "a black band on top");
        }
    }
    // The glance (the import window's cells) takes no banded thumbnail.
    let dir = scratch("ultra-hdr-glance");
    let path = write(&dir, "PXL.jpg", &ultra_hdr_jpeg(2048, 1152, 1, true));
    let glance = helios_load::glance_at(&path, Some(SMALL)).unwrap();
    let region = glance.preview.unwrap().region();
    assert_eq!(
        (region.width, region.height),
        (256, 144),
        "the picture's ratio"
    );
    let _ = std::fs::remove_dir_all(&dir);
    // Turned by the picture's EXIF orientation: a portrait.
    let turned =
        helios_thumbs::read::from_bytes(ultra_hdr_jpeg(2048, 1152, 6, true), Kind::Picture, SMALL)
            .unwrap();
    assert_eq!((turned.width, turned.height), (144, 256));
    assert!(chroma(&turned) > 20.0, "chroma {}", chroma(&turned));
}

#[test]
fn a_grey_entry_of_a_phone_jpeg_stored_before_is_read_again() {
    let dir = scratch("gain-map");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let path = write(&dir, "PXL.MP.jpg", &phone_jpeg(200));
    // What the reader before stored: the gain map, grey, marked reader 2.
    let grey = Rgb8 {
        width: SMALL,
        height: 192,
        pixels: vec![200; (SMALL * 192 * 3) as usize],
    };
    for size in [SMALL, LARGE] {
        cache
            .put_jpeg(&Key::preview("pxl"), size, &marked_jpeg_075(&grey))
            .unwrap();
    }
    assert!(!cache.get_marked(&Key::preview("pxl"), SMALL).unwrap().1);
    let job = Job {
        id: "pxl".into(),
        path: Some(path),
    };
    let Outcome::Thumb(thumb) = one(Some(cache.clone()), job) else {
        panic!("a thumbnail");
    };
    assert!(
        chroma(&thumb) > 20.0,
        "read again in colour: {}",
        chroma(&thumb)
    );
    let (stored, current) = cache.get_marked(&Key::preview("pxl"), SMALL).unwrap();
    assert!(current, "stored by this reader");
    assert!(chroma(&stored) > 20.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cache_hit_returns_without_touching_the_file() {
    let dir = scratch("hit");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let path = write(&dir, "a.jpg", &gradient_jpeg(1200, 800));
    let job = Job {
        id: "a1b2".into(),
        path: Some(path.clone()),
    };
    let Outcome::Thumb(first) = one(Some(cache.clone()), job.clone()) else {
        panic!("a thumbnail read from the file");
    };
    assert_eq!((first.width, first.height), (256, 171));
    assert!(cache.contains(&Key::preview("a1b2"), SMALL));
    // The file gone: a read would fail. Reopened from disk, the cache
    // still answers.
    std::fs::remove_file(&path).unwrap();
    let reopened = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let Outcome::Thumb(again) = one(Some(reopened), job) else {
        panic!("the cached thumbnail");
    };
    assert_eq!((again.width, again.height), (first.width, first.height));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lru_eviction_keeps_the_cache_under_its_limit() {
    let dir = scratch("lru");
    let limit = 400 * 1024;
    let cache = ThumbCache::open(&dir, limit).unwrap();
    let first = Key::preview("0000");
    cache.put(&first, SMALL, &noise(0)).unwrap();
    for n in 1..40u32 {
        // The first entry used again before each write: never evicted.
        assert!(cache.get(&first, SMALL).is_some(), "entry 0 at {n}");
        cache
            .put(&Key::preview(format!("{n:04}")), SMALL, &noise(n))
            .unwrap();
        let (bytes, _) = cache.usage();
        assert!(bytes <= limit, "{bytes} bytes over {limit} after {n}");
    }
    let (bytes, count) = cache.usage();
    assert!(
        count < 40,
        "nothing evicted: {count} entries, {bytes} bytes"
    );
    assert!(cache.contains(&first, SMALL));
    assert!(!cache.contains(&Key::preview("0001"), SMALL));
    assert!(cache.contains(&Key::preview("0039"), SMALL));
    // On disk too.
    let on_disk: u64 = walk(&dir)
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
        .map(|p| p.metadata().unwrap().len())
        .sum();
    assert_eq!(on_disk, bytes);
    // Reopened under a smaller limit, it shrinks.
    let smaller = ThumbCache::open(&dir, limit / 4).unwrap();
    assert!(smaller.usage().0 <= limit / 4);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The node's folder beside the cache's shards
/// (the photo-access cache owner's `node_thumbs`).
const NODES: &str = "nodes";

#[test]
fn the_cache_quota_ignores_the_node_s_folder() {
    let dir = scratch("quota-nodes");
    let nodes = dir.join(NODES);
    std::fs::create_dir_all(&nodes).unwrap();
    // The node's fetched thumbnails: far over the cache's limit alone.
    let limit = 200 * 1024;
    let fetched: Vec<PathBuf> = (0..8)
        .map(|n| write(&nodes, &format!("photo{n}.jpg"), &vec![n as u8; 100 * 1024]))
        .collect();
    let cache = ThumbCache::open(&dir, limit).unwrap();
    assert_eq!(
        cache.usage(),
        (0, 0),
        "the node's files are not the cache's"
    );
    for n in 0..20u32 {
        cache
            .put(&Key::preview(format!("{n:04}")), SMALL, &noise(n))
            .unwrap();
    }
    let (bytes, count) = cache.usage();
    assert!(
        bytes <= limit && count < 20,
        "{count} entries, {bytes} bytes"
    );
    let own: u64 = walk(&dir)
        .iter()
        .filter(|p| !p.starts_with(&nodes) && p.extension().is_some_and(|e| e == "jpg"))
        .map(|p| p.metadata().unwrap().len())
        .sum();
    assert_eq!(own, bytes, "the cache counts its own files only");
    for f in &fetched {
        assert!(f.exists(), "{} evicted by the desktop cache", f.display());
    }
    // Cleared, it leaves them too.
    helios_cache::Store::clear(&cache, None);
    assert_eq!(cache.usage(), (0, 0));
    assert!(fetched.iter().all(|f| f.exists()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_node_fetch_in_flight_survives_the_cache_listing_and_evicting() {
    let dir = scratch("nodes-race");
    let nodes = dir.join(NODES);
    std::fs::create_dir_all(&nodes).unwrap();
    let held = write(&nodes, "held.jpg", &vec![1u8; 50 * 1024]);
    // The node's fetch: a `.part` written in chunks, renamed once whole,
    // while the desktop lists its cache and evicts.
    let part = nodes.join("abcd.part");
    let file = nodes.join("fetched.jpg");
    let (started, wait) = channel();
    let writer = {
        let (part, file) = (part.clone(), file.clone());
        std::thread::spawn(move || {
            use std::io::Write;
            let mut f = std::fs::File::create(&part).unwrap();
            f.write_all(&[9u8; 1024]).unwrap();
            started.send(()).unwrap();
            for _ in 0..63 {
                std::thread::sleep(Duration::from_millis(2));
                f.write_all(&[9u8; 1024]).unwrap();
            }
            drop(f);
            std::fs::rename(&part, &file).map(|()| file)
        })
    };
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(part.exists());
    let limit = 200 * 1024;
    let cache = ThumbCache::open(&dir, limit).unwrap();
    assert!(
        part.exists() || file.exists(),
        "the listing removed the node's .part"
    );
    for n in 0..20u32 {
        cache
            .put(&Key::preview(format!("{n:04}")), SMALL, &noise(n))
            .unwrap();
    }
    let fetched = writer.join().unwrap().expect("the fetch kept its .part");
    assert_eq!(
        fetched.metadata().unwrap().len(),
        64 * 1024,
        "a whole fetch"
    );
    assert!(held.exists());
    // A second listing (the next start) leaves them as well.
    let reopened = ThumbCache::open(&dir, limit).unwrap();
    let (bytes, count) = reopened.usage();
    assert!(
        count > 0 && bytes <= limit,
        "{count} entries, {bytes} bytes"
    );
    let own = walk(&dir)
        .iter()
        .filter(|p| !p.starts_with(&nodes) && p.extension().is_some_and(|e| e == "jpg"))
        .count();
    assert_eq!(own, count, "the cache counts its own entries only");
    assert!(held.exists() && fetched.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            files.extend(walk(&e.path()));
        } else {
            files.push(e.path());
        }
    }
    files
}

#[test]
fn an_offline_image_shows_its_cached_thumbnail() {
    let dir = scratch("offline");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir, 1 << 30).unwrap());
    cache.put(&Key::preview("off"), SMALL, &noise(7)).unwrap();
    // No copy at hand (its volume unplugged): the cache answers.
    let Outcome::Thumb(t) = one(
        Some(cache.clone()),
        Job {
            id: "off".into(),
            path: None,
        },
    ) else {
        panic!("the cached thumbnail of an offline photo");
    };
    assert_eq!((t.width, t.height), (SMALL, 170));
    // Nothing cached and no file: unavailable, not pending forever.
    assert!(matches!(
        one(
            Some(cache),
            Job {
                id: "never".into(),
                path: None
            }
        ),
        Outcome::Missing(Missing::NotGiven)
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_no_preview_gets_the_placeholder() {
    let dir = scratch("none");
    let path = write(&dir, "x.orf", &[7u8; 10_000]);
    assert!(matches!(
        one(
            None,
            Job {
                id: "x".into(),
                path: Some(path)
            }
        ),
        Outcome::Missing(Missing::NoPreview)
    ));
    let p = placeholder("ORF");
    assert_eq!(p.width, SMALL);
    assert_eq!(p.pixels.len(), (p.width * p.height * 3) as usize);
    let ink = p.pixels.chunks_exact(3).filter(|c| c[0] > 120).count();
    assert!(ink > 1000, "the type and the mark are drawn: {ink} pixels");
    assert_ne!(placeholder("ORF"), placeholder("CRW"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_miss_fills_the_large_entry_after() {
    let dir = scratch("large");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let path = write(&dir, "b.jpg", &gradient_jpeg(2400, 1600));
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let jobs = [Job {
        id: "b".into(),
        path: Some(path),
    }];
    let loader = Loader::start(Some(cache.clone()), 1, files(&jobs), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    loader.load(ids(&jobs));
    rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !cache.contains(&Key::preview("b"), LARGE) {
        assert!(std::time::Instant::now() < deadline, "no large entry");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Asked, it is sent from the cache.
    loader.large("b");
    let (id, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(id, "b");
    let Outcome::Large(large) = outcome else {
        panic!("the large entry, not {outcome:?}");
    };
    assert_eq!(large.width.max(large.height), LARGE);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A large entry asked of a photo with no copy at hand and nothing cached
/// (its file on another node) is said unavailable, never left unanswered:
/// Compare then says why it shows no picture.
#[test]
fn a_large_entry_with_no_copy_and_nothing_cached_is_said_unavailable() {
    let dir = scratch("large-unavailable");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let loader = Loader::start(Some(cache), 1, files(&[]), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    loader.large("remote");
    let (id, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(id, "remote");
    assert!(
        matches!(outcome, Outcome::Missing(Missing::NotGiven)),
        "unavailable, not {outcome:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A photo on another node: its large entry cached from its small
/// thumbnail (blurred) gives way to the 1024 px thumbnail its node
/// rendered, read from that file, stored and shown.
#[test]
fn a_large_entry_from_a_node_s_rendition_replaces_the_cached_one() {
    let dir = scratch("large-from");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let key = Key::preview("remote");
    cache.put(&key, LARGE, &noise(1)).unwrap();
    let rendition = write(&dir, "remote.1024.jpg", &gradient_jpeg(1024, 683));
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let loader = Loader::start(Some(cache.clone()), 1, files(&[]), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    loader.large_from("remote", rendition);
    let (id, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(id, "remote");
    let Outcome::Large(large) = outcome else {
        panic!("the large entry, not {outcome:?}");
    };
    assert_eq!((large.width, large.height), (1024, 683));
    let stored = cache.get(&key, LARGE).unwrap();
    assert_eq!((stored.width, stored.height), (1024, 683), "stored");
    // Asked again: from the cache.
    loader.large("remote");
    let (_, again) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(matches!(again, Outcome::Large(l) if l.width == 1024));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opening_the_cache_does_not_list_it_the_pool_does() {
    let dir = scratch("unlisted");
    let thumbs = dir.join("cache");
    let thumb = Rgb8 {
        width: SMALL,
        height: 100,
        pixels: vec![90; (SMALL * 100 * 3) as usize],
    };
    ThumbCache::open(&thumbs, 1 << 30)
        .unwrap()
        .put(&Key::preview("seen"), SMALL, &thumb)
        .unwrap();
    // What the interface thread does at startup: nothing is listed.
    let cache = std::sync::Arc::new(ThumbCache::open_unlisted(&thumbs, 1 << 30).unwrap());
    assert!(!cache.listed(), "opening does not list the folder");
    // The pool's threads list it, then serve the entry from it (no file
    // to read: the thumbnail can only come from the cache).
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let loader = Loader::start(Some(cache.clone()), 2, files(&[]), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    loader.load([helios_thumbs::Job::new("seen")]);
    let (_, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(matches!(outcome, Outcome::Thumb(_)), "{outcome:?}");
    assert!(cache.listed());
    assert_eq!(cache.usage().1, 1);
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_thumbnail_dropped_is_queued_again_when_preferred() {
    let dir = scratch("again");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let path = write(&dir, "d.jpg", &gradient_jpeg(600, 400));
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let jobs = [Job {
        id: "d".into(),
        path: Some(path.clone()),
    }];
    let loader = Loader::start(Some(cache), 1, files(&jobs), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    loader.load(ids(&jobs));
    rx.recv_timeout(Duration::from_secs(30)).unwrap();
    // Its texture freed, its cell back in view: read again, from the
    // cache (the file gone, only the cache has it).
    std::fs::remove_file(&path).unwrap();
    loader.prefer(&["d".to_string()]);
    let (id, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(id, "d");
    assert!(matches!(outcome, Outcome::Thumb(_)), "{outcome:?}");
    drop(loader);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_pool_reads_the_images_in_view_first() {
    let dir = scratch("order");
    let path = write(&dir, "c.jpg", &gradient_jpeg(600, 400));
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let (go, gate) = channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    let jobs: Vec<Job> = (0..20)
        .map(|n| Job {
            id: n.to_string(),
            path: Some(path.clone()),
        })
        .collect();
    let loader = Loader::start(None, 1, files(&jobs), move |id, _| {
        // The first outcome waits until the view is known.
        if id == "0" {
            let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(30));
        }
        tx.lock().unwrap().send(id.to_string()).is_ok()
    });
    loader.load(ids(&jobs));
    // While the first batch is read, the view moves to 15 and 16.
    std::thread::sleep(Duration::from_millis(50));
    loader.prefer(&["16".to_string(), "15".to_string()]);
    go.send(()).unwrap();
    let order: Vec<String> = (0..20)
        .map(|_| rx.recv_timeout(Duration::from_secs(30)).unwrap())
        .collect();
    let at = |id: &str| order.iter().position(|o| o == id).unwrap();
    // Right after the batch under way (`BATCH` thumbnails per ask).
    let next = helios_thumbs::pool::BATCH;
    assert!(at("16") <= next + 1 && at("15") <= next + 1, "{order:?}");
    assert!(at("16") < at("15"), "{order:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_provisional_entry_is_renamed_to_its_full_key() {
    let dir = scratch("rename");
    let cache = ThumbCache::open(&dir, 1 << 30).unwrap();
    let provisional = Key::provisional(1234, &"ab".repeat(32));
    assert!(provisional.is_provisional());
    let full = Key::preview("cd".repeat(32));
    assert!(!full.is_provisional());
    assert_ne!(
        cache.file_of(&provisional, SMALL),
        cache.file_of(&full, SMALL)
    );
    cache.put(&provisional, SMALL, &noise(1)).unwrap();
    let before = cache.usage();
    assert_eq!(cache.rename(&provisional, &full), 1);
    assert!(!cache.contains(&provisional, SMALL));
    assert!(cache.get(&full, SMALL).is_some(), "the file moved with it");
    assert_eq!(cache.usage(), before, "a rename keeps the bytes");
    // Renamed onto an entry already there: that one stays.
    cache.put(&provisional, SMALL, &noise(2)).unwrap();
    assert_eq!(cache.rename(&provisional, &full), 0);
    assert!(!cache.contains(&provisional, SMALL));
    assert_eq!(cache.usage(), before);
    // Reopened, the index matches the folder.
    drop(cache);
    let cache = ThumbCache::open(&dir, 1 << 30).unwrap();
    assert_eq!(cache.usage(), before);
    assert!(cache.contains(&full, SMALL));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `w`×`h` JPEG tagged with the EXIF orientation `tag`.
fn tagged_jpeg(w: u32, h: u32, tag: u16) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut exif = b"II*\0".to_vec();
    exif.extend(8u32.to_le_bytes());
    exif.extend(1u16.to_le_bytes());
    exif.extend(0x0112u16.to_le_bytes());
    exif.extend(3u16.to_le_bytes());
    exif.extend(1u32.to_le_bytes());
    exif.extend(tag.to_le_bytes());
    exif.extend([0, 0, 0, 0, 0, 0]);
    let img = image::RgbImage::from_fn(w, h, |x, _| image::Rgb([(x % 256) as u8, 60, 120]));
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    enc.set_exif_metadata(exif).unwrap();
    enc.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

#[test]
fn a_picture_shot_in_portrait_gets_an_upright_thumbnail() {
    let turned = helios_thumbs::read::from_bytes(
        tagged_jpeg(300, 200, 6),
        helios_load::Kind::Picture,
        SMALL,
    )
    .unwrap();
    assert_eq!((turned.width, turned.height), (171, 256));
    let upright = helios_thumbs::read::from_bytes(
        tagged_jpeg(300, 200, 1),
        helios_load::Kind::Picture,
        SMALL,
    )
    .unwrap();
    assert_eq!((upright.width, upright.height), (256, 171));
    // A raw's bytes are not read as a picture's tags.
    let raw =
        helios_thumbs::read::from_bytes(tagged_jpeg(300, 200, 6), helios_load::Kind::Raw, SMALL)
            .unwrap();
    assert_eq!((raw.width, raw.height), (256, 171));
}

#[test]
fn a_raw_shot_in_portrait_gets_its_embedded_preview_upright() {
    // A "raw" carrying a landscape preview, stored as its sensor is: its
    // EXIF orientation (6, the camera turned right) turns it, as darktable
    // turns a raw's embedded preview.
    let mut file = vec![0u8; 4096];
    file.extend_from_slice(&gradient_jpeg(1200, 800));
    let file = std::sync::Arc::new(file);
    let read = |tag| {
        helios_thumbs::read::from_bytes_tagged(file.clone(), helios_load::Kind::Raw, SMALL, tag)
            .unwrap()
    };
    let upright = read(6);
    assert_eq!((upright.width, upright.height), (171, 256));
    assert_eq!((read(8).width, read(8).height), (171, 256));
    let level = read(1);
    assert_eq!((level.width, level.height), (256, 171));
    // Turned right: the preview's top-left corner is now top-right.
    let at = |rgb: &Rgb8, x: u32, y: u32| rgb.pixels[((y * rgb.width + x) * 3) as usize];
    assert_eq!(at(&upright, upright.width - 1, 0), at(&level, 0, 0));
    // Bytes rawler cannot read have no tag: kept as stored.
    assert_eq!(helios_load::raw_orientation((*file).clone().into()), 1);
}

/// A thumbnail encoded as a JPEG without the reader's mark: an entry
/// stored before pictures were turned.
fn unmarked_jpeg(thumb: &Rgb8) -> Vec<u8> {
    let img = image::RgbImage::from_raw(thumb.width, thumb.height, thumb.pixels.clone()).unwrap();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 80)
        .encode_image(&img)
        .unwrap();
    out
}

#[test]
fn an_old_entry_is_asked_again_and_kept_when_none_comes() {
    let dir = scratch("reader");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir.join("cache"), 1 << 30).unwrap());
    let level = write(&dir, "level.jpg", &gradient_jpeg(1200, 800));
    let portrait = write(&dir, "portrait.jpg", &tagged_jpeg(300, 200, 6));
    let mut raw = vec![0u8; 4096];
    raw.extend_from_slice(&gradient_jpeg(1200, 800));
    let raw = write(&dir, "shot.nef", &raw);
    // Entries stored before: noise, 256×170, where a read gives 256×171
    // (171×256 turned).
    for id in ["level", "portrait", "raw"] {
        cache
            .put_jpeg(&Key::preview(id), SMALL, &unmarked_jpeg(&noise(3)))
            .unwrap();
        cache
            .put_jpeg(&Key::preview(id), LARGE, &unmarked_jpeg(&noise(4)))
            .unwrap();
        assert!(!cache.get_marked(&Key::preview(id), SMALL).unwrap().1);
    }
    let size = |id: &str, path: &Path| match one(
        Some(cache.clone()),
        Job {
            id: id.into(),
            path: Some(path.to_path_buf()),
        },
    ) {
        Outcome::Thumb(t) => (t.width, t.height),
        other => panic!("{id}: {other:?}"),
    };
    // Every old entry is asked again (the pool reads no photo file to
    // check it): the portrait picture's, sideways, comes back upright.
    assert_eq!(size("portrait", &portrait), (171, 256));
    let (_, current) = cache.get_marked(&Key::preview("portrait"), SMALL).unwrap();
    assert!(current, "stored by this reader");
    assert_eq!(size("level", &level), (256, 171));
    assert_eq!(size("raw", &raw), (256, 171));
    // An old entry whose photo has no picture to hand now (its copy
    // gone): shown and put back as it was, both sizes.
    for s in [SMALL, LARGE] {
        cache
            .put_jpeg(&Key::preview("gone"), s, &unmarked_jpeg(&noise(5)))
            .unwrap();
    }
    let gone = one(
        Some(cache.clone()),
        Job {
            id: "gone".into(),
            path: None,
        },
    );
    assert!(
        matches!(gone, Outcome::Thumb(ref t) if (t.width, t.height) == (256, 170)),
        "{gone:?}"
    );
    for s in [SMALL, LARGE] {
        let (_, current) = cache.get_marked(&Key::preview("gone"), s).unwrap();
        assert!(!current, "kept as it was at {s}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cache_is_tagged_counted_by_kind_and_cleared_through_the_service() {
    use helios_cache::{Service, Store, Tier};
    let dir = scratch("service");
    let cache = std::sync::Arc::new(ThumbCache::open(&dir, 1 << 30).unwrap());
    // Backup tools and the image map skip it.
    let tag = std::fs::read_to_string(dir.join("CACHEDIR.TAG")).unwrap();
    assert!(tag.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));
    let (a, b) = (Key::preview("aaaa"), Key::preview("bbbb"));
    cache.put(&a, SMALL, &noise(1)).unwrap();
    cache.put(&b, SMALL, &noise(2)).unwrap();
    cache.put(&a, LARGE, &noise(3)).unwrap();
    assert!(cache.get(&a, SMALL).is_some());
    assert!(cache.get(&Key::preview("cccc"), SMALL).is_none());
    cache.attach();
    let usage = Store::usage(&*cache);
    let of = |id: &str| usage.iter().find(|u| u.kind.id == id).unwrap().clone();
    assert_eq!(of("thumb.256").entries, 2);
    assert_eq!(of("thumb.1024").entries, 1);
    assert_eq!(of("thumb.256").tier, Tier::Disk);
    assert_eq!(of("thumb.256").budget, Some(1 << 30));
    // The service sees it, with its statistics.
    let snapshot = Service::global().snapshot();
    let scope = format!("silo:library:{}", dir.display());
    let small = snapshot["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "thumb.256" && k["scope"] == scope.as_str())
        .unwrap()
        .clone();
    assert_eq!(small["entries"], 2);
    assert_eq!(small["stats"]["hits"], 1);
    assert_eq!(small["stats"]["misses"], 1);
    // Clearing one kind keeps the other, and the tag.
    let large_bytes = of("thumb.1024").bytes;
    assert_eq!(Store::clear(&*cache, Some("thumb.1024")), large_bytes);
    assert!(!cache.contains(&a, LARGE));
    assert!(cache.contains(&a, SMALL));
    Store::clear(&*cache, None);
    assert_eq!(cache.usage(), (0, 0));
    assert!(dir.join("CACHEDIR.TAG").exists());
    // Reopened, the tag is not taken for an interrupted write.
    let again = ThumbCache::open(&dir, 1 << 30).unwrap();
    assert_eq!(again.usage(), (0, 0));
    assert!(dir.join("CACHEDIR.TAG").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A JPEG as 0.75 stored it: the reader's mark (`helios-thumbs reader 2`)
/// as a comment right after its start marker.
fn marked_jpeg_075(thumb: &Rgb8) -> Vec<u8> {
    let plain = unmarked_jpeg(thumb);
    let mark = b"helios-thumbs reader 2";
    let mut out = plain[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xFE]);
    out.extend_from_slice(&u16::try_from(mark.len() + 2).unwrap().to_be_bytes());
    out.extend_from_slice(mark);
    out.extend_from_slice(&plain[2..]);
    out
}

/// A cache folder as 0.75 wrote it (written here byte for byte, not through
/// today's code: `<two first characters>/<image>.preview.<size>.jpg`, the
/// reader's mark, no CACHEDIR.TAG) is read by today's cache as hits only,
/// opened as the desktop opens it and listed by the pool: nothing is read
/// again from a file, nothing evicted.
#[test]
fn a_cache_written_by_0_75_is_read_as_hits() {
    use helios_cache::Service;
    let root = scratch("compat-075");
    // `.helios/thumbs` beside the catalogue, as 0.75 placed it: the
    // library's cache owner (helios-node-core) moves its shards as they
    // are to today's place, `.cache/helios/thumbs`.
    let dir = root.join(".helios").join("thumbs");
    assert_eq!(
        helios_thumbs::cache_dir(&root.join("library.helios")),
        root.join(".cache").join("helios").join("thumbs")
    );
    let ids: Vec<String> = (0..24u32)
        .map(|i| blake3::hash(&i.to_le_bytes()).to_hex().to_string())
        .collect();
    for (i, id) in ids.iter().enumerate() {
        let shard = dir.join(&id[..2]);
        std::fs::create_dir_all(&shard).unwrap();
        let jpeg = marked_jpeg_075(&noise(u32::try_from(i).unwrap()));
        std::fs::write(shard.join(format!("{id}.preview.{SMALL}.jpg")), &jpeg).unwrap();
        std::fs::write(shard.join(format!("{id}.preview.{LARGE}.jpg")), &jpeg).unwrap();
    }
    assert!(!dir.join("CACHEDIR.TAG").exists());
    let cache = std::sync::Arc::new(ThumbCache::open_unlisted(&dir, 1 << 30).unwrap());
    // Offline photos: a miss could only answer Missing.
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let loader = Loader::start(Some(cache.clone()), 4, files(&[]), move |id, outcome| {
        tx.lock().unwrap().send((id.to_string(), outcome)).is_ok()
    });
    loader.load(ids.iter().map(helios_thumbs::Job::new));
    for _ in &ids {
        let (id, outcome) = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("an outcome within 30 s");
        assert!(
            matches!(outcome, Outcome::Thumb(ref t) if t.width == SMALL),
            "{id}: {outcome:?}"
        );
    }
    drop(loader);
    assert_eq!(
        cache.usage().1,
        ids.len() * 2,
        "every entry listed, none evicted"
    );
    let snapshot = Service::global().snapshot();
    let scope = format!("silo:library:{}", dir.display());
    let small = snapshot["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "thumb.256" && k["scope"] == scope.as_str())
        .unwrap()
        .clone();
    assert_eq!(small["stats"]["hits"], ids.len());
    assert_eq!(small["stats"]["misses"], 0);
    // The files kept their names (nothing rewritten, renamed or removed).
    for id in &ids {
        for size in [SMALL, LARGE] {
            assert!(
                dir.join(&id[..2])
                    .join(format!("{id}.preview.{size}.jpg"))
                    .exists()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The reasons of a source that puts photos back before fetching them, as
/// the photo-access layer does for cells out of sight.
#[derive(Debug)]
enum Turn {
    Queued,
    Other,
}

impl helios_thumbs::Why for Turn {
    fn no_preview() -> Self {
        Self::Other
    }

    fn unreadable(_: String) -> Self {
        Self::Other
    }

    fn is_queued(&self) -> bool {
        matches!(self, Self::Queued)
    }
}

/// Hands each file, but puts each photo back the first time it is asked.
struct PutsBack {
    files: std::collections::HashMap<String, PathBuf>,
    asked: std::sync::Mutex<Vec<String>>,
}

impl helios_thumbs::Source for PutsBack {
    type Why = Turn;

    fn pictures(
        &self,
        ids: &[String],
        _: u32,
        _: helios_thumbs::Purpose,
    ) -> Vec<(String, Result<helios_thumbs::Found, Turn>)> {
        let mut asked = self.asked.lock().unwrap();
        ids.iter()
            .map(|id| {
                let again = asked.contains(id);
                asked.push(id.clone());
                let got = if again {
                    Ok(helios_thumbs::Found {
                        file: self.files[id].clone(),
                        fill: false,
                    })
                } else {
                    Err(Turn::Queued)
                };
                (id.clone(), got)
            })
            .collect()
    }
}

/// A photo the source put back (it left the view's sight before its
/// fetch started) is asked again later, never shown as missing; the
/// time to the first screen is measured once its cells all came.
#[test]
fn a_photo_put_back_is_asked_again_and_the_first_screen_is_timed() {
    let dir = scratch("put-back");
    let files: std::collections::HashMap<String, PathBuf> = ["a", "b"]
        .into_iter()
        .map(|id| {
            let path = write(&dir, &format!("{id}.jpg"), &gradient_jpeg(400, 300));
            (id.to_string(), path)
        })
        .collect();
    let source = std::sync::Arc::new(PutsBack {
        files,
        asked: std::sync::Mutex::default(),
    });
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    let loader = Loader::start(None, 1, source.clone(), move |id, o| {
        tx.lock().unwrap().send((id.to_string(), o)).is_ok()
    });
    let ids = ["a".to_string(), "b".to_string()];
    loader.load(ids.iter().map(helios_thumbs::Job::new));
    loader.first_screen(&ids);
    let mut got = Vec::new();
    for _ in 0..2 {
        let (id, outcome) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(matches!(outcome, Outcome::Thumb(_)), "{id}: {outcome:?}");
        got.push(id);
    }
    got.sort();
    assert_eq!(got, ids);
    assert_eq!(
        source.asked.lock().unwrap().len(),
        4,
        "each asked twice: put back, then handed"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while loader.time_to_first_screen().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the first screen never timed"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
