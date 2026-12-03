//! Reading the XML of a darktable sidecar.

use std::io::Read;

use base64::Engine as _;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::Serialize;

/// One entry of the history stack.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HistoryItem {
    pub num: u32,
    pub operation: String,
    pub enabled: bool,
    /// The version of the module's params layout.
    pub modversion: u32,
    /// The params struct as darktable wrote it, decompressed.
    #[serde(skip)]
    pub params: Vec<u8>,
    pub multi_name: String,
    pub multi_priority: u32,
    /// The item's place in the pipe, in sidecars older than `xmp_version` 4.
    pub iop_order: Option<f64>,
    /// The version of the blend params' layout, when the item has some.
    pub blendop_version: Option<u32>,
    /// The blend params as darktable wrote them, decompressed.
    #[serde(skip)]
    pub blendop_params: Vec<u8>,
    /// Every attribute of the item as the sidecar spells it, params in
    /// their own encoding: what writes the item back unchanged.
    #[serde(skip)]
    pub attributes: Vec<(String, String)>,
    /// Why the item could not be read in full. It stays in the history,
    /// in its place, and is never applied.
    pub unreadable: Option<String>,
    /// Not in the file: added as darktable adds it when it reads the
    /// sidecar (see [`Sidecar::parse`]). Never written back.
    pub inserted: bool,
}

/// darktable's highlights params (version 4) for the clip method, and blend
/// params that do not blend, as `src/common/exif.cc` inserts them.
const CLIP_HIGHLIGHTS: &str = "000000000000803f00000000000000000000803f000000001e00000006000000cdcccc3e000000400000000000000000";
const NO_BLEND: &str = "gz11eJxjYGBgkGAAgRNODGiAEV0AJ2iwh+CRyscOAAdeGQQ=";

impl HistoryItem {
    /// An attribute as the sidecar spells it.
    pub fn attribute(&self, key: &str) -> Option<&str> {
        get(&self.attributes, key)
    }

    /// The instance's name as people gave it: empty for the names
    /// darktable gives the instances its automatic presets add
    /// (`_builtin_auto`, `_builtin_scene-referred default`...).
    pub fn instance_name(&self) -> &str {
        if self.multi_name.starts_with("_builtin_") {
            ""
        } else {
            &self.multi_name
        }
    }

    /// The item as people name it: its operation, its instance's name or
    /// number when it is not the first, and its params version.
    pub fn label(&self) -> String {
        let instance = if !self.instance_name().is_empty() {
            format!(" {}", self.instance_name())
        } else if self.multi_priority > 0 {
            format!(" {}", self.multi_priority)
        } else {
            String::new()
        };
        format!("{}{instance} v{}", self.operation, self.modversion)
    }
}

/// What a sidecar says about an image and its edit.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sidecar {
    /// The file the edit is for.
    pub derived_from: Option<String>,
    pub rating: Option<i64>,
    /// How many history items are applied (the rest were undone).
    pub history_end: Option<u32>,
    /// The version of darktable's sidecar format.
    pub xmp_version: Option<u32>,
    /// darktable's built-in pipe order, by number (see [`crate::iop_order`]).
    pub iop_order_version: Option<u32>,
    /// A pipe order spelled out: operation and instance pairs.
    pub iop_order_list: Option<String>,
    /// The name darktable shows for this version of the image, if any.
    pub version_name: Option<String>,
    /// Where the photo was taken (`exif:GPSLatitude`, `exif:GPSLongitude`,
    /// `exif:GPSAltitude`), when the sidecar says it and it can be read;
    /// the ranges are not checked here.
    pub gps: Option<Gps>,
    pub history: Vec<HistoryItem>,
    /// The drawn masks' history (`darktable:masks_history`), every form
    /// of every item that changed them (see [`crate::drawn::in_force`]).
    pub masks: Vec<crate::drawn::Form>,
    /// Why the masks' history could not be read, if it could not.
    pub masks_unreadable: Option<String>,
}

/// A position a sidecar holds: latitude and longitude in decimal degrees,
/// north and east positive, the altitude in metres above sea level.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Gps {
    pub lat: f64,
    pub lon: f64,
    pub alt: Option<f64>,
}

impl Gps {
    /// The position in a `rdf:Description`'s attributes, as darktable
    /// writes it (`dt_set_xmp_exif_geotag`) and reads it
    /// (`dt_util_gps_string_to_number`); `None` without a latitude and a
    /// longitude it can read.
    fn of(attrs: &[(String, String)]) -> Option<Gps> {
        let lat = gps_coordinate(get(attrs, "exif:GPSLatitude")?)?;
        let lon = gps_coordinate(get(attrs, "exif:GPSLongitude")?)?;
        let alt = get(attrs, "exif:GPSAltitude")
            .and_then(|a| gps_altitude(a, get(attrs, "exif:GPSAltitudeRef")));
        Some(Gps { lat, lon, alt })
    }
}

