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
            { "id": "n2", "name": "old-pc", "vault_id": "old1", "state": "offline",
              "last_seen": 1_764_590_400_000u64 },
        ]})),
    );
    // What `library.duplicates` and `library.offline` answer on the
    // fixture of `helios_node_core::library_copies`: a local duplicate
    // pair, a cross-node copy, a renamed pair; an unplugged volume, an
    // offline node, missing files and a photo only on the NAS.
    let locations = copies();
    let order = helios_vault::read_order::ReadOrder {
        library: Some("/home/ann/photos".into()),
        ..Default::default()
    };
    facts.insert(
        DUPLICATES,
        Ok(helios_node_core::library_copies::duplicates(
            &locations,
            &order,
            Scope::All,
            1000,
        )),
    );
    let gone = |p: &std::path::Path| !p.ends_with("h.jpg");
    facts.insert(
        OFFLINE,
        Ok(helios_node_core::library_copies::offline(
            &locations,
            Some(&gone),
            1000,
        )),
    );
    facts
}

/// Two nodes' copies: this PC (its library folder, a USB disk
/// unplugged) and the NAS (`nas1`), and a node not reached (`old1`).
fn copies() -> Vec<(helios_vault::ImageId, helios_vault::Location)> {
    use helios_vault::Presence::{Missing, Offline, Present};
    use helios_vault::{ImageId, Location, Presence, storage::VolumeId};
    let copy = |n: u8, path: &str, volume: Option<&str>, presence: Presence| {
        (
            ImageId(helios_core::ContentHash([n; 32])),
            Location {
                volume: volume.map(|v| VolumeId(v.into())),
                presence,
                ..Location::seen(path.into(), 1_000_000 * u64::from(n), 1, 1)
            },
        )
    };
    vec![
        copy(1, "/home/ann/photos/a.nef", Some("uuid:lib"), Present),
        copy(1, "/home/ann/inbox/a.nef", None, Present),
        copy(2, "/home/ann/photos/b.nef", Some("uuid:lib"), Present),
        copy(2, "helios-node:nas1/photo/b.nef", None, Present),
        copy(3, "/home/ann/photos/c.jpg", Some("uuid:lib"), Present),
        copy(
            3,
            "/home/ann/photos/IMG_0003.jpg",
            Some("uuid:lib"),
            Present,
        ),
        copy(3, "helios-node:nas1/photo/c.jpg", None, Present),
        copy(4, "/media/usb/d.jpg", Some("uuid:usb"), Offline),
        copy(5, "helios-node:old1/e.jpg", None, Offline),
        copy(6, "/home/ann/photos/f.jpg", Some("uuid:lib"), Missing),
        copy(7, "helios-node:nas1/photo/g.jpg", None, Present),
        copy(8, "/home/ann/photos/h.jpg", Some("uuid:lib"), Present),
    ]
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
        "unknown report `nope`: the reports are summary, scan, folders, duplicates, offline, \
         backup, conflicts, unreadable"
    );
    assert!(parse(" , ").is_err());
    let all: Vec<&Spec> = REPORTS.iter().collect();
    assert_eq!(
        needs(&all),
        [
            FACETS, FOLDERS, VOLUMES, SCAN, NODES, ANOMALIES, DUPLICATES, OFFLINE, COVERAGE,
            CONFLICTS
        ]
    );
}

