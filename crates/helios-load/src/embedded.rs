//! The JPEG streams a file embeds (a raw's previews and thumbnail, a
//! JPEG itself and its Exif thumbnail), found in its bytes, and their
//! decode with DCT scaling: a large preview decoded at 1/2, 1/4 or 1/8 of
//! its size straight from its coefficients, never decoded whole and then
//! scaled down.
//!
//! Decoding a JPEG at a fraction of its size by scaling its inverse DCT is
//! libjpeg's `scale_num` / `scale_denom`, which darktable's and
//! Lightroom's quick previews rely on; here it is `jpeg-decoder`'s
//! `Decoder::scale`.

use std::io::Cursor;

use image::RgbImage;

/// An embedded JPEG stream: where it starts, its size in pixels and its
/// colour components (1 for a grey stream, 3 or 4 for a colour one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Embedded {
    pub offset: usize,
    pub width: u32,
    pub height: u32,
    pub components: u8,
}

impl Embedded {
    /// Its long side, in pixels.
    pub fn long(&self) -> u32 {
        self.width.max(self.height)
    }

    /// A one-component stream: a grey picture, or no picture at all (a
    /// phone's HDR gain map, a depth map).
    pub fn grey(&self) -> bool {
        self.components == 1
    }
}

/// The baseline or progressive JPEG streams a file holds (a raw's
/// previews and thumbnail, a JPEG itself and its Exif thumbnail), found by
/// their start marker and checked up to their frame header. Lossless
/// streams (a raw's mosaic) are left out.
pub fn embedded_jpegs(bytes: &[u8]) -> Vec<Embedded> {
    let mut found = Vec::new();
    for offset in memchr::memmem::find_iter(bytes, b"\xFF\xD8\xFF") {
        if let Some((width, height, components)) = frame_size(&bytes[offset..])
            && width > 0
            && height > 0
        {
            found.push(Embedded {
                offset,
                width,
                height,
                components,
            });
        }
    }
    found
}

/// The streams a JPEG picture's own image holds: the picture itself (at
/// offset 0) and the Exif thumbnail inside its header, never an image
/// stored after it. A phone's JPEG appends further images to its picture,
/// listed by its Multi-Picture Format index (MPF, APP2) or its XMP
/// container: an Ultra HDR gain map (grey, one or three components, often
/// of another size), a depth map, a Motion Photo's frames. Taken for the
/// picture, a gain map showed a colour photo grey, at its own ratio.
///
/// A stream whose ratio is not the picture's (an Exif thumbnail with bands
/// above and below) is left out too: shown, it would be a picture of
/// another shape. `bytes` not starting with a JPEG stream: every stream
/// found ([`embedded_jpegs`]), as for a raw.
pub fn picture_streams(bytes: &[u8]) -> Vec<Embedded> {
    let found = embedded_jpegs(bytes);
    let Some(primary) = found.iter().find(|e| e.offset == 0).copied() else {
        return found;
    };
    let end = primary_end(bytes).unwrap_or(bytes.len());
    found
        .into_iter()
        .filter(|e| {
            e.offset < end && same_ratio((e.width, e.height), (primary.width, primary.height))
        })
        .collect()
}

/// The size of the picture the JPEG stream `bytes` starts with, from its
/// frame header (the head of the file is enough); `None` when it is no
/// JPEG stream.
pub fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    (bytes.get(..2)? == [0xFF, 0xD8]).then_some(())?;
    frame_size(bytes).map(|(w, h, _)| (w, h))
}

/// Whether two pictures (width, height) have the same ratio, within a
/// pixel's rounding of the smaller one (a 4080 × 3072 picture's 512 × 385
/// thumbnail does).
pub fn same_ratio(a: (u32, u32), b: (u32, u32)) -> bool {
    let (a, b) = if a.0.max(a.1) <= b.0.max(b.1) {
        (a, b)
    } else {
        (b, a)
    };
    let (aw, ah) = (f64::from(a.0), f64::from(a.1));
    let (bw, bh) = (f64::from(b.0), f64::from(b.1));
    if bw == 0.0 {
        return false;
    }
    // The small one's height, had it the large one's ratio.
    let expected = aw * bh / bw;
    (ah - expected).abs() <= 1.0 + ah * 0.01
}

