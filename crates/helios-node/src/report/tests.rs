//! The reports on a fixture library: two nodes (this one, with a USB
//! disk and copies on no volume, and a NAS reached as another node), a
//! folder counted under no volume and a volume, an empty folder, a
//! folder gone from disk, and a file the scan could not read.

use super::*;

/// The answers of the fixture library's node, `scan_running` saying
/// whether its folder scan runs.
fn fixture(scan_running: bool) -> Facts {
    let mut facts = Facts::new();
    facts.insert(
        FACETS,
        Ok(json!({ "facets": {
            "presence": { "present": 7, "offline": 2, "missing": 1 },
            "file_type": { "NEF": 6, "JPEG": 4 },
            "cull": { "sharp": 3, "soft": 1, "unmeasured": 6 },
        }})),
    );
    facts.insert(
        FOLDERS,
        Ok(json!({ "folders": [
            { "volume": null, "folders": {
                "/": 6, "/home": 6, "/home/ann": 6, "/home/ann/photos": 6,
                "/home/ann/photos/2024": 2, "/home/ann/photos/hollow": 1,
                "/home/ann/photos/gone": 1, "/home/ann/photos/new": 2,
                "helios-node:nas1": 2, "helios-node:nas1/photo": 2,
            }},
            { "volume": "uuid:usb", "folders": {
                "/": 3, "/media": 3, "/media/usb": 3, "/media/usb/2024": 3,
            }},
            { "volume": "uuid:lib", "folders": {
                "/": 2, "/home": 2, "/home/ann": 2, "/home/ann/photos": 2,
                "/home/ann/photos/new": 2,
            }},
        ]})),
    );
    facts.insert(
        ANOMALIES,
        Ok(json!({ "anomalies": [
            { "kind": "empty", "path": "/home/ann/photos/hollow", "photos": 1 },
            { "kind": "missing", "path": "/home/ann/photos/gone", "photos": 1 },
            { "kind": "unbound", "path": "/home/ann/photos/new", "photos": 2,
              "volumes": [ { "volume": null, "photos": 1 }, { "volume": "uuid:lib", "photos": 1 } ] },
        ], "more": 0, "disk_checked": true })),
    );
    facts.insert(
        VOLUMES,
        Ok(json!({ "volumes": [
            { "id": "uuid:lib", "name": "Library disk", "node": "pc" },
            { "id": "uuid:usb", "name": "USB", "last_seen": { "at": 1, "node": "pc" } },
        ], "photos": { "uuid:usb": 3, "uuid:lib": 2 } })),
    );
    let counts = json!({ "folders": 1, "unreadable": 0, "seen": 12, "known": 8,
        "settling": 0, "candidates": 4, "imported": 2, "unchanged": 0,
        "duplicates": 1, "failed": 1, "hashed": 4,
        "failures": [ { "path": "/home/ann/photos/2024/broken.jpg",
                        "reason": "No such file or directory (os error 2)" } ] });
    facts.insert(
        SCAN,
        Ok(json!({
            "running": scan_running,
            "scans": 3,
            "current": if scan_running { counts.clone() } else { Value::Null },
            "last": counts,
            "last_ended": 1_764_590_400u64,
            "folders": ["/home/ann/photos"],
            "every_s": 21600, "workers": 1, "watching": true,
        })),
    );
    facts.insert(
        NODES,
        Ok(json!({ "nodes": [
            { "id": "n1", "name": "nas", "vault_id": "nas1", "state": "online" },
        ]})),
    );
    facts
}

fn built(name: &str, facts: &Facts, words: &Words) -> Built {
    let spec = REPORTS.iter().find(|s| s.name == name).unwrap();
    (spec.build)(facts, words, 50)
}

/// A JSON value's shape: each object's keys with their values' shapes,
/// an array's first item's shape, a scalar's type.
fn schema(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), schema(v))).collect()),
        Value::Array(a) => Value::Array(a.first().map(schema).into_iter().collect()),
        Value::Null => json!("null"),
        Value::Bool(_) => json!("bool"),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
    }
}

#[test]
fn summary_counts_photos_per_node_volume_and_type_and_flags_missing_ones() {
    let facts = fixture(false);
    let b = built("summary", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem, "a missing photo and a failed file are problems");
    assert!(
        text.contains("10 photos: 7 present, 2 offline, 1 missing"),
        "{text}"
    );
    assert!(text.contains("nas        its places  "), "{text}");
    assert!(text.contains("pc         USB"), "{text}");
    assert!(text.contains("this node  no volume"), "{text}");
    assert!(
        text.contains("Scan: the last one ended 2025-12-01 12:00 UTC, 2 imported, 1 failed"),
        "{text}"
    );
    assert_eq!(b.json["file_types"]["NEF"], 6);
    assert_eq!(b.json["places"].as_array().unwrap().len(), 4, "{}", b.json);
    assert_eq!(
        schema(&b.json),
        json!({
            "photos": "number",
            "presence": { "present": "number", "offline": "number", "missing": "number" },
            "places": [ { "node": "string", "volume": "string", "remote": "bool", "photos": "number" } ],
            "file_types": { "JPEG": "number", "NEF": "number" },
            "cull": { "sharp": "number", "soft": "number", "unmeasured": "number" },
            "scan": { "running": "bool", "last_ended": "number", "failed": "number" },
            "nodes": [ { "name": "string", "state": "string", "vault_id": "string" } ],
            "problems": [ "string" ],
        })
    );
}

