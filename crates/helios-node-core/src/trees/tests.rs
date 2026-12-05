use std::sync::atomic::{AtomicU64, Ordering};

use helios_vault::storage::VolumeId;

use super::*;

const NAS: &str = "26c3ae0d";

/// A scan of this computer's folders on one volume, and the NAS's on
/// its volume and its disk, the NAS known as `n1`, online.
fn library() -> Scan {
    let on = |v: Option<&str>, rows: &[(&str, u64)]| {
        (
            v.map(|v| VolumeId(v.into())),
            rows.iter()
                .map(|(k, n)| ((*k).to_string(), *n))
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let nas = |p: &str| format!("{REMOTE}{NAS}/{p}");
    let remote = [
        (nas("uuid:zfs/M20/20231001"), 2),
        (nas("uuid:zfs/M20"), 2),
        (nas("uuid:zfs"), 2),
        (format!("{REMOTE}{NAS}"), 3),
    ];
    let remote: Vec<(&str, u64)> = remote.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    Scan {
        folders: [
            on(
                Some("uuid:lib"),
                &[
                    ("/", 3),
                    ("/photos", 3),
                    ("/photos/2024", 2),
                    ("/photos/raw", 1),
                ],
            ),
            on(None, &remote),
        ]
        .into_iter()
        .collect(),
        nodes: vec![Known {
            id: "n1".into(),
            vault_id: NAS.into(),
            name: "cloudy".into(),
            online: true,
            last_seen: Some(1),
        }],
        mark: Some((1, 2)),
    }
}

/// A service on `scan`, its scans counted.
fn service(bus: &Arc<Bus>, timing: Timing) -> (Arc<Trees>, Arc<AtomicU64>) {
    let scans = Arc::new(AtomicU64::new(0));
    let counted = scans.clone();
    let trees = Trees::start_with(
        bus.clone(),
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(library())
        },
        timing,
    );
    assert!(trees.wait_built(Duration::from_secs(5)));
    (trees, scans)
}

fn quick() -> Timing {
    Timing {
        quiet: Duration::from_millis(60),
        late: Duration::from_millis(600),
    }
}

/// The next `helios.trees.changed` heard on `heard` within `limit`.
fn next_changed(
    heard: &std::sync::mpsc::Receiver<helios_core::Envelope>,
    limit: Duration,
) -> Option<Changed> {
    heard
        .recv_timeout(limit)
        .ok()
        .map(|e| serde_json::from_value(e.payload).unwrap())
}

#[test]
fn the_physical_tree_has_a_source_for_this_computer_and_each_node() {
    let bus = Arc::new(Bus::new());
    let (trees, _) = service(&bus, Timing::default());
    let rows = trees.sources(PHYSICAL).unwrap();
    let rows: Vec<_> = rows
        .iter()
        .map(|r| (r.source.as_str(), r.name.as_str(), r.online, r.order))
        .collect();
    assert_eq!(
        rows,
        [("local", "", true, 0), ("node:26c3ae0d", "cloudy", true, 1)]
    );

    let local = trees.get(PHYSICAL, LOCAL).unwrap().unwrap();
    assert_eq!(local.state, State::Fresh);
    assert_eq!(local.mark, Some((1, 2)));
    let shape: Vec<_> = local
        .nodes
        .iter()
        .map(|n| (n.parent, n.level, n.key.as_str(), n.label.as_str(), n.count))
        .collect();
    assert_eq!(
        shape,
        [
            (None, Level::Source, "local", "", 3),
            (Some(0), Level::Volume, "uuid:lib", "", 3),
            (Some(1), Level::Folder, "/", "", 3),
            (Some(2), Level::Folder, "/photos", "photos", 3),
            (Some(3), Level::Folder, "/photos/2024", "2024", 2),
            (Some(3), Level::Folder, "/photos/raw", "raw", 1),
        ]
    );
    assert_eq!(
        local.counts,
        Counts {
            photos: 3,
            folders: 4
        }
    );

    let nas = trees.get(PHYSICAL, "node:26c3ae0d").unwrap().unwrap();
    let parents: Vec<_> = nas
        .nodes
        .iter()
        .map(|n| (n.key.trim_start_matches(REMOTE), n.parent))
        .collect();
    assert_eq!(
        parents,
        [
            ("node:26c3ae0d", None),
            ("", Some(0)),
            ("26c3ae0d", Some(1)),
            ("26c3ae0d/uuid:zfs", Some(2)),
            ("26c3ae0d/uuid:zfs/M20", Some(3)),
            ("26c3ae0d/uuid:zfs/M20/20231001", Some(4)),
        ],
        "each folder under the one above it, the node's own level on top"
    );
    assert!(trees.get(PHYSICAL, "node:nobody").unwrap().is_none());
    assert!(trees.sources("dates").is_err(), "not served yet");
}

#[test]
fn nothing_is_scanned_before_a_tree_is_asked_for() {
    let bus = Arc::new(Bus::new());
    let scans = Arc::new(AtomicU64::new(0));
    let counted = scans.clone();
    let trees = Trees::start_with(
        bus.clone(),
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(library())
        },
        quick(),
    );
    // A change heard before any ask builds nothing either.
    bus.publish_value("vault", None, REBUILT_BY[0], json!({ "count": 1 }));
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(scans.load(Ordering::SeqCst), 0, "a start adds no scan");
    assert_eq!(trees.builds(), 0);
    // The first ask builds, once: the change heard is in that scan.
    assert!(trees.get(PHYSICAL, LOCAL).unwrap().is_some());
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(scans.load(Ordering::SeqCst), 1);
}

