//! Writing the library's metadata into real darktable sidecars
//! (`helios_testkit::darktable_sidecars`, fetched when the test runs and
//! skipped offline): darktable's own part of each file stays as it was,
//! so darktable and Helios's importer still read the same edit, and the
//! marks written read back.

use std::path::Path;

use helios_testkit::darktable_sidecars;
use helios_xmp::metadata::{self, Metadata};
use helios_xmp::{Layouts, Sidecar, import_text};

fn marks() -> Metadata {
    Metadata {
        rating: Some(3),
        labels: vec!["yellow".into()],
        title: Some("Mire".into()),
        description: Some("A test chart".into()),
        creator: Some("Helios".into()),
        rights: Some("CC0".into()),
        keywords: vec!["Tests|Charts".into(), "darktable".into()],
        synonyms: vec!["target".into()],
        orientation: Some(8),
    }
}

/// `xml` outside the properties Helios owns, without the namespace
/// declarations `original` lacks (the ones Helios added).
fn foreign(xml: &str, original: &str) -> String {
    let mut out = metadata::merge(xml, &Metadata::default()).unwrap();
    for (prefix, uri) in metadata::NAMESPACES {
        let declaration = format!("xmlns:{prefix}=\"{uri}\"");
        if original.contains(&declaration) {
            continue;
        }
        if let Some(at) = out.find(&declaration) {
            let start = out[..at].trim_end().len();
            out.replace_range(start..at + declaration.len(), "");
        }
    }
    out
}

#[test]
fn darktable_sidecars_keep_their_edit_and_take_the_marks() {
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("darktable-sidecars");
    let Some(corpus) = darktable_sidecars::fetch(&cache) else {
        return;
    };
    let layouts = Layouts::built_in();
    for f in corpus {
        let name = f.entry.name;
        let written = metadata::merge(&f.text, &marks()).unwrap();
        // darktable's part reads the same: history, its end, masks, order.
        let (before, imported_before) = import_text(&f.text, &layouts).unwrap();
        let (after, imported_after) = import_text(&written, &layouts).unwrap();
        assert_eq!(before.history, after.history, "{name}");
        assert_eq!(before.history_end, after.history_end, "{name}");
        assert_eq!(before.masks, after.masks, "{name}");
        assert_eq!(before.iop_order_list, after.iop_order_list, "{name}");
        assert_eq!(before.iop_order_version, after.iop_order_version, "{name}");
        assert_eq!(before.derived_from, after.derived_from, "{name}");
        assert_eq!(imported_before.nodes, imported_after.nodes, "{name}");
        assert_eq!(imported_before.report, imported_after.report, "{name}");
        assert_eq!(
            imported_before.darktable["history"], imported_after.darktable["history"],
            "{name}"
        );
        // Byte for byte, line by line, outside what Helios owns.
        assert_eq!(
            foreign(&f.text, &f.text),
            foreign(&written, &f.text),
            "{name}"
        );
        // The marks read back, and the rating as darktable reads it.
        assert_eq!(metadata::read(&written).unwrap(), marks(), "{name}");
        assert_eq!(Sidecar::parse(&written).unwrap().rating, Some(3), "{name}");
        // A second save changes nothing.
        assert_eq!(
            metadata::merge(&written, &marks()).unwrap(),
            written,
            "{name}"
        );
    }
}
