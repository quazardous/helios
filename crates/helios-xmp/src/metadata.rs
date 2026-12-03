//! Writing a photo's metadata into its sidecar, and reading it back
//! (`docs/design/library.md`, L14 and choice L-C3).
//!
//! Helios merges its metadata into darktable's sidecar, `photo.ext.xmp`,
//! created when there is none, so darktable, digiKam and the other
//! applications reading that name see Helios's marks. [`merge`] replaces
//! only the properties Helios owns ([`OWNED`]); every other byte of an
//! existing file stays as it was: darktable's history, masks, pipe order
//! and its other properties, and anything other applications wrote.
//!
//! What Helios writes, as darktable reads it (`dt_exif_xmp_read` in
//! darktable's `src/common/exif.cc`):
//!
//! - `xmp:Rating`: 0 to 5 stars, -1 for a rejected photo;
//! - the colour labels: `darktable:colorlabels` (0 red to 4 purple), and
//!   `xmp:Label` (`Red`…) when the photo has exactly one. darktable reads
//!   `xmp:Label` first and then ignores its own list, so a photo with
//!   several labels has no `xmp:Label`;
//! - `dc:title`, `dc:description`, `dc:creator`, `dc:rights`;
//! - the keywords: `lr:hierarchicalSubject` holds their paths
//!   (`Animals|Dog`), `dc:subject` their last part and their synonyms,
//!   flat, as Lightroom writes them;
//! - `tiff:Orientation`: the file's EXIF orientation composed with the
//!   quarter turns given in the library. darktable does not read it (its
//!   `flip` module turns the image), digiKam and Lightroom do.
//!
//! A property Helios owns and the photo does not have is removed: after a
//! save, the file says what the library says. Properties are found by the
//! prefixes darktable and Adobe write (`xmp:`, `dc:`, `lr:`, `tiff:`,
//! `darktable:`); a file binding one of them to another namespace is
//! refused rather than written wrong.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// The namespaces Helios writes into, by the prefix it writes them with.
pub const NAMESPACES: [(&str, &str); 5] = [
    ("xmp", "http://ns.adobe.com/xap/1.0/"),
    ("dc", "http://purl.org/dc/elements/1.1/"),
    ("lr", "http://ns.adobe.com/lightroom/1.0/"),
    ("tiff", "http://ns.adobe.com/tiff/1.0/"),
    ("darktable", "http://darktable.sf.net/"),
];

/// The properties Helios owns in a sidecar: written from the library,
/// replaced or removed on each save. Nothing else is touched.
pub const OWNED: [&str; 10] = [
    "xmp:Rating",
    "xmp:Label",
    "tiff:Orientation",
    "darktable:colorlabels",
    "dc:title",
    "dc:description",
    "dc:creator",
    "dc:rights",
    "dc:subject",
    "lr:hierarchicalSubject",
];

/// The colour labels, in darktable's order (`darktable:colorlabels`
/// numbers them from 0), as the library names them.
pub const LABELS: [&str; 5] = ["red", "yellow", "green", "blue", "purple"];

/// `xmp:Label`'s words for [`LABELS`].
const LABEL_WORDS: [&str; 5] = ["Red", "Yellow", "Green", "Blue", "Purple"];

/// What Helios writes into a sidecar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// 0 to 5 stars, -1 for a rejected photo (as darktable).
    pub rating: Option<i8>,
    /// Colour labels by their library names ([`LABELS`]); others are
    /// left out.
    pub labels: Vec<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub creator: Option<String>,
    pub rights: Option<String>,
    /// The keywords' paths, parts separated by `|`.
    pub keywords: Vec<String>,
    /// The keywords' synonyms, flat in `dc:subject` only.
    pub synonyms: Vec<String>,
    /// The EXIF orientation tag (1 to 8) the photo is seen with.
    pub orientation: Option<u8>,
}

impl Metadata {
    /// The words of `dc:subject`: each keyword's last part, then the
    /// synonyms, each once.
    pub fn subject(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let leaves = self
            .keywords
            .iter()
            .filter_map(|k| k.rsplit('|').next())
            .map(str::trim);
        for word in leaves.chain(self.synonyms.iter().map(|s| s.trim())) {
            if !word.is_empty() && !out.iter().any(|w| w == word) {
                out.push(word.to_string());
            }
        }
        out
    }
}