/// An XMP GPS coordinate (`exif:GPSLatitude`): `DDD,MM.mmk` (what
/// darktable writes), `DDD,MM,SSk` or plain decimal degrees, where `k`
/// is the hemisphere, `S` and `W` negative; `None` when it is none of
/// these.
pub fn gps_coordinate(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, negative) = match text.chars().last()?.to_ascii_uppercase() {
        'N' | 'E' => (&text[..text.len() - 1], false),
        'S' | 'W' => (&text[..text.len() - 1], true),
        _ => (text, false),
    };
    let parts: Vec<f64> = number
        .split(',')
        .map(|p| p.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    let value = match parts.as_slice() {
        [d] => *d,
        [d, m] if (0.0..60.0).contains(m) => d + m / 60.0,
        [d, m, s] if (0.0..60.0).contains(m) && (0.0..60.0).contains(s) => {
            d + m / 60.0 + s / 3600.0
        }
        _ => return None,
    };
    Some(if negative { -value } else { value })
}

/// An XMP GPS altitude (`exif:GPSAltitude`), a rational such as
/// `1702/10` or a plain number, in metres; below sea level when its
/// reference (`exif:GPSAltitudeRef`) is `1`. `None` when unreadable.
pub fn gps_altitude(text: &str, reference: Option<&str>) -> Option<f64> {
    let text = text.trim();
    let value = match text.split_once('/') {
        Some((n, d)) => {
            let (n, d) = (n.trim().parse::<f64>().ok()?, d.trim().parse::<f64>().ok()?);
            (d != 0.0).then(|| n / d)?
        }
        None => text.parse::<f64>().ok()?,
    };
    if !value.is_finite() {
        return None;
    }
    Some(if reference.map(str::trim) == Some("1") {
        -value.abs()
    } else {
        value
    })
}

/// darktable's params encoding: hex, or `gz` + two digits + base64 of zlib data.
pub fn decode_params(text: &str) -> Result<Vec<u8>, String> {
    if let Some(rest) = text.strip_prefix("gz") {
        let data = rest.get(2..).ok_or("`gz` params without data")?;
        let packed = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| format!("params: {e}"))?;
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(&packed[..])
            .read_to_end(&mut out)
            .map_err(|e| format!("params: {e}"))?;
        Ok(out)
    } else {
        if !text.len().is_multiple_of(2) {
            return Err(format!("params: odd hex length {}", text.len()));
        }
        (0..text.len())
            .step_by(2)
            .map(|i| {
                text.get(i..i + 2)
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(|| format!("params: `{}` is not hex", &text[i..]))
            })
            .collect()
    }
}

fn attributes(e: &BytesStart) -> Result<Vec<(String, String)>, String> {
    e.attributes()
        .map(|a| {
            let a = a.map_err(|e| e.to_string())?;
            let key = a.key.as_ref().to_string();
            let value = a
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|e| e.to_string())?
                .into_owned();
            Ok((key, value))
        })
        .collect()
}

fn get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn number<T: std::str::FromStr>(
    attrs: &[(String, String)],
    key: &str,
) -> Result<Option<T>, String> {
    get(attrs, key)
        .map(|v| {
            v.parse()
                .map_err(|_| format!("`{key}`: `{v}` is not a number"))
        })
        .transpose()
}