/// Where the JPEG stream `bytes` starts with ends: just after its end
/// marker (EOI), found by walking its segments and the entropy-coded data
/// of its scans; `None` when it is no JPEG stream or is cut short. What
/// tells a picture's own image from the images stored after it.
pub fn primary_end(bytes: &[u8]) -> Option<usize> {
    (bytes.get(..2)? == [0xFF, 0xD8]).then_some(())?;
    let mut at = 2;
    loop {
        (*bytes.get(at)? == 0xFF).then_some(())?;
        let marker = *bytes.get(at + 1)?;
        match marker {
            // Fill bytes before a marker.
            0xFF => at += 1,
            0xD9 => return Some(at + 2),
            0x01 | 0xD0..=0xD7 => at += 2,
            _ => {
                let len = usize::from(u16::from_be_bytes([
                    *bytes.get(at + 2)?,
                    *bytes.get(at + 3)?,
                ]));
                (len >= 2).then_some(())?;
                at += 2 + len;
                if marker == 0xDA {
                    // The scan's entropy-coded data: up to the next marker
                    // that is neither a stuffed 0xFF (FF 00) nor a restart
                    // (FF D0–D7).
                    loop {
                        let next = at + memchr::memchr(0xFF, bytes.get(at..)?)?;
                        let after = *bytes.get(next + 1)?;
                        if after == 0x00 || after == 0xFF || (0xD0..=0xD7).contains(&after) {
                            at = next + if after == 0xFF { 1 } else { 2 };
                            continue;
                        }
                        at = next;
                        break;
                    }
                }
            }
        }
    }
}

/// Whether a JPEG's header (its segments before its first scan: the head
/// of the file is enough) says it stores further images after its
/// picture: a Multi-Picture Format index (APP2 `MPF`) or an XMP container
/// naming a gain map or other items (Ultra HDR's `hdrgm`, Google's
/// `GContainer`). What marks the files a reader taking the first JPEG
/// stream found large enough could have shown by another image.
pub fn has_secondary_images(head: &[u8]) -> bool {
    if head.get(..2) != Some(&[0xFF, 0xD8]) {
        return false;
    }
    let mut at = 2;
    while let (Some(&0xFF), Some(&marker)) = (head.get(at), head.get(at + 1)) {
        match marker {
            0xFF => at += 1,
            0xDA | 0xD9 => return false,
            0x01 | 0xD0..=0xD7 => at += 2,
            _ => {
                let Some(len) = head
                    .get(at + 2..at + 4)
                    .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
                else {
                    return false;
                };
                let body = head
                    .get(at + 4..(at + 2 + len).min(head.len()))
                    .unwrap_or(&[]);
                let says = match marker {
                    0xE2 => body.starts_with(b"MPF\0"),
                    0xE1 => {
                        body.starts_with(b"http://ns.adobe.com/xap/1.0/")
                            && [&b"hdrgm:"[..], b"GContainer"]
                                .iter()
                                .any(|n| memchr::memmem::find(body, n).is_some())
                    }
                    _ => false,
                };
                if says {
                    return true;
                }
                at += 2 + len;
            }
        }
    }
    false
}

/// A JPEG stream's size and component count from its baseline, extended
/// or progressive frame header; `None` when its markers do not read as a
/// JPEG's.
fn frame_size(jpeg: &[u8]) -> Option<(u32, u32, u8)> {
    let mut at = 2;
    for _ in 0..64 {
        if *jpeg.get(at)? != 0xFF {
            return None;
        }
        let mut marker = *jpeg.get(at + 1)?;
        // Fill bytes.
        while marker == 0xFF {
            at += 1;
            marker = *jpeg.get(at + 1)?;
        }
        match marker {
            0xC0..=0xC2 => {
                let h = u16::from_be_bytes([*jpeg.get(at + 5)?, *jpeg.get(at + 6)?]);
                let w = u16::from_be_bytes([*jpeg.get(at + 7)?, *jpeg.get(at + 8)?]);
                let components = *jpeg.get(at + 9)?;
                return Some((u32::from(w), u32::from(h), components));
            }
            0x01 | 0xD0..=0xD7 => at += 2,
            // Lossless, arithmetic or hierarchical frames (a raw's
            // mosaic, not a preview), or a stream with no frame header.
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD8..=0xDA | 0x00 => return None,
            _ => {
                let len = u16::from_be_bytes([*jpeg.get(at + 2)?, *jpeg.get(at + 3)?]);
                if len < 2 {
                    return None;
                }
                at += 2 + usize::from(len);
            }
        }
    }
    None
}

/// The streams to read for a picture `long` pixels on its long side, in
/// order: the colour ones before the grey ones, and among each the
/// smallest at least that large, else the largest there is. A phone's
/// JPEG carries grey streams beside its picture (an Ultra HDR gain map, a
/// depth map), smaller than the picture and large enough: taken first,
/// they would show a colour photo grey. A grey picture's only stream is
/// still read.
pub fn choose(found: &[Embedded], long: u32) -> Vec<Embedded> {
    let mut order: Vec<Embedded> = found.to_vec();
    // Large enough first, smallest first; then the rest, largest first.
    order.sort_by_key(|e| {
        let (rank, size) = if e.long() >= long {
            (0, e.long())
        } else {
            (1, u32::MAX - e.long())
        };
        (e.grey(), rank, size)
    });
    order
}