/// A new sidecar holding nothing yet, for `file` (the image's file name,
/// `xmpMM:DerivedFrom` as darktable writes it): what [`merge`] fills when
/// the photo has no sidecar.
pub fn empty(file: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Helios\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
         <rdf:Description rdf:about=\"\"\n    \
         xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\"\n   \
         xmpMM:DerivedFrom=\"{}\">\n  \
         </rdf:Description>\n \
         </rdf:RDF>\n\
         </x:xmpmeta>\n",
        escape(file)
    )
}

/// An edit of the text: the bytes `start..end` replaced by `with`.
struct Edit {
    start: usize,
    end: usize,
    with: String,
}

/// An `rdf:Description` element of the document.
struct Description {
    /// Where its start tag begins and ends (after `>`).
    start: usize,
    tag_end: usize,
    /// Where its end tag begins; `None` for an empty element.
    close: Option<usize>,
    /// The namespaces bound where its start tag ends, its own included.
    bound: Vec<(String, String)>,
}

fn position(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX)
}

/// The namespace declarations of a start tag.
fn declarations(e: &BytesStart) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|e| format!("XMP: {e}"))?;
        if let Some(prefix) = a.key.as_ref().strip_prefix("xmlns:") {
            let uri = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|e| format!("XMP: {e}"))?;
            out.push((prefix.to_string(), uri.into_owned()));
        }
    }
    Ok(out)
}