/// Reads a history item. An item darktable could not have written (an
/// attribute missing or not a number, params that do not decode) is kept
/// with what could be read and the reason: dropping it would shift
/// `history_end` onto other items.
pub(crate) fn item(attrs: Vec<(String, String)>, position: usize) -> HistoryItem {
    let mut problems: Vec<String> = Vec::new();
    let mut read = |key: &str| -> Option<u32> {
        number(&attrs, key).unwrap_or_else(|e| {
            problems.push(e);
            None
        })
    };
    let num = read("darktable:num");
    let modversion = read("darktable:modversion");
    let multi_priority = read("darktable:multi_priority");
    let blendop_version = read("darktable:blendop_version");
    let iop_order = number(&attrs, "darktable:iop_order").unwrap_or_else(|e| {
        problems.push(e);
        None
    });
    let operation = get(&attrs, "darktable:operation").unwrap_or("").to_string();
    if operation.is_empty() {
        problems.push("no `darktable:operation`".into());
    }
    if get(&attrs, "darktable:modversion").is_none() {
        problems.push("no `darktable:modversion`".into());
    }
    let params = get(&attrs, "darktable:params")
        .ok_or_else(|| "no `darktable:params`".to_string())
        .and_then(decode_params)
        .unwrap_or_else(|e| {
            problems.push(e);
            Vec::new()
        });
    let blendop_params = get(&attrs, "darktable:blendop_params")
        .map(|text| {
            decode_params(text).unwrap_or_else(|e| {
                problems.push(format!("blend {e}"));
                Vec::new()
            })
        })
        .unwrap_or_default();
    HistoryItem {
        // Without a number, the item keeps its place in the document.
        num: num.unwrap_or_else(|| u32::try_from(position).unwrap_or(u32::MAX)),
        enabled: get(&attrs, "darktable:enabled") == Some("1"),
        modversion: modversion.unwrap_or(0),
        params,
        multi_name: get(&attrs, "darktable:multi_name")
            .unwrap_or("")
            .to_string(),
        multi_priority: multi_priority.unwrap_or(0),
        iop_order,
        blendop_version,
        blendop_params,
        operation,
        unreadable: (!problems.is_empty()).then(|| problems.join("; ")),
        attributes: attrs,
        inserted: false,
    }
}

/// The highlights item darktable adds to older raw edits.
fn clip_highlights() -> HistoryItem {
    let attrs = [
        ("darktable:num", "1"),
        ("darktable:operation", "highlights"),
        ("darktable:enabled", "1"),
        ("darktable:modversion", "4"),
        ("darktable:params", CLIP_HIGHLIGHTS),
        ("darktable:multi_name", ""),
        ("darktable:multi_priority", "0"),
        ("darktable:blendop_version", "13"),
        ("darktable:blendop_params", NO_BLEND),
    ];
    let mut item = item(
        attrs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
        0,
    );
    item.inserted = true;
    item
}

impl Sidecar {
    /// Reads a sidecar's text. Only XML that cannot be read fails: a
    /// history item that cannot be read is kept, marked (see
    /// [`HistoryItem::unreadable`]).
    pub fn parse(xml: &str) -> Result<Sidecar, String> {
        let mut reader = Reader::from_str(xml);
        let mut sidecar = Sidecar::default();
        let mut in_history = false;
        loop {
            let event = reader.read_event().map_err(|e| format!("XMP: {e}"))?;
            match event {
                Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "rdf:Description" => {
                    let attrs = attributes(&e)?;
                    sidecar.derived_from = get(&attrs, "xmpMM:DerivedFrom").map(str::to_string);
                    sidecar.rating = number(&attrs, "xmp:Rating")?;
                    sidecar.history_end = number(&attrs, "darktable:history_end")?;
                    sidecar.xmp_version = number(&attrs, "darktable:xmp_version")?;
                    sidecar.iop_order_version = number(&attrs, "darktable:iop_order_version")?;
                    sidecar.iop_order_list =
                        get(&attrs, "darktable:iop_order_list").map(str::to_string);
                    sidecar.version_name =
                        get(&attrs, "darktable:version_name").map(str::to_string);
                    sidecar.gps = Gps::of(&attrs);
                }
                Event::Start(e) if e.name().as_ref() == "darktable:history" => in_history = true,
                Event::End(e) if e.name().as_ref() == "darktable:history" => in_history = false,
                Event::Start(e) | Event::Empty(e)
                    if in_history && e.name().as_ref() == "rdf:li" =>
                {
                    let position = sidecar.history.len();
                    sidecar.history.push(item(attributes(&e)?, position));
                }
                Event::Eof => break,
                _ => {}
            }
        }
        // A stable sort: items with the same number keep the document's order.
        sidecar.history.sort_by_key(|i| i.num);
        match crate::drawn::read(xml) {
            Ok(forms) => sidecar.masks = forms,
            Err(e) => sidecar.masks_unreadable = Some(e),
        }
        sidecar.add_implicit_highlights();
        Ok(sidecar)
    }

    /// darktable's rule for sidecars older than `xmp_version` 5, which did
    /// not record modules left at their defaults: a raw edit (it has
    /// rawprepare) without highlights gets highlights with the clip method,
    /// the default of the time, not today's. darktable puts it second,
    /// after the first item, and moves the history end one further
    /// (`dt_exif_xmp_read_data`). The item is marked [`HistoryItem::inserted`].
    pub(crate) fn add_implicit_highlights(&mut self) {
        let has = |op: &str| self.history.iter().any(|i| i.operation == op);
        if self.xmp_version.unwrap_or(0) >= 5 || !has("rawprepare") || has("highlights") {
            return;
        }
        let len = u32::try_from(self.history.len()).unwrap_or(u32::MAX);
        let at = self.history.len().min(1);
        self.history.insert(at, clip_highlights());
        if let Some(end) = self.history_end {
            self.history_end = Some(end.min(len).saturating_add(1));
        }
    }

