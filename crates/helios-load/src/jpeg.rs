//! A JPEG's EXIF, read through rawler's JFIF reader
//! ([`rawler::formats::jfif::Jfif`]): when the camera took it (with its
//! sub-seconds and its clock's offset), and which camera. What dates a
//! camera JPEG by its capture rather than its file time, so a raw and
//! its JPEG renamed apart are still found as one shot
//! (`docs/design/raw-jpeg-pairs.md`, section 4).
//!
//! Only the header is read: the segments before the first scan, where
//! the EXIF block sits, never the compressed picture.

use std::io::{Cursor, Read};
use std::path::Path;

use rawler::formats::jfif::Jfif;
use rawler::tags::TiffCommonTag;

use crate::Shot;

/// Bytes read first from a file: the header of every camera JPEG (one
/// APP1 segment is 64 KiB at most) with room for an XMP or maker
/// segment besides. A longer header reads the whole file.
const HEAD: u64 = 256 * 1024;

/// How the JPEG at `path` was shot, as its EXIF says; `None` when it is
/// no JPEG, or has no EXIF.
pub fn shot_of(path: &Path) -> Option<Shot> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "jpg" | "jpeg") {
        return None;
    }
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(HEAD)
        .read_to_end(&mut head)
        .ok()?;
    if let Some(shot) = header(&head).and_then(|h| shot(&h)) {
        return Some(shot);
    }
    if (head.len() as u64) < HEAD {
        return None;
    }
    let whole = std::fs::read(path).ok()?;
    shot(&header(&whole)?)
}

/// How a JPEG was shot, from its bytes (the whole file, or its header
/// as [`header`] cuts it); `None` when it has no EXIF.
pub fn shot(bytes: &[u8]) -> Option<Shot> {
    let jfif = Jfif::parse(Cursor::new(bytes)).ok()?;
    let ifd = jfif.exif_ifd()?;
    let exif = rawler::exif::Exif::new(ifd).ok()?;
    let text = |tag: TiffCommonTag| {
        ifd.get_entry(tag)
            .and_then(|e| e.value.as_string())
            .map(|s| s.trim_end_matches('\0').trim().to_string())
            .unwrap_or_default()
    };
    Some(crate::shot_from(
        &text(TiffCommonTag::Make),
        &text(TiffCommonTag::Model),
        &exif,
    ))
}