#[test]
fn scan_shows_its_counters_and_its_failures_with_their_reasons() {
    let facts = fixture(true);
    let b = built("scan", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem);
    assert!(
        text.contains("Scan: running, 12 files seen, 4 read so far"),
        "{text}"
    );
    assert!(text.contains("hashed"), "{text}");
    assert!(
        text.contains("No such file or directory (os error 2)"),
        "the reason of the failed file: {text}"
    );
    assert_eq!(
        schema(&b.json),
        json!({
            "running": "bool", "scans": "number", "last_ended": "number",
            "folders": [ "string" ],
            "current": schema(&facts[SCAN].as_ref().unwrap()["current"]),
            "last": schema(&facts[SCAN].as_ref().unwrap()["last"]),
            "failed": "number",
            "failures": [ { "path": "string", "reason": "string" } ],
        })
    );
    // A clean scan is no problem; a node without a scan neither.
    let mut clean = fixture(false);
    clean.insert(
        SCAN,
        Ok(json!({ "running": false, "scans": 1,
        "last": { "failed": 0, "unreadable": 0, "seen": 3 }, "last_ended": 1 })),
    );
    assert!(!built("scan", &clean, &Words::of("en")).problem);
    clean.insert(SCAN, Err("unknown command".into()));
    let none = built("scan", &clean, &Words::of("en"));
    assert!(!none.problem);
    assert!(none.text[0].contains("no folder scan"), "{:?}", none.text);
}

#[test]
fn folders_show_the_tree_and_its_anomalies_an_unbound_folder_transient_mid_scan() {
    let idle = built("folders", &fixture(false), &Words::of("en"));
    let text = idle.text.join("\n");
    assert!(idle.problem);
    assert!(text.contains("this node / no volume: 6 photos"), "{text}");
    assert!(text.contains("/home/ann/photos"), "{text}");
    assert!(
        text.contains("    2024"),
        "a folder below its top, indented: {text}"
    );
    assert!(text.contains("empty on disk"), "{text}");
    assert!(text.contains("no longer on disk"), "{text}");
    assert!(
        text.contains("counted under no volume and under Library disk"),
        "{text}"
    );
    assert_eq!(
        schema(&idle.json["anomalies"][0]),
        json!({ "kind": "string", "path": "string", "photos": "number",
                "volumes": "null", "transient": "bool" })
    );
    assert_eq!(
        schema(&idle.json)
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["anomalies", "disk_checked", "places", "scanning"]
    );

    // Mid-scan, the unbound folder is the scan's work: only the empty
    // and missing folders stay problems.
    let mut facts = fixture(true);
    let scanning = built("folders", &facts, &Words::of("en"));
    assert!(
        scanning
            .text
            .join("\n")
            .contains("not yet bound to a volume (Library disk): a scan runs")
    );
    assert_eq!(scanning.json["anomalies"][2]["transient"], true);
    assert!(scanning.problem);
    facts.insert(
        ANOMALIES,
        Ok(
            json!({ "anomalies": [ { "kind": "unbound", "path": "/x", "photos": 1,
            "volumes": [ { "volume": null }, { "volume": "uuid:lib" } ] } ], "more": 0 }),
        ),
    );
    assert!(!built("folders", &facts, &Words::of("en")).problem);
}

#[test]
fn a_report_reads_in_french() {
    let b = built("summary", &fixture(false), &Words::of("fr"));
    let text = b.text.join("\n");
    assert!(
        text.contains("10 photos : 7 présentes, 2 hors ligne, 1 manquante"),
        "{text}"
    );
    assert!(text.contains("Nœud"), "{text}");
    assert!(text.contains("ce nœud"), "{text}");
}

#[test]
fn the_names_are_parsed_each_once_and_an_unknown_one_lists_the_known() {
    let names: Vec<&str> = parse("scan, summary,scan")
        .unwrap()
        .iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["scan", "summary"]);
    let Err(e) = parse("summary,nope") else {
        panic!("an unknown name is refused")
    };
    assert_eq!(
        e.english,
        "unknown report `nope`: the reports are summary, scan, folders"
    );
    assert!(parse(" , ").is_err());
    let all: Vec<&Spec> = REPORTS.iter().collect();
    assert_eq!(
        needs(&all),
        [FACETS, FOLDERS, VOLUMES, SCAN, NODES, ANOMALIES]
    );
}

#[test]
fn the_list_names_each_report_on_one_line() {
    let lines = list(&Words::of("en"));
    assert_eq!(lines.len(), REPORTS.len());
    assert!(
        lines[0].starts_with("  summary  photos per node"),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with("  folders  the folder tree"),
        "{lines:?}"
    );
}

#[test]
fn run_gathers_the_reports_and_says_whether_one_found_a_problem() {
    let facts = fixture(false);
    let asked = parse("scan,folders").unwrap();
    let b = run(&asked, &facts, &Words::of("en"), 50);
    assert!(b.problem);
    assert_eq!(b.json["problem"], true);
    assert_eq!(b.json["reports"]["scan"]["problem"], true);
    assert_eq!(b.text[0], "== scan ==");
}

#[test]
fn long_paths_are_shortened_in_the_middle_and_tables_aligned() {
    assert_eq!(shorten("/short", 60), "/short");
    let s = shorten("/very/long/path/to/some/deeply/nested/folder", 20);
    assert_eq!(s.chars().count(), 20);
    assert_eq!(s, "/very/…nested/folder");
    let rows = vec![
        vec!["a".to_string(), "1".to_string(), "x".to_string()],
        vec!["long".to_string(), "100".to_string(), "y".to_string()],
    ];
    assert_eq!(table(&rows, &[1]), ["  a       1  x", "  long  100  y"]);
    assert_eq!(when(0), "1970-01-01 00:00 UTC");
    assert_eq!(when(1_764_590_400), "2025-12-01 12:00 UTC");
}