#[test]
fn a_catalogue_change_builds_once_after_the_quiet() {
    let bus = Arc::new(Bus::new());
    let heard = bus.subscribe_kinds(&[Changed::KIND], None);
    let (trees, scans) = service(
        &bus,
        Timing {
            quiet: Duration::from_millis(300),
            late: Duration::from_secs(3),
        },
    );
    assert_eq!(
        scans.load(Ordering::SeqCst),
        1,
        "built once, when first asked"
    );
    // Each source said once, at its first build.
    assert!(next_changed(&heard, Duration::from_secs(2)).is_some());
    assert!(next_changed(&heard, Duration::from_secs(2)).is_some());

    // A burst of changes: one build, once quiet.
    for kind in REBUILT_BY {
        bus.publish_value("vault", None, kind, json!({ "count": 1 }));
    }
    let heard_at = Instant::now();
    while trees.get(PHYSICAL, LOCAL).unwrap().unwrap().state == State::Fresh
        && heard_at.elapsed() < Duration::from_millis(200)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        trees.get(PHYSICAL, LOCAL).unwrap().unwrap().state,
        State::Refreshing,
        "the tree shown meanwhile, said out of date"
    );
    let said = next_changed(&heard, Duration::from_secs(3)).expect("said once built");
    assert_eq!(said.state, State::Fresh);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(scans.load(Ordering::SeqCst), 2, "one build for the burst");
    assert_eq!(trees.builds(), 2);
    // The same folders: its version stays.
    let local = trees.get(PHYSICAL, LOCAL).unwrap().unwrap();
    assert_eq!((local.state, local.version), (State::Fresh, said.version));
}

#[test]
fn changes_that_never_stop_are_built_at_the_latest_bound() {
    let bus = Arc::new(Bus::new());
    let (trees, scans) = service(&bus, quick());
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(900) {
        bus.publish_value(
            "vault",
            None,
            helios_vault::LOCATIONS_CHANGED,
            json!({ "count": 1 }),
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        scans.load(Ordering::SeqCst) >= 2,
        "built within `late` though never quiet"
    );
    drop(trees);
}

#[test]
fn a_node_offline_changes_its_state_only_with_no_scan() {
    let bus = Arc::new(Bus::new());
    let (trees, scans) = service(&bus, quick());
    let heard = bus.subscribe_kinds(&[Changed::KIND], None);
    let before = trees.get(PHYSICAL, "node:26c3ae0d").unwrap().unwrap();
    bus.publish(
        "node",
        None,
        &crate::nodes::PeerOffline {
            node: "n1".into(),
            name: "cloudy".into(),
            reason: "asleep".into(),
            since: 5,
        },
    );
    let said = next_changed(&heard, Duration::from_secs(2)).expect("its state said");
    assert_eq!(
        (said.source.as_str(), said.online, said.version),
        ("node:26c3ae0d", false, before.version)
    );
    let after = trees.get(PHYSICAL, "node:26c3ae0d").unwrap().unwrap();
    assert!(!after.online);
    assert_eq!(after.nodes, before.nodes, "the last tree kept");
    assert!(trees.get(PHYSICAL, LOCAL).unwrap().unwrap().online);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(scans.load(Ordering::SeqCst), 1, "no scan");
    assert!(
        next_changed(&heard, Duration::from_millis(100)).is_none(),
        "only that source said"
    );
    let rows = trees.sources(PHYSICAL).unwrap();
    assert!(!rows[1].online);

    bus.publish(
        "node",
        None,
        &crate::nodes::PeerOnline {
            node: "n1".into(),
            name: "cloudy".into(),
            since: 9,
        },
    );
    let said = next_changed(&heard, Duration::from_secs(2)).expect("back online");
    assert!(said.online);
    let tree = trees.get(PHYSICAL, "node:26c3ae0d").unwrap().unwrap();
    assert_eq!((tree.online, tree.last_seen), (true, Some(9)));
    assert_eq!(scans.load(Ordering::SeqCst), 1);
}

#[test]
fn the_commands_answer_the_snapshots() {
    let bus = Arc::new(Bus::new());
    let (trees, _) = service(&bus, Timing::default());
    let listed = trees.run(SOURCES, &json!({ "kind": "physical" })).unwrap();
    assert_eq!(listed["sources"][0]["source"], "local");
    let tree = trees
        .run(GET, &json!({ "kind": "physical", "source": "local" }))
        .unwrap();
    assert_eq!(tree["nodes"][3]["key"], "/photos");
    let none = trees
        .run(GET, &json!({ "kind": "physical", "source": "node:x" }))
        .unwrap();
    assert_eq!(none["state"], "pending");
}

#[test]
fn every_trees_command_is_declared_once_with_a_schema_its_example_fits() {
    let ids: Vec<String> = specs().iter().map(|s| s.id.clone()).collect();
    assert_eq!(ids, IDS);
    let examples = [
        json!({ "kind": "physical" }),
        json!({ "kind": "physical", "source": "node:26c3ae0d" }),
    ];
    for (spec, example) in specs().iter().zip(examples) {
        crate::commands::validate(&spec.params, &example).unwrap();
        assert!(spec.read_only, "{}", spec.id);
    }
    assert!(
        crate::commands::validate(&specs()[0].params, &json!({ "kind": "nope" })).is_err(),
        "an unknown kind refused by the schema"
    );
}