#[test]
fn the_list_names_each_report_on_one_line() {
    let lines = list(&Words::of("en"));
    assert_eq!(lines.len(), REPORTS.len());
    assert!(
        lines[0].starts_with("  summary     photos per node"),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with("  folders     the folder tree"),
        "{lines:?}"
    );
    assert!(
        lines[4].starts_with("  offline     the photos this node cannot read"),
        "{lines:?}"
    );
    assert_eq!(lines.len(), 8, "{lines:?}");
    assert!(
        lines[5].starts_with("  backup      the backup strategy in force"),
        "{lines:?}"
    );
    assert!(
        lines[6].starts_with("  conflicts   the replication conflicts waiting"),
        "{lines:?}"
    );
    assert!(
        lines[7].starts_with("  unreadable  the files that could not be read"),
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

#[test]
fn duplicates_group_local_and_cross_copies_with_their_master_and_only_local_ones_are_a_problem() {
    let facts = fixture(false);
    let b = built("duplicates", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem, "two copies on this node: {text}");
    assert!(
        text.contains("Within this node: 2 groups, 2 extra copies, 3.8 MiB to reclaim"),
        "{text}"
    );
    assert!(
        text.contains("Across nodes: 2 groups, 2 copies on other nodes (4.8 MiB)"),
        "{text}"
    );
    assert!(
        text.contains("1 renamed: the same content under another name"),
        "{text}"
    );
    assert!(
        text.contains("local, across nodes, renamed"),
        "the renamed pair's kind: {text}"
    );
    assert!(text.contains("nas"), "a NAS copy named by its node: {text}");
    assert!(text.contains("Library disk"), "{text}");
    assert!(text.contains("master"), "{text}");
    assert_eq!(
        b.json,
        json!({
            "scope": "all",
            "more": 0,
            "totals": {
                "groups": 3,
                "local": { "groups": 2, "extra_copies": 2, "reclaimable_bytes": 4_000_000 },
                "cross": { "groups": 2, "extra_copies": 2, "bytes": 5_000_000 },
                "renamed": 1,
            },
            "groups": [
                { "id": "03".repeat(32), "size": 3_000_000, "local": true, "cross": true,
                  "renamed": true, "nodes": 2, "files": [
                    { "node": null, "volume": "uuid:lib", "path": "/home/ann/photos/c.jpg",
                      "size": 3_000_000, "presence": "present", "master": true },
                    { "node": null, "volume": "uuid:lib", "path": "/home/ann/photos/IMG_0003.jpg",
                      "size": 3_000_000, "presence": "present", "master": false },
                    { "node": "nas1", "volume": null, "path": "/photo/c.jpg",
                      "size": 3_000_000, "presence": "present", "master": false },
                ]},
                { "id": "01".repeat(32), "size": 1_000_000, "local": true, "cross": false,
                  "renamed": false, "nodes": 1, "files": [
                    { "node": null, "volume": "uuid:lib", "path": "/home/ann/photos/a.nef",
                      "size": 1_000_000, "presence": "present", "master": true },
                    { "node": null, "volume": null, "path": "/home/ann/inbox/a.nef",
                      "size": 1_000_000, "presence": "present", "master": false },
                ]},
                { "id": "02".repeat(32), "size": 2_000_000, "local": false, "cross": true,
                  "renamed": false, "nodes": 2, "files": [
                    { "node": null, "volume": "uuid:lib", "path": "/home/ann/photos/b.nef",
                      "size": 2_000_000, "presence": "present", "master": true },
                    { "node": "nas1", "volume": null, "path": "/photo/b.nef",
                      "size": 2_000_000, "presence": "present", "master": false },
                ]},
            ],
        })
    );

    // Copies across nodes alone are backups: no problem.
    let mut backups = fixture(false);
    let locations: Vec<_> = copies()
        .into_iter()
        .filter(|(id, _)| id.0.0[0] == 2)
        .collect();
    backups.insert(
        DUPLICATES,
        Ok(helios_node_core::library_copies::duplicates(
            &locations,
            &helios_vault::read_order::ReadOrder::default(),
            Scope::Cross,
            1000,
        )),
    );
    let b = built("duplicates", &backups, &Words::of("en"));
    assert!(!b.problem, "{:?}", b.text);
    backups.insert(
        DUPLICATES,
        Ok(helios_node_core::library_copies::duplicates(
            &[],
            &helios_vault::read_order::ReadOrder::default(),
            Scope::All,
            1000,
        )),
    );
    let none = built("duplicates", &backups, &Words::of("en"));
    assert!(!none.problem);
    assert_eq!(none.text, ["No exact duplicate."]);
}

/// Whether one line of `text` holds both `a` and `b`, in this order.
fn row(text: &str, a: &str, b: &str) -> bool {
    text.lines()
        .any(|l| l.find(a).is_some_and(|i| l[i + a.len()..].contains(b)))
}

#[test]
fn offline_groups_the_photos_out_of_reach_by_why_and_only_missing_files_are_a_problem() {
    let facts = fixture(false);
    let b = built("offline", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem, "files missing on a volume at hand: {text}");
    assert!(
        text.contains(
            "5 photos this node cannot read: 2 missing, 1 on an unplugged volume, \
             1 on a node offline, 1 only on another node"
        ),
        "{text}"
    );
    assert!(row(&text, "volume unplugged", "USB"), "{text}");
    assert!(
        row(
            &text,
            "node offline",
            "old-pc, last seen 2025-12-01 12:00 UTC"
        ),
        "{text}"
    );
    assert!(row(&text, "only on another node", "nas"), "{text}");
    assert!(text.contains("/home/ann/photos/f.jpg"), "{text}");
    assert_eq!(
        b.json,
        json!({
            "disk_checked": true,
            "totals": { "photos": 5, "missing": 2, "volume_unplugged": 1,
                        "node_offline": 1, "remote_only": 1 },
            "groups": [
                { "reason": "missing", "place": null, "place_name": "this node",
                  "last_seen": null, "photos": 2, "examples": [
                    { "id": "06".repeat(32), "path": "/home/ann/photos/f.jpg" },
                    { "id": "08".repeat(32), "path": "/home/ann/photos/h.jpg" },
                ]},
                { "reason": "volume_unplugged", "place": "uuid:usb", "place_name": "USB",
                  "last_seen": null, "photos": 1, "examples": [
                    { "id": "04".repeat(32), "path": "/media/usb/d.jpg" },
                ]},
                { "reason": "node_offline", "place": "old1",
                  "place_name": "old-pc, last seen 2025-12-01 12:00 UTC",
                  "last_seen": 1_764_590_400_000u64, "photos": 1, "examples": [
                    { "id": "05".repeat(32), "path": "/e.jpg" },
                ]},
                { "reason": "remote_only", "place": "nas1", "place_name": "nas",
                  "last_seen": null, "photos": 1, "examples": [
                    { "id": "07".repeat(32), "path": "/photo/g.jpg" },
                ]},
            ],
        })
    );

    // Unplugged volumes and offline nodes alone say where photos are.
    let mut facts = fixture(false);
    let locations: Vec<_> = copies()
        .into_iter()
        .filter(|(id, _)| matches!(id.0.0[0], 4 | 5 | 7))
        .collect();
    facts.insert(
        OFFLINE,
        Ok(helios_node_core::library_copies::offline(
            &locations, None, 1000,
        )),
    );
    assert!(!built("offline", &facts, &Words::of("en")).problem);
}

#[test]
fn the_offline_report_reads_in_french() {
    let b = built("offline", &fixture(false), &Words::of("fr"));
    let text = b.text.join("\n");
    assert!(
        text.contains(
            "5 photos que ce nœud ne peut pas lire : 2 manquantes, 1 sur un volume débranché, \
             1 sur un nœud hors ligne, 1 seulement sur un autre nœud"
        ),
        "{text}"
    );
    assert!(text.contains("volume débranché"), "{text}");
    assert!(text.contains("vu pour la dernière fois"), "{text}");
}

/// What `library.backup.coverage` answers on a library disk, a backup
/// disk (the strategy's destination) and a card: one photo short of its
/// minimum on the library disk, the card's photo backed up (the card
/// safe). The shape `helios_node_core::backup_coverage` pins.
fn coverage() -> Value {
    json!({
        "strategy": {
            "name": "Backup", "copies": 1, "off_site_required": false,
            "destinations": [{ "role": "backup" }],
            "rules": [{ "name": "Backup", "query": "",
                        "minimum": [{ "normal": 2 }],
                        "target": [{ "normal": 2 }, { "protected": 1, "off_site": true }] }],
            "counts": [{ "rule": "Backup", "photos": 3, "below_minimum": 1,
                         "at_minimum": 0, "at_target": 2 }],
        },
        "totals": { "photos": 3, "below_minimum": 1, "at_minimum": 0, "at_target": 2 },
        "short": [{ "node": null, "volume": "uuid:lib", "photos": 1, "examples": [
            { "id": "02", "path": "/home/ann/photos/2024/b.nef", "rule": "Backup", "copies": 1 },
        ]}],
        "more": 0,
        "supports": [
            { "volume": "uuid:lib", "name": "Library disk", "node": "pc", "class": "normal",
              "roles": ["library"], "off_site": false, "destination": false,
              "last_seen": 1_764_590_400u64, "copies": 3, "backup_copies": 0, "verified": 0 },
            { "volume": "uuid:bak", "name": "Backup A", "node": "nas1", "class": "protected",
              "roles": ["backup"], "off_site": true, "destination": true,
              "last_seen": 1_764_590_400u64, "copies": 2, "backup_copies": 2, "verified": 2 },
        ],
        "cards": [{ "volume": "uuid:card", "name": "EOS_DIGITAL", "last_seen": 1_764_590_400u64,
                    "photos": 1, "short": 0, "safe": true }],
    })
}

/// A rating written apart on this PC and on the NAS.
fn conflict() -> Value {
    json!({ "decisions": [{
        "id": "c1", "kind": "field", "key": "0a0b0c0d0e0f1011\trating",
        "photo": "0a0b0c0d0e0f1011", "field": "rating", "group": "field:rating",
        "winner": { "value": 4, "node": "nas1", "name": "nas", "at": 1_764_590_460_000u64 },
        "other": { "value": 2, "node": "pc1", "name": "pc", "at": 1_764_590_400_000u64 },
        "default": "winner", "seen_at": 1_764_590_500u64,
    }]})
}

fn safety_facts() -> Facts {
    let mut facts = fixture(false);
    facts.insert(COVERAGE, Ok(coverage()));
    facts.insert(CONFLICTS, Ok(conflict()));
    facts
}

#[test]
fn backup_says_the_strategy_the_photos_short_the_supports_and_the_safe_cards() {
    let facts = safety_facts();
    let b = built("backup", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem, "one photo short: {text}");
    assert!(
        text.contains("Strategy Backup: 1 verified copies per photo besides the library copy"),
        "{text}"
    );
    assert!(
        text.contains("Backup  2 normal  2 normal or 1 protected, one off site"),
        "{text}"
    );
    assert!(
        text.contains("3 photos: 1 short of their minimum, 0 at their minimum, 2 at their target"),
        "{text}"
    );
    assert!(
        row(&text, "this node", "/home/ann/photos/2024/b.nef"),
        "{text}"
    );
    assert!(
        row(&text, "Library disk", "/home/ann/photos/2024/b.nef"),
        "{text}"
    );
    assert!(
        row(&text, "Backup A *", "nas"),
        "the NAS by its name: {text}"
    );
    assert!(row(&text, "Backup A *", "2025-12-01 12:00 UTC"), "{text}");
    assert!(row(&text, "EOS_DIGITAL", "yes"), "{text}");
    assert_eq!(
        schema(&b.json),
        json!({
            "strategy": { "name": "string", "copies": "number", "off_site_required": "bool",
                          "destinations": [{ "role": "string" }],
                          "rules": [{ "name": "string", "query": "string",
                                      "minimum": [{ "normal": "number" }],
                                      "target": [{ "normal": "number" }] }],
                          "counts": [{ "rule": "string", "photos": "number",
                                       "below_minimum": "number", "at_minimum": "number",
                                       "at_target": "number" }] },
            "totals": { "photos": "number", "below_minimum": "number",
                        "at_minimum": "number", "at_target": "number" },
            "short": [{ "node": "null", "volume": "string", "photos": "number",
                        "examples": [{ "id": "string", "path": "string", "rule": "string",
                                       "copies": "number" }] }],
            "more": "number",
            "supports": [{ "volume": "string", "name": "string", "node": "string",
                           "class": "string", "roles": ["string"], "off_site": "bool",
                           "destination": "bool", "last_seen": "number", "copies": "number",
                           "backup_copies": "number", "verified": "number" }],
            "cards": [{ "volume": "string", "name": "string", "last_seen": "number",
                        "photos": "number", "short": "number", "safe": "bool" }],
            "problems": ["string"],
        })
    );
    assert_eq!(b.json["problems"], json!(["short"]));

    // Every photo at its minimum: no problem.
    let mut met = coverage();
    met["totals"]["below_minimum"] = json!(0);
    met["short"] = json!([]);
    let mut facts = safety_facts();
    facts.insert(COVERAGE, Ok(met));
    assert!(!built("backup", &facts, &Words::of("en")).problem);
}

#[test]
fn no_backup_strategy_is_a_problem_with_a_hint() {
    let mut none = coverage();
    none["strategy"] = Value::Null;
    none["short"] = json!([]);
    none["cards"][0]["short"] = json!(1);
    none["cards"][0]["safe"] = json!(false);
    let mut facts = safety_facts();
    facts.insert(COVERAGE, Ok(none));
    let b = built("backup", &facts, &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem);
    assert_eq!(b.json["problems"], json!(["no_strategy"]));
    assert!(text.contains("No backup strategy is set"), "{text}");
    assert!(text.contains("Hint: set one in the Settings app"), "{text}");
    assert!(row(&text, "EOS_DIGITAL", "no"), "{text}");

    // Not read: a problem, said.
    let mut facts = safety_facts();
    facts.insert(COVERAGE, Err("no vault".into()));
    let b = built("backup", &facts, &Words::of("en"));
    assert!(b.problem);
    assert!(b.text[0].contains("not read: library.backup.coverage: no vault"));
}

#[test]
fn the_backup_report_reads_in_french() {
    let b = built("backup", &safety_facts(), &Words::of("fr"));
    let text = b.text.join("\n");
    assert!(
        text.contains("2 normal ou 1 protégé, dont une hors site"),
        "{text}"
    );
    assert!(
        text.contains("3 photos : 1 sous leur minimum, 0 à leur minimum, 2 à leur objectif"),
        "{text}"
    );
    assert!(row(&text, "EOS_DIGITAL", "oui"), "{text}");
    assert!(text.contains("Formatable sans risque"), "{text}");
}

#[test]
fn conflicts_show_both_sides_with_their_node_and_time_and_waiting_ones_are_a_problem() {
    let b = built("conflicts", &safety_facts(), &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem);
    assert!(text.contains("1 conflicts waiting"), "{text}");
    assert!(
        row(&text, "field:rating", "rating (0a0b0c0d0e0f)"),
        "{text}"
    );
    assert!(
        row(
            &text,
            "4 (nas, 2025-12-01 12:01 UTC)",
            "2 (pc, 2025-12-01 12:00 UTC)"
        ),
        "{text}"
    );
    assert_eq!(
        schema(&b.json),
        json!({
            "decisions": [{ "id": "string", "kind": "string", "key": "string",
                            "photo": "string", "field": "string", "group": "string",
                            "winner": { "value": "number", "node": "string", "name": "string",
                                        "at": "number" },
                            "other": { "value": "number", "node": "string", "name": "string",
                                       "at": "number" },
                            "default": "string", "seen_at": "number" }],
            "waiting": "number",
        })
    );
    let mut facts = safety_facts();
    facts.insert(CONFLICTS, Ok(json!({ "decisions": [] })));
    let none = built("conflicts", &facts, &Words::of("en"));
    assert!(!none.problem);
    assert_eq!(none.text, ["No conflict waiting."]);
}

#[test]
fn unreadable_lists_the_files_that_failed_with_node_error_and_when() {
    let b = built("unreadable", &fixture(false), &Words::of("en"));
    let text = b.text.join("\n");
    assert!(b.problem);
    assert!(
        text.contains("1 files or folders could not be read or decoded"),
        "{text}"
    );
    assert!(
        row(&text, "/home/ann/photos/2024/broken.jpg", "this node"),
        "{text}"
    );
    assert!(
        row(
            &text,
            "No such file or directory (os error 2)",
            "2025-12-01 12:00 UTC"
        ),
        "{text}"
    );
    assert_eq!(
        b.json,
        json!({ "files": [{ "path": "/home/ann/photos/2024/broken.jpg", "node": null,
                            "error": "No such file or directory (os error 2)",
                            "when": 1_764_590_400u64 }],
                "failed": 1 })
    );
    // Mid-scan, the running scan's failure is said once, as this scan's.
    let running = built("unreadable", &fixture(true), &Words::of("en"));
    assert_eq!(running.json["files"].as_array().unwrap().len(), 1);
    assert_eq!(running.json["files"][0]["when"], Value::Null);
    assert!(running.text.join("\n").contains("this scan"));

    // A clean scan: no problem.
    let mut facts = fixture(false);
    facts.insert(
        SCAN,
        Ok(json!({ "running": false, "scans": 1, "current": null,
                   "last": { "failed": 0, "unreadable": 0 }, "last_ended": 1 })),
    );
    let clean = built("unreadable", &facts, &Words::of("en"));
    assert!(!clean.problem);
    assert_eq!(clean.text, ["Every file the scans met could be read."]);
}