/// Decodes the JPEG stream `jpeg` starts with at the smallest DCT scale
/// (1, 1/2, 1/4 or 1/8) that keeps its long side at least `long` pixels,
/// as 8-bit RGB: a 6048 px preview asked at least 2560 px long is decoded
/// at 3024 px, a quarter of the inverse DCT's work. Never scaled up: a
/// stream shorter than `long` is decoded whole.
///
/// # Errors
/// The stream does not decode.
pub fn decode_scaled(jpeg: &[u8], long: u32) -> Result<RgbImage, String> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(jpeg));
    decoder.read_info().map_err(|e| e.to_string())?;
    let info = decoder.info().ok_or("no frame header")?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    let ratio = f64::from(long) / f64::from(w.max(h).max(1));
    if ratio < 1.0 {
        let want = |v: u32| ((f64::from(v) * ratio).ceil() as u16).max(1);
        decoder.scale(want(w), want(h)).map_err(|e| e.to_string())?;
    }
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let info = decoder.info().ok_or("no frame header")?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    let rgb = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => pixels,
        jpeg_decoder::PixelFormat::L8 => pixels.iter().flat_map(|&v| [v, v, v]).collect(),
        jpeg_decoder::PixelFormat::L16 => pixels
            .chunks_exact(2)
            .flat_map(|v| [v[0], v[0], v[0]])
            .collect(),
        jpeg_decoder::PixelFormat::CMYK32 => pixels
            .chunks_exact(4)
            .flat_map(|p| {
                let k = u16::from(p[3]);
                [0, 1, 2].map(|c| ((u16::from(p[c]) * k) / 255) as u8)
            })
            .collect(),
    };
    RgbImage::from_raw(w, h, rgb).ok_or_else(|| "a short JPEG decode".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 128]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn a_stream_is_decoded_at_the_smallest_scale_still_long_enough() {
        let file = jpeg(640, 400);
        // 1/4 is 160 long, 1/8 would be 80: at least 100 asked.
        assert_eq!(decode_scaled(&file, 100).unwrap().dimensions(), (160, 100));
        // 1/2 is 320: at least 200 asked.
        assert_eq!(decode_scaled(&file, 200).unwrap().dimensions(), (320, 200));
        // Never up.
        assert_eq!(decode_scaled(&file, 4000).unwrap().dimensions(), (640, 400));
    }

    /// A JPEG segment: `marker`, its length, `body`.
    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn a_picture_s_streams_leave_out_the_images_stored_after_it() {
        let primary = jpeg(640, 480);
        let end = primary_end(&primary).unwrap();
        assert_eq!(end, primary.len());
        // An Ultra HDR file: an MPF index in the header, a gain map in
        // three components appended, of another ratio.
        let mut file = primary[..2].to_vec();
        file.extend(segment(0xE2, b"MPF\0MM\0*\0"));
        file.extend_from_slice(&primary[2..]);
        let at = file.len();
        file.extend(jpeg(320, 80));
        assert!(has_secondary_images(&file));
        assert!(!has_secondary_images(&primary));
        assert_eq!(primary_end(&file), Some(at));
        assert_eq!(embedded_jpegs(&file).len(), 2);
        let mine = picture_streams(&file);
        assert_eq!(mine.len(), 1, "{mine:?}");
        assert_eq!((mine[0].offset, mine[0].width), (0, 640));
        // Named by XMP alone.
        let mut xmp = primary[..2].to_vec();
        xmp.extend(segment(
            0xE1,
            b"http://ns.adobe.com/xap/1.0/\0<x hdrgm:Version=\"1.0\"/>",
        ));
        xmp.extend_from_slice(&primary[2..]);
        assert!(has_secondary_images(&xmp));
        // Bytes that are no JPEG: every stream, as a raw's.
        let mut raw = vec![0u8; 16];
        raw.extend(jpeg(160, 100));
        assert_eq!(picture_streams(&raw).len(), 1);
    }

    #[test]
    fn ratios_match_within_a_pixel() {
        assert!(same_ratio((512, 384), (4080, 3072)));
        assert!(same_ratio((512, 385), (4080, 3072)));
        assert!(!same_ratio((512, 288), (4080, 3072)));
        assert!(!same_ratio((1020, 192), (4080, 3072)));
    }

    #[test]
    fn the_smallest_colour_stream_long_enough_is_chosen_first() {
        let (small, large) = (jpeg(160, 100), jpeg(640, 400));
        let mut file = vec![0u8; 16];
        file.extend_from_slice(&small);
        file.extend_from_slice(&large);
        let found = embedded_jpegs(&file);
        assert_eq!(found.len(), 2);
        assert_eq!(choose(&found, 150)[0].width, 160);
        assert_eq!(choose(&found, 300)[0].width, 640);
        assert_eq!(choose(&found, 1000)[0].width, 640);
    }
}