/// A JPEG's segments up to its first scan, closed by an end marker: what
/// [`Jfif::parse`] reads without walking the compressed picture. `None`
/// when `bytes` is no JPEG, or ends before its first scan.
fn header(bytes: &[u8]) -> Option<Vec<u8>> {
    (bytes.get(..2)? == [0xFF, 0xD8]).then_some(())?;
    let mut at = 2;
    loop {
        (*bytes.get(at)? == 0xFF).then_some(())?;
        let marker = *bytes.get(at + 1)?;
        match marker {
            // Fill bytes before a marker.
            0xFF => at += 1,
            0xDA => {
                let mut head = bytes[..at].to_vec();
                head.extend_from_slice(&[0xFF, 0xD9]);
                return Some(head);
            }
            // Markers with no length.
            0x01 | 0xD0..=0xD7 => at += 2,
            _ => {
                let len = u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]);
                at += 2 + usize::from(len);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A little-endian TIFF block: IFD0 with `Make`, `Model` and a pointer
    /// to an EXIF directory holding each `(tag, text)` of `exif`.
    fn tiff(make: &str, model: &str, exif: &[(u16, &str)]) -> Vec<u8> {
        fn ascii(s: &str) -> Vec<u8> {
            let mut b = s.as_bytes().to_vec();
            b.push(0);
            b
        }
        // Each directory: a count, 12-byte entries, a next pointer; the
        // texts longer than four bytes follow, at even offsets.
        let ifd0_at = 8u32;
        let ifd0_len = 2 + 3 * 12 + 4;
        let exif_at = ifd0_at + ifd0_len;
        let exif_len = 2 + 12 * exif.len() as u32 + 4;
        let mut data_at = exif_at + exif_len;
        let mut data = Vec::new();
        let mut entry = |out: &mut Vec<u8>, tag: u16, text: &str| {
            let bytes = ascii(text);
            out.extend(tag.to_le_bytes());
            out.extend(2u16.to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            if bytes.len() <= 4 {
                let mut inline = bytes.clone();
                inline.resize(4, 0);
                out.extend(inline);
            } else {
                out.extend(data_at.to_le_bytes());
                let mut padded = bytes;
                if padded.len() % 2 == 1 {
                    padded.push(0);
                }
                data_at += padded.len() as u32;
                data.extend(padded);
            }
        };
        let mut out = b"II*\0".to_vec();
        out.extend(ifd0_at.to_le_bytes());
        out.extend(3u16.to_le_bytes());
        entry(&mut out, 0x010F, make);
        entry(&mut out, 0x0110, model);
        out.extend(0x8769u16.to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(exif_at.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((exif.len() as u16).to_le_bytes());
        for (tag, text) in exif {
            entry(&mut out, *tag, text);
        }
        out.extend(0u32.to_le_bytes());
        out.extend(data);
        out
    }

    /// A tiny JPEG (8×8 grey) carrying an EXIF block: `make`, `model`,
    /// `DateTimeOriginal` `taken`, and `SubSecTimeOriginal` and
    /// `OffsetTimeOriginal` when given.
    pub(crate) fn jpeg_with_exif(
        make: &str,
        model: &str,
        taken: &str,
        subsec: Option<&str>,
        offset: Option<&str>,
    ) -> Vec<u8> {
        let mut exif = vec![(0x9003, taken)];
        exif.extend(offset.map(|o| (0x9011, o)));
        exif.extend(subsec.map(|s| (0x9291, s)));
        let block = tiff(make, model, &exif);
        let mut picture = Vec::new();
        image::DynamicImage::new_luma8(8, 8)
            .write_to(&mut Cursor::new(&mut picture), image::ImageFormat::Jpeg)
            .unwrap();
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend(u16::try_from(2 + 6 + block.len()).unwrap().to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(block);
        out.extend(&picture[2..]);
        out
    }

    #[test]
    fn a_jpeg_s_exif_says_when_and_with_which_camera() {
        let bytes = jpeg_with_exif(
            "Canon",
            "Canon EOS R5",
            "2026:06:01 12:34:56",
            Some("30"),
            Some("+02:00"),
        );
        let shot = shot(&bytes).expect("an EXIF block");
        assert_eq!(shot.maker, "Canon");
        assert_eq!(shot.model, "Canon EOS R5");
        assert_eq!(shot.taken.as_deref(), Some("2026:06:01 12:34:56"));
        assert_eq!(shot.subsec.as_deref(), Some("30"));
        assert_eq!(shot.offset.as_deref(), Some("+02:00"));
        // The header alone says the same.
        let head = header(&bytes).unwrap();
        assert!(head.len() < bytes.len());
        assert_eq!(super::shot(&head), Some(shot));
    }

    #[test]
    fn a_jpeg_without_exif_or_no_jpeg_says_nothing() {
        let mut plain = Vec::new();
        image::DynamicImage::new_luma8(8, 8)
            .write_to(&mut Cursor::new(&mut plain), image::ImageFormat::Jpeg)
            .unwrap();
        assert_eq!(shot(&plain), None);
        assert_eq!(shot(b"not a jpeg"), None);
        assert_eq!(header(b"\xFF\xD8\xFF\xE1\x00"), None);
        // Without sub-seconds or an offset: those read as nothing.
        let bare = jpeg_with_exif(
            "NIKON CORPORATION",
            "NIKON Z 8",
            "2026:06:01 12:34:56",
            None,
            None,
        );
        let shot = shot(&bare).unwrap();
        assert_eq!((shot.subsec, shot.offset), (None, None));
        assert_eq!(shot.model, "NIKON Z 8");
    }

    #[test]
    fn a_jpeg_file_is_dated_by_look_and_shot() {
        let dir = std::env::temp_dir().join(format!("helios-load-jpeg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("holiday-001.jpg");
        std::fs::write(
            &path,
            jpeg_with_exif(
                "Canon",
                "Canon EOS R5",
                "2026:06:01 12:34:56",
                Some("3"),
                None,
            ),
        )
        .unwrap();
        let read = crate::shot(&path).expect("read before the copy");
        assert_eq!(read.taken.as_deref(), Some("2026:06:01 12:34:56"));
        assert_eq!(read.subsec.as_deref(), Some("3"));
        let look = crate::look(&path).unwrap();
        assert!(look.preview.is_some());
        assert_eq!(look.shot, Some(read));
        // A PNG has no shot read here.
        let png = dir.join("a.png");
        image::DynamicImage::new_luma8(4, 4).save(&png).unwrap();
        assert_eq!(crate::shot(&png), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