    /// The items in force: those before `history_end`, the last one of each
    /// module instance (operation and instance priority), in history order.
    /// darktable runs them in pipe order: see [`Sidecar::in_pipe_order`].
    pub fn effective(&self) -> Vec<&HistoryItem> {
        let end = self.history_end.unwrap_or(u32::MAX) as usize;
        let applied: Vec<&HistoryItem> = self.history.iter().take(end).collect();
        let mut out: Vec<&HistoryItem> = Vec::new();
        for item in applied {
            out.retain(|i| {
                !(i.operation == item.operation && i.multi_priority == item.multi_priority)
            });
            out.push(item);
        }
        out
    }

    /// How darktable turns the image this sidecar edits (its orientation
    /// bits, `dt_image_orientation_t`), given the image's own (`image`,
    /// from its EXIF tag: [`crate::drawn::exif_orientation`]). darktable's
    /// `flip` decides (`commit_params` in `src/iop/flip.c`): its
    /// `orientation` param, or the image's when it is -1 (`auto`, the
    /// default); a disabled `flip` does not turn the image, and a history
    /// without one runs it at its default, the image's. A `flip` whose
    /// params cannot be read (an older layout) is taken as its default,
    /// as the import leaves it.
    pub fn orientation(&self, image: u8) -> u8 {
        let flip = self
            .effective()
            .into_iter()
            .find(|i| i.operation == "flip" && i.multi_priority == 0);
        let Some(flip) = flip else {
            return image;
        };
        if !flip.enabled {
            return 0;
        }
        match (flip.modversion, flip.params.get(..4)) {
            (2, Some(b)) if flip.unreadable.is_none() => {
                match i32::from_le_bytes([b[0], b[1], b[2], b[3]]) {
                    o @ 0..=7 => o as u8,
                    _ => image,
                }
            }
            _ => image,
        }
    }

    /// The items in force, in the order darktable runs them.
    pub fn in_pipe_order(&self) -> crate::iop_order::Arranged<'_> {
        crate::iop_order::arrange(self)
    }
}

#[cfg(test)]
mod gps_tests {
    use super::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn coordinates_read_in_the_forms_darktable_writes_and_reads() {
        // darktable's own: degrees, then minutes with a fraction.
        assert!(close(gps_coordinate("45,30.123000N"), 45.0 + 30.123 / 60.0));
        assert!(close(
            gps_coordinate("4,50.142000W"),
            -(4.0 + 50.142 / 60.0)
        ));
        assert!(close(
            gps_coordinate("33,52,30S"),
            -(33.0 + 52.0 / 60.0 + 0.5 / 60.0)
        ));
        assert!(close(gps_coordinate("45.764"), 45.764));
        for bad in ["", "N", "45,61N", "a,b", "1,2,3,4N"] {
            assert_eq!(gps_coordinate(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_altitude_is_a_rational_below_sea_level_by_its_reference() {
        assert!(close(gps_altitude("1702/10", Some("0")), 170.2));
        assert!(close(gps_altitude("25/10", Some("1")), -2.5));
        assert!(close(gps_altitude("12", None), 12.0));
        assert_eq!(gps_altitude("5/0", None), None);
        assert_eq!(gps_altitude("high", None), None);
    }

    #[test]
    fn a_sidecar_gives_its_position() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/" xmp:Rating="2"
   exif:GPSVersionID="2.2.0.0" exif:GPSLongitude="4,50.142000E" exif:GPSLatitude="45,45.840000N"
   exif:GPSAltitudeRef="0" exif:GPSAltitude="1700/10" xmlns:xmp="http://ns.adobe.com/xap/1.0/"/>
 </rdf:RDF></x:xmpmeta>"#;
        let gps = Sidecar::parse(xml).unwrap().gps.unwrap();
        assert!(close(Some(gps.lat), 45.764));
        assert!(close(Some(gps.lon), 4.8357));
        assert!(close(gps.alt, 170.0));
        // None without both coordinates.
        let half = xml.replace(r#"exif:GPSLatitude="45,45.840000N""#, "");
        assert_eq!(Sidecar::parse(&half).unwrap().gps, None);
    }
}