/// Merges `meta` into the sidecar `xml`: the [`OWNED`] properties are
/// replaced (or removed when `meta` has none), everything else is kept
/// byte for byte. The properties are written into the first
/// `rdf:Description`; owned ones found in later descriptions are removed.
///
/// # Errors
/// The text is not XML, has no `rdf:Description`, or binds a prefix
/// Helios writes with to another namespace.
pub fn merge(xml: &str, meta: &Metadata) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut edits: Vec<Edit> = Vec::new();
    let mut descriptions: Vec<Description> = Vec::new();
    // The namespaces each open element binds.
    let mut scopes: Vec<Vec<(String, String)>> = Vec::new();
    // The depth inside the description being read, if any.
    let mut inside: Option<usize> = None;
    loop {
        let before = position(&reader);
        let event = reader.read_event().map_err(|e| format!("XMP: {e}"))?;
        let after = position(&reader);
        match event {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "rdf:Description" => {
                let empty = after >= 2 && xml.as_bytes().get(after - 2) == Some(&b'/');
                let own = declarations(&e)?;
                let mut bound: Vec<(String, String)> = scopes.iter().flatten().cloned().collect();
                bound.extend(own.iter().cloned());
                descriptions.push(Description {
                    start: before,
                    tag_end: after,
                    close: None,
                    bound,
                });
                if !empty {
                    scopes.push(own);
                    inside = Some(scopes.len());
                }
            }
            Event::Start(e)
                if inside == Some(scopes.len()) && OWNED.contains(&e.name().as_ref()) =>
            {
                let name = e.name().as_ref().to_string();
                reader
                    .read_to_end(quick_xml::name::QName(&name))
                    .map_err(|e| format!("XMP: {e}"))?;
                edits.push(removal(xml, before, position(&reader)));
            }
            Event::Empty(e)
                if inside == Some(scopes.len()) && OWNED.contains(&e.name().as_ref()) =>
            {
                edits.push(removal(xml, before, after));
            }
            Event::Start(e) => scopes.push(declarations(&e)?),
            Event::End(e) => {
                if inside == Some(scopes.len()) && e.name().as_ref() == "rdf:Description" {
                    if let Some(d) = descriptions.last_mut() {
                        d.close = Some(before);
                    }
                    inside = None;
                }
                scopes.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let Some(first) = descriptions.first() else {
        return Err("XMP: no `rdf:Description`".into());
    };
    for (prefix, uri) in NAMESPACES {
        if let Some((_, other)) = first.bound.iter().rev().find(|(p, _)| p == prefix)
            && other != uri
        {
            return Err(format!(
                "XMP: the prefix `{prefix}` is bound to `{other}`, not `{uri}`"
            ));
        }
    }

    let (attributes, elements) = properties(meta);
    let indent = line_indent(xml, first.start);
    for (n, d) in descriptions.iter().enumerate() {
        let tag = &xml[d.start..d.tag_end];
        let mut kept = without_owned(tag);
        if n == 0 {
            let attr_indent = attribute_indent(tag).unwrap_or_else(|| format!("{indent}   "));
            let mut added = String::new();
            for (prefix, uri) in NAMESPACES {
                let used = attributes
                    .iter()
                    .any(|(k, _)| k.starts_with(&format!("{prefix}:")))
                    || elements
                        .iter()
                        .any(|e| e.starts_with(&format!("<{prefix}:")));
                if used && !first.bound.iter().any(|(p, _)| p == prefix) {
                    added.push_str(&format!("\n{attr_indent}xmlns:{prefix}=\"{uri}\""));
                }
            }
            for (key, value) in &attributes {
                added.push_str(&format!("\n{attr_indent}{key}=\"{}\"", escape(value)));
            }
            let closing = if kept.ends_with("/>") { 2 } else { 1 };
            let body = kept[..kept.len() - closing].trim_end().to_string();
            let child = format!("{indent} ");
            let block: String = elements
                .iter()
                .map(|e| {
                    e.lines()
                        .map(|l| format!("\n{child}{l}"))
                        .collect::<String>()
                })
                .collect();
            kept = match (d.close, block.is_empty()) {
                // An empty description given elements gets an end tag.
                (None, false) => format!("{body}{added}>{block}\n{indent}</rdf:Description>"),
                (None, true) => format!("{body}{added}/>"),
                (Some(close), _) => {
                    if !block.is_empty() {
                        let at = xml[..close].trim_end().len();
                        edits.push(Edit {
                            start: at,
                            end: at,
                            with: block,
                        });
                    }
                    format!("{body}{added}>")
                }
            };
        }
        if kept != tag {
            edits.push(Edit {
                start: d.start,
                end: d.tag_end,
                with: kept,
            });
        }
    }
    Ok(apply(xml, edits))
}

/// Removes `start..end` and the blank before it (the line the element
/// was on).
fn removal(xml: &str, start: usize, end: usize) -> Edit {
    let start = xml[..start].trim_end().len();
    Edit {
        start,
        end,
        with: String::new(),
    }
}

fn apply(xml: &str, mut edits: Vec<Edit>) -> String {
    // Stable: an insertion and a removal at the same place keep their
    // order of discovery, removals of later descriptions after.
    edits.sort_by_key(|e| e.start);
    let mut out = String::with_capacity(xml.len() + 1024);
    let mut at = 0;
    for e in edits {
        if e.start < at {
            continue;
        }
        out.push_str(&xml[at..e.start]);
        out.push_str(&e.with);
        at = e.end;
    }
    out.push_str(&xml[at..]);
    out
}

/// The blanks before the element starting at `at`, on its line.
fn line_indent(xml: &str, at: usize) -> String {
    let line = &xml[xml[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    line.chars().take_while(|c| c.is_whitespace()).collect()
}

/// The blanks the tag's attributes are indented with, when they are on
/// lines of their own.
fn attribute_indent(tag: &str) -> Option<String> {
    let last = tag.rfind('\n')?;
    Some(
        tag[last + 1..]
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect(),
    )
}

/// The attributes of a start tag as it spells them: (blank before, name,
/// whole attribute) spans, by byte offset in the tag.
fn attribute_spans(tag: &str) -> Vec<(usize, usize, String)> {
    let bytes = tag.as_bytes();
    let mut out = Vec::new();
    // Past the element's name.
    let mut i = tag
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(tag.len());
    loop {
        let blank = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = tag[name_start..i].to_string();
        while i < bytes.len() && bytes[i] != b'"' && bytes[i] != b'\'' {
            i += 1;
        }
        let Some(&quote) = bytes.get(i) else { break };
        i += 1;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        i += 1;
        out.push((blank, i.min(bytes.len()), name));
    }
    out
}

/// The start tag without the [`OWNED`] properties written as attributes.
fn without_owned(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len());
    let mut at = 0;
    for (start, end, name) in attribute_spans(tag) {
        if OWNED.contains(&name.as_str()) {
            out.push_str(&tag[at..start]);
            at = end;
        }
    }
    out.push_str(&tag[at..]);
    out
}

/// What `meta` writes: the attributes, then the elements, in darktable's
/// layout (one blank per level).
fn properties(meta: &Metadata) -> (Vec<(String, String)>, Vec<String>) {
    let mut attributes: Vec<(String, String)> = Vec::new();
    if let Some(rating) = meta.rating {
        attributes.push(("xmp:Rating".into(), rating.to_string()));
    }
    let labels: Vec<usize> = LABELS
        .iter()
        .enumerate()
        .filter(|(_, l)| meta.labels.iter().any(|m| m == *l))
        .map(|(n, _)| n)
        .collect();
    if let [one] = labels[..] {
        attributes.push(("xmp:Label".into(), LABEL_WORDS[one].into()));
    }
    if let Some(o) = meta.orientation.filter(|o| (1..=8).contains(o)) {
        attributes.push(("tiff:Orientation".into(), o.to_string()));
    }
    let mut elements = Vec::new();
    if !labels.is_empty() {
        let items: Vec<String> = labels.iter().map(ToString::to_string).collect();
        elements.push(list("darktable:colorlabels", "rdf:Seq", &items));
    }
    for (name, value) in [
        ("dc:title", &meta.title),
        ("dc:description", &meta.description),
        ("dc:rights", &meta.rights),
    ] {
        if let Some(text) = value.as_deref().filter(|t| !t.is_empty()) {
            elements.push(format!(
                "<{name}>\n <rdf:Alt>\n  <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n </rdf:Alt>\n</{name}>",
                escape(text)
            ));
        }
    }
    if let Some(creator) = meta.creator.as_deref().filter(|t| !t.is_empty()) {
        elements.push(list("dc:creator", "rdf:Seq", &[creator.to_string()]));
    }
    let subject = meta.subject();
    if !subject.is_empty() {
        elements.push(list("dc:subject", "rdf:Bag", &subject));
    }
    let paths: Vec<String> = meta
        .keywords
        .iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    if !paths.is_empty() {
        elements.push(list("lr:hierarchicalSubject", "rdf:Bag", &paths));
    }
    (attributes, elements)
}

fn list(name: &str, kind: &str, items: &[String]) -> String {
    let lis: String = items
        .iter()
        .map(|i| format!("\n  <rdf:li>{}</rdf:li>", escape(i)))
        .collect();
    format!("<{name}>\n <{kind}>{lis}\n </{kind}>\n</{name}>")
}

/// Escapes text for an attribute's value or an element's content.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let name = &tail[1..semi];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=semi]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Reads back what a sidecar says of the properties Helios owns, as
/// darktable reads them: `xmp:Label` before `darktable:colorlabels`,
/// `lr:hierarchicalSubject` before `dc:subject`. The synonyms are the
/// words of `dc:subject` that are no keyword's last part.
///
/// # Errors
/// The text is not XML.
pub fn read(xml: &str) -> Result<Metadata, String> {
    let mut reader = Reader::from_str(xml);
    let mut meta = Metadata::default();
    let mut label: Option<String> = None;
    let mut colorlabels: Vec<String> = Vec::new();
    let mut subject: Vec<String> = Vec::new();
    let mut hierarchical: Vec<String> = Vec::new();
    // The owned property being read, and where the current `rdf:li` began.
    let mut property: Option<String> = None;
    let mut li: Option<usize> = None;
    loop {
        let before = position(&reader);
        let event = reader.read_event().map_err(|e| format!("XMP: {e}"))?;
        let after = position(&reader);
        match event {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "rdf:Description" => {
                for a in e.attributes() {
                    let a = a.map_err(|e| format!("XMP: {e}"))?;
                    let value = a
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|e| format!("XMP: {e}"))?
                        .into_owned();
                    match a.key.as_ref() {
                        "xmp:Rating" => meta.rating = value.trim().parse().ok(),
                        "xmp:Label" => label = Some(value),
                        "tiff:Orientation" => meta.orientation = value.trim().parse().ok(),
                        _ => {}
                    }
                }
            }
            Event::Start(e) if OWNED.contains(&e.name().as_ref()) => {
                property = Some(e.name().as_ref().to_string());
            }
            Event::Start(e) if e.name().as_ref() == "rdf:li" && property.is_some() => {
                li = Some(after);
            }
            Event::End(e) if e.name().as_ref() == "rdf:li" => {
                if let (Some(start), Some(p)) = (li.take(), property.as_deref()) {
                    let text = unescape(&xml[start..before]);
                    match p {
                        "dc:title" => meta.title = meta.title.take().or(Some(text)),
                        "dc:description" => {
                            meta.description = meta.description.take().or(Some(text));
                        }
                        "dc:rights" => meta.rights = meta.rights.take().or(Some(text)),
                        "dc:creator" => meta.creator = meta.creator.take().or(Some(text)),
                        "dc:subject" => subject.push(text),
                        "lr:hierarchicalSubject" => hierarchical.push(text),
                        "darktable:colorlabels" => colorlabels.push(text),
                        _ => {}
                    }
                }
            }
            Event::End(e) if OWNED.contains(&e.name().as_ref()) => property = None,
            Event::Eof => break,
            _ => {}
        }
    }
    meta.labels = match label {
        Some(word) => LABEL_WORDS
            .iter()
            .position(|w| *w == word)
            .map(|n| vec![LABELS[n].to_string()])
            .unwrap_or_default(),
        None => colorlabels
            .iter()
            .filter_map(|n| n.trim().parse::<usize>().ok())
            .filter_map(|n| LABELS.get(n))
            .map(ToString::to_string)
            .collect(),
    };
    meta.keywords = if hierarchical.is_empty() {
        subject.clone()
    } else {
        hierarchical
    };
    let leaves: Vec<String> = meta
        .keywords
        .iter()
        .filter_map(|k| k.rsplit('|').next())
        .map(str::to_string)
        .collect();
    meta.synonyms = subject
        .into_iter()
        .filter(|s| !leaves.contains(s))
        .collect();
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sidecar as darktable 4.x writes it, trimmed: history, a mask
    /// history, a rating, labels and keywords of its own.
    pub(crate) const DARKTABLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="XMP Core 4.4.0-Exiv2">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:darktable="http://darktable.sf.net/"
   exif:DateTimeOriginal="2007:09:11 13:53:33.000"
   xmp:Rating="1"
   xmpMM:DerivedFrom="mire1.cr2"
   darktable:xmp_version="5"
   darktable:raw_params="0"
   darktable:auto_presets_applied="1"
   darktable:history_end="1"
   darktable:iop_order_version="2">
   <darktable:colorlabels>
    <rdf:Seq>
     <rdf:li>3</rdf:li>
    </rdf:Seq>
   </darktable:colorlabels>
   <darktable:masks_history>
    <rdf:Seq/>
   </darktable:masks_history>
   <darktable:history>
    <rdf:Seq>
     <rdf:li
      darktable:num="0"
      darktable:operation="exposure"
      darktable:enabled="1"
      darktable:modversion="6"
      darktable:params="00000000000080b90000003f00004842000080c0"
      darktable:multi_name=""
      darktable:multi_priority="0"
      darktable:blendop_version="11"
      darktable:blendop_params="gz14eJxjYIAACQYYOOHEgAZY0QVwggZ7CB6pfNoAAE8gGQg="/>
    </rdf:Seq>
   </darktable:history>
   <dc:title>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">old title</rdf:li>
    </rdf:Alt>
   </dc:title>
   <dc:subject>
    <rdf:Bag>
     <rdf:li>Folk</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>Music|Folk</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;

    fn marks() -> Metadata {
        Metadata {
            rating: Some(4),
            labels: vec!["red".into(), "green".into()],
            title: Some("Dawn & <fog>".into()),
            description: Some("Over the \"lake\"".into()),
            creator: Some("Ada".into()),
            rights: Some("CC-BY".into()),
            keywords: vec!["Animals|Dog".into(), "Places|France|Lyon".into()],
            synonyms: vec!["hound".into()],
            orientation: Some(6),
        }
    }

    /// The text outside every owned property, so two files can be
    /// compared on what Helios does not own.
    fn foreign(xml: &str) -> String {
        let mut stripped = merge(xml, &Metadata::default()).unwrap();
        stripped.retain(|c| !c.is_whitespace());
        stripped
    }

    #[test]
    fn written_marks_read_back() {
        let written = merge(DARKTABLE, &marks()).unwrap();
        assert_eq!(read(&written).unwrap(), marks());
    }

    #[test]
    fn darktable_s_own_properties_stay_byte_for_byte() {
        let written = merge(DARKTABLE, &marks()).unwrap();
        // Every line of darktable's history and masks is still there, as is.
        let start = DARKTABLE.find("   <darktable:masks_history>").unwrap();
        let end = DARKTABLE.find("   <dc:title>").unwrap();
        assert!(written.contains(&DARKTABLE[start..end]), "{written}");
        for kept in [
            "   exif:DateTimeOriginal=\"2007:09:11 13:53:33.000\"\n",
            "   darktable:history_end=\"1\"\n",
            "   xmpMM:DerivedFrom=\"mire1.cr2\"\n",
        ] {
            assert!(written.contains(kept), "{kept} lost:\n{written}");
        }
        assert!(!written.contains("old title") && !written.contains("Music|Folk"));
        // The history reads the same.
        let before = crate::Sidecar::parse(DARKTABLE).unwrap();
        let after = crate::Sidecar::parse(&written).unwrap();
        assert_eq!(before.history, after.history);
        assert_eq!(before.history_end, after.history_end);
        assert_eq!(after.rating, Some(4));
        // Outside what Helios owns, only the namespace it added differs.
        let added = "xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\"";
        assert!(!DARKTABLE.contains(added) && written.contains(added));
        assert_eq!(foreign(DARKTABLE), foreign(&written.replace(added, "")));
    }

    #[test]
    fn writing_twice_changes_nothing() {
        let once = merge(DARKTABLE, &marks()).unwrap();
        assert_eq!(merge(&once, &marks()).unwrap(), once);
    }

    #[test]
    fn a_property_the_photo_lost_is_removed() {
        let written = merge(DARKTABLE, &Metadata::default()).unwrap();
        let back = read(&written).unwrap();
        assert_eq!(back, Metadata::default());
        assert!(written.contains("<darktable:history>"));
    }

    #[test]
    fn one_label_is_also_xmp_label_and_several_are_not() {
        let one = Metadata {
            labels: vec!["blue".into()],
            ..Metadata::default()
        };
        let written = merge(DARKTABLE, &one).unwrap();
        assert!(written.contains("xmp:Label=\"Blue\""), "{written}");
        let two = merge(&written, &marks()).unwrap();
        assert!(!two.contains("xmp:Label"), "{two}");
        assert_eq!(read(&two).unwrap().labels, ["red", "green"]);
    }

    #[test]
    fn a_new_sidecar_declares_what_it_writes() {
        let written = merge(&empty("a&b.jpg"), &marks()).unwrap();
        for prefix in ["xmp", "dc", "lr", "tiff", "darktable"] {
            assert!(written.contains(&format!("xmlns:{prefix}=")), "{written}");
        }
        assert!(written.contains("xmpMM:DerivedFrom=\"a&amp;b.jpg\""));
        assert_eq!(read(&written).unwrap(), marks());
        // Nothing to write: an empty description, still XML.
        let nothing = merge(&empty("a.jpg"), &Metadata::default()).unwrap();
        assert_eq!(read(&nothing).unwrap(), Metadata::default());
    }

    #[test]
    fn an_empty_description_gets_an_end_tag() {
        let xml = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:foo=\"urn:foo\" foo:bar=\"1\"/></rdf:RDF></x:xmpmeta>";
        let written = merge(xml, &marks()).unwrap();
        assert!(written.contains("foo:bar=\"1\""));
        assert_eq!(read(&written).unwrap(), marks());
    }

    #[test]
    fn a_prefix_bound_elsewhere_is_refused() {
        let xml = DARKTABLE.replace(
            "xmlns:dc=\"http://purl.org/dc/elements/1.1/\"",
            "xmlns:dc=\"urn:other\"",
        );
        assert!(merge(&xml, &marks()).unwrap_err().contains("`dc`"));
    }

    #[test]
    fn rejected_is_minus_one() {
        let rejected = Metadata {
            rating: Some(-1),
            ..Metadata::default()
        };
        let written = merge(DARKTABLE, &rejected).unwrap();
        assert_eq!(crate::Sidecar::parse(&written).unwrap().rating, Some(-1));
    }
}
